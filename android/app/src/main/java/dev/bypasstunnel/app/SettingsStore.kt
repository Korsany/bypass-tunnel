package dev.bypasstunnel.app

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject

data class AppSettings(
    val routingMode: String = "smart",
    val filterMode: String = "blacklist", // "blacklist" or "whitelist"
    val blacklistDomains: String = DEFAULT_BLACKLIST_DOMAINS,
    val blacklistApps: String = "",
    val whitelistDomains: String = "",
    val whitelistApps: String = "",
    val aiDomains: String = DEFAULT_AI_DOMAINS,
    val aiApps: String = DEFAULT_AI_APPS,
    val enableAwg: Boolean = true,
    val awgAutoSelect: Boolean = true,
    val enableDoh: Boolean = true,
    val dohEndpoints: String = DEFAULT_DOH_ENDPOINTS,
    val enableTgws: Boolean = false,
    val tgwsAddr: String = "127.0.0.1:1443",
    val tgwsCfWorkers: String = "",
    val enableDpi: Boolean = false,
    val dpiAddr: String = "127.0.0.1:1080",
    val dpiPresetOrArgs: String = "general_alt12",
    val dpiYtDomains: String = DEFAULT_DPI_YT_DOMAINS,
    val dpiDcDomains: String = DEFAULT_DPI_DC_DOMAINS,
    val dpiExtraDomains: String = "",
    val dpiNetworkCacheJson: String = "{}",
    val customPolicyJson: String = "",
    val autoStart: Boolean = false,
) {
    fun buildPolicyJson(basePolicyJson: String): String {
        val obj = runCatching { JSONObject(basePolicyJson) }.getOrDefault(JSONObject())
        obj.put("filter_mode", if (filterMode == "whitelist") "whitelist" else "blacklist")
        obj.put("blacklist", JSONObject().apply {
            put("domains", toJsonArray(blacklistDomains))
            put("apps", toJsonArray(blacklistApps))
        })
        obj.put("whitelist", JSONObject().apply {
            put("domains", toJsonArray(whitelistDomains))
            put("apps", toJsonArray(whitelistApps))
        })
        obj.put("ai", JSONObject().apply {
            put("domains", toJsonArray(aiDomains))
            put("apps", toJsonArray(aiApps))
        })
        val services = obj.optJSONArray("services") ?: JSONArray().also { obj.put("services", it) }
        val ytList = splitEntries(dpiYtDomains)
        val dcList = splitEntries(dpiDcDomains)
        for (i in 0 until services.length()) {
            val svc = services.optJSONObject(i) ?: continue
            when (svc.optString("id")) {
                "youtube" -> if (ytList.isNotEmpty()) svc.put("domains", toJsonArray(dpiYtDomains))
                "discord" -> if (dcList.isNotEmpty()) svc.put("domains", toJsonArray(dpiDcDomains))
            }
        }
        val extraList = splitEntries(dpiExtraDomains)
        if (extraList.isNotEmpty()) {
            val custom = obj.optJSONArray("custom") ?: JSONArray().also { obj.put("custom", it) }
            val action = if (enableDpi) "dpi" else "awg"
            for (pat in extraList) {
                custom.put(JSONObject().apply {
                    put("pattern", pat)
                    put("kind", "domain")
                    put("action", action)
                })
            }
        }
        return obj.toString()
    }

    fun parsedBlacklistApps(): List<String> = splitEntries(blacklistApps)
    fun parsedWhitelistApps(): List<String> = splitEntries(whitelistApps)
    fun parsedWhitelistDomains(): List<String> = splitEntries(whitelistDomains)
    fun parsedAiApps(): Set<String> = splitEntries(aiApps).toSet()
    fun parsedAiDomains(): List<String> = splitEntries(aiDomains)

    companion object {
        const val DEFAULT_DOH_ENDPOINTS =
            "https://1.1.1.1/dns-query,https://1.0.0.1/dns-query,https://cloudflare-dns.com/dns-query,https://dns.google/dns-query"
        const val CLOUDFLARE_DOH = "https://1.1.1.1/dns-query,https://1.0.0.1/dns-query"
        const val GOOGLE_DOH = "https://dns.google/dns-query"
        const val QUAD9_DOH = "https://dns.quad9.net/dns-query"

        const val DEFAULT_BLACKLIST_DOMAINS = "*.ru, *.su, *.рф"
        const val DEFAULT_DPI_YT_DOMAINS =
            "youtube.com, youtu.be, ytimg.com, googlevideo.com, youtubei.googleapis.com, ggpht.com"
        const val DEFAULT_DPI_DC_DOMAINS =
            "discord.com, discordapp.com, discordapp.net, discord.gg, discord.media"
        const val DEFAULT_AI_DOMAINS =
            "openai.com, chatgpt.com, oaistatic.com, oaiusercontent.com, " +
                "claude.ai, anthropic.com, claudeusercontent.com, " +
                "gemini.google.com, bard.google.com, gemini.google, " +
                "aistudio.google.com, generativelanguage.googleapis.com, " +
                "ai.google.dev, makersuite.google.com, " +
                "notebooklm.google.com, jules.google.com, labs.google, " +
                "proactivebackend-pa.googleapis.com, " +
                "alkalimakersuite-pa.clients6.google.com, " +
                "geller-pa.googleapis.com, " +
                "perplexity.ai, x.ai, grok.com, z.ai, " +
                "kimi.com, copilot.microsoft.com, cursor.com"
        const val DEFAULT_AI_APPS =
            "com.openai.chatgpt, com.anthropic.claude, com.google.android.apps.bard, " +
                "ai.perplexity.app.android, ai.x.grok"

        fun splitEntries(raw: String): List<String> = raw
            .replace("\r", "\n")
            .split(',', ';', '\n', ' ')
            .map { it.trim() }
            .filter { it.isNotEmpty() }
            .distinct()

        private fun toJsonArray(raw: String): JSONArray {
            val arr = JSONArray()
            for (item in splitEntries(raw)) {
                arr.put(item)
            }
            return arr
        }
    }
}

