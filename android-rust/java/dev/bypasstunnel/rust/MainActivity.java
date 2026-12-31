package dev.bypasstunnel.rust;

import android.app.Activity;
import android.app.AlertDialog;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Intent;
import android.content.pm.ApplicationInfo;
import android.content.pm.PackageManager;
import android.database.Cursor;
import android.graphics.Color;
import android.net.Uri;
import android.net.VpnService;
import android.opengl.GLSurfaceView;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.os.SystemClock;
import android.provider.OpenableColumns;
import android.text.InputType;
import android.view.MotionEvent;
import android.view.Window;
import android.widget.EditText;
import android.widget.LinearLayout;
import core.Core;
import java.io.BufferedReader;
import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.io.OutputStream;
import java.net.HttpURLConnection;
import java.net.InetSocketAddress;
import java.net.Socket;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.text.SimpleDateFormat;
import java.util.ArrayList;
import java.util.Collections;
import java.util.Date;
import java.util.List;
import java.util.Locale;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.Future;
import java.util.concurrent.TimeUnit;
import javax.microedition.khronos.egl.EGLConfig;
import javax.microedition.khronos.opengles.GL10;
import org.json.JSONArray;
import org.json.JSONObject;

public class MainActivity extends Activity {
    private static final int REQ_VPN = 101;
    private static final int REQ_PICK_CONF = 102;
    private static final int REQ_NOTIF = 103;
    private static final int REQ_EXPORT_LOG = 104;
    private static final int REQ_EXPORT_BACKUP = 105;
    private static final int REQ_IMPORT_BACKUP = 106;
    private static final String APP_VER = "1.5.0";

    private GLSurfaceView glView;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService bg = Executors.newCachedThreadPool();
    private volatile String pendingLogText = "";
    private volatile String pendingBackupText = "";
    private long lastFrameNs = 0L;

    private final Runnable ticker = new Runnable() {
        @Override
        public void run() {
            RustCore.nativeSetVpnJson(RustVpnService.statusJson().toString());
            if (glView != null) glView.requestRender();
            main.postDelayed(this, 2000);
        }
    };

    private void uploadDrawableIcon(int id, int resId, int sizePx) {
        try {
            android.graphics.drawable.Drawable d = getDrawable(resId);
            if (d == null) return;
            android.graphics.Bitmap bmp = android.graphics.Bitmap.createBitmap(sizePx, sizePx, android.graphics.Bitmap.Config.ARGB_8888);
            android.graphics.Canvas c = new android.graphics.Canvas(bmp);
            d.setBounds(0, 0, sizePx, sizePx);
            d.draw(c);
            int[] px = new int[sizePx * sizePx];
            bmp.getPixels(px, 0, sizePx, 0, 0, sizePx, sizePx);
            byte[] alpha = new byte[px.length];
            for (int i = 0; i < px.length; i++) alpha[i] = (byte) ((px[i] >>> 24) & 0xFF);
            bmp.recycle();
            RustCore.nativeUploadIcon(id, sizePx, sizePx, alpha);
        } catch (Throwable ignored) {}
    }

    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        requestWindowFeature(Window.FEATURE_NO_TITLE);
        getWindow().setStatusBarColor(Color.parseColor("#121212"));
        getWindow().setNavigationBarColor(Color.parseColor("#1A1A1A"));

        RustCore.nativeInit(getFilesDir().getAbsolutePath());
        RustVpnService.ensureBaseProfiles(this);
        bg.execute(() -> {
            try { pushEvent("dpi_presets", Core.dpiPresetsJSON()); } catch (Throwable ignored) {}
        });

        if (Build.VERSION.SDK_INT >= 33) {
            try {
                if (checkSelfPermission("android.permission.POST_NOTIFICATIONS") != 0) {
                    requestPermissions(new String[]{"android.permission.POST_NOTIFICATIONS"}, REQ_NOTIF);
                }
            } catch (Throwable ignored) {}
        }

