package com.realcam.fh6

import android.content.Context
import android.view.Surface
import android.opengl.EGL14
import android.opengl.EGLConfig
import android.opengl.EGLContext
import android.opengl.EGLDisplay
import android.opengl.EGLSurface
import android.opengl.GLES11Ext
import android.opengl.GLES20
import com.google.ar.core.Config
import com.google.ar.core.Session
import com.google.ar.core.TrackingState
import java.util.concurrent.CopyOnWriteArrayList
import kotlin.math.abs
import kotlin.math.asin
import kotlin.math.atan2
import kotlin.math.hypot
import kotlin.math.sqrt

enum class ArMode(val label: String) {
    FREE_6DOF("6DOF"),
    ORBIT("ORBIT"),
    DOLLY("DOLLY"),
    COCKPIT("COCKPIT"),
    DOLLY_ZOOM("ZOOM")
}

data class ArPathSample(
    val dtMs: Long,
    val vx: Float,
    val vy: Float,
    val vz: Float,
    val dyaw: Float,
    val dpitch: Float
)

class Ar6DofTracker(private val context: Context) {

    var onPoseDelta: ((vx: Float, vy: Float, vz: Float, dyawDeg: Float, dpitchDeg: Float) -> Unit)? = null
    var onHudUpdate: ((mode: String, rollDeg: Float, pitchDeg: Float, distM: Float, pathState: String) -> Unit)? = null
    var onStatus: ((msg: String) -> Unit)? = null
    var getDisplayRotation: (() -> Int)? = null

    @Volatile var isRunning = false
        private set

    @Volatile var isTracking = false
        private set

    @Volatile var currentMode = ArMode.FREE_6DOF
    @Volatile var trackModeActive = false

    private var worker: Thread? = null
    private var replayThread: Thread? = null

    private var curX = 0f
    private var curY = 0f
    private var curZ = 0f
    private var lastX = 0f
    private var lastY = 0f
    private var lastZ = 0f
    private var lastQx = 0f
    private var lastQy = 0f
    private var lastQz = 0f
    private var lastQw = 1f
    private var hasPrev = false
    private var wasMoving = false

    // Orbit Anchor & Dolly A/B Rail
    private var anchorX = 0f
    private var anchorY = 0f
    private var anchorZ = -1.2f
    private var hasAnchor = false
    private var dollyAx = 0f
    private var dollyAz = 0f
    private var dollyBx = 0f
    private var dollyBz = -1.5f
    private var hasDollyA = false
    private var hasDollyB = false

    // Saved Camera Spots (3 slots)
    private val savedSpots = arrayOfNulls<FloatArray>(3)

    // Solo Director Path Recorder & Replay
    private val recordedPath = CopyOnWriteArrayList<ArPathSample>()
    @Volatile var isPathRecording = false
        private set
    @Volatile var isPathPlaying = false
        private set
    private var lastSampleMs = 0L

    fun cycleMode(): ArMode {
        val vals = ArMode.values()
        currentMode = vals[(currentMode.ordinal + 1) % vals.size]
        if (currentMode == ArMode.ORBIT && !hasAnchor) {
            setAnchorHere()
        }
        onStatus?.invoke("AR MODE: ${currentMode.label}")
        return currentMode
    }

    fun setAnchorHere() {
        anchorX = curX
        anchorY = curY
        anchorZ = curZ
        hasAnchor = true
        if (currentMode == ArMode.DOLLY) {
            if (!hasDollyA || hasDollyB) {
                dollyAx = curX; dollyAz = curZ
                hasDollyA = true; hasDollyB = false
                onStatus?.invoke("DOLLY POINT A SET")
            } else {
                dollyBx = curX; dollyBz = curZ
                hasDollyB = true
                onStatus?.invoke("DOLLY RAIL A→B LOCKED")
            }
        } else {
            onStatus?.invoke("AR ANCHOR SET")
        }
    }

    fun saveOrInspectSpot(slot: Int): String {
        val idx = slot.coerceIn(0, 2)
        val existing = savedSpots[idx]
        return if (existing == null) {
            savedSpots[idx] = floatArrayOf(curX, curY, curZ)
            "SPOT ${idx + 1} SAVED"
        } else {
            val d = hypot(curX - existing[0], curZ - existing[2])
            if (d < 0.18f) {
                savedSpots[idx] = floatArrayOf(curX, curY, curZ)
                "SPOT ${idx + 1} UPDATED"
            } else {
                "SPOT ${idx + 1}: ${String.format("%.2fm", d)} AWAY"
            }
        }
    }

