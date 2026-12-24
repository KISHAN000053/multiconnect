package com.multiconnect.receiver

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ServiceInfo
import android.media.AudioAttributes
import android.media.AudioDeviceCallback
import android.media.AudioDeviceInfo
import android.media.AudioFocusRequest
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioTimestamp
import android.media.AudioTrack
import android.os.Build
import android.os.IBinder
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread

/**
 * User-started foreground `mediaPlayback` service hosting the synchronized `AudioTrack` worker.
 *
 * Handles:
 * - Persistent notification with Mute / Unmute and Leave actions.
 * - `AudioTrack.getTimestamp` + 32-bit `playbackHeadPosition` wrap-around tracking.
 * - Audio focus / call interruption gain fade.
 * - Output route-change invalidation (`AudioDeviceCallback` + `ACTION_AUDIO_BECOMING_NOISY`).
 */
class ReceiverService : Service() {

    companion object {
        const val ACTION_START = "com.multiconnect.receiver.ACTION_START"
        const val ACTION_TOGGLE_MUTE = "com.multiconnect.receiver.ACTION_TOGGLE_MUTE"
        const val ACTION_LEAVE = "com.multiconnect.receiver.ACTION_LEAVE"

        const val EXTRA_ADDR = "addr"
        const val EXTRA_FINGERPRINT = "fingerprint"
        const val EXTRA_ROOM_ID = "room_id"
        const val EXTRA_CODE = "code"
        const val EXTRA_HOST_NAME = "host_name"
        const val EXTRA_EPOCH = "epoch"

        const val BROADCAST_STATE = "com.multiconnect.receiver.STATE"
        const val EXTRA_IS_MUTED = "is_muted"
        const val EXTRA_RECOVERY_MSG = "recovery_msg"
        const val EXTRA_LEFT = "left"
        const val EXTRA_CONNECTED = "connected"
        const val EXTRA_AUDIO_ACTIVE = "audio_active"
        const val EXTRA_CONNECTION_ERROR = "connection_error"

        private const val CHANNEL_ID = "multiconnect_playback"
        private const val NOTIFICATION_ID = 1001
        private const val SAMPLE_RATE = 48_000
        private const val CHANNELS = 2
        private const val BLOCK_FRAMES = 240 // 5 ms at 48 kHz
    }

    private val running = AtomicBoolean(false)
    private val muted = AtomicBoolean(false)
    private val focusDucked = AtomicBoolean(false)
    private val focusPaused = AtomicBoolean(false)
    private val routeInvalidated = AtomicBoolean(false)

    @Volatile
    private var currentGain = 1.0f

    private var pipelineHandle: Long = 0L
    private var guestHandle: Long = 0L
    private var workerThread: Thread? = null
    private var recvThread: Thread? = null

    private lateinit var audioManager: AudioManager
    private var focusRequest: AudioFocusRequest? = null
    private var audioTrack: AudioTrack? = null

    // 32-bit playbackHeadPosition wrap tracking -> 64-bit monotonic frame counter
    private var lastHeadPos32: Long = 0L
    private var headWrapCount: Long = 0L

