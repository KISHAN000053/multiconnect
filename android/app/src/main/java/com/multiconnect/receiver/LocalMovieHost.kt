package com.multiconnect.receiver

import android.content.Context
import android.media.MediaCodec
import android.media.MediaExtractor
import android.media.MediaFormat
import android.net.Uri
import android.view.Surface
import java.util.concurrent.atomic.AtomicBoolean
import kotlin.concurrent.thread

/**
 * Local MP4/MKV/WebM movie playback engine using `MediaExtractor` + `MediaCodec` + `Surface`
 * with a monotonic deadline scheduler (`releaseOutputBuffer(index, renderTimestampNs)`)
 * and 350 ms prebuffer offset for synchronized room audio alignment.
 */
class LocalMovieHost(
    private val context: Context,
    private val surface: Surface,
    private val onError: (String) -> Unit
) {
    companion object {
        private const val PREBUFFER_NS = 350_000_000L // 350 ms room prebuffer
        private const val DEQUEUE_TIMEOUT_US = 10_000L
    }

    private val running = AtomicBoolean(false)
    private var playbackThread: Thread? = null

    fun start(uri: Uri) {
        if (running.getAndSet(true)) return
        playbackThread = thread(name = "mc-local-movie", isDaemon = true) {
            runDecoderLoop(uri)
        }
    }

    fun stop() {
        running.set(false)
        playbackThread?.join(500)
        playbackThread = null
    }

    private fun runDecoderLoop(uri: Uri) {
        val extractor = MediaExtractor()
        var videoCodec: MediaCodec? = null
        try {
            extractor.setDataSource(context, uri, null)
            val videoTrackIdx = selectTrack(extractor, "video/")
            if (videoTrackIdx < 0) {
                onError("No supported video track found in selected file")
                return
            }

            extractor.selectTrack(videoTrackIdx)
            val format = extractor.getTrackFormat(videoTrackIdx)
            val mime = format.getString(MediaFormat.KEY_MIME)
                ?: throw IllegalStateException("Missing MIME type on video track")

            val codec = MediaCodec.createDecoderByType(mime)
            videoCodec = codec
            codec.configure(format, surface, null, 0)
            codec.start()

            val bufferInfo = MediaCodec.BufferInfo()
            var inputEos = false
            var outputEos = false
            var basePtsUs = -1L
            var baseWallNs = -1L

            while (running.get() && !outputEos) {
                if (!inputEos) {
                    val inIdx = codec.dequeueInputBuffer(DEQUEUE_TIMEOUT_US)
                    if (inIdx >= 0) {
                        val inBuf = codec.getInputBuffer(inIdx)
                        if (inBuf != null) {
                            val sampleSize = extractor.readSampleData(inBuf, 0)
                            if (sampleSize < 0) {
                                codec.queueInputBuffer(
                                    inIdx,
                                    0,
                                    0,
                                    0L,
                                    MediaCodec.BUFFER_FLAG_END_OF_STREAM
                                )
                                inputEos = true
                            } else {
                                codec.queueInputBuffer(
                                    inIdx,
                                    0,
                                    sampleSize,
                                    extractor.sampleTime,
                                    0
                                )
                                extractor.advance()
                            }
                        }
                    }
                }

                val outIdx = codec.dequeueOutputBuffer(bufferInfo, DEQUEUE_TIMEOUT_US)
                if (outIdx >= 0) {
                    if ((bufferInfo.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0) {
                        outputEos = true
                    }

                    if (basePtsUs < 0L) {
                        basePtsUs = bufferInfo.presentationTimeUs
                        baseWallNs = System.nanoTime() + PREBUFFER_NS
                    }

                    val ptsDeltaNs = (bufferInfo.presentationTimeUs - basePtsUs) * 1_000L
                    val deadlineNs = baseWallNs + ptsDeltaNs
                    val nowNs = System.nanoTime()
                    val sleepMs = (deadlineNs - nowNs - 5_000_000L) / 1_000_000L
                    if (sleepMs > 0) {
                        Thread.sleep(sleepMs)
                    }

                    val render = bufferInfo.size > 0
                    if (render) {
                        codec.releaseOutputBuffer(outIdx, deadlineNs)
                    } else {
                        codec.releaseOutputBuffer(outIdx, false)
                    }
                }
            }
        } catch (t: Throwable) {
            if (running.get()) {
                onError("Local movie playback failed: ${t.message ?: "codec error"}")
            }
        } finally {
            runCatching { videoCodec?.stop() }
            runCatching { videoCodec?.release() }
            runCatching { extractor.release() }
            running.set(false)
        }
    }

    private fun selectTrack(extractor: MediaExtractor, mimePrefix: String): Int {
        for (i in 0 until extractor.trackCount) {
            val fmt = extractor.getTrackFormat(i)
            val mime = fmt.getString(MediaFormat.KEY_MIME) ?: continue
            if (mime.startsWith(mimePrefix)) return i
        }
        return -1
    }
}
