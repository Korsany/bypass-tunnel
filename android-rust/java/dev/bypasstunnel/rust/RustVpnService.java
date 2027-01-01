package dev.bypasstunnel.rust;

import android.app.Notification;
import android.app.NotificationChannel;
import android.app.NotificationManager;
import android.app.PendingIntent;
import android.content.BroadcastReceiver;
import android.content.Context;
import android.content.Intent;
import android.content.IntentFilter;
import android.content.SharedPreferences;
import android.net.ConnectivityManager;
import android.net.Network;
import android.net.NetworkCapabilities;
import android.net.VpnService;
import android.os.Build;
import android.os.ParcelFileDescriptor;
import android.os.PowerManager;
import core.AppResolver;
import core.Core;
import core.Protector;
import java.net.InetSocketAddress;
import java.util.concurrent.ConcurrentHashMap;
import java.util.concurrent.ExecutorService;
import java.util.concurrent.Executors;
import java.util.concurrent.atomic.AtomicInteger;
import org.json.JSONArray;
import org.json.JSONObject;

public class RustVpnService extends VpnService {
    public static final String ACTION_START = "dev.bypasstunnel.rust.START";
    public static final String ACTION_STOP = "dev.bypasstunnel.rust.STOP";
    private static final String CH_ID = "bypass_rust_vpn";
    private static final int NOTIF_ID = 71;

    // Shared across service instances because Go core is process-global.
    private static final Object sCoreLock = new Object();
    private static final Object sStateLock = new Object();
    private static final AtomicInteger sGen = new AtomicInteger(0);

    private static volatile boolean sRunning = false;
    private static volatile boolean sConnecting = false;
    private static volatile boolean sDesiredOn = false;
    private static volatile String sLabel = "";
    private static volatile String sEndpoint = "";
    private static volatile String sError = "";
    private static volatile String sTgwsLink = "";
    private static volatile String sDpiPreset = "";
    private static volatile String sAiDns = "";
    private static volatile boolean sScreenOn = true;
    private static volatile Context sAppCtx = null;
    private static volatile Runnable sOnStateChanged = null;

    private final ExecutorService exec = Executors.newSingleThreadExecutor();
    private final ExecutorService stopExec = Executors.newSingleThreadExecutor();
    private final ConcurrentHashMap<Integer, String> uidPkgCache = new ConcurrentHashMap<>();
    private final android.os.Handler mainHandler = new android.os.Handler(android.os.Looper.getMainLooper());
    private BroadcastReceiver screenReceiver = null;
    private ConnectivityManager.NetworkCallback netCallback = null;
    private volatile long lastNetHandle = -1L;
    private volatile String lastNetKey = "";
    private Runnable pendingNetReconnect = null;
    private Runnable pendingRetry = null;
    private Thread healthThread = null;

    public static void setOnStateChanged(Runnable r) {
        sOnStateChanged = r;
    }

    private static void notifyState() {
        Runnable r = sOnStateChanged;
        if (r != null) {
            try { r.run(); } catch (Throwable ignored) {}
        }
        Context ctx = sAppCtx;
        if (ctx != null) {
            try { RustWidgets.updateAll(ctx); } catch (Throwable ignored) {}
            try { RustTileService.requestSync(ctx); } catch (Throwable ignored) {}
        }
    }

