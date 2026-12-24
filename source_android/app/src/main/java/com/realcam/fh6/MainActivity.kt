package com.realcam.fh6

import android.Manifest
import android.annotation.SuppressLint
import android.content.Context
import android.content.Intent
import android.content.pm.ActivityInfo
import android.content.pm.PackageManager
import android.content.res.Configuration
import android.graphics.BitmapFactory
import android.graphics.Color
import android.hardware.Sensor
import android.hardware.SensorEvent
import android.hardware.SensorEventListener
import android.hardware.SensorManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.os.Handler
import android.os.Looper
import android.provider.Settings
import android.view.HapticFeedbackConstants
import android.view.MotionEvent
import android.view.ScaleGestureDetector
import android.view.Surface
import android.view.View
import android.view.WindowManager
import android.widget.Button
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.SeekBar
import android.widget.TextView
import android.widget.Toast
import androidx.appcompat.app.AppCompatActivity
import androidx.core.app.ActivityCompat
import androidx.core.content.ContextCompat
import androidx.core.content.FileProvider
import androidx.core.content.pm.PackageInfoCompat
import org.json.JSONObject
import java.io.BufferedInputStream
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.FileOutputStream
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.HttpURLConnection
import java.net.InetAddress
import java.net.URL
import java.nio.ByteBuffer
import java.util.concurrent.Executors
import kotlin.math.abs

class MainActivity : AppCompatActivity(), SensorEventListener {

    private val currentVersionCode = 63
    private lateinit var sensorManager: SensorManager
    private var gyroSensor: Sensor? = null
    private var gameRotSensor: Sensor? = null
    private var linearAccelSensor: Sensor? = null
    private var stepDetectorSensor: Sensor? = null
    private lateinit var phoneRecorder: PhoneVideoRecorder
    private lateinit var arTracker: Ar6DofTracker
    private val stepWalkDetector = StepWalkDetector()
    private val audioPlayer = AudioStreamPlayer()

    private lateinit var h264View: H264SurfaceView
    private lateinit var viewfinderImage: MjpegView
    private lateinit var viewfinderOverlay: ViewfinderOverlay
    private lateinit var touchLookPad: View
    private lateinit var toastLabel: TextView

    private lateinit var ipInput: EditText
    private lateinit var invertBtn: Button
    private lateinit var updateBtn: Button
    private lateinit var statusDot: View
    private lateinit var topPanel: LinearLayout

    private lateinit var btnHud: Button
    private lateinit var btnAr: Button
    private lateinit var arStudioBar: LinearLayout
    private lateinit var btnArMode: Button
    private lateinit var btnArRecPath: Button
    private lateinit var btnArPlayPath: Button
    private var arSpotIndex = 0
    private lateinit var btnGyro: Button
    private lateinit var btnLive: Button
    private lateinit var btnRecenter: Button
    private lateinit var btnZoomOut: Button
    private lateinit var btnZoomIn: Button
    private lateinit var btnTrack: Button
    private lateinit var btnShootPreset: Button
    private lateinit var btnWalkMode: Button
    private lateinit var btnSteady: Button
    private lateinit var btnRoll: Button
    private lateinit var btnHeightDown: Button
    private lateinit var btnHeightUp: Button
    private lateinit var shutterBtn: FrameLayout
    private lateinit var shutterInner: View
    private lateinit var recBadge: TextView

    private lateinit var modeCar: TextView
    private lateinit var modeFree: TextView
    private lateinit var modeChase: TextView
    private lateinit var modeDrone: TextView
    private lateinit var modeHead: TextView
    private lateinit var modePassenger: TextView

    private lateinit var walkJoystick: WalkJoystickView

    private var gyroEnabled = false
    private var arEnabled = false
    private var arAutoStarted = false
    private var lastGyroNs = 0L
    private var hasWorldRot = false
    private val lastQuat = FloatArray(4)
    private val currQuat = FloatArray(4)
    private val refQuat = FloatArray(4)
    private var hasRefQuat = false
    private val rawRotMat = FloatArray(9)
    private val worldOrient = FloatArray(3)
    private var pendingYawDeg = 0f
    private var pendingPitchDeg = 0f
    private var lastGyroSendNs = 0L
    private var invertY = true
    private var gridEnabled = true
    private var keepAwake = true
    private var orientMode = "auto"
    private var gyroScale = 1.0f
    private var streamActive = true
    private var trackMode = false
    private var steadyMode = false
    private var rollMode = false
    private var opentrackEnabled = false
    private var usbTcpSocket: java.net.Socket? = null
    private var usbTcpOut: java.io.OutputStream? = null
    private var wifiLock: android.net.wifi.WifiManager.WifiLock? = null
    private var useH264 = true
    private var streamRes = "2K"
    private var streamFps = 60
    private var isRecording = false
    private var recSeconds = 0
    private var lastRecToggleMs = 0L
    @Volatile
    private var pcConnected = false
    @Volatile
    private var discoveryRunning = false
    private var discoveryThread: Thread? = null
    private var recTarget = "PHONE" // PHONE, PC, BOTH
    private var shootPreset = "HANDHELD" // CINEMATIC, DRIFT, HANDHELD
    private var phoneRecDirLabel = "Movies/denz"
    private var pcIp = "192.168.1.5"
    private var pcAddress: InetAddress? = null

    private val udpSocket = DatagramSocket()
    private val udpExecutor = Executors.newSingleThreadExecutor()
    private val walkExecutor = Executors.newSingleThreadExecutor()
    private val netExecutor = Executors.newCachedThreadPool()
    private val mainHandler = Handler(Looper.getMainLooper())

    @Volatile
    private var streamThreadRunning = false
    private var streamThread: Thread? = null

    private var lastTouchX = 0f
    private var lastTouchY = 0f
    private var lastWalkSentMs = 0L
    private var walkSeq = 0
    private var walkModeActive = false
    private var walkSourceMode = "HYBRID" // HYBRID, AR, STEP, OFF

    private val recTimerRunnable = object : Runnable {
        override fun run() {
            if (!isRecording) return
            recSeconds++
            val m = recSeconds / 60
            val s = recSeconds % 60
            recBadge.text = String.format("● %02d:%02d", m, s)
            mainHandler.postDelayed(this, 1000L)
        }
    }

    private val stateSyncRunnable = object : Runnable {
        override fun run() {
            stepWalkDetector.tickIdleTimeout()
            updateStepDetectorActiveState()
            netExecutor.execute {
                try {
                    val conn = URL("http://$pcIp:5000/state").openConnection() as HttpURLConnection
                    conn.connectTimeout = 1200
                    conn.readTimeout = 1200
                    val st = JSONObject(conn.inputStream.bufferedReader().readText())
                    runOnUiThread {
                        statusDot.setBackgroundColor(Color.parseColor("#2E6B72"))
                        applyState(st)
                    }
                } catch (_: Exception) {}
            }
            mainHandler.postDelayed(this, 1000L)
        }
    }

    @SuppressLint("ClickableViewAccessibility")
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
        enableImmersiveMode()
        setContentView(R.layout.activity_main)

