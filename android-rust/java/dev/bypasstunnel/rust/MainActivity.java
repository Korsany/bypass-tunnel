package dev.bypasstunnel.rust;

import android.annotation.SuppressLint;
import android.app.Activity;
import android.content.ClipData;
import android.content.ClipboardManager;
import android.content.Intent;
import android.graphics.Color;
import android.net.Uri;
import android.net.VpnService;
import android.os.Build;
import android.os.Bundle;
import android.os.Handler;
import android.os.Looper;
import android.view.Window;
import android.webkit.JavascriptInterface;
import android.webkit.WebResourceRequest;
import android.webkit.WebResourceResponse;
import android.webkit.WebSettings;
import android.webkit.WebView;
import android.webkit.WebViewClient;
import core.Core;
import java.io.BufferedReader;
import java.io.ByteArrayOutputStream;
import java.io.InputStream;
import java.io.InputStreamReader;
import java.net.HttpURLConnection;
import java.net.URL;
import java.nio.charset.StandardCharsets;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import org.json.JSONArray;
import org.json.JSONObject;

public class MainActivity extends Activity {
    private static final int REQ_VPN = 101;
    private static final int REQ_PICK_CONF = 102;
    private static final int REQ_NOTIF = 103;
    private static final int REQ_EXPORT_LOG = 104;
    private static final String APP_VER = "1.5.0";
    private volatile String pendingLogText = "";

    private WebView webView;
    private final Handler main = new Handler(Looper.getMainLooper());
    private final ExecutorService bg = Executors.newCachedThreadPool();
    private final Runnable ticker = new Runnable() {
        @Override
        public void run() {
            push("vpn", RustVpnService.statusJson().toString());
            main.postDelayed(this, 2000);
        }
    };

    @SuppressLint({"SetJavaScriptEnabled", "AddJavascriptInterface"})
    @Override
    protected void onCreate(Bundle savedInstanceState) {
        super.onCreate(savedInstanceState);
        requestWindowFeature(Window.FEATURE_NO_TITLE);
        getWindow().setStatusBarColor(Color.parseColor("#121212"));
        getWindow().setNavigationBarColor(Color.parseColor("#1E1E1E"));

        RustCore.nativeInit(getFilesDir().getAbsolutePath());
        RustVpnService.ensureBaseProfiles(this);

        if (Build.VERSION.SDK_INT >= 33) {
            try {
                if (checkSelfPermission("android.permission.POST_NOTIFICATIONS") != 0) {
                    requestPermissions(new String[]{"android.permission.POST_NOTIFICATIONS"}, REQ_NOTIF);
                }
            } catch (Throwable ignored) {}
        }

        webView = new WebView(this);
        webView.setBackgroundColor(Color.parseColor("#121212"));
        WebSettings ws = webView.getSettings();
        ws.setJavaScriptEnabled(true);
        ws.setDomStorageEnabled(true);
        ws.setAllowFileAccess(true);
        ws.setAllowFileAccessFromFileURLs(true);
        ws.setAllowUniversalAccessFromFileURLs(true);
        ws.setMediaPlaybackRequiresUserGesture(false);

        webView.setWebViewClient(new WebViewClient() {
            @Override
            public WebResourceResponse shouldInterceptRequest(WebView view, WebResourceRequest req) {
                Uri u = req.getUrl();
                if (u != null && "file".equals(u.getScheme()) && u.getPath() != null && u.getPath().endsWith(".wasm")) {
                    try {
                        String asset = u.getPath().replaceFirst("^/android_asset/", "");
                        InputStream is = getAssets().open(asset);
                        return new WebResourceResponse("application/wasm", null, is);
                    } catch (Throwable ignored) {}
                }
                return super.shouldInterceptRequest(view, req);
            }
        });

        webView.addJavascriptInterface(new Bridge(), "NativeBridge");
        setContentView(webView);

        String html = RustCore.nativeGetHtml();
        webView.loadDataWithBaseURL("file:///android_asset/", html, "text/html", "utf-8", null);
    }

    @Override
    protected void onResume() {
        super.onResume();
        main.post(ticker);
    }

    @Override
    protected void onPause() {
        main.removeCallbacks(ticker);
        super.onPause();
    }

    @Override
    protected void onDestroy() {
        bg.shutdownNow();
        if (webView != null) webView.destroy();
        super.onDestroy();
    }

