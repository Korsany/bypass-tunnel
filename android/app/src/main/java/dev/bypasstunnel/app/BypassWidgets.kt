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

    fun renderCardBitmap(widthPx: Int, heightPx: Int, density: Float, style: WidgetStyleConfig): Bitmap =
        renderBoundedCardBitmap(
            cellWDp = widthPx / density.coerceAtLeast(1f),
            cellHDp = heightPx / density.coerceAtLeast(1f),
            cardWDp = widthPx / density.coerceAtLeast(1f),
            cardHDp = heightPx / density.coerceAtLeast(1f),
            density = density,
            style = style,
        )

    private const val ICON_ROW_BIAS = 0.14f

    private fun renderBoundedCardBitmap(
        cellWDp: Float,
        cellHDp: Float,
        cardWDp: Float,
        cardHDp: Float,
        density: Float,
        style: WidgetStyleConfig,
        verticalBias: Float = 0.5f,
        dotOn: Boolean? = null,
        powerState: TunnelState? = null,
    ): Bitmap {
        val safeD = density.coerceAtLeast(1f)
        val rawW = (cellWDp * safeD).coerceAtLeast(16f)
        val rawH = (cellHDp * safeD).coerceAtLeast(16f)
        val scale = (960f / maxOf(rawW, rawH)).coerceAtMost(1f)
        val w = (rawW * scale).toInt().coerceAtLeast(16)
        val h = (rawH * scale).toInt().coerceAtLeast(16)
        val effD = safeD * scale

        val cw = (cardWDp * effD).coerceIn(16f, w.toFloat())
        val ch = (cardHDp * effD).coerceIn(16f, h.toFloat())
        val left = (w - cw) / 2f
        val top = (h - ch) * verticalBias.coerceIn(0f, 1f)

        val bmp = Bitmap.createBitmap(w, h, Bitmap.Config.ARGB_8888)
        val canvas = Canvas(bmp)
        val strokePx = if (style.showBorder) 1.2f * effD else 0f
        val inset = strokePx / 2f
        val rect = RectF(left + inset, top + inset, left + cw - inset, top + ch - inset)
        val r = (style.cornerDp * effD).coerceAtMost(minOf(cw, ch) / 2f)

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

        if (powerState != null) {
            drawPowerButton(canvas, left + cw / 2f, top + ch / 2f, minOf(cw, ch), effD, style, powerState)
        }

        if (dotOn != null) {
            val dotR = 3.5f * effD
            val dotInset = (10f * effD).coerceAtMost(minOf(cw, ch) / 3f)
            val dotPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
                color = if (dotOn) {
                    if (style.lightTheme) 0xFF121212.toInt() else 0xFFE2E2E2.toInt()
                } else {
                    0xFF4A5754.toInt()
                }
            }
            canvas.drawCircle(left + cw - dotInset, top + dotInset, dotR, dotPaint)
        }
        return bmp
    }

    private fun drawPowerButton(
        canvas: Canvas,
        cx: Float,
        cy: Float,
        side: Float,
        effD: Float,
        style: WidgetStyleConfig,
        state: TunnelState,
    ) {
        val light = style.lightTheme
        val discR = side * 0.30f
        val discFill = Paint(Paint.ANTI_ALIAS_FLAG)
        val ringPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            this.style = Paint.Style.STROKE
            strokeWidth = 1.4f * effD
        }
        val glyphColor: Int
        when (state) {
            is TunnelState.Connected -> {
                discFill.color = if (light) 0xFF121212.toInt() else 0xFFE8E8E8.toInt()
                canvas.drawCircle(cx, cy, discR, discFill)
                ringPaint.color = if (light) 0x2A121212 else 0x42FFFFFF
                canvas.drawCircle(cx, cy, discR + 2.8f * effD, ringPaint)
                glyphColor = if (light) 0xFFF2F2F2.toInt() else 0xFF121212.toInt()
            }
            is TunnelState.Connecting -> {
                discFill.color = if (light) 0x1F121212 else 0x2EFFFFFF
                canvas.drawCircle(cx, cy, discR, discFill)
                ringPaint.strokeWidth = 2.2f * effD
                ringPaint.color = if (light) 0xFF121212.toInt() else 0xFFE8E8E8.toInt()
                canvas.drawCircle(cx, cy, discR, ringPaint)
                glyphColor = if (light) 0xFF121212.toInt() else 0xFFF2F2F2.toInt()
            }
            is TunnelState.Error -> {
                discFill.color = 0x38E57373
                canvas.drawCircle(cx, cy, discR, discFill)
                ringPaint.strokeWidth = 1.6f * effD
                ringPaint.color = 0xCCE57373.toInt()
                canvas.drawCircle(cx, cy, discR, ringPaint)
                glyphColor = 0xFFE57373.toInt()
            }
            TunnelState.Idle -> {
                discFill.color = if (light) 0x18000000 else 0x26FFFFFF
                canvas.drawCircle(cx, cy, discR, discFill)
                ringPaint.color = if (light) 0x26000000 else 0x38FFFFFF
                canvas.drawCircle(cx, cy, discR, ringPaint)
                glyphColor = if (light) 0xFF3A3A3A.toInt() else 0xFFE2E2E2.toInt()
            }
        }

        val glyphR = discR * 0.46f
        val stroke = (glyphR * 0.26f).coerceAtLeast(1.8f * effD)
        val glyphPaint = Paint(Paint.ANTI_ALIAS_FLAG).apply {
            this.style = Paint.Style.STROKE
            strokeWidth = stroke
            strokeCap = Paint.Cap.ROUND
            color = glyphColor
        }
        val arcCy = cy + glyphR * 0.08f
        val arcRect = RectF(cx - glyphR, arcCy - glyphR, cx + glyphR, arcCy + glyphR)
        canvas.drawArc(arcRect, -52f, 284f, false, glyphPaint)
        canvas.drawLine(cx, arcCy - glyphR * 1.08f, cx, arcCy - glyphR * 0.12f, glyphPaint)
    }

    private fun cellSizeDp(
        context: Context,
        options: android.os.Bundle?,
        defaultW: Float,
        defaultH: Float,
    ): Pair<Float, Float> {
        if (options == null) return defaultW to defaultH
        val landscape = context.resources.configuration.orientation ==
            android.content.res.Configuration.ORIENTATION_LANDSCAPE
        val wKey = if (landscape) AppWidgetManager.OPTION_APPWIDGET_MAX_WIDTH else AppWidgetManager.OPTION_APPWIDGET_MIN_WIDTH
        val hKey = if (landscape) AppWidgetManager.OPTION_APPWIDGET_MIN_HEIGHT else AppWidgetManager.OPTION_APPWIDGET_MAX_HEIGHT
        val w = options.getInt(wKey, 0).toFloat()
        val h = options.getInt(hKey, 0).toFloat()
        return (if (w > 0f) w else defaultW) to (if (h > 0f) h else defaultH)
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
        for (id in mgr.getAppWidgetIds(ComponentName(context, ToggleWidgetProvider::class.java))) {
            mgr.updateAppWidget(id, buildToggleViews(context, state, mgr.getAppWidgetOptions(id)))
        }
        for (id in mgr.getAppWidgetIds(ComponentName(context, StatusWidgetProvider::class.java))) {
            mgr.updateAppWidget(id, buildStatusViews(context, state, mgr.getAppWidgetOptions(id)))
        }
        for (id in mgr.getAppWidgetIds(ComponentName(context, MiniWidgetProvider::class.java))) {
            mgr.updateAppWidget(id, buildMiniViews(context, state, mgr.getAppWidgetOptions(id)))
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

    fun buildToggleViews(
        context: Context,
        state: TunnelState,
        options: android.os.Bundle? = null,
    ): RemoteViews {
        val active = state is TunnelState.Connected || state is TunnelState.Connecting
        val style = loadStyle(context)
        val d = context.resources.displayMetrics.density
        val (cellW, cellH) = cellSizeDp(context, options, defaultW = 140f, defaultH = 60f)
        // Keep a sleek horizontal pill height on tall HyperOS/Vivo cells unless resized taller.
        val cardH = if (cellH < 120f) minOf(cellH, 60f) else cellH
        val bias = if (cellH > cardH) ICON_ROW_BIAS else 0.5f
        val extraPx = ((cellH - cardH) * d).coerceAtLeast(0f)
        val topPad = (extraPx * bias).toInt()
        val botPad = (extraPx - topPad).toInt()
        val rv = RemoteViews(context.packageName, R.layout.widget_toggle)
        rv.setImageViewBitmap(
            R.id.wToggleBg,
            renderBoundedCardBitmap(cellW, cellH, cellW, cardH, d, style, verticalBias = bias),
        )
        rv.setViewPadding(R.id.wToggleContent, 0, topPad, 0, botPad)
        rv.setImageViewResource(
            R.id.wToggleSwitch,
            if (active) R.drawable.ic_widget_switch_on else R.drawable.ic_widget_switch_off,
        )
        rv.setOnClickPendingIntent(R.id.widgetToggleRoot, togglePendingIntent(context))
        return rv
    }

    fun buildStatusViews(
        context: Context,
        state: TunnelState,
        options: android.os.Bundle? = null,
    ): RemoteViews {
        val settings = SettingsStore(context).load()
        val style = loadStyle(context)
        val d = context.resources.displayMetrics.density
        val (cellW, cellH) = cellSizeDp(context, options, defaultW = 220f, defaultH = 64f)
        val cardH = if (cellH < 120f) minOf(cellH, 64f) else cellH
        val bias = if (cellH > cardH) ICON_ROW_BIAS else 0.5f
        val extraPx = ((cellH - cardH) * d).coerceAtLeast(0f)
        val padH = (14 * d).toInt()
        val baseV = (8 * d).toInt()
        val topShift = (extraPx * bias).toInt()
        val botShift = (extraPx - topShift).toInt()
        val rv = RemoteViews(context.packageName, R.layout.widget_status)
        val active = state is TunnelState.Connected || state is TunnelState.Connecting

        rv.setImageViewBitmap(
            R.id.wStatusBg,
            renderBoundedCardBitmap(cellW, cellH, cellW, cardH, d, style, verticalBias = bias),
        )
        rv.setViewPadding(R.id.wStatusContent, padH, baseV + topShift, padH, baseV + botShift)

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

    fun buildMiniViews(
        context: Context,
        state: TunnelState,
        options: android.os.Bundle? = null,
    ): RemoteViews {
        val active = state is TunnelState.Connected || state is TunnelState.Connecting
        val style = loadStyle(context)
        val d = context.resources.displayMetrics.density
        val (cellW, cellH) = cellSizeDp(context, options, defaultW = 60f, defaultH = 60f)
        val minDim = minOf(cellW, cellH)
        // True square matching app icon size on HyperOS/Vivo; expands naturally if resized >= 2x2.
        val side = if (minDim < 110f) minOf(minDim, 60f) else minDim
        val bias = if (cellH > side && minDim < 110f) ICON_ROW_BIAS else 0.5f
        val rv = RemoteViews(context.packageName, R.layout.widget_mini)
        rv.setImageViewBitmap(
            R.id.wMiniBg,
            renderBoundedCardBitmap(
                cellWDp = cellW,
                cellHDp = cellH,
                cardWDp = side,
                cardHDp = side,
                density = d,
                style = style,
                verticalBias = bias,
                dotOn = if (style.showStatusDot) active else null,
                powerState = state,
            ),
        )
        rv.setViewVisibility(R.id.wMiniIcon, View.GONE)
        rv.setViewVisibility(R.id.wMiniDot, View.GONE)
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
        val state = BypassVpnService.state.value
        for (id in ids) {
            mgr.updateAppWidget(id, BypassWidgets.buildToggleViews(context, state, mgr.getAppWidgetOptions(id)))
        }
    }

    override fun onAppWidgetOptionsChanged(
        context: Context,
        mgr: AppWidgetManager,
        appWidgetId: Int,
        newOptions: android.os.Bundle,
    ) {
        mgr.updateAppWidget(appWidgetId, BypassWidgets.buildToggleViews(context, BypassVpnService.state.value, newOptions))
    }
}

class StatusWidgetProvider : AppWidgetProvider() {
    override fun onUpdate(context: Context, mgr: AppWidgetManager, ids: IntArray) {
        val state = BypassVpnService.state.value
        for (id in ids) {
            mgr.updateAppWidget(id, BypassWidgets.buildStatusViews(context, state, mgr.getAppWidgetOptions(id)))
        }
    }

    override fun onAppWidgetOptionsChanged(
        context: Context,
        mgr: AppWidgetManager,
        appWidgetId: Int,
        newOptions: android.os.Bundle,
    ) {
        mgr.updateAppWidget(appWidgetId, BypassWidgets.buildStatusViews(context, BypassVpnService.state.value, newOptions))
    }
}

class MiniWidgetProvider : AppWidgetProvider() {
    override fun onUpdate(context: Context, mgr: AppWidgetManager, ids: IntArray) {
        val state = BypassVpnService.state.value
        for (id in ids) {
            mgr.updateAppWidget(id, BypassWidgets.buildMiniViews(context, state, mgr.getAppWidgetOptions(id)))
        }
    }

    override fun onAppWidgetOptionsChanged(
        context: Context,
        mgr: AppWidgetManager,
        appWidgetId: Int,
        newOptions: android.os.Bundle,
    ) {
        mgr.updateAppWidget(appWidgetId, BypassWidgets.buildMiniViews(context, BypassVpnService.state.value, newOptions))
    }
}
