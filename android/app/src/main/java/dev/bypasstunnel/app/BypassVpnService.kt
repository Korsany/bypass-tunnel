package dev.bypasstunnel.app

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.net.VpnService
import android.os.Build
import android.os.PowerManager
import androidx.core.app.NotificationCompat
import core.AppResolver
import core.Core
import core.Protector
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.isActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.sync.Mutex
import kotlinx.coroutines.sync.withLock
import kotlinx.coroutines.withTimeoutOrNull
import org.json.JSONObject
import java.io.File
import java.net.InetSocketAddress
import java.util.concurrent.atomic.AtomicBoolean
import java.util.concurrent.atomic.AtomicLong

sealed interface TunnelState {
    data object Idle : TunnelState
    data class Connecting(val label: String) : TunnelState
    data class Connected(
        val label: String,
        val endpoint: String,
        val awgActive: Boolean,
        val dohActive: Boolean,
        val tgwsLink: String,
        val dpiPreset: String,
        val dpiAddr: String,
        val aiDns: String = "",
    ) : TunnelState
    data class Error(val message: String) : TunnelState
}

class BypassVpnService : VpnService() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private var startJob: Job? = null
    private var watchdogJob: Job? = null
    private val watchdogSignal = Channel<Unit>(Channel.CONFLATED)
    private val screenInteractive = AtomicBoolean(true)
    private val hasNetwork = AtomicBoolean(true)
    private val listenersRegistered = AtomicBoolean(false)
    private val activeNetworks = mutableSetOf<Network>()

    private val screenReceiver = object : BroadcastReceiver() {
        override fun onReceive(context: Context?, intent: Intent?) {
            when (intent?.action) {
                Intent.ACTION_SCREEN_OFF -> {
                    screenInteractive.set(false)
                    scope.launch { runCatching { Core.setAWGKeepalivePaused(true) } }
                }
                Intent.ACTION_SCREEN_ON -> {
                    screenInteractive.set(true)
                    scope.launch { runCatching { Core.setAWGKeepalivePaused(false) } }
                    watchdogSignal.trySend(Unit)
                }
            }
        }
    }

    private val networkCallback = object : ConnectivityManager.NetworkCallback() {
        override fun onAvailable(network: Network) {
            val wasOffline = synchronized(activeNetworks) {
                val empty = activeNetworks.isEmpty()
                activeNetworks.add(network)
                empty
            }
            hasNetwork.set(true)
            if (wasOffline) {
                watchdogSignal.trySend(Unit)
            }
        }

        override fun onLost(network: Network) {
            val stillOnline = synchronized(activeNetworks) {
                activeNetworks.remove(network)
                activeNetworks.isNotEmpty()
            }
            hasNetwork.set(stillOnline)
        }
    }

    private fun registerPowerAndNetworkListeners() {
        if (!listenersRegistered.compareAndSet(false, true)) return
        val pm = getSystemService(PowerManager::class.java)
        screenInteractive.set(pm?.isInteractive != false)
        val filter = IntentFilter().apply {
            addAction(Intent.ACTION_SCREEN_OFF)
            addAction(Intent.ACTION_SCREEN_ON)
        }
        runCatching { registerReceiver(screenReceiver, filter) }

        val cm = getSystemService(ConnectivityManager::class.java)
        if (cm != null) {
            runCatching {
                val req = NetworkRequest.Builder()
                    .addCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET)
                    .addCapability(NetworkCapabilities.NET_CAPABILITY_NOT_VPN)
                    .build()
                cm.registerNetworkCallback(req, networkCallback)
            }
        }
    }

    private fun unregisterPowerAndNetworkListeners() {
        if (!listenersRegistered.compareAndSet(true, false)) return
        runCatching { unregisterReceiver(screenReceiver) }
        val cm = getSystemService(ConnectivityManager::class.java)
        if (cm != null) {
            runCatching { cm.unregisterNetworkCallback(networkCallback) }
        }
        synchronized(activeNetworks) { activeNetworks.clear() }
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_STOP -> {
                stopAllInstant()
                return START_NOT_STICKY
            }

            ACTION_START -> {
                val sourcePath = intent.getStringExtra(EXTRA_SOURCE_PATH)
                val profileName = intent.getStringExtra(EXTRA_PROFILE_NAME).orEmpty()
                val isZip = intent.getBooleanExtra(EXTRA_IS_ZIP, false)
                val myGen = sessionGen.incrementAndGet()
                startJob?.cancel()
                watchdogJob?.cancel()
                registerPowerAndNetworkListeners()
                _state.value = TunnelState.Connecting(profileName.ifBlank { "Подключение…" })
                BypassWidgets.updateAll(this, _state.value)
                startForeground(NOTIFICATION_ID, buildNotification(getString(R.string.status_connecting)))
                startJob = scope.launch {
                    startAll(myGen, sourcePath, isZip, profileName)
                }
                return START_STICKY
            }

            else -> return START_NOT_STICKY
        }
    }

    private fun isStale(myGen: Long): Boolean = sessionGen.get() != myGen

    /** Serializes short engine mutations. A stale session can no longer touch the core. */
    private suspend fun <T> withCore(myGen: Long, block: () -> T): T = coreLock.withLock {
        if (isStale(myGen)) throw CancellationException("stale session")
        block()
    }

    private fun publishState(newState: TunnelState) {
        _state.value = newState
        BypassWidgets.updateAll(this, newState)
    }

    private suspend fun startAll(myGen: Long, sourcePath: String?, isZip: Boolean, profileName: String) {
        try {
            withCore(myGen) { runCatching { Core.stop() } }
            val settingsStore = SettingsStore(this)
            val settings = settingsStore.load()
            val protector = Protector { fd -> protect(fd.toInt()) }

            // Check per-network cached verified ciadpi strategies (physical network key, VPN ignored).
            val netKey = DpiNetworkCache.currentNetworkKey(this)
            val cachedYtDpi = DpiNetworkCache.getStrategy(settingsStore, netKey, "youtube")
            val cachedDcDpi = DpiNetworkCache.getStrategy(settingsStore, netKey, "discord")
            val shouldStartDpi = settings.enableDpi || !settings.enableAwg
            val dpiPresetToStart = when {
                !shouldStartDpi -> ""
                cachedYtDpi.isNotBlank() && cachedYtDpi == cachedDcDpi -> cachedYtDpi
                settings.dpiPresetOrArgs.isNotBlank() -> settings.dpiPresetOrArgs
                cachedYtDpi.isNotBlank() -> cachedYtDpi
                cachedDcDpi.isNotBlank() -> cachedDcDpi
                else -> "auto_chain"
            }

            // Apply routing policy first (including global blacklist/whitelist and AI lists).
            val basePolicyJson = if (settings.routingMode == "custom" && settings.customPolicyJson.isNotBlank()) {
                settings.customPolicyJson
            } else {
                Core.getPolicyJSON(settings.routingMode)
            }
            // Only assign action "dpi" to a service if ciadpi is active for it (or AWG is disabled).
            val policyJson = applyCachedDpiToPolicy(
                settings.buildPolicyJson(basePolicyJson),
                cachedYtDpi,
                cachedDcDpi,
                dpiPresetToStart,
                manualDpi = settings.enableDpi,
                awgEnabled = settings.enableAwg,
            )
            withCore(myGen) {
                Core.setPolicyJSON(policyJson)
                Core.setExternalSOCKS(settings.extSocksAddr, settings.extSocksMode)
            }

            val label = if (settings.enableAwg && profileName.isNotBlank()) profileName else settings.routingMode
            if (isStale(myGen)) return
            _state.value = TunnelState.Connecting(label)

            // Start auxiliary local services using protected outbound sockets.
            var dohActive = false
            if (settings.enableDoh) {
                withCore(myGen) { Core.startDoH("127.0.0.1:5335", settings.dohEndpoints, protector) }
                dohActive = Core.isDoHRunning()
            }

            var tgwsLink = ""
            if (settings.enableTgws) {
                val secret = settingsStore.getOrCreateTgwsSecret()
                tgwsLink = withCore(myGen) {
                    Core.startTGWS(settings.tgwsAddr, secret, settings.tgwsCfWorkers, protector)
                }
            }

            var dpiActivePreset = ""
            var dpiActiveAddr = ""
            if (shouldStartDpi && dpiPresetToStart.isNotBlank()) {
                withCore(myGen) {
                    // No protect(fd) here: the app is outside its own VPN, and a failed
                    // protect call would fail the connection.
                    Core.startDPI(settings.dpiAddr, dpiPresetToStart, cacheDir.absolutePath, null)
                }
                dpiActivePreset = Core.dpiActivePreset()
                dpiActiveAddr = Core.dpiListenAddr()
            }
            if (isStale(myGen)) return

            // Start AmneziaWG over in-memory gVisor netstack when enabled.
            var awgActive = false
            var resolvedEndpoint = ""
            var activeProfileLabel = profileName
            var activeProfile: AwgProfile? = null
            var mtu = DEFAULT_MTU
            var upstreamDns = "1.1.1.1:53"

            if (settings.enableAwg) {
                val profileStore = ProfileStore(this)
                if (!settingsStore.isFirstLaunchDone()) {
                    // Generate personal WARP keys on first launch; import filtered built-in base as reserve.
                    runCatching {
                        val json = Core.generateWarpConfigJSON("awg2", "1111", false, protector)
                        val obj = JSONObject(json)
                        profileStore.saveGeneratedConf(obj.getString("name"), obj.getString("config"))
                    }
                    runCatching {
                        profileStore.importFromAsset(this, "awg-configs-base.zip")
                    }
                    settingsStore.markFirstLaunchDone()
                }
                if (isStale(myGen)) return

                val candidates = buildAwgCandidates(profileStore, sourcePath, isZip, profileName, settings.awgAutoSelect)
                var lastErr: Exception? = null
                for ((idx, cand) in candidates.withIndex()) {
                    if (isStale(myGen)) return
                    try {
                        val started = startSingleAwgProfile(myGen, cand, protector)
                        var exitLoc = ""
                        if (settings.awgCheckLoc && settings.awgAutoSelect && candidates.size > 1) {
                            val trace = runCatching { org.json.JSONObject(Core.probeAWGTraceJSON(5000)) }.getOrNull()
                            val ok = trace?.optBoolean("ok", false) == true
                            val loc = trace?.optString("loc").orEmpty()
                            if (!ok && idx < candidates.lastIndex) {
                                error(trace?.optString("error").orEmpty().ifBlank { "trace failed" })
                            }
                            if (ok && loc == "RU" && idx < candidates.lastIndex) {
                                error("exit loc=RU")
                            }
                            exitLoc = loc
                        } else if (settings.awgCheckLoc) {
                            val trace = runCatching { org.json.JSONObject(Core.probeAWGTraceJSON(3500)) }.getOrNull()
                            if (trace?.optBoolean("ok", false) == true) {
                                exitLoc = trace.optString("loc").orEmpty()
                            }
                        }
                        awgActive = true
                        resolvedEndpoint = started.first
                        mtu = started.second
                        upstreamDns = started.third
                        activeProfileLabel = if (exitLoc.isNotBlank()) "${cand.displayName()} ($exitLoc)" else cand.displayName()
                        activeProfile = cand
                        profileStore.selectProfile(cand)
                        if (!screenInteractive.get()) {
                            runCatching { Core.setAWGKeepalivePaused(true) }
                        }
                        break
                    } catch (e: CancellationException) {
                        throw e
                    } catch (e: Exception) {
                        lastErr = e
                        if (!settings.awgAutoSelect) throw e
                    }
                }
                if (!awgActive && lastErr != null) {
                    throw lastErr
                }
            } else if (!dohActive && tgwsLink.isEmpty() && dpiActivePreset.isEmpty() &&
                !(settings.extSocksAddr.isNotBlank() && settings.extSocksMode != "off")
            ) {
                error("Включите хотя бы один модуль (AWG, DoH, tg-ws-proxy, ciadpi или внешний SOCKS5)")
            }
            if (isStale(myGen)) return

            // Establish a single Android TUN interface feeding our unified gVisor router.
            val builder = Builder()
                .setSession(activeProfileLabel.ifBlank { "Bypass Tunnel" })
                .setMtu(mtu)
                .setBlocking(true)
                .addAddress("10.0.0.2", 24)
                .addDnsServer("10.0.0.1")
            applyVpnRoutes(builder, settings.bypassLan)

            // Prevent routing loops for our own app sockets (protected direct, DoH, tg-ws-proxy, ciadpi).
            runCatching { builder.addDisallowedApplication(packageName) }

            // Stage 2: Exclude blacklisted apps via addDisallowedApplication,
            // EXCEPT apps in the AI list when AI-fix is enabled (they MUST go through TUN for smart AI DNS).
            if (settings.filterMode != "whitelist") {
                val aiApps = if (settings.enableAi) settings.parsedAiApps() else emptySet()
                for (pkg in settings.parsedBlacklistApps()) {
                    if (pkg != packageName && pkg !in aiApps) {
                        runCatching { builder.addDisallowedApplication(pkg) }
                    }
                }
            }

            val cm = getSystemService(ConnectivityManager::class.java)
            val appResolver = AppResolver { proto, srcIP, srcPort, dstIP, dstPort ->
                resolvePackageName(cm, proto.toInt(), srcIP, srcPort.toInt(), dstIP, dstPort.toInt())
            }
            // establish + startRouter are one step: stop can't slip in between and leak the TUN fd.
            val preferredAiDns = if (settings.aiDnsMode == "manual") settings.aiDnsProvider else ""
            withCore(myGen) {
                Core.setAIConfig(settings.aiPlainFirst, preferredAiDns)
                val pfd = builder.establish() ?: error("Не удалось создать TUN-интерфейс")
                Core.startRouter(pfd.detachFd().toLong(), mtu.toLong(), upstreamDns, protector, appResolver)
            }

            val finalLabel = if (awgActive && activeProfileLabel.isNotBlank()) activeProfileLabel else label
            if (isStale(myGen)) return
            updateNotification("${getString(R.string.status_connected)}: $finalLabel")
            publishState(
                TunnelState.Connected(
                    label = finalLabel,
                    endpoint = resolvedEndpoint,
                    awgActive = awgActive,
                    dohActive = dohActive,
                    tgwsLink = tgwsLink,
                    dpiPreset = dpiActivePreset,
                    dpiAddr = dpiActiveAddr,
                    aiDns = Core.activeAIDNSProvider(),
                )
            )

            // Event-driven runtime watchdog: pauses on screen off / offline, checks local handshake age first.
            if (awgActive && settings.awgAutoSelect) {
                startAwgWatchdog(myGen, protector, activeProfile, dohActive, tgwsLink, dpiActivePreset, dpiActiveAddr)
            }
        } catch (e: Exception) {
            if (isStale(myGen)) return
            watchdogJob?.cancel()
            coreLock.withLock { if (!isStale(myGen)) runCatching { Core.stop() } }
            if (isStale(myGen)) return
            publishState(TunnelState.Error(e.message ?: e.javaClass.simpleName))
            stopForeground(STOP_FOREGROUND_REMOVE)
            stopSelf()
        }
    }

    private suspend fun startSingleAwgProfile(myGen: Long, cand: AwgProfile, protector: Protector): Triple<String, Int, String> {
        val file = File(cand.sourcePath)
        if (!file.exists()) error("Файл профиля не найден: ${cand.sourcePath}")
        val confText = if (cand.isZip) null else file.readText()
        val infoJson = if (cand.isZip) {
            Core.readProfileFromZip(cand.sourcePath, cand.name)
        } else {
            Core.parseAwgConfigJSON(cand.name, confText!!)
        }
        val info = JSONObject(infoJson)
        val ep = resolveEndpointSafe(info.getString("endpoint"))
        val candMtu = info.optInt("mtu", 0).let { if (it in 576..9000) it else DEFAULT_MTU }
        var candDns = "1.1.1.1:53"
        val dns = info.optJSONArray("dns")
        if (dns != null && dns.length() > 0) {
            val firstDns = dns.optString(0).trim()
            if (firstDns.isNotEmpty()) {
                candDns = if (firstDns.contains(':')) "[$firstDns]:53" else "$firstDns:53"
            }
        }
        withCore(myGen) {
            if (cand.isZip) {
                Core.startAWGNetstackFromZip(cand.sourcePath, cand.name, ep, protector)
            } else {
                Core.startAWGNetstack(cand.name, confText!!, ep, protector)
            }
            if (!Core.isRunning()) error("AWG не запустился: ${cand.displayName()}")
        }
        return Triple(ep, candMtu, candDns)
    }

    private fun startAwgWatchdog(
        myGen: Long,
        protector: Protector,
        initialProfile: AwgProfile?,
        dohActive: Boolean,
        tgwsLink: String,
        dpiPreset: String,
        dpiAddr: String,
    ) {
        watchdogJob?.cancel()
        watchdogJob = scope.launch {
            var currentKey = initialProfile?.let { "${it.sourcePath}::${it.name}" }
            var failures = 0
            var backoffMs = WATCHDOG_FAIL_BASE_MS
            // Brief initial check without delaying button state transition.
            delay(1500)
            while (isActive && !isStale(myGen) && Core.isRouterRunning()) {
                // Pause completely while screen is off or underlying network is down (0% CPU, 0 radio wakes).
                if (!screenInteractive.get() || !hasNetwork.get()) {
                    watchdogSignal.receive()
                    continue
                }

                // Prefer local UAPI handshake age (0 network traffic) before sending any HTTPS probe.
                val hsAge = runCatching { Core.awgHandshakeAgeSec() }.getOrDefault(-1L)
                val ok = if (hsAge in 0L until HANDSHAKE_FRESH_SEC) {
                    true
                } else {
                    runCatching { Core.checkAWGHealth(6000) }.isSuccess
                }
                if (isStale(myGen)) break
                if (ok) {
                    failures = 0
                    backoffMs = WATCHDOG_FAIL_BASE_MS
                    withTimeoutOrNull(WATCHDOG_HEALTHY_INTERVAL_MS) { watchdogSignal.receive() }
                    continue
                }
                failures++
                if (failures < 2) {
                    withTimeoutOrNull(5_000L) { watchdogSignal.receive() }
                    continue
                }
                failures = 0

                if (!screenInteractive.get() || !hasNetwork.get()) continue

                val profileStore = ProfileStore(this@BypassVpnService)
                val all = profileStore.listAll()
                ProfilePicker.measurePings(all, force = true)
                val sorted = ProfilePicker.sortByLowestPing(all)
                val nextCandidates = sorted.filter { "${it.sourcePath}::${it.name}" != currentKey }
                var switchedAny = false
                for (cand in nextCandidates) {
                    if (!isActive || isStale(myGen) || !Core.isRouterRunning() || !hasNetwork.get()) break
                    val switched = runCatching {
                        val (ep, _, _) = startSingleAwgProfile(myGen, cand, protector)
                        Core.checkAWGHealth(7000)
                        if (isStale(myGen)) return@runCatching
                        if (!screenInteractive.get()) {
                            runCatching { Core.setAWGKeepalivePaused(true) }
                        }
                        profileStore.selectProfile(cand)
                        currentKey = "${cand.sourcePath}::${cand.name}"
                        updateNotification("${getString(R.string.status_connected)}: ${cand.displayName()}")
                        publishState(
                            TunnelState.Connected(
                                label = cand.displayName(),
                                endpoint = ep,
                                awgActive = true,
                                dohActive = dohActive,
                                tgwsLink = tgwsLink,
                                dpiPreset = dpiPreset,
                                dpiAddr = dpiAddr,
                                aiDns = Core.activeAIDNSProvider(),
                            )
                        )
                    }.isSuccess
                    if (switched) {
                        switchedAny = true
                        break
                    }
                }
                if (switchedAny) {
                    backoffMs = WATCHDOG_FAIL_BASE_MS
                    withTimeoutOrNull(WATCHDOG_HEALTHY_INTERVAL_MS) { watchdogSignal.receive() }
                } else {
                    withTimeoutOrNull(backoffMs) { watchdogSignal.receive() }
                    backoffMs = (backoffMs * 2).coerceAtMost(WATCHDOG_FAIL_MAX_MS)
                }
            }
        }
    }

    private fun applyCachedDpiToPolicy(
        policyJson: String,
        ytPreset: String,
        dcPreset: String,
        activeDpiPreset: String,
        manualDpi: Boolean,
        awgEnabled: Boolean,
    ): String {
        if (activeDpiPreset.isBlank()) return policyJson
        return runCatching {
            val obj = JSONObject(policyJson)
            val services = obj.optJSONArray("services") ?: return policyJson
            for (i in 0 until services.length()) {
                val svc = services.getJSONObject(i)
                when (svc.optString("id")) {
                    // Use ciadpi when cached preset matches, OR when user explicitly enabled DPI
                    // without a conflicting cached strategy, OR when AWG is disabled (never drop naked to direct).
                    "youtube" -> if (
                        (ytPreset.isNotBlank() && ytPreset == activeDpiPreset) ||
                        (manualDpi && ytPreset.isBlank()) ||
                        !awgEnabled
                    ) {
                        svc.put("action", "dpi")
                    }
                    "discord" -> if (
                        (dcPreset.isNotBlank() && dcPreset == activeDpiPreset) ||
                        (manualDpi && dcPreset.isBlank()) ||
                        !awgEnabled
                    ) {
                        svc.put("action", "dpi")
                    }
                }
            }
            obj.toString()
        }.getOrDefault(policyJson)
    }

    private suspend fun buildAwgCandidates(
        profileStore: ProfileStore,
        sourcePath: String?,
        isZip: Boolean,
        profileName: String,
        autoSelect: Boolean,
    ): List<AwgProfile> {
        val all = profileStore.listAll()
        if (all.isEmpty()) return emptyList()
        if (!autoSelect) {
            val requested = if (!sourcePath.isNullOrBlank()) {
                all.firstOrNull { it.sourcePath == sourcePath && (!isZip || it.name == profileName) }
            } else {
                profileStore.selectedProfile(all)
            }
            return listOfNotNull(requested ?: all.firstOrNull())
        }
        // Auto-select: measure missing/stale pings in parallel, then pick strictly lowest ping.
        ProfilePicker.measurePings(all)
        return ProfilePicker.sortByLowestPing(all)
    }

    private fun resolvePackageName(
        cm: ConnectivityManager?,
        proto: Int,
        srcIP: String,
        srcPort: Int,
        dstIP: String,
        dstPort: Int,
    ): String {
        if (Build.VERSION.SDK_INT < Build.VERSION_CODES.Q || cm == null) return ""
        return runCatching {
            val uid = cm.getConnectionOwnerUid(
                proto,
                InetSocketAddress(srcIP, srcPort),
                InetSocketAddress(dstIP, dstPort),
            )
            if (uid <= 0) return ""
            val pkgs = packageManager.getPackagesForUid(uid)
            if (!pkgs.isNullOrEmpty()) pkgs[0] else "uid:$uid"
        }.getOrDefault("")
    }

    private fun resolveEndpointSafe(rawEndpoint: String): String {
        runCatching { return Core.resolveEndpoint(rawEndpoint) }
        val colon = rawEndpoint.lastIndexOf(':')
        if (colon > 0) {
            val host = rawEndpoint.substring(0, colon)
            val port = rawEndpoint.substring(colon + 1)
            val ip = Core.resolveDoH(host)
            return "$ip:$port"
        }
        error("Не удалось разрешить endpoint: $rawEndpoint")
    }

    private fun stopAllInstant() {
        val stopGen = sessionGen.incrementAndGet()
        startJob?.cancel()
        watchdogJob?.cancel()
        unregisterPowerAndNetworkListeners()
        publishState(TunnelState.Idle)
        stopForeground(STOP_FOREGROUND_REMOVE)
        scope.launch {
            coreLock.withLock {
                if (!isStale(stopGen)) {
                    runCatching { Core.setAWGKeepalivePaused(false) }
                    runCatching { Core.stop() }
                }
            }
            if (!isStale(stopGen)) stopSelf()
        }
    }

    override fun onRevoke() {
        stopAllInstant()
        super.onRevoke()
    }

    override fun onDestroy() {
        val destroyGen = sessionGen.incrementAndGet()
        startJob?.cancel()
        watchdogJob?.cancel()
        unregisterPowerAndNetworkListeners()
        publishState(TunnelState.Idle)
        CoroutineScope(Dispatchers.IO).launch {
            coreLock.withLock {
                if (sessionGen.get() == destroyGen) {
                    runCatching { Core.setAWGKeepalivePaused(false) }
                    runCatching { Core.stop() }
                }
            }
        }
        scope.cancel()
        super.onDestroy()
    }

    private fun ensureChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val nm = getSystemService(NotificationManager::class.java)
            nm.createNotificationChannel(
                NotificationChannel(
                    CHANNEL_ID,
                    getString(R.string.notif_channel_name),
                    NotificationManager.IMPORTANCE_LOW,
                )
            )
        }
    }

    private fun buildNotification(text: String): Notification {
        ensureChannel()
        val openIntent = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        val stopIntent = PendingIntent.getService(
            this,
            1,
            Intent(this, BypassVpnService::class.java).apply { action = ACTION_STOP },
            PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
        )
        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setSmallIcon(R.drawable.ic_shield)
            .setContentTitle(getString(R.string.notif_title))
            .setContentText(text)
            .setContentIntent(openIntent)
            .setOngoing(true)
            .addAction(0, getString(R.string.action_disconnect), stopIntent)
            .build()
    }

    private fun updateNotification(text: String) {
        getSystemService(NotificationManager::class.java).notify(NOTIFICATION_ID, buildNotification(text))
    }

    companion object {
        // Shared across service instances: the Go core is process-global.
        private val coreLock = Mutex()
        private val sessionGen = AtomicLong(0)

        const val ACTION_START = "dev.bypasstunnel.app.action.START"
        const val ACTION_STOP = "dev.bypasstunnel.app.action.STOP"
        const val EXTRA_SOURCE_PATH = "source_path"
        const val EXTRA_PROFILE_NAME = "profile_name"
        const val EXTRA_IS_ZIP = "is_zip"

        private const val CHANNEL_ID = "bypass_tunnel_status"
        private const val NOTIFICATION_ID = 1001
        private const val DEFAULT_MTU = 1280
        private const val WATCHDOG_HEALTHY_INTERVAL_MS = 120_000L
        private const val WATCHDOG_FAIL_BASE_MS = 30_000L
        private const val WATCHDOG_FAIL_MAX_MS = 300_000L
        private const val HANDSHAKE_FRESH_SEC = 150L

        private val _state = MutableStateFlow<TunnelState>(TunnelState.Idle)
        val state: StateFlow<TunnelState> = _state.asStateFlow()

        fun start(context: Context, profile: AwgProfile?) {
            val intent = Intent(context, BypassVpnService::class.java).apply {
                action = ACTION_START
                if (profile != null) {
                    putExtra(EXTRA_SOURCE_PATH, profile.sourcePath)
                    putExtra(EXTRA_PROFILE_NAME, profile.name)
                    putExtra(EXTRA_IS_ZIP, profile.isZip)
                }
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                context.startForegroundService(intent)
            } else {
                context.startService(intent)
            }
        }

        fun stop(context: Context) {
            context.startService(Intent(context, BypassVpnService::class.java).apply { action = ACTION_STOP })
        }

        // Non-overlapping IPv4 ranges excluded when bypassLan is enabled.
        // 10.0.0.0/24 stays routed into TUN so the virtual address (10.0.0.2) and DNS (10.0.0.1) work.
        private val LAN_EXCLUDED_RANGES: List<LongRange> = listOf(
            0x00000000L..0x00FFFFFFL, // 0.0.0.0/8
            0x0A000100L..0x0AFFFFFFL, // 10.0.0.0/8 minus 10.0.0.0/24
            0x64400000L..0x647FFFFFL, // 100.64.0.0/10 (CGNAT / Tailscale)
            0x7F000000L..0x7FFFFFFFL, // 127.0.0.0/8 (loopback)
            0xA9FE0000L..0xA9FEFFFFL, // 169.254.0.0/16 (link-local)
            0xAC100000L..0xAC1FFFFFL, // 172.16.0.0/12
            0xC0A80000L..0xC0A8FFFFL, // 192.168.0.0/16
            0xE0000000L..0xFFFFFFFFL, // 224.0.0.0/3 (multicast + reserved/broadcast)
        )

        private fun applyVpnRoutes(builder: Builder, bypassLan: Boolean) {
            if (!bypassLan) {
                builder.addRoute("0.0.0.0", 0)
                return
            }
            var next = 0L
            for (ex in LAN_EXCLUDED_RANGES) {
                if (next < ex.first) addRangeRoutes(builder, next, ex.first - 1L)
                if (ex.last + 1L > next) next = ex.last + 1L
            }
            if (next <= 0xFFFFFFFFL) addRangeRoutes(builder, next, 0xFFFFFFFFL)
        }

        private fun addRangeRoutes(builder: Builder, start: Long, end: Long) {
            var cur = start
            while (cur <= end) {
                val lowBit = if (cur == 0L) 32 else java.lang.Long.numberOfTrailingZeros(cur)
                var prefix = 32 - lowBit
                while (prefix < 32) {
                    val size = 1L shl (32 - prefix)
                    if (cur + size - 1L <= end) break
                    prefix++
                }
                val ip = "${(cur ushr 24) and 0xFF}.${(cur ushr 16) and 0xFF}.${(cur ushr 8) and 0xFF}.${cur and 0xFF}"
                builder.addRoute(ip, prefix)
                cur += 1L shl (32 - prefix)
            }
        }
    }
}
