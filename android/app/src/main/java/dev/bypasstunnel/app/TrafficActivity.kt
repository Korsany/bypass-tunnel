package dev.bypasstunnel.app

import android.os.Bundle
import android.widget.LinearLayout
import android.widget.ScrollView
import androidx.appcompat.app.AppCompatActivity
import core.Core
import org.json.JSONArray

/** Куда ушёл трафик с момента включения туннеля. Обновляется только по кнопке. */
class TrafficActivity : AppCompatActivity() {
    private lateinit var list: LinearLayout

    private val routes = mapOf("direct" to "Напрямую", "dpi" to "ciadpi", "awg" to "AWG")

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        list = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(20), dp(12), dp(20), dp(24))
        }
        setInsetContent(ScrollView(this).apply {
            setBackgroundColor(getColor(R.color.bg_surface))
            addView(list)
        })
    }

    override fun onResume() {
        super.onResume()
        render()
    }

    private fun render() {
        list.removeAllViews()
        list.addView(label("‹  Трафик", 22f).apply { setOnClickListener { finish() } })
        list.addView(label("Обновить", 14f, R.color.text_secondary).apply {
            setPadding(0, dp(16), 0, dp(8))
            setOnClickListener { render() }
        })
        val rows = JSONArray(Core.trafficJSON())
        if (rows.length() == 0) {
            list.addView(label("Пока пусто. Включи туннель и попользуйся интернетом.", 15f))
            return
        }
        val items = (0 until rows.length()).map { rows.getJSONObject(it) }
        for ((route, title) in routes) {
            val total = items.filter { it.getString("route") == route }.sumOf { it.getLong("up") + it.getLong("down") }
            list.addView(label("$title: ${size(total)}", 18f).apply { setPadding(0, dp(6), 0, 0) })
        }
        list.addView(label("По приложениям", 14f, R.color.text_secondary).apply { setPadding(0, dp(20), 0, dp(4)) })
        for (item in items.take(30)) {
            val pkg = item.getString("app")
            val name = runCatching {
                packageManager.getApplicationLabel(packageManager.getApplicationInfo(pkg, 0)).toString()
            }.getOrDefault(pkg.ifBlank { "Неизвестно" })
            val route = routes[item.getString("route")] ?: item.getString("route")
            list.addView(label(name, 15f).apply { setPadding(0, dp(10), 0, 0) })
            list.addView(
                label("$route · ↑ ${size(item.getLong("up"))} · ↓ ${size(item.getLong("down"))}", 13f, R.color.text_secondary)
            )
        }
    }

    private fun size(bytes: Long): String = android.text.format.Formatter.formatShortFileSize(this, bytes)
}
