package com.realcam.fh6

import android.content.Context
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.util.AttributeSet
import android.view.View
import kotlin.math.abs
import kotlin.math.cos
import kotlin.math.sin

class ViewfinderOverlay @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null,
    defStyleAttr: Int = 0
) : View(context, attrs, defStyleAttr) {

    var gyroActive = false
        set(value) {
            field = value
            invalidate()
        }

    var arActive = false
        set(value) {
            field = value
            invalidate()
        }

    var arModeLabel = "6DOF"
    var arRollDeg = 0f
    var arPitchDeg = 0f
    var arDistMeters = 0f
    var arPathState = ""

    private val gridPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.argb(30, 255, 255, 255)
        strokeWidth = 1.2f
    }

    private val reticlePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.argb(120, 255, 255, 255)
        style = Paint.Style.STROKE
        strokeWidth = 2f
    }

    private val reticleActivePaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.argb(235, 255, 255, 255)
        style = Paint.Style.STROKE
        strokeWidth = 2.5f
    }

    private val horizonPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.argb(160, 255, 255, 255)
        strokeWidth = 2.5f
    }

    private val levelPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.WHITE
        strokeWidth = 3.5f
    }

    private val textPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
        color = Color.argb(225, 255, 255, 255)
        textSize = 24f
        isFakeBoldText = true
    }

    fun updateArHud(mode: String, rollDeg: Float, pitchDeg: Float, distM: Float, pathState: String) {
        arModeLabel = mode
        arRollDeg = rollDeg
        arPitchDeg = pitchDeg
        arDistMeters = distM
        arPathState = pathState
        postInvalidate()
    }

    override fun onDraw(canvas: Canvas) {
        super.onDraw(canvas)
        val w = width.toFloat()
        val h = height.toFloat()
        val cx = w * 0.5f
        val cy = h * 0.5f

        // Rule of thirds lines
        canvas.drawLine(w / 3f, 0f, w / 3f, h, gridPaint)
        canvas.drawLine(w * 2f / 3f, 0f, w * 2f / 3f, h, gridPaint)
        canvas.drawLine(0f, h / 3f, w, h / 3f, gridPaint)
        canvas.drawLine(0f, h * 2f / 3f, w, h * 2f / 3f, gridPaint)

        // Center camera focus reticle
        val p = if (gyroActive || arActive) reticleActivePaint else reticlePaint
        val bracket = 34f
        val gap = 14f

        canvas.drawLine(cx - bracket, cy - gap, cx - bracket, cy - bracket, p)
        canvas.drawLine(cx - bracket, cy - bracket, cx - gap, cy - bracket, p)
        canvas.drawLine(cx + gap, cy - bracket, cx + bracket, cy - bracket, p)
        canvas.drawLine(cx + bracket, cy - bracket, cx + bracket, cy - gap, p)
        canvas.drawLine(cx - bracket, cy + gap, cx - bracket, cy + bracket, p)
        canvas.drawLine(cx - bracket, cy + bracket, cx - gap, cy + bracket, p)
        canvas.drawLine(cx + gap, cy + bracket, cx + bracket, cy + bracket, p)
        canvas.drawLine(cx + bracket, cy + bracket, cx + bracket, cy + gap, p)

        // AR Artificial Horizon Leveler & Telemetry
        if (arActive) {
            val rad = Math.toRadians(arRollDeg.toDouble())
            val halfLen = 78f
            val dx = (cos(rad) * halfLen).toFloat()
            val dy = (sin(rad) * halfLen).toFloat()
            val yOff = (arPitchDeg * 1.4f).coerceIn(-90f, 90f)
            val hp = if (abs(arRollDeg) < 1.8f) levelPaint else horizonPaint

            canvas.drawLine(cx - dx, cy + yOff - dy, cx - 22f * cos(rad).toFloat(), cy + yOff - 22f * sin(rad).toFloat(), hp)
            canvas.drawLine(cx + 22f * cos(rad).toFloat(), cy + yOff + 22f * sin(rad).toFloat(), cx + dx, cy + yOff + dy, hp)

            val info = buildString {
                append("AR $arModeLabel  •  ${String.format("%.2fm", arDistMeters)}  •  R:${arRollDeg.toInt()}°")
                if (arPathState.isNotEmpty()) append("  •  $arPathState")
            }
            canvas.drawText(info, 28f, h * 0.14f, textPaint)
        }
    }
}
