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
        val density = ctx.resources.displayMetrics.density
        val pad = (20 * density).toInt()
        val root = LinearLayout(ctx).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(pad, pad / 2, pad, pad / 2)
        }
        val tv = TextView(ctx).apply {
            text = "Добавь полупрозрачный виджет прямо на рабочий стол с переключателем."
            textSize = 13f
            setTextColor(ctx.getColor(R.color.text_secondary))
        }
        root.addView(tv)
        MaterialAlertDialogBuilder(ctx)
            .setTitle("Виджеты на рабочий стол")
            .setView(root)
            .setPositiveButton("+ Кнопка (2×1)") { _, _ ->
                BypassWidgets.requestPin(ctx, ToggleWidgetProvider::class.java)
            }
            .setNeutralButton("+ Статус (3×1)") { _, _ ->
                BypassWidgets.requestPin(ctx, StatusWidgetProvider::class.java)
            }
            .setNegativeButton("Закрыть", null)
            .show()
    }
}
