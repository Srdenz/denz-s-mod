package com.realcam.fh6

import android.media.AudioAttributes
import android.media.AudioFormat
import android.media.AudioTrack
import android.os.Build
import java.net.InetSocketAddress
import java.net.Socket

/**
 * Connects to PC Hub TCP :5008 and plays live 48kHz stereo 16-bit PCM desktop audio
 * with minimal latency, while forwarding PCM frames to the MP4 recorder when active.
 */
class AudioStreamPlayer {

    @Volatile
    private var running = false
    @Volatile
    var isConnected = false
        private set

    private var worker: Thread? = null
    private var currentIp: String = ""

    var onPcmData: ((data: ByteArray, len: Int) -> Unit)? = null

    fun start(ip: String) {
        currentIp = ip
        stop()
        running = true
        worker = Thread { runLoop(ip) }.apply {
            isDaemon = true
            name = "DenzAudio"
            start()
        }
    }

    fun stop() {
        running = false
        isConnected = false
        worker?.interrupt()
        worker = null
    }

    private fun runLoop(ip: String) {
        val sampleRate = 48_000
        val channelCfg = AudioFormat.CHANNEL_OUT_STEREO
        val encoding = AudioFormat.ENCODING_PCM_16BIT
        val minBuf = AudioTrack.getMinBufferSize(sampleRate, channelCfg, encoding).coerceAtLeast(3840)

        while (running) {
            var socket: Socket? = null
            var track: AudioTrack? = null
            try {
                socket = Socket()
                socket.tcpNoDelay = true
                socket.receiveBufferSize = 8192
                socket.connect(InetSocketAddress(ip, 5008), 2500)

                val attrs = AudioAttributes.Builder()
                    .setUsage(AudioAttributes.USAGE_GAME)
                    .setContentType(AudioAttributes.CONTENT_TYPE_MUSIC)
                    .build()
                val fmt = AudioFormat.Builder()
                    .setSampleRate(sampleRate)
                    .setChannelMask(channelCfg)
                    .setEncoding(encoding)
                    .build()
                val builder = AudioTrack.Builder()
                    .setAudioAttributes(attrs)
                    .setAudioFormat(fmt)
                    .setBufferSizeInBytes(minBuf)
                    .setTransferMode(AudioTrack.MODE_STREAM)
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                    builder.setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY)
                }
                val at = builder.build()
                at.play()
                track = at
                isConnected = true

                val input = socket.getInputStream()
                val buf = ByteArray(1920) // 10ms @ 48kHz stereo 16-bit
                while (running) {
                    val avail = input.available()
                    if (avail > 15360) {
                        // Drain stale >80ms audio backlog after Wi-Fi stutter to stay synced
                        input.skip((avail - 3840).toLong())
                    }
                    val n = input.read(buf)
                    if (n <= 0) break
                    at.write(buf, 0, n)
                    onPcmData?.invoke(buf, n)
                }
            } catch (_: Exception) {
            } finally {
                isConnected = false
                try { track?.stop(); track?.release() } catch (_: Exception) {}
                try { socket?.close() } catch (_: Exception) {}
            }
            if (running) {
                try { Thread.sleep(600) } catch (_: InterruptedException) { break }
            }
        }
    }
}
