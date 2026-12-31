package dev.bypasstunnel.rust;

import android.app.Activity;
import android.app.PendingIntent;
import android.appwidget.AppWidgetManager;
import android.appwidget.AppWidgetProvider;
import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.net.VpnService;
import android.os.Build;
import android.os.Bundle;
import android.view.View;
import android.widget.RemoteViews;
import dev.bypasstunnel.app.rust.R;
import org.json.JSONObject;

public final class RustWidgets {
    public static final String ACTION_TOGGLE = "dev.bypasstunnel.app.rust.WIDGET_TOGGLE";

    private RustWidgets() {}

    public static void updateAll(Context ctx) {
        try {
            AppWidgetManager mgr = AppWidgetManager.getInstance(ctx);
            JSONObject st = RustVpnService.statusJson();
            boolean on = st.optBoolean("running", false);
            boolean conn = st.optBoolean("connecting", false);
            String label = st.optString("label", "Bypass Rust");

            int[] miniIds = mgr.getAppWidgetIds(new ComponentName(ctx, MiniWidgetProvider.class));
            for (int id : miniIds) {
                RemoteViews rv = new RemoteViews(ctx.getPackageName(), R.layout.widget_mini);
                rv.setViewVisibility(R.id.wMiniIcon, View.VISIBLE);
                rv.setViewVisibility(R.id.wMiniDot, View.VISIBLE);
                rv.setImageViewResource(R.id.wMiniDot, on ? R.drawable.bg_widget_dot_on : R.drawable.bg_widget_dot_off);
                rv.setOnClickPendingIntent(R.id.widgetMiniRoot, togglePi(ctx, 11));
                mgr.updateAppWidget(id, rv);
            }

            int[] togIds = mgr.getAppWidgetIds(new ComponentName(ctx, ToggleWidgetProvider.class));
            for (int id : togIds) {
                RemoteViews rv = new RemoteViews(ctx.getPackageName(), R.layout.widget_toggle);
                rv.setImageViewResource(R.id.wToggleSwitch, on ? R.drawable.ic_widget_switch_on : R.drawable.ic_widget_switch_off);
                rv.setOnClickPendingIntent(R.id.widgetToggleRoot, togglePi(ctx, 12));
                mgr.updateAppWidget(id, rv);
            }

            int[] stIds = mgr.getAppWidgetIds(new ComponentName(ctx, StatusWidgetProvider.class));
            for (int id : stIds) {
                RemoteViews rv = new RemoteViews(ctx.getPackageName(), R.layout.widget_status);
                rv.setTextViewText(R.id.wStatusTitle, conn ? "Подключение…" : (on ? "Подключено" : "Отключено"));
                rv.setTextViewText(R.id.wStatusSub, on && !label.isEmpty() ? label : "Bypass Rust");
                rv.setImageViewResource(R.id.wStatusSwitch, on ? R.drawable.ic_widget_switch_on : R.drawable.ic_widget_switch_off);
                rv.setOnClickPendingIntent(R.id.wStatusSwitch, togglePi(ctx, 13));
                rv.setOnClickPendingIntent(R.id.wStatusTextBox, openAppPi(ctx));
                mgr.updateAppWidget(id, rv);
            }
        } catch (Throwable ignored) {}
    }

    private static PendingIntent togglePi(Context ctx, int req) {
        Intent i = new Intent(ctx, ToggleWidgetProvider.class).setAction(ACTION_TOGGLE);
        return PendingIntent.getBroadcast(ctx, req, i, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
    }

    private static PendingIntent openAppPi(Context ctx) {
        Intent i = new Intent(ctx, MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
        return PendingIntent.getActivity(ctx, 14, i, PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT);
    }

    static void handleToggle(Context ctx) {
        JSONObject st = RustVpnService.statusJson();
        if (st.optBoolean("running", false) || st.optBoolean("connecting", false)) {
            ctx.startService(new Intent(ctx, RustVpnService.class).setAction(RustVpnService.ACTION_STOP));
        } else {
            Intent prep = VpnService.prepare(ctx);
            if (prep != null) {
                ctx.startActivity(new Intent(ctx, WidgetToggleActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK));
            } else {
                Intent i = new Intent(ctx, RustVpnService.class).setAction(RustVpnService.ACTION_START);
                if (Build.VERSION.SDK_INT >= 26) ctx.startForegroundService(i);
                else ctx.startService(i);
            }
        }
        updateAll(ctx);
    }

    public static void requestPin(Context ctx, String kind) {
        if (Build.VERSION.SDK_INT < 26) return;
        AppWidgetManager mgr = AppWidgetManager.getInstance(ctx);
        if (!mgr.isRequestPinAppWidgetSupported()) return;
        Class<?> cls = "mini".equals(kind) ? MiniWidgetProvider.class
            : "status".equals(kind) ? StatusWidgetProvider.class : ToggleWidgetProvider.class;
        mgr.requestPinAppWidget(new ComponentName(ctx, cls), null, null);
    }

    public static class ToggleWidgetProvider extends AppWidgetProvider {
        @Override public void onUpdate(Context ctx, AppWidgetManager mgr, int[] ids) { updateAll(ctx); }
        @Override public void onReceive(Context ctx, Intent i) {
            super.onReceive(ctx, i);
            if (ACTION_TOGGLE.equals(i.getAction())) handleToggle(ctx);
        }
    }

    public static class StatusWidgetProvider extends AppWidgetProvider {
        @Override public void onUpdate(Context ctx, AppWidgetManager mgr, int[] ids) { updateAll(ctx); }
    }

    public static class MiniWidgetProvider extends AppWidgetProvider {
        @Override public void onUpdate(Context ctx, AppWidgetManager mgr, int[] ids) { updateAll(ctx); }
    }

    public static class WidgetToggleActivity extends Activity {
        @Override
        protected void onCreate(Bundle savedInstanceState) {
            super.onCreate(savedInstanceState);
            Intent prep = VpnService.prepare(this);
            if (prep != null) startActivityForResult(prep, 201);
            else {
                Intent i = new Intent(this, RustVpnService.class).setAction(RustVpnService.ACTION_START);
                if (Build.VERSION.SDK_INT >= 26) startForegroundService(i);
                else startService(i);
                finish();
            }
        }

        @Override
        protected void onActivityResult(int req, int res, Intent data) {
            if (req == 201 && res == RESULT_OK) {
                Intent i = new Intent(this, RustVpnService.class).setAction(RustVpnService.ACTION_START);
                if (Build.VERSION.SDK_INT >= 26) startForegroundService(i);
                else startService(i);
            }
            finish();
        }
    }
}