    @Override
    protected void onActivityResult(int req, int res, Intent data) {
        super.onActivityResult(req, res, data);
        if (req == REQ_VPN && res == RESULT_OK) {
            Intent i = new Intent(this, RustVpnService.class).setAction(RustVpnService.ACTION_START);
            if (Build.VERSION.SDK_INT >= 26) startForegroundService(i);
            else startService(i);
            push("vpn", RustVpnService.statusJson().toString());
        } else if (req == REQ_PICK_CONF && res == RESULT_OK && data != null && data.getData() != null) {
            Uri uri = data.getData();
            bg.execute(() -> {
                try {
                    String name = queryDisplayName(uri);
                    byte[] raw = readUriBytes(uri);
                    boolean isZip = name.toLowerCase(java.util.Locale.ROOT).endsWith(".zip")
                        || (raw.length >= 2 && raw[0] == 'P' && raw[1] == 'K');
                    if (isZip) {
                        int count = RustVpnService.importZipStream(new java.io.ByteArrayInputStream(raw), false);
                        if (count == 0) {
                            push("error", new JSONObject().put("message", "В архиве не найдено валидных .conf").toString());
                            return;
                        }
                        JSONObject snap = new JSONObject(RustCore.nativeHandleCmd("get_state", "{}"));
                        if (snap.optBoolean("ok", false)) {
                            JSONObject d = snap.optJSONObject("data");
                            d.put("imported_count", count);
                            push("imported", d.toString());
                        }
                    } else {
                        String content = new String(raw, StandardCharsets.UTF_8);
                        JSONObject args = new JSONObject();
                        args.put("name", name.endsWith(".conf") ? name : name + ".conf");
                        args.put("content", content);
                        String out = RustCore.nativeHandleCmd("save_profile", args.toString());
                        JSONObject resp = new JSONObject(out);
                        if (resp.optBoolean("ok", false)) {
                            JSONObject d = resp.optJSONObject("data");
                            d.put("imported_count", 1);
                            push("imported", d.toString());
                        } else {
                            push("error", new JSONObject().put("message", resp.optString("error", "Ошибка")).toString());
                        }
                    }
                } catch (Throwable e) {
                    try { push("error", new JSONObject().put("message", String.valueOf(e.getMessage())).toString()); }
                    catch (Throwable ignored) {}
                }
            });
        } else if (req == REQ_EXPORT_LOG && res == RESULT_OK && data != null && data.getData() != null) {
            final Uri uri = data.getData();
            final String text = pendingLogText;
            bg.execute(() -> {
                try (java.io.OutputStream os = getContentResolver().openOutputStream(uri)) {
                    if (os != null) os.write(text.getBytes(StandardCharsets.UTF_8));
                    push("exported", new JSONObject().put("message", "Лог сохранён").toString());
                } catch (Throwable e) {
                    try { push("error", new JSONObject().put("message", String.valueOf(e.getMessage())).toString()); }
                    catch (Throwable ignored) {}
                }
            });
        }
    }

