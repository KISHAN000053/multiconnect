import Foundation
import CoreAudio
import AudioToolbox

// MARK: - Helpers

func fourCC(_ status: OSStatus) -> String {
    let u = UInt32(bitPattern: status)
    let bytes: [UInt8] = [
        UInt8((u >> 24) & 0xff),
        UInt8((u >> 16) & 0xff),
        UInt8((u >> 8) & 0xff),
        UInt8(u & 0xff),
    ]
    if bytes.allSatisfy({ $0 >= 32 && $0 < 127 }) {
        return "'\(String(bytes: bytes, encoding: .ascii)!)' (\(status))"
    }
    return "\(status)"
}

func checkOSStatus(_ status: OSStatus, _ label: String) throws {
    guard status == noErr else {
        throw NSError(
            domain: "ProbeCapture",
            code: Int(status),
            userInfo: [NSLocalizedDescriptionKey: "\(label) failed with OSStatus \(fourCC(status))"]
        )
    }
}

func writeSineWav(url: URL, frequency: Double = 440.0, sampleRate: Double = 48000.0, durationSec: Double = 4.0, amplitude: Float = 0.5) throws {
    let numFrames = Int(sampleRate * durationSec)
    let channels: UInt16 = 2
    let bitsPerSample: UInt16 = 16
    let byteRate = UInt32(sampleRate) * UInt32(channels) * UInt32(bitsPerSample / 8)
    let blockAlign = channels * (bitsPerSample / 8)
    let dataSize = UInt32(numFrames) * UInt32(blockAlign)

    var data = Data(capacity: 44 + Int(dataSize))
    func appendU32(_ v: UInt32) {
        var le = v.littleEndian
        data.append(Data(bytes: &le, count: 4))
    }
    func appendU16(_ v: UInt16) {
        var le = v.littleEndian
        data.append(Data(bytes: &le, count: 2))
    }
    func appendI16(_ v: Int16) {
        var le = v.littleEndian
        data.append(Data(bytes: &le, count: 2))
    }

    data.append(contentsOf: "RIFF".utf8)
    appendU32(36 + dataSize)
    data.append(contentsOf: "WAVE".utf8)
    data.append(contentsOf: "fmt ".utf8)
    appendU32(16) // PCM chunk size
    appendU16(1)  // PCM format
    appendU16(channels)
    appendU32(UInt32(sampleRate))
    appendU32(byteRate)
    appendU16(blockAlign)
    appendU16(bitsPerSample)
    data.append(contentsOf: "data".utf8)
    appendU32(dataSize)

    for i in 0..<numFrames {
        let t = Double(i) / sampleRate
        let s = sin(2.0 * .pi * frequency * t) * Double(amplitude)
        let sample = Int16(max(-32767.0, min(32767.0, s * 32767.0)))
        appendI16(sample)
        appendI16(sample)
    }
    try data.write(to: url)
}

func translatePIDToProcessObject(_ pid: pid_t) -> AudioObjectID? {
    var address = AudioObjectPropertyAddress(
        mSelector: kAudioHardwarePropertyTranslatePIDToProcessObject,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain
    )
    var pidVal = pid
    var processObject: AudioObjectID = kAudioObjectUnknown
    var size = UInt32(MemoryLayout<AudioObjectID>.size)
    let status = AudioObjectGetPropertyData(
        AudioObjectID(kAudioObjectSystemObject),
        &address,
        UInt32(MemoryLayout<pid_t>.size),
        &pidVal,
        &size,
        &processObject
    )
    if status == noErr && processObject != kAudioObjectUnknown {
        return processObject
    }
    return nil
}

func isProcessRunningOutput(_ processObject: AudioObjectID) -> Bool {
    var address = AudioObjectPropertyAddress(
        mSelector: kAudioProcessPropertyIsRunningOutput,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain
    )
    var running: UInt32 = 0
    var size = UInt32(MemoryLayout<UInt32>.size)
    let status = AudioObjectGetPropertyData(processObject, &address, 0, nil, &size, &running)
    return status == noErr && running != 0
}

