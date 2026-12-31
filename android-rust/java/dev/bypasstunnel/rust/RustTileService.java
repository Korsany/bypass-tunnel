package dev.bypasstunnel.rust;

import android.content.ComponentName;
import android.content.Context;
import android.content.Intent;
import android.net.VpnService;
import android.os.Build;
import android.service.quicksettings.Tile;
import android.service.quicksettings.TileService;
import org.json.JSONObject;

public class RustTileService extends TileService {
    public static void requestSync(Context ctx) {
        try {
            requestListeningState(ctx, new ComponentName(ctx, RustTileService.class));
        } catch (Throwable ignored) {}
    }

    @Override
    public void onStartListening() {
        super.onStartListening();
        syncTile();
    }

    @Override
    public void onClick() {
        super.onClick();
        JSONObject st = RustVpnService.statusJson();
        if (st.optBoolean("running", false) || st.optBoolean("connecting", false)) {
            startService(new Intent(this, RustVpnService.class).setAction(RustVpnService.ACTION_STOP));
        } else {
            Intent prep = VpnService.prepare(this);
            if (prep != null) {
                Intent i = new Intent(this, MainActivity.class).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK);
                startActivityAndCollapse(i);
            } else {
                Intent i = new Intent(this, RustVpnService.class).setAction(RustVpnService.ACTION_START);
                if (Build.VERSION.SDK_INT >= 26) startForegroundService(i);
                else startService(i);
            }
        }
        syncTile();
    }

    private void syncTile() {
        Tile t = getQsTile();
        if (t == null) return;
        JSONObject st = RustVpnService.statusJson();
        boolean on = st.optBoolean("running", false);
        boolean conn = st.optBoolean("connecting", false);
        t.setState(on ? Tile.STATE_ACTIVE : Tile.STATE_INACTIVE);
        t.setLabel("Bypass Rust");
        if (Build.VERSION.SDK_INT >= 29) {
            t.setSubtitle(conn ? "Подключение…" : (on ? st.optString("label", "Вкл") : "Отключено"));
        }
        t.updateTile();
    }
}
