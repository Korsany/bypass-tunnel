package dev.bypasstunnel.app

import android.content.Context
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.text.TextUtils
import android.view.Gravity
import android.view.View
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.SeekBar
import android.widget.Switch
import android.widget.TextView
import org.json.JSONArray
import org.json.JSONObject

sealed class ChatBlock {
    data class Text(val content: String) : ChatBlock()
    data class HtmlWidget(val title: String, val html: String) : ChatBlock()
    data class UiWidget(val title: String, val rawJson: String, val spec: JSONObject?) : ChatBlock()
}

/**
 * Splits assistant answers into plain text, HTML widgets (opened via WidgetServer in system
 * browser), and lightweight native ```ui JSON widgets (rendered with pure Android views).
 * Zero WebView, zero extra dependencies.
 */
object NativeWidgetRenderer {
    fun parseBlocks(raw: String): List<ChatBlock> {
        val lines = raw.split('\n')
        val out = mutableListOf<ChatBlock>()
        val textBuf = mutableListOf<String>()
        var idx = 0

        while (idx < lines.size) {
            val open = parseFenceOpen(lines[idx])
            if (open != null) {
                val head = open.info.split(Regex("\\s+")).firstOrNull().orEmpty().lowercase()
                val isWidgetTag = head == "widget" || head.startsWith("widget:")
                val isUiTag = head == "ui"
                val isHtmlTag = head == "html" || head == "htm"

                if (isWidgetTag || isUiTag || isHtmlTag) {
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
                    if (isUiTag && closed) {
                        flushText(out, textBuf)
                        val spec = runCatching { JSONObject(body) }.getOrNull()
                        val title = spec?.optString("title")?.takeIf { it.isNotBlank() && it != "null" }
                            ?: parseTitleAttr(open.info)
                            ?: "Интерактивный блок"
                        out += ChatBlock.UiWidget(title, body.trim(), spec)
                        idx = closeIdx + 1
                        continue
                    }
                    val looksLikeFullHtml = isWidgetTag || (isHtmlTag && looksHtmlWidget(body))
                    if (looksLikeFullHtml && closed && body.isNotBlank()) {
                        flushText(out, textBuf)
                        val title = parseTitleAttr(open.info)
                            ?: extractHtmlTitle(body)
                            ?: "Интерактивный виджет"
                        out += ChatBlock.HtmlWidget(title, body.trim())
                        idx = closeIdx + 1
                        continue
                    }
                }
            }
            textBuf += lines[idx]
            idx++
        }
        flushText(out, textBuf)
        return out
    }

