package dev.bypasstunnel.app

import android.content.Context

data class AppSettings(
    val routingMode: String = "smart",
    val enableAwg: Boolean = true,
    val enableDoh: Boolean = true,
    val dohEndpoints: String = DEFAULT_DOH_ENDPOINTS,
    val enableTgws: Boolean = true,
    val tgwsAddr: String = "127.0.0.1:1443",
    val tgwsCfWorkers: String = "",
    val enableDpi: Boolean = true,
    val dpiAddr: String = "127.0.0.1:1080",
    val dpiPresetOrArgs: String = "general_alt12",
    val customPolicyJson: String = "",
    val autoStart: Boolean = false,
) {
    companion object {
        const val DEFAULT_DOH_ENDPOINTS =
            "https://1.1.1.1/dns-query,https://1.0.0.1/dns-query,https://cloudflare-dns.com/dns-query,https://dns.google/dns-query"
        const val CLOUDFLARE_DOH = "https://1.1.1.1/dns-query,https://1.0.0.1/dns-query"
        const val GOOGLE_DOH = "https://dns.google/dns-query"
        const val QUAD9_DOH = "https://dns.quad9.net/dns-query"
    }
}

class SettingsStore(context: Context) {
    private val prefs = context.getSharedPreferences("bypass_tunnel_settings", Context.MODE_PRIVATE)

    fun load(): AppSettings = AppSettings(
        routingMode = prefs.getString("routing_mode", "smart") ?: "smart",
        enableAwg = prefs.getBoolean("enable_awg", true),
        enableDoh = prefs.getBoolean("enable_doh", true),
        dohEndpoints = prefs.getString("doh_endpoints", AppSettings.DEFAULT_DOH_ENDPOINTS)
            ?.ifBlank { AppSettings.DEFAULT_DOH_ENDPOINTS }
            ?: AppSettings.DEFAULT_DOH_ENDPOINTS,
        enableTgws = prefs.getBoolean("enable_tgws", true),
        tgwsAddr = prefs.getString("tgws_addr", "127.0.0.1:1443") ?: "127.0.0.1:1443",
        tgwsCfWorkers = prefs.getString("tgws_cf_workers", "").orEmpty(),
        enableDpi = prefs.getBoolean("enable_dpi", true),
        dpiAddr = prefs.getString("dpi_addr", "127.0.0.1:1080") ?: "127.0.0.1:1080",
        dpiPresetOrArgs = prefs.getString("dpi_preset_or_args", "general_alt12") ?: "general_alt12",
        customPolicyJson = prefs.getString("custom_policy_json", "").orEmpty(),
        autoStart = prefs.getBoolean("auto_start", false),
    )

    fun getOrCreateTgwsSecret(): String {
        val existing = prefs.getString("tgws_secret", "").orEmpty().trim()
        if (existing.length == 32 && existing.all { it in '0'..'9' || it in 'a'..'f' }) {
            return existing
        }
        val bytes = ByteArray(16)
        java.security.SecureRandom().nextBytes(bytes)
        val hex = bytes.joinToString("") { "%02x".format(it) }
        prefs.edit().putString("tgws_secret", hex).apply()
        return hex
    }

    fun save(settings: AppSettings) {
        prefs.edit()
            .putString("routing_mode", settings.routingMode)
            .putBoolean("enable_awg", settings.enableAwg)
            .putBoolean("enable_doh", settings.enableDoh)
            .putString("doh_endpoints", settings.dohEndpoints)
            .putBoolean("enable_tgws", settings.enableTgws)
            .putString("tgws_addr", settings.tgwsAddr)
            .putString("tgws_cf_workers", settings.tgwsCfWorkers)
            .putBoolean("enable_dpi", settings.enableDpi)
            .putString("dpi_addr", settings.dpiAddr)
            .putString("dpi_preset_or_args", settings.dpiPresetOrArgs)
            .putString("custom_policy_json", settings.customPolicyJson)
            .putBoolean("auto_start", settings.autoStart)
            .apply()
    }
}
