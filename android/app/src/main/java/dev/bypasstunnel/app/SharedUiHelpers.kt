package dev.bypasstunnel.app

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.DialogInterface
import android.content.Intent
import android.graphics.Typeface
import android.net.Uri
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import core.Core
import org.json.JSONArray

object SharedUiHelpers {
    const val BASE_AWG_ASSET = "awg-configs-base.zip"
    const val GOOGLE_AI_MODE_URL = "https://www.google.com/search?udm=50"
    const val FLOWSEAL_GUIDE_URL =
        "https://github.com/Flowseal/tg-ws-proxy/blob/main/docs/RU/CfWorker.md"

    const val FLOWSEAL_WORKER_JS = """import { connect } from "cloudflare:sockets";

function toBytes(data) {
	if (data instanceof ArrayBuffer) return new Uint8Array(data);
	if (typeof data === "string") return new TextEncoder().encode(data);
	if (data && typeof data.arrayBuffer === "function") {
		return data.arrayBuffer().then((ab) => new Uint8Array(ab));
	}
	return new Uint8Array();
}

export default {
	async fetch(request) {
		if ((request.headers.get("Upgrade") || "").toLowerCase() !== "websocket") {
			return new Response("Expected websocket", { status: 426 });
		}
		const url = new URL(request.url);
		if (url.pathname !== "/apiws") {
			return new Response("Not found", { status: 404 });
		}
		const dst = url.searchParams.get("dst");
		const pair = new WebSocketPair();
		const client = pair[0];
		const server = pair[1];
		server.accept();

		const socket = connect({ hostname: dst, port: 443 });
		const tcpReader = socket.readable.getReader();
		const tcpWriter = socket.writable.getWriter();

		server.addEventListener("message", async (event) => {
			try {
				await tcpWriter.write(await toBytes(event.data));
			} catch {
				try { server.close(1011, "tcp write failed"); } catch {}
			}
		});

		server.addEventListener("close", async () => {
			try { await tcpWriter.close(); } catch {}
			try { socket.close(); } catch {}
		});

		(async () => {
			try {
				while (true) {
					const { value, done } = await tcpReader.read();
					if (done) break;
					if (value) server.send(value);
				}
			} catch {
			} finally {
				try { server.close(); } catch {}
				try { tcpReader.releaseLock(); } catch {}
				try { socket.close(); } catch {}
			}
		})();

		return new Response(null, { status: 101, webSocket: client });
	},
};
"""

    fun copyToClipboard(ctx: Context, label: String, text: String, toastMsg: String) {
        val cm = ctx.getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
        cm.setPrimaryClip(ClipData.newPlainText(label, text))
        Toast.makeText(ctx, toastMsg, Toast.LENGTH_SHORT).show()
    }

    fun showFlowLogDialog(ctx: Context) {
        val scroll = ScrollView(ctx)
        val tv = TextView(ctx).apply {
            typeface = Typeface.MONOSPACE
            textSize = 11f
            setTextColor(ctx.getColor(R.color.text_primary))
            val pad = (16 * resources.displayMetrics.density).toInt()
            setPadding(pad, pad / 2, pad, pad / 2)
            setTextIsSelectable(true)
        }
        scroll.addView(tv)

        fun render() {
            val raw = runCatching { Core.getFlowLogJSON() }.getOrDefault("[]")
            val arr = runCatching { JSONArray(raw) }.getOrNull()
            if (arr == null || arr.length() == 0) {
                tv.text = "Лог пуст. Включи туннель и открой любое приложение."
                return
            }
            val sb = StringBuilder()
            for (i in 0 until arr.length()) {
                val obj = arr.optJSONObject(i) ?: continue
                val ts = obj.optString("ts")
                val proto = obj.optString("proto")
                val domain = obj.optString("domain")
                val dst = obj.optString("dst")
                val app = obj.optString("app")
                val route = obj.optString("route")
                val reason = obj.optString("reason")
                val target = domain.ifBlank { dst }
                sb.append(ts).append(" [").append(proto).append("] ").append(target)
                if (app.isNotBlank()) sb.append(" (").append(app).append(")")
                sb.append(" → ").append(route).append(" (").append(reason).append(")\n")
            }
            tv.text = sb.toString().trimEnd()
        }

        render()
        val dialog = MaterialAlertDialogBuilder(ctx)
            .setTitle("Лог маршрутизации")
            .setView(scroll)
            .setPositiveButton("Закрыть", null)
            .setNeutralButton("Обновить", null)
            .setNegativeButton("Очистить", null)
            .create()
        dialog.show()
        dialog.getButton(DialogInterface.BUTTON_NEUTRAL)?.setOnClickListener { render() }
        dialog.getButton(DialogInterface.BUTTON_NEGATIVE)?.setOnClickListener {
            runCatching { Core.clearFlowLog() }
            render()
        }
    }