    fun buildHtmlWidgetCard(ctx: Context, widget: ChatBlock.HtmlWidget): View {
        val card = LinearLayout(ctx).apply {
            orientation = LinearLayout.VERTICAL
            background = GradientDrawable().apply {
                setColor(ctx.getColor(R.color.bg_card))
                cornerRadius = ctx.dp(14).toFloat()
                setStroke(ctx.dp(1), ctx.getColor(R.color.divider))
            }
            setPadding(ctx.dp(14), ctx.dp(12), ctx.dp(14), ctx.dp(12))
        }

        card.addView(ctx.label(widget.title, 14f).apply {
            setTypeface(typeface, Typeface.BOLD)
            maxLines = 2
            ellipsize = TextUtils.TruncateAt.END
        })
        card.addView(ctx.label("HTML-виджет · откроется в браузере (0 МБ кэша)", 11f, R.color.text_secondary).apply {
            setPadding(0, ctx.dp(2), 0, ctx.dp(10))
        })

        val codeView = ctx.label(widget.html, 11f, R.color.text_secondary).apply {
            typeface = Typeface.MONOSPACE
            setTextIsSelectable(true)
            visibility = View.GONE
            background = ctx.rounded(R.color.bg_surface, 10)
            setPadding(ctx.dp(10), ctx.dp(8), ctx.dp(10), ctx.dp(8))
        }

        val btnRow = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        val openBtn = ctx.label("Открыть в браузере", 13f, R.color.mono_ink).apply {
            background = ctx.rounded(R.color.mono_light, 12)
            gravity = Gravity.CENTER
            setTypeface(typeface, Typeface.BOLD)
            setPadding(ctx.dp(12), ctx.dp(9), ctx.dp(12), ctx.dp(9))
            isClickable = true
            isFocusable = true
            setOnClickListener { WidgetServer.registerAndOpen(ctx, widget.title, widget.html) }
        }
        val codeBtn = ctx.label("Код", 12f, R.color.text_primary).apply {
            background = ctx.rounded(R.color.bg_card_elevated, 12)
            setPadding(ctx.dp(11), ctx.dp(9), ctx.dp(11), ctx.dp(9))
            isClickable = true
            isFocusable = true
            setOnClickListener {
                codeView.visibility = if (codeView.visibility == View.VISIBLE) View.GONE else View.VISIBLE
            }
        }
        val copyBtn = ctx.label("Копия", 12f, R.color.text_primary).apply {
            background = ctx.rounded(R.color.bg_card_elevated, 12)
            setPadding(ctx.dp(11), ctx.dp(9), ctx.dp(11), ctx.dp(9))
            isClickable = true
            isFocusable = true
            setOnClickListener {
                SharedUiHelpers.copyToClipboard(ctx, widget.title, widget.html, "HTML скопирован")
            }
        }
        btnRow.addView(openBtn, LinearLayout.LayoutParams(0, -2, 1f))
        btnRow.addView(codeBtn, LinearLayout.LayoutParams(-2, -2).apply { marginStart = ctx.dp(6) })
        btnRow.addView(copyBtn, LinearLayout.LayoutParams(-2, -2).apply { marginStart = ctx.dp(6) })
        card.addView(btnRow)
        card.addView(codeView, LinearLayout.LayoutParams(-1, -2).apply { topMargin = ctx.dp(8) })
        return card
    }

