package dev.bypasstunnel.app

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.graphics.Bitmap
import android.graphics.Canvas
import android.graphics.Color
import android.graphics.Paint
import android.graphics.RectF
import android.net.VpnService
import android.os.Build
import android.view.View
import android.widget.RemoteViews
import android.widget.Toast

data class WidgetStyleConfig(
    val bgOpacity: Int = 80, // 0..100
    val cornerDp: Int = 20,  // 8..32
    val showBorder: Boolean = true,
    val showStatusDot: Boolean = false,
    val lightTheme: Boolean = false,
)

object BypassWidgets {
    const val ACTION_TOGGLE = "dev.bypasstunnel.app.WIDGET_TOGGLE"
    private const val PREFS = "bypass_tunnel_settings"

    fun loadStyle(context: Context): WidgetStyleConfig {
        val sp = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        return WidgetStyleConfig(
            bgOpacity = sp.getInt("widget_bg_opacity", 80).coerceIn(0, 100),
            cornerDp = sp.getInt("widget_corner_dp", 20).coerceIn(8, 32),
            showBorder = sp.getBoolean("widget_show_border", true),
            showStatusDot = sp.getBoolean("widget_show_dot", false),
            lightTheme = sp.getBoolean("widget_light_theme", false),
        )
    }

    fun saveStyle(context: Context, style: WidgetStyleConfig) {
        context.getSharedPreferences(PREFS, Context.MODE_PRIVATE).edit()
            .putInt("widget_bg_opacity", style.bgOpacity.coerceIn(0, 100))
            .putInt("widget_corner_dp", style.cornerDp.coerceIn(8, 32))
            .putBoolean("widget_show_border", style.showBorder)
            .putBoolean("widget_show_dot", style.showStatusDot)
            .putBoolean("widget_light_theme", style.lightTheme)
            .apply()
        updateAll(context)
    }

    fun renderCardBitmap(widthPx: Int, heightPx: Int, density: Float, style: WidgetStyleConfig): Bitmap {
        val w = widthPx.coerceAtLeast(16)
        val h = heightPx.coerceAtLeast(16)
        val bmp = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bmp)
        val strokePx = if (style.showBorder) 1.2f * density else 0f
        val inset = strokePx / 2f
        val rect = RectF(inset, inset, w - inset, h - inset)
        val r = style.cornerDp * density

