package dev.bypasstunnel.app

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.graphics.Typeface
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import com.google.android.material.dialog.MaterialAlertDialogBuilder

object SharedUiHelpers {
    const val BASE_AWG_ASSET = "awg-configs-base.zip"
    const val GOOGLE_AI_MODE_URL = "https://www.google.com/search?udm=50"
    const val DONATE_URL = "https://www.donationalerts.com/r/korsanys"
    const val FLOWSEAL_GUIDE_URL =
        "https://github.com/Flowseal/tg-ws-proxy/blob/main/docs/RU/CfWorker.md"

    fun openUrl(context: Context, url: String) {
        runCatching {
            context.startActivity(
                android.content.Intent(android.content.Intent.ACTION_VIEW, android.net.Uri.parse(url))
            )
        }
    }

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
