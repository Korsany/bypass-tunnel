package dev.bypasstunnel.rust;

import android.app.Activity;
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
import android.widget.TextView;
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
    private static final String APP_VER = "1.5.1";

    private GLSurfaceView glView;
    private android.widget.FrameLayout rootLayout;
    private EditText inlineEdit;
    private String activeInlineKey = "";
    private boolean inlineUpdating = false;
    private final List<String> cachedAppPkgs = Collections.synchronizedList(new ArrayList<>());
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService bg = Executors.newCachedThreadPool();
    private volatile String pendingLogText = "";
    private volatile String pendingBackupText = "";
    private final java.util.concurrent.atomic.AtomicInteger dpiAutoGen = new java.util.concurrent.atomic.AtomicInteger(0);
    private final java.util.concurrent.atomic.AtomicInteger dpiGenGen = new java.util.concurrent.atomic.AtomicInteger(0);
    private long lastFrameNs = 0L;

    private final Runnable ticker = new Runnable() {
        @Override
        public void run() {
            RustCore.nativeSetVpnJson(RustVpnService.statusJson().toString());
            if (glView != null) glView.requestRender();
            main.postDelayed(this, 2000);
        }
    };

    private final java.util.Set<String> uploadedAppIcons = java.util.Collections.synchronizedSet(new java.util.HashSet<>());

    private static byte[] renderAppIconRgba(android.graphics.drawable.Drawable d, int sizePx) {
        android.graphics.Bitmap bmp = android.graphics.Bitmap.createBitmap(sizePx, sizePx, android.graphics.Bitmap.Config.ARGB_8888);
        android.graphics.Canvas c = new android.graphics.Canvas(bmp);
        android.graphics.Path clip = new android.graphics.Path();
        float rad = sizePx * 0.22f;
        clip.addRoundRect(0f, 0f, sizePx, sizePx, rad, rad, android.graphics.Path.Direction.CW);
        c.clipPath(clip);
        d.setBounds(0, 0, sizePx, sizePx);
        d.draw(c);
        int[] px = new int[sizePx * sizePx];
        bmp.getPixels(px, 0, sizePx, 0, 0, sizePx, sizePx);
        bmp.recycle();
        byte[] rgba = new byte[px.length * 4];
        for (int i = 0; i < px.length; i++) {
            int argb = px[i];
            int o = i * 4;
            rgba[o] = (byte) ((argb >>> 16) & 0xFF);
            rgba[o + 1] = (byte) ((argb >>> 8) & 0xFF);
            rgba[o + 2] = (byte) (argb & 0xFF);
            rgba[o + 3] = (byte) ((argb >>> 24) & 0xFF);
        }
        return rgba;
    }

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
        getWindow().setSoftInputMode(android.view.WindowManager.LayoutParams.SOFT_INPUT_ADJUST_NOTHING);

        ProfileMigration.run(this);
        RustCore.nativeInit(getFilesDir().getAbsolutePath());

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
                uploadedAppIcons.clear();
                RustCore.nativeGlCreated();
                int iconPx = Math.max(36, Math.min(84, Math.round(24f * density)));
                uploadDrawableIcon(0, dev.bypasstunnel.app.rust.R.drawable.ic_home, iconPx);
                uploadDrawableIcon(1, dev.bypasstunnel.app.rust.R.drawable.ic_auto, iconPx);
                uploadDrawableIcon(2, dev.bypasstunnel.app.rust.R.drawable.ic_pro, iconPx);
                reuploadCachedAppIcons();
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

        rootLayout = new android.widget.FrameLayout(this);
        rootLayout.addView(glView, new android.widget.FrameLayout.LayoutParams(
            android.view.ViewGroup.LayoutParams.MATCH_PARENT,
            android.view.ViewGroup.LayoutParams.MATCH_PARENT));

        inlineEdit = new EditText(this);
        inlineEdit.setVisibility(android.view.View.GONE);
        inlineEdit.setTextColor(Color.parseColor("#F5F5F5"));
        inlineEdit.setHintTextColor(Color.parseColor("#7E7E7E"));
        inlineEdit.setBackground(roundedBg("#1E1E1E", 11f, "#5A5A5A", 1f));
        inlineEdit.setIncludeFontPadding(false);
        inlineEdit.addTextChangedListener(new android.text.TextWatcher() {
            @Override public void beforeTextChanged(CharSequence s, int start, int count, int after) {}
            @Override public void onTextChanged(CharSequence s, int start, int before, int count) {}
            @Override public void afterTextChanged(android.text.Editable s) {
                if (inlineUpdating || activeInlineKey.isEmpty()) return;
                try {
                    pushEvent("field_live", new JSONObject()
                        .put("key", activeInlineKey)
                        .put("value", s.toString())
                        .toString());
                } catch (Throwable ignored) {}
            }
        });
        inlineEdit.setOnEditorActionListener((v, actionId, event) -> {
            if (actionId == android.view.inputmethod.EditorInfo.IME_ACTION_DONE
                || actionId == android.view.inputmethod.EditorInfo.IME_ACTION_SEARCH) {
                closeInlineEdit(true);
                return true;
            }
            return false;
        });
        rootLayout.addView(inlineEdit, new android.widget.FrameLayout.LayoutParams(
            android.view.ViewGroup.LayoutParams.WRAP_CONTENT,
            android.view.ViewGroup.LayoutParams.WRAP_CONTENT));

        setContentView(rootLayout);
        bg.execute(() -> {
            try { pushEvent("dpi_presets", Core.dpiPresetsJSON()); } catch (Throwable ignored) {}
        });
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
            case "inline_edit": {
                String key = a.optString("key", "");
                String hint = a.optString("title", "Введите значение…");
                String val = a.optString("value", "");
                boolean multi = a.optBoolean("multiline", false);
                float x = (float) a.optDouble("x", 16.0);
                float y = (float) a.optDouble("y", 100.0);
                float w = (float) a.optDouble("w", 280.0);
                float h = (float) a.optDouble("h", 38.0);
                main.post(() -> showInlineEdit(key, val, hint, multi, x, y, w, h));
                break;
            }
            case "close_inline_edit":
                main.post(() -> closeInlineEdit(false));
                break;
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
                    toast("Встроенных профилей: " + RustVpnService.ensureBaseProfiles(this));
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
                        final int iconSz = 48;
                        final List<String> pkgs = new ArrayList<>(list.size());
                        cachedAppPkgs.clear();
                        for (JSONObject o : list) {
                            String p = o.optString("pkg", "");
                            if (!p.isEmpty()) {
                                cachedAppPkgs.add(p);
                                if (uploadedAppIcons.add(p)) pkgs.add(p);
                            }
                        }
                        if (!pkgs.isEmpty() && glView != null) {
                            final List<Object[]> batch = new ArrayList<>(12);
                            for (int i = 0; i < pkgs.size(); i++) {
                                String pkg = pkgs.get(i);
                                try {
                                    android.graphics.drawable.Drawable d = pm.getApplicationIcon(pkg);
                                    if (d != null) batch.add(new Object[]{pkg, renderAppIconRgba(d, iconSz)});
                                } catch (Throwable ignored) {}
                                if (batch.size() >= 12 || i == pkgs.size() - 1) {
                                    if (!batch.isEmpty()) {
                                        final List<Object[]> send = new ArrayList<>(batch);
                                        batch.clear();
                                        glView.queueEvent(() -> {
                                            for (Object[] it : send) {
                                                RustCore.nativeUploadAppIcon((String) it[0], iconSz, iconSz, (byte[]) it[1]);
                                            }
                                            glView.requestRender();
                                        });
                                    }
                                }
                            }
                        }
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
            case "dpi_auto_stop":
                dpiAutoGen.incrementAndGet();
                break;
            case "dpi_auto_run": {
                final int myGen = dpiAutoGen.incrementAndGet();
                dpiGenGen.incrementAndGet(); // cancel any running generator
                final JSONArray cands = a.optJSONArray("candidates");
                final JSONArray targets = a.optJSONArray("targets");
                final long timeoutMs = Math.max(1500L, Math.min(15000L, a.optLong("timeout_ms", 5000L)));
                if (cands == null || cands.length() == 0 || targets == null || targets.length() == 0) {
                    toast("Нет стратегий или доменов для проверки");
                    break;
                }
                if (Core.isRunning()) {
                    toast("Выключи VPN перед подбором стратегий");
                    try {
                        pushEvent("dpi_auto", new JSONObject()
                            .put("running", false)
                            .put("done", 0)
                            .put("total", 0)
                            .put("log", "Сначала выключи VPN, чтобы трафик проверки шёл напрямую.")
                            .toString());
                    } catch (Throwable ignored) {}
                    break;
                }
                bg.execute(() -> {
                    try {
                        JSONObject s = new JSONObject(RustCore.nativeGetSettingsJson());
                        String listenAddr = s.optString("dpi_addr", "127.0.0.1:1080");
                        if (listenAddr.trim().isEmpty()) listenAddr = "127.0.0.1:1080";
                        String targetsJson = targets.toString();
                        String cacheDir = getCacheDir().getAbsolutePath();
                        int total = cands.length();
                        String bestId = "";
                        String bestName = "";
                        int bestPct = -1;
                        long bestMs = Long.MAX_VALUE;
                        StringBuilder log = new StringBuilder();
                        boolean cancelled = false;
                        for (int i = 0; i < total; i++) {
                            if (dpiAutoGen.get() != myGen) { cancelled = true; break; }
                            JSONObject c = cands.getJSONObject(i);
                            String cid = c.optString("id", "");
                            String cname = c.optString("name", cid);
                            String arg = c.optString("preset_or_args", cid);
                            String rawRes = Core.verifyDPITargetsJSON(arg, targetsJson, listenAddr, cacheDir, timeoutMs, null);
                            if (dpiAutoGen.get() != myGen) { cancelled = true; break; }
                            JSONObject res = new JSONObject(rawRes);
                            int passed = res.optInt("passed", 0);
                            int tot = Math.max(1, res.optInt("total", 1));
                            int pct = (passed * 100) / tot;
                            long lat = res.optLong("latency_ms", 0L);
                            if (pct > bestPct || (pct == bestPct && pct > 0 && lat < bestMs)) {
                                bestPct = pct;
                                bestMs = lat;
                                bestId = cid;
                                bestName = cname;
                            }
                            log.append(pct).append("%  ").append(cname).append(" (").append(passed).append('/').append(tot).append(")\n");
                            pushEvent("dpi_auto", new JSONObject()
                                .put("running", true)
                                .put("done", i + 1)
                                .put("total", total)
                                .put("best_id", bestPct > 0 ? bestId : "")
                                .put("best_name", bestPct > 0 ? bestName : "")
                                .put("best_pct", Math.max(0, bestPct))
                                .put("log", log.toString())
                                .toString());
                            if (pct == 100) {
                                pushEvent("dpi_auto", new JSONObject()
                                    .put("running", false)
                                    .put("done", i + 1)
                                    .put("total", total)
                                    .put("best_id", bestId)
                                    .put("best_name", bestName)
                                    .put("best_pct", 100)
                                    .put("log", log.toString())
                                    .toString());
                                if (!Core.isRunning() && !Core.isDoHRunning()) Core.stop();
                                return;
                            }
                        }
                        if (!cancelled) {
                            pushEvent("dpi_auto", new JSONObject()
                                .put("running", false)
                                .put("done", total)
                                .put("total", total)
                                .put("best_id", bestPct > 0 ? bestId : "")
                                .put("best_name", bestPct > 0 ? bestName : "")
                                .put("best_pct", Math.max(0, bestPct))
                                .put("log", log.toString())
                                .toString());
                        }
                        if (!Core.isRunning() && !Core.isDoHRunning()) Core.stop();
                    } catch (Throwable e) {
                        toast("Автоподбор: " + e.getMessage());
                        try {
                            pushEvent("dpi_auto", new JSONObject()
                                .put("running", false)
                                .put("done", 0)
                                .put("total", 0)
                                .put("log", "Ошибка: " + e.getMessage())
                                .toString());
                        } catch (Throwable ignored) {}
                    }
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
                main.post(() -> RustWidgets.requestPin(this, kind));
                break;
            }
            case "customize_widgets":
                main.post(() -> RustWidgets.showCustomizeDialog(this));
                break;
            case "traffic_details":
                bg.execute(() -> {
                    try {
                        String raw = Core.trafficJSON();
                        JSONArray arr = (raw != null && raw.trim().startsWith("[")) ? new JSONArray(raw) : new JSONArray();
                        if (arr.length() == 0) {
                            pushEvent("traffic", new JSONObject().put("text", "Пока пусто. Включи туннель и попользуйся сетью.").toString());
                            return;
                        }
                        long direct = 0L, dpi = 0L, awg = 0L;
                        StringBuilder sb = new StringBuilder();
                        PackageManager pm = getPackageManager();
                        for (int i = 0; i < arr.length(); i++) {
                            JSONObject it = arr.getJSONObject(i);
                            String rt = it.optString("route", "");
                            long tot = it.optLong("up", 0L) + it.optLong("down", 0L);
                            if ("direct".equals(rt)) direct += tot;
                            else if ("dpi".equals(rt)) dpi += tot;
                            else if ("awg".equals(rt)) awg += tot;
                        }
                        sb.append("Напрямую: ").append(fmtBytes(direct))
                          .append(" · ciadpi: ").append(fmtBytes(dpi))
                          .append(" · AWG: ").append(fmtBytes(awg)).append('\n');
                        int lim = Math.min(arr.length(), 15);
                        for (int i = 0; i < lim; i++) {
                            JSONObject it = arr.getJSONObject(i);
                            String pkg = it.optString("app", "");
                            String name = pkg.isEmpty() ? "Система" : pkg;
                            if (!pkg.isEmpty()) {
                                try {
                                    CharSequence cs = pm.getApplicationLabel(pm.getApplicationInfo(pkg, 0));
                                    if (cs != null) name = cs.toString();
                                } catch (Throwable ignored) {}
                            }
                            String rt = it.optString("route", "");
                            String rtLbl = "direct".equals(rt) ? "Прямо" : "dpi".equals(rt) ? "DPI" : "awg".equals(rt) ? "AWG" : rt;
                            sb.append(name).append(" [").append(rtLbl).append("] ↑")
                              .append(fmtBytes(it.optLong("up", 0L))).append(" ↓")
                              .append(fmtBytes(it.optLong("down", 0L))).append('\n');
                        }
                        pushEvent("traffic", new JSONObject().put("text", sb.toString().trim()).toString());
                    } catch (Throwable e) {
                        try { pushEvent("traffic", new JSONObject().put("text", "Ошибка: " + e.getMessage()).toString()); }
                        catch (Throwable ignored) {}
                    }
                });
                break;
            case "copy_cf_worker":
                main.post(() -> {
                    ClipboardManager cm = (ClipboardManager) getSystemService(CLIPBOARD_SERVICE);
                    if (cm != null) cm.setPrimaryClip(ClipData.newPlainText("CF Worker JS", FLOWSEAL_WORKER_JS));
                    toast("Код Cloudflare Worker скопирован");
                });
                break;
            case "dpi_gen_stop":
                dpiGenGen.incrementAndGet();
                break;
            case "dpi_gen_run": {
                final int myGen = dpiGenGen.incrementAndGet();
                dpiAutoGen.incrementAndGet(); // cancel any running autoselect
                final JSONObject opts = a.optJSONObject("opts");
                final JSONArray targets = a.optJSONArray("targets");
                if (opts == null || targets == null || targets.length() == 0) {
                    toast("Нет настроек или доменов для генератора");
                    break;
                }
                if (Core.isRunning()) {
                    toast("Выключи VPN перед запуском генератора");
                    try {
                        pushEvent("dpi_gen", new JSONObject()
                            .put("running", false)
                            .put("done", 0)
                            .put("total", 0)
                            .put("log", "Сначала выключи VPN, чтобы трафик проверки шёл напрямую.")
                            .toString());
                    } catch (Throwable ignored) {}
                    break;
                }
                final long timeoutMs = Math.max(1500L, Math.min(15000L, opts.optLong("timeout_ms", 5000L)));
                final boolean stopOn100 = opts.optBoolean("stop_on_100", true);
                bg.execute(() -> {
                    try {
                        JSONObject s = new JSONObject(RustCore.nativeGetSettingsJson());
                        String listenAddr = s.optString("dpi_addr", "127.0.0.1:1080");
                        if (listenAddr.trim().isEmpty()) listenAddr = "127.0.0.1:1080";
                        String targetsJson = targets.toString();
                        String cacheDir = getCacheDir().getAbsolutePath();
                        String rawCands = Core.dpiGenerateStrategiesJSON(opts.toString());
                        JSONArray arr = new JSONArray(rawCands);
                        int total = arr.length();
                        if (total == 0) {
                            pushEvent("dpi_gen", new JSONObject()
                                .put("running", false)
                                .put("done", 0)
                                .put("total", 0)
                                .put("log", "По выбранным методам не нашлось шаблонов. Включи больше тумблеров.")
                                .toString());
                            return;
                        }
                        String bestCmd = "";
                        int bestPct = -1;
                        long bestMs = Long.MAX_VALUE;
                        StringBuilder log = new StringBuilder();
                        boolean cancelled = false;
                        for (int i = 0; i < total; i++) {
                            if (dpiGenGen.get() != myGen) { cancelled = true; break; }
                            String strat = String.valueOf(arr.get(i));
                            String resRaw = Core.verifyDPITargetsJSON(strat, targetsJson, listenAddr, cacheDir, timeoutMs, null);
                            if (dpiGenGen.get() != myGen) { cancelled = true; break; }
                            JSONObject res = new JSONObject(resRaw);
                            int ok = res.optInt("passed", 0);
                            int tot = Math.max(1, res.optInt("total", 1));
                            int pct = (ok * 100) / tot;
                            long lat = res.optLong("latency_ms", 0L);
                            if (pct > bestPct || (pct == bestPct && pct > 0 && lat < bestMs)) {
                                bestPct = pct;
                                bestMs = lat;
                                bestCmd = strat;
                            }
                            log.append(pct).append("%  ").append(strat).append('\n');
                            pushEvent("dpi_gen", new JSONObject()
                                .put("running", true)
                                .put("done", i + 1)
                                .put("total", total)
                                .put("best_cmd", bestPct > 0 ? bestCmd : "")
                                .put("best_pct", Math.max(0, bestPct))
                                .put("log", log.toString())
                                .toString());
                            if (stopOn100 && pct == 100) {
                                pushEvent("dpi_gen", new JSONObject()
                                    .put("running", false)
                                    .put("done", i + 1)
                                    .put("total", total)
                                    .put("best_cmd", bestCmd)
                                    .put("best_pct", 100)
                                    .put("log", log.toString())
                                    .toString());
                                if (!Core.isRunning() && !Core.isDoHRunning()) Core.stop();
                                return;
                            }
                        }
                        if (!cancelled) {
                            pushEvent("dpi_gen", new JSONObject()
                                .put("running", false)
                                .put("done", total)
                                .put("total", total)
                                .put("best_cmd", bestPct > 0 ? bestCmd : "")
                                .put("best_pct", Math.max(0, bestPct))
                                .put("log", log.toString())
                                .toString());
                        }
                        if (!Core.isRunning() && !Core.isDoHRunning()) Core.stop();
                    } catch (Throwable e) {
                        toast("Генератор: " + e.getMessage());
                        try {
                            pushEvent("dpi_gen", new JSONObject()
                                .put("running", false)
                                .put("done", 0)
                                .put("total", 0)
                                .put("log", "Ошибка: " + e.getMessage())
                                .toString());
                        } catch (Throwable ignored) {}
                    }
                });
                break;
            }
            case "dpi_save_cache": {
                final String cmdStr = a.optString("value", "");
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

    private static String fmtBytes(long b) {
        if (b < 1024L) return b + " B";
        if (b < 1024L * 1024L) return String.format(Locale.US, "%.1f KB", b / 1024.0);
        if (b < 1024L * 1024L * 1024L) return String.format(Locale.US, "%.1f MB", b / (1024.0 * 1024.0));
        return String.format(Locale.US, "%.2f GB", b / (1024.0 * 1024.0 * 1024.0));
    }

    private static final String FLOWSEAL_WORKER_JS =
        "import { connect } from \"cloudflare:sockets\";\n" +
        "function toBytes(data) {\n" +
        "  if (data instanceof ArrayBuffer) return new Uint8Array(data);\n" +
        "  if (typeof data === \"string\") return new TextEncoder().encode(data);\n" +
        "  if (data && typeof data.arrayBuffer === \"function\") return data.arrayBuffer().then((ab) => new Uint8Array(ab));\n" +
        "  return new Uint8Array();\n" +
        "}\n" +
        "export default {\n" +
        "  async fetch(request) {\n" +
        "    if ((request.headers.get(\"Upgrade\") || \"\").toLowerCase() !== \"websocket\") return new Response(\"Expected websocket\", { status: 426 });\n" +
        "    const url = new URL(request.url);\n" +
        "    if (url.pathname !== \"/apiws\") return new Response(\"Not found\", { status: 404 });\n" +
        "    const dst = url.searchParams.get(\"dst\");\n" +
        "    const pair = new WebSocketPair();\n" +
        "    const [client, server] = [pair[0], pair[1]];\n" +
        "    server.accept();\n" +
        "    const socket = connect({ hostname: dst, port: 443 });\n" +
        "    const tcpReader = socket.readable.getReader();\n" +
        "    const tcpWriter = socket.writable.getWriter();\n" +
        "    server.addEventListener(\"message\", async (e) => { try { await tcpWriter.write(await toBytes(e.data)); } catch { try { server.close(1011, \"tcp write failed\"); } catch {} } });\n" +
        "    server.addEventListener(\"close\", async () => { try { await tcpWriter.close(); } catch {} try { socket.close(); } catch {} });\n" +
        "    (async () => { try { while (true) { const { value, done } = await tcpReader.read(); if (done) break; if (value) server.send(value); } } catch {} finally { try { server.close(); } catch {} try { tcpReader.releaseLock(); } catch {} try { socket.close(); } catch {} } })();\n" +
        "    return new Response(null, { status: 101, webSocket: client });\n" +
        "  },\n" +
        "};\n";

    private void styleChip(TextView tv, boolean active) {
        tv.setGravity(android.view.Gravity.CENTER);
        tv.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, 12.5f);
        tv.setTypeface(android.graphics.Typeface.DEFAULT_BOLD);
        tv.setPadding(dp(12), dp(8), dp(12), dp(8));
        if (active) {
            tv.setTextColor(Color.parseColor("#111111"));
            tv.setBackground(roundedBg("#EDEDED", 12f, null, 0f));
        } else {
            tv.setTextColor(Color.parseColor("#BDBDBD"));
            tv.setBackground(roundedBg("#202020", 12f, "#343434", 1f));
        }
    }

    private void showFeedbackDialog() {
        final String[] kindLabels = {"Отзыв", "Баг", "Идея"};
        final String[] kindKeys = {"review", "bug", "idea"};
        final int[] selKind = {0};
        final int[] selRate = {5};

        LinearLayout card = makeDarkDialogCard("Отправить отзыв", null);

        LinearLayout kindRow = new LinearLayout(this);
        kindRow.setOrientation(LinearLayout.HORIZONTAL);
        TextView[] kindViews = new TextView[kindLabels.length];
        for (int i = 0; i < kindLabels.length; i++) {
            final int idx = i;
            TextView tv = new TextView(this);
            tv.setText(kindLabels[i]);
            styleChip(tv, i == 0);
            tv.setOnClickListener(v -> {
                selKind[0] = idx;
                for (int j = 0; j < kindViews.length; j++) styleChip(kindViews[j], j == idx);
            });
            kindViews[i] = tv;
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f);
            if (i < kindLabels.length - 1) lp.rightMargin = dp(6);
            kindRow.addView(tv, lp);
        }
        LinearLayout.LayoutParams klp = new LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        klp.bottomMargin = dp(10);
        card.addView(kindRow, klp);

        LinearLayout rateRow = new LinearLayout(this);
        rateRow.setOrientation(LinearLayout.HORIZONTAL);
        TextView[] rateViews = new TextView[5];
        for (int i = 0; i < 5; i++) {
            final int rating = 5 - i;
            TextView tv = new TextView(this);
            tv.setText(rating + "★");
            styleChip(tv, rating == 5);
            tv.setOnClickListener(v -> {
                selRate[0] = rating;
                for (int j = 0; j < rateViews.length; j++) styleChip(rateViews[j], (5 - j) == rating);
            });
            rateViews[i] = tv;
            LinearLayout.LayoutParams lp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f);
            if (i < 4) lp.rightMargin = dp(6);
            rateRow.addView(tv, lp);
        }
        LinearLayout.LayoutParams rlp = new LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        rlp.bottomMargin = dp(12);
        card.addView(rateRow, rlp);

        EditText et = makeDarkInput("", "Напиши отзыв, баг или идею…", true, 3, 7);
        LinearLayout.LayoutParams elp = new LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        elp.bottomMargin = dp(16);
        card.addView(et, elp);

        LinearLayout btns = new LinearLayout(this);
        btns.setOrientation(LinearLayout.HORIZONTAL);
        TextView btnCancel = makeDialogBtn("Отмена", false, false);
        TextView btnSend = makeDialogBtn("Отправить", true, false);
        LinearLayout.LayoutParams blp1 = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f);
        blp1.rightMargin = dp(8);
        LinearLayout.LayoutParams blp2 = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f);
        btns.addView(btnCancel, blp1);
        btns.addView(btnSend, blp2);
        card.addView(btns);

        android.app.Dialog dlg = buildDarkDialog(card, true);
        btnCancel.setOnClickListener(v -> dlg.dismiss());
        btnSend.setOnClickListener(v -> {
            final String msg = et.getText().toString().trim();
            if (msg.length() < 3) {
                toast("Минимум 3 символа");
                return;
            }
            final String kind = kindKeys[selKind[0]];
            final int rating = selRate[0];
            dlg.dismiss();
            bg.execute(() -> {
                String base = RustTelemetryConfig.STATS_BASE.replaceAll("/+$", "");
                String fpath = RustTelemetryConfig.STATS_F;
                if (!base.isEmpty() && !fpath.isEmpty()) {
                    try {
                        JSONObject payload = new JSONObject()
                            .put("install_id", java.util.UUID.randomUUID().toString())
                            .put("app_version", APP_VER + "-rust")
                            .put("kind", kind)
                            .put("rating", rating)
                            .put("message", msg.length() > 2000 ? msg.substring(0, 2000) : msg);
                        HttpURLConnection conn = (HttpURLConnection) new URL(base + fpath).openConnection();
                        conn.setRequestMethod("POST");
                        conn.setDoOutput(true);
                        conn.setConnectTimeout(6000);
                        conn.setReadTimeout(6000);
                        conn.setRequestProperty("Content-Type", "application/json; charset=utf-8");
                        byte[] bytes = payload.toString().getBytes(StandardCharsets.UTF_8);
                        conn.setFixedLengthStreamingMode(bytes.length);
                        try (OutputStream os = conn.getOutputStream()) { os.write(bytes); }
                        int code = conn.getResponseCode();
                        conn.disconnect();
                        if (code >= 200 && code < 300) toast("Спасибо! Отзыв отправлен");
                        else toast("Ошибка отправки: HTTP " + code);
                    } catch (Throwable e) {
                        toast("Не отправилось: " + e.getMessage());
                    }
                } else {
                    String url = "https://github.com/Korsany/bypass-tunnel/issues/new?title="
                        + Uri.encode("Rust Beta Feedback") + "&body=" + Uri.encode(msg);
                    main.post(() -> {
                        try { startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(url))); }
                        catch (Throwable ignored) {}
                    });
                }
            });
        });
        dlg.show();
        et.requestFocus();
    }

    private int dp(float v) {
        return Math.round(v * getResources().getDisplayMetrics().density);
    }

    private android.graphics.drawable.GradientDrawable roundedBg(String fillHex, float radiusDp, String strokeHex, float strokeDp) {
        android.graphics.drawable.GradientDrawable gd = new android.graphics.drawable.GradientDrawable();
        gd.setColor(Color.parseColor(fillHex));
        gd.setCornerRadius(dp(radiusDp));
        if (strokeHex != null && strokeDp > 0f) {
            gd.setStroke(dp(strokeDp), Color.parseColor(strokeHex));
        }
        return gd;
    }

    private EditText makeDarkInput(String text, String hint, boolean multi, int minLines, int maxLines) {
        EditText et = new EditText(this);
        et.setText(text);
        et.setHint(hint);
        et.setTextColor(Color.parseColor("#F2F2F2"));
        et.setHintTextColor(Color.parseColor("#737373"));
        et.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, multi ? 13.5f : 14.5f);
        et.setBackground(roundedBg("#202020", 14f, "#343434", 1f));
        et.setPadding(dp(14), dp(12), dp(14), dp(12));
        et.setOnFocusChangeListener((v, hasFocus) ->
            v.setBackground(roundedBg("#202020", 14f, hasFocus ? "#666666" : "#343434", 1f))
        );
        if (multi) {
            et.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
            et.setGravity(android.view.Gravity.TOP | android.view.Gravity.START);
            et.setMinLines(minLines);
            et.setMaxLines(maxLines);
            et.setHorizontallyScrolling(false);
        } else {
            et.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
            et.setSingleLine(true);
            et.setImeOptions(android.view.inputmethod.EditorInfo.IME_ACTION_DONE);
        }
        et.setSelection(et.getText().length());
        return et;
    }

    private TextView makeDialogBtn(String label, boolean primary, boolean danger) {
        TextView tv = new TextView(this);
        tv.setText(label);
        tv.setGravity(android.view.Gravity.CENTER);
        tv.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, 13.5f);
        tv.setTypeface(android.graphics.Typeface.DEFAULT_BOLD);
        tv.setPadding(dp(16), dp(11), dp(16), dp(11));
        if (primary) {
            tv.setTextColor(Color.parseColor("#111111"));
            tv.setBackground(roundedBg("#EDEDED", 14f, null, 0f));
        } else if (danger) {
            tv.setTextColor(Color.parseColor("#F87171"));
            tv.setBackground(roundedBg("#261B1B", 14f, "#4A2B2B", 1f));
        } else {
            tv.setTextColor(Color.parseColor("#D8D8D8"));
            tv.setBackground(roundedBg("#242424", 14f, "#333333", 1f));
        }
        return tv;
    }

    private LinearLayout makeDarkDialogCard(String title, Runnable onClear) {
        LinearLayout card = new LinearLayout(this);
        card.setOrientation(LinearLayout.VERTICAL);
        card.setBackground(roundedBg("#141414", 22f, "#2A2A2A", 1f));
        card.setPadding(dp(20), dp(18), dp(20), dp(18));

        LinearLayout hdr = new LinearLayout(this);
        hdr.setOrientation(LinearLayout.HORIZONTAL);
        hdr.setGravity(android.view.Gravity.CENTER_VERTICAL);
        TextView tvTitle = new TextView(this);
        tvTitle.setText(title);
        tvTitle.setTextColor(Color.parseColor("#F5F5F5"));
        tvTitle.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, 17f);
        tvTitle.setTypeface(android.graphics.Typeface.DEFAULT_BOLD);
        LinearLayout.LayoutParams tlp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f);
        hdr.addView(tvTitle, tlp);

        if (onClear != null) {
            TextView tvClear = new TextView(this);
            tvClear.setText("Очистить");
            tvClear.setTextColor(Color.parseColor("#9A9A9A"));
            tvClear.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, 12f);
            tvClear.setPadding(dp(10), dp(6), dp(10), dp(6));
            tvClear.setBackground(roundedBg("#202020", 10f, "#2E2E2E", 1f));
            tvClear.setOnClickListener(v -> onClear.run());
            hdr.addView(tvClear);
        }
        LinearLayout.LayoutParams hlp = new LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        hlp.bottomMargin = dp(14);
        card.addView(hdr, hlp);
        return card;
    }

    private android.app.Dialog buildDarkDialog(android.view.View card, boolean showKeyboard) {
        android.app.Dialog dlg = new android.app.Dialog(this);
        dlg.requestWindowFeature(Window.FEATURE_NO_TITLE);
        LinearLayout wrap = new LinearLayout(this);
        wrap.setOrientation(LinearLayout.VERTICAL);
        wrap.setPadding(dp(18), dp(18), dp(18), dp(18));
        wrap.addView(card, new LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT));
        dlg.setContentView(wrap);
        Window w = dlg.getWindow();
        if (w != null) {
            w.setBackgroundDrawable(new android.graphics.drawable.ColorDrawable(Color.TRANSPARENT));
            w.setLayout(android.view.ViewGroup.LayoutParams.MATCH_PARENT, android.view.ViewGroup.LayoutParams.WRAP_CONTENT);
            w.setGravity(android.view.Gravity.CENTER);
            if (showKeyboard) {
                w.setSoftInputMode(android.view.WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_VISIBLE
                    | android.view.WindowManager.LayoutParams.SOFT_INPUT_ADJUST_RESIZE);
            }
        }
        return dlg;
    }

    private void reuploadCachedAppIcons() {
        if (cachedAppPkgs.isEmpty()) return;
        final List<String> copy;
        synchronized (cachedAppPkgs) {
            copy = new ArrayList<>(cachedAppPkgs);
        }
        bg.execute(() -> {
            PackageManager pm = getPackageManager();
            final int iconSz = 48;
            final List<Object[]> batch = new ArrayList<>(12);
            for (int i = 0; i < copy.size(); i++) {
                String pkg = copy.get(i);
                if (!uploadedAppIcons.add(pkg)) continue;
                try {
                    android.graphics.drawable.Drawable d = pm.getApplicationIcon(pkg);
                    if (d != null) batch.add(new Object[]{pkg, renderAppIconRgba(d, iconSz)});
                } catch (Throwable ignored) {}
                if (batch.size() >= 12 || i == copy.size() - 1) {
                    if (!batch.isEmpty() && glView != null) {
                        final List<Object[]> send = new ArrayList<>(batch);
                        batch.clear();
                        glView.queueEvent(() -> {
                            for (Object[] it : send) {
                                RustCore.nativeUploadAppIcon((String) it[0], iconSz, iconSz, (byte[]) it[1]);
                            }
                            glView.requestRender();
                        });
                    }
                }
            }
        });
    }

    private void showInlineEdit(String key, String value, String hint, boolean multi, float xDp, float yDp, float wDp, float hDp) {
        if (inlineEdit == null) return;
        inlineUpdating = true;
        activeInlineKey = key;

        int maxScreenW = rootLayout != null && rootLayout.getWidth() > 0
            ? rootLayout.getWidth() : getResources().getDisplayMetrics().widthPixels;
        int maxScreenH = rootLayout != null && rootLayout.getHeight() > 0
            ? rootLayout.getHeight() : getResources().getDisplayMetrics().heightPixels;

        int left = Math.max(0, dp(xDp));
        int width = Math.max(dp(120), Math.min(dp(wDp), maxScreenW - left));
        int height = Math.max(dp(34), dp(hDp));
        int top = Math.max(dp(8), Math.min(dp(yDp), maxScreenH - height - dp(8)));

        android.widget.FrameLayout.LayoutParams lp = new android.widget.FrameLayout.LayoutParams(width, height);
        lp.leftMargin = left;
        lp.topMargin = top;
        inlineEdit.setLayoutParams(lp);
        inlineEdit.setPadding(dp(12), multi ? dp(8) : dp(6), dp(12), multi ? dp(8) : dp(6));
        inlineEdit.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, multi ? 12.5f : 13.5f);
        inlineEdit.setHint(hint);

        if (multi) {
            inlineEdit.setSingleLine(false);
            inlineEdit.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_MULTI_LINE | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
            inlineEdit.setGravity(android.view.Gravity.TOP | android.view.Gravity.START);
            inlineEdit.setHorizontallyScrolling(false);
            inlineEdit.setImeOptions(android.view.inputmethod.EditorInfo.IME_ACTION_NONE);
        } else {
            inlineEdit.setSingleLine(true);
            inlineEdit.setInputType(InputType.TYPE_CLASS_TEXT | InputType.TYPE_TEXT_FLAG_NO_SUGGESTIONS);
            inlineEdit.setGravity(android.view.Gravity.CENTER_VERTICAL | android.view.Gravity.START);
            inlineEdit.setImeOptions("__apps_search".equals(key)
                ? android.view.inputmethod.EditorInfo.IME_ACTION_SEARCH
                : android.view.inputmethod.EditorInfo.IME_ACTION_DONE);
        }
        inlineEdit.setText(value);
        inlineEdit.setSelection(inlineEdit.getText().length());
        inlineEdit.setVisibility(android.view.View.VISIBLE);
        inlineEdit.requestFocus();
        inlineUpdating = false;

        inlineEdit.post(() -> {
            android.view.inputmethod.InputMethodManager imm =
                (android.view.inputmethod.InputMethodManager) getSystemService(INPUT_METHOD_SERVICE);
            if (imm != null) imm.showSoftInput(inlineEdit, android.view.inputmethod.InputMethodManager.SHOW_IMPLICIT);
        });
    }

    private void closeInlineEdit(boolean commit) {
        if (inlineEdit == null) return;
        String key = activeInlineKey;
        String val = inlineEdit.getText() != null ? inlineEdit.getText().toString() : "";
        activeInlineKey = "";
        inlineEdit.setVisibility(android.view.View.GONE);
        inlineEdit.clearFocus();
        android.view.inputmethod.InputMethodManager imm =
            (android.view.inputmethod.InputMethodManager) getSystemService(INPUT_METHOD_SERVICE);
        if (imm != null) imm.hideSoftInputFromWindow(inlineEdit.getWindowToken(), 0);
        if (commit && !key.isEmpty()) {
            try {
                pushEvent("field", new JSONObject().put("key", key).put("value", val).toString());
            } catch (Throwable ignored) {}
        } else if (!key.isEmpty()) {
            try {
                pushEvent("field_live", new JSONObject().put("key", key).put("value", val).toString());
            } catch (Throwable ignored) {}
        }
    }

    private void showTextDialog(String key, String title, String value, boolean multi) {
        EditText et = makeDarkInput(value, multi ? "По одному на строку или через запятую" : "Введите значение…", multi, 4, 9);
        LinearLayout card = makeDarkDialogCard(title, () -> et.setText(""));
        LinearLayout.LayoutParams elp = new LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        elp.bottomMargin = dp(16);
        card.addView(et, elp);

        LinearLayout btns = new LinearLayout(this);
        btns.setOrientation(LinearLayout.HORIZONTAL);
        TextView btnCancel = makeDialogBtn("Отмена", false, false);
        TextView btnSave = makeDialogBtn("Сохранить", true, false);
        LinearLayout.LayoutParams blp1 = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f);
        blp1.rightMargin = dp(8);
        LinearLayout.LayoutParams blp2 = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f);
        btns.addView(btnCancel, blp1);
        btns.addView(btnSave, blp2);
        card.addView(btns);

        android.app.Dialog dlg = buildDarkDialog(card, true);
        Runnable save = () -> {
            try {
                pushEvent("field", new JSONObject()
                    .put("key", key)
                    .put("value", et.getText().toString())
                    .toString());
            } catch (Throwable ignored) {}
            dlg.dismiss();
        };
        btnCancel.setOnClickListener(v -> dlg.dismiss());
        btnSave.setOnClickListener(v -> save.run());
        if (!multi) {
            et.setOnEditorActionListener((v, actionId, event) -> {
                if (actionId == android.view.inputmethod.EditorInfo.IME_ACTION_DONE) {
                    save.run();
                    return true;
                }
                return false;
            });
        }
        dlg.show();
        et.requestFocus();
    }

    private void showProfileDialog(String name, String content) {
        EditText en = makeDarkInput(name, "Имя профиля", false, 1, 1);
        EditText ec = makeDarkInput(content, "[Interface] ...", true, 7, 12);
        ec.setTypeface(android.graphics.Typeface.MONOSPACE);
        ec.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, 12f);

        final boolean builtin = ProfileMigration.isBuiltin(this, name);
        if (builtin) {
            en.setEnabled(false);
            ec.setKeyListener(null); // scrollable and selectable, not editable
        }
        LinearLayout card = makeDarkDialogCard(name, null);
        if (builtin) {
            TextView hint = new TextView(this);
            hint.setText("Встроенный: изменить можно только копию");
            hint.setTextColor(Color.parseColor("#8F8F8F"));
            hint.setTextSize(android.util.TypedValue.COMPLEX_UNIT_SP, 12f);
            LinearLayout.LayoutParams hlp = new LinearLayout.LayoutParams(
                LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
            hlp.bottomMargin = dp(10);
            card.addView(hint, hlp);
        }
        LinearLayout.LayoutParams nlp = new LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        nlp.bottomMargin = dp(10);
        card.addView(en, nlp);
        LinearLayout.LayoutParams clp = new LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        clp.bottomMargin = dp(16);
        card.addView(ec, clp);

        LinearLayout btns = new LinearLayout(this);
        btns.setOrientation(LinearLayout.HORIZONTAL);
        TextView btnDel = makeDialogBtn("Удалить", false, true);
        TextView btnCancel = makeDialogBtn("Закрыть", false, false);
        TextView btnSave = makeDialogBtn(builtin ? "Копировать" : "Сохранить", true, false);
        LinearLayout.LayoutParams dlp = new LinearLayout.LayoutParams(LinearLayout.LayoutParams.WRAP_CONTENT, LinearLayout.LayoutParams.WRAP_CONTENT);
        dlp.rightMargin = dp(8);
        LinearLayout.LayoutParams blp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f);
        blp.rightMargin = dp(8);
        LinearLayout.LayoutParams slp = new LinearLayout.LayoutParams(0, LinearLayout.LayoutParams.WRAP_CONTENT, 1f);
        if (!builtin) btns.addView(btnDel, dlp);
        btns.addView(btnCancel, blp);
        btns.addView(btnSave, slp);
        card.addView(btns);

        android.app.Dialog dlg = buildDarkDialog(card, false);
        btnCancel.setOnClickListener(v -> dlg.dismiss());
        btnDel.setOnClickListener(v -> {
            try {
                RustCore.nativeHandleCmd("delete_profile", new JSONObject().put("name", name).toString());
                toast("Профиль удалён");
                if (glView != null) glView.requestRender();
            } catch (Throwable ignored) {}
            dlg.dismiss();
        });
        btnSave.setOnClickListener(v -> {
            String target = builtin ? ProfileMigration.copyName(this, name) : en.getText().toString();
            RustCore.nativeSaveProfile(target, ec.getText().toString());
            toast(builtin ? "Создана копия " + target : "Профиль сохранён");
            if (glView != null) glView.requestRender();
            dlg.dismiss();
        });
        dlg.show();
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