    fun showFaqDialog(ctx: Context) {
        val text = buildString {
            appendLine("• YouTube: что выбрать — DPI или AWG?")
            appendLine("DPI (ciadpi) быстрее и не нагружает VPN. Если на текущей сети видео тормозит или не грузится, трафик автоматически уйдёт в AWG.")
            appendLine()
            appendLine("• Как работает ИИ-фикс?")
            appendLine("Только домены ChatGPT, Claude, Gemini и выбранных ИИ получают умный DNS (GeoHide plain → DoH-переборщик). Остальные сайты этот DNS не используют.")
            appendLine()
            appendLine("• Зачем Cloudflare Worker для Telegram?")
            appendLine("Встроенный tg-ws-proxy подключается напрямую к WS-серверам TG. Worker нужен как резерв, если на твоей сети не грузятся иконки или медиа.")
            appendLine()
            appendLine("• Белый и чёрный список")
            appendLine("В чёрном списке указанные приложения и домены (например *.ru) идут напрямую мимо VPN. В белом — через обход идут только они.")
            appendLine()
            appendLine("• Быстрое переключение")
            appendLine("Если какой-то профиль AWG перестал отвечать, автовыбор по минимальному пингу сам переключится на следующий рабочий.")
        }.trim()
        MaterialAlertDialogBuilder(ctx)
            .setTitle("Справка (FAQ)")
            .setMessage(text)
            .setPositiveButton("Понятно", null)
            .show()
    }