    private val noisyReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            if (intent?.action == AudioManager.ACTION_AUDIO_BECOMING_NOISY) {
                invalidateRoute("Audio output route changed; re-aligning speaker clock")
            }
        }
    }

    private val deviceCallback = object : AudioDeviceCallback() {
        override fun onAudioDevicesAdded(addedDevices: Array<out AudioDeviceInfo>?) {
            invalidateRoute("Output device added; refreshing AudioTrack timestamp")
        }

        override fun onAudioDevicesRemoved(removedDevices: Array<out AudioDeviceInfo>?) {
            invalidateRoute("Output device removed; refreshing AudioTrack timestamp")
        }
    }

    private val focusListener = AudioManager.OnAudioFocusChangeListener { change ->
        when (change) {
            AudioManager.AUDIOFOCUS_GAIN -> {
                focusPaused.set(false)
                focusDucked.set(false)
            }
            AudioManager.AUDIOFOCUS_LOSS_TRANSIENT_CAN_DUCK -> {
                focusDucked.set(true)
            }
            AudioManager.AUDIOFOCUS_LOSS_TRANSIENT,
            AudioManager.AUDIOFOCUS_LOSS -> {
                // Smoothly fade down on call/interruption without dropping room sync.
                focusPaused.set(true)
            }
        }
    }

    override fun onCreate() {
        super.onCreate()
        audioManager = getSystemService(Context.AUDIO_SERVICE) as AudioManager
        createNotificationChannel()
        registerReceiver(noisyReceiver, IntentFilter(AudioManager.ACTION_AUDIO_BECOMING_NOISY))
        audioManager.registerAudioDeviceCallback(deviceCallback, null)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_TOGGLE_MUTE -> {
                val nowMuted = !muted.get()
                muted.set(nowMuted)
                updateNotification(intent.getStringExtra(EXTRA_HOST_NAME) ?: "Host")
                sendBroadcast(Intent(BROADCAST_STATE).apply {
                    setPackage(packageName)
                    putExtra(EXTRA_IS_MUTED, nowMuted)
                })
            }
            ACTION_LEAVE -> {
                stopReceiver()
                sendBroadcast(Intent(BROADCAST_STATE).apply {
                    setPackage(packageName)
                    putExtra(EXTRA_LEFT, true)
                })
                stopSelf()
            }
            ACTION_START, null -> {
                val addr = intent?.getStringExtra(EXTRA_ADDR).orEmpty()
                val fp = intent?.getStringExtra(EXTRA_FINGERPRINT).orEmpty()
                val roomId = intent?.getStringExtra(EXTRA_ROOM_ID).orEmpty()
                val code = intent?.getStringExtra(EXTRA_CODE).orEmpty()
                val hostName = intent?.getStringExtra(EXTRA_HOST_NAME) ?: "Host"
                val epoch = intent?.getLongExtra(EXTRA_EPOCH, 1L) ?: 1L
                startForegroundPlayback(hostName)
                startWorker(addr, fp, roomId, code, hostName, epoch)
            }
        }
        return START_NOT_STICKY
    }

    private fun startForegroundPlayback(hostName: String) {
        val notification = buildNotification(hostName, muted.get())
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            ServiceCompat.startForeground(
                this,
                NOTIFICATION_ID,
                notification,
                ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PLAYBACK
            )
        } else {
            startForeground(NOTIFICATION_ID, notification)
        }
    }

    private fun startWorker(addr: String, fingerprintHex: String, roomIdHex: String, code: String, hostName: String, epoch: Long) {
        if (running.getAndSet(true)) return

        if (!NativeBridge.isNativeLoaded) {
            running.set(false)
            reportConnectionFailure("Native audio library is missing; install a complete APK build.")
            stopSelf()
            return
        }

        requestAudioFocus()
        pipelineHandle = NativeBridge.nativeCreatePipeline(
            capacityFrames = SAMPLE_RATE, // 1s ring capacity
            channels = CHANNELS,
            sampleRate = SAMPLE_RATE,
            expectedEpoch = epoch
        )
        if (pipelineHandle == 0L) {
            running.set(false)
            reportConnectionFailure("Could not create the native audio pipeline.")
            stopSelf()
            return
        }

        if (addr.isEmpty() || fingerprintHex.length != 64 || roomIdHex.length != 32 || code.length != 8) {
            reportConnectionFailure("The host invite is incomplete. Scan the host QR code again.")
            stopReceiver()
            stopSelf()
            return
        }
        guestHandle = NativeBridge.nativeConnectGuest(addr, fingerprintHex, roomIdHex, code)
        if (guestHandle == 0L) {
            reportConnectionFailure("Could not connect to the host on local Wi-Fi. Check the room is open and both devices share the same network.")
            stopReceiver()
            stopSelf()
            return
        }
        NativeBridge.nativeTransitionSessionState(pipelineHandle, SessionStateCode.LOBBY)
        NativeBridge.nativeTransitionSessionState(pipelineHandle, SessionStateCode.PRIMING)

        val minBufBytes = AudioTrack.getMinBufferSize(
            SAMPLE_RATE,
            AudioFormat.CHANNEL_OUT_STEREO,
            AudioFormat.ENCODING_PCM_FLOAT
        ).coerceAtLeast(BLOCK_FRAMES * CHANNELS * 4 * 4)

        val attrs = AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_MEDIA)
            .setContentType(AudioAttributes.CONTENT_TYPE_MOVIE)
            .build()
        val format = AudioFormat.Builder()
            .setSampleRate(SAMPLE_RATE)
            .setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
            .setEncoding(AudioFormat.ENCODING_PCM_FLOAT)
            .build()

        val track = AudioTrack.Builder()
            .setAudioAttributes(attrs)
            .setAudioFormat(format)
            .setBufferSizeInBytes(minBufBytes)
            .setTransferMode(AudioTrack.MODE_STREAM)
            .setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY)
            .build()
        audioTrack = track
        track.play()
        sendBroadcast(Intent(BROADCAST_STATE).apply {
            setPackage(packageName)
            putExtra(EXTRA_CONNECTED, true)
            putExtra(EXTRA_HOST_NAME, hostName)
        })

        if (guestHandle != 0L) {
            recvThread = thread(name = "mc-quic-recv", isDaemon = true) {
                val pktBuf = ByteArray(1500)
                while (running.get()) {
                    val n = NativeBridge.nativeRecvMediaDatagram(guestHandle, epoch, pktBuf, 50)
                    if (n > 0) {
                        NativeBridge.nativeDecodeAndPushPacket(pipelineHandle, pktBuf.copyOf(n))
                    }
                }
            }
        }

        workerThread = thread(name = "mc-audiotrack", isDaemon = true) {
            val outBuf = FloatArray(BLOCK_FRAMES * CHANNELS)
            val ts = AudioTimestamp()
            var totalWrittenFrames = 0L
            var announcedAudio = false

            while (running.get()) {
                if (routeInvalidated.getAndSet(false)) {
                    lastHeadPos32 = track.playbackHeadPosition.toLong() and 0xFFFF_FFFFL
                }

                val hasTimestamp = track.getTimestamp(ts)
                val playedFrames = monotonicPlaybackHead(track)
                val errorSamples = if (hasTimestamp) {
                    (totalWrittenFrames - playedFrames).toDouble()
                } else {
                    0.0
                }

                val written = NativeBridge.nativePopAudioFrames(
                    pipelineHandle,
                    outBuf,
                    BLOCK_FRAMES,
                    errorSamples,
                    0.0
                )

                if (written > 0) {
                    if (!announcedAudio) {
                        announcedAudio = true
                        NativeBridge.nativeTransitionSessionState(pipelineHandle, SessionStateCode.PLAYING)
                        sendBroadcast(Intent(BROADCAST_STATE).apply {
                            setPackage(packageName)
                            putExtra(EXTRA_AUDIO_ACTIVE, true)
                        })
                    }
                    val targetGain = when {
                        muted.get() || focusPaused.get() -> 0.0f
                        focusDucked.get() -> 0.25f
                        else -> 1.0f
                    }
                    applySmoothGainRamp(outBuf, written * CHANNELS, targetGain)
                    track.write(outBuf, 0, written * CHANNELS, AudioTrack.WRITE_BLOCKING)
                    totalWrittenFrames += written
                } else {
                    Thread.sleep(5)
                }
            }
        }
    }

    private fun monotonicPlaybackHead(track: AudioTrack): Long {
        val raw32 = track.playbackHeadPosition.toLong() and 0xFFFF_FFFFL
        if (raw32 < lastHeadPos32 && (lastHeadPos32 - raw32) > 0x8000_0000L) {
            headWrapCount++
        }
        lastHeadPos32 = raw32
        return (headWrapCount shl 32) or raw32
    }

    private fun applySmoothGainRamp(samples: FloatArray, count: Int, targetGain: Float) {
        val start = currentGain
        if (start == targetGain) {
            if (targetGain != 1.0f) {
                for (i in 0 until count) samples[i] *= targetGain
            }
            return
        }
        val step = (targetGain - start) / count.coerceAtLeast(1)
        var g = start
        for (i in 0 until count) {
            g += step
            samples[i] *= g
        }
        currentGain = targetGain
    }

    private fun invalidateRoute(reason: String) {
        routeInvalidated.set(true)
        sendBroadcast(Intent(BROADCAST_STATE).apply {
            setPackage(packageName)
            putExtra(EXTRA_RECOVERY_MSG, reason)
        })
    }

    private fun reportConnectionFailure(message: String) {
        sendBroadcast(Intent(BROADCAST_STATE).apply {
            setPackage(packageName)
            putExtra(EXTRA_CONNECTION_ERROR, message)
        })
    }

    private fun requestAudioFocus() {
        val attrs = AudioAttributes.Builder()
            .setUsage(AudioAttributes.USAGE_MEDIA)
            .setContentType(AudioAttributes.CONTENT_TYPE_MOVIE)
            .build()
        val req = AudioFocusRequest.Builder(AudioManager.AUDIOFOCUS_GAIN)
            .setAudioAttributes(attrs)
            .setOnAudioFocusChangeListener(focusListener)
            .build()
        focusRequest = req
        audioManager.requestAudioFocus(req)
    }

    private fun stopReceiver() {
        if (!running.getAndSet(false)) return
        workerThread?.join(500)
        recvThread?.join(500)
        workerThread = null
        recvThread = null

        audioTrack?.let {
            runCatching { it.stop() }
            it.release()
        }
        audioTrack = null

        focusRequest?.let { audioManager.abandonAudioFocusRequest(it) }
        focusRequest = null

        if (guestHandle != 0L) {
            NativeBridge.nativeDisconnectGuest(guestHandle)
            guestHandle = 0L
        }
        if (pipelineHandle != 0L) {
            NativeBridge.nativeDestroyPipeline(pipelineHandle)
            pipelineHandle = 0L
        }
    }

    override fun onDestroy() {
        stopReceiver()
        runCatching { unregisterReceiver(noisyReceiver) }
        audioManager.unregisterAudioDeviceCallback(deviceCallback)
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null

    private fun createNotificationChannel() {
        val mgr = getSystemService(NotificationManager::class.java)
        val ch = NotificationChannel(
            CHANNEL_ID,
            getString(R.string.notification_channel_playback),
            NotificationManager.IMPORTANCE_LOW
        )
        mgr.createNotificationChannel(ch)
    }

    private fun updateNotification(hostName: String) {
        val mgr = getSystemService(NotificationManager::class.java)
        mgr.notify(NOTIFICATION_ID, buildNotification(hostName, muted.get()))
    }

    private fun buildNotification(hostName: String, isMuted: Boolean): Notification {
        val muteIntent = PendingIntent.getService(
            this,
            1,
            Intent(this, ReceiverService::class.java).apply { action = ACTION_TOGGLE_MUTE },
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
        val leaveIntent = PendingIntent.getService(
            this,
            2,
            Intent(this, ReceiverService::class.java).apply { action = ACTION_LEAVE },
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE
        )
        val muteLabel = if (isMuted) getString(R.string.action_unmute) else getString(R.string.action_mute)
        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setContentTitle(getString(R.string.app_name))
            .setContentText("Connected to $hostName · ${getString(R.string.guest_slot_default)}")
            .setSmallIcon(android.R.drawable.ic_lock_silent_mode_off)
            .setOngoing(true)
            .addAction(0, muteLabel, muteIntent)
            .addAction(0, getString(R.string.action_leave), leaveIntent)
            .build()
    }
}
