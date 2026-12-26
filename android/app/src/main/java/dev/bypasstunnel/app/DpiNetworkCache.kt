package dev.bypasstunnel.app

import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import android.net.wifi.WifiManager
import org.json.JSONObject

/**
 * Persists verified working ciadpi strategies separately for YouTube and Discord per physical
 * network (ignoring TRANSPORT_VPN so keys stay identical whether the tunnel is up or down).
 */
object DpiNetworkCache {
    @Suppress("DEPRECATION")
    fun currentNetworkKey(context: Context): String {
        val cm = context.getSystemService(ConnectivityManager::class.java) ?: return "unknown"
        // Prefer the underlying non-VPN network; activeNetwork is the TUN itself when connected.
        val caps = cm.allNetworks
            .asSequence()
            .mapNotNull { cm.getNetworkCapabilities(it) }
            .firstOrNull {
                it.hasCapability(NetworkCapabilities.NET_CAPABILITY_INTERNET) &&
                    !it.hasTransport(NetworkCapabilities.TRANSPORT_VPN)
            }
            ?: cm.activeNetwork?.let { cm.getNetworkCapabilities(it) }
                ?.takeUnless { it.hasTransport(NetworkCapabilities.TRANSPORT_VPN) }
            ?: return "offline"

        return when {
            caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) -> {
                val ssid = runCatching {
                    val wm = context.applicationContext.getSystemService(WifiManager::class.java)
                    wm?.connectionInfo?.ssid
                        ?.trim('"')
                        ?.takeIf { it.isNotBlank() && it != "<unknown ssid>" }
                }.getOrNull()
                if (ssid != null) "wifi:$ssid" else "wifi"
            }
            caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) -> "mobile"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) -> "ethernet"
            else -> "other"
        }
    }

    fun getStrategy(settingsStore: SettingsStore, netKey: String, serviceId: String): String {
        val root = runCatching { JSONObject(settingsStore.load().dpiNetworkCacheJson) }.getOrNull() ?: return ""
        val exact = root.optJSONObject(netKey)?.optString(serviceId).orEmpty()
        if (exact.isNotBlank()) return exact
        // Fallback to generic "wifi" entry if SSID-specific entry isn't saved yet.
        if (netKey.startsWith("wifi:")) {
            return root.optJSONObject("wifi")?.optString(serviceId).orEmpty()
        }
        return ""
    }

    fun saveStrategy(settingsStore: SettingsStore, netKey: String, serviceId: String, preset: String) {
        val settings = settingsStore.load()
        val root = runCatching { JSONObject(settings.dpiNetworkCacheJson) }.getOrDefault(JSONObject())
        val netObj = root.optJSONObject(netKey) ?: JSONObject()
        if (preset.isBlank()) {
            netObj.remove(serviceId)
        } else {
            netObj.put(serviceId, preset)
        }
        root.put(netKey, netObj)
        settingsStore.save(settings.copy(dpiNetworkCacheJson = root.toString()))
    }

    fun saveBoth(settingsStore: SettingsStore, netKey: String, preset: String) {
        saveStrategy(settingsStore, netKey, "youtube", preset)
        saveStrategy(settingsStore, netKey, "discord", preset)
    }

    fun clearNetwork(settingsStore: SettingsStore, netKey: String) {
        val settings = settingsStore.load()
        val root = runCatching { JSONObject(settings.dpiNetworkCacheJson) }.getOrDefault(JSONObject())
        root.remove(netKey)
        settingsStore.save(settings.copy(dpiNetworkCacheJson = root.toString()))
    }
}