    private String queryDisplayName(Uri uri) {
        try (android.database.Cursor c = getContentResolver().query(uri, null, null, null, null)) {
            if (c != null && c.moveToFirst()) {
                int idx = c.getColumnIndex(android.provider.OpenableColumns.DISPLAY_NAME);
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

    private void reply(String id, String payload) {
        main.post(() -> {
            if (webView != null) webView.evaluateJavascript("window.__reply(" + id + "," + payload + ");", null);
        });
    }

    private void push(String kind, String payload) {
        main.post(() -> {
            if (webView != null) webView.evaluateJavascript("window.__push(" + JSONObject.quote(kind) + "," + payload + ");", null);
        });
    }

    private static String okJson(Object data) {
        try {
            return new JSONObject().put("ok", true).put("data", data).toString();
        } catch (Throwable e) {
            return "{\"ok\":false,\"error\":\"json\"}";
        }
    }

    private static String errJson(String msg) {
        try {
            return new JSONObject().put("ok", false).put("error", msg != null ? msg : "Ошибка").toString();
        } catch (Throwable e) {
            return "{\"ok\":false,\"error\":\"err\"}";
        }
    }

    private final class Bridge {
        @JavascriptInterface
        public void call(String id, String cmd, String argsJson) {
            bg.execute(() -> {
                try {
                    JSONObject args = (argsJson == null || argsJson.isEmpty()) ? new JSONObject() : new JSONObject(argsJson);
                    switch (cmd) {
                        case "vpn_up": {
                            Intent prep = VpnService.prepare(MainActivity.this);
                            if (prep != null) {
                                main.post(() -> startActivityForResult(prep, REQ_VPN));
                                reply(id, okJson(RustVpnService.statusJson()));
                            } else {
                                Intent i = new Intent(MainActivity.this, RustVpnService.class).setAction(RustVpnService.ACTION_START);
                                if (Build.VERSION.SDK_INT >= 26) startForegroundService(i);
                                else startService(i);
                                reply(id, okJson(RustVpnService.statusJson()));
                            }
                            return;
                        }
                        case "vpn_down": {
                            startService(new Intent(MainActivity.this, RustVpnService.class).setAction(RustVpnService.ACTION_STOP));
                            reply(id, okJson(RustVpnService.statusJson()));
                            return;
                        }
                        case "vpn_status":
                            reply(id, okJson(RustVpnService.statusJson()));
                            return;
                        case "pick_conf":
                            main.post(() -> {
                                Intent i = new Intent(Intent.ACTION_OPEN_DOCUMENT).addCategory(Intent.CATEGORY_OPENABLE).setType("*/*");
                                startActivityForResult(i, REQ_PICK_CONF);
                            });
                            reply(id, okJson(new JSONObject().put("opened", true)));
                            return;
                        case "import_base_awg": {
                            int count;
                            try (InputStream is = getAssets().open("awg-configs-base.zip")) {
                                count = RustVpnService.importZipStream(is, true);
                            }
                            JSONObject snap = new JSONObject(RustCore.nativeHandleCmd("get_state", "{}"));
                            JSONObject out = new JSONObject().put("count", count);
                            if (snap.optBoolean("ok", false)) out.put("snapshot", snap.optJSONObject("data"));
                            reply(id, okJson(out));
                            return;
                        }
                        case "list_apps": {
                            android.content.pm.PackageManager pm = getPackageManager();
                            java.util.List<android.content.pm.ApplicationInfo> apps = pm.getInstalledApplications(0);
                            java.util.List<JSONObject> list = new java.util.ArrayList<>();
                            String selfPkg = getPackageName();
                            for (android.content.pm.ApplicationInfo ai : apps) {
                                if (ai.packageName == null || ai.packageName.equals(selfPkg)) continue;
                                boolean launchable = pm.getLaunchIntentForPackage(ai.packageName) != null;
                                boolean isUser = (ai.flags & android.content.pm.ApplicationInfo.FLAG_SYSTEM) == 0;
                                if (!launchable && !isUser) continue;
                                String lbl = "";
                                try { CharSequence cs = pm.getApplicationLabel(ai); lbl = cs != null ? cs.toString() : ai.packageName; }
                                catch (Throwable ignored) { lbl = ai.packageName; }
                                list.add(new JSONObject().put("pkg", ai.packageName).put("label", lbl));
                            }
                            java.util.Collections.sort(list, (a, b) -> a.optString("label").compareToIgnoreCase(b.optString("label")));
                            JSONArray arr = new JSONArray();
                            for (JSONObject o : list) arr.put(o);
                            reply(id, okJson(arr));
                            return;
                        }
                        case "ping_profiles": {
                            JSONObject resp = new JSONObject(RustCore.nativeHandleCmd("list_profiles", "{}"));
                            JSONArray profs = resp.optBoolean("ok", false)
                                ? resp.optJSONObject("data").optJSONArray("profiles")
                                : new JSONArray();
                            JSONObject pings = new JSONObject();
                            java.util.List<java.util.concurrent.Future<Void>> futs = new java.util.ArrayList<>();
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
                            for (java.util.concurrent.Future<Void> f : futs) {
                                try { f.get(3500, java.util.concurrent.TimeUnit.MILLISECONDS); } catch (Throwable ignored) {}
                            }
                            reply(id, okJson(pings));
                            return;
                        }
                        case "open_url": {
                            String url = args.optString("url", "");
                            if (!url.isEmpty()) {
                                main.post(() -> {
                                    try { startActivity(new Intent(Intent.ACTION_VIEW, Uri.parse(url))); }
                                    catch (Throwable ignored) {}
                                });
                            }
                            reply(id, okJson(new JSONObject().put("opened", true)));
                            return;
                        }
                        case "copy_text": {
                            String text = args.optString("text", "");
                            main.post(() -> {
                                ClipboardManager cm = (ClipboardManager) getSystemService(CLIPBOARD_SERVICE);
                                if (cm != null) cm.setPrimaryClip(ClipData.newPlainText("Bypass Tunnel", text));
                            });
                            reply(id, okJson(new JSONObject().put("copied", true)));
                            return;
                        }
                        case "generate_warp": {
                            String raw = Core.generateWarpConfigJSON(
                                args.optString("type", "awg2"),
                                args.optString("dns", "1111"),
                                args.optBoolean("ipv6", false),
                                null
                            );
                            JSONObject w = new JSONObject(raw);
                            String name = w.optString("name", "warp.conf");
                            String conf = w.optString("config", w.optString("conf", ""));
                            JSONObject sa = new JSONObject().put("name", name).put("content", conf);
                            JSONObject saved = new JSONObject(RustCore.nativeHandleCmd("save_profile", sa.toString()));
                            JSONObject out = new JSONObject().put("name", name);
                            if (saved.optBoolean("ok", false)) out.put("snapshot", saved.optJSONObject("data"));
                            reply(id, okJson(out));
                            return;
                        }
                        case "dpi_presets":
                            reply(id, okJson(new JSONArray(Core.dpiPresetsJSON())));
                            return;
                        case "dpi_autoselect": {
                            JSONObject s = new JSONObject(RustCore.nativeGetSettingsJson());
                            String raw = Core.autoSelectDPIJSON(
                                s.optString("dpi_yt_domains", ""),
                                s.optString("dpi_dc_domains", ""),
                                45000,
                                null
                            );
                            reply(id, okJson(new JSONObject(raw)));
                            return;
                        }
                        case "ai_best_dns": {
                            JSONObject s = new JSONObject(RustCore.nativeGetSettingsJson());
                            String raw = Core.selectBestAIDNSJSON(s.optString("ai_dns_provider", ""), null);
                            reply(id, okJson(new JSONObject(raw)));
                            return;
                        }
                        case "probe_ai_hosts": {
                            JSONObject s = new JSONObject(RustCore.nativeGetSettingsJson());
                            String raw = Core.probeAIHostsJSON(s.optString("ai_dns_provider", ""), 4000, null);
                            reply(id, okJson(new JSONObject(raw)));
                            return;
                        }
                        case "ai_clear_cache":
                            Core.clearAIDNSCache();
                            reply(id, okJson(new JSONObject().put("cleared", true)));
                            return;
                        case "probe": {
                            String raw = Core.probeServicesJSON("", 4000, null);
                            reply(id, okJson(new JSONArray(raw)));
                            return;
                        }
                        case "flow_log": {
                            String raw = Core.getFlowLogJSON();
                            reply(id, okJson(raw == null || raw.isEmpty() ? new JSONArray() : new JSONArray(raw)));
                            return;
                        }
                        case "clear_flow_log":
                            Core.clearFlowLog();
                            reply(id, okJson(new JSONObject().put("cleared", true)));
                            return;
                        case "export_log": {
                            pendingLogText = args.optString("text", "");
                            String ts = new java.text.SimpleDateFormat("yyyyMMdd-HHmm", java.util.Locale.US).format(new java.util.Date());
                            String fname = "bypass-tunnel-log-" + ts + ".txt";
                            main.post(() -> {
                                Intent i = new Intent(Intent.ACTION_CREATE_DOCUMENT)
                                    .addCategory(Intent.CATEGORY_OPENABLE)
                                    .setType("text/plain")
                                    .putExtra(Intent.EXTRA_TITLE, fname);
                                startActivityForResult(i, REQ_EXPORT_LOG);
                            });
                            reply(id, okJson(new JSONObject().put("opened", true)));
                            return;
                        }
                        case "check_update": {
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
                            JSONObject out = new JSONObject()
                                .put("available", avail)
                                .put("latest", tag)
                                .put("current", APP_VER + "-rust")
                                .put("url", rel.optString("html_url", ""));
                            reply(id, okJson(out));
                            return;
                        }
                        default:
                            reply(id, RustCore.nativeHandleCmd(cmd, args.toString()));
                    }
                } catch (Throwable e) {
                    reply(id, errJson(e.getMessage() != null ? e.getMessage() : e.toString()));
                }
            });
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
        int port = 443;
        if (host.startsWith("[")) {
            int br = host.indexOf(']');
            if (br > 0) host = host.substring(1, br);
        } else {
            int colon = host.lastIndexOf(':');
            if (colon > 0) {
                port = parseInt(host.substring(colon + 1));
                if (port <= 0) port = 443;
                host = host.substring(0, colon);
            }
        }
        try {
            Process p = new ProcessBuilder("/system/bin/ping", "-c", "1", "-W", "1", host).redirectErrorStream(true).start();
            BufferedReader br = new BufferedReader(new InputStreamReader(p.getInputStream()));
            String line;
            long ms = -1;
            while ((line = br.readLine()) != null) {
                int idx = line.indexOf("time=");
                if (idx >= 0) {
                    String rest = line.substring(idx + 5).trim();
                    int sp = rest.indexOf(' ');
                    if (sp > 0) rest = rest.substring(0, sp);
                    try { ms = Math.max(1, Math.round(Double.parseDouble(rest))); } catch (Throwable ignored) {}
                }
            }
            p.waitFor(1500, java.util.concurrent.TimeUnit.MILLISECONDS);
            if (ms > 0) return ms;
        } catch (Throwable ignored) {}
        try {
            long t0 = android.os.SystemClock.elapsedRealtime();
            java.net.Socket s = new java.net.Socket();
            s.connect(new java.net.InetSocketAddress(host, 443), 1200);
            long dt = Math.max(1, android.os.SystemClock.elapsedRealtime() - t0);
            s.close();
            return dt;
        } catch (Throwable ignored) {
            return -1;
        }
    }
}
