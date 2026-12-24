package com.multiconnect.receiver

import android.Manifest
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.media.projection.MediaProjectionManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.view.SurfaceHolder
import android.view.View
import android.widget.Button
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.TextView
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.ImageProxy
import androidx.camera.core.Preview
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.core.content.ContextCompat
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat
import com.google.zxing.BinaryBitmap
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeReader
import java.util.concurrent.ExecutorService
import java.util.concurrent.Executors

class MainActivity : AppCompatActivity() {

    private enum class Screen { HOME, JOIN, GUEST_PLAYING, LOCAL_MOVIE }

    private lateinit var recoveryBanner: LinearLayout
    private lateinit var recoveryBannerText: TextView
    private lateinit var homeContainer: LinearLayout
    private lateinit var joinContainer: LinearLayout
    private lateinit var guestPlayingContainer: LinearLayout
    private lateinit var localMovieContainer: LinearLayout

    private lateinit var qrPreviewView: PreviewView
    private lateinit var editJoinCode: EditText
    private lateinit var joinErrorText: TextView
    private lateinit var textSpeakerSlot: TextView
    private lateinit var textHostName: TextView
    private lateinit var textGuestStatus: TextView
    private lateinit var btnMuteToggle: Button
    private lateinit var movieSurfaceView: android.view.SurfaceView

    private var cameraExecutor: ExecutorService? = null
    private var localMovieHost: LocalMovieHost? = null
    private var isMuted = false
    private var currentHostName = "Host"