        val alpha = ((style.bgOpacity.coerceIn(0, 100) / 100f) * 255f).toInt()
        val baseRgb = if (style.lightTheme) Color.rgb(0xE2, 0xE2, 0xE2) else Color.rgb(0x16, 0x16, 0x16)
        val fillPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            color = Color.argb(alpha, Color.red(baseRgb), Color.green(baseRgb), Color.blue(baseRgb))
        }
        canvas.drawRoundRect(rect, r, r, fillPaint)

        if (style.showBorder) {
            val borderPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                this.style = Paint.Style.STROKE
                strokeWidth = strokePx
                color = if (style.lightTheme) 0x33121212 else 0x30FFFFFF
            }
            canvas.drawRoundRect(rect, r, r, borderPaint)
        }
        return bmp
    }

    fun requestPin(context: Context, providerClass: Class<out AppWidgetProvider>) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val mgr = AppWidgetManager.getInstance(context)
            if (mgr.isRequestPinAppWidgetSupported) {
                val component = ComponentName(context, providerClass)
                val ok = mgr.requestPinAppWidget(component, null, null)
                if (!ok) {
                    Toast.makeText(context, "Лаунчер не позволил добавить виджет автоматически", Toast.LENGTH_SHORT).show()
                }
                return
            }
        }
        Toast.makeText(context, "Зажми рабочий стол → Виджеты → Bypass Tunnel", Toast.LENGTH_LONG).show()
    }

    fun updateAll(context: Context, state: TunnelState = BypassVpnService.state.value) {
        val mgr = AppWidgetManager.getInstance(context)
        val toggleIds = mgr.getAppWidgetIds(ComponentName(context, ToggleWidgetProvider::class.java))
        if (toggleIds.isNotEmpty()) {
            val rv = buildToggleViews(context, state)
            mgr.updateAppWidget(toggleIds, rv)
        }
        val statusIds = mgr.getAppWidgetIds(ComponentName(context, StatusWidgetProvider::class.java))
        if (statusIds.isNotEmpty()) {
            val rv = buildStatusViews(context, state)
            mgr.updateAppWidget(statusIds, rv)
        }
        val miniIds = mgr.getAppWidgetIds(ComponentName(context, MiniWidgetProvider::class.java))
        if (miniIds.isNotEmpty()) {
            val rv = buildMiniViews(context, state)
            mgr.updateAppWidget(miniIds, rv)
        }
    }

    fun handleToggle(context: Context) {
        when (BypassVpnService.state.value) {
            is TunnelState.Connected, is TunnelState.Connecting -> {
                BypassVpnService.stop(context)
            }
            else -> {
                if (VpnService.prepare(context) != null) {
                    val launch = Intent(context, MainActivity::class.java).apply {
                        addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP)
                    }
                    context.startActivity(launch)
                    return
                }
                val profile = ProfileStore(context).selectedProfile()
                BypassVpnService.start(context, profile)
            }
        }
    }

    private fun togglePendingIntent(context: Context): PendingIntent {
        val intent = Intent(context, ToggleWidgetProvider::class.java).apply {
            action = ACTION_TOGGLE
        }
        return PendingIntent.getBroadcast(
            context,
            101,
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
    }

    private fun openAppPendingIntent(context: Context): PendingIntent {
        val intent = Intent(context, MainActivity::class.java).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK or Intent.FLAG_ACTIVITY_CLEAR_TOP)
        }
        return PendingIntent.getActivity(
            context,
            102,
            intent,
            PendingIntent.FLAG_UPDATE_CURRENT or PendingIntent.FLAG_IMMUTABLE,
        )
    }

    fun buildToggleViews(context: Context, state: TunnelState): RemoteViews {
        val active = state is TunnelState.Connected || state is TunnelState.Connecting
        val style = loadStyle(context)
        val d = context.resources.displayMetrics.density
        val rv = RemoteViews(context.packageName, R.layout.widget_toggle)
        rv.setImageViewBitmap(
            R.id.wToggleBg,
            renderCardBitmap((140 * d).toInt(), (72 * d).toInt(), d, style),
        )
        rv.setImageViewResource(
            R.id.wToggleSwitch,
            if (active) R.drawable.ic_widget_switch_on else R.drawable.ic_widget_switch_off,
        )
        rv.setOnClickPendingIntent(R.id.widgetToggleRoot, togglePendingIntent(context))
        return rv
    }

    fun buildStatusViews(context: Context, state: TunnelState): RemoteViews {
        val settings = SettingsStore(context).load()
        val style = loadStyle(context)
        val d = context.resources.displayMetrics.density
        val rv = RemoteViews(context.packageName, R.layout.widget_status)
        val active = state is TunnelState.Connected || state is TunnelState.Connecting

        rv.setImageViewBitmap(
            R.id.wStatusBg,
            renderCardBitmap((260 * d).toInt(), (72 * d).toInt(), d, style),
        )

        rv.setViewVisibility(R.id.wStatusDot, if (style.showStatusDot) View.VISIBLE else View.GONE)
        rv.setImageViewResource(
            R.id.wStatusDot,
            if (active) R.drawable.bg_widget_dot_on else R.drawable.bg_widget_dot_off,
        )
        rv.setImageViewResource(
            R.id.wStatusSwitch,
            if (active) R.drawable.ic_widget_switch_on else R.drawable.ic_widget_switch_off,
        )

        val titleColor = if (style.lightTheme) Color.parseColor("#121212") else Color.parseColor("#F2F2F2")
        val subColor = if (style.lightTheme) Color.parseColor("#99121212") else Color.parseColor("#B3F2F2F2")
        rv.setTextColor(R.id.wStatusSub, subColor)

        when (state) {
            is TunnelState.Connected -> {
                rv.setTextViewText(R.id.wStatusTitle, "Подключено")
                rv.setTextColor(R.id.wStatusTitle, titleColor)
                val mods = buildList {
                    if (state.awgActive) add("VPN")
                    if (state.dpiPreset.isNotBlank()) add("DPI")
                    if (state.tgwsLink.isNotBlank()) add("TG")
                    add("ИИ")
                }
                val prof = state.label.ifBlank { mods.joinToString(" • ") }
                rv.setTextViewText(R.id.wStatusSub, "$prof • ${mods.joinToString(" · ")}")
            }
            is TunnelState.Connecting -> {
                rv.setTextViewText(R.id.wStatusTitle, "Подключение…")
                rv.setTextColor(R.id.wStatusTitle, titleColor)
                rv.setTextViewText(R.id.wStatusSub, state.label)
            }
            is TunnelState.Error -> {
                rv.setTextViewText(R.id.wStatusTitle, "Ошибка")
                rv.setTextColor(R.id.wStatusTitle, Color.parseColor("#E57373"))
                rv.setTextViewText(R.id.wStatusSub, state.message)
            }
            TunnelState.Idle -> {
                rv.setTextViewText(R.id.wStatusTitle, "Отключено")
                rv.setTextColor(R.id.wStatusTitle, titleColor)
                val mods = buildList {
                    if (settings.enableAwg) add("VPN")
                    if (settings.enableDpi) add("DPI")
                    if (settings.enableTgws) add("TG")
                    if (settings.enableDoh) add("DoH")
                }
                rv.setTextViewText(
                    R.id.wStatusSub,
                    if (mods.isEmpty()) "Модули выключены" else mods.joinToString(" · "),
                )
            }
        }

        rv.setOnClickPendingIntent(R.id.wStatusSwitch, togglePendingIntent(context))
        rv.setOnClickPendingIntent(R.id.wStatusTextBox, openAppPendingIntent(context))
        return rv
    }

    fun buildMiniViews(context: Context, state: TunnelState): RemoteViews {
        val active = state is TunnelState.Connected || state is TunnelState.Connecting
        val style = loadStyle(context)
        val d = context.resources.displayMetrics.density
        val rv = RemoteViews(context.packageName, R.layout.widget_mini)
        rv.setImageViewBitmap(
            R.id.wMiniBg,
            renderCardBitmap((72 * d).toInt(), (72 * d).toInt(), d, style),
        )
        val iconColor = when {
            state is TunnelState.Error -> Color.parseColor("#E57373")
            style.lightTheme && active -> Color.parseColor("#121212")
            style.lightTheme -> Color.parseColor("#8A8A8A")
            active -> Color.parseColor("#E2E2E2")
            else -> Color.parseColor("#6E6E6E")
        }
        rv.setInt(R.id.wMiniIcon, "setColorFilter", iconColor)
        rv.setViewVisibility(R.id.wMiniDot, if (style.showStatusDot) View.VISIBLE else View.GONE)
        rv.setImageViewResource(
            R.id.wMiniDot,
            if (active) R.drawable.bg_widget_dot_on else R.drawable.bg_widget_dot_off,
        )
        rv.setOnClickPendingIntent(R.id.widgetMiniRoot, togglePendingIntent(context))
        return rv
    }
}

class ToggleWidgetProvider : AppWidgetProvider() {
    override fun onReceive(context: Context, intent: Intent) {
        super.onReceive(context, intent)
        if (intent.action == BypassWidgets.ACTION_TOGGLE) {
            BypassWidgets.handleToggle(context)
        }
    }

    override fun onUpdate(context: Context, mgr: AppWidgetManager, ids: IntArray) {
        val rv = BypassWidgets.buildToggleViews(context, BypassVpnService.state.value)
        mgr.updateAppWidget(ids, rv)
    }
}

class StatusWidgetProvider : AppWidgetProvider() {
    override fun onUpdate(context: Context, mgr: AppWidgetManager, ids: IntArray) {
        val rv = BypassWidgets.buildStatusViews(context, BypassVpnService.state.value)
        mgr.updateAppWidget(ids, rv)
    }
}

class MiniWidgetProvider : AppWidgetProvider() {
    override fun onUpdate(context: Context, mgr: AppWidgetManager, ids: IntArray) {
        val rv = BypassWidgets.buildMiniViews(context, BypassVpnService.state.value)
        mgr.updateAppWidget(ids, rv)
    }
}