    fun togglePathRecord(): Boolean {
        if (isPathPlaying) stopPathPlay()
        if (!isPathRecording) {
            recordedPath.clear()
            lastSampleMs = System.currentTimeMillis()
            isPathRecording = true
            onStatus?.invoke("RECORDING AR PATH...")
        } else {
            isPathRecording = false
            onStatus?.invoke("PATH SAVED (${recordedPath.size} FRAMES)")
        }
        return isPathRecording
    }

    fun togglePathPlay(): Boolean {
        if (isPathRecording) isPathRecording = false
        if (isPathPlaying) {
            stopPathPlay()
            return false
        }
        if (recordedPath.isEmpty()) {
            onStatus?.invoke("NO AR PATH RECORDED")
            return false
        }
        isPathPlaying = true
        onStatus?.invoke("REPLAYING AR PATH...")
        replayThread = Thread {
            val snapshot = recordedPath.toList()
            for (s in snapshot) {
                if (!isPathPlaying) break
                onPoseDelta?.invoke(s.vx, s.vy, s.vz, s.dyaw, s.dpitch)
                try { Thread.sleep(s.dtMs.coerceIn(8L, 100L)) } catch (_: InterruptedException) { break }
            }
            isPathPlaying = false
            onPoseDelta?.invoke(0f, 0f, 0f, 0f, 0f)
            onStatus?.invoke("AR PATH COMPLETE")
        }.apply { isDaemon = true; start() }
        return true
    }

    fun stopPathPlay() {
        isPathPlaying = false
        replayThread?.interrupt()
        replayThread = null
    }

    fun recenter() {
        hasPrev = false
        setAnchorHere()
    }

    fun start() {
        if (isRunning) return
        isRunning = true
        hasPrev = false
        worker = Thread { runArLoop() }.apply { isDaemon = true; start() }
    }

    fun stop() {
        isRunning = false
        isTracking = false
        isPathRecording = false
        stopPathPlay()
        worker?.interrupt()
        worker = null
    }