    private val receiverStateReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            if (intent == null) return
            if (intent.getBooleanExtra(ReceiverService.EXTRA_LEFT, false)) {
                showScreen(Screen.HOME)
                return
            }
            if (intent.getBooleanExtra(ReceiverService.EXTRA_CONNECTED, false)) {
                showScreen(Screen.GUEST_PLAYING)
                textGuestStatus.text = "Connected · waiting for audio"
                return
            }
            if (intent.getBooleanExtra(ReceiverService.EXTRA_AUDIO_ACTIVE, false)) {
                textGuestStatus.text = getString(R.string.guest_status_playing)
                return
            }
            intent.getStringExtra(ReceiverService.EXTRA_CONNECTION_ERROR)?.let { msg ->
                showScreen(Screen.JOIN)
                showRecoveryBanner(msg)
                return
            }
            if (intent.hasExtra(ReceiverService.EXTRA_IS_MUTED)) {
                isMuted = intent.getBooleanExtra(ReceiverService.EXTRA_IS_MUTED, false)
                updateMuteUi()
            }
            intent.getStringExtra(ReceiverService.EXTRA_RECOVERY_MSG)?.let { msg ->
                showRecoveryBanner(msg)
            }
        }
    }

    private val captureErrorReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            val msg = intent?.getStringExtra(ExternalCaptureService.EXTRA_ERROR_MESSAGE)
                ?: getString(R.string.capture_denied_error)
            showRecoveryBanner(msg)
        }
    }

    private val mediaProjectionLauncher =
        registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { result ->
            if (result.resultCode == RESULT_OK && result.data != null) {
                val svcIntent = Intent(this, ExternalCaptureService::class.java).apply {
                    action = ExternalCaptureService.ACTION_START_CAPTURE
                    putExtra(ExternalCaptureService.EXTRA_RESULT_CODE, result.resultCode)
                    putExtra(ExternalCaptureService.EXTRA_RESULT_DATA, result.data)
                }
                ContextCompat.startForegroundService(this, svcIntent)
                showRecoveryBanner(getString(R.string.external_capture_active))
            } else {
                showRecoveryBanner(getString(R.string.capture_denied_error))
            }
        }

    private val openMovieLauncher =
        registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri: Uri? ->
            if (uri != null) {
                startLocalMovie(uri)
            }
        }

    private val cameraPermissionLauncher =
        registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
            if (granted) startQrCamera()
        }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_main)

        val rootScroll = findViewById<View>(R.id.rootScroll)
        val basePad = (16 * resources.displayMetrics.density).toInt()
        ViewCompat.setOnApplyWindowInsetsListener(rootScroll) { v, windowInsets ->
            val insets = windowInsets.getInsets(
                WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.displayCutout()
            )
            v.setPadding(
                insets.left + basePad,
                insets.top + basePad,
                insets.right + basePad,
                insets.bottom + basePad
            )
            windowInsets
        }

        recoveryBanner = findViewById(R.id.recoveryBanner)
        recoveryBannerText = findViewById(R.id.recoveryBannerText)
        homeContainer = findViewById(R.id.homeContainer)
        joinContainer = findViewById(R.id.joinContainer)
        guestPlayingContainer = findViewById(R.id.guestPlayingContainer)
        localMovieContainer = findViewById(R.id.localMovieContainer)

        qrPreviewView = findViewById(R.id.qrPreviewView)
        editJoinCode = findViewById(R.id.editJoinCode)
        joinErrorText = findViewById(R.id.joinErrorText)
        textSpeakerSlot = findViewById(R.id.textSpeakerSlot)
        textHostName = findViewById(R.id.textHostName)
        textGuestStatus = findViewById(R.id.textGuestStatus)
        btnMuteToggle = findViewById(R.id.btnMuteToggle)
        movieSurfaceView = findViewById(R.id.movieSurfaceView)

        findViewById<Button>(R.id.btnDismissRecovery).setOnClickListener {
            recoveryBanner.visibility = View.GONE
        }

        findViewById<Button>(R.id.btnJoinRoom).setOnClickListener {
            showScreen(Screen.JOIN)
            ensureCameraAndStartQr()
        }

        findViewById<Button>(R.id.btnShareWatching).setOnClickListener {
            if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q) {
                showRecoveryBanner(getString(R.string.capture_denied_error))
            } else {
                val mgr = getSystemService(Context.MEDIA_PROJECTION_SERVICE) as MediaProjectionManager
                mediaProjectionLauncher.launch(mgr.createScreenCaptureIntent())
            }
        }

        findViewById<Button>(R.id.btnOpenMovie).setOnClickListener {
            openMovieLauncher.launch(arrayOf("video/mp4", "video/x-matroska", "video/webm"))
        }

        findViewById<Button>(R.id.btnJoinBack).setOnClickListener {
            showScreen(Screen.HOME)
        }

        findViewById<Button>(R.id.btnJoinConnect).setOnClickListener {
            val raw = editJoinCode.text.toString().trim()
            if (raw.startsWith("MC1|")) {
                handleQrPayload(raw)
            } else {
                val digits = raw.filter { it.isDigit() }
                if (digits.length != 8) {
                    joinErrorText.text = "Enter an 8-digit code (e.g. 1234-5678) or scan a host QR."
                    joinErrorText.visibility = View.VISIBLE
                } else {
                    joinErrorText.text = "A code alone cannot locate a room yet. Scan the host QR code while both devices are on the same Wi-Fi."
                    joinErrorText.visibility = View.VISIBLE
                }
            }
        }

        btnMuteToggle.setOnClickListener {
            val intent = Intent(this, ReceiverService::class.java).apply {
                action = ReceiverService.ACTION_TOGGLE_MUTE
                putExtra(ReceiverService.EXTRA_HOST_NAME, currentHostName)
            }
            startService(intent)
        }

        findViewById<Button>(R.id.btnLeaveRoom).setOnClickListener {
            val intent = Intent(this, ReceiverService::class.java).apply {
                action = ReceiverService.ACTION_LEAVE
            }
            startService(intent)
            showScreen(Screen.HOME)
        }

        findViewById<Button>(R.id.btnStopMovie).setOnClickListener {
            localMovieHost?.stop()
            localMovieHost = null
            showScreen(Screen.HOME)
        }

        val stateFilter = IntentFilter(ReceiverService.BROADCAST_STATE)
        val capFilter = IntentFilter(ExternalCaptureService.BROADCAST_CAPTURE_ERROR)
        ContextCompat.registerReceiver(
            this,
            receiverStateReceiver,
            stateFilter,
            ContextCompat.RECEIVER_NOT_EXPORTED
        )
        ContextCompat.registerReceiver(
            this,
            captureErrorReceiver,
            capFilter,
            ContextCompat.RECEIVER_NOT_EXPORTED
        )
    }

    private fun showScreen(screen: Screen) {
        homeContainer.visibility = if (screen == Screen.HOME) View.VISIBLE else View.GONE
        joinContainer.visibility = if (screen == Screen.JOIN) View.VISIBLE else View.GONE
        guestPlayingContainer.visibility =
            if (screen == Screen.GUEST_PLAYING) View.VISIBLE else View.GONE
        localMovieContainer.visibility =
            if (screen == Screen.LOCAL_MOVIE) View.VISIBLE else View.GONE
    }

    private fun showRecoveryBanner(message: String) {
        recoveryBannerText.text = message
        recoveryBanner.visibility = View.VISIBLE
    }

    private fun ensureCameraAndStartQr() {
        if (ContextCompat.checkSelfPermission(this, Manifest.permission.CAMERA) ==
            PackageManager.PERMISSION_GRANTED
        ) {
            startQrCamera()
        } else {
            cameraPermissionLauncher.launch(Manifest.permission.CAMERA)
        }
    }

    private fun startQrCamera() {
        if (cameraExecutor == null) {
            cameraExecutor = Executors.newSingleThreadExecutor()
        }
        val future = ProcessCameraProvider.getInstance(this)
        future.addListener({
            val provider = future.get()
            val preview = Preview.Builder().build().also {
                it.surfaceProvider = qrPreviewView.surfaceProvider
            }
            val reader = QRCodeReader()
            val analysis = ImageAnalysis.Builder()
                .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
                .build()
                .also { imageAnalysis ->
                    imageAnalysis.setAnalyzer(cameraExecutor!!) { proxy ->
                        decodeQrFrame(proxy, reader)
                    }
                }
            runCatching {
                provider.unbindAll()
                provider.bindToLifecycle(this, CameraSelector.DEFAULT_BACK_CAMERA, preview, analysis)
            }
        }, ContextCompat.getMainExecutor(this))
    }

    private fun decodeQrFrame(image: ImageProxy, reader: QRCodeReader) {
        try {
            val plane = image.planes.firstOrNull() ?: return
            val bytes = ByteArray(plane.buffer.remaining())
            plane.buffer.get(bytes)
            val source = PlanarYUVLuminanceSource(
                bytes,
                image.width,
                image.height,
                0,
                0,
                image.width,
                image.height,
                false
            )
            val bitmap = BinaryBitmap(HybridBinarizer(source))
            val result = reader.decode(bitmap)
            runOnUiThread { handleQrPayload(result.text) }
        } catch (_: Throwable) {
            // No QR in frame; ignore
        } finally {
            reader.reset()
            image.close()
        }
    }

    private fun handleQrPayload(raw: String) {
        val parsed = NativeBridge.parseQrInvite(raw)
        if (!parsed.ok) {
            joinErrorText.text = parsed.error ?: "Invalid or expired MultiConnect QR code"
            joinErrorText.visibility = View.VISIBLE
            return
        }
        joinErrorText.visibility = View.GONE
        startGuestSession(parsed.addr, parsed.fingerprintHex, parsed.roomIdHex, parsed.code, parsed.hostName)
    }

    private fun startGuestSession(addr: String, fp: String, roomIdHex: String, code: String, hostName: String) {
        if (!NativeBridge.isNativeLoaded) {
            showRecoveryBanner(NativeBridge.unavailableReason()!!)
            return
        }
        currentHostName = hostName
        textSpeakerSlot.text = getString(R.string.guest_slot_default)
        textHostName.text = hostName
        isMuted = false
        updateMuteUi()
        val svcIntent = Intent(this, ReceiverService::class.java).apply {
            action = ReceiverService.ACTION_START
            putExtra(ReceiverService.EXTRA_ADDR, addr)
            putExtra(ReceiverService.EXTRA_FINGERPRINT, fp)
            putExtra(ReceiverService.EXTRA_ROOM_ID, roomIdHex)
            putExtra(ReceiverService.EXTRA_CODE, code)
            putExtra(ReceiverService.EXTRA_HOST_NAME, hostName)
            putExtra(ReceiverService.EXTRA_EPOCH, 1L)
        }
        ContextCompat.startForegroundService(this, svcIntent)
    }

    private fun updateMuteUi() {
        btnMuteToggle.text =
            if (isMuted) getString(R.string.action_unmute) else getString(R.string.action_mute)
        textGuestStatus.text =
            if (isMuted) getString(R.string.guest_status_muted) else getString(R.string.guest_status_playing)
    }

    private fun startLocalMovie(uri: Uri) {
        showScreen(Screen.LOCAL_MOVIE)
        val holder = movieSurfaceView.holder
        val launch = {
            localMovieHost?.stop()
            val host = LocalMovieHost(this, holder.surface) { err ->
                runOnUiThread { showRecoveryBanner(err) }
            }
            localMovieHost = host
            host.start(uri)
        }
        if (holder.surface.isValid) {
            launch()
        } else {
            holder.addCallback(object : SurfaceHolder.Callback {
                override fun surfaceCreated(h: SurfaceHolder) {
                    h.removeCallback(this)
                    launch()
                }
                override fun surfaceChanged(h: SurfaceHolder, f: Int, w: Int, height: Int) {}
                override fun surfaceDestroyed(h: SurfaceHolder) {
                    localMovieHost?.stop()
                }
            })
        }
    }

    override fun onDestroy() {
        localMovieHost?.stop()
        cameraExecutor?.shutdownNow()
        runCatching { unregisterReceiver(receiverStateReceiver) }
        runCatching { unregisterReceiver(captureErrorReceiver) }
        super.onDestroy()
    }
}
