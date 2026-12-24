package com.realcam.fh6

import android.content.ContentValues
import android.content.Context
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Matrix
import android.graphics.Paint
import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaFormat
import android.media.MediaMuxer
import android.media.MediaScannerConnection
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.ParcelFileDescriptor
import android.provider.MediaStore
import android.view.Surface
import java.io.File
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

class PhoneVideoRecorder(private val context: Context) {

    private var codec: MediaCodec? = null
    private var inputSurface: Surface? = null
    private var muxer: MediaMuxer? = null
    private var trackIndex = -1
    private var muxerStarted = false
    private var startTimeNs = 0L
    private var videoWidth = 540
    private var videoHeight = 960

    private var pendingUri: Uri? = null
    private var pendingPfd: ParcelFileDescriptor? = null
    private var fallbackFile: File? = null

    private val lock = Any()
    @Volatile
    var isRecording = false
        private set

    private val paint = Paint(Paint.FILTER_BITMAP_FLAG)
    private val matrix = Matrix()
    private val bufferInfo = MediaCodec.BufferInfo()

    fun start(width: Int, height: Int): Boolean {
        synchronized(lock) {
            if (isRecording) return true
            videoWidth = if (width % 2 == 0) width else width - 1
            videoHeight = if (height % 2 == 0) height else height - 1

            val timestamp = SimpleDateFormat("yyyyMMdd_HHmmss", Locale.US).format(Date())
            val fileName = "denz_REC_$timestamp.mp4"

            try {
                val format = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, videoWidth, videoHeight).apply {
                    setInteger(MediaFormat.KEY_COLOR_FORMAT, MediaCodecInfo.CodecCapabilities.COLOR_FormatSurface)
                    setInteger(MediaFormat.KEY_BIT_RATE, 4_500_000)
                    setInteger(MediaFormat.KEY_FRAME_RATE, 30)
                    setInteger(MediaFormat.KEY_I_FRAME_INTERVAL, 1)
                }

                val enc = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
                enc.configure(format, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
                val surf = enc.createInputSurface()
                enc.start()

                val mx: MediaMuxer
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    val values = ContentValues().apply {
                        put(MediaStore.Video.Media.DISPLAY_NAME, fileName)
                        put(MediaStore.Video.Media.MIME_TYPE, "video/mp4")
                        put(MediaStore.Video.Media.RELATIVE_PATH, "${Environment.DIRECTORY_MOVIES}/denz")
                        put(MediaStore.Video.Media.IS_PENDING, 1)
                    }
                    val uri = context.contentResolver.insert(MediaStore.Video.Media.EXTERNAL_CONTENT_URI, values)
                        ?: throw IllegalStateException("MediaStore insert failed")
                    val pfd = context.contentResolver.openFileDescriptor(uri, "rw")
                        ?: throw IllegalStateException("Cannot open file descriptor")
                    pendingUri = uri
                    pendingPfd = pfd
                    mx = MediaMuxer(pfd.fileDescriptor, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
                } else {
                    val dir = File(context.getExternalFilesDir(Environment.DIRECTORY_MOVIES), "denz")
                    if (!dir.exists()) dir.mkdirs()
                    val out = File(dir, fileName)
                    fallbackFile = out
                    mx = MediaMuxer(out.absolutePath, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
                }

                codec = enc
                inputSurface = surf
                muxer = mx
                trackIndex = -1
                muxerStarted = false
                startTimeNs = System.nanoTime()
                isRecording = true
                return true
            } catch (_: Exception) {
                cleanupUnlocked()
                return false
            }
        }
    }

    fun writeFrame(bmp: Bitmap) {
        synchronized(lock) {
            if (!isRecording) return
            val surf = inputSurface ?: return
            val enc = codec ?: return
            if (bmp.isRecycled) return

            try {
                val canvas: Canvas = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                    surf.lockHardwareCanvas()
                } else {
                    surf.lockCanvas(null)
                }
                try {
                    canvas.drawColor(Color.BLACK)
                    val scale = maxOf(videoWidth.toFloat() / bmp.width, videoHeight.toFloat() / bmp.height)
                    val dx = (videoWidth - bmp.width * scale) * 0.5f
                    val dy = (videoHeight - bmp.height * scale) * 0.5f
                    matrix.reset()
                    matrix.postScale(scale, scale)
                    matrix.postTranslate(dx, dy)
                    canvas.drawBitmap(bmp, matrix, paint)
                } finally {
                    surf.unlockCanvasAndPost(canvas)
                }
                drainEncoder(enc, false)
            } catch (_: Exception) {}
        }
    }

    fun stop(): String {
        synchronized(lock) {
            if (!isRecording) return ""
            isRecording = false
            try {
                codec?.let { enc ->
                    enc.signalEndOfInputStream()
                    drainEncoder(enc, true)
                }
            } catch (_: Exception) {}

            val savedLabel = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                "Movies/denz"
            } else {
                fallbackFile?.name ?: "Movies/denz"
            }
            cleanupUnlocked()
            return savedLabel
        }
    }

    private fun drainEncoder(enc: MediaCodec, endOfStream: Boolean) {
        val mx = muxer ?: return
        while (true) {
            val outIdx = enc.dequeueOutputBuffer(bufferInfo, if (endOfStream) 10_000L else 0L)
            if (outIdx == MediaCodec.INFO_TRY_AGAIN_LATER) {
                if (!endOfStream) break
            } else if (outIdx == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                if (!muxerStarted) {
                    trackIndex = mx.addTrack(enc.outputFormat)
                    mx.start()
                    muxerStarted = true
                }
            } else if (outIdx >= 0) {
                val encodedData = enc.getOutputBuffer(outIdx)
                if (encodedData != null && (bufferInfo.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG) == 0) {
                    if (bufferInfo.size > 0 && muxerStarted) {
                        encodedData.position(bufferInfo.offset)
                        encodedData.limit(bufferInfo.offset + bufferInfo.size)
                        if (bufferInfo.presentationTimeUs == 0L) {
                            bufferInfo.presentationTimeUs = (System.nanoTime() - startTimeNs) / 1000L
                        }
                        mx.writeSampleData(trackIndex, encodedData, bufferInfo)
                    }
                }
                enc.releaseOutputBuffer(outIdx, false)
                if ((bufferInfo.flags and MediaCodec.BUFFER_FLAG_END_OF_STREAM) != 0) break
            }
        }
    }

    private fun cleanupUnlocked() {
        try { codec?.stop() } catch (_: Exception) {}
        try { codec?.release() } catch (_: Exception) {}
        codec = null
        try { inputSurface?.release() } catch (_: Exception) {}
        inputSurface = null

        try {
            if (muxerStarted) muxer?.stop()
        } catch (_: Exception) {}
        try { muxer?.release() } catch (_: Exception) {}
        muxer = null
        muxerStarted = false

        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            pendingUri?.let { uri ->
                try {
                    val values = ContentValues().apply { put(MediaStore.Video.Media.IS_PENDING, 0) }
                    context.contentResolver.update(uri, values, null, null)
                } catch (_: Exception) {}
            }
            try { pendingPfd?.close() } catch (_: Exception) {}
            pendingUri = null
            pendingPfd = null
        } else {
            fallbackFile?.let { f ->
                try {
                    MediaScannerConnection.scanFile(context, arrayOf(f.absolutePath), arrayOf("video/mp4"), null)
                } catch (_: Exception) {}
            }
            fallbackFile = null
        }
    }
}