        final float density = getResources().getDisplayMetrics().density;
        glView = new GLSurfaceView(this) {
            @Override
            public boolean onTouchEvent(MotionEvent e) {
                int act = e.getActionMasked();
                int mapped = act == MotionEvent.ACTION_DOWN ? 0
                    : act == MotionEvent.ACTION_UP ? 1
                    : act == MotionEvent.ACTION_MOVE ? 2 : 3;
                final float x = e.getX();
                final float y = e.getY();
                queueEvent(() -> {
                    RustCore.nativeTouch(mapped, x, y);
                    drainActions();
                });
                requestRender();
                return true;
            }
        };
        glView.setEGLContextClientVersion(2);
        glView.setEGLConfigChooser(8, 8, 8, 8, 0, 0);
        glView.setRenderer(new GLSurfaceView.Renderer() {
            @Override
            public void onSurfaceCreated(GL10 gl, EGLConfig config) {
                lastFrameNs = System.nanoTime();
                RustCore.nativeGlCreated();
                int iconPx = Math.max(36, Math.min(84, Math.round(24f * density)));
                uploadDrawableIcon(0, dev.bypasstunnel.app.rust.R.drawable.ic_home, iconPx);
                uploadDrawableIcon(1, dev.bypasstunnel.app.rust.R.drawable.ic_auto, iconPx);
                uploadDrawableIcon(2, dev.bypasstunnel.app.rust.R.drawable.ic_pro, iconPx);
            }

            @Override
            public void onSurfaceChanged(GL10 gl, int width, int height) {
                RustCore.nativeGlResize(width, height, density);
            }

            @Override
            public void onDrawFrame(GL10 gl) {
                long now = System.nanoTime();
                float dt = lastFrameNs == 0L ? 0.016f : Math.min(0.05f, (now - lastFrameNs) / 1_000_000_000f);
                lastFrameNs = now;
                boolean cont = RustCore.nativeGlDraw(dt);
                drainActions();
                if (cont) glView.requestRender();
            }
        });
        glView.setRenderMode(GLSurfaceView.RENDERMODE_WHEN_DIRTY);
        setContentView(glView);
    }

    private void drainActions() {
        for (int i = 0; i < 8; i++) {
            String raw = RustCore.nativeTakeAction();
            if (raw == null || raw.isEmpty()) break;
            try {
                final JSONObject a = new JSONObject(raw);
                final String cmd = a.optString("cmd", "");
                handleAction(cmd, a);
            } catch (Throwable ignored) {}
        }
    }

    private void pushEvent(String kind, String payload) {
        if (glView != null) {
            glView.queueEvent(() -> {
                RustCore.nativeSetEvent(kind, payload);
                glView.requestRender();
            });
        }
    }

    private void toast(String msg) {
        try {
            pushEvent("toast", new JSONObject().put("message", msg).toString());
        } catch (Throwable ignored) {}
    }

    private void handleAction(String cmd, JSONObject a) {
        switch (cmd) {
            case "vpn_up":
                main.post(() -> {
                    Intent prep = VpnService.prepare(this);
                    if (prep != null) startActivityForResult(prep, REQ_VPN);
                    else startVpn();
                });
                break;
            case "vpn_down":
                main.post(() -> startService(new Intent(this, RustVpnService.class).setAction(RustVpnService.ACTION_STOP)));
                break;
            case "pick_conf":
                main.post(() -> {
                    Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*");
                    startActivityForResult(i, REQ_PICK_CONF);
                });
                break;
            case "open_url": {
                String url = a.optString("url", "");
                if (!url.isEmpty()) main.post(() -> {
                    try { startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(url))); }
                    catch (Throwable ignored) {}
                });
                break;
            }
            case "copy_text": {
                String text = a.optString("text", "");
                main.post(() -> {
                    ClipboardManager cm = (ClipboardManager) getSystemService(CLIPBOARD_SERVICE);
                    if (cm != null) cm.setPrimaryClip(ClipData.newPlainText("Bypass Tunnel", text));
                });
                break;
            }
            case "edit_text": {
                String key = a.optString("key", "");
                String title = a.optString("title", "Значение");
                String val = a.optString("value", "");
                boolean multi = a.optBoolean("multiline", false);
                main.post(() -> showTextDialog(key, title, val, multi));
                break;
            }
            case "profile_menu": {
                String name = a.optString("name", "");
                String content = a.optString("content", "");
                main.post(() -> showProfileDialog(name, content));
                break;
            }
            case "export_log": {
                pendingLogText = a.optString("text", "");
                String ts = new SimpleDateFormat("yyyyMMdd-HHmm", Locale.US).format(new Date());
                String fname = "bypass-tunnel-log-" + ts + ".txt";
                main.post(() -> {
                    Intent i = new Intent(Intent.ACTION_CREATE_DOCUMENT)
                        .addCategory(Intent.CATEGORY_OPENABLE)
                        .setType("text/plain")
                        .putExtra(Intent.EXTRA_TITLE, fname);
                    startActivityForResult(i, REQ_EXPORT_LOG);
                });
                break;
            }
            case "import_base_awg":
                bg.execute(() -> {
                    try (InputStream is = getAssets().open("awg-configs-base.zip")) {
                        int count = RustVpnService.importZipStream(is, true);
                        toast("Загружено профилей: " + count);
                    } catch (Throwable e) {
                        toast(String.valueOf(e.getMessage()));
                    }
                });
                break;
            case "list_apps":
                bg.execute(() -> {
                    try {
                        PackageManager pm = getPackageManager();
                        List<ApplicationInfo> apps = pm.getInstalledApplications(0);
                        List<JSONObject> list = new ArrayList<>();
                        String selfPkg = getPackageName();
                        for (ApplicationInfo ai : apps) {
                            if (ai.packageName == null || ai.packageName.equals(selfPkg)) continue;
                            boolean launchable = pm.getLaunchIntentForPackage(ai.packageName) != null;
                            boolean isUser = (ai.flags & ApplicationInfo.FLAG_SYSTEM) == 0;
                            if (!launchable && !isUser) continue;
                            String lbl;
                            try { CharSequence cs = pm.getApplicationLabel(ai); lbl = cs != null ? cs.toString() : ai.packageName; }
                            catch (Throwable ignored) { lbl = ai.packageName; }
                            list.add(new JSONObject().put("pkg", ai.packageName).put("label", lbl));
                        }
                        Collections.sort(list, (x, y) -> x.optString("label").compareToIgnoreCase(y.optString("label")));
                        JSONArray arr = new JSONArray();
                        for (JSONObject o : list) arr.put(o);
                        pushEvent("apps", arr.toString());
                    } catch (Throwable e) {
                        pushEvent("apps", "[]");
                    }
                });
                break;
            case "ping_profiles":
                bg.execute(() -> {
                    try {
                        JSONObject resp = new JSONObject(RustCore.nativeHandleCmd("list_profiles", "{}"));
                        JSONArray profs = resp.optBoolean("ok", false)
                            ? resp.optJSONObject("data").optJSONArray("profiles")
                            : new JSONArray();
                        JSONObject pings = new JSONObject();
                        List<Future<Void>> futs = new ArrayList<>();
                        for (int i = 0; i < profs.length(); i++) {
                            JSONObject p = profs.getJSONObject(i);
                            final String pname = p.optString("name", "");
                            final String ep = p.optString("endpoint", "");
                            futs.add(bg.submit(() -> {
                                long ms = measureEndpointMs(ep);
                                synchronized (pings) {
                                    try { pings.put(pname, ms); } catch (Throwable ignored) {}
                                }
                                return null;
                            }));
                        }
                        for (Future<Void> f : futs) {
                            try { f.get(3500, TimeUnit.MILLISECONDS); } catch (Throwable ignored) {}
                        }
                        pushEvent("pings", pings.toString());
                    } catch (Throwable e) {
                        toast(String.valueOf(e.getMessage()));
                    }
                });
                break;
            case "generate_warp":
                bg.execute(() -> {
                    try {
                        String raw = Core.generateWarpConfigJSON(
                            a.optString("type", "awg2"),
                            a.optString("dns", "1111"),
                            a.optBoolean("ipv6", false),
                            null
                        );
                        JSONObject w = new JSONObject(raw);
                        String name = w.optString("name", "warp.conf");
                        String conf = w.optString("config", w.optString("conf", ""));
                        RustCore.nativeSaveProfile(name, conf);
                        pushEvent("warp", new JSONObject().put("name", name).toString());
                    } catch (Throwable e) {
                        try { pushEvent("warp", new JSONObject().put("error", String.valueOf(e.getMessage())).toString()); }
                        catch (Throwable ignored) {}
                    }
                });
                break;
            case "probe":
                bg.execute(() -> {
                    try {
                        pushEvent("probe", Core.probeServicesJSON("", 4000, null));
                    } catch (Throwable e) {
                        try { pushEvent("probe", new JSONObject().put("error", String.valueOf(e.getMessage())).toString()); }
                        catch (Throwable ignored) {}
                    }
                });
                break;
            case "ai_best_dns":
                bg.execute(() -> {
                    try {
                        JSONObject s = new JSONObject(RustCore.nativeGetSettingsJson());
                        pushEvent("ai_best", Core.selectBestAIDNSJSON(s.optString("ai_dns_provider", ""), null));
                    } catch (Throwable e) { toast(String.valueOf(e.getMessage())); }
                });
                break;
            case "probe_ai_hosts":
                bg.execute(() -> {
                    try {
                        JSONObject s = new JSONObject(RustCore.nativeGetSettingsJson());
                        pushEvent("ai_probe", Core.probeAIHostsJSON(s.optString("ai_dns_provider", ""), 4000, null));
                    } catch (Throwable e) { toast(String.valueOf(e.getMessage())); }
                });
                break;
            case "ai_clear_cache":
                bg.execute(() -> { Core.clearAIDNSCache(); toast("Кэш очищен"); });
                break;
            case "dpi_autoselect":
                bg.execute(() -> {
                    try {
                        JSONObject s = new JSONObject(RustCore.nativeGetSettingsJson());
                        pushEvent("dpi_auto", Core.autoSelectDPIJSON(s.optString("dpi_yt_domains", ""), s.optString("dpi_dc_domains", ""), 45000, null));
                    } catch (Throwable e) { toast(String.valueOf(e.getMessage())); }
                });
                break;
            case "dpi_auto_service": {
                final String svc = a.optString("service", "youtube");
                bg.execute(() -> {
                    try {
                        JSONObject s = new JSONObject(RustCore.nativeGetSettingsJson());
                        String doms = "discord".equals(svc) ? s.optString("dpi_dc_domains", "") : s.optString("dpi_yt_domains", "");
                        pushEvent("dpi_auto", Core.autoSelectDPIForServiceJSON(svc, doms, getCacheDir().getAbsolutePath(), null));
                    } catch (Throwable e) { toast(String.valueOf(e.getMessage())); }
                });
                break;
            }
            case "awg_trace":
                bg.execute(() -> {
                    try {
                        pushEvent("awg_trace", Core.probeAWGTraceJSON(5000));
                    } catch (Throwable e) {
                        try { pushEvent("awg_trace", new JSONObject().put("ok", false).put("error", String.valueOf(e.getMessage())).toString()); }
                        catch (Throwable ignored) {}
                    }
                });
                break;
            case "speedtest":
                bg.execute(() -> {
                    try {
                        JSONObject s = new JSONObject(RustCore.nativeGetSettingsJson());
                        String sel = s.optString("selected_profile", "");
                        String conf = sel.isEmpty() ? "" : RustCore.nativeGetProfileConf(sel);
                        if (conf == null || conf.isEmpty()) throw new RuntimeException("Выберите профиль AWG");
                        JSONObject meta = new JSONObject(Core.parseAwgConfigJSON(sel, conf));
                        String ep = meta.optString("endpoint", "");
                        try { ep = Core.resolveEndpoint(ep); } catch (Throwable ignored) {}
                        double mbps = Core.speedTestAWG(sel, conf, ep, null);
                        pushEvent("speedtest", new JSONObject().put("mbps", mbps).toString());
                    } catch (Throwable e) {
                        try { pushEvent("speedtest", new JSONObject().put("error", String.valueOf(e.getMessage())).toString()); }
                        catch (Throwable ignored) {}
                    }
                });
                break;
            case "export_backup":
                bg.execute(() -> {
                    try {
                        JSONObject r = new JSONObject(RustCore.nativeHandleCmd("export_backup_json", "{}"));
                        pendingBackupText = r.optJSONObject("data").toString(2);
                        String ts = new SimpleDateFormat("yyyyMMdd-HHmm", Locale.US).format(new Date());
                        main.post(() -> {
                            Intent i = new Intent(Intent.ACTION_CREATE_DOCUMENT)
                                .addCategory(Intent.CATEGORY_OPENABLE)
                                .setType("application/json")
                                .putExtra(Intent.EXTRA_TITLE, "bypass-tunnel-backup-" + ts + ".json");
                            startActivityForResult(i, REQ_EXPORT_BACKUP);
                        });
                    } catch (Throwable e) { toast(String.valueOf(e.getMessage())); }
                });
                break;
            case "import_backup":
                main.post(() -> {
                    Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT)
                        .addCategory(Intent.CATEGORY_OPENABLE)
                        .setType("*/*");
                    startActivityForResult(i, REQ_IMPORT_BACKUP);
                });
                break;
            case "flow_log":
                bg.execute(() -> {
                    try {
                        String raw = Core.getFlowLogJSON();
                        pushEvent("log", raw == null || raw.isEmpty() ? "[]" : raw);
                    } catch (Throwable ignored) { pushEvent("log", "[]"); }
                });
                break;
            case "clear_flow_log":
                bg.execute(() -> {
                    Core.clearFlowLog();
                    pushEvent("log", "[]");
                    toast("Лог очищен");
                });
                break;
            case "check_update":
                bg.execute(() -> {
                    try {
                        URL url = new URL("https://api.github.com/repos/Korsany/bypass-tunnel/releases/latest");
                        HttpURLConnection c = (HttpURLConnection) url.openConnection();
                        c.setRequestProperty("Accept", "application/vnd.github+json");
                        c.setConnectTimeout(6000);
                        c.setReadTimeout(6000);
                        BufferedReader br = new BufferedReader(new InputStreamReader(c.getInputStream()));
                        StringBuilder sb = new StringBuilder();
                        String line;
                        while ((line = br.readLine()) != null) sb.append(line);
                        br.close();
                        JSONObject rel = new JSONObject(sb.toString());
                        String tag = rel.optString("tag_name", "").replaceFirst("^v", "");
                        boolean avail = !tag.isEmpty() && compareVer(tag, APP_VER) > 0;
                        String assetUrl = "";
                        JSONArray assets = rel.optJSONArray("assets");
                        if (assets != null) {
                            for (int i = 0; i < assets.length(); i++) {
                                JSONObject as = assets.getJSONObject(i);
                                String an = as.optString("name", "").toLowerCase(Locale.ROOT);
                                if (an.contains("rust") && an.endsWith(".apk")) {
                                    assetUrl = as.optString("browser_download_url", "");
                                    break;
                                }
                            }
                        }
                        pushEvent("update", new JSONObject()
                            .put("available", avail)
                            .put("latest", tag)
                            .put("url", rel.optString("html_url", ""))
                            .put("asset_url", assetUrl)
                            .toString());
                    } catch (Throwable e) {
                        try { pushEvent("update", new JSONObject().put("error", String.valueOf(e.getMessage())).toString()); }
                        catch (Throwable ignored) {}
                    }
                });
                break;
            case "download_update": {
                final String dlUrl = a.optString("url", "");
                if (dlUrl.isEmpty()) break;
                bg.execute(() -> {
                    try {
                        toast("Скачивание обновления…");
                        java.io.File dir = new java.io.File(getCacheDir(), "updates");
                        dir.mkdirs();
                        java.io.File out = new java.io.File(dir, "update.apk");
                        HttpURLConnection c = (HttpURLConnection) new URL(dlUrl).openConnection();
                        c.setInstanceFollowRedirects(true);
                        c.setConnectTimeout(10000);
                        c.setReadTimeout(30000);
                        try (InputStream is = c.getInputStream();
                             java.io.FileOutputStream fos = new java.io.FileOutputStream(out)) {
                            byte[] buf = new byte[16384];
                            int n;
                            while ((n = is.read(buf)) > 0) fos.write(buf, 0, n);
                        }
                        Uri uri = RustFileProvider.uriForUpdate("update.apk");
                        main.post(() -> {
                            try {
                                Intent i = new Intent(Intent.ACTION_VIEW)
                                    .setDataAndType(uri, "application/vnd.android.package-archive")
                                    .addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION | Intent.FLAG_ACTIVITY_NEW_TASK);
                                startActivity(i);
                            } catch (Throwable e) {
                                toast("Ошибка установки: " + e.getMessage());
                            }
                        });
                    } catch (Throwable e) {
                        toast("Ошибка загрузки: " + e.getMessage());
                    }
                });
                break;
            }
            case "pin_widget": {
                final String kind = a.optString("kind", "toggle");
                main.post(() -> {
                    RustWidgets.requestPin(this, kind);
                    toast("Запрос на добавление виджета отправлен");
                });
                break;
            }
            case "dpi_tester": {
                final String svc = a.optString("service", "youtube");
                bg.execute(() -> {
                    try {
                        JSONObject s = new JSONObject(RustCore.nativeGetSettingsJson());
                        String doms = "discord".equals(svc) ? s.optString("dpi_dc_domains", "") : s.optString("dpi_yt_domains", "");
                        String rawCands = Core.dpiCandidateStrategiesJSON(svc);
                        JSONArray arr = new JSONArray(rawCands);
                        int total = arr.length();
                        String bestCmd = "";
                        int bestPct = -1;
                        StringBuilder log = new StringBuilder();
                        for (int i = 0; i < total; i++) {
                            Object item = arr.get(i);
                            String strat = item instanceof JSONObject
                                ? ((JSONObject) item).optString("args", ((JSONObject) item).optString("strategy", item.toString()))
                                : String.valueOf(item);
                            String resRaw = Core.verifyDPIStrategyJSON(svc, doms, strat, getCacheDir().getAbsolutePath(), null);
                            JSONObject res = new JSONObject(resRaw);
                            int ok = res.optInt("ok_count", res.optBoolean("ok", false) ? 1 : 0);
                            int tot = Math.max(1, res.optInt("total", 1));
                            int pct = (ok * 100) / tot;
                            if (pct > bestPct || (pct == bestPct && bestCmd.isEmpty() && pct > 0)) {
                                bestPct = pct;
                                bestCmd = strat;
                            }
                            log.append(pct).append("%  ").append(strat).append('\n');
                            pushEvent("dpi_tester", new JSONObject()
                                .put("done", i + 1)
                                .put("total", total)
                                .put("best_cmd", bestPct > 0 ? bestCmd : "")
                                .put("best_pct", Math.max(0, bestPct))
                                .put("log", log.toString())
                                .toString());
                            if (pct == 100) break;
                        }
                        if (!bestCmd.isEmpty() && bestPct > 0) {
                            RustVpnService.saveDpiCache(this, bestCmd);
                        }
                    } catch (Throwable e) {
                        toast("DPI Tester: " + e.getMessage());
                    }
                });
                break;
            }
            case "dpi_save_cache": {
                final String cmdStr = a.optString("cmd", "");
                if (!cmdStr.isEmpty()) {
                    RustVpnService.saveDpiCache(this, cmdStr);
                    toast("Стратегия сохранена в кэш сети");
                }
                break;
            }
            case "feedback":
                main.post(this::showFeedbackDialog);
                break;
        }
    }

    private void showFeedbackDialog() {
        EditText et = new EditText(this);
        et.setHint("Опиши проблему или идею…");
        et.setTextColor(Color.parseColor("#F2F2F2"));
        et.setHintTextColor(Color.parseColor("#777777"));
        et.setBackgroundColor(Color.parseColor("#272727"));
        int pad = (int) (14 * getResources().getDisplayMetrics().density);
        et.setPadding(pad, pad, pad, pad);
        et.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE);
        et.setMinLines(4);
        et.setMaxLines(8);
        new AlertDialog.Builder(this, android.R.style.Theme_DeviceDefault_Dialog_Alert)
            .setTitle("Отзыв (Rust Beta)")
            .setView(et)
            .setPositiveButton("Отправить", (d, w) -> {
                String txt = et.getText().toString().trim();
                if (txt.isEmpty()) return;
                String body = txt + "\n\n---\nApp: Bypass Tunnel " + APP_VER + "-rust\nAndroid: " + Build.VERSION.RELEASE + " (" + Build.MODEL + ")";
                String url = "https://github.com/Korsany/bypass-tunnel/issues/new?title="
                    + Uri.encode("Rust Beta Feedback") + "&body=" + Uri.encode(body);
                try { startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(url))); }
                catch (Throwable ignored) { toast("Не удалось открыть браузер"); }
            })
            .setNegativeButton("Отмена", null)
            .show();
    }

    private void showTextDialog(String key, String title, String value, boolean multi) {
        EditText et = new EditText(this);
        et.setText(value);
        et.setTextColor(Color.parseColor("#F2F2F2"));
        et.setHintTextColor(Color.parseColor("#777777"));
        et.setBackgroundColor(Color.parseColor("#272727"));
        int pad = (int) (14 * getResources().getDisplayMetrics().density);
        et.setPadding(pad, pad, pad, pad);
        if (multi) {
            et.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE);
            et.setMinLines(4);
            et.setMaxLines(8);
        } else {
            et.setInputType(InputType.TYPE_CLASS_TEXT);
            et.setSingleLine(true);
        }
        new AlertDialog.Builder(this, android.R.style.Theme_DeviceDefault_Dialog_Alert)
            .setTitle(title)
            .setView(et)
            .setPositiveButton("Сохранить", (d, w) -> {
                try {
                    pushEvent("field", new JSONObject()
                        .put("key", key)
                        .put("value", et.getText().toString())
                        .toString());
                } catch (Throwable ignored) {}
            })
            .setNegativeButton("Отмена", null)
            .show();
    }

    private void showProfileDialog(String name, String content) {
        LinearLayout box = new LinearLayout(this);
        box.setOrientation(LinearLayout.VERTICAL);
        int pad = (int) (14 * getResources().getDisplayMetrics().density);
        box.setPadding(pad, pad / 2, pad, pad / 2);
        EditText en = new EditText(this);
        en.setText(name);
        en.setSingleLine(true);
        EditText ec = new EditText(this);
        ec.setText(content);
        ec.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE);
        ec.setMinLines(6);
        ec.setMaxLines(10);
        box.addView(en);
        box.addView(ec);
        new AlertDialog.Builder(this, android.R.style.Theme_DeviceDefault_Dialog_Alert)
            .setTitle(name)
            .setView(box)
            .setPositiveButton("Сохранить", (d, w) -> {
                RustCore.nativeSaveProfile(en.getText().toString(), ec.getText().toString());
                toast("Профиль сохранён");
                if (glView != null) glView.requestRender();
            })
            .setNeutralButton("Удалить", (d, w) -> {
                try {
                    RustCore.nativeHandleCmd("delete_profile", new JSONObject().put("name", name).toString());
                    toast("Профиль удалён");
                    if (glView != null) glView.requestRender();
                } catch (Throwable ignored) {}
            })
            .setNegativeButton("Закрыть", null)
            .show();
    }

    private void startVpn() {
        Intent i = new Intent(this, RustVpnService.class).setAction(RustVpnService.ACTION_START);
        if (Build.VERSION.SDK_INT >= 26) startForegroundService(i);
        else startService(i);
        RustCore.nativeSetVpnJson(RustVpnService.statusJson().toString());
        if (glView != null) glView.requestRender();
    }

    @Override
    public void onBackPressed() {
        if (glView != null) {
            glView.queueEvent(() -> {
                boolean handled = RustCore.nativeOnBack();
                glView.requestRender();
                if (!handled) main.post(MainActivity.super::onBackPressed);
            });
        } else {
            super.onBackPressed();
        }
    }

    private void pushVpnNow() {
        final String js = RustVpnService.statusJson().toString();
        if (glView != null) {
            glView.queueEvent(() -> {
                RustCore.nativeSetVpnJson(js);
                glView.requestRender();
            });
        }
    }

    @Override
    protected void onResume() {
        super.onResume();
        if (glView != null) glView.onResume();
        RustVpnService.setOnStateChanged(this::pushVpnNow);
        pushVpnNow();
        main.post(ticker);
    }

    @Override
    protected void onPause() {
        RustVpnService.setOnStateChanged(null);
        main.removeCallbacks(ticker);
        if (glView != null) glView.onPause();
        super.onPause();
    }

    @Override
    protected void onDestroy() {
        bg.shutdownNow();
        super.onDestroy();
    }

    @Override
    protected void onActivityResult(int req, int res, Intent data) {
        super.onActivityResult(req, res, data);
        if (req == REQ_VPN) {
            if (res == RESULT_OK) startVpn();
            else pushVpnNow();
        } else if (req == REQ_PICK_CONF && res == RESULT_OK && data != null && data.getData() != null) {
            Uri uri = data.getData();
            bg.execute(() -> {
                try {
                    String name = queryDisplayName(uri);
                    byte[] raw = readUriBytes(uri);
                    boolean isZip = name.toLowerCase(Locale.ROOT).endsWith(".zip")
                        || (raw.length >= 2 && raw[0] == 'P' && raw[1] == 'K');
                    if (isZip) {
                        int count = RustVpnService.importZipStream(new ByteArrayInputStream(raw), false);
                        toast(count > 0 ? "Импортировано профилей: " + count : "В архиве нет валидных .conf");
                    } else {
                        String content = new String(raw, StandardCharsets.UTF_8);
                        String out = RustCore.nativeSaveProfile(name.endsWith(".conf") ? name : name + ".conf", content);
                        toast(out != null && !out.isEmpty() ? "Профиль импортирован" : "Некорректный .conf");
                    }
                    if (glView != null) glView.requestRender();
                } catch (Throwable e) {
                    toast(String.valueOf(e.getMessage()));
                }
            });
        } else if (req == REQ_EXPORT_LOG && res == RESULT_OK && data != null && data.getData() != null) {
            final Uri uri = data.getData();
            final String text = pendingLogText;
            bg.execute(() -> {
                try (OutputStream os = getContentResolver().openOutputStream(uri)) {
                    if (os != null) os.write(text.getBytes(StandardCharsets.UTF_8));
                    toast("Лог сохранён");
                } catch (Throwable e) {
                    toast(String.valueOf(e.getMessage()));
                }
            });
        } else if (req == REQ_EXPORT_BACKUP && res == RESULT_OK && data != null && data.getData() != null) {
            final Uri uri = data.getData();
            final String text = pendingBackupText;
            bg.execute(() -> {
                try (OutputStream os = getContentResolver().openOutputStream(uri)) {
                    if (os != null) os.write(text.getBytes(StandardCharsets.UTF_8));
                    toast("Бэкап сохранён");
                } catch (Throwable e) {
                    toast(String.valueOf(e.getMessage()));
                }
            });
        } else if (req == REQ_IMPORT_BACKUP && res == RESULT_OK && data != null && data.getData() != null) {
            final Uri uri = data.getData();
            bg.execute(() -> {
                try {
                    String json = new String(readUriBytes(uri), StandardCharsets.UTF_8);
                    JSONObject r = new JSONObject(RustCore.nativeHandleCmd("import_backup_json", json));
                    if (r.optBoolean("ok", false)) {
                        int n = r.optJSONObject("data").optInt("profiles", 0);
                        toast("Бэкап загружен (профилей: " + n + ")");
                        if (glView != null) glView.requestRender();
                    } else {
                        toast(r.optString("error", "Ошибка бэкапа"));
                    }
                } catch (Throwable e) {
                    toast(String.valueOf(e.getMessage()));
                }
            });
        }
    }

    private String queryDisplayName(Uri uri) {
        try (Cursor c = getContentResolver().query(uri, null, null, null, null)) {
            if (c != null && c.moveToFirst()) {
                int idx = c.getColumnIndex(OpenableColumns.DISPLAY_NAME);
                if (idx >= 0) {
                    String n = c.getString(idx);
                    if (n != null && !n.trim().isEmpty()) return n.trim();
                }
            }
        } catch (Throwable ignored) {}
        String seg = uri.getLastPathSegment();
        if (seg == null || seg.isEmpty()) return "imported.conf";
        int slash = Math.max(seg.lastIndexOf('/'), seg.lastIndexOf(':'));
        return slash >= 0 ? seg.substring(slash + 1) : seg;
    }

    private byte[] readUriBytes(Uri uri) throws Exception {
        try (InputStream is = getContentResolver().openInputStream(uri);
             ByteArrayOutputStream os = new ByteArrayOutputStream()) {
            byte[] buf = new byte[4096];
            int n;
            while ((n = is.read(buf)) > 0) os.write(buf, 0, n);
            return os.toByteArray();
        }
    }

    private static int compareVer(String a, String b) {
        String[] pa = a.split("\\.");
        String[] pb = b.split("\\.");
        int len = Math.max(pa.length, pb.length);
        for (int i = 0; i < len; i++) {
            int va = i < pa.length ? parseInt(pa[i]) : 0;
            int vb = i < pb.length ? parseInt(pb[i]) : 0;
            if (va != vb) return Integer.compare(va, vb);
        }
        return 0;
    }

    private static int parseInt(String s) {
        try { return Integer.parseInt(s.replaceAll("[^0-9]", "")); }
        catch (Throwable ignored) { return 0; }
    }

    private static long measureEndpointMs(String endpoint) {
        if (endpoint == null || endpoint.isEmpty()) return -1;
        String host = endpoint.trim();
        if (host.startsWith("[")) {
            int br = host.indexOf(']');
            if (br > 0) host = host.substring(1, br);
        } else {
            int colon = host.lastIndexOf(':');
            if (colon > 0) host = host.substring(0, colon);
        }
        try {
            Process p = new ProcessBuilder("/system/bin/ping", "-c", "1", "-W", "1", host).redirectErrorStream(true).start();
            BufferedReader br = new BufferedReader(new InputStreamReader(p.getInputStream()));
            StringBuilder out = new StringBuilder();
            String line;
            while ((line = br.readLine()) != null) out.append(line).append('\n');
            if (!p.waitFor(1500, TimeUnit.MILLISECONDS)) {
                p.destroyForcibly();
                return -1;
            }
            if (p.exitValue() != 0) return -1;
            String s = out.toString();
            int idx = s.indexOf("time=");
            if (idx < 0) return -1;
            String rest = s.substring(idx + 5).trim();
            int sp = rest.indexOf(' ');
            if (sp > 0) rest = rest.substring(0, sp);
            return Math.max(1L, Math.round(Double.parseDouble(rest)));
        } catch (Throwable ignored) {
            return -1;
        }
    }
}