    fun showAboutDialog(ctx: Context) {
        val info = buildString {
            appendLine("Bypass Tunnel v${UpdateChecker.currentVersion(ctx)}")
            appendLine()
            appendLine("engine: Go + gVisor netstack + amneziawg-go/v3 + ciadpi v17.3")
            appendLine("mode:   ${Core.currentMode()}")
            appendLine("router: ${if (Core.isRouterRunning()) "up" else "down"}")
            appendLine("awg:    ${if (Core.isRunning()) "up (${Core.currentProfile()})" else "down"}")
            appendLine("doh:    ${if (Core.isDoHRunning()) "up" else "down"}")
            appendLine("tgws:   ${if (Core.isTGWSRunning()) "up" else "down"}")
            appendLine("dpi:    ${if (Core.isDPIRunning()) "up (${Core.dpiActivePreset()})" else "down"}")
        }.trim()
        MaterialAlertDialogBuilder(ctx)
            .setTitle("О приложении")
            .setMessage(info)
            .setPositiveButton("Закрыть", null)
            .setNeutralButton("Google ИИ") { _, _ ->
                runCatching { ctx.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(GOOGLE_AI_MODE_URL))) }
            }
            .setNegativeButton("Fruit Ninja") { _, _ ->
                ctx.startActivity(Intent(ctx, GameActivity::class.java))
            }
            .show()
    }

    fun showWidgetsDialog(ctx: Context) {
        val d = ctx.resources.displayMetrics.density
        val dp = { v: Int -> (v * d).toInt() }
        var style = BypassWidgets.loadStyle(ctx)

        val root = LinearLayout(ctx).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(20), dp(10), dp(20), dp(6))
        }

        // Live preview card
        val previewBox = android.widget.FrameLayout(ctx).apply {
            layoutParams = LinearLayout.LayoutParams(
                android.view.ViewGroup.LayoutParams.MATCH_PARENT,
                dp(68),
            ).apply { bottomMargin = dp(14) }
        }
        val previewBg = android.widget.ImageView(ctx).apply {
            scaleType = android.widget.ImageView.ScaleType.FIT_XY
        }
        val previewContent = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = android.view.Gravity.CENTER_VERTICAL
            setPadding(dp(16), 0, dp(16), 0)
        }
        val previewDot = android.view.View(ctx).apply {
            background = ctx.getDrawable(R.drawable.bg_widget_dot_on)
            layoutParams = LinearLayout.LayoutParams(dp(8), dp(8)).apply { marginEnd = dp(10) }
        }
        val previewText = TextView(ctx).apply {
            text = "Bypass Tunnel • Smart"
            textSize = 13f
            setTypeface(typeface, Typeface.BOLD)
            layoutParams = LinearLayout.LayoutParams(0, android.view.ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
        }
        val previewSwitch = android.widget.ImageView(ctx).apply {
            setImageResource(R.drawable.ic_widget_switch_on)
            layoutParams = LinearLayout.LayoutParams(dp(50), dp(27))
        }
        previewContent.addView(previewDot)
        previewContent.addView(previewText)
        previewContent.addView(previewSwitch)
        previewBox.addView(previewBg, android.widget.FrameLayout.LayoutParams(-1, -1))
        previewBox.addView(previewContent, android.widget.FrameLayout.LayoutParams(-1, -1))
        root.addView(previewBox)

        fun renderPreview() {
            previewBg.setImageBitmap(BypassWidgets.renderCardBitmap(dp(280), dp(68), d, style))
            previewDot.visibility = if (style.showStatusDot) android.view.View.VISIBLE else android.view.View.GONE
            previewText.setTextColor(if (style.lightTheme) 0xFF121212.toInt() else 0xFFF2F2F2.toInt())
        }

        // Opacity slider
        val tvOpacity = TextView(ctx).apply {
            textSize = 12f
            setTextColor(ctx.getColor(R.color.text_secondary))
        }
        fun updateOpacityLabel() { tvOpacity.text = "Непрозрачность фона: ${style.bgOpacity}%" }
        updateOpacityLabel()
        root.addView(tvOpacity)
        val sbOpacity = android.widget.SeekBar(ctx).apply {
            max = 100
            progress = style.bgOpacity
            setOnSeekBarChangeListener(object : android.widget.SeekBar.OnSeekBarChangeListener {
                override fun onProgressChanged(seekBar: android.widget.SeekBar?, progress: Int, fromUser: Boolean) {
                    style = style.copy(bgOpacity = progress)
                    updateOpacityLabel()
                    renderPreview()
                }
                override fun onStartTrackingTouch(seekBar: android.widget.SeekBar?) = Unit
                override fun onStopTrackingTouch(seekBar: android.widget.SeekBar?) = Unit
            })
        }
        root.addView(sbOpacity)

        // Corner radius slider
        val tvRadius = TextView(ctx).apply {
            textSize = 12f
            setTextColor(ctx.getColor(R.color.text_secondary))
            setPadding(0, dp(8), 0, 0)
        }
        fun updateRadiusLabel() { tvRadius.text = "Скругление углов: ${style.cornerDp} dp" }
        updateRadiusLabel()
        root.addView(tvRadius)
        val sbRadius = android.widget.SeekBar(ctx).apply {
            max = 24 // maps to 8..32dp
            progress = (style.cornerDp - 8).coerceIn(0, 24)
            setOnSeekBarChangeListener(object : android.widget.SeekBar.OnSeekBarChangeListener {
                override fun onProgressChanged(seekBar: android.widget.SeekBar?, progress: Int, fromUser: Boolean) {
                    style = style.copy(cornerDp = 8 + progress)
                    updateRadiusLabel()
                    renderPreview()
                }
                override fun onStartTrackingTouch(seekBar: android.widget.SeekBar?) = Unit
                override fun onStopTrackingTouch(seekBar: android.widget.SeekBar?) = Unit
            })
        }
        root.addView(sbRadius)

        fun addToggle(label: String, checked: Boolean, onChange: (Boolean) -> Unit) {
            val row = LinearLayout(ctx).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = android.view.Gravity.CENTER_VERTICAL
                setPadding(0, dp(4), 0, dp(2))
            }
            row.addView(TextView(ctx).apply {
                text = label
                textSize = 13f
                setTextColor(ctx.getColor(R.color.text_primary))
                layoutParams = LinearLayout.LayoutParams(0, android.view.ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
            })
            row.addView(com.google.android.material.materialswitch.MaterialSwitch(ctx).apply {
                isChecked = checked
                setOnCheckedChangeListener { _, isChecked ->
                    onChange(isChecked)
                    renderPreview()
                }
            })
            root.addView(row)
        }

        addToggle("Обводка рамки", style.showBorder) { style = style.copy(showBorder = it) }
        addToggle("Светлый фон (#E2E2E2)", style.lightTheme) { style = style.copy(lightTheme = it) }
        addToggle("Точка статуса (только 3×1)", style.showStatusDot) { style = style.copy(showStatusDot = it) }

        // Pin buttons row
        val pinRow = LinearLayout(ctx).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, dp(10), 0, 0)
        }
        pinRow.addView(com.google.android.material.button.MaterialButton(
            ctx, null, com.google.android.material.R.attr.materialButtonOutlinedStyle
        ).apply {
            text = "+ Кнопка (2×1)"
            isAllCaps = false
            cornerRadius = dp(12)
            textSize = 12f
            setTextColor(ctx.getColor(R.color.text_primary))
            layoutParams = LinearLayout.LayoutParams(0, -2, 1f).apply { marginEnd = dp(4) }
            setOnClickListener {
                BypassWidgets.saveStyle(ctx, style)
                BypassWidgets.requestPin(ctx, ToggleWidgetProvider::class.java)
            }
        })
        pinRow.addView(com.google.android.material.button.MaterialButton(
            ctx, null, com.google.android.material.R.attr.materialButtonOutlinedStyle
        ).apply {
            text = "+ Статус (3×1)"
            isAllCaps = false
            cornerRadius = dp(12)
            textSize = 12f
            setTextColor(ctx.getColor(R.color.text_primary))
            layoutParams = LinearLayout.LayoutParams(0, -2, 1f).apply { marginStart = dp(4) }
            setOnClickListener {
                BypassWidgets.saveStyle(ctx, style)
                BypassWidgets.requestPin(ctx, StatusWidgetProvider::class.java)
            }
        })
        root.addView(pinRow)

        renderPreview()

        MaterialAlertDialogBuilder(ctx)
            .setTitle("Настройка виджетов")
            .setView(ScrollView(ctx).apply { addView(root) })
            .setPositiveButton("Сохранить") { _, _ ->
                BypassWidgets.saveStyle(ctx, style)
                Toast.makeText(ctx, "Стиль виджетов обновлён", Toast.LENGTH_SHORT).show()
            }
            .setNegativeButton("Отмена", null)
            .show()
    }
}