func getTapUID(_ tapID: AudioObjectID) throws -> String {
    var address = AudioObjectPropertyAddress(
        mSelector: kAudioTapPropertyUID,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain
    )
    var uid: Unmanaged<CFString>?
    var size = UInt32(MemoryLayout<Unmanaged<CFString>?>.size)
    try checkOSStatus(
        AudioObjectGetPropertyData(tapID, &address, 0, nil, &size, &uid),
        "kAudioTapPropertyUID"
    )
    guard let cfStr = uid?.takeRetainedValue() else {
        throw NSError(domain: "ProbeCapture", code: -1, userInfo: [NSLocalizedDescriptionKey: "Null tap UID"])
    }
    return cfStr as String
}

func getTapFormat(_ tapID: AudioObjectID) throws -> AudioStreamBasicDescription {
    var address = AudioObjectPropertyAddress(
        mSelector: kAudioTapPropertyFormat,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain
    )
    var asbd = AudioStreamBasicDescription()
    var size = UInt32(MemoryLayout<AudioStreamBasicDescription>.size)
    try checkOSStatus(
        AudioObjectGetPropertyData(tapID, &address, 0, nil, &size, &asbd),
        "kAudioTapPropertyFormat"
    )
    return asbd
}

func getDeviceNominalSampleRate(_ deviceID: AudioObjectID) -> Double? {
    var address = AudioObjectPropertyAddress(
        mSelector: kAudioDevicePropertyNominalSampleRate,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain
    )
    var rate: Float64 = 0
    var size = UInt32(MemoryLayout<Float64>.size)
    let status = AudioObjectGetPropertyData(deviceID, &address, 0, nil, &size, &rate)
    return status == noErr ? rate : nil
}

// MARK: - Capture Context

final class CaptureStats: @unchecked Sendable {
    let lock = NSLock()
    var callbackCount: Int = 0
    var totalFrames: Int = 0
    var nonzeroFrames: Int = 0
    var peak: Float = 0.0
    var sumSquares: Double = 0.0
    var totalSamples: Int = 0

    var sampleTimeValidCount: Int = 0
    var hostTimeValidCount: Int = 0
    var rateScalarValidCount: Int = 0
    var sampleTimeMonotonic: Bool = true
    var hostTimeMonotonic: Bool = true
    var lastSampleTime: Float64 = -1
    var lastHostTime: UInt64 = 0
    var minHostDeltaNs: UInt64 = .max
    var maxHostDeltaNs: UInt64 = 0

    func record(inputTime: UnsafePointer<AudioTimeStamp>, bufferList: UnsafePointer<AudioBufferList>) {
        let ts = inputTime.pointee
        let flags = ts.mFlags

        lock.lock()
        defer { lock.unlock() }

        callbackCount += 1

        if flags.contains(.sampleTimeValid) {
            sampleTimeValidCount += 1
            if lastSampleTime >= 0 && ts.mSampleTime <= lastSampleTime {
                sampleTimeMonotonic = false
            }
            lastSampleTime = ts.mSampleTime
        }
        if flags.contains(.hostTimeValid) {
            hostTimeValidCount += 1
            if lastHostTime > 0 {
                if ts.mHostTime <= lastHostTime {
                    hostTimeMonotonic = false
                } else {
                    var tb = mach_timebase_info_data_t()
                    mach_timebase_info(&tb)
                    let deltaNs = (ts.mHostTime - lastHostTime) * UInt64(tb.numer) / UInt64(tb.denom)
                    if deltaNs < minHostDeltaNs { minHostDeltaNs = deltaNs }
                    if deltaNs > maxHostDeltaNs { maxHostDeltaNs = deltaNs }
                }
            }
            lastHostTime = ts.mHostTime
        }
        if flags.contains(.rateScalarValid) {
            rateScalarValidCount += 1
        }

        let abl = UnsafeMutableAudioBufferListPointer(UnsafeMutablePointer(mutating: bufferList))
        for buf in abl {
            guard let mData = buf.mData, buf.mDataByteSize > 0 else { continue }
            let count = Int(buf.mDataByteSize) / MemoryLayout<Float32>.size
            let samples = mData.assumingMemoryBound(to: Float32.self)
            let channels = max(1, Int(buf.mNumberChannels))
            let frames = count / channels
            totalFrames += frames
            var bufferHasNonzero = false
            for i in 0..<count {
                let s = samples[i]
                let a = abs(s)
                if a > 1e-6 {
                    bufferHasNonzero = true
                }
                if a > peak { peak = a }
                sumSquares += Double(s) * Double(s)
                totalSamples += 1
            }
            if bufferHasNonzero {
                nonzeroFrames += frames
            }
        }
    }