class SettingsStore(context: Context) {
    private val prefs = context.getSharedPreferences("bypass_tunnel_settings", Context.MODE_PRIVATE)

    fun load(): AppSettings = AppSettings(
        routingMode = prefs.getString("routing_mode", "smart") ?: "smart",
        filterMode = prefs.getString("filter_mode", "blacklist") ?: "blacklist",
        blacklistDomains = prefs.getString("blacklist_domains", AppSettings.DEFAULT_BLACKLIST_DOMAINS)
            ?: AppSettings.DEFAULT_BLACKLIST_DOMAINS,
        blacklistApps = prefs.getString("blacklist_apps", "").orEmpty(),
        whitelistDomains = prefs.getString("whitelist_domains", "").orEmpty(),
        whitelistApps = prefs.getString("whitelist_apps", "").orEmpty(),
        aiDomains = prefs.getString("ai_domains", AppSettings.DEFAULT_AI_DOMAINS)
            ?: AppSettings.DEFAULT_AI_DOMAINS,
        aiApps = prefs.getString("ai_apps", AppSettings.DEFAULT_AI_APPS)
            ?: AppSettings.DEFAULT_AI_APPS,
        enableAwg = prefs.getBoolean("enable_awg", true),
        awgAutoSelect = prefs.getBoolean("awg_auto_select", true),
        enableDoh = prefs.getBoolean("enable_doh", true),
        dohEndpoints = prefs.getString("doh_endpoints", AppSettings.DEFAULT_DOH_ENDPOINTS)
            ?.ifBlank { AppSettings.DEFAULT_DOH_ENDPOINTS }
            ?: AppSettings.DEFAULT_DOH_ENDPOINTS,
        enableTgws = prefs.getBoolean("enable_tgws", false),
        tgwsAddr = prefs.getString("tgws_addr", "127.0.0.1:1443") ?: "127.0.0.1:1443",
        tgwsCfWorkers = prefs.getString("tgws_cf_workers", "").orEmpty(),
        enableDpi = prefs.getBoolean("enable_dpi", false),
        dpiAddr = prefs.getString("dpi_addr", "127.0.0.1:1080") ?: "127.0.0.1:1080",
        dpiPresetOrArgs = prefs.getString("dpi_preset_or_args", "general_alt12") ?: "general_alt12",
        dpiYtDomains = prefs.getString("dpi_yt_domains", AppSettings.DEFAULT_DPI_YT_DOMAINS)
            ?: AppSettings.DEFAULT_DPI_YT_DOMAINS,
        dpiDcDomains = prefs.getString("dpi_dc_domains", AppSettings.DEFAULT_DPI_DC_DOMAINS)
            ?: AppSettings.DEFAULT_DPI_DC_DOMAINS,
        dpiExtraDomains = prefs.getString("dpi_extra_domains", "").orEmpty(),
        dpiNetworkCacheJson = prefs.getString("dpi_network_cache_json", "{}") ?: "{}",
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

    fun isFirstLaunchDone(): Boolean = prefs.getBoolean("first_launch_warp_done", false)

    fun markFirstLaunchDone() {
        prefs.edit().putBoolean("first_launch_warp_done", true).apply()
    }

    fun save(settings: AppSettings) {
        prefs.edit()
            .putString("routing_mode", settings.routingMode)
            .putString("filter_mode", settings.filterMode)
            .putString("blacklist_domains", settings.blacklistDomains)
            .putString("blacklist_apps", settings.blacklistApps)
            .putString("whitelist_domains", settings.whitelistDomains)
            .putString("whitelist_apps", settings.whitelistApps)
            .putString("ai_domains", settings.aiDomains)
            .putString("ai_apps", settings.aiApps)
            .putBoolean("enable_awg", settings.enableAwg)
            .putBoolean("awg_auto_select", settings.awgAutoSelect)
            .putBoolean("enable_doh", settings.enableDoh)
            .putString("doh_endpoints", settings.dohEndpoints)
            .putBoolean("enable_tgws", settings.enableTgws)
            .putString("tgws_addr", settings.tgwsAddr)
            .putString("tgws_cf_workers", settings.tgwsCfWorkers)
            .putBoolean("enable_dpi", settings.enableDpi)
            .putString("dpi_addr", settings.dpiAddr)
            .putString("dpi_preset_or_args", settings.dpiPresetOrArgs)
            .putString("dpi_yt_domains", settings.dpiYtDomains)
            .putString("dpi_dc_domains", settings.dpiDcDomains)
            .putString("dpi_extra_domains", settings.dpiExtraDomains)
            .putString("dpi_network_cache_json", settings.dpiNetworkCacheJson)
            .putString("custom_policy_json", settings.customPolicyJson)
            .putBoolean("auto_start", settings.autoStart)
            .apply()
    }
}
