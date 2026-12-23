package dev.bypasstunnel.app

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.content.Context
import android.content.Intent
import android.net.VpnService
import android.os.Build
import android.os.ParcelFileDescriptor
import androidx.core.app.NotificationCompat
import core.Core
import core.Protector
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import kotlinx.coroutines.launch
import java.io.File

sealed interface TunnelState {
    data object Idle : TunnelState
    data class Connecting(val profileName: String) : TunnelState
    data class Connected(val profileName: String, val endpoint: String) : TunnelState
    data class Error(val message: String) : TunnelState
}

class BypassVpnService : VpnService() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.IO)
    private var tunInterface: ParcelFileDescriptor? = null

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        when (intent?.action) {
            ACTION_STOP -> {
                stopTunnel()
                stopSelf()
                return START_NOT_STICKY
            }

            ACTION_START -> {
                val sourcePath = intent.getStringExtra(EXTRA_SOURCE_PATH)
                val profileName = intent.getStringExtra(EXTRA_PROFILE_NAME).orEmpty()
                val isZip = intent.getBooleanExtra(EXTRA_IS_ZIP, false)
                if (sourcePath.isNullOrBlank()) {
                    _state.value = TunnelState.Error("Не указан файл профиля")
                    stopSelf()
                    return START_NOT_STICKY
                }
                startForeground(NOTIFICATION_ID, buildNotification(getString(R.string.status_connecting)))
                scope.launch {
                    startTunnel(sourcePath, isZip, profileName)
                }
                return START_STICKY
            }

            else -> return START_NOT_STICKY
        }
    }

    private fun startTunnel(sourcePath: String, isZip: Boolean, profileName: String) {
        try {
            stopCoreOnly()
            _state.value = TunnelState.Connecting(profileName)

            val file = File(sourcePath)
            if (!file.exists()) {
                error("Файл профиля не найден: $sourcePath")
            }

            val confText = if (isZip) null else file.readText()
            val infoJson = if (isZip) {
                Core.readProfileFromZip(sourcePath, profileName)
            } else {
                Core.parseAwgConfigJSON(profileName, confText!!)
            }
            val info = org.json.JSONObject(infoJson)

            // Resolve endpoint before establishing TUN routes to prevent DNS deadlock.
            val rawEndpoint = info.getString("endpoint")
            val resolvedEndpoint = Core.resolveEndpoint(rawEndpoint)

            val mtu = info.optInt("mtu", 0).let { if (it in 576..9000) it else DEFAULT_MTU }
            val builder = Builder()
                .setSession(profileName.ifBlank { "Bypass Tunnel" })
                .setMtu(mtu)
                .setBlocking(false)

            val addresses = info.optJSONArray("address")
            if (addresses == null || addresses.length() == 0) {
                error("В профиле отсутствует Interface.Address")
            }
            for (i in 0 until addresses.length()) {
                val (ip, prefix) = parseCidr(addresses.getString(i))
                builder.addAddress(ip, prefix)
            }

            val dns = info.optJSONArray("dns")
            if (dns != null) {
                for (i in 0 until dns.length()) {
                    val server = dns.optString(i).trim()
                    if (server.isNotEmpty()) builder.addDnsServer(server)
                }
            }

            val routes = info.optJSONArray("routes")
            if (routes != null && routes.length() > 0) {
                for (i in 0 until routes.length()) {
                    val (netIp, prefix) = parseCidr(routes.getString(i))
                    builder.addRoute(netIp, prefix)
                }
            } else {
                builder.addRoute("0.0.0.0", 0)
            }

            val pfd = builder.establish() ?: error("Не удалось создать TUN-интерфейс")
            val detachedFd = pfd.detachFd().toLong()
            tunInterface = null

            val protector = Protector { fd -> protect(fd.toInt()) }
            if (isZip) {
                Core.startAWGFromZipWithEndpoint(detachedFd, sourcePath, profileName, resolvedEndpoint, protector)
            } else {
                Core.startAWGWithEndpoint(detachedFd, profileName, confText!!, resolvedEndpoint, protector)
            }

            updateNotification("${getString(R.string.status_connected)}: $profileName")
            _state.value = TunnelState.Connected(profileName, resolvedEndpoint)
        } catch (e: Exception) {
            stopCoreOnly()
            _state.value = TunnelState.Error(e.message ?: e.javaClass.simpleName)
            stopForeground(STOP_FOREGROUND_REMOVE)
            stopSelf()
        }
    }

    private fun stopTunnel() {
        stopCoreOnly()
        _state.value = TunnelState.Idle
        stopForeground(STOP_FOREGROUND_REMOVE)
    }

    private fun stopCoreOnly() {
        runCatching { Core.stop() }
        runCatching { tunInterface?.close() }
        tunInterface = null
    }

    override fun onRevoke() {
        stopTunnel()
        super.onRevoke()
    }

    override fun onDestroy() {
        stopCoreOnly()
        _state.value = TunnelState.Idle
        scope.cancel()
        super.onDestroy()
    }

    private fun parseCidr(raw: String): Pair<String, Int> {
        val trimmed = raw.trim()
        val slash = trimmed.indexOf('/')
        if (slash < 0) {
            val prefix = if (trimmed.contains(':')) 128 else 32
            return trimmed to prefix
        }
        return trimmed.substring(0, slash) to trimmed.substring(slash + 1).toInt()
    }

    private fun ensureChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val nm = getSystemService(NotificationManager::class.java)
            val channel = NotificationChannel(
                CHANNEL_ID,
                getString(R.string.notif_channel_name),
                NotificationManager.IMPORTANCE_LOW,
            )
            nm.createNotificationChannel(channel)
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
            .setSmallIcon(android.R.drawable.stat_sys_warning)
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
        const val ACTION_START = "dev.bypasstunnel.app.action.START"
        const val ACTION_STOP = "dev.bypasstunnel.app.action.STOP"
        const val EXTRA_SOURCE_PATH = "source_path"
        const val EXTRA_PROFILE_NAME = "profile_name"
        const val EXTRA_IS_ZIP = "is_zip"

        private const val CHANNEL_ID = "bypass_tunnel_status"
        private const val NOTIFICATION_ID = 1001
        private const val DEFAULT_MTU = 1280

        private val _state = MutableStateFlow<TunnelState>(TunnelState.Idle)
        val state: StateFlow<TunnelState> = _state.asStateFlow()

        fun start(context: Context, profile: AwgProfile) {
            val intent = Intent(context, BypassVpnService::class.java).apply {
                action = ACTION_START
                putExtra(EXTRA_SOURCE_PATH, profile.sourcePath)
                putExtra(EXTRA_PROFILE_NAME, profile.name)
                putExtra(EXTRA_IS_ZIP, profile.isZip)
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
    }
}
