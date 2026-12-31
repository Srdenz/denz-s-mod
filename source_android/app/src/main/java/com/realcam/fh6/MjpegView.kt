package com.realcam.fh6

import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Matrix
import android.graphics.Paint
import android.util.AttributeSet
import android.view.View
import java.util.concurrent.atomic.AtomicBoolean

class MjpegView @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null,
    defStyleAttr: Int = 0
) : View(context, attrs, defStyleAttr) {

    @Volatile
    private var currentBitmap: Bitmap? = null
    private val drawPending = AtomicBoolean(false)
    private val drawMatrix = Matrix()
    private val paint = Paint(Paint.FILTER_BITMAP_FLAG)

    fun setFrame(bmp: Bitmap?) {
        currentBitmap = bmp
        if (drawPending.compareAndSet(false, true)) {
            postInvalidateOnAnimation()
        }
    }

    fun clearFrame() {
        currentBitmap = null
        postInvalidate()
    }

    override fun onDraw(canvas: Canvas) {
        drawPending.set(false)
        canvas.drawColor(Color.parseColor("#050608"))
        val bmp = currentBitmap ?: return
        if (bmp.isRecycled || width == 0 || height == 0) return

        val vw = width.toFloat()
        val vh = height.toFloat()
        val bw = bmp.width.toFloat()
        val bh = bmp.height.toFloat()

        val scale = minOf(vw / bw, vh / bh)
        val dx = (vw - bw * scale) * 0.5f
        val dy = (vh - bh * scale) * 0.5f

        drawMatrix.reset()
        drawMatrix.postScale(scale, scale)
        drawMatrix.postTranslate(dx, dy)
        canvas.drawBitmap(bmp, drawMatrix, paint)
    }
}