    private fun runArLoop() {
        var eglDisplay: EGLDisplay = EGL14.EGL_NO_DISPLAY
        var eglContext: EGLContext = EGL14.EGL_NO_CONTEXT
        var eglSurface: EGLSurface = EGL14.EGL_NO_SURFACE
        var session: Session? = null

        try {
            eglDisplay = EGL14.eglGetDisplay(EGL14.EGL_DEFAULT_DISPLAY)
            val vers = IntArray(2)
            EGL14.eglInitialize(eglDisplay, vers, 0, vers, 1)
            val cfgAttr = intArrayOf(
                EGL14.EGL_RENDERABLE_TYPE, EGL14.EGL_OPENGL_ES2_BIT,
                EGL14.EGL_SURFACE_TYPE, EGL14.EGL_PBUFFER_BIT,
                EGL14.EGL_RED_SIZE, 8, EGL14.EGL_GREEN_SIZE, 8, EGL14.EGL_BLUE_SIZE, 8,
                EGL14.EGL_NONE
            )
            val configs = arrayOfNulls<EGLConfig>(1)
            val numCfg = IntArray(1)
            EGL14.eglChooseConfig(eglDisplay, cfgAttr, 0, configs, 0, 1, numCfg, 0)
            val ctxAttr = intArrayOf(EGL14.EGL_CONTEXT_CLIENT_VERSION, 2, EGL14.EGL_NONE)
            eglContext = EGL14.eglCreateContext(eglDisplay, configs[0], EGL14.EGL_NO_CONTEXT, ctxAttr, 0)
            val surfAttr = intArrayOf(EGL14.EGL_WIDTH, 1, EGL14.EGL_HEIGHT, 1, EGL14.EGL_NONE)
            eglSurface = EGL14.eglCreatePbufferSurface(eglDisplay, configs[0], surfAttr, 0)
            EGL14.eglMakeCurrent(eglDisplay, eglSurface, eglSurface, eglContext)

            val tex = IntArray(1)
            GLES20.glGenTextures(1, tex, 0)
            GLES20.glBindTexture(GLES11Ext.GL_TEXTURE_EXTERNAL_OES, tex[0])

            session = Session(context)
            val cfg = Config(session).apply {
                updateMode = Config.UpdateMode.LATEST_CAMERA_IMAGE
                planeFindingMode = Config.PlaneFindingMode.DISABLED
                lightEstimationMode = Config.LightEstimationMode.DISABLED
            }
            session.configure(cfg)
            session.setCameraTextureName(tex[0])
            session.resume()
            onStatus?.invoke("AR ${currentMode.label} ACTIVE")

            var lastTs = System.nanoTime()
            while (isRunning) {
                val frame = session.update()
                val cam = frame.camera
                if (cam.trackingState != TrackingState.TRACKING) {
                    isTracking = false
                    hasPrev = false
                    Thread.sleep(20)
                    continue
                }
                isTracking = true

                val now = System.nanoTime()
                val dt = ((now - lastTs) / 1_000_000_000f).coerceIn(0.005f, 0.1f)
                lastTs = now

                val pose = cam.pose
                val px = pose.tx()
                val py = pose.ty()
                val pz = pose.tz()
                curX = px; curY = py; curZ = pz
                if (!hasAnchor) {
                    anchorX = px; anchorY = py; anchorZ = pz - 1.2f; hasAnchor = true
                }

                val qx = pose.qx(); val qy = pose.qy(); val qz = pose.qz(); val qw = pose.qw()
                val yaw = Math.toDegrees(atan2(2.0 * (qw * qy + qx * qz), 1.0 - 2.0 * (qy * qy + qz * qz))).toFloat()
                val sinP = (2.0 * (qw * qx - qy * qz)).coerceIn(-1.0, 1.0)
                val pitch = Math.toDegrees(asin(sinP)).toFloat()
                val roll = Math.toDegrees(atan2(2.0 * (qw * qz + qx * qy), 1.0 - 2.0 * (qx * qx + qz * qz))).toFloat()

                val distAnchor = sqrt((px - anchorX) * (px - anchorX) + (pz - anchorZ) * (pz - anchorZ))
                val pathTxt = when {
                    isPathRecording -> "REC PATH"
                    isPathPlaying -> "PLAY PATH"
                    else -> ""
                }
                onHudUpdate?.invoke(currentMode.label, roll, pitch, distAnchor, pathTxt)

                if (hasPrev && !isPathPlaying) {
                    val dwx = px - lastX
                    val dwy = py - lastY
                    val dwz = pz - lastZ
                    val zAxis = pose.zAxis
                    val xAxis = pose.xAxis

                    var vx = ((dwx * xAxis[0] + dwz * xAxis[2]) / dt * 1.4f).coerceIn(-1f, 1f)
                    var vz = (-(dwx * zAxis[0] + dwz * zAxis[2]) / dt * 1.4f).coerceIn(-1f, 1f)
                    var vy = (dwy / dt * 1.6f).coerceIn(-1f, 1f)

                    // Gimbal-lock-free quaternion delta in device body frame: qDelta = qPrev^-1 * qCurr
                    var cqx = qx; var cqy = qy; var cqz = qz; var cqw = qw
                    if (lastQw * cqw + lastQx * cqx + lastQy * cqy + lastQz * cqz < 0f) {
                        cqx = -cqx; cqy = -cqy; cqz = -cqz; cqw = -cqw
                    }
                    val dw = lastQw * cqw + lastQx * cqx + lastQy * cqy + lastQz * cqz
                    val dqx = lastQw * cqx - lastQx * cqw - lastQy * cqz + lastQz * cqy
                    val dqy = lastQw * cqy + lastQx * cqz - lastQy * cqw - lastQz * cqx
                    val rx = (2.0 * atan2(dqx.toDouble(), dw.toDouble())).toFloat()
                    val ry = (2.0 * atan2(dqy.toDouble(), dw.toDouble())).toFloat()
                    val rot = getDisplayRotation?.invoke() ?: Surface.ROTATION_0
                    val (rawYawRad, rawPitchRad) = when (rot) {
                        Surface.ROTATION_90 -> Pair(-rx, -ry)
                        Surface.ROTATION_270 -> Pair(rx, ry)
                        Surface.ROTATION_180 -> Pair(ry, -rx)
                        else -> Pair(-ry, rx)
                    }
                    var dyaw = Math.toDegrees(rawYawRad.toDouble()).toFloat()
                    var dpitch = Math.toDegrees(rawPitchRad.toDouble()).toFloat()

                    when (currentMode) {
                    when (currentMode) {
                        ArMode.ORBIT -> {
                            // Distance-aware orbit around anchor: faster when close, slower when far
                            val r = distAnchor.coerceIn(0.45f, 4.5f)
                            val orbitGain = (1.65f / r).coerceIn(0.45f, 3.6f)
                            dyaw += (-vx * orbitGain)
                            vy *= 0.7f
                        }
                        ArMode.DOLLY -> {
                            // Project movement onto locked A->B rail to eliminate hand wobble
                            if (hasDollyA && hasDollyB) {
                                val rdx = dollyBx - dollyAx
                                val rdz = dollyBz - dollyAz
                                val rLen = hypot(rdx, rdz).coerceAtLeast(0.1f)
                                val proj = (dwx * (rdx / rLen) + dwz * (rdz / rLen)) / dt * 1.6f
                                vx = 0f
                                vz = proj.coerceIn(-1f, 1f)
                            }
                        }
                        ArMode.COCKPIT -> {
                            // Cockpit peek: lean left/right + smooth look, no vertical crane
                            vy = 0f
                            vz = 0f
                            dyaw *= 1.35f
                            dpitch *= 1.25f
                        }
                        ArMode.DOLLY_ZOOM -> {
                            // Physical step forward/back drives zoom/elevation pull simultaneously
                            vy = vz * 0.9f
                        }
                        ArMode.FREE_6DOF -> {
                            if (trackModeActive) {
                                val r = distAnchor.coerceIn(0.45f, 4.5f)
                                val orbitGain = (1.65f / r).coerceIn(0.45f, 3.6f)
                                dyaw += (-vx * orbitGain)
                            }
                        }
                    }

                    // Radial 2D deadzone so diagonal & 360-degree movement isn't snapped to axes
                    val horizMag = hypot(vx, vz)
                    val (outVx, outVz) = if (horizMag > 0.11f) {
                        val scale = ((horizMag - 0.11f) / 0.89f).coerceIn(0f, 1f) / horizMag
                        ((vx * scale).coerceIn(-1f, 1f)) to ((vz * scale).coerceIn(-1f, 1f))
                    } else {
                        0f to 0f
                    }
                    val outVy = if (abs(vy) > 0.22f) vy else 0f

                    if (isPathRecording) {
                        val ms = System.currentTimeMillis()
                        val dMs = (ms - lastSampleMs).coerceIn(10L, 100L)
                        lastSampleMs = ms
                        if (recordedPath.size < 3600) {
                            recordedPath.add(ArPathSample(dMs, outVx, outVy, outVz, dyaw, dpitch))
                        }
                    }

                    val movingNow = (outVx != 0f || outVy != 0f || outVz != 0f)
                    if (movingNow || abs(dyaw) > 0.04f || abs(dpitch) > 0.04f) {
                        wasMoving = movingNow
                        onPoseDelta?.invoke(outVx, outVy, outVz, dyaw, dpitch)
                    } else if (wasMoving) {
                        wasMoving = false
                        onPoseDelta?.invoke(0f, 0f, 0f, 0f, 0f)
                    }
                }
                lastX = px; lastY = py; lastZ = pz
                lastQx = qx; lastQy = qy; lastQz = qz; lastQw = qw
                hasPrev = true
            }
        } catch (e: Exception) {
            onStatus?.invoke("AR UNAVAILABLE: ${e.javaClass.simpleName}")
        } finally {
            try { session?.pause(); session?.close() } catch (_: Exception) {}
            if (eglDisplay != EGL14.EGL_NO_DISPLAY) {
                EGL14.eglMakeCurrent(eglDisplay, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_SURFACE, EGL14.EGL_NO_CONTEXT)
                if (eglSurface != EGL14.EGL_NO_SURFACE) EGL14.eglDestroySurface(eglDisplay, eglSurface)
                if (eglContext != EGL14.EGL_NO_CONTEXT) EGL14.eglDestroyContext(eglDisplay, eglContext)
                EGL14.eglTerminate(eglDisplay)
            }
        }
    }
}
