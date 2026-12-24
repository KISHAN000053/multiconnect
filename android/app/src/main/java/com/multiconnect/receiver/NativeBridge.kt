package com.multiconnect.receiver

import org.json.JSONObject

data class ParsedInvite(
    val ok: Boolean,
    val roomIdHex: String,
    val addr: String,
    val fingerprintHex: String,
    val code: String,
    val expiresAtUnixSecs: Long,
    val hostName: String,
    val error: String?
)

data class JitterStats(
    val underruns: Long,
    val overruns: Long,
    val lateDrops: Long,
    val resyncs: Long,
    val bufferedFrames: Long
)

object SessionStateCode {
    const val IDLE = 0
    const val LOBBY = 1
    const val LOCATING = 2
    const val PRIMING = 3
    const val PLAYING = 4
    const val PAUSED = 5
    const val ENDING = 6
}

/**
 * Typed JNI bridge to `libmulticonnect_android_jni.so` (`crates/android-jni`).
 */
object NativeBridge {
    val isNativeLoaded: Boolean = try {
        System.loadLibrary("multiconnect_android_jni")
        true
    } catch (_: UnsatisfiedLinkError) {
        false
    }

    external fun nativeParseQrInvite(raw: String, nowUnixSecs: Long): String

    external fun nativeCreatePipeline(
        capacityFrames: Int,
        channels: Int,
        sampleRate: Int,
        expectedEpoch: Long
    ): Long

    external fun nativeDestroyPipeline(handle: Long)

    external fun nativeDecodeAndPushPacket(handle: Long, packetBytes: ByteArray): Int

    external fun nativePopAudioFrames(
        handle: Long,
        outBuffer: FloatArray,
        frameCount: Int,
        errorSamples: Double,
        slopePpm: Double
    ): Int

    external fun nativeGetSessionState(handle: Long): Int

    external fun nativeTransitionSessionState(handle: Long, nextState: Int): Boolean

    external fun nativeGetJitterStats(handle: Long): LongArray?

    external fun nativeConnectGuest(
        addrStr: String,
        fingerprintHex: String,
        roomIdHex: String,
        code: String
    ): Long

    external fun nativeDisconnectGuest(guestHandle: Long)

    external fun nativeRecvMediaDatagram(
        guestHandle: Long,
        expectedEpoch: Long,
        outBuf: ByteArray,
        timeoutMs: Int
    ): Int

    fun parseQrInvite(raw: String, nowUnixSecs: Long = System.currentTimeMillis() / 1000L): ParsedInvite {
        if (!isNativeLoaded) {
            return ParsedInvite(
                ok = false,
                roomIdHex = "",
                addr = "",
                fingerprintHex = "",
                code = "",
                expiresAtUnixSecs = 0L,
                hostName = "",
                error = "Native JNI library not bundled in this build"
            )
        }
        val json = JSONObject(nativeParseQrInvite(raw, nowUnixSecs))
        return ParsedInvite(
            ok = json.optBoolean("ok", false),
            roomIdHex = json.optString("roomIdHex", ""),
            addr = json.optString("addr", ""),
            fingerprintHex = json.optString("fingerprintHex", ""),
            code = json.optString("code", ""),
            expiresAtUnixSecs = json.optLong("expiresAtUnixSecs", 0L),
            hostName = json.optString("hostName", ""),
            error = if (json.isNull("error")) null else json.optString("error")
        )
    }

    fun unavailableReason(): String? = if (isNativeLoaded) null else
        "This build cannot join a room because its native audio library is not bundled."

    fun getJitterStats(handle: Long): JitterStats {
        val arr = nativeGetJitterStats(handle) ?: return JitterStats(0, 0, 0, 0, 0)
        if (arr.size < 5) return JitterStats(0, 0, 0, 0, 0)
        return JitterStats(
            underruns = arr[0],
            overruns = arr[1],
            lateDrops = arr[2],
            resyncs = arr[3],
            bufferedFrames = arr[4]
        )
    }
}
