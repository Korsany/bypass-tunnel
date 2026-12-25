package dev.bypasstunnel.app

enum class WidgetSize(val id: String, val defaultDp: Int, val minDp: Int, val maxDp: Int) {
    INLINE("inline", 240, 140, 480),
    CARD("card", 340, 200, 620),
    FULL("full", 340, 220, 620);

    companion object {
        fun fromId(raw: String?): WidgetSize =
            entries.firstOrNull { it.id.equals(raw?.trim(), ignoreCase = true) } ?: CARD
    }
}

sealed class ChatBlock {
    data class Text(val content: String) : ChatBlock()
    data class Widget(
        val id: String,
        val title: String,
        val size: WidgetSize,
        val html: String,
        val pending: Boolean,
    ) : ChatBlock()
}

/**
 * Port of Sloy's render.rs + widget.rs: splits ```widget fences out of model replies
 * and wraps HTML fragments into dark-themed sandboxed documents with auto-height runtime.
 */
object AiWidgets {
    const val MAX_HTML_BYTES = 512 * 1024

    private const val VIEWPORT_META =
        """<meta name="viewport" content="width=device-width, initial-scale=1, maximum-scale=1, viewport-fit=cover"><meta name="color-scheme" content="dark">"""

    private const val BASE_STYLE = """<style id="bt-widget-base">
:root { color-scheme: dark; }
html, body { margin: 0; padding: 0; background: #121212; }
body {
  color: #f2f2f2;
  font: 14px/1.45 -apple-system, BlinkMacSystemFont, "Segoe UI", Roboto, sans-serif;
  -webkit-text-size-adjust: 100%;
  overflow-x: hidden;
}
*, *::before, *::after { box-sizing: border-box; }
::-webkit-scrollbar { width: 0; height: 0; }
button, select, input { font: inherit; color: inherit; }
</style>"""

    private const val RUNTIME_JS = """<script id="bt-widget-runtime">
(function () {
  var lastHeight = 0;
  function measure() {
    var doc = document.documentElement;
    var body = document.body;
    var h = Math.max(
      doc ? doc.scrollHeight : 0,
      body ? body.scrollHeight : 0,
      doc ? doc.offsetHeight : 0
    );
    if (!h || Math.abs(h - lastHeight) < 2) return;
    lastHeight = h;
    try {
      if (window.__btWidget && window.__btWidget.onHeight) {
        window.__btWidget.onHeight(Math.round(h));
      }
    } catch (e) {}
  }
  if (window.ResizeObserver) {
    try { new ResizeObserver(measure).observe(document.documentElement); } catch (e) {}
    try { if (document.body) new ResizeObserver(measure).observe(document.body); } catch (e) {}
  }
  window.addEventListener('load', measure);
  window.addEventListener('resize', measure);
  setTimeout(measure, 180);
  setTimeout(measure, 700);
  setInterval(measure, 450);
  document.addEventListener('click', function (ev) {
    var node = ev.target;
    while (node && node.nodeType === 1 && node.tagName !== 'A') node = node.parentNode;
    if (node && node.tagName === 'A' && node.getAttribute('href')) {
      ev.preventDefault();
      try {
        if (window.__btWidget && window.__btWidget.onLink) {
          window.__btWidget.onLink(String(node.href));
        }
      } catch (e) {}
    }
  }, true);
  window.open = function (url) {
    try {
      if (window.__btWidget && window.__btWidget.onLink) {
        window.__btWidget.onLink(String(url));
      }
    } catch (e) {}
    return null;
  };
  measure();
})();
</script>"""