        val prefs = getSharedPreferences("fh6_realcam", Context.MODE_PRIVATE)
        pcIp = prefs.getString("pc_ip", "192.168.1.5") ?: "192.168.1.5"
        invertY = prefs.getBoolean("invert_y", true)
        gridEnabled = prefs.getBoolean("grid_on", true)
        keepAwake = prefs.getBoolean("keep_awake", true)
        orientMode = prefs.getString("orient_mode", "auto") ?: "auto"
        walkSourceMode = prefs.getString("walk_source_mode", "HYBRID") ?: "HYBRID"
        recTarget = prefs.getString("rec_target", "PHONE") ?: "PHONE"
        val savedTreeStr = prefs.getString("phone_rec_tree_uri", null)
        if (!savedTreeStr.isNullOrEmpty()) {
            try {
                val u = Uri.parse(savedTreeStr)
                h264View.customTreeUri = u
                phoneRecDirLabel = prefs.getString("phone_rec_dir_label", "Custom Folder") ?: "Custom Folder"
                h264View.customFolderLabel = phoneRecDirLabel
            } catch (_: Exception) {}
        }
        applyOrientationMode()
        gyroScale = prefs.getFloat("gyro_scale", 1.0f)
        if (!keepAwake) window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)

        h264View = findViewById(R.id.h264View)
        viewfinderImage = findViewById(R.id.viewfinderImage)
        h264View.hasAudioStream = { audioPlayer.isConnected }
        audioPlayer.onPcmData = { data, len -> h264View.feedAudioPcm(data, len) }
        h264View.onFallbackNeeded = {
            runOnUiThread {
                showToast("RECONNECTING STREAM...")
            }
        }
        viewfinderOverlay = findViewById(R.id.viewfinderOverlay)
        touchLookPad = findViewById(R.id.touchLookPad)
        toastLabel = findViewById(R.id.toastLabel)

        ipInput = findViewById(R.id.ipInput)
        invertBtn = findViewById(R.id.invertBtn)
        updateBtn = findViewById(R.id.updateBtn)
        statusDot = findViewById(R.id.statusDot)
        topPanel = findViewById(R.id.topPanel)

        btnHud = findViewById(R.id.btnHud)
        btnAr = findViewById(R.id.btnAr)
        arStudioBar = findViewById(R.id.arStudioBar)
        btnArMode = findViewById(R.id.btnArMode)
        btnArRecPath = findViewById(R.id.btnArRecPath)
        btnArPlayPath = findViewById(R.id.btnArPlayPath)
        btnGyro = findViewById(R.id.btnGyro)
        btnLive = findViewById(R.id.btnLive)
        btnRecenter = findViewById(R.id.btnRecenter)
        btnZoomOut = findViewById(R.id.btnZoomOut)
        btnZoomIn = findViewById(R.id.btnZoomIn)
        btnTrack = findViewById(R.id.btnTrack)
        btnShootPreset = findViewById(R.id.btnShootPreset)
        btnWalkMode = findViewById(R.id.btnWalkMode)
        btnSteady = findViewById(R.id.btnSteady)
        btnRoll = findViewById(R.id.btnRoll)
        btnHeightDown = findViewById(R.id.btnHeightDown)
        btnHeightUp = findViewById(R.id.btnHeightUp)
        shutterBtn = findViewById(R.id.shutterBtn)
        shutterInner = findViewById(R.id.shutterInner)
        recBadge = findViewById(R.id.recBadge)

        modeCar = findViewById(R.id.modeCar)
        modeFree = findViewById(R.id.modeFree)
        modeChase = findViewById(R.id.modeChase)
        modeDrone = findViewById(R.id.modeDrone)
        modeHead = findViewById(R.id.modeHead)
        modePassenger = findViewById(R.id.modePassenger)

        walkJoystick = findViewById(R.id.walkJoystick)

        ipInput.setText(pcIp)
        updateInvertUi()

        findViewById<Button>(R.id.btnScanQr).setOnClickListener { v ->
            v.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
            if (ContextCompat.checkSelfPermission(this, android.Manifest.permission.CAMERA) != android.content.pm.PackageManager.PERMISSION_GRANTED) {
                ActivityCompat.requestPermissions(this, arrayOf(android.Manifest.permission.CAMERA), 102)
            } else {
                openQrScanner()
            }
        }

        findViewById<Button>(R.id.btnUsbConnect).setOnClickListener { v ->
            v.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
            pcIp = "127.0.0.1"
            ipInput.setText(pcIp)
            prefs.edit().putString("pc_ip", pcIp).apply()
            showToast("CONNECTING VIA USB...")
            connectToPc(pcIp)
        }

        findViewById<Button>(R.id.connectBtn).setOnClickListener { v ->
            v.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
            pcIp = ipInput.text.toString().trim()
            prefs.edit().putString("pc_ip", pcIp).apply()
            connectToPc(pcIp)
        }

        findViewById<LinearLayout>(R.id.centerChevronArea).setOnClickListener {
            topPanel.visibility = if (topPanel.visibility == View.VISIBLE) View.GONE else View.VISIBLE
        }
        findViewById<Button>(R.id.hideBarBtn).setOnClickListener { topPanel.visibility = View.GONE }

        invertBtn.setOnClickListener { v ->
            v.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
            invertY = !invertY
            prefs.edit().putBoolean("invert_y", invertY).apply()
            updateInvertUi()
        }

        updateBtn.setOnClickListener { v ->
            v.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
            downloadAndInstallUpdate()
        }

        btnHud.setOnClickListener { v ->
            v.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
            sendCmd("toggle_hud")
        }

        btnGyro.setOnClickListener { v ->
            v.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
            if (arEnabled) toggleAr()
            toggleGyro()
        }

        btnAr.setOnClickListener { v ->
            v.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
            toggleAr()
        }

        btnLive.setOnClickListener { v ->
            v.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
            streamActive = !streamActive
            btnLive.setTextColor(if (streamActive) Color.parseColor("#F5C542") else Color.parseColor("#9EA5A8"))
            sendCmd("toggle_stream")
            if (streamActive) {
                if (useH264) h264View.startStream(pcIp) else startMjpegStream()
                audioPlayer.start(pcIp)
            } else {
                h264View.stopStream()
                audioPlayer.stop()
                stopMjpegStream()
                viewfinderImage.clearFrame()
            }
            showToast(if (streamActive) "LIVE STREAM ON" else "LIVE STREAM OFF")
        }

        shutterBtn.setOnTouchListener { v, ev ->
            when (ev.actionMasked) {
                MotionEvent.ACTION_DOWN -> v.animate().scaleX(0.92f).scaleY(0.92f).setDuration(75).start()
                MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL -> v.animate().scaleX(1f).scaleY(1f).setDuration(140).start()
            }
            false
        }
        shutterBtn.setOnClickListener { v ->
            v.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
            togglePhoneRecording()
        }

        btnRecenter.setOnClickListener { v ->
            v.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
            hasRefQuat = false
            if (arEnabled) arTracker.recenter()
            if (gyroEnabled) {
                lastGyroNs = 0L
                hasWorldRot = false
                registerActiveSensors()
            }
            sendCmd("recenter")
            showToast("RECENTERED")
        }

        modeCar.setOnClickListener { selectCameraPreset("CAR") }
        modeFree.setOnClickListener { selectCameraPreset("FREE") }
        modeChase.setOnClickListener { selectCameraPreset("CHASE") }
        modeDrone.setOnClickListener { selectCameraPreset("DRONE") }
        modeHead.setOnClickListener { selectCameraPreset("HEAD") }
        modePassenger.setOnClickListener { selectCameraPreset("PASSENGER") }

        btnZoomOut.setOnClickListener { v ->
            v.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
            sendCmd("zoom_out")
        }
        btnZoomIn.setOnClickListener { v ->
            v.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
            sendCmd("zoom_in")
        }

        btnTrack.setOnClickListener { v ->
            v.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
            sendCmd("toggle_track")
        }
        btnShootPreset.setOnClickListener { v ->
            v.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
            shootPreset = when (shootPreset) {
                "CINEMATIC" -> "DRIFT"
                "DRIFT" -> "HANDHELD"
                else -> "CINEMATIC"
            }
            gyroScale = when (shootPreset) {
                "CINEMATIC" -> 0.7f
                "DRIFT" -> 1.4f
                else -> 1.0f
            }
            prefs.edit().putFloat("gyro_scale", gyroScale).apply()
            findViewById<SeekBar>(R.id.seekSens).progress = ((gyroScale - 0.3f) * 10f).toInt().coerceIn(0, 27)
            updateShootPresetUi()
            sendCmd("set_shoot_preset", JSONObject().put("preset", shootPreset))
            showToast("SHOT: $shootPreset")
        }
        btnWalkMode.setOnClickListener { v ->
            v.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
            cycleWalkSourceMode(prefs)
        }
        btnSteady.setOnClickListener { v ->
            v.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
            sendCmd("toggle_steady")
        }
        btnRoll.setOnClickListener { v ->
            v.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
            sendCmd("toggle_roll")
        }
        btnHeightDown.setOnClickListener { v ->
            v.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
            sendCmd("height_down")
        }
        btnHeightUp.setOnClickListener { v ->
            v.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
            sendCmd("height_up")
        }

        // On-screen joystick is ALWAYS active regardless of walkSourceMode
        walkJoystick.onMove = { nx, ny ->
            sendWalkPacket(nx, ny, 0f)
        }

        var pinchAcc = 1.0f
        val scaleDetector = ScaleGestureDetector(this, object : ScaleGestureDetector.SimpleOnScaleGestureListener() {
            override fun onScaleBegin(detector: ScaleGestureDetector): Boolean {
                pinchAcc = 1.0f
                return true
            }
            override fun onScale(detector: ScaleGestureDetector): Boolean {
                pinchAcc *= detector.scaleFactor
                val addr = pcAddress ?: return true
                if (pinchAcc >= 1.07f) {
                    pinchAcc = 1.0f
                    val pkt = ByteBuffer.allocate(8)
                        .put('Z'.code.toByte()).put('O'.code.toByte()).put('M'.code.toByte()).put(0.toByte())
                        .putFloat(1.0f).array()
                    sendSensorPacket(pkt, addr)
                    touchLookPad.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
                } else if (pinchAcc <= 0.93f) {
                    pinchAcc = 1.0f
                    val pkt = ByteBuffer.allocate(8)
                        .put('Z'.code.toByte()).put('O'.code.toByte()).put('M'.code.toByte()).put(0.toByte())
                        .putFloat(-1.0f).array()
                    sendSensorPacket(pkt, addr)
                    touchLookPad.performHapticFeedback(HapticFeedbackConstants.CLOCK_TICK)
                }
                return true
            }
        })

        touchLookPad.setOnTouchListener { _, ev ->
            scaleDetector.onTouchEvent(ev)
            if (ev.pointerCount >= 2 || scaleDetector.isInProgress) {
                lastTouchX = ev.x
                lastTouchY = ev.y
                return@setOnTouchListener true
            }
            when (ev.actionMasked) {
                MotionEvent.ACTION_DOWN -> {
                    lastTouchX = ev.x
                    lastTouchY = ev.y
                    true
                }
                MotionEvent.ACTION_POINTER_UP -> {
                    val remIdx = if (ev.actionIndex == 0) 1 else 0
                    if (remIdx < ev.pointerCount) {
                        lastTouchX = ev.getX(remIdx)
                        lastTouchY = ev.getY(remIdx)
                    }
                    true
                }
                MotionEvent.ACTION_MOVE -> {
                    val dx = (ev.x - lastTouchX) * 0.55f
                    val ySign = if (invertY) -1f else 1f
                    val dy = (ev.y - lastTouchY) * 0.55f * ySign
                    lastTouchX = ev.x
                    lastTouchY = ev.y
                    val addr = pcAddress
                    if (addr != null && (abs(dx) > 0.15f || abs(dy) > 0.15f)) {
                        val pkt = ByteBuffer.allocate(8).putFloat(dx).putFloat(dy).array()
                        sendSensorPacket(pkt, addr)
                    }
                    true
                }
                else -> false
            }
        }

        sensorManager = getSystemService(Context.SENSOR_SERVICE) as SensorManager
        gyroSensor = sensorManager.getDefaultSensor(Sensor.TYPE_GYROSCOPE)
        gameRotSensor = sensorManager.getDefaultSensor(Sensor.TYPE_GAME_ROTATION_VECTOR)
        linearAccelSensor = sensorManager.getDefaultSensor(Sensor.TYPE_LINEAR_ACCELERATION)
        stepDetectorSensor = sensorManager.getDefaultSensor(Sensor.TYPE_STEP_DETECTOR)
        phoneRecorder = PhoneVideoRecorder(this)
        stepWalkDetector.onWalkVector = { vx, vy ->
            sendWalkPacket(vx, vy, 0f)
        }
        arTracker = Ar6DofTracker(this).apply {
            getDisplayRotation = {
                @Suppress("DEPRECATION")
                windowManager.defaultDisplay.rotation
            }
            onStatus = { msg -> runOnUiThread { showToast(msg) } }
            onHudUpdate = { mode, rollDeg, pitchDeg, distM, pathState ->
                viewfinderOverlay.updateArHud(mode, rollDeg, pitchDeg, distM, pathState)
            }
            onPoseDelta = { vx, vy, vz, dyawDeg, dpitchDeg ->
                updateStepDetectorActiveState()
                val addr = pcAddress
                if (addr != null) {
                    val ySign = if (invertY) -1f else 1f
                    // Prefer ARCore visual-inertial rotation when AR is tracking (zero yaw drift)
                    val outYaw = dyawDeg * gyroScale
                    val outPitch = dpitchDeg * ySign * gyroScale
                    val allowArWalk = (walkSourceMode == "HYBRID" || walkSourceMode == "AR")
                    val outVx = if (allowArWalk) vx else 0f
                    val outVy = if (allowArWalk) vy else 0f
                    val outVz = if (allowArWalk) vz else 0f
                    val pkt = ByteBuffer.allocate(24)
                        .put('A'.code.toByte()).put('R'.code.toByte()).put('6'.code.toByte()).put(0.toByte())
                        .putFloat(outVx)
                        .putFloat(outVy)
                        .putFloat(outVz)
                        .putFloat(outYaw)
                        .putFloat(outPitch)
                        .array()
                    sendSensorPacket(pkt, addr)
                }
            }
        }
        updateWalkSourceUi()
        updateStepDetectorActiveState()

        setupSettingsModal(prefs)

        btnArMode.setOnClickListener { v ->
            v.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
            val m = arTracker.cycleMode()
            btnArMode.text = m.label
        }
        findViewById<Button>(R.id.btnArAnchor).setOnClickListener { v ->
            v.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
            arTracker.setAnchorHere()
        }
        btnArRecPath.setOnClickListener { v ->
            v.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
            val rec = arTracker.togglePathRecord()
            btnArRecPath.setTextColor(if (rec) Color.parseColor("#FF3B30") else Color.WHITE)
        }
        btnArPlayPath.setOnClickListener { v ->
            v.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
            val playing = arTracker.togglePathPlay()
            btnArPlayPath.setTextColor(if (playing) Color.parseColor("#F5C542") else Color.WHITE)
        }
        findViewById<Button>(R.id.btnArSpot).setOnClickListener { v ->
            v.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
            val msg = arTracker.saveOrInspectSpot(arSpotIndex)
            arSpotIndex = (arSpotIndex + 1) % 3
            showToast(msg)
        }

        connectToPc(pcIp)
        startDiscoveryListener()
    }

    private fun startDiscoveryListener() {
        if (discoveryRunning) return
        discoveryRunning = true
        discoveryThread = Thread {
            var sock: DatagramSocket? = null
            try {
                sock = DatagramSocket(null).apply {
                    reuseAddress = true
                    bind(java.net.InetSocketAddress(5010))
                    soTimeout = 1500
                }
                val buf = ByteArray(128)
                val pkt = DatagramPacket(buf, buf.size)
                var lastAutoConnectMs = 0L
                while (discoveryRunning) {
                    try {
                        sock.receive(pkt)
                        val msg = String(pkt.data, 0, pkt.length, Charsets.UTF_8).trim()
                        if (msg.startsWith("DENZ_PC|")) {
                            val parts = msg.split("|")
                            val foundIp = parts.getOrNull(1)?.trim() ?: continue
                            val now = System.currentTimeMillis()
                            if (foundIp.isNotEmpty() && !pcConnected && pcIp != "127.0.0.1" && (now - lastAutoConnectMs > 2500L)) {
                                lastAutoConnectMs = now
                                runOnUiThread {
                                    pcIp = foundIp
                                    ipInput.setText(foundIp)
                                    getSharedPreferences("fh6_realcam", Context.MODE_PRIVATE)
                                        .edit().putString("pc_ip", foundIp).apply()
                                    showToast("FOUND PC: $foundIp")
                                    connectToPc(foundIp)
                                }
                            }
                        }
                    } catch (_: java.net.SocketTimeoutException) {
                    } catch (_: Exception) {
                        break
                    }
                }
            } catch (_: Exception) {
            } finally {
                try { sock?.close() } catch (_: Exception) {}
                discoveryRunning = false
            }
        }.apply { isDaemon = true; start() }
    }

    private fun setupSettingsModal(prefs: android.content.SharedPreferences) {
        val settingsModal = findViewById<FrameLayout>(R.id.settingsModal)
        val btnSettings = findViewById<Button>(R.id.btnSettings)
        val btnClose = findViewById<Button>(R.id.btnCloseSettings)
        val btnSetInvert = findViewById<Button>(R.id.btnSetInvert)
        val btnSetGrid = findViewById<Button>(R.id.btnSetGrid)
        val btnSetAwake = findViewById<Button>(R.id.btnSetAwake)
        val btnSetUpdate = findViewById<Button>(R.id.btnSetUpdate)
        val btnSetOrient = findViewById<Button>(R.id.btnSetOrient)
        val btnSetMotionWalk = findViewById<Button>(R.id.btnSetMotionWalk)
        val btnSetRecTarget = findViewById<Button>(R.id.btnSetRecTarget)
        val btnSetPhoneDir = findViewById<Button>(R.id.btnSetPhoneDir)
        val btnRes720 = findViewById<Button>(R.id.btnRes720)
        val btnRes1080 = findViewById<Button>(R.id.btnRes1080)
        val btnRes2K = findViewById<Button>(R.id.btnRes2K)
        val btnFps30 = findViewById<Button>(R.id.btnFps30)
        val btnFps60 = findViewById<Button>(R.id.btnFps60)
        val btnFps120 = findViewById<Button>(R.id.btnFps120)
        val seekSens = findViewById<SeekBar>(R.id.seekSens)
        val seekSmooth = findViewById<SeekBar>(R.id.seekSmooth)
        val lblSens = findViewById<TextView>(R.id.lblSensVal)
        val lblSmooth = findViewById<TextView>(R.id.lblSmoothVal)

        fun refreshLabels() {
            btnSetInvert.text = if (invertY) "INV Y: ON" else "INV Y: OFF"
            btnSetInvert.setTextColor(if (invertY) Color.parseColor("#F5C542") else Color.parseColor("#9EA5A8"))
            btnSetGrid.text = if (gridEnabled) "GRID: ON" else "GRID: OFF"
            btnSetGrid.setTextColor(if (gridEnabled) Color.parseColor("#F5C542") else Color.parseColor("#9EA5A8"))
            viewfinderOverlay.visibility = if (gridEnabled) View.VISIBLE else View.GONE
            btnSetAwake.text = if (keepAwake) "KEEP AWAKE: ON" else "KEEP AWAKE: OFF"
            btnSetAwake.setTextColor(if (keepAwake) Color.parseColor("#F5C542") else Color.parseColor("#9EA5A8"))
            btnSetOrient.text = when (orientMode) {
                "portrait" -> "ROTATION: VERTICAL ONLY"
                "landscape" -> "ROTATION: HORIZONTAL ONLY"
                else -> "ROTATION: AUTO (VERT / HORIZ)"
            }
            val amber = Color.parseColor("#F5C542")
            val muted = Color.parseColor("#9EA5A8")
            btnRes720.setTextColor(if (streamRes == "720P") amber else muted)
            btnRes1080.setTextColor(if (streamRes == "1080P") amber else muted)
            btnRes2K.setTextColor(if (streamRes == "2K") amber else muted)
            btnFps30.setTextColor(if (streamFps == 30) amber else muted)
            btnFps60.setTextColor(if (streamFps == 60) amber else muted)
            btnFps120.setTextColor(if (streamFps == 120) amber else muted)
            btnSetMotionWalk.text = "WALK SOURCE: $walkSourceMode"
            btnSetMotionWalk.setTextColor(if (walkSourceMode != "OFF") amber else muted)
            btnSetRecTarget.text = "RECORD TO: $recTarget"
            btnSetRecTarget.setTextColor(amber)
            btnSetPhoneDir.text = "PHONE FOLDER: $phoneRecDirLabel"
            btnSetPhoneDir.setTextColor(if (h264View.customTreeUri != null) amber else muted)
        }

        val savedSmooth = prefs.getInt("gyro_smooth", 30)
        seekSens.progress = ((gyroScale - 0.3f) * 10f).toInt().coerceIn(0, 27)
        seekSmooth.progress = savedSmooth.coerceIn(0, 80)
        lblSens.text = String.format("GYRO SENSITIVITY: %.1fx", gyroScale)
        lblSmooth.text = "GYRO SMOOTHING: $savedSmooth%"
        refreshLabels()

        btnSettings.setOnClickListener {
            settingsModal.visibility = View.VISIBLE
        }
        btnClose.setOnClickListener {
            settingsModal.visibility = View.GONE
        }

        btnSetInvert.setOnClickListener {
            invertY = !invertY
            prefs.edit().putBoolean("invert_y", invertY).apply()
            updateInvertUi()
            refreshLabels()
        }

        btnSetGrid.setOnClickListener {
            gridEnabled = !gridEnabled
            prefs.edit().putBoolean("grid_on", gridEnabled).apply()
            refreshLabels()
        }

        btnSetAwake.setOnClickListener {
            keepAwake = !keepAwake
            prefs.edit().putBoolean("keep_awake", keepAwake).apply()
            if (keepAwake) window.addFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            else window.clearFlags(WindowManager.LayoutParams.FLAG_KEEP_SCREEN_ON)
            refreshLabels()
        }

        btnSetUpdate.setOnClickListener {
            settingsModal.visibility = View.GONE
            downloadAndInstallUpdate()
        }

        btnSetMotionWalk.setOnClickListener {
            cycleWalkSourceMode(prefs)
            refreshLabels()
        }

        btnSetRecTarget.setOnClickListener {
            recTarget = when (recTarget) {
                "PHONE" -> "PC"
                "PC" -> "BOTH"
                else -> "PHONE"
            }
            prefs.edit().putString("rec_target", recTarget).apply()
            refreshLabels()
            showToast("RECORD SAVE TARGET: $recTarget")
        }

        btnSetPhoneDir.setOnClickListener {
            @Suppress("DEPRECATION")
            startActivityForResult(Intent(Intent.ACTION_OPEN_DOCUMENT_TREE), 103)
        }
        btnSetPhoneDir.setOnLongClickListener {
            h264View.customTreeUri = null
            phoneRecDirLabel = "Movies/denz"
            h264View.customFolderLabel = phoneRecDirLabel
            prefs.edit().remove("phone_rec_tree_uri").remove("phone_rec_dir_label").apply()
            refreshLabels()
            showToast("PHONE FOLDER RESET: Movies/denz")
            true
        }

        btnSetOrient.setOnClickListener {
            orientMode = when (orientMode) {
                "auto" -> "portrait"
                "portrait" -> "landscape"
                else -> "auto"
            }
            prefs.edit().putString("orient_mode", orientMode).apply()
            applyOrientationMode()
            refreshLabels()
        }

        fun setStreamCfg(newRes: String = streamRes, newFps: Int = streamFps) {
            streamRes = newRes
            streamFps = newFps
            refreshLabels()
            sendCmd("set_stream_quality", JSONObject().put("res", streamRes).put("fps", streamFps))
            showToast("STREAM: $streamRes @ $streamFps FPS")
        }

        btnRes720.setOnClickListener { setStreamCfg(newRes = "720P") }
        btnRes1080.setOnClickListener { setStreamCfg(newRes = "1080P") }
        btnRes2K.setOnClickListener { setStreamCfg(newRes = "2K") }
        btnFps30.setOnClickListener { setStreamCfg(newFps = 30) }
        btnFps60.setOnClickListener { setStreamCfg(newFps = 60) }
        btnFps120.setOnClickListener { setStreamCfg(newFps = 120) }

        seekSens.setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
            override fun onProgressChanged(sb: SeekBar?, p: Int, fromUser: Boolean) {
                gyroScale = (p + 3) / 10f
                lblSens.text = String.format("GYRO SENSITIVITY: %.1fx", gyroScale)
                if (fromUser) {
                    prefs.edit().putFloat("gyro_scale", gyroScale).apply()
                    sendCmd("set_sens", JSONObject().put("mult", gyroScale.toDouble()))
                }
            }
            override fun onStartTrackingTouch(sb: SeekBar?) {}
            override fun onStopTrackingTouch(sb: SeekBar?) {}
        })

        seekSmooth.setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
            override fun onProgressChanged(sb: SeekBar?, p: Int, fromUser: Boolean) {
                lblSmooth.text = "GYRO SMOOTHING: $p%"
                if (fromUser) {
                    prefs.edit().putInt("gyro_smooth", p).apply()
                    sendCmd("set_config", JSONObject().put("gyro_smoothing", p / 100.0))
                }
            }
            override fun onStartTrackingTouch(sb: SeekBar?) {}
            override fun onStopTrackingTouch(sb: SeekBar?) {}
        })
    }

    private fun updateInvertUi() {
        invertBtn.text = if (invertY) "INV Y: ON" else "INV Y: OFF"
        invertBtn.setTextColor(if (invertY) Color.WHITE else Color.parseColor("#888888"))
    }

    private val hideToastRunnable = Runnable { toastLabel.visibility = View.GONE }

    private fun showToast(msg: String) {
        mainHandler.removeCallbacks(hideToastRunnable)
        toastLabel.text = msg
        toastLabel.visibility = View.VISIBLE
        mainHandler.postDelayed(hideToastRunnable, 1600L)
    }

    private fun connectToPc(ip: String) {
        udpExecutor.execute {
            pcAddress = try { InetAddress.getByName(ip) } catch (_: Exception) { null }
        }
        useH264 = true
        h264View.visibility = View.VISIBLE
        viewfinderImage.visibility = View.GONE
        fetchStateAndCheckUpdate(ip)
        if (streamActive) {
            h264View.startStream(ip)
            audioPlayer.start(ip)
        }
    }

    private fun fetchStateAndCheckUpdate(ip: String) {
        netExecutor.execute {
            try {
                val conn = URL("http://$ip:5000/state").openConnection() as HttpURLConnection
                conn.connectTimeout = 2500
                conn.readTimeout = 2500
                val st = JSONObject(conn.inputStream.bufferedReader().readText())
                runOnUiThread {
                    pcConnected = true
                    statusDot.setBackgroundColor(Color.parseColor("#2E6B72"))
                    topPanel.visibility = View.GONE
                    applyState(st)
                    showToast("CONNECTED TO PC")
                    if (!arAutoStarted && !arEnabled) {
                        arAutoStarted = true
                        arTracker.currentMode = ArMode.FREE_6DOF
                        btnArMode.text = ArMode.FREE_6DOF.label
                        toggleAr()
                    }
                }
                checkPcUpdateSilent(ip)
            } catch (_: Exception) {
                runOnUiThread {
                    pcConnected = false
                    statusDot.setBackgroundColor(Color.parseColor("#E8913C"))
                    topPanel.visibility = View.VISIBLE
                    showToast("CHECK PC IP & RUN DENZ.EXE")
                }
            }
        }
    }

    private fun startMjpegStream() {
        stopMjpegStream()
        streamThreadRunning = true
        val targetIp = pcIp
        streamThread = Thread {
            while (streamThreadRunning && streamActive) {
                var conn: HttpURLConnection? = null
                try {
                    conn = (URL("http://$targetIp:5000/video_feed").openConnection() as HttpURLConnection).apply {
                        connectTimeout = 3000
                        readTimeout = 5000
                        doInput = true
                        connect()
                    }
                    val input = BufferedInputStream(conn.inputStream, 65536)
                    val frameBuf = ByteArrayOutputStream(65536)
                    var prev = -1
                    var inJpeg = false

                    while (streamThreadRunning && streamActive) {
                        val b = input.read()
                        if (b == -1) break
                        if (!inJpeg) {
                            if (prev == 0xFF && b == 0xD8) {
                                frameBuf.reset()
                                frameBuf.write(0xFF)
                                frameBuf.write(0xD8)
                                inJpeg = true
                            }
                        } else {
                            frameBuf.write(b)
                            if (prev == 0xFF && b == 0xD9) {
                                val bytes = frameBuf.toByteArray()
                                val bmp = BitmapFactory.decodeByteArray(bytes, 0, bytes.size)
                                if (bmp != null) {
                                    if (phoneRecorder.isRecording) {
                                        phoneRecorder.writeFrame(bmp)
                                    }
                                    if (streamActive) {
                                        viewfinderImage.setFrame(bmp)
                                    }
                                }
                                inJpeg = false
                            }
                        }
                        prev = b
                    }
                } catch (_: Exception) {
                    try { Thread.sleep(600) } catch (_: InterruptedException) { break }
                } finally {
                    try { conn?.disconnect() } catch (_: Exception) {}
                }
            }
        }.apply { isDaemon = true; start() }
    }

    private fun stopMjpegStream() {
        streamThreadRunning = false
        streamThread?.interrupt()
        streamThread = null
    }

    private fun sendCmd(action: String, extra: JSONObject = JSONObject()) {
        extra.put("action", action)
        netExecutor.execute {
            try {
                val conn = (URL("http://$pcIp:5000/cmd").openConnection() as HttpURLConnection).apply {
                    requestMethod = "POST"
                    connectTimeout = 2000
                    readTimeout = 2000
                    doOutput = true
                    setRequestProperty("Content-Type", "application/json")
                }
                conn.outputStream.use { it.write(extra.toString().toByteArray()) }
                val st = JSONObject(conn.inputStream.bufferedReader().readText())
                runOnUiThread {
                    applyState(st)
                    when (action) {
                        "toggle_hud" -> showToast(if (st.optBoolean("hud_visible", true)) "HUD SHOWN" else "HUD HIDDEN")
                        "toggle_walk" -> showToast(if (st.optBoolean("walk_mode", false)) "WALK SHAKE ON" else "WALK SHAKE OFF")
                        "toggle_record" -> {
                            val fname = st.optString("rec_file", "")
                            showToast(if (st.optBoolean("recording", false)) "REC STARTED" else if (fname.isNotEmpty()) "SAVED: $fname" else "REC SAVED")
                        }
                        "set_mode" -> showToast("MODE: ${st.optString("cam_mode").replace("_", " ")}")
                    }
                }
            } catch (_: Exception) {}
        }
    }

    private fun postJson(path: String, payload: JSONObject, executor: java.util.concurrent.ExecutorService = netExecutor) {
        executor.execute {
            try {
                val conn = (URL("http://$pcIp:5000$path").openConnection() as HttpURLConnection).apply {
                    requestMethod = "POST"
                    connectTimeout = 1200
                    readTimeout = 1200
                    doOutput = true
                    setRequestProperty("Content-Type", "application/json")
                }
                conn.outputStream.use { it.write(payload.toString().toByteArray()) }
                conn.responseCode
                conn.disconnect()
            } catch (_: Exception) {}
        }
    }

    private fun applyState(st: JSONObject) {
        val hudVisible = st.optBoolean("hud_visible", true)
        val walkOn = st.optBoolean("walk_mode", false)
        walkModeActive = walkOn
        if (st.has("walk_source")) {
            val pcWalkSrc = st.optString("walk_source", walkSourceMode)
            if (pcWalkSrc != walkSourceMode && pcWalkSrc in listOf("HYBRID", "AR", "STEP", "OFF")) {
                walkSourceMode = pcWalkSrc
                updateWalkSourceUi()
                updateStepDetectorActiveState()
                registerActiveSensors()
            }
        }
        val camPreset = st.optString("cam_preset", "FREE")
        trackMode = st.optBoolean("track_mode", false)
        arTracker.trackModeActive = trackMode
        steadyMode = st.optBoolean("steady_mode", false)
        rollMode = st.optBoolean("roll_mode", false)
        val prevOt = opentrackEnabled
        opentrackEnabled = st.optBoolean("opentrack_enabled", false)
        if (opentrackEnabled && !prevOt) {
            hasRefQuat = false
        }
        val pcShoot = st.optString("shoot_preset", shootPreset)
        if (pcShoot != shootPreset && pcShoot in listOf("CINEMATIC", "DRIFT", "HANDHELD")) {
            shootPreset = pcShoot
            updateShootPresetUi()
        }
        val recNow = st.optBoolean("recording", false)
        streamRes = st.optString("stream_res", streamRes)
        streamFps = st.optInt("stream_fps", streamFps)

        btnHud.setTextColor(if (!hudVisible) Color.WHITE else Color.parseColor("#888888"))
        btnTrack.setTextColor(if (trackMode) Color.BLACK else Color.parseColor("#9A9A9A"))
        btnTrack.setBackgroundResource(if (trackMode) R.drawable.bg_seg_active else R.drawable.bg_seg_idle)
        btnSteady.setTextColor(if (steadyMode) Color.BLACK else Color.parseColor("#9A9A9A"))
        btnSteady.setBackgroundResource(if (steadyMode) R.drawable.bg_seg_active else R.drawable.bg_seg_idle)
        btnRoll.setTextColor(if (rollMode) Color.BLACK else Color.parseColor("#9A9A9A"))
        btnRoll.setBackgroundResource(if (rollMode) R.drawable.bg_seg_active else R.drawable.bg_seg_idle)

        val activeCol = Color.WHITE
        val muted = Color.parseColor("#666666")
        modeCar.setTextColor(if (camPreset == "CAR") activeCol else muted)
        modeFree.setTextColor(if (camPreset == "FREE") activeCol else muted)
        modeChase.setTextColor(if (camPreset == "CHASE") activeCol else muted)
        modeDrone.setTextColor(if (camPreset == "DRONE") activeCol else muted)
        modeHead.setTextColor(if (camPreset == "HEAD") activeCol else muted)
        modePassenger.setTextColor(if (camPreset == "PASSENGER") activeCol else muted)

        // Sync Resolution, FPS & Sliders from PC state
        val btnRes720 = findViewById<Button>(R.id.btnRes720)
        val btnRes1080 = findViewById<Button>(R.id.btnRes1080)
        val btnRes2K = findViewById<Button>(R.id.btnRes2K)
        val btnFps30 = findViewById<Button>(R.id.btnFps30)
        val btnFps60 = findViewById<Button>(R.id.btnFps60)
        val btnFps120 = findViewById<Button>(R.id.btnFps120)
        val mutedUi = Color.parseColor("#9EA5A8")
        val activeTxt = Color.BLACK
        val idleTxt = Color.parseColor("#9A9A9A")
        btnRes720.setTextColor(if (streamRes == "720P") activeTxt else idleTxt)
        btnRes720.setBackgroundResource(if (streamRes == "720P") R.drawable.bg_seg_active else R.drawable.bg_seg_idle)
        btnRes1080.setTextColor(if (streamRes == "1080P") activeTxt else idleTxt)
        btnRes1080.setBackgroundResource(if (streamRes == "1080P") R.drawable.bg_seg_active else R.drawable.bg_seg_idle)
        btnRes2K.setTextColor(if (streamRes == "2K") activeTxt else idleTxt)
        btnRes2K.setBackgroundResource(if (streamRes == "2K") R.drawable.bg_seg_active else R.drawable.bg_seg_idle)
        btnFps30.setTextColor(if (streamFps == 30) activeTxt else idleTxt)
        btnFps30.setBackgroundResource(if (streamFps == 30) R.drawable.bg_seg_active else R.drawable.bg_seg_idle)
        btnFps60.setTextColor(if (streamFps == 60) activeTxt else idleTxt)
        btnFps60.setBackgroundResource(if (streamFps == 60) R.drawable.bg_seg_active else R.drawable.bg_seg_idle)
        btnFps120.setTextColor(if (streamFps == 120) activeTxt else idleTxt)
        btnFps120.setBackgroundResource(if (streamFps == 120) R.drawable.bg_seg_active else R.drawable.bg_seg_idle)

        if (st.has("gyro_smoothing")) {
            val sm = (st.optDouble("gyro_smoothing", 0.30) * 100.0).toInt().coerceIn(0, 80)
            val seekSmooth = findViewById<SeekBar>(R.id.seekSmooth)
            if (seekSmooth.progress != sm && !seekSmooth.isPressed) {
                seekSmooth.progress = sm
                findViewById<TextView>(R.id.lblSmoothVal).text = "GYRO SMOOTHING: $sm%"
            }
        }

        if (recTarget != "PHONE" && recNow != isRecording && (System.currentTimeMillis() - lastRecToggleMs > 2500L)) {
            isRecording = recNow
            if (isRecording) {
                val size = (28 * resources.displayMetrics.density).toInt()
                shutterInner.layoutParams = shutterInner.layoutParams.apply { width = size; height = size }
                shutterInner.setBackgroundResource(R.drawable.bg_shutter_rec)
                recSeconds = 0
                recBadge.text = "● 00:00"
                recBadge.visibility = View.VISIBLE
                mainHandler.removeCallbacks(recTimerRunnable)
                mainHandler.postDelayed(recTimerRunnable, 1000L)
            } else {
                val size = (58 * resources.displayMetrics.density).toInt()
                shutterInner.layoutParams = shutterInner.layoutParams.apply { width = size; height = size }
                shutterInner.setBackgroundResource(R.drawable.bg_shutter_idle)
                recBadge.visibility = View.GONE
                mainHandler.removeCallbacks(recTimerRunnable)
            }
        }
    }

    private fun getInstalledVersionCode(): Long {
        return try {
            val pInfo = packageManager.getPackageInfo(packageName, 0)
            PackageInfoCompat.getLongVersionCode(pInfo)
        } catch (_: Exception) {
            currentVersionCode.toLong()
        }
    }

    private fun getInstalledVersionName(): String {
        return try {
            packageManager.getPackageInfo(packageName, 0).versionName ?: "4.7"
        } catch (_: Exception) {
            "4.7"
        }
    }

    private fun checkPcUpdateSilent(ip: String) {
        netExecutor.execute {
            try {
                val conn = URL("http://$ip:5000/app_version").openConnection() as HttpURLConnection
                conn.connectTimeout = 2500
                conn.readTimeout = 2500
                val json = JSONObject(conn.inputStream.bufferedReader().readText())
                val remoteCode = json.optLong("version_code", 0L)
                val remoteName = json.optString("version_name", "")
                val installedCode = getInstalledVersionCode()
                val btnSetUpdate = findViewById<Button>(R.id.btnSetUpdate)
                runOnUiThread {
                    if (json.optBoolean("apk_available", false) && remoteCode > installedCode) {
                        updateBtn.text = "UPDATE v$remoteName"
                        btnSetUpdate.text = "UPDATE (v$remoteName)"
                        Toast.makeText(this, "Update v$remoteName available! Open ^ or Settings to update.", Toast.LENGTH_LONG).show()
                    } else {
                        val curName = getInstalledVersionName()
                        updateBtn.text = "UP TO DATE (v$curName)"
                        btnSetUpdate.text = "UP TO DATE (v$curName)"
                    }
                }
            } catch (_: Exception) {}
        }
    }

    private fun downloadAndInstallUpdate() {
        val ip = ipInput.text.toString().trim().ifEmpty { pcIp }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O && !packageManager.canRequestPackageInstalls()) {
            Toast.makeText(this, "Allow 'Install unknown apps' for denz, then tap Update again.", Toast.LENGTH_LONG).show()
            val permIntent = Intent(Settings.ACTION_MANAGE_UNKNOWN_APP_SOURCES, Uri.parse("package:$packageName"))
            startActivity(permIntent)
            return
        }
        val btnSetUpdate = findViewById<Button>(R.id.btnSetUpdate)
        updateBtn.text = "CHECKING..."
        netExecutor.execute {
            try {
                val verConn = URL("http://$ip:5000/app_version").openConnection() as HttpURLConnection
                verConn.connectTimeout = 2500
                verConn.readTimeout = 2500
                val verJson = JSONObject(verConn.inputStream.bufferedReader().readText())
                val remoteCode = verJson.optLong("version_code", 0L)
                val remoteName = verJson.optString("version_name", "")
                val installedCode = getInstalledVersionCode()

                if (!verJson.optBoolean("apk_available", false) || remoteCode <= installedCode) {
                    val curName = getInstalledVersionName()
                    runOnUiThread {
                        updateBtn.text = "UP TO DATE (v$curName)"
                        btnSetUpdate.text = "UP TO DATE (v$curName)"
                        showToast("ALREADY UP TO DATE (v$curName)")
                    }
                    return@execute
                }

                runOnUiThread { updateBtn.text = "DOWNLOADING v$remoteName..." }
                val conn = URL("http://$ip:5000/download_apk").openConnection() as HttpURLConnection
                conn.connectTimeout = 5000
                conn.readTimeout = 20000
                if (conn.responseCode != 200) throw Exception("HTTP ${conn.responseCode}")
                val outFile = File(cacheDir, "denz_update.apk")
                if (outFile.exists()) outFile.delete()
                conn.inputStream.use { input ->
                    FileOutputStream(outFile).use { output ->
                        input.copyTo(output)
                        output.fd.sync()
                    }
                }
                val apkUri = FileProvider.getUriForFile(this, "$packageName.fileprovider", outFile)
                val intent = Intent(Intent.ACTION_VIEW).apply {
                    setDataAndType(apkUri, "application/vnd.android.package-archive")
                    addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION)
                    addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
                    addFlags(Intent.FLAG_ACTIVITY_CLEAR_TOP)
                }
                runOnUiThread {
                    updateBtn.text = "INSTALLING v$remoteName..."
                    startActivity(intent)
                }
            } catch (e: Exception) {
                runOnUiThread {
                    updateBtn.text = "UPDATE FROM PC"
                    Toast.makeText(this, "Update failed: ${e.message}", Toast.LENGTH_LONG).show()
                }
            }
        }
    }

    private fun togglePhoneRecording() {
        val wantPhone = recTarget == "PHONE" || recTarget == "BOTH"
        val wantPc = recTarget == "PC" || recTarget == "BOTH"

        if (!isRecording) {
            if (wantPhone) {
                if (!streamActive) {
                    showToast("TURN LIVE STREAM ON TO RECORD")
                    return
                }
                val started = if (useH264) {
                    h264View.startRecording()
                } else {
                    val isLand = resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE
                    phoneRecorder.start(if (isLand) 854 else 480, if (isLand) 480 else 640)
                }
                if (!started) {
                    showToast("WAIT FOR STREAM THEN TAP REC")
                    return
                }
            }
            if (wantPc) {
                sendCmd("toggle_record")
            }
            lastRecToggleMs = System.currentTimeMillis()
            isRecording = true
            val size = (28 * resources.displayMetrics.density).toInt()
            shutterInner.layoutParams = shutterInner.layoutParams.apply { width = size; height = size }
            shutterInner.setBackgroundResource(R.drawable.bg_shutter_rec)
            recSeconds = 0
            recBadge.text = "● 00:00"
            recBadge.visibility = View.VISIBLE
            mainHandler.removeCallbacks(recTimerRunnable)
            mainHandler.postDelayed(recTimerRunnable, 1000L)
            showToast("RECORDING TO $recTarget")
        } else {
            lastRecToggleMs = System.currentTimeMillis()
            isRecording = false
            val size = (58 * resources.displayMetrics.density).toInt()
            shutterInner.layoutParams = shutterInner.layoutParams.apply { width = size; height = size }
            shutterInner.setBackgroundResource(R.drawable.bg_shutter_idle)
            recBadge.visibility = View.GONE
            mainHandler.removeCallbacks(recTimerRunnable)
            if (wantPc) {
                sendCmd("toggle_record")
            }
            if (wantPhone || h264View.isRecording || phoneRecorder.isRecording) {
                netExecutor.execute {
                    val savedWhere = if (h264View.isRecording) h264View.stopRecording() else phoneRecorder.stop()
                    runOnUiThread {
                        if (savedWhere.isNotEmpty()) showToast("SAVED: $savedWhere")
                    }
                }
            }
        }
    }

    private fun selectCameraPreset(preset: String) {
        val mappedAr = when (preset) {
            "CAR" -> ArMode.ORBIT
            "FREE" -> ArMode.FREE_6DOF
            "CHASE" -> ArMode.DOLLY
            "DRONE" -> ArMode.FREE_6DOF
            "HEAD", "PASSENGER" -> ArMode.COCKPIT
            else -> ArMode.FREE_6DOF
        }
        arTracker.currentMode = mappedAr
        btnArMode.text = mappedAr.label
        sendCmd("set_preset", JSONObject().put("preset", preset))
        showToast("CAMERA: $preset")
    }

    private fun toggleAr() {
        if (!arEnabled) {
            if (ContextCompat.checkSelfPermission(this, Manifest.permission.CAMERA) != PackageManager.PERMISSION_GRANTED) {
                ActivityCompat.requestPermissions(this, arrayOf(Manifest.permission.CAMERA), 101)
                return
            }
            if ((gameRotSensor != null || gyroSensor != null) && !gyroEnabled) toggleGyro()
            arEnabled = true
            btnAr.setTextColor(Color.BLACK)
            btnAr.setBackgroundResource(R.drawable.bg_seg_active)
            arStudioBar.visibility = View.VISIBLE
            viewfinderOverlay.arActive = true
            viewfinderOverlay.gyroActive = true
            arTracker.start()
            updateStepDetectorActiveState()
        } else {
            arEnabled = false
            btnAr.setTextColor(Color.WHITE)
            btnAr.setBackgroundResource(R.drawable.bg_seg_idle)
            arStudioBar.visibility = View.GONE
            viewfinderOverlay.arActive = false
            viewfinderOverlay.gyroActive = false
            discoveryRunning = false
        discoveryThread?.interrupt()
        arTracker.stop()
            updateStepDetectorActiveState()
            val seq = ++walkSeq
            postJson("/walk_stick", JSONObject().put("x", 0.0).put("y", 0.0).put("z", 0.0).put("seq", seq), walkExecutor)
            showToast("AR 6DOF OFF")
        }
    }

    override fun onRequestPermissionsResult(requestCode: Int, permissions: Array<out String>, grantResults: IntArray) {
        super.onRequestPermissionsResult(requestCode, permissions, grantResults)
        if (requestCode == 101 && grantResults.isNotEmpty() && grantResults[0] == PackageManager.PERMISSION_GRANTED) {
            toggleAr()
        } else if (requestCode == 102 && grantResults.isNotEmpty() && grantResults[0] == PackageManager.PERMISSION_GRANTED) {
            openQrScanner()
        } else if (requestCode == 101 || requestCode == 102) {
            showToast("CAMERA PERMISSION NEEDED")
        }
    }

    @Deprecated("Deprecated in Java")
    override fun onActivityResult(requestCode: Int, resultCode: Int, data: Intent?) {
        super.onActivityResult(requestCode, resultCode, data)
        if (requestCode == 103 && resultCode == RESULT_OK) {
            val treeUri = data?.data ?: return
            try {
                contentResolver.takePersistableUriPermission(
                    treeUri,
                    Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_GRANT_WRITE_URI_PERMISSION
                )
            } catch (_: Exception) {}
            val label = treeUri.lastPathSegment?.substringAfterLast(':')?.ifEmpty { "Custom Folder" } ?: "Custom Folder"
            h264View.customTreeUri = treeUri
            phoneRecDirLabel = label
            h264View.customFolderLabel = label
            getSharedPreferences("fh6_realcam", Context.MODE_PRIVATE).edit()
                .putString("phone_rec_tree_uri", treeUri.toString())
                .putString("phone_rec_dir_label", label)
                .apply()
            findViewById<Button>(R.id.btnSetPhoneDir).apply {
                text = "PHONE FOLDER: $label"
                setTextColor(Color.parseColor("#F5C542"))
            }
            showToast("PHONE FOLDER: $label")
        }
    }

    private fun openQrScanner() {
        val resumeAr = arEnabled
        if (resumeAr) arTracker.stop()
        val dlg = QrScannerDialog(this, this) { raw ->
            val cleaned = raw.trim()
                .removePrefix("http://")
                .removePrefix("https://")
                .removePrefix("denz://")
                .substringBefore("/")
                .substringBefore(":")
            if (cleaned.isNotEmpty()) {
                pcIp = cleaned
                ipInput.setText(cleaned)
                getSharedPreferences("fh6_realcam", Context.MODE_PRIVATE).edit().putString("pc_ip", cleaned).apply()
                showToast("QR PAIRED: $cleaned")
                connectToPc(cleaned)
            }
        }
        dlg.setOnDismissListener {
            if (resumeAr && arEnabled) arTracker.start()
        }
        dlg.show()
    }

    private fun sendSensorPacket(payload: ByteArray, addr: InetAddress) {
        udpExecutor.execute {
            if (pcIp == "127.0.0.1") {
                try {
                    if (usbTcpSocket == null || usbTcpSocket!!.isClosed || !usbTcpSocket!!.isConnected) {
                        val s = java.net.Socket()
                        s.tcpNoDelay = true
                        s.connect(java.net.InetSocketAddress("127.0.0.1", 5007), 800)
                        usbTcpSocket = s
                        usbTcpOut = s.getOutputStream()
                    }
                    val frame = ByteBuffer.allocate(4 + payload.size).putInt(payload.size).put(payload).array()
                    usbTcpOut?.write(frame)
                    usbTcpOut?.flush()
                } catch (_: Exception) {
                    try { if (wifiLock?.isHeld == true) wifiLock?.release() } catch (_: Exception) {}
        try { usbTcpSocket?.close() } catch (_: Exception) {}
                    usbTcpSocket = null
                    usbTcpOut = null
                }
            } else {
                try {
                    udpSocket.send(DatagramPacket(payload, payload.size, addr, 5005))
                } catch (_: Exception) {}
            }
        }
    }

    private fun sendWalkPacket(x: Float, y: Float, z: Float) {
        val addr = pcAddress ?: return
        val pkt = ByteBuffer.allocate(16)
            .put('W'.code.toByte()).put('L'.code.toByte()).put('K'.code.toByte()).put(0.toByte())
            .putFloat(x).putFloat(y).putFloat(z).array()
        sendSensorPacket(pkt, addr)
    }

    private fun cycleWalkSourceMode(prefs: android.content.SharedPreferences) {
        walkSourceMode = when (walkSourceMode) {
            "HYBRID" -> "AR"
            "AR" -> "STEP"
            "STEP" -> "OFF"
            else -> "HYBRID"
        }
        prefs.edit().putString("walk_source_mode", walkSourceMode).apply()
        updateWalkSourceUi()
        updateStepDetectorActiveState()
        registerActiveSensors()
        sendCmd("set_walk_source", JSONObject().put("source", walkSourceMode))
        if (walkSourceMode == "AR" && !arEnabled) {
            toggleAr()
        }
        if (walkSourceMode == "OFF") {
            sendWalkPacket(0f, 0f, 0f)
        }
        val msg = when (walkSourceMode) {
            "HYBRID" -> "WALK: HYBRID (AR + STEP)"
            "AR" -> "WALK: AR 6DOF ONLY"
            "STEP" -> "WALK: REAL STEP 360°"
            else -> "WALK: OFF (JOYSTICK ONLY)"
        }
        showToast(msg)
    }

    private fun updateShootPresetUi() {
        val shortLbl = when (shootPreset) {
            "CINEMATIC" -> "SHOT: CIN"
            "DRIFT" -> "SHOT: DRIFT"
            else -> "SHOT: HAND"
        }
        btnShootPreset.text = shortLbl
    }

    private fun updateWalkSourceUi() {
        val label = when (walkSourceMode) {
            "HYBRID" -> "WALK: HYB"
            "AR" -> "WALK: AR"
            "STEP" -> "WALK: STEP"
            else -> "WALK: OFF"
        }
        val active = walkSourceMode != "OFF"
        btnWalkMode.text = label
        btnWalkMode.setTextColor(if (active) Color.BLACK else Color.parseColor("#9A9A9A"))
        btnWalkMode.setBackgroundResource(if (active) R.drawable.bg_seg_active else R.drawable.bg_seg_idle)
    }

    private fun updateStepDetectorActiveState() {
        val shouldUseStep = when (walkSourceMode) {
            "STEP" -> true
            "HYBRID" -> !(arEnabled && arTracker.isTracking)
            else -> false
        }
        stepWalkDetector.enabled = shouldUseStep
    }

    private fun registerActiveSensors() {
        sensorManager.unregisterListener(this)
        if (gyroEnabled) {
            val rotSrc = gameRotSensor ?: gyroSensor
            if (rotSrc != null) sensorManager.registerListener(this, rotSrc, SensorManager.SENSOR_DELAY_FASTEST)
        }
        if (walkSourceMode == "HYBRID" || walkSourceMode == "STEP") {
            if (linearAccelSensor != null) {
                sensorManager.registerListener(this, linearAccelSensor, SensorManager.SENSOR_DELAY_GAME)
            }
            if (stepDetectorSensor != null) {
                sensorManager.registerListener(this, stepDetectorSensor, SensorManager.SENSOR_DELAY_GAME)
            }
        }
    }

    private fun toggleGyro() {
        val rotSrc = gameRotSensor ?: gyroSensor
        if (rotSrc == null) {
            showToast("NO HARDWARE GYRO")
            return
        }
        gyroEnabled = !gyroEnabled
        viewfinderOverlay.gyroActive = gyroEnabled
        btnGyro.text = if (gyroEnabled) "GYRO: ON" else "GYRO: OFF"
        btnGyro.setTextColor(if (gyroEnabled) Color.BLACK else Color.parseColor("#9A9A9A"))
        btnGyro.setBackgroundResource(if (gyroEnabled) R.drawable.bg_seg_active else R.drawable.bg_seg_idle)
        if (gyroEnabled) {
            lastGyroNs = 0L
            hasWorldRot = false
            registerActiveSensors()
            showToast("3D WORLD GYRO ON")
        } else {
            registerActiveSensors()
            showToast("GYRO OFF")
        }
    }

    @Suppress("DEPRECATION")
    private fun applyOrientationMode() {
        requestedOrientation = when (orientMode) {
            "portrait" -> ActivityInfo.SCREEN_ORIENTATION_PORTRAIT
            "landscape" -> ActivityInfo.SCREEN_ORIENTATION_SENSOR_LANDSCAPE
            else -> ActivityInfo.SCREEN_ORIENTATION_FULL_SENSOR
        }
        val isLand = orientMode == "landscape" ||
            (orientMode == "auto" && resources.configuration.orientation == Configuration.ORIENTATION_LANDSCAPE)
        sendCmd("set_stream_orient", JSONObject().put("orient", if (isLand) "landscape" else "portrait"))
    }

    override fun onConfigurationChanged(newConfig: Configuration) {
        super.onConfigurationChanged(newConfig)
        enableImmersiveMode()
        val isLand = newConfig.orientation == Configuration.ORIENTATION_LANDSCAPE
        sendCmd("set_stream_orient", JSONObject().put("orient", if (isLand) "landscape" else "portrait"))
    }

    @Suppress("DEPRECATION")
    override fun onSensorChanged(event: SensorEvent) {
        if (event.sensor.type == Sensor.TYPE_STEP_DETECTOR) {
            updateStepDetectorActiveState()
            stepWalkDetector.onHardwareStep()
            return
        }
        if (event.sensor.type == Sensor.TYPE_LINEAR_ACCELERATION) {
            updateStepDetectorActiveState()
            val rot = windowManager.defaultDisplay.rotation
            stepWalkDetector.onLinearAcceleration(
                event.values[0],
                event.values[1],
                event.values[2],
                rot
            )
            return
        }
        if (!gyroEnabled) return
        val addr = pcAddress ?: return
        val ySign = if (invertY) 1f else -1f

        if (event.sensor.type == Sensor.TYPE_GAME_ROTATION_VECTOR) {
            // If ARCore is actively tracking, let ARCore visual-inertial tracking handle rotation (no yaw drift)
            val arHandlesRot = arEnabled && arTracker.isTracking
            if (rollMode || opentrackEnabled) {
                SensorManager.getRotationMatrixFromVector(rawRotMat, event.values)
                SensorManager.getOrientation(rawRotMat, worldOrient)
                val rollDeg = Math.toDegrees(worldOrient[2].toDouble()).toFloat()
                val thresh = if (opentrackEnabled) 0.5f else 8f
                if (abs(rollDeg) > thresh) {
                    val rp = ByteBuffer.allocate(12)
                        .put('R'.code.toByte()).put('O'.code.toByte()).put('L'.code.toByte()).put(0.toByte())
                        .putFloat(rollDeg).putFloat(0f).array()
                    sendSensorPacket(rp, addr)
                }
            }
            if (arHandlesRot) {
                hasWorldRot = false
                return
            }

            // Quaternion delta in body frame: zero gimbal lock & works in Portrait + Landscape
            SensorManager.getQuaternionFromVector(currQuat, event.values)
            if (opentrackEnabled) {
                if (!hasRefQuat) {
                    System.arraycopy(currQuat, 0, refQuat, 0, 4)
                    hasRefQuat = true
                    return
                }
                val nowNs = event.timestamp
                if (nowNs - lastGyroSendNs < 8_000_000L) return
                lastGyroSendNs = nowNs

                var cw = currQuat[0]; var cx = currQuat[1]; var cy = currQuat[2]; var cz = currQuat[3]
                val rw = refQuat[0]; val rx0 = refQuat[1]; val ry0 = refQuat[2]; val rz0 = refQuat[3]
                if (rw * cw + rx0 * cx + ry0 * cy + rz0 * cz < 0f) {
                    cw = -cw; cx = -cx; cy = -cy; cz = -cz
                }
                val dw = rw * cw + rx0 * cx + ry0 * cy + rz0 * cz
                val dx = rw * cx - rx0 * cw - ry0 * cz + rz0 * cy
                val dy = rw * cy + rx0 * cz - ry0 * cw - rz0 * cx
                val dz = rw * cz - rx0 * cy + ry0 * cx - rz0 * cw
                val ax = (2.0 * kotlin.math.atan2(dx.toDouble(), dw.toDouble())).toFloat()
                val ay = (2.0 * kotlin.math.atan2(dy.toDouble(), dw.toDouble())).toFloat()
                val az = (2.0 * kotlin.math.atan2(dz.toDouble(), dw.toDouble())).toFloat()
                val rot = windowManager.defaultDisplay.rotation
                val (yawRad, pitchRad) = when (rot) {
                    Surface.ROTATION_90 -> Pair(-ax, ySign * (-ay))
                    Surface.ROTATION_270 -> Pair(ax, ySign * ay)
                    Surface.ROTATION_180 -> Pair(ay, ySign * (-ax))
                    else -> Pair(-ay, ySign * ax)
                }
                val absYaw = Math.toDegrees(yawRad.toDouble()).toFloat() * gyroScale
                val absPitch = Math.toDegrees(pitchRad.toDouble()).toFloat() * gyroScale
                val absRoll = Math.toDegrees(az.toDouble()).toFloat()
                val otrPkt = ByteBuffer.allocate(16)
                    .put('O'.code.toByte()).put('T'.code.toByte()).put('R'.code.toByte()).put(0.toByte())
                    .putFloat(absYaw).putFloat(absPitch).putFloat(absRoll).array()
                sendSensorPacket(otrPkt, addr)
                return
            }
            if (!hasWorldRot) {
                System.arraycopy(currQuat, 0, lastQuat, 0, 4)
                hasWorldRot = true
                return
            }
            var cw = currQuat[0]; var cx = currQuat[1]; var cy = currQuat[2]; var cz = currQuat[3]
            val pw = lastQuat[0]; val px = lastQuat[1]; val py = lastQuat[2]; val pz = lastQuat[3]
            if (pw * cw + px * cx + py * cy + pz * cz < 0f) {
                cw = -cw; cx = -cx; cy = -cy; cz = -cz
            }
            val dw = pw * cw + px * cx + py * cy + pz * cz
            val dx = pw * cx - px * cw - py * cz + pz * cy
            val dy = pw * cy + px * cz - py * cw - pz * cx
            System.arraycopy(currQuat, 0, lastQuat, 0, 4)

            val rx = (2.0 * kotlin.math.atan2(dx.toDouble(), dw.toDouble())).toFloat()
            val ry = (2.0 * kotlin.math.atan2(dy.toDouble(), dw.toDouble())).toFloat()
            val rot = windowManager.defaultDisplay.rotation
            val (rawYawRad, rawPitchRad) = when (rot) {
                Surface.ROTATION_90 -> Pair(-rx, ySign * (-ry))
                Surface.ROTATION_270 -> Pair(rx, ySign * ry)
                Surface.ROTATION_180 -> Pair(ry, ySign * (-rx))
                else -> Pair(-ry, ySign * rx)
            }

            val yawDeg = Math.toDegrees(rawYawRad.toDouble()).toFloat() * 1.4f * gyroScale
            val pitchDeg = Math.toDegrees(rawPitchRad.toDouble()).toFloat() * 1.4f * gyroScale
            pendingYawDeg += yawDeg
            pendingPitchDeg += pitchDeg
            val nowNs = event.timestamp
            if (nowNs - lastGyroSendNs < 8_000_000L) return
            lastGyroSendNs = nowNs
            val sendY = pendingYawDeg
            val sendP = pendingPitchDeg
            pendingYawDeg = 0f
            pendingPitchDeg = 0f
            if (abs(sendY) < 0.002f && abs(sendP) < 0.002f) return

            val payload = ByteBuffer.allocate(8).putFloat(sendY).putFloat(sendP).array()
            sendSensorPacket(payload, addr)
            return
        }

        if (event.sensor.type != Sensor.TYPE_GYROSCOPE) return
        if (arEnabled && arTracker.isTracking) {
            lastGyroNs = 0L
            return
        }

        val ns = event.timestamp
        if (lastGyroNs == 0L) {
            lastGyroNs = ns
            return
        }
        val dt = ((ns - lastGyroNs) / 1_000_000_000.0).toFloat().coerceIn(0.001f, 0.05f)
        lastGyroNs = ns

        val rot = windowManager.defaultDisplay.rotation
        val (rawYaw, rawPitch) = when (rot) {
            Surface.ROTATION_90 -> Pair(-event.values[0], ySign * (-event.values[1]))
            Surface.ROTATION_270 -> Pair(event.values[0], ySign * event.values[1])
            Surface.ROTATION_180 -> Pair(event.values[1], ySign * (-event.values[0]))
            else -> Pair(-event.values[1], ySign * event.values[0])
        }
        val yawDeg = Math.toDegrees((rawYaw * dt).toDouble()).toFloat() * 3.2f * gyroScale
        val pitchDeg = Math.toDegrees((rawPitch * dt).toDouble()).toFloat() * 3.2f * gyroScale
        if (abs(yawDeg) < 0.004f && abs(pitchDeg) < 0.004f) return

        val payload = ByteBuffer.allocate(8).putFloat(yawDeg).putFloat(pitchDeg).array()
        sendSensorPacket(payload, addr)
    }

    override fun onAccuracyChanged(sensor: Sensor?, accuracy: Int) {}

    @Suppress("DEPRECATION")
    private fun enableImmersiveMode() {
        window.decorView.systemUiVisibility = (
            View.SYSTEM_UI_FLAG_IMMERSIVE_STICKY
                or View.SYSTEM_UI_FLAG_FULLSCREEN
                or View.SYSTEM_UI_FLAG_HIDE_NAVIGATION
                or View.SYSTEM_UI_FLAG_LAYOUT_FULLSCREEN
                or View.SYSTEM_UI_FLAG_LAYOUT_HIDE_NAVIGATION
            )
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) enableImmersiveMode()
    }

    override fun onPause() {
        super.onPause()
        try { if (wifiLock?.isHeld == true) wifiLock?.release() } catch (_: Exception) {}
        mainHandler.removeCallbacks(stateSyncRunnable)
        sensorManager.unregisterListener(this)
        stepWalkDetector.resetAndStop()
        sendWalkPacket(0f, 0f, 0f)
        if (arEnabled) arTracker.stop()
        h264View.stopStream()
        audioPlayer.stop()
        stopMjpegStream()
    }

    @Suppress("DEPRECATION")
    override fun onResume() {
        super.onResume()
        try {
            if (wifiLock == null) {
                val wm = applicationContext.getSystemService(Context.WIFI_SERVICE) as android.net.wifi.WifiManager
                val mode = if (android.os.Build.VERSION.SDK_INT >= android.os.Build.VERSION_CODES.Q) {
                    android.net.wifi.WifiManager.WIFI_MODE_FULL_LOW_LATENCY
                } else {
                    android.net.wifi.WifiManager.WIFI_MODE_FULL_HIGH_PERF
                }
                wifiLock = wm.createWifiLock(mode, "denz:LowLatency").apply { setReferenceCounted(false) }
            }
            if (wifiLock?.isHeld == false) wifiLock?.acquire()
        } catch (_: Exception) {}
        mainHandler.removeCallbacks(stateSyncRunnable)
        mainHandler.postDelayed(stateSyncRunnable, 1000L)
        if (arEnabled) arTracker.start()
        if (gyroEnabled) {
            lastGyroNs = 0L
            hasWorldRot = false
        }
        updateStepDetectorActiveState()
        registerActiveSensors()
        if (streamActive) {
            if (useH264) h264View.startStream(pcIp) else startMjpegStream()
            audioPlayer.start(pcIp)
        }
    }

    override fun onDestroy() {
        super.onDestroy()
        discoveryRunning = false
        discoveryThread?.interrupt()
        arTracker.stop()
        if (h264View.isRecording) h264View.stopRecording()
        if (phoneRecorder.isRecording) phoneRecorder.stop()
        h264View.stopStream()
        audioPlayer.stop()
        stopMjpegStream()
        mainHandler.removeCallbacksAndMessages(null)
        try { if (wifiLock?.isHeld == true) wifiLock?.release() } catch (_: Exception) {}
        try { usbTcpSocket?.close() } catch (_: Exception) {}
        udpSocket.close()
        udpExecutor.shutdown()
        walkExecutor.shutdown()
        netExecutor.shutdown()
    }
}
