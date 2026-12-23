package dev.bypasstunnel.app

import android.content.Context

data class AppSettings(
    val routingMode: String = "smart",
    val enableAwg: Boolean = true,
    val enableDoh: Boolean = true,
    val dohEndpoints: String = "https://1.1.1.1/dns-query,https://1.0.0.1/dns-query,https://cloudflare-dns.com/dns-query,https://dns.google/dns-query",
    val enableTgws: Boolean = true,
    val tgwsAddr: String = "127.0.0.1:1443",
    val enableDpi: Boolean = true,
    val dpiAddr: String = "127.0.0.1:1080",
    val dpiPresetOrArgs: String = "general_alt12",
    val customPolicyJson: String = "",
    val autoStart: Boolean = false,
)

class SettingsStore(context: Context) {
    private val prefs = context.getSharedPreferences("bypass_tunnel_settings", Context.MODE_PRIVATE)

    fun load(): AppSettings = AppSettings(
        routingMode = prefs.getString("routing_mode", "smart") ?: "smart",
        enableAwg = prefs.getBoolean("enable_awg", true),
        enableDoh = prefs.getBoolean("enable_doh", true),
        dohEndpoints = prefs.getString(
            "doh_endpoints",
            "https://1.1.1.1/dns-query,https://1.0.0.1/dns-query,https://cloudflare-dns.com/dns-query,https://dns.google/dns-query",
        ).orEmpty(),
        enableTgws = prefs.getBoolean("enable_tgws", true),
        tgwsAddr = prefs.getString("tgws_addr", "127.0.0.1:1443") ?: "127.0.0.1:1443",
        enableDpi = prefs.getBoolean("enable_dpi", true),
        dpiAddr = prefs.getString("dpi_addr", "127.0.0.1:1080") ?: "127.0.0.1:1080",
        dpiPresetOrArgs = prefs.getString("dpi_preset_or_args", "general_alt12") ?: "general_alt12",
        customPolicyJson = prefs.getString("custom_policy_json", "").orEmpty(),
        autoStart = prefs.getBoolean("auto_start", false),
    )

    fun save(settings: AppSettings) {
        prefs.edit()
            .putString("routing_mode", settings.routingMode)
            .putBoolean("enable_awg", settings.enableAwg)
            .putBoolean("enable_doh", settings.enableDoh)
            .putString("doh_endpoints", settings.dohEndpoints)
            .putBoolean("enable_tgws", settings.enableTgws)
            .putString("tgws_addr", settings.tgwsAddr)
            .putBoolean("enable_dpi", settings.enableDpi)
            .putString("dpi_addr", settings.dpiAddr)
            .putString("dpi_preset_or_args", settings.dpiPresetOrArgs)
            .putString("custom_policy_json", settings.customPolicyJson)
            .putBoolean("auto_start", settings.autoStart)
            .apply()
    }
}
