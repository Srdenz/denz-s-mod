package com.realcam.fh6

import android.app.Dialog
import android.content.Context
import android.graphics.Color
import android.graphics.ImageFormat
import android.os.Bundle
import android.view.Gravity
import android.view.ViewGroup
import android.view.Window
import android.widget.Button
import android.widget.FrameLayout
import android.widget.TextView
import androidx.camera.core.CameraSelector
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.Preview
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.core.content.ContextCompat
import androidx.lifecycle.LifecycleOwner
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.MultiFormatReader
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.common.GlobalHistogramBinarizer
import com.google.zxing.common.HybridBinarizer
import java.util.concurrent.Executors

class QrScannerDialog(
    context: Context,
    private val lifecycleOwner: LifecycleOwner,
    private val onScanned: (String) -> Unit
) : Dialog(context) {

    private val cameraExecutor = Executors.newSingleThreadExecutor()
    private var cameraProvider: ProcessCameraProvider? = null
    @Volatile private var delivered = false

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        requestWindowFeature(Window.FEATURE_NO_TITLE)

        val root = FrameLayout(context).apply {
            setBackgroundColor(Color.BLACK)
        }

        val previewView = PreviewView(context).apply {
            layoutParams = FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.MATCH_PARENT
            )
        }
        root.addView(previewView)

        val title = TextView(context).apply {
            text = "SCAN PC QR CODE"
            setTextColor(Color.WHITE)
            textSize = 14f
            setPadding(32, 42, 32, 16)
            setBackgroundColor(Color.parseColor("#99000000"))
            gravity = Gravity.CENTER
            layoutParams = FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
                Gravity.TOP
            )
        }
        root.addView(title)

        val closeBtn = Button(context).apply {
            text = "CANCEL"
            setTextColor(Color.BLACK)
            setBackgroundColor(Color.WHITE)
            layoutParams = FrameLayout.LayoutParams(
                ViewGroup.LayoutParams.WRAP_CONTENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
                Gravity.BOTTOM or Gravity.CENTER_HORIZONTAL
            ).apply { bottomMargin = 48 }
            setOnClickListener { dismiss() }
        }
        root.addView(closeBtn)

        setContentView(root)
        window?.setLayout(ViewGroup.LayoutParams.MATCH_PARENT, ViewGroup.LayoutParams.MATCH_PARENT)

        val future = ProcessCameraProvider.getInstance(context)
        future.addListener({
            try {
                val provider = future.get()
                cameraProvider = provider
                val preview = Preview.Builder().build().also {
                    it.surfaceProvider = previewView.surfaceProvider
                }
                val reader = MultiFormatReader().apply {
                    setHints(
                        mapOf(
                            DecodeHintType.POSSIBLE_FORMATS to listOf(BarcodeFormat.QR_CODE),
                            DecodeHintType.TRY_HARDER to true
                        )
                    )
                }
                val analysis = ImageAnalysis.Builder()
                    .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
                    .build()
                analysis.setAnalyzer(cameraExecutor) { proxy ->
                    try {
                        if (!delivered && (proxy.format == ImageFormat.YUV_420_888 ||
                                proxy.format == ImageFormat.YUV_422_888 ||
                                proxy.format == ImageFormat.YUV_444_888)) {
                            val plane = proxy.planes[0]
                            val buf = plane.buffer
                            buf.rewind()
                            val w = proxy.width
                            val h = proxy.height
                            val stride = plane.rowStride
                            val data = ByteArray(w * h)
                            if (stride == w) {
                                buf.get(data, 0, w * h)
                            } else {
                                val rowBuf = ByteArray(stride)
                                for (row in 0 until h) {
                                    val toRead = minOf(stride, buf.remaining())
                                    buf.get(rowBuf, 0, toRead)
                                    System.arraycopy(rowBuf, 0, data, row * w, minOf(w, toRead))
                                }
                            }
                            val src = PlanarYUVLuminanceSource(data, w, h, 0, 0, w, h, false)
                            val res = try {
                                reader.decode(BinaryBitmap(HybridBinarizer(src)))
                            } catch (_: Exception) {
                                reader.decode(BinaryBitmap(GlobalHistogramBinarizer(src)))
                            }
                            delivered = true
                            previewView.post {
                                onScanned(res.text)
                                dismiss()
                            }
                        }
                    } catch (_: Exception) {
                    } finally {
                        proxy.close()
                    }
                }
                provider.unbindAll()
                provider.bindToLifecycle(lifecycleOwner, CameraSelector.DEFAULT_BACK_CAMERA, preview, analysis)
            } catch (_: Exception) {
                dismiss()
            }
        }, ContextCompat.getMainExecutor(context))
    }

    override fun onStop() {
        super.onStop()
        try { cameraProvider?.unbindAll() } catch (_: Exception) {}
        cameraExecutor.shutdownNow()
    }
}
