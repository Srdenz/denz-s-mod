package com.realcam.fh6

import android.content.ContentValues
import android.content.Context
import android.graphics.Color
import android.media.MediaCodec
import android.media.MediaFormat
import android.media.MediaMuxer
import android.media.MediaScannerConnection
import android.net.Uri
import android.os.Build
import android.os.Environment
import android.os.ParcelFileDescriptor
import android.provider.DocumentsContract
import android.provider.MediaStore
import android.util.AttributeSet
import android.view.Gravity
import android.view.SurfaceHolder
import android.view.SurfaceView
import android.widget.FrameLayout
import java.io.ByteArrayOutputStream
import java.io.File
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.Socket
import java.nio.ByteBuffer
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

class H264SurfaceView @JvmOverloads constructor(
    context: Context,
    attrs: AttributeSet? = null,
    defStyleAttr: Int = 0
) : FrameLayout(context, attrs, defStyleAttr), SurfaceHolder.Callback {

    private val surfaceView = SurfaceView(context).apply {
        layoutParams = LayoutParams(LayoutParams.MATCH_PARENT, LayoutParams.MATCH_PARENT, Gravity.CENTER)
    }

    @Volatile private var surfaceReady = false
    @Volatile private var running = false
    private var streamThread: Thread? = null
    private var currentIp: String = ""

    private var videoW = 16
    private var videoH = 9

    var onFallbackNeeded: (() -> Unit)? = null
    var onResolutionChanged: ((w: Int, h: Int) -> Unit)? = null
    var hasAudioStream: (() -> Boolean)? = null
    var customTreeUri: Uri? = null
    var customFolderLabel: String = "Movies/denz"

    // Zero-reencode MP4 recording directly from H.264 NALs + optional AAC audio from PC PCM
    private val recLock = Any()
    @Volatile var isRecording = false
        private set
    private var muxer: MediaMuxer? = null
    private var trackIdx = -1
    private var audioTrackIdx = -1
    private var audioCodec: MediaCodec? = null
    private val audioBufInfo = MediaCodec.BufferInfo()
    private var muxerStarted = false
    private var waitingForKeyframe = true
    private var recStartNs = 0L
    private var pendingUri: Uri? = null
    private var customDocUri: Uri? = null
    private var pendingPfd: ParcelFileDescriptor? = null
    private var fallbackFile: File? = null
    private var currentOutputFormat: MediaFormat? = null
    private var latestSps: ByteArray? = null
    private var latestPps: ByteArray? = null

    init {
        setBackgroundColor(Color.parseColor("#050608"))
        addView(surfaceView)
        surfaceView.holder.addCallback(this)
    }

    override fun surfaceCreated(holder: SurfaceHolder) {
        surfaceReady = true
        if (currentIp.isNotEmpty() && !running) {
            startStream(currentIp)
        }
    }

    override fun surfaceChanged(holder: SurfaceHolder, format: Int, width: Int, height: Int) {
        updateAspectFit()
    }

    override fun surfaceDestroyed(holder: SurfaceHolder) {
        surfaceReady = false
        stopStream()
    }

    private fun updateAspectFit() {
        val pw = width
        val ph = height
        if (pw <= 0 || ph <= 0 || videoW <= 0 || videoH <= 0) return
        val scale = minOf(pw.toFloat() / videoW, ph.toFloat() / videoH)
        val tw = (videoW * scale).toInt().coerceAtLeast(1)
        val th = (videoH * scale).toInt().coerceAtLeast(1)
        post {
            val lp = surfaceView.layoutParams as LayoutParams
            if (lp.width != tw || lp.height != th) {
                lp.width = tw
                lp.height = th
                lp.gravity = Gravity.CENTER
                surfaceView.layoutParams = lp
            }
        }
    }

    fun startStream(ip: String) {
        currentIp = ip
        if (!surfaceReady) return
        stopStream()
        running = true
        streamThread = Thread {
            if (ip != "127.0.0.1") {
                val gotUdp = runUdpLoop(ip)
                if (running && !gotUdp) {
                    runLoop(ip)
                }
            } else {
                runLoop(ip)
            }
        }.apply { isDaemon = true; start() }
    }

    fun stopStream() {
        running = false
        streamThread?.interrupt()
        streamThread = null
    }

    fun startRecording(): Boolean {
        synchronized(recLock) {
            if (isRecording) return true
            val fmt = currentOutputFormat ?: run {
                if (videoW <= 16 || videoH <= 16) return false
                val sps = latestSps ?: return false
                val pps = latestPps ?: return false
                MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, videoW, videoH).apply {
                    setByteBuffer("csd-0", ByteBuffer.wrap(sps))
                    setByteBuffer("csd-1", ByteBuffer.wrap(pps))
                }
            }
            val ts = SimpleDateFormat("yyyyMMdd_HHmmss", Locale.US).format(Date())
            val fileName = "denz_REC_$ts.mp4"
            try {
                val mx: MediaMuxer
                val tree = customTreeUri
                if (tree != null) {
                    val docId = DocumentsContract.getTreeDocumentId(tree)
                    val parentDoc = DocumentsContract.buildDocumentUriUsingTree(tree, docId)
                    val docUri = DocumentsContract.createDocument(context.contentResolver, parentDoc, "video/mp4", fileName)
                        ?: return false
                    val pfd = context.contentResolver.openFileDescriptor(docUri, "rw") ?: return false
                    customDocUri = docUri
                    pendingUri = null
                    pendingPfd = pfd
                    mx = MediaMuxer(pfd.fileDescriptor, MediaMuxer.OutputFormat.MUXER_OUTPUT_MPEG_4)
                } else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    val values = ContentValues().apply {
                        put(MediaStore.Video.Media.DISPLAY_NAME, fileName)
                        put(MediaStore.Video.Media.MIME_TYPE, "video/mp4")
                        put(MediaStore.Video.Media.RELATIVE_PATH, "${Environment.DIRECTORY_MOVIES}/denz")
                        put(MediaStore.Video.Media.IS_PENDING, 1)
                    }
                    val uri = context.contentResolver.insert(MediaStore.Video.Media.EXTERNAL_CONTENT_URI, values)
                        ?: return false
                    val pfd = context.contentResolver.openFileDescriptor(uri, "rw") ?: return false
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
                trackIdx = mx.addTrack(fmt)
                if (hasAudioStream?.invoke() == true) {
                    try {
                        val aacFmt = MediaFormat.createAudioFormat(MediaFormat.MIMETYPE_AUDIO_AAC, 48_000, 2).apply {
                            setInteger(MediaFormat.KEY_AAC_PROFILE, android.media.MediaCodecInfo.CodecProfileLevel.AACObjectLC)
                            setInteger(MediaFormat.KEY_BIT_RATE, 128_000)
                            setInteger(MediaFormat.KEY_MAX_INPUT_SIZE, 16384)
                            // Standard AudioSpecificConfig for 48kHz stereo AAC-LC
                            setByteBuffer("csd-0", ByteBuffer.wrap(byteArrayOf(0x11, 0x90.toByte())))
                        }
                        val ac = MediaCodec.createEncoderByType(MediaFormat.MIMETYPE_AUDIO_AAC)
                        ac.configure(aacFmt, null, null, MediaCodec.CONFIGURE_FLAG_ENCODE)
                        ac.start()
                        audioCodec = ac
                        audioTrackIdx = mx.addTrack(aacFmt)
                    } catch (_: Exception) {
                        try { audioCodec?.release() } catch (_: Exception) {}
                        audioCodec = null
                        audioTrackIdx = -1
                    }
                } else {
                    audioTrackIdx = -1
                }
                mx.start()
                muxer = mx
                muxerStarted = true
                waitingForKeyframe = true
                recStartNs = System.nanoTime()
                isRecording = true
                return true
            } catch (_: Exception) {
                cleanupRecorderUnlocked()
                return false
            }
        }
    }

    fun stopRecording(): String {
        synchronized(recLock) {
            if (!isRecording) return ""
            isRecording = false
            val label = when {
                customDocUri != null -> customFolderLabel
                Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q -> "Movies/denz"
                else -> fallbackFile?.name ?: "Movies/denz"
            }
            cleanupRecorderUnlocked()
            return label
        }
    }

    private fun cleanupRecorderUnlocked() {
        try { audioCodec?.stop(); audioCodec?.release() } catch (_: Exception) {}
        audioCodec = null
        audioTrackIdx = -1
        try { if (muxerStarted) muxer?.stop() } catch (_: Exception) {}
        try { muxer?.release() } catch (_: Exception) {}
        muxer = null
        muxerStarted = false
        if (customDocUri != null) {
            try { pendingPfd?.close() } catch (_: Exception) {}
            customDocUri = null
            pendingPfd = null
        } else if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
            pendingUri?.let { uri ->
                try {
                    val v = ContentValues().apply { put(MediaStore.Video.Media.IS_PENDING, 0) }
                    context.contentResolver.update(uri, v, null, null)
                } catch (_: Exception) {}
            }
            try { pendingPfd?.close() } catch (_: Exception) {}
            pendingUri = null
            pendingPfd = null
        } else {
            fallbackFile?.let { f ->
                try { MediaScannerConnection.scanFile(context, arrayOf(f.absolutePath), arrayOf("video/mp4"), null) } catch (_: Exception) {}
            }
            fallbackFile = null
        }
    }

    private fun writeNalToMuxer(nal: ByteArray, nalType: Int) {
        synchronized(recLock) {
            if (!isRecording || !muxerStarted) return
            val mx = muxer ?: return
            if (nalType == 7 || nalType == 8) return
            if (waitingForKeyframe) {
                if (nalType != 5) return
                waitingForKeyframe = false
                recStartNs = System.nanoTime()
            }
            try {
                val info = MediaCodec.BufferInfo().apply {
                    offset = 0
                    size = nal.size
                    presentationTimeUs = maxOf(0L, (System.nanoTime() - recStartNs) / 1000L)
                    flags = if (nalType == 5) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0
                }
                mx.writeSampleData(trackIdx, ByteBuffer.wrap(nal), info)
            } catch (_: Exception) {}
        }
    }

    fun feedAudioPcm(pcm: ByteArray, len: Int) {
        if (!isRecording || len <= 0) return
        synchronized(recLock) {
            if (!isRecording || !muxerStarted || waitingForKeyframe || audioTrackIdx < 0) return
            val ac = audioCodec ?: return
            val mx = muxer ?: return
            try {
                val inIdx = ac.dequeueInputBuffer(0L)
                if (inIdx >= 0) {
                    val inBuf = ac.getInputBuffer(inIdx)
                    inBuf?.clear()
                    val toCopy = minOf(len, inBuf?.remaining() ?: 0)
                    inBuf?.put(pcm, 0, toCopy)
                    val ptsUs = maxOf(0L, (System.nanoTime() - recStartNs) / 1000L)
                    ac.queueInputBuffer(inIdx, 0, toCopy, ptsUs, 0)
                }
                while (true) {
                    val outIdx = ac.dequeueOutputBuffer(audioBufInfo, 0L)
                    if (outIdx >= 0) {
                        val outBuf = ac.getOutputBuffer(outIdx)
                        if (outBuf != null && (audioBufInfo.flags and MediaCodec.BUFFER_FLAG_CODEC_CONFIG) == 0 && audioBufInfo.size > 0) {
                            outBuf.position(audioBufInfo.offset)
                            outBuf.limit(audioBufInfo.offset + audioBufInfo.size)
                            mx.writeSampleData(audioTrackIdx, outBuf, audioBufInfo)
                        }
                        ac.releaseOutputBuffer(outIdx, false)
                    } else break
                }
            } catch (_: Exception) {}
        }
    }

    private fun runUdpLoop(ip: String): Boolean {
        var udpSock: DatagramSocket? = null
        var codec: MediaCodec? = null
        var receivedAny = false
        try {
            val addr = InetAddress.getByName(ip)
            udpSock = DatagramSocket()
            udpSock.receiveBufferSize = 256 * 1024
            udpSock.soTimeout = 1000

            val hello = byteArrayOf('V'.code.toByte(), 'I'.code.toByte(), 'D'.code.toByte(), 0)
            udpSock.send(DatagramPacket(hello, hello.size, addr, 5009))
            var lastHelloMs = System.currentTimeMillis()
            val startMs = lastHelloMs

            var sps: ByteArray? = null
            var pps: ByteArray? = null
            var configured = false
            val bufInfo = MediaCodec.BufferInfo()

            fun initCodec(s: ByteArray, p: ByteArray) {
                try { codec?.stop(); codec?.release() } catch (_: Exception) {}
                if (!surfaceReady) return
                val fmt = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, 2560, 1440).apply {
                    setByteBuffer("csd-0", ByteBuffer.wrap(s))
                    setByteBuffer("csd-1", ByteBuffer.wrap(p))
                    setInteger(MediaFormat.KEY_PRIORITY, 0)
                    setInteger(MediaFormat.KEY_OPERATING_RATE, Short.MAX_VALUE.toInt())
                    if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                        setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
                    }
                }
                val c = MediaCodec.createDecoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
                c.configure(fmt, surfaceView.holder.surface, null, 0)
                c.start()
                codec = c
                configured = true
            }

            fun drainOutputs(c: MediaCodec) {
                val readyIds = ArrayList<Int>(4)
                while (true) {
                    val outIdx = c.dequeueOutputBuffer(bufInfo, 0L)
                    if (outIdx == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                        val outFmt = c.outputFormat
                        currentOutputFormat = outFmt
                        val w = outFmt.getInteger(MediaFormat.KEY_WIDTH)
                        val h = outFmt.getInteger(MediaFormat.KEY_HEIGHT)
                        if (w > 0 && h > 0 && (w != videoW || h != videoH)) {
                            videoW = w
                            videoH = h
                            updateAspectFit()
                            onResolutionChanged?.invoke(w, h)
                        }
                    } else if (outIdx >= 0) {
                        readyIds.add(outIdx)
                    } else break
                }
                for (i in readyIds.indices) {
                    c.releaseOutputBuffer(readyIds[i], i == readyIds.lastIndex)
                }
            }

            fun handleNal(nalWithStartCode: ByteArray) {
                if (nalWithStartCode.size < 5) return
                val scLen = if (nalWithStartCode[0] == 0.toByte() && nalWithStartCode[1] == 0.toByte() &&
                    nalWithStartCode[2] == 0.toByte() && nalWithStartCode[3] == 1.toByte()) 4 else 3
                val nalType = nalWithStartCode[scLen].toInt() and 0x1F

                if (nalType == 7) {
                    val changed = sps == null || !sps!!.contentEquals(nalWithStartCode)
                    sps = nalWithStartCode
                    latestSps = nalWithStartCode
                    if (changed && pps != null) initCodec(sps!!, pps!!)
                    return
                }
                if (nalType == 8) {
                    val changed = pps == null || !pps!!.contentEquals(nalWithStartCode)
                    pps = nalWithStartCode
                    latestPps = nalWithStartCode
                    if (sps != null && (!configured || changed)) initCodec(sps!!, pps!!)
                    return
                }
                if (!configured) return
                val c = codec ?: return

                writeNalToMuxer(nalWithStartCode, nalType)
                drainOutputs(c)
                val inIdx = c.dequeueInputBuffer(20000L)
                if (inIdx >= 0) {
                    val inBuf = c.getInputBuffer(inIdx)
                    inBuf?.clear()
                    inBuf?.put(nalWithStartCode)
                    c.queueInputBuffer(inIdx, 0, nalWithStartCode.size, System.nanoTime() / 1000L, 0)
                }
                drainOutputs(c)
            }

            val pktBuf = ByteArray(1500)
            val pkt = DatagramPacket(pktBuf, pktBuf.size)
            var curNalId = -1L
            var curTotal = 0
            var curChunks: Array<ByteArray?>? = null
            var curCount = 0

            while (running) {
                val now = System.currentTimeMillis()
                if (now - lastHelloMs >= 1200L) {
                    udpSock.send(DatagramPacket(hello, hello.size, addr, 5009))
                    lastHelloMs = now
                }
                if (!receivedAny && now - startMs > 2600L) {
                    return false
                }
                try {
                    udpSock.receive(pkt)
                } catch (_: java.net.SocketTimeoutException) {
                    continue
                }
                val len = pkt.length
                if (len <= 10 || pktBuf[0] != 'D'.code.toByte() || pktBuf[1] != 'V'.code.toByte()) continue
                receivedAny = true

                val bb = ByteBuffer.wrap(pktBuf, 2, 8)
                val nalId = bb.int.toLong() and 0xFFFFFFFFL
                val idx = bb.short.toInt() and 0xFFFF
                val total = bb.short.toInt() and 0xFFFF
                if (total <= 0 || total > 512 || idx >= total) continue

                if (nalId != curNalId) {
                    curNalId = nalId
                    curTotal = total
                    curChunks = arrayOfNulls(total)
                    curCount = 0
                }
                val arr = curChunks ?: continue
                if (arr[idx] == null) {
                    val chunk = pktBuf.copyOfRange(10, len)
                    arr[idx] = chunk
                    curCount++
                    if (curCount == curTotal) {
                        var totalBytes = 0
                        for (cPart in arr) totalBytes += cPart?.size ?: 0
                        val full = ByteArray(totalBytes)
                        var off = 0
                        for (cPart in arr) {
                            if (cPart != null) {
                                System.arraycopy(cPart, 0, full, off, cPart.size)
                                off += cPart.size
                            }
                        }
                        curChunks = null
                        handleNal(full)
                    }
                }
            }
        } catch (_: Exception) {
        } finally {
            try { codec?.stop(); codec?.release() } catch (_: Exception) {}
            try { udpSock?.close() } catch (_: Exception) {}
        }
        return receivedAny
    }

    private fun runLoop(ip: String) {
        var failCount = 0
        while (running) {
            var socket: Socket? = null
            var codec: MediaCodec? = null
            try {
                socket = Socket()
                socket.tcpNoDelay = true
                socket.receiveBufferSize = 64 * 1024
                socket.connect(InetSocketAddress(ip, 5006), 2500)
                failCount = 0

                val input = socket.getInputStream()
                val readBuf = ByteArray(8192)
                val nalAcc = ByteArrayOutputStream(262144)
                var sps: ByteArray? = null
                var pps: ByteArray? = null
                var configured = false
                val bufInfo = MediaCodec.BufferInfo()

                fun initCodec(s: ByteArray, p: ByteArray) {
                    try { codec?.stop(); codec?.release() } catch (_: Exception) {}
                    if (!surfaceReady) return
                    val fmt = MediaFormat.createVideoFormat(MediaFormat.MIMETYPE_VIDEO_AVC, 2560, 1440).apply {
                        setByteBuffer("csd-0", ByteBuffer.wrap(s))
                        setByteBuffer("csd-1", ByteBuffer.wrap(p))
                        setInteger(MediaFormat.KEY_PRIORITY, 0)
                        setInteger(MediaFormat.KEY_OPERATING_RATE, Short.MAX_VALUE.toInt())
                        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                            setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
                        }
                    }
                    val c = MediaCodec.createDecoderByType(MediaFormat.MIMETYPE_VIDEO_AVC)
                    c.configure(fmt, surfaceView.holder.surface, null, 0)
                    c.start()
                    codec = c
                    configured = true
                }

                fun handleNal(nalWithStartCode: ByteArray) {
                    if (nalWithStartCode.size < 5) return
                    val scLen = if (nalWithStartCode[0] == 0.toByte() && nalWithStartCode[1] == 0.toByte() &&
                        nalWithStartCode[2] == 0.toByte() && nalWithStartCode[3] == 1.toByte()) 4 else 3
                    val nalType = nalWithStartCode[scLen].toInt() and 0x1F

                    if (nalType == 7) {
                        val changed = sps == null || !sps!!.contentEquals(nalWithStartCode)
                        sps = nalWithStartCode
                        latestSps = nalWithStartCode
                        if (changed && pps != null) initCodec(sps!!, pps!!)
                        return
                    }
                    if (nalType == 8) {
                        val changed = pps == null || !pps!!.contentEquals(nalWithStartCode)
                        pps = nalWithStartCode
                        latestPps = nalWithStartCode
                        if (sps != null && (!configured || changed)) initCodec(sps!!, pps!!)
                        return
                    }
                    if (!configured) return
                    val c = codec ?: return

                    writeNalToMuxer(nalWithStartCode, nalType)

                    fun drainOutputs() {
                        val readyIds = ArrayList<Int>(4)
                        while (true) {
                            val outIdx = c.dequeueOutputBuffer(bufInfo, 0L)
                            if (outIdx == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED) {
                                val outFmt = c.outputFormat
                                currentOutputFormat = outFmt
                                val w = outFmt.getInteger(MediaFormat.KEY_WIDTH)
                                val h = outFmt.getInteger(MediaFormat.KEY_HEIGHT)
                                if (w > 0 && h > 0 && (w != videoW || h != videoH)) {
                                    videoW = w
                                    videoH = h
                                    updateAspectFit()
                                    onResolutionChanged?.invoke(w, h)
                                }
                            } else if (outIdx >= 0) {
                                readyIds.add(outIdx)
                            } else break
                        }
                        // Drop stale queued frames and render only the newest one to prevent Wi-Fi latency buildup
                        for (i in readyIds.indices) {
                            val isLatest = (i == readyIds.lastIndex)
                            c.releaseOutputBuffer(readyIds[i], isLatest)
                        }
                    }

                    drainOutputs()
                    val inIdx = c.dequeueInputBuffer(50000L)
                    if (inIdx >= 0) {
                        val inBuf = c.getInputBuffer(inIdx)
                        inBuf?.clear()
                        inBuf?.put(nalWithStartCode)
                        c.queueInputBuffer(inIdx, 0, nalWithStartCode.size, System.nanoTime() / 1000L, 0)
                    }
                    drainOutputs()
                }

                // Fast bulk-slice Annex-B stream scanner (zero per-byte synchronized write overhead)
                var zeroCount = 0
                var hasStart = false
                while (running) {
                    val n = input.read(readBuf)
                    if (n <= 0) break
                    var sliceStart = 0
                    for (i in 0 until n) {
                        val b = readBuf[i].toInt() and 0xFF
                        if (b == 0) {
                            zeroCount++
                        } else if (b == 1 && zeroCount >= 2) {
                            val scLen = if (zeroCount >= 3) 4 else 3
                            if (i + 1 > sliceStart) {
                                nalAcc.write(readBuf, sliceStart, (i + 1) - sliceStart)
                            }
                            sliceStart = i + 1
                            val full = nalAcc.toByteArray()
                            if (hasStart && full.size > scLen) {
                                val prevNal = full.copyOfRange(0, full.size - scLen)
                                handleNal(prevNal)
                            }
                            nalAcc.reset()
                            if (scLen == 4) nalAcc.write(0)
                            nalAcc.write(0); nalAcc.write(0); nalAcc.write(1)
                            hasStart = true
                            zeroCount = 0
                        } else {
                            zeroCount = 0
                        }
                    }
                    if (sliceStart < n) {
                        nalAcc.write(readBuf, sliceStart, n - sliceStart)
                    }
                }
            } catch (_: Exception) {
                failCount++
                if (failCount >= 2) {
                    onFallbackNeeded?.invoke()
                }
                try { Thread.sleep(450) } catch (_: InterruptedException) { break }
            } finally {
                try { codec?.stop(); codec?.release() } catch (_: Exception) {}
                try { socket?.close() } catch (_: Exception) {}
            }
            if (running) {
                try { Thread.sleep(80) } catch (_: InterruptedException) { break }
            }
        }
    }
}
