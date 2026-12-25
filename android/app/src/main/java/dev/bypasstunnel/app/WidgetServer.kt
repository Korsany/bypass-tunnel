package dev.bypasstunnel.app

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.widget.Toast
import java.io.BufferedReader
import java.io.InputStreamReader
import java.net.InetAddress
import java.net.ServerSocket
import java.net.Socket
import java.util.UUID

/**
 * Tiny loopback-only HTTP server (127.0.0.1) so HTML widgets open in the system browser
 * with zero WebView/Chromium disk cache inside Bypass Tunnel.
 */
object WidgetServer {
    private const val MAX_WIDGETS = 24
    private const val MAX_HTML_BYTES = 512 * 1024

    private val lock = Any()
    private val widgets = LinkedHashMap<String, String>()
    private var serverSocket: ServerSocket? = null
    private var port: Int = 0

    fun registerAndOpen(context: Context, title: String, rawHtml: String) {
        val html = wrapIfFragment(rawHtml.trim(), title)
        val bytes = html.toByteArray(Charsets.UTF_8)
        if (bytes.isEmpty()) {
            Toast.makeText(context, "Виджет пустой", Toast.LENGTH_SHORT).show()
            return
        }
        if (bytes.size > MAX_HTML_BYTES) {
            Toast.makeText(context, "Виджет больше 512 КБ", Toast.LENGTH_SHORT).show()
            return
        }
        val url = runCatching { register(html) }.getOrElse { err ->
            Toast.makeText(context, "Не удалось запустить сервер: ${err.message}", Toast.LENGTH_SHORT).show()
            return
        }
        runCatching {
            val intent = Intent(Intent.ACTION_VIEW, Uri.parse(url)).apply {
                addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
            }
            context.startActivity(intent)
        }.onFailure {
            Toast.makeText(context, "Не найден браузер для открытия виджета", Toast.LENGTH_SHORT).show()
        }
    }

    private fun register(html: String): String = synchronized(lock) {
        ensureStarted()
        val id = UUID.randomUUID().toString().replace("-", "").take(16)
        widgets[id] = html
        while (widgets.size > MAX_WIDGETS) {
            val first = widgets.entries.iterator()
            if (first.hasNext()) {
                first.next()
                first.remove()
            }
        }
        "http://127.0.0.1:$port/w/$id"
    }

    private fun ensureStarted() {
        val existing = serverSocket
        if (existing != null && !existing.isClosed) return
        val ss = ServerSocket(0, 8, InetAddress.getByName("127.0.0.1"))
        serverSocket = ss
        port = ss.localPort
        Thread({ acceptLoop(ss) }, "bt-widget-server").apply {
            isDaemon = true
            start()
        }
    }

    private fun acceptLoop(ss: ServerSocket) {
        while (!ss.isClosed) {
            val client = runCatching { ss.accept() }.getOrNull() ?: break
            Thread { handleClient(client) }.apply {
                isDaemon = true
                start()
            }
        }
    }

    private fun handleClient(socket: Socket) {
        socket.use { s ->
            runCatching {
                s.soTimeout = 3000
                val reader = BufferedReader(InputStreamReader(s.getInputStream(), Charsets.UTF_8))
                val requestLine = reader.readLine() ?: return
                val parts = requestLine.split(' ')
                if (parts.size < 2 || parts[0] != "GET") {
                    writeResponse(s, "405 Method Not Allowed", "text/plain; charset=utf-8", "Method Not Allowed".toByteArray())
                    return
                }
                val path = parts[1].substringBefore('?')
                if (!path.startsWith("/w/")) {
                    writeResponse(s, "404 Not Found", "text/plain; charset=utf-8", "Not Found".toByteArray())
                    return
                }
                val id = path.removePrefix("/w/")
                val html = synchronized(lock) { widgets[id] }
                if (html == null) {
                    writeResponse(s, "404 Not Found", "text/plain; charset=utf-8", "Widget expired".toByteArray())
                    return
                }
                writeResponse(s, "200 OK", "text/html; charset=utf-8", html.toByteArray(Charsets.UTF_8))
            }
        }
    }

    private fun writeResponse(socket: Socket, status: String, contentType: String, body: ByteArray) {
        val headers = buildString {
            append("HTTP/1.1 $status\r\n")
            append("Content-Type: $contentType\r\n")
            append("Content-Length: ${body.size}\r\n")
            append("Cache-Control: no-store\r\n")
            append("X-Content-Type-Options: nosniff\r\n")
            append("Connection: close\r\n\r\n")
        }.toByteArray(Charsets.US_ASCII)
        val out = socket.getOutputStream()
        out.write(headers)
        out.write(body)
        out.flush()
    }

    private fun wrapIfFragment(body: String, title: String): String {
        if (body.lowercase().contains("<html")) return body
        val safeTitle = title.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")
        return "<!doctype html><html lang=\"ru\"><head><meta charset=\"utf-8\">" +
            "<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">" +
            "<title>$safeTitle</title>" +
            "<style>:root{color-scheme:dark}body{margin:0;padding:16px;background:#121212;color:#f2f2f2;font:15px/1.45 -apple-system,BlinkMacSystemFont,'Segoe UI',Roboto,sans-serif}</style>" +
            "</head><body>$body</body></html>"
    }
}
