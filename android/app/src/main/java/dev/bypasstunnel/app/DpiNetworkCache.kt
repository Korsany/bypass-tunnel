package dev.bypasstunnel.app

import android.content.Context
import android.net.ConnectivityManager
import android.net.NetworkCapabilities
import org.json.JSONObject

/**
 * Persists verified working ciadpi strategies separately for YouTube and Discord per network.
 */
object DpiNetworkCache {
    fun currentNetworkKey(context: Context): String {
        val cm = context.getSystemService(ConnectivityManager::class.java) ?: return "unknown"
        val net = cm.activeNetwork ?: return "offline"
        val caps = cm.getNetworkCapabilities(net) ?: return "unknown"
        return when {
            caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) -> "wifi"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) -> "mobile"
            caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) -> "ethernet"
            else -> "other"
        }
    }

    fun getStrategy(settingsStore: SettingsStore, netKey: String, serviceId: String): String {
        val root = runCatching { JSONObject(settingsStore.load().dpiNetworkCacheJson) }.getOrNull() ?: return ""
        return root.optJSONObject(netKey)?.optString(serviceId).orEmpty()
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
}