    fun parseBlocks(raw: String): List<ChatBlock> {
        val lines = raw.split('\n')
        val blocks = mutableListOf<ChatBlock>()
        val textBuf = mutableListOf<String>()
        var idx = 0

        while (idx < lines.size) {
            val line = lines[idx]
            val open = parseFenceOpen(line)
            if (open != null && isWidgetInfo(open.info)) {
                flushText(blocks, textBuf)
                var closeIdx = idx + 1
                var closed = false
                while (closeIdx < lines.size) {
                    if (isFenceClose(lines[closeIdx], open.marker, open.run)) {
                        closed = true
                        break
                    }
                    closeIdx++
                }
                val body = lines.subList(idx + 1, if (closed) closeIdx else lines.size).joinToString("\n")
                val attrs = parseWidgetAttrs(open.info)
                val title = attrs.title ?: "Виджет"
                val html = if (closed) buildWidgetDocument(body, title) else ""
                val seed = "$title|${body.length}|${body.take(256)}"
                blocks += ChatBlock.Widget(
                    id = "wg-${fnv1a(seed).toULong().toString(16)}",
                    title = title,
                    size = attrs.size,
                    html = html,
                    pending = !closed,
                )
                idx = if (closed) closeIdx + 1 else lines.size
                continue
            }
            textBuf += line
            idx++
        }
        flushText(blocks, textBuf)
        return blocks
    }

    /** Replaces widget HTML bodies with placeholders before replaying history back to the model. */
    fun stripWidgets(raw: String): String {
        val lines = raw.split('\n')
        val out = ArrayList<String>(lines.size)
        var idx = 0
        while (idx < lines.size) {
            val open = parseFenceOpen(lines[idx])
            if (open != null && isWidgetInfo(open.info)) {
                val attrs = parseWidgetAttrs(open.info)
                var closeIdx = idx + 1
                var closed = false
                while (closeIdx < lines.size) {
                    if (isFenceClose(lines[closeIdx], open.marker, open.run)) {
                        closed = true
                        break
                    }
                    closeIdx++
                }
                val title = attrs.title ?: "без названия"
                out += "[виджет «$title» — html не повторяй]"
                idx = if (closed) closeIdx + 1 else lines.size
                continue
            }
            out += lines[idx]
            idx++
        }
        return out.joinToString("\n")
    }

    fun buildWidgetDocument(body: String, title: String): String {
        val trimmed = body.trim()
        if (trimmed.isEmpty()) return errorDocument(title, "Виджет пустой.")
        if (trimmed.toByteArray(Charsets.UTF_8).size > MAX_HTML_BYTES) {
            return errorDocument(title, "Виджет больше 512 КБ — обрезан.")
        }
        return if (trimmed.lowercase().contains("<html")) {
            injectIntoDocument(trimmed)
        } else {
            "<!doctype html><html lang=\"ru\"><head><meta charset=\"utf-8\">$VIEWPORT_META$BASE_STYLE</head>" +
                "<body>$trimmed$RUNTIME_JS</body></html>"
        }
    }

    private fun injectIntoDocument(html: String): String {
        val headInject = "$VIEWPORT_META$BASE_STYLE"
        val headEnd = findOpenTagEnd(html, "head")
        val withHead = when {
            headEnd != null -> html.substring(0, headEnd) + headInject + html.substring(headEnd)
            else -> {
                val htmlEnd = findOpenTagEnd(html, "html")
                if (htmlEnd != null) {
                    html.substring(0, htmlEnd) + "<head>$headInject</head>" + html.substring(htmlEnd)
                } else {
                    headInject + html
                }
            }
        }
        val bodyClose = withHead.lowercase().indexOf("</body")
        return if (bodyClose > 0) {
            withHead.substring(0, bodyClose) + RUNTIME_JS + withHead.substring(bodyClose)
        } else {
            withHead + RUNTIME_JS
        }
    }

    private fun findOpenTagEnd(html: String, tag: String): Int? {
        val lower = html.lowercase()
        val needle = "<$tag"
        var from = 0
        while (true) {
            val found = lower.indexOf(needle, from)
            if (found < 0) return null
            val after = found + needle.length
            val next = lower.getOrNull(after)
            if (next == '>' || (next != null && next.isWhitespace())) {
                val end = html.indexOf('>', after)
                if (end >= 0) return end + 1
            }
            from = after
        }
    }