    fun buildUiWidgetCard(ctx: Context, widget: ChatBlock.UiWidget): View {
        val spec = widget.spec ?: return ctx.label(widget.rawJson, 12f, R.color.text_secondary).apply {
            typeface = Typeface.MONOSPACE
            setTextIsSelectable(true)
            background = ctx.rounded(R.color.bg_card, 12)
            setPadding(ctx.dp(12), ctx.dp(10), ctx.dp(12), ctx.dp(10))
        }

        val items = spec.optJSONArray("items") ?: JSONArray()
        val card = LinearLayout(ctx).apply {
            orientation = LinearLayout.VERTICAL
            background = GradientDrawable().apply {
                setColor(ctx.getColor(R.color.bg_card))
                cornerRadius = ctx.dp(14).toFloat()
                setStroke(ctx.dp(1), ctx.getColor(R.color.divider))
            }
            setPadding(ctx.dp(14), ctx.dp(12), ctx.dp(14), ctx.dp(12))
        }
        card.addView(ctx.label(widget.title, 14f).apply {
            setTypeface(typeface, Typeface.BOLD)
            setPadding(0, 0, 0, ctx.dp(8))
        })

        // Reactive native state map + listeners
        val state = mutableMapOf<String, Any>()
        val defaults = mutableMapOf<String, Any>()
        val updaters = mutableListOf<() -> Unit>()
        fun notifyState() {
            updaters.forEach { it() }
        }
        fun renderTemplate(tpl: String): String {
            var res = tpl
            for ((k, v) in state) {
                val formatted = if (v is Boolean) (if (v) "Вкл" else "Выкл") else v.toString()
                res = res.replace("{$k}", formatted)
            }
            return res
        }

        for (i in 0 until items.length()) {
            val item = items.optJSONObject(i) ?: continue
            val type = item.optString("type").lowercase()
            val id = item.optString("id").ifBlank { "item_$i" }
            val labelText = item.optString("label")
            val topGap = if (i == 0) 0 else ctx.dp(8)

            when (type) {
                "text" -> {
                    val tpl = item.optString("text").ifBlank { labelText }
                    val bold = item.optBoolean("bold", false)
                    val tv = ctx.label(tpl, if (bold) 14f else 13f).apply {
                        if (bold) setTypeface(typeface, Typeface.BOLD)
                        setTextIsSelectable(true)
                    }
                    updaters += { tv.text = renderTemplate(tpl) }
                    card.addView(tv, LinearLayout.LayoutParams(-1, -2).apply { topMargin = topGap })
                }
                "counter" -> {
                    val initial = item.optInt("value", 0)
                    val step = item.optInt("step", 1).coerceAtLeast(1)
                    val emoji = item.optString("emoji")
                    val lbl = labelText.ifBlank { "Счёт" }
                    state[id] = initial
                    defaults[id] = initial

                    val row = LinearLayout(ctx).apply {
                        orientation = LinearLayout.VERTICAL
                        gravity = Gravity.CENTER_HORIZONTAL
                        background = ctx.rounded(R.color.bg_card_elevated, 14)
                        setPadding(ctx.dp(12), ctx.dp(14), ctx.dp(12), ctx.dp(14))
                        isClickable = true
                        isFocusable = true
                    }
                    val big = ctx.label(if (emoji.isNotBlank()) emoji else "+$step", if (emoji.isNotBlank()) 44f else 24f).apply {
                        gravity = Gravity.CENTER
                    }
                    val countView = ctx.label("", 15f).apply {
                        setTypeface(typeface, Typeface.BOLD)
                        gravity = Gravity.CENTER
                        setPadding(0, ctx.dp(4), 0, 0)
                    }
                    row.addView(big)
                    row.addView(countView)
                    row.setOnClickListener {
                        val cur = (state[id] as? Int) ?: initial
                        state[id] = cur + step
                        notifyState()
                    }
                    updaters += {
                        val cur = (state[id] as? Int) ?: initial
                        countView.text = "$lbl: $cur"
                    }
                    card.addView(row, LinearLayout.LayoutParams(-1, -2).apply { topMargin = topGap })
                }
                "slider" -> {
                    val minVal = item.optInt("min", 0)
                    val maxVal = item.optInt("max", 100).coerceAtLeast(minVal + 1)
                    val initial = item.optInt("value", minVal).coerceIn(minVal, maxVal)
                    val unit = item.optString("unit")
                    val lbl = labelText.ifBlank { id }
                    state[id] = initial
                    defaults[id] = initial

                    val tv = ctx.label("", 13f)
                    val seek = SeekBar(ctx).apply {
                        max = maxVal - minVal
                        progress = initial - minVal
                        setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
                            override fun onProgressChanged(sb: SeekBar?, progress: Int, fromUser: Boolean) {
                                if (fromUser) {
                                    state[id] = minVal + progress
                                    notifyState()
                                }
                            }
                            override fun onStartTrackingTouch(sb: SeekBar?) = Unit
                            override fun onStopTrackingTouch(sb: SeekBar?) = Unit
                        })
                    }
                    updaters += {
                        val cur = ((state[id] as? Int) ?: initial).coerceIn(minVal, maxVal)
                        tv.text = "$lbl: $cur$unit"
                        if (seek.progress != cur - minVal) seek.progress = cur - minVal
                    }
                    card.addView(tv, LinearLayout.LayoutParams(-1, -2).apply { topMargin = topGap })
                    card.addView(seek, LinearLayout.LayoutParams(-1, -2))
                }
                "switch" -> {
                    val initial = item.optBoolean("checked", false)
                    state[id] = initial
                    defaults[id] = initial
                    val sw = Switch(ctx).apply {
                        text = labelText.ifBlank { id }
                        setTextColor(ctx.getColor(R.color.text_primary))
                        textSize = 13f
                        isChecked = initial
                        setOnCheckedChangeListener { _, checked ->
                            state[id] = checked
                            notifyState()
                        }
                    }
                    updaters += {
                        val cur = (state[id] as? Boolean) ?: initial
                        if (sw.isChecked != cur) sw.isChecked = cur
                    }
                    card.addView(sw, LinearLayout.LayoutParams(-1, -2).apply { topMargin = topGap })
                }
                "progress" -> {
                    val maxVal = item.optInt("max", 100).coerceAtLeast(1)
                    val initial = item.optInt("value", 0).coerceIn(0, maxVal)
                    val bindId = item.optString("bind")
                    if (bindId.isBlank()) {
                        state[id] = initial
                        defaults[id] = initial
                    }
                    val tv = ctx.label("", 12f, R.color.text_secondary)
                    val bar = ProgressBar(ctx, null, android.R.attr.progressBarStyleHorizontal).apply {
                        max = maxVal
                        progress = initial
                    }
                    updaters += {
                        val key = bindId.ifBlank { id }
                        val cur = ((state[key] as? Int) ?: initial).coerceIn(0, maxVal)
                        bar.progress = cur
                        tv.text = if (labelText.isNotBlank()) "$labelText: $cur/$maxVal" else "$cur/$maxVal"
                    }
                    card.addView(tv, LinearLayout.LayoutParams(-1, -2).apply { topMargin = topGap })
                    card.addView(bar, LinearLayout.LayoutParams(-1, -2))
                }
                "button" -> {
                    val action = item.optString("action").trim()
                    val btn = ctx.label(labelText.ifBlank { "Действие" }, 13f, R.color.mono_ink).apply {
                        background = ctx.rounded(R.color.mono_light, 12)
                        gravity = Gravity.CENTER
                        setTypeface(typeface, Typeface.BOLD)
                        setPadding(ctx.dp(12), ctx.dp(9), ctx.dp(12), ctx.dp(9))
                        isClickable = true
                        isFocusable = true
                        setOnClickListener {
                            when {
                                action == "reset" -> {
                                    defaults.forEach { (k, v) -> state[k] = v }
                                    notifyState()
                                }
                                action.startsWith("inc:") -> {
                                    val k = action.removePrefix("inc:")
                                    val cur = (state[k] as? Int) ?: 0
                                    state[k] = cur + 1
                                    notifyState()
                                }
                                action.startsWith("dec:") -> {
                                    val k = action.removePrefix("dec:")
                                    val cur = (state[k] as? Int) ?: 0
                                    state[k] = cur - 1
                                    notifyState()
                                }
                                action.startsWith("copy:") -> {
                                    val k = action.removePrefix("copy:")
                                    val v = state[k]?.toString().orEmpty()
                                    SharedUiHelpers.copyToClipboard(ctx, widget.title, v, "Скопировано: $v")
                                }
                            }
                        }
                    }
                    card.addView(btn, LinearLayout.LayoutParams(-1, -2).apply { topMargin = topGap })
                }
            }
        }
        notifyState()
        return card
    }

    private fun looksHtmlWidget(body: String): Boolean {
        val low = body.lowercase()
        return low.contains("<!doctype html") || low.contains("<html") ||
            (low.contains("<script") && (low.contains("<body") || low.contains("<canvas") || low.contains("<button") || low.contains("<style")))
    }

    private fun extractHtmlTitle(body: String): String? {
        val m = Regex("""<title[^>]*>(.*?)</title>""", setOf(RegexOption.IGNORE_CASE, RegexOption.DOT_MATCHES_ALL))
            .find(body)
        return m?.groupValues?.get(1)?.replace(Regex("\\s+"), " ")?.trim()?.takeIf { it.isNotEmpty() }?.take(60)
    }

    private fun parseTitleAttr(info: String): String? {
        val m = Regex("""title\s*=\s*(?:"([^"]+)"|'([^']+)'|(\S+))""", RegexOption.IGNORE_CASE).find(info)
            ?: return null
        return (m.groupValues[1].ifEmpty { m.groupValues[2].ifEmpty { m.groupValues[3] } }).trim().takeIf { it.isNotEmpty() }
    }

    private data class FenceOpen(val marker: Char, val run: Int, val info: String)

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

    private fun flushText(blocks: MutableList<ChatBlock>, buf: MutableList<String>) {
        if (buf.isEmpty()) return
        val content = buf.joinToString("\n").trim()
        buf.clear()
        if (content.isNotEmpty()) blocks += ChatBlock.Text(content)
    }
}
