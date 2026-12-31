package com.realcam.fh6

import android.view.Surface
import kotlin.math.abs
import kotlin.math.hypot

/**
 * 360-degree omnidirectional step & stride detector using linear acceleration
 * (with optional hardware TYPE_STEP_DETECTOR boost).
 *
 * Outputs continuous normalized (vx, vy) stick values where:
 *   vx: -1.0 (left) .. +1.0 (right)
 *   vy: -1.0 (forward) .. +1.0 (backward)
 */
class StepWalkDetector {

    var onWalkVector: ((vx: Float, vy: Float) -> Unit)? = null

    @Volatile
    var enabled: Boolean = false
        set(value) {
            if (field != value) {
                field = value
                if (!value) {
                    resetAndStop()
                }
            }
        }

    private var smoothSide = 0f
    private var smoothFwd = 0f
    private var lastVertAccel = 0f
    private var stepEnergy = 0f
    private var lastStepMs = 0L
    private var lastEmitMs = 0L
    private var wasMoving = false

    fun onHardwareStep(nowMs: Long = System.currentTimeMillis()) {
        if (!enabled) return
        val dt = nowMs - lastStepMs
        if (dt in 160L..1200L) {
            val cadenceBoost = (650f / dt.toFloat()).coerceIn(0.65f, 1.0f)
            stepEnergy = maxOf(stepEnergy, cadenceBoost)
        } else {
            stepEnergy = maxOf(stepEnergy, 0.72f)
        }
        lastStepMs = nowMs
    }

    fun onLinearAcceleration(
        ax: Float,
        ay: Float,
        az: Float,
        displayRotation: Int,
        nowMs: Long = System.currentTimeMillis()
    ) {
        if (!enabled) return

        // Map device linear acceleration to screen-relative horizontal (side, fwd) and vertical (up)
        val sideAccel = when (displayRotation) {
            Surface.ROTATION_90 -> -ay
            Surface.ROTATION_270 -> ay
            Surface.ROTATION_180 -> -ax
            else -> ax
        }
        val upAccel = when (displayRotation) {
            Surface.ROTATION_90 -> ax
            Surface.ROTATION_270 -> -ax
            Surface.ROTATION_180 -> -ay
            else -> ay
        }
        val fwdAccel = -az

        // Smooth horizontal push vector for 360-degree direction
        val dirAlpha = 0.28f
        smoothSide += (sideAccel - smoothSide) * dirAlpha
        smoothFwd += (fwdAccel - smoothFwd) * dirAlpha

        // Detect footstep vertical bounce peak (high-pass style delta + threshold)
        val vertDelta = abs(upAccel - lastVertAccel)
        lastVertAccel = upAccel
        val horizMag = hypot(sideAccel, fwdAccel)

        val stepImpulse = upAccel > 1.35f || vertDelta > 2.1f || horizMag > 1.75f
        if (stepImpulse) {
            val dtStep = nowMs - lastStepMs
            if (dtStep > 200L) {
                val strength = ((maxOf(abs(upAccel), horizMag) - 1.0f) / 3.2f).coerceIn(0.45f, 1.0f)
                stepEnergy = maxOf(stepEnergy, strength)
                lastStepMs = nowMs
            }
        }

        // Smoothly decay step energy between footsteps
        val sinceStep = nowMs - lastStepMs
        if (sinceStep > 480L) {
            stepEnergy *= 0.72f
            if (stepEnergy < 0.08f) stepEnergy = 0f
        } else if (sinceStep > 140L) {
            stepEnergy *= 0.94f
        }

        // Throttle emissions to ~60Hz max
        if (nowMs - lastEmitMs < 16L) return
        lastEmitMs = nowMs

        if (stepEnergy <= 0.05f) {
            if (wasMoving) {
                wasMoving = false
                onWalkVector?.invoke(0f, 0f)
            }
            return
        }

        val vecMag = hypot(smoothSide, smoothFwd)
        val outX: Float
        val outY: Float
        if (vecMag > 0.35f) {
            // Full 360-degree omnidirectional normalized vector scaled by step energy
            val nx = smoothSide / vecMag
            val ny = -smoothFwd / vecMag // stick -Y is forward
            val speed = (stepEnergy * (vecMag / 1.8f).coerceIn(0.55f, 1.0f)).coerceIn(0.25f, 1.0f)
            outX = (nx * speed).coerceIn(-1f, 1f)
            outY = (ny * speed).coerceIn(-1f, 1f)
        } else {
            // Walking in place with minimal horizontal push -> smooth forward walk
            outX = 0f
            outY = -(stepEnergy * 0.72f).coerceIn(0.20f, 0.85f)
        }

        wasMoving = true
        onWalkVector?.invoke(outX, outY)
    }

    fun tickIdleTimeout(nowMs: Long = System.currentTimeMillis()) {
        if (!enabled || !wasMoving) return
        if (nowMs - lastStepMs > 550L) {
            resetAndStop()
        }
    }

    fun resetAndStop() {
        smoothSide = 0f
        smoothFwd = 0f
        stepEnergy = 0f
        if (wasMoving) {
            wasMoving = false
            onWalkVector?.invoke(0f, 0f)
        }
    }
}