    private fun errorDocument(title: String, message: String): String =
        "<!doctype html><html lang=\"ru\"><head><meta charset=\"utf-8\">$VIEWPORT_META$BASE_STYLE</head>" +
            "<body><div style=\"padding:16px;border-radius:12px;background:#1e1e1e;border:1px solid #2a2a2a\">" +
            "<div style=\"font-size:12px;color:#8f8f8f;margin-bottom:6px\">${escapeHtml(title)}</div>" +
            "<div style=\"font-size:13px;color:#e57373\">${escapeHtml(message)}</div></div>$RUNTIME_JS</body></html>"

    private fun escapeHtml(text: String): String =
        text.replace("&", "&amp;").replace("<", "&lt;").replace(">", "&gt;")

    private fun flushText(blocks: MutableList<ChatBlock>, buf: MutableList<String>) {
        if (buf.isEmpty()) return
        val content = buf.joinToString("\n").trim()
        buf.clear()
        if (content.isNotEmpty()) {
            blocks += ChatBlock.Text(content)
        }
    }

    private data class FenceOpen(val marker: Char, val run: Int, val info: String)
    private data class WidgetAttrs(val title: String?, val size: WidgetSize)

    private fun isWidgetInfo(info: String): Boolean {
        val head = info.trim().split(Regex("\\s+")).firstOrNull().orEmpty()
        return head == "widget" || head.startsWith("widget:")
    }

    private fun parseFenceOpen(line: String): FenceOpen? {
        val trimmed = line.trimStart()
        val marker = trimmed.firstOrNull() ?: return null
        if (marker != '`' && marker != '~') return null
        var run = 0
        while (run < trimmed.length && trimmed[run] == marker) run++
        if (run < 3) return null
        val info = trimmed.substring(run)
        if (marker == '`' && info.contains('`')) return null
        return FenceOpen(marker, run, info.trim())
    }

    private fun isFenceClose(line: String, marker: Char, run: Int): Boolean {
        val trimmed = line.trim()
        var count = 0
        while (count < trimmed.length && trimmed[count] == marker) count++
        return count >= run && trimmed.substring(count).all { it.isWhitespace() }
    }

    private fun parseWidgetAttrs(info: String): WidgetAttrs {
        var title: String? = null
        var size = WidgetSize.CARD
        val head = info.split(Regex("\\s+")).firstOrNull().orEmpty()
        if (head.startsWith("widget:")) {
            size = WidgetSize.fromId(head.removePrefix("widget:"))
        }
        val rest = info.removePrefix(head)
        for ((key, value) in parseKeyValues(rest)) {
            when (key) {
                "title" -> title = value
                "size" -> size = WidgetSize.fromId(value)
            }
        }
        return WidgetAttrs(title, size)
    }

    private fun parseKeyValues(input: String): List<Pair<String, String>> {
        val out = mutableListOf<Pair<String, String>>()
        var i = 0
        while (i < input.length) {
            while (i < input.length && input[i].isWhitespace()) i++
            if (i >= input.length) break
            val keyStart = i
            while (i < input.length && input[i] != '=' && !input[i].isWhitespace()) i++
            val key = input.substring(keyStart, i).lowercase()
            if (i >= input.length || input[i] != '=') continue
            i++
            if (i >= input.length) break
            val value = if (input[i] == '"' || input[i] == '\'') {
                val quote = input[i++]
                val valStart = i
                while (i < input.length && input[i] != quote) i++
                val v = input.substring(valStart, i)
                if (i < input.length) i++
                v
            } else {
                val valStart = i
                while (i < input.length && !input[i].isWhitespace()) i++
                input.substring(valStart, i)
            }
            if (key.isNotEmpty() && value.isNotEmpty()) out += key to value
        }
        return out
    }

    private fun fnv1a(text: String): Long {
        var hash = -3750763034362895579L // 0xcbf29ce484222325
        for (b in text.toByteArray(Charsets.UTF_8)) {
            hash = hash xor (b.toLong() and 0xffL)
            hash *= 1099511628211L // 0x100000001b3
        }
        return hash
    }
}