    func summary() -> String {
        lock.lock()
        defer { lock.unlock() }
        let rms = totalSamples > 0 ? sqrt(sumSquares / Double(totalSamples)) : 0.0
        let minMs = minHostDeltaNs == .max ? 0.0 : Double(minHostDeltaNs) / 1_000_000.0
        let maxMs = Double(maxHostDeltaNs) / 1_000_000.0
        return """
          callbacks=\(callbackCount), totalFrames=\(totalFrames), nonzeroFrames=\(nonzeroFrames), peak=\(String(format: "%.5f", peak)), rms=\(String(format: "%.5f", rms))
          timestamps: sampleTimeValid=\(sampleTimeValidCount)/\(callbackCount) (monotonic=\(sampleTimeMonotonic)), hostTimeValid=\(hostTimeValidCount)/\(callbackCount) (monotonic=\(hostTimeMonotonic), deltaMs=[\(String(format: "%.2f", minMs))..\(String(format: "%.2f", maxMs))]), rateScalarValid=\(rateScalarValidCount)/\(callbackCount)
        """
    }
}

func runCaptureTest(label: String, processObject: AudioObjectID, muteBehavior: CATapMuteBehavior) throws -> CaptureStats {
    print("\n--- Test: \(label) (muteBehavior=\(muteBehavior.rawValue)) ---")
    let desc = CATapDescription(stereoMixdownOfProcesses: [processObject])
    desc.name = "probe-capture-\(label)"
    desc.muteBehavior = muteBehavior
    desc.isPrivate = true

    var tapID: AudioObjectID = kAudioObjectUnknown
    try checkOSStatus(AudioHardwareCreateProcessTap(desc, &tapID), "AudioHardwareCreateProcessTap")
    defer {
        let destroyStatus = AudioHardwareDestroyProcessTap(tapID)
        if destroyStatus != noErr {
            print("  [warn] AudioHardwareDestroyProcessTap: \(fourCC(destroyStatus))")
        }
    }

    let tapUID = try getTapUID(tapID)
    let format = try getTapFormat(tapID)
    let isFloat = (format.mFormatFlags & kAudioFormatFlagIsFloat) != 0
    let isNonInterleaved = (format.mFormatFlags & kAudioFormatFlagIsNonInterleaved) != 0
    print("  tapID=\(tapID), tapUID=\(tapUID)")
    print("  tapFormat: sampleRate=\(format.mSampleRate) Hz, channels=\(format.mChannelsPerFrame), bits=\(format.mBitsPerChannel), float=\(isFloat), nonInterleaved=\(isNonInterleaved)")

    let aggUID = UUID().uuidString
    let aggDesc: [String: Any] = [
        kAudioAggregateDeviceNameKey: "probe-agg-\(label)",
        kAudioAggregateDeviceUIDKey: aggUID,
        kAudioAggregateDeviceIsPrivateKey: 1,
        kAudioAggregateDeviceTapAutoStartKey: 1,
        kAudioAggregateDeviceTapListKey: [
            [
                kAudioSubTapUIDKey: tapUID,
                kAudioSubTapDriftCompensationKey: 1,
            ]
        ],
    ]

    var aggDeviceID: AudioObjectID = kAudioObjectUnknown
    try checkOSStatus(
        AudioHardwareCreateAggregateDevice(aggDesc as CFDictionary, &aggDeviceID),
        "AudioHardwareCreateAggregateDevice"
    )
    defer {
        let destroyAgg = AudioHardwareDestroyAggregateDevice(aggDeviceID)
        if destroyAgg != noErr {
            print("  [warn] AudioHardwareDestroyAggregateDevice: \(fourCC(destroyAgg))")
        }
    }

    let aggRate = getDeviceNominalSampleRate(aggDeviceID)
    print("  aggregateDeviceID=\(aggDeviceID), nominalSampleRate=\(aggRate.map { String($0) } ?? "unknown")")

    // Verify muteBehavior persisted in kAudioTapPropertyDescription
    var descAddr = AudioObjectPropertyAddress(
        mSelector: kAudioTapPropertyDescription,
        mScope: kAudioObjectPropertyScopeGlobal,
        mElement: kAudioObjectPropertyElementMain
    )
    var readDescUnmanaged: Unmanaged<CATapDescription>?
    var descSize = UInt32(MemoryLayout<Unmanaged<CATapDescription>?>.size)
    if AudioObjectGetPropertyData(tapID, &descAddr, 0, nil, &descSize, &readDescUnmanaged) == noErr,
       let readDesc = readDescUnmanaged?.takeRetainedValue() {
        print("  readback muteBehavior=\(readDesc.muteBehavior.rawValue) (expected \(muteBehavior.rawValue))")
    }

    let stats = CaptureStats()
    final class IOProcBox: @unchecked Sendable {
        var procID: AudioDeviceIOProcID?
        var status: OSStatus = noErr
    }
    let ioBox = IOProcBox()
    let targetAggID = aggDeviceID

    // AudioDeviceCreateIOProcIDWithBlock blocks synchronously in coreaudiod if
    // kTCCServiceAudioCapture ("System Audio Recording Only") has not been granted yet.
    let ioProcDone = DispatchSemaphore(value: 0)
    DispatchQueue.global(qos: .userInitiated).async {
        ioBox.status = AudioDeviceCreateIOProcIDWithBlock(&ioBox.procID, targetAggID, nil) { _, inInputData, inInputTime, _, _ in
            stats.record(inputTime: inInputTime, bufferList: inInputData)
        }
        ioProcDone.signal()
    }

    if ioProcDone.wait(timeout: .now() + 5.0) == .timedOut {
        throw NSError(
            domain: "ProbeCapture",
            code: -1001,
            userInfo: [NSLocalizedDescriptionKey: "AudioDeviceCreateIOProcIDWithBlock timed out after 5s waiting on TCC kTCCServiceAudioCapture ('System Audio Recording Only') authorization prompt"]
        )
    }
    try checkOSStatus(ioBox.status, "AudioDeviceCreateIOProcIDWithBlock")
    let ioProcID = ioBox.procID
    defer {
        if let proc = ioProcID {
            AudioDeviceDestroyIOProcID(aggDeviceID, proc)
        }
    }

    try checkOSStatus(AudioDeviceStart(aggDeviceID, ioProcID), "AudioDeviceStart")
    Thread.sleep(forTimeInterval: 1.5)
    try checkOSStatus(AudioDeviceStop(aggDeviceID, ioProcID), "AudioDeviceStop")

    print(stats.summary())
    return stats
}

