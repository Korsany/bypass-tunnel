package dev.bypasstunnel.app

import java.io.ByteArrayOutputStream

/**
 * Port of Sloy's sse.rs: incremental byte-level SSE decoder that preserves multibyte UTF-8
 * sequences split across arbitrary TCP chunks.
 */
class SseDecoder {
    private val buf = ByteArrayOutputStream()
    private val pending = mutableListOf<String>()

    fun push(chunk: ByteArray, length: Int = chunk.size): List<String> {
        if (length <= 0) return emptyList()
        buf.write(chunk, 0, length)
        val out = mutableListOf<String>()
        val bytes = buf.toByteArray()
        var start = 0

        while (true) {
            var nl = -1
            for (i in start until bytes.size) {
                if (bytes[i] == '\n'.code.toByte()) {
                    nl = i
                    break
                }
            }
            if (nl < 0) break

            var end = nl
            if (end > start && bytes[end - 1] == '\r'.code.toByte()) {
                end--
            }
            if (end == start) {
                if (pending.isNotEmpty()) {
                    out += pending.joinToString("\n")
                    pending.clear()
                }
            } else if (bytes[start] != ':'.code.toByte()) {
                val line = String(bytes, start, end - start, Charsets.UTF_8)
                if (line.startsWith("data:")) {
                    val rest = line.substring(5)
                    pending += if (rest.startsWith(' ')) rest.substring(1) else rest
                }
            }
            start = nl + 1
        }

        buf.reset()
        val remaining = bytes.size - start
        if (remaining > 0) {
            if (remaining > MAX_BUFFER_BYTES) {
                pending.clear()
            } else {
                buf.write(bytes, start, remaining)
            }
        }
        return out
    }

    /** Flushes any trailing data line if the server closed without a final blank line. */
    fun finish(): List<String> {
        val out = mutableListOf<String>()
        if (buf.size() > 0) {
            val rest = String(buf.toByteArray(), Charsets.UTF_8).trimEnd('\r', '\n')
            buf.reset()
            if (rest.startsWith("data:")) {
                val data = rest.substring(5)
                pending += if (data.startsWith(' ')) data.substring(1) else data
            }
        }
        if (pending.isNotEmpty()) {
            out += pending.joinToString("\n")
            pending.clear()
        }
        return out
    }

    companion object {
        private const val MAX_BUFFER_BYTES = 8 * 1024 * 1024
    }
}
