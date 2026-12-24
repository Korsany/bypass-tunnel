package dev.bypasstunnel.app

import android.app.PendingIntent
import android.appwidget.AppWidgetManager
import android.appwidget.AppWidgetProvider
import android.content.ComponentName
import android.content.Context
import android.content.Intent
import android.graphics.Color
import android.net.VpnService
import android.os.Build
import android.widget.RemoteViews
import android.widget.Toast

object BypassWidgets {
    const val ACTION_TOGGLE = "dev.bypasstunnel.app.WIDGET_TOGGLE"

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
        val rv = RemoteViews(context.packageName, R.layout.widget_toggle)
        rv.setImageViewResource(
            R.id.wToggleDot,
            if (active) R.drawable.bg_widget_dot_on else R.drawable.bg_widget_dot_off,
        )
        rv.setTextViewText(R.id.wToggleBtn, if (active) "Выключить" else "Включить")
        rv.setInt(
            R.id.wToggleBtn,
            "setBackgroundResource",
            if (active) R.drawable.bg_widget_btn_on else R.drawable.bg_widget_btn_off,
        )
        rv.setTextColor(
            R.id.wToggleBtn,
            Color.parseColor(if (active) "#0D1B1A" else "#E8EEEC"),
        )
        rv.setOnClickPendingIntent(R.id.widgetToggleRoot, togglePendingIntent(context))
        return rv
    }

    fun buildStatusViews(context: Context, state: TunnelState): RemoteViews {
        val settings = SettingsStore(context).load()
        val rv = RemoteViews(context.packageName, R.layout.widget_status)
        val active = state is TunnelState.Connected || state is TunnelState.Connecting

        rv.setImageViewResource(
            R.id.wStatusDot,
            if (active) R.drawable.bg_widget_dot_on else R.drawable.bg_widget_dot_off,
        )
        rv.setInt(
            R.id.wStatusBtn,
            "setBackgroundResource",
            if (active) R.drawable.bg_widget_btn_on else R.drawable.bg_widget_btn_off,
        )
        rv.setTextColor(
            R.id.wStatusBtn,
            Color.parseColor(if (active) "#0D1B1A" else "#E8EEEC"),
        )
        rv.setTextViewText(R.id.wStatusBtn, if (active) "Выкл" else "Вкл")

        when (state) {
            is TunnelState.Connected -> {
                rv.setTextViewText(R.id.wStatusTitle, "Подключено")
                rv.setTextColor(R.id.wStatusTitle, Color.parseColor("#78C6BE"))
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
                rv.setTextColor(R.id.wStatusTitle, Color.parseColor("#78C6BE"))
                rv.setTextViewText(R.id.wStatusSub, state.label)
            }
            is TunnelState.Error -> {
                rv.setTextViewText(R.id.wStatusTitle, "Ошибка")
                rv.setTextColor(R.id.wStatusTitle, Color.parseColor("#E57373"))
                rv.setTextViewText(R.id.wStatusSub, state.message)
            }
            TunnelState.Idle -> {
                rv.setTextViewText(R.id.wStatusTitle, "Отключено")
                rv.setTextColor(R.id.wStatusTitle, Color.parseColor("#E8EEEC"))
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

        rv.setOnClickPendingIntent(R.id.wStatusBtn, togglePendingIntent(context))
        rv.setOnClickPendingIntent(R.id.wStatusTextBox, openAppPendingIntent(context))
        return rv
    }
}

class ToggleWidgetProvider : AppWidgetProvider() {
    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action == BypassWidgets.ACTION_TOGGLE) {
            BypassWidgets.handleToggle(context)
            return
        }
        super.onReceive(context, intent)
    }

    override fun onUpdate(context: Context, appWidgetManager: AppWidgetManager, appWidgetIds: IntArray) {
        appWidgetManager.updateAppWidget(appWidgetIds, BypassWidgets.buildToggleViews(context, BypassVpnService.state.value))
    }
}

class StatusWidgetProvider : AppWidgetProvider() {
    override fun onUpdate(context: Context, appWidgetManager: AppWidgetManager, appWidgetIds: IntArray) {
        appWidgetManager.updateAppWidget(appWidgetIds, BypassWidgets.buildStatusViews(context, BypassVpnService.state.value))
    }
}