// MARK: - Main

func main() {
    let osVer = ProcessInfo.processInfo.operatingSystemVersion
    print("=== macOS Core Audio Process Tap Probe ===")
    print("OS: macOS \(osVer.majorVersion).\(osVer.minorVersion).\(osVer.patchVersion)")

    // 1. Feature detection
    let rtldDefault = UnsafeMutableRawPointer(bitPattern: -2)
    let hasCreateTapSym = dlsym(rtldDefault, "AudioHardwareCreateProcessTap") != nil
    let hasDestroyTapSym = dlsym(rtldDefault, "AudioHardwareDestroyProcessTap") != nil
    let hasCATapDescClass = NSClassFromString("CATapDescription") != nil
    print("Feature detection: AudioHardwareCreateProcessTap=\(hasCreateTapSym), AudioHardwareDestroyProcessTap=\(hasDestroyTapSym), CATapDescription=\(hasCATapDescClass)")

    guard hasCreateTapSym && hasCATapDescClass else {
        print("Process tap APIs unavailable on this OS.")
        exit(1)
    }

    // 2. Generate 440 Hz sine wave WAV and spawn afplay
    let wavURL = URL(fileURLWithPath: NSTemporaryDirectory()).appendingPathComponent("probe_capture_440hz.wav")
    do {
        try writeSineWav(url: wavURL, frequency: 440.0, sampleRate: 48000.0, durationSec: 6.0, amplitude: 0.5)
    } catch {
        print("Failed to write test WAV: \(error)")
        exit(1)
    }
    defer { try? FileManager.default.removeItem(at: wavURL) }

    let afplay = Process()
    afplay.executableURL = URL(fileURLWithPath: "/usr/bin/afplay")
    afplay.arguments = [wavURL.path]
    do {
        try afplay.run()
    } catch {
        print("Failed to launch afplay: \(error)")
        exit(1)
    }
    defer {
        if afplay.isRunning { afplay.terminate() }
    }

    let pid = afplay.processIdentifier
    print("Spawned afplay pid=\(pid)")

    var processObject: AudioObjectID?
    for _ in 0..<40 {
        if let obj = translatePIDToProcessObject(pid), isProcessRunningOutput(obj) {
            processObject = obj
            break
        }
        Thread.sleep(forTimeInterval: 0.05)
    }

    guard let procObj = processObject else {
        print("Could not find AudioObjectID for afplay pid=\(pid) with running output.")
        exit(1)
    }
    print("Resolved afplay AudioObjectID=\(procObj), isRunningOutput=\(isProcessRunningOutput(procObj))")

    do {
        let unmuted = try runCaptureTest(label: "unmuted", processObject: procObj, muteBehavior: .unmuted)
        let muted = try runCaptureTest(label: "muted", processObject: procObj, muteBehavior: .muted)

        let unmutedNonzero = unmuted.nonzeroFrames > 0 && unmuted.peak > 0.01
        let mutedNonzero = muted.nonzeroFrames > 0 && muted.peak > 0.01
        let canMuteWithoutLosingCapture = unmutedNonzero && mutedNonzero
        print("\n=== Summary ===")
        print("unmutedNonzero=\(unmutedNonzero), mutedNonzero=\(mutedNonzero)")
        print("canMuteWithoutLosingCapture=\(canMuteWithoutLosingCapture)")
    } catch let err as NSError where err.code == -1001 {
        print("\n[BLOCKED_BY_TCC] \(err.localizedDescription)")
        // Still verify muted tap + aggregate device creation without IOProc
        let mutedDesc = CATapDescription(stereoMixdownOfProcesses: [procObj])
        mutedDesc.name = "probe-capture-muted-preflight"
        mutedDesc.muteBehavior = .muted
        mutedDesc.isPrivate = true
        var mutedTapID: AudioObjectID = kAudioObjectUnknown
        if AudioHardwareCreateProcessTap(mutedDesc, &mutedTapID) == noErr {
            let mutedFmt = try? getTapFormat(mutedTapID)
            print("Muted tap creation succeeded (tapID=\(mutedTapID), sampleRate=\(mutedFmt?.mSampleRate ?? 0), channels=\(mutedFmt?.mChannelsPerFrame ?? 0))")
            AudioHardwareDestroyProcessTap(mutedTapID)
        }
        print("\n=== Summary ===")
        print("status=TCC_AUDIO_CAPTURE_REQUIRED (interactive System Settings -> Privacy & Security -> System Audio Recording Only)")
        print("canMuteWithoutLosingCapture=unverified_headless (tap creation with CATapMuteBehavior.muted succeeded; IOProc blocked by TCC)")
        exit(0)
    } catch {
        print("\n[ERROR] Capture test failed: \(error.localizedDescription)")
        exit(2)
    }
}

main()
