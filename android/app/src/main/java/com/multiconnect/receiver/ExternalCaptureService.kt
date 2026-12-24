package com.multiconnect.receiver

import android.app.Activity
import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioPlaybackCaptureConfiguration
import android.media.AudioRecord
import android.media.projection.MediaProjection
import android.media.projection.MediaProjectionManager
import android.os.Build
import android.os.IBinder
import androidx.core.app.NotificationCompat
import androidx.core.app.ServiceCompat
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread

/**
 * API 29+ (`Build.VERSION.SDK_INT >= 29`) `MediaProjection` + `AudioPlaybackCaptureConfiguration`
 * foreground service for "Share what I'm watching" mode.
 *
 * Reports explicit capture-denied error state (`"This source isn't providing audio to MultiConnect"`)
 * when an app opts out via `ALLOW_CAPTURE_BY_NONE` or capture returns invalid/silent frames.
 */
class ExternalCaptureService : Service() {

    companion object {
        const val ACTION_START_CAPTURE = "com.multiconnect.receiver.ACTION_START_CAPTURE"
        const val ACTION_STOP_CAPTURE = "com.multiconnect.receiver.ACTION_STOP_CAPTURE"
        const val EXTRA_RESULT_CODE = "result_code"
        const val EXTRA_RESULT_DATA = "result_data"

        const val BROADCAST_CAPTURE_ERROR = "com.multiconnect.receiver.CAPTURE_ERROR"
        const val EXTRA_ERROR_MESSAGE = "error_message"
        const val CAPTURE_DENIED_MESSAGE = "This source isn't providing audio to MultiConnect"

        private const val CHANNEL_ID = "multiconnect_capture"
        private const val NOTIFICATION_ID = 1002
        private const val SAMPLE_RATE = 48_000
        private const val CHANNELS = 2
    }

    private val capturing = AtomicBoolean(false)
    private var mediaProjection: MediaProjection? = null
    private var audioRecord: AudioRecord? = null
    private var captureThread: Thread? = null

    override fun onCreate() {
        super.onCreate()
        val mgr = getSystemService(NotificationManager::class.java)
        mgr.createNotificationChannel(
            NotificationChannel(
                CHANNEL_ID,
                getString(R.string.notification_channel_capture),
                NotificationManager.IMPORTANCE_LOW
            )
        )
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP_CAPTURE) {
            stopCapture()
            stopSelf()
            return START_NOT_STICKY
        }

        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) {
            emitError(CAPTURE_DENIED_MESSAGE)
            stopSelf()
            return START_NOT_STICKY
        }

        val notification: Notification = NotificationCompat.Builder(this, CHANNEL_ID)
            .setContentTitle(getString(R.string.app_name))
            .setContentText(getString(R.string.external_capture_active))
            .setSmallIcon(android.R.drawable.ic_btn_speak_now)
            .setOngoing(true)
            .build()

        ServiceCompat.startForeground(
            this,
            NOTIFICATION_ID,
            notification,
            ServiceInfo.FOREGROUND_SERVICE_TYPE_MEDIA_PROJECTION
        )

        val resultCode = intent?.getIntExtra(EXTRA_RESULT_CODE, Activity.RESULT_CANCELED)
            ?: Activity.RESULT_CANCELED
        @Suppress("DEPRECATION")
        val data = intent?.getParcelableExtra<Intent>(EXTRA_RESULT_DATA)
        if (resultCode != Activity.RESULT_OK || data == null) {
            emitError(CAPTURE_DENIED_MESSAGE)
            stopSelf()
            return START_NOT_STICKY
        }

        startPlaybackCapture(resultCode, data)
        return START_NOT_STICKY
    }

    private fun startPlaybackCapture(resultCode: Int, data: Intent) {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) return
        val projMgr = getSystemService(Context.MEDIA_PROJECTION_SERVICE) as MediaProjectionManager
        val projection = projMgr.getMediaProjection(resultCode, data)
        if (projection == null) {
            emitError(CAPTURE_DENIED_MESSAGE)
            stopSelf()
            return
        }
        mediaProjection = projection

        try {
            val captureConfig = AudioPlaybackCaptureConfiguration.Builder(projection)
                .addMatchingUsage(AudioAttributes.USAGE_MEDIA)
                .addMatchingUsage(AudioAttributes.USAGE_GAME)
                .addMatchingUsage(AudioAttributes.USAGE_UNKNOWN)
                .build()

            val format = AudioFormat.Builder()
                .setEncoding(AudioFormat.ENCODING_PCM_FLOAT)
                .setSampleRate(SAMPLE_RATE)
                .setChannelMask(AudioFormat.CHANNEL_IN_STEREO)
                .build()

            val minBuf = AudioRecord.getMinBufferSize(
                SAMPLE_RATE,
                AudioFormat.CHANNEL_IN_STEREO,
                AudioFormat.ENCODING_PCM_FLOAT
            ).coerceAtLeast(480 * CHANNELS * 4 * 4)

            val record = AudioRecord.Builder()
                .setAudioFormat(format)
                .setBufferSizeInBytes(minBuf)
                .setAudioPlaybackCaptureConfig(captureConfig)
                .build()

            if (record.state != AudioRecord.STATE_INITIALIZED) {
                record.release()
                emitError(CAPTURE_DENIED_MESSAGE)
                stopSelf()
                return
            }

            audioRecord = record
            capturing.set(true)
            record.startRecording()

            captureThread = thread(name = "mc-playback-capture", isDaemon = true) {
                val pcm = FloatArray(480 * CHANNELS)
                var consecutiveSilentBlocks = 0
                while (capturing.get()) {
                    val read = record.read(pcm, 0, pcm.size, AudioRecord.READ_BLOCKING)
                    if (read < 0) {
                        emitError(CAPTURE_DENIED_MESSAGE)
                        break
                    }
                    val allZero = (0 until read).all { pcm[it] == 0.0f }
                    if (allZero) {
                        consecutiveSilentBlocks++
                        // ~2 seconds of pure digital zero indicates capture-denied / blocked app
                        if (consecutiveSilentBlocks == 200) {
                            emitError(CAPTURE_DENIED_MESSAGE)
                        }
                    } else {
                        consecutiveSilentBlocks = 0
                    }
                }
            }
        } catch (_: SecurityException) {
            emitError(CAPTURE_DENIED_MESSAGE)
            stopSelf()
        } catch (_: UnsupportedOperationException) {
            emitError(CAPTURE_DENIED_MESSAGE)
            stopSelf()
        }
    }

    private fun emitError(message: String) {
        sendBroadcast(Intent(BROADCAST_CAPTURE_ERROR).apply {
            setPackage(packageName)
            putExtra(EXTRA_ERROR_MESSAGE, message)
        })
    }

    private fun stopCapture() {
        capturing.set(false)
        captureThread?.join(300)
        captureThread = null
        audioRecord?.let {
            runCatching { it.stop() }
            it.release()
        }
        audioRecord = null
        mediaProjection?.stop()
        mediaProjection = null
    }

    override fun onDestroy() {
        stopCapture()
        super.onDestroy()
    }

    override fun onBind(intent: Intent?): IBinder? = null
}