    public static String currentNetKey(Context ctx) {
        try {
            ConnectivityManager cm = (ConnectivityManager) ctx.getSystemService(CONNECTIVITY_SERVICE);
            if (cm == null) return "default";
            Network[] all = cm.getAllNetworks();
            NetworkCapabilities best = null;
            for (Network net : all) {
                NetworkCapabilities nc = cm.getNetworkCapabilities(net);
                if (nc != null
                    && nc.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
                    && !nc.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) {
                    best = nc;
                    break;
                }
            }
            if (best == null) {
                Network net = cm.getActiveNetwork();
                NetworkCapabilities nc = net != null ? cm.getNetworkCapabilities(net) : null;
                if (nc != null && !nc.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) {
                    best = nc;
                }
            }
            if (best == null) return "default";
            if (best.hasTransport(NetworkCapabilities.TRANSPORT_WIFI)) return "wifi";
            if (best.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR)) return "cell";
            if (best.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET)) return "eth";
        } catch (Throwable ignored) {}
        return "default";
    }

    public static void saveDpiCache(Context ctx, String strategy) {
        if (ctx == null || strategy == null || strategy.trim().isEmpty()) return;
        try {
            SharedPreferences p = ctx.getSharedPreferences("rust_dpi_cache", MODE_PRIVATE);
            p.edit().putString("dpi_" + currentNetKey(ctx), strategy.trim()).apply();
        } catch (Throwable ignored) {}
    }

    public static String loadDpiCache(Context ctx) {
        if (ctx == null) return "";
        try {
            SharedPreferences p = ctx.getSharedPreferences("rust_dpi_cache", MODE_PRIVATE);
            return p.getString("dpi_" + currentNetKey(ctx), "");
        } catch (Throwable ignored) {
            return "";
        }
    }

    private static final long[][] LAN_EXCLUDED = {
        {ip(0,0,0,0), ip(0,255,255,255)},
        {ip(10,0,0,0), ip(10,255,255,255)},
        {ip(100,64,0,0), ip(100,127,255,255)},
        {ip(127,0,0,0), ip(127,255,255,255)},
        {ip(169,254,0,0), ip(169,254,255,255)},
        {ip(172,16,0,0), ip(172,31,255,255)},
        {ip(192,168,0,0), ip(192,168,255,255)},
        {ip(224,0,0,0), ip(255,255,255,255)}
    };

    private static long ip(int a, int b, int c, int d) {
        return ((long) a << 24) | ((long) b << 16) | ((long) c << 8) | d;
    }

    public static JSONObject statusJson() {
        JSONObject o = new JSONObject();
        try {
            boolean running = sRunning && Core.isRouterRunning();
            o.put("running", running);
            o.put("connecting", sConnecting);
            o.put("label", sLabel);
            o.put("endpoint", sEndpoint);
            o.put("error", sError);
            o.put("tgws_link", sTgwsLink);
            o.put("dpi_preset", sDpiPreset);
            o.put("ai_dns", running ? Core.activeAIDNSProvider() : sAiDns);
            if (running) {
                try {
                    String rawTr = Core.trafficJSON();
                    if (rawTr != null && rawTr.trim().startsWith("[")) {
                        JSONArray arr = new JSONArray(rawTr);
                        long tx = 0L, rx = 0L;
                        for (int i = 0; i < arr.length(); i++) {
                            JSONObject it = arr.getJSONObject(i);
                            tx += it.optLong("up", 0L);
                            rx += it.optLong("down", 0L);
                        }
                        o.put("tx_bytes", tx);
                        o.put("rx_bytes", rx);
                    }
                } catch (Throwable ignored) {}
            }
        } catch (Throwable ignored) {}
        return o;
    }

    @Override
    public void onCreate() {
        super.onCreate();
        sAppCtx = getApplicationContext();
        try {
            PowerManager pm = (PowerManager) getSystemService(POWER_SERVICE);
            sScreenOn = pm == null || pm.isInteractive();
        } catch (Throwable ignored) {}
        screenReceiver = new BroadcastReceiver() {
            @Override
            public void onReceive(Context context, Intent intent) {
                if (intent == null) return;
                String act = intent.getAction();
                if (Intent.ACTION_SCREEN_OFF.equals(act)) {
                    sScreenOn = false;
                    try { Core.setAWGKeepalivePaused(true); } catch (Throwable ignored) {}
                } else if (Intent.ACTION_SCREEN_ON.equals(act)) {
                    sScreenOn = true;
                    try { Core.setAWGKeepalivePaused(false); } catch (Throwable ignored) {}
                }
            }
        };
        IntentFilter f = new IntentFilter();
        f.addAction(Intent.ACTION_SCREEN_OFF);
        f.addAction(Intent.ACTION_SCREEN_ON);
        try {
            if (Build.VERSION.SDK_INT >= 33) registerReceiver(screenReceiver, f, RECEIVER_NOT_EXPORTED);
            else registerReceiver(screenReceiver, f);
        } catch (Throwable ignored) {}
        registerNetworkWatcher();
    }

    private Network findPhysicalNetwork(ConnectivityManager cm) {
        for (Network net : cm.getAllNetworks()) {
            NetworkCapabilities nc = cm.getNetworkCapabilities(net);
            if (nc != null
                && nc.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
                && !nc.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) {
                return net;
            }
        }
        return null;
    }

    private void registerNetworkWatcher() {
        try {
            ConnectivityManager cm = (ConnectivityManager) getSystemService(CONNECTIVITY_SERVICE);
            if (cm == null) return;
            Network cur = findPhysicalNetwork(cm);
            lastNetHandle = cur != null ? cur.getNetworkHandle() : -1L;
            lastNetKey = currentNetKey(this);
            netCallback = new ConnectivityManager.NetworkCallback() {
                @Override
                public void onAvailable(Network network) {
                    onNetworkChanged(network);
                }
                @Override
                public void onCapabilitiesChanged(Network network, NetworkCapabilities nc) {
                    if (nc != null && nc.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) return;
                    onNetworkChanged(network);
                }
            };
            android.net.NetworkRequest req = new android.net.NetworkRequest.Builder()
                .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
                .addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
                .build();
            cm.registerNetworkCallback(req, netCallback);
        } catch (Throwable ignored) {}
    }

    private void onNetworkChanged(Network network) {
        if (!sDesiredOn || network == null) return;
        try {
            ConnectivityManager cm = (ConnectivityManager) getSystemService(CONNECTIVITY_SERVICE);
            NetworkCapabilities nc = cm != null ? cm.getNetworkCapabilities(network) : null;
            if (nc == null || nc.hasTransport(NetworkCapabilities.TRANSPORT_VPN)) return;
        } catch (Throwable ignored) {
            return;
        }
        long h = network.getNetworkHandle();
        String key = currentNetKey(this);
        if (lastNetHandle == -1L) {
            lastNetHandle = h;
            lastNetKey = key;
            return;
        }
        if (h == lastNetHandle || key.equals(lastNetKey)) {
            lastNetHandle = h;
            return;
        }
        lastNetHandle = h;
        lastNetKey = key;
        if (pendingNetReconnect != null) mainHandler.removeCallbacks(pendingNetReconnect);
        pendingNetReconnect = () -> {
            if (!sDesiredOn) return;
            triggerReconnect("Смена сети (" + key + ") — трафик напрямую…", 0);
        };
        mainHandler.postDelayed(pendingNetReconnect, 1500L);
    }

    private void triggerReconnect(String notifText, int attempt) {
        android.util.Log.w("BypassRust", "triggerReconnect: " + notifText);
        if (pendingRetry != null) {
            mainHandler.removeCallbacks(pendingRetry);
            pendingRetry = null;
        }
        final int myGen;
        synchronized (sStateLock) {
            if (!sDesiredOn) return;
            myGen = sGen.incrementAndGet();
            sRunning = false;
            sConnecting = true;
            sError = notifText;
        }
        notifyState();
        updateNotif(notifText);
        exec.execute(() -> runConnect(myGen, attempt));
    }

    private void scheduleRetry(final int failedGen, final int nextAttempt) {
        synchronized (sStateLock) {
            if (!sDesiredOn || failedGen != sGen.get()) return;
            sRunning = false;
            sConnecting = true;
        }
        long[] delaysMs = {5000L, 10000L, 20000L, 30000L};
        long delay = delaysMs[Math.min(nextAttempt, delaysMs.length - 1)];
        updateNotif("Повтор через " + (delay / 1000L) + " с (трафик напрямую)…");
        if (pendingRetry != null) mainHandler.removeCallbacks(pendingRetry);
        pendingRetry = () -> {
            if (!sDesiredOn || failedGen != sGen.get()) return;
            triggerReconnect("Повторное подключение (трафик напрямую)…", nextAttempt);
        };
        mainHandler.postDelayed(pendingRetry, delay);
    }

    @Override
    public int onStartCommand(Intent intent, int flags, int startId) {
        sAppCtx = getApplicationContext();
        String action = intent != null ? intent.getAction() : ACTION_START;
        if (ACTION_STOP.equals(action)) {
            stopTunnel();
            return START_NOT_STICKY;
        }
        if (pendingRetry != null) {
            mainHandler.removeCallbacks(pendingRetry);
            pendingRetry = null;
        }
        startForeground(NOTIF_ID, buildNotif("Подключение…"));
        final int myGen;
        synchronized (sStateLock) {
            sDesiredOn = true;
            myGen = sGen.incrementAndGet();
            sConnecting = true;
            sError = "";
        }
        notifyState();
        exec.execute(() -> runConnect(myGen, 0));
        return START_STICKY;
    }

    @Override
    public void onRevoke() {
        android.util.Log.w("BypassRust", "onRevoke called by system");
        sError = "VPN отозван системой";
        stopTunnel();
    }

    @Override
    public void onDestroy() {
        if (netCallback != null) {
            try {
                ConnectivityManager cm = (ConnectivityManager) getSystemService(CONNECTIVITY_SERVICE);
                if (cm != null) cm.unregisterNetworkCallback(netCallback);
            } catch (Throwable ignored) {}
            netCallback = null;
        }
        if (screenReceiver != null) {
            try { unregisterReceiver(screenReceiver); } catch (Throwable ignored) {}
            screenReceiver = null;
        }
        stopTunnel();
        exec.shutdownNow();
        stopExec.shutdownNow();
        super.onDestroy();
    }

    private void stopTunnel() {
        if (pendingNetReconnect != null) {
            mainHandler.removeCallbacks(pendingNetReconnect);
            pendingNetReconnect = null;
        }
        if (pendingRetry != null) {
            mainHandler.removeCallbacks(pendingRetry);
            pendingRetry = null;
        }
        synchronized (sStateLock) {
            sDesiredOn = false;
            sGen.incrementAndGet();
            sConnecting = false;
            sRunning = false;
            sLabel = "";
            sEndpoint = "";
            sTgwsLink = "";
            sDpiPreset = "";
        }
        Thread ht = healthThread;
        healthThread = null;
        if (ht != null) ht.interrupt();
        notifyState();
        stopExec.execute(() -> {
            synchronized (sCoreLock) {
                try { Core.stop(); } catch (Throwable ignored) {}
            }
            notifyState();
        });
        try { stopForeground(STOP_FOREGROUND_REMOVE); } catch (Throwable ignored) {}
        stopSelf();
    }

    private AppResolver buildAppResolver() {
        if (Build.VERSION.SDK_INT < 29) return null;
        final ConnectivityManager cm = (ConnectivityManager) getSystemService(CONNECTIVITY_SERVICE);
        if (cm == null) return null;
        return (proto, srcIp, srcPort, dstIp, dstPort) -> {
            try {
                int uid = cm.getConnectionOwnerUid(
                    (int) proto,
                    new InetSocketAddress(srcIp, (int) srcPort),
                    new InetSocketAddress(dstIp, (int) dstPort)
                );
                if (uid <= 0) return "";
                String cached = uidPkgCache.get(uid);
                if (cached != null) return cached;
                String[] pkgs = getPackageManager().getPackagesForUid(uid);
                String pkg = (pkgs != null && pkgs.length > 0) ? pkgs[0] : "";
                if (!pkg.isEmpty()) uidPkgCache.put(uid, pkg);
                return pkg;
            } catch (Throwable ignored) {
                return "";
            }
        };
    }

    private void startHealthLoop(final int myGen, final boolean awgActive) {
        if (!awgActive) return;
        Thread prev = healthThread;
        if (prev != null) prev.interrupt();
        Thread t = new Thread(() -> {
            while (myGen == sGen.get() && sRunning && sDesiredOn) {
                try {
                    Thread.sleep(25000L);
                } catch (InterruptedException e) {
                    return;
                }
                if (myGen != sGen.get() || !sRunning || !sDesiredOn || !Core.isRouterRunning()) return;
                if (!sScreenOn || !Core.isAWGRunning()) continue;
                try {
                    long age = Core.awgHandshakeAgeSec();
                    if (age < 0 || age > 150) {
                        Core.checkAWGHealth(6000);
                    }
                } catch (Throwable e) {
                    if (myGen == sGen.get() && sDesiredOn) {
                        triggerReconnect("Переподключение после обрыва AWG (трафик напрямую)…", 0);
                    }
                    return;
                }
            }
        }, "rust-awg-health");
        t.setDaemon(true);
        healthThread = t;
        t.start();
    }

    private void stopCoreIfStaleOrFailed(int myGen) {
        synchronized (sCoreLock) {
            if (myGen == sGen.get() || !sDesiredOn) {
                try { Core.stop(); } catch (Throwable ignored) {}
            }
        }
    }

    private void setStage(int myGen, String msg) {
        android.util.Log.i("BypassRust", msg);
        synchronized (sStateLock) {
            if (myGen != sGen.get()) return;
            sError = msg;
        }
        notifyState();
    }

    private void runConnect(int myGen, int attempt) {
        java.util.List<String> warnings = new java.util.ArrayList<>();
        try {
            RustCore.nativeInit(getFilesDir().getAbsolutePath());
            JSONObject s = new JSONObject(RustCore.nativeGetSettingsJson());
            Protector protector = fd -> protect((int) fd);

            synchronized (sCoreLock) {
                if (myGen != sGen.get()) return;
                try { Core.stop(); } catch (Throwable ignored) {}
            }
            if (myGen != sGen.get()) return;

            String routingMode = s.optString("routing_mode", "smart");
            setStage(myGen, "Политика: " + routingMode);
            String basePolicy = Core.getPolicyJSON(routingMode);
            String finalPolicy = RustCore.nativeBuildPolicyJson(basePolicy);
            Core.setPolicyJSON(finalPolicy);
            Core.setExternalSOCKS(s.optString("ext_socks_addr", ""), s.optString("ext_socks_mode", "off"));
            Core.setFlowLogEnabled(s.optBoolean("flow_log_enabled", true));

            String upstreamDns = "1.1.1.1:53";
            if (s.optBoolean("enable_doh", true)) {
                setStage(myGen, "Запуск DoH…");
                try {
                    String eps = s.optString("doh_endpoints", "");
                    Core.startDoH("127.0.0.1:5335", eps, protector);
                    if (!Core.isDoHRunning()) warnings.add("DoH не запустился");
                } catch (Throwable e) {
                    warnings.add("DoH: " + shortErr(e));
                }
            }
            if (myGen != sGen.get()) { stopCoreIfStaleOrFailed(myGen); return; }

            sTgwsLink = "";
            if (s.optBoolean("enable_tgws", false)) {
                try {
                    String link = Core.startTGWS(
                        s.optString("tgws_addr", "127.0.0.1:1443"),
                        getOrCreateTgSecret(),
                        s.optString("tgws_cf_workers", ""),
                        protector
                    );
                    sTgwsLink = link != null ? link : "";
                    if (sTgwsLink.isEmpty()) warnings.add("TG-прокси не вернул ссылку");
                } catch (Throwable e) {
                    warnings.add("TG: " + shortErr(e));
                }
            }
            if (myGen != sGen.get()) { stopCoreIfStaleOrFailed(myGen); return; }

            sDpiPreset = "";
            if (s.optBoolean("enable_dpi", false)) {
                try {
                    String dpiArg = s.optString("dpi_preset_or_args", "auto_chain");
                    if (dpiArg.isEmpty() || "auto_chain".equals(dpiArg)) {
                        String cached = loadDpiCache(this);
                        if (!cached.isEmpty()) dpiArg = cached;
                    }
                    Core.startDPI(
                        s.optString("dpi_addr", "127.0.0.1:1080"),
                        dpiArg,
                        getCacheDir().getAbsolutePath(),
                        null
                    );
                    if (!Core.isDPIRunning()) throw new RuntimeException("ciadpi не запустился");
                    sDpiPreset = Core.dpiActivePreset();
                } catch (Throwable e) {
                    if ("dpi_only".equals(routingMode)) {
                        throw new RuntimeException("ciadpi: " + shortErr(e), e);
                    }
                    warnings.add("DPI: " + shortErr(e));
                }
            }
            if (myGen != sGen.get()) { stopCoreIfStaleOrFailed(myGen); return; }

            int mtu = 1280;
            String label = routingMode;
            String ep = "";
            boolean awgActive = false;
            if (s.optBoolean("enable_awg", true)) {
                ensureBaseProfiles(this);
                JSONObject listResp = new JSONObject(RustCore.nativeHandleCmd("list_profiles", "{}"));
                JSONArray profs = listResp.optBoolean("ok", false)
                    ? listResp.optJSONObject("data").optJSONArray("profiles")
                    : new JSONArray();
                String selName = s.optString("selected_profile", "");
                boolean autoSel = s.optBoolean("awg_auto_select", true);

                java.util.List<String> candidates = new java.util.ArrayList<>();
                if (!selName.isEmpty()) candidates.add(selName);
                if (profs != null) {
                    for (int i = 0; i < profs.length(); i++) {
                        String n = profs.getJSONObject(i).optString("name", "");
                        if (!n.isEmpty() && !candidates.contains(n) && (autoSel || selName.isEmpty())) {
                            candidates.add(n);
                        }
                    }
                }

                Throwable lastErr = null;
                boolean awgOk = false;
                boolean checkLoc = s.optBoolean("awg_check_loc", false);
                int maxTries = autoSel ? Math.min(candidates.size(), 8) : candidates.size();
                for (int ci = 0; ci < maxTries; ci++) {
                    String cand = candidates.get(ci);
                    if (myGen != sGen.get()) { stopCoreIfStaleOrFailed(myGen); return; }
                    setStage(myGen, "AWG " + (ci + 1) + "/" + maxTries + ": " + cand.replace(".conf", ""));
                    try {
                        String conf = RustCore.nativeGetProfileConf(cand);
                        if (conf == null || conf.isEmpty()) continue;
                        JSONObject meta = new JSONObject(Core.parseAwgConfigJSON(cand, conf));
                        String rawEp = meta.optString("endpoint", "");
                        int candMtu = meta.optInt("mtu", 1280);
                        if (candMtu < 1200 || candMtu > 1500) candMtu = 1280;
                        String candEp = rawEp;
                        if (!rawEp.matches("^\\d+\\.\\d+\\.\\d+\\.\\d+:\\d+$")) {
                            try { candEp = Core.resolveEndpoint(rawEp); } catch (Throwable ignored) {}
                        }
                        Core.startAWGNetstack(cand, conf, candEp, protector);
                        if (!Core.isRunning()) throw new RuntimeException("AWG не запустился: " + cand);
                        if (autoSel && candidates.size() > 1) {
                            Core.checkAWGHealth(2500);
                        }
                        String locTag = "";
                        if (checkLoc) {
                            try {
                                JSONObject tr = new JSONObject(Core.probeAWGTraceJSON(4000));
                                String loc = tr.optString("loc", "");
                                if ("RU".equalsIgnoreCase(loc) && autoSel && ci + 1 < maxTries) {
                                    continue;
                                }
                                if (!loc.isEmpty()) locTag = " [" + loc + "]";
                            } catch (Throwable ignored) {}
                        }
                        mtu = candMtu;
                        ep = candEp;
                        label = cand.replace(".conf", "") + locTag;
                        selName = cand;
                        RustCore.nativeHandleCmd("select_profile", new JSONObject().put("name", cand).toString());
                        awgOk = true;
                        awgActive = true;
                        break;
                    } catch (Throwable e) {
                        lastErr = e;
                        setStage(myGen, "AWG ошибка " + cand.replace(".conf", "") + ": " + shortErr(e));
                        if (!autoSel) throw e;
                    }
                }

                if (!awgOk && candidates.isEmpty()) {
                    setStage(myGen, "Генерация WARP…");
                    String raw = Core.generateWarpConfigJSON("awg2", "1111", false, protector);
                    JSONObject w = new JSONObject(raw);
                    String conf = w.optString("config", w.optString("conf", ""));
                    selName = w.optString("name", "warp_awg2_1111.conf");
                    if (conf.isEmpty()) throw new RuntimeException("Нет профилей AmneziaWG");
                    RustCore.nativeSaveProfile(selName, conf);
                    JSONObject meta = new JSONObject(Core.parseAwgConfigJSON(selName, conf));
                    String rawEp = meta.optString("endpoint", "");
                    mtu = meta.optInt("mtu", 1280);
                    if (mtu < 1200 || mtu > 1500) mtu = 1280;
                    ep = rawEp;
                    try { ep = Core.resolveEndpoint(rawEp); } catch (Throwable ignored) {}
                    Core.startAWGNetstack(selName, conf, ep, protector);
                    if (!Core.isRunning()) throw new RuntimeException("AWG не запустился");
                    label = selName.replace(".conf", "");
                    awgOk = true;
                    awgActive = true;
                }
                if (!awgOk) {
                    throw lastErr != null ? lastErr : new RuntimeException("Не удалось подключить AmneziaWG");
                }
            }

            String prefAi = "manual".equals(s.optString("ai_dns_mode", "auto"))
                ? s.optString("ai_dns_provider", "") : "";
            Core.setAIConfig(s.optBoolean("ai_plain_first", true), prefAi);

            setStage(myGen, "Создание TUN…");
            Builder b = new Builder()
                .setSession("Bypass Tunnel Rust")
                .setMtu(mtu)
                .setBlocking(true)
                .addAddress("10.0.0.2", 24)
                .addDnsServer("10.0.0.1");
            applyRoutes(b, s.optBoolean("bypass_lan", true));
            try { b.addDisallowedApplication(getPackageName()); } catch (Throwable ignored) {}
            if (!"whitelist".equals(s.optString("filter_mode", "blacklist"))) {
                java.util.Set<String> aiSet = new java.util.HashSet<>();
                if (s.optBoolean("enable_ai", true)) {
                    for (String pkg : splitPkgs(s.optString("ai_apps", ""))) aiSet.add(pkg);
                }
                for (String pkg : splitPkgs(s.optString("blacklist_apps", ""))) {
                    if (!pkg.equals(getPackageName()) && !aiSet.contains(pkg)) {
                        try { b.addDisallowedApplication(pkg); } catch (Throwable ignored) {}
                    }
                }
            }

            // Atomic check + establish + startRouter so stopTunnel() cannot race with TUN creation.
            synchronized (sCoreLock) {
                if (myGen != sGen.get() || !sDesiredOn) {
                    try { Core.stop(); } catch (Throwable ignored) {}
                    return;
                }
                ParcelFileDescriptor pfd = b.establish();
                if (pfd == null) throw new RuntimeException("Не удалось создать TUN-интерфейс (нет разрешения VPN?)");
                setStage(myGen, "Запуск роутера…");
                try {
                    Core.startRouter(pfd.detachFd(), mtu, upstreamDns, protector, buildAppResolver());
                } catch (Throwable e) {
                    try { Core.stop(); } catch (Throwable ignored) {}
                    throw e;
                }
            }

            String warnText = warnings.isEmpty() ? "" : joinStr(warnings, " · ");
            synchronized (sStateLock) {
                if (myGen != sGen.get() || !sDesiredOn) {
                    return;
                }
                sLabel = label;
                sEndpoint = ep;
                sAiDns = Core.activeAIDNSProvider();
                sError = warnText;
                sRunning = true;
                sConnecting = false;
            }
            notifyState();
            updateNotif(warnText.isEmpty() ? ("Подключено: " + label) : ("Подключено (⚠ " + warnText + ")"));
            startHealthLoop(myGen, awgActive);
        } catch (Throwable e) {
            stopCoreIfStaleOrFailed(myGen);
            boolean doRetry = false;
            String errText = shortErr(e);
            synchronized (sStateLock) {
                if (myGen != sGen.get()) return;
                sError = errText;
                sRunning = false;
                if (sDesiredOn) {
                    sConnecting = true;
                    doRetry = true;
                } else {
                    sConnecting = false;
                }
            }
            notifyState();
            if (doRetry) {
                scheduleRetry(myGen, attempt + 1);
            } else {
                updateNotif("Ошибка: " + errText);
            }
        }
    }

    private static String shortErr(Throwable e) {
        String m = e != null ? e.getMessage() : null;
        return (m != null && !m.trim().isEmpty()) ? m.trim() : (e != null ? e.toString() : "Ошибка");
    }

    private static String joinStr(java.util.List<String> list, String sep) {
        StringBuilder sb = new StringBuilder();
        for (int i = 0; i < list.size(); i++) {
            if (i > 0) sb.append(sep);
            sb.append(list.get(i));
        }
        return sb.toString();
    }

    private static void applyRoutes(Builder b, boolean bypassLan) {
        if (!bypassLan) {
            b.addRoute("0.0.0.0", 0);
            return;
        }
        long next = 0L;
        for (long[] ex : LAN_EXCLUDED) {
            if (next < ex[0]) addRange(b, next, ex[0] - 1L);
            if (ex[1] + 1L > next) next = ex[1] + 1L;
        }
        if (next <= 0xFFFFFFFFL) addRange(b, next, 0xFFFFFFFFL);
    }

    private static void addRange(Builder b, long start, long end) {
        long cur = start;
        while (cur <= end) {
            int lowBit = cur == 0L ? 32 : Long.numberOfTrailingZeros(cur);
            int prefix = 32 - lowBit;
            while (prefix < 32) {
                long size = 1L << (32 - prefix);
                if (cur + size - 1L <= end) break;
                prefix++;
            }
            String ip = ((cur >>> 24) & 0xFF) + "." + ((cur >>> 16) & 0xFF) + "." +
                        ((cur >>> 8) & 0xFF) + "." + (cur & 0xFF);
            b.addRoute(ip, prefix);
            cur += 1L << (32 - prefix);
        }
    }

    private void ensureChannel() {
        if (Build.VERSION.SDK_INT >= 26) {
            NotificationManager nm = getSystemService(NotificationManager.class);
            if (nm != null && nm.getNotificationChannel(CH_ID) == null) {
                NotificationChannel ch = new NotificationChannel(CH_ID, "Bypass Tunnel Rust", NotificationManager.IMPORTANCE_LOW);
                nm.createNotificationChannel(ch);
            }
        }
    }

    private Notification buildNotif(String text) {
        ensureChannel();
        PendingIntent openPi = PendingIntent.getActivity(
            this, 0, new Intent(this, MainActivity.class),
            PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT
        );
        PendingIntent stopPi = PendingIntent.getService(
            this, 1, new Intent(this, RustVpnService.class).setAction(ACTION_STOP),
            PendingIntent.FLAG_IMMUTABLE | PendingIntent.FLAG_UPDATE_CURRENT
        );
        Notification.Builder nb = Build.VERSION.SDK_INT >= 26
            ? new Notification.Builder(this, CH_ID)
            : new Notification.Builder(this);
        return nb.setContentTitle("Bypass Tunnel Rust")
            .setContentText(text)
            .setSmallIcon(android.R.drawable.stat_sys_warning)
            .setContentIntent(openPi)
            .addAction(0, "Отключить", stopPi)
            .setOngoing(true)
            .build();
    }

    private void updateNotif(String text) {
        NotificationManager nm = getSystemService(NotificationManager.class);
        if (nm != null) nm.notify(NOTIF_ID, buildNotif(text));
    }

    private String getOrCreateTgSecret() {
        android.content.SharedPreferences p = getSharedPreferences("rust_vpn", MODE_PRIVATE);
        String sec = p.getString("tg_secret", "");
        if (sec != null && sec.length() == 32) return sec;
        byte[] buf = new byte[16];
        new java.security.SecureRandom().nextBytes(buf);
        StringBuilder sb = new StringBuilder(32);
        for (byte b : buf) sb.append(String.format("%02x", b));
        sec = sb.toString();
        p.edit().putString("tg_secret", sec).apply();
        return sec;
    }

    public static int importZipStream(java.io.InputStream raw, boolean filterStandardDns) {
        int count = 0;
        try (java.util.zip.ZipInputStream zis = new java.util.zip.ZipInputStream(new java.io.BufferedInputStream(raw))) {
            java.util.zip.ZipEntry entry;
            byte[] buf = new byte[4096];
            while ((entry = zis.getNextEntry()) != null) {
                if (entry.isDirectory()) continue;
                String name = entry.getName();
                int slash = Math.max(name.lastIndexOf('/'), name.lastIndexOf('\\'));
                if (slash >= 0) name = name.substring(slash + 1);
                if (!name.toLowerCase(java.util.Locale.ROOT).endsWith(".conf")) continue;
                if (filterStandardDns) {
                    String lower = name.toLowerCase(java.util.Locale.ROOT);
                    if (!lower.contains("_1111") && !lower.contains("_8888")) continue;
                }
                java.io.ByteArrayOutputStream out = new java.io.ByteArrayOutputStream();
                int n;
                while ((n = zis.read(buf)) > 0) out.write(buf, 0, n);
                String text = new String(out.toByteArray(), java.nio.charset.StandardCharsets.UTF_8);
                if (!text.contains("[Interface]") || !text.contains("[Peer]")) continue;
                String saved = RustCore.nativeSaveProfile(name, text);
                if (saved != null && !saved.isEmpty()) count++;
            }
        } catch (Throwable ignored) {}
        return count;
    }

    public static int ensureBaseProfiles(android.content.Context ctx) {
        try {
            JSONObject resp = new JSONObject(RustCore.nativeHandleCmd("list_profiles", "{}"));
            JSONArray arr = resp.optBoolean("ok", false)
                ? resp.optJSONObject("data").optJSONArray("profiles")
                : null;
            if (arr != null && arr.length() > 0) return 0;
            try (java.io.InputStream is = ctx.getAssets().open("awg-configs-base.zip")) {
                return importZipStream(is, true);
            }
        } catch (Throwable ignored) {
            return 0;
        }
    }

    private static java.util.List<String> splitPkgs(String raw) {
        java.util.List<String> out = new java.util.ArrayList<>();
        if (raw == null || raw.trim().isEmpty()) return out;
        for (String part : raw.split("[,;\\s\\n\\r]+")) {
            String p = part.trim();
            if (!p.isEmpty()) out.add(p);
        }
        return out;
    }
}
