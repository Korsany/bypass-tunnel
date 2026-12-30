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
    val enableAi: Boolean = true,
    val aiSvcChatGpt: Boolean = true,
    val aiSvcClaude: Boolean = true,
    val aiSvcGemini: Boolean = true,
    val aiSvcOthers: Boolean = true,
    val aiSvcApps: Boolean = true,
    val aiDomains: String = DEFAULT_AI_DOMAINS,
    val aiCustomDomains: String = "",
    val aiApps: String = DEFAULT_AI_APPS,
    val aiDnsMode: String = "auto", // "auto" or "manual"
    val aiDnsProvider: String = "", // "", "geohide", "bezmezhau", "geodema", "malw", "comss"
    val aiPlainFirst: Boolean = true,
    val aiQuicDrop: Boolean = true,
    val aiFallbackAwg: Boolean = true,
    val aiRouteAwg: Boolean = true,
    val aiAppsViaAwg: Boolean = true,
    val enableAwg: Boolean = true,
    val awgAutoSelect: Boolean = true,
    val awgCheckLoc: Boolean = false,
    val enableDoh: Boolean = true,
    val dohEndpoints: String = DEFAULT_DOH_ENDPOINTS,
    val enableSupercellDns: Boolean = true,
    val enableTgws: Boolean = false,
    val tgwsAddr: String = "127.0.0.1:1443",
    val tgwsCfWorkers: String = "",
    val enableDpi: Boolean = false,
    val dpiAddr: String = "127.0.0.1:1080",
    val dpiPresetOrArgs: String = "auto_chain",
    val dpiYtDomains: String = DEFAULT_DPI_YT_DOMAINS,
    val dpiDcDomains: String = DEFAULT_DPI_DC_DOMAINS,
    val dpiExtraDomains: String = "",
    val dpiNetworkCacheJson: String = "{}",
    val customPolicyJson: String = "",
    val bypassLan: Boolean = true,
    val extSocksAddr: String = "",
    val extSocksMode: String = "off", // "off", "ai", "awg"
    val autoStart: Boolean = false,
) {
    fun effectiveAiDomains(): List<String> {
        val result = linkedSetOf<String>()
        if (aiSvcChatGpt) result.addAll(splitEntries(AI_CHATGPT_DOMAINS))
        if (aiSvcClaude) result.addAll(splitEntries(AI_CLAUDE_DOMAINS))
        if (aiSvcGemini) result.addAll(splitEntries(AI_GEMINI_DOMAINS))
        if (aiSvcOthers) result.addAll(splitEntries(AI_OTHERS_DOMAINS))
        if (aiSvcApps) result.addAll(splitEntries(AI_APP_DOMAINS))
        // Preserve any extra domains users previously added via the legacy aiDomains field.
        val knownBuiltins = ALL_BUILTIN_AI_DOMAINS
        for (d in splitEntries(aiDomains)) {
            if (d !in knownBuiltins) result.add(d)
        }
        result.addAll(splitEntries(aiCustomDomains))
        return result.toList()
    }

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
        obj.put("ai_enabled", enableAi)
        obj.put("ai_quic_drop", aiQuicDrop)
        obj.put("ai_fallback_awg", aiFallbackAwg)
        obj.put("ai_route_awg", aiRouteAwg)
        obj.put("ai_apps_awg", aiAppsViaAwg)
        obj.put("supercell_enabled", enableSupercellDns)
        val aiArr = JSONArray()
        for (d in effectiveAiDomains()) aiArr.put(d)
        obj.put("ai", JSONObject().apply {
            put("domains", aiArr)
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
    fun parsedAiApps(): Set<String> = splitEntries(aiApps).toSet()

    companion object {
        const val DEFAULT_DOH_ENDPOINTS =
            "https://1.1.1.1/dns-query,https://1.0.0.1/dns-query,https://cloudflare-dns.com/dns-query,https://dns.google/dns-query"
        const val CLOUDFLARE_DOH = "https://1.1.1.1/dns-query,https://1.0.0.1/dns-query"
        const val GOOGLE_DOH = "https://dns.google/dns-query"
        const val QUAD9_DOH = "https://dns.quad9.net/dns-query"

        const val DEFAULT_BLACKLIST_DOMAINS = "*.ru, *.su, *.рф, donationalerts.com"
        const val DEFAULT_DPI_YT_DOMAINS =
            "youtube.com, youtu.be, ytimg.com, googlevideo.com, youtubei.googleapis.com, youtube.googleapis.com, youtube-nocookie.com, ggpht.com"
        const val DEFAULT_DPI_DC_DOMAINS =
            "discord.com, discordapp.com, discordapp.net, discord.gg, discord.media, discordcdn.com, discord.co, discordstatus.com, dis.gd"

        const val AI_CHATGPT_DOMAINS =
            "openai.com, chatgpt.com, oaistatic.com, oaiusercontent.com, oaistatsig.com, " +
                "chatgpt.livekit.cloud, cdn.openaimerge.com"
        const val AI_CLAUDE_DOMAINS =
            "claude.ai, anthropic.com, claudeusercontent.com, claude.site, platform.claude.com"
        const val AI_GEMINI_DOMAINS =
            "gemini.google.com, bard.google.com, gemini.google, gemini.gstatic.com, " +
                "geminiweb-pa.clients6.google.com, " +
                "aistudio.google.com, ai.studio, generativelanguage.googleapis.com, " +
                "ai.google.dev, makersuite.google.com, " +
                "alkalimakersuite-pa.clients6.google.com, " +
                "aisandbox-pa.googleapis.com, aisandbox-pa-webchannel.clients6.google.com, " +
                "waa-pa.clients6.google.com, " +
                "notebook.google.com, notebook.google, " +
                "notebooklm.google.com, notebooklm.google, notebooklm-pa.googleapis.com, " +
                "flow.google.com, jules.google.com, labs.google, " +
                "flowmusic.app, flowmusic.google, producer.ai, " +
                "robinfrontend-pa.googleapis.com, " +
                "proactivebackend-pa.googleapis.com, " +
                "geller-pa.googleapis.com"
        const val AI_OTHERS_DOMAINS =
            "perplexity.ai, x.ai, grok.com, z.ai, kimi.com, " +
                "copilot.microsoft.com, openrouter.ai, huggingface.co, hf.co"
        const val AI_APP_DOMAINS =
            "antigravity.google, antigravity-unleash.goog, " +
                "cloudcode-pa.googleapis.com, daily-cloudcode-pa.googleapis.com, " +
                "aicode.googleapis.com, businessaicode.googleapis.com, " +
                "feedback-pa.googleapis.com, firebaselogging-pa.googleapis.com, " +
                "githubcopilot.com, cursor.com, cursor.sh, cursorapi.com, " +
                "opencode.ai, windsurf.com, codeium.com, v0.dev"

        const val DEFAULT_AI_DOMAINS =
            "$AI_CHATGPT_DOMAINS, $AI_CLAUDE_DOMAINS, $AI_GEMINI_DOMAINS, $AI_OTHERS_DOMAINS, $AI_APP_DOMAINS"

        private val ALL_BUILTIN_AI_DOMAINS: Set<String> by lazy {
            splitEntries(DEFAULT_AI_DOMAINS).toSet()
        }

        const val DEFAULT_AI_APPS =
            "com.openai.chatgpt, com.anthropic.claude, com.google.android.apps.bard, " +
                "ai.perplexity.app.android, ai.x.grok"

        val AI_DNS_PROVIDERS = listOf(
            "geohide" to "GeoHide (eu.geohide.ru)",
            "bezmezhau" to "Bezmezhau (sync.bezmezhau.com)",
            "geodema" to "Geodema (dns.geodema.love)",
            "malw" to "Malw (dns.malw.link)",
            "comss" to "Comss (dns.comss.one)",
        )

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

    fun load(): AppSettings {
        val rawBlacklist = prefs.getString("blacklist_domains", AppSettings.DEFAULT_BLACKLIST_DOMAINS)
            ?: AppSettings.DEFAULT_BLACKLIST_DOMAINS
        val blacklistDomains = if (!prefs.getBoolean("bl_da_added", false)) {
            val migrated = if (rawBlacklist.trim() == "*.ru, *.su, *.рф") {
                AppSettings.DEFAULT_BLACKLIST_DOMAINS
            } else {
                rawBlacklist
            }
            prefs.edit()
                .putString("blacklist_domains", migrated)
                .putBoolean("bl_da_added", true)
                .apply()
            migrated
        } else {
            rawBlacklist
        }
        return AppSettings(
        routingMode = prefs.getString("routing_mode", "smart") ?: "smart",
        filterMode = prefs.getString("filter_mode", "blacklist") ?: "blacklist",
        blacklistDomains = blacklistDomains,
        blacklistApps = prefs.getString("blacklist_apps", "").orEmpty(),
        whitelistDomains = prefs.getString("whitelist_domains", "").orEmpty(),
        whitelistApps = prefs.getString("whitelist_apps", "").orEmpty(),
        enableAi = prefs.getBoolean("enable_ai", true),
        aiSvcChatGpt = prefs.getBoolean("ai_svc_chatgpt", true),
        aiSvcClaude = prefs.getBoolean("ai_svc_claude", true),
        aiSvcGemini = prefs.getBoolean("ai_svc_gemini", true),
        aiSvcOthers = prefs.getBoolean("ai_svc_others", true),
        aiSvcApps = prefs.getBoolean("ai_svc_apps", true),
        aiDomains = prefs.getString("ai_domains", AppSettings.DEFAULT_AI_DOMAINS)
            ?: AppSettings.DEFAULT_AI_DOMAINS,
        aiCustomDomains = prefs.getString("ai_custom_domains", "").orEmpty(),
        aiApps = prefs.getString("ai_apps", AppSettings.DEFAULT_AI_APPS)
            ?: AppSettings.DEFAULT_AI_APPS,
        aiDnsMode = prefs.getString("ai_dns_mode", "auto") ?: "auto",
        aiDnsProvider = prefs.getString("ai_dns_provider", "").orEmpty(),
        aiPlainFirst = prefs.getBoolean("ai_plain_first", true),
        aiQuicDrop = prefs.getBoolean("ai_quic_drop", true),
        aiFallbackAwg = prefs.getBoolean("ai_fallback_awg", true),
        aiRouteAwg = prefs.getBoolean("ai_route_awg", true),
        aiAppsViaAwg = prefs.getBoolean("ai_apps_via_awg", true),
        enableAwg = prefs.getBoolean("enable_awg", true),
        awgAutoSelect = prefs.getBoolean("awg_auto_select", true),
        awgCheckLoc = prefs.getBoolean("awg_check_loc", false),
        enableDoh = prefs.getBoolean("enable_doh", true),
        dohEndpoints = prefs.getString("doh_endpoints", AppSettings.DEFAULT_DOH_ENDPOINTS)
            ?.ifBlank { AppSettings.DEFAULT_DOH_ENDPOINTS }
            ?: AppSettings.DEFAULT_DOH_ENDPOINTS,
        enableSupercellDns = prefs.getBoolean("enable_supercell_dns", true),
        enableTgws = prefs.getBoolean("enable_tgws", false),
        tgwsAddr = prefs.getString("tgws_addr", "127.0.0.1:1443") ?: "127.0.0.1:1443",
        tgwsCfWorkers = prefs.getString("tgws_cf_workers", "").orEmpty(),
        enableDpi = prefs.getBoolean("enable_dpi", false),
        dpiAddr = prefs.getString("dpi_addr", "127.0.0.1:1080") ?: "127.0.0.1:1080",
        // The old default was saved for everyone who never chose a strategy: move them to the chain.
        dpiPresetOrArgs = prefs.getString("dpi_preset_or_args", null)
            ?.takeUnless { it == "fake_ttl4_r6" && !prefs.getBoolean("dpi_chain_offered", false) }
            ?: "auto_chain",
        dpiYtDomains = prefs.getString("dpi_yt_domains", AppSettings.DEFAULT_DPI_YT_DOMAINS)
            ?: AppSettings.DEFAULT_DPI_YT_DOMAINS,
        dpiDcDomains = prefs.getString("dpi_dc_domains", AppSettings.DEFAULT_DPI_DC_DOMAINS)
            ?: AppSettings.DEFAULT_DPI_DC_DOMAINS,
        dpiExtraDomains = prefs.getString("dpi_extra_domains", "").orEmpty(),
        dpiNetworkCacheJson = prefs.getString("dpi_network_cache_json", "{}") ?: "{}",
        customPolicyJson = prefs.getString("custom_policy_json", "").orEmpty(),
        bypassLan = prefs.getBoolean("bypass_lan", true),
        extSocksAddr = prefs.getString("ext_socks_addr", "").orEmpty(),
        extSocksMode = prefs.getString("ext_socks_mode", "off") ?: "off",
        autoStart = prefs.getBoolean("auto_start", false),
    )
    }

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
            .putBoolean("enable_ai", settings.enableAi)
            .putBoolean("ai_svc_chatgpt", settings.aiSvcChatGpt)
            .putBoolean("ai_svc_claude", settings.aiSvcClaude)
            .putBoolean("ai_svc_gemini", settings.aiSvcGemini)
            .putBoolean("ai_svc_others", settings.aiSvcOthers)
            .putBoolean("ai_svc_apps", settings.aiSvcApps)
            .putString("ai_domains", settings.aiDomains)
            .putString("ai_custom_domains", settings.aiCustomDomains)
            .putString("ai_apps", settings.aiApps)
            .putString("ai_dns_mode", settings.aiDnsMode)
            .putString("ai_dns_provider", settings.aiDnsProvider)
            .putBoolean("ai_plain_first", settings.aiPlainFirst)
            .putBoolean("ai_quic_drop", settings.aiQuicDrop)
            .putBoolean("ai_fallback_awg", settings.aiFallbackAwg)
            .putBoolean("ai_route_awg", settings.aiRouteAwg)
            .putBoolean("ai_apps_via_awg", settings.aiAppsViaAwg)
            .putBoolean("enable_awg", settings.enableAwg)
            .putBoolean("awg_auto_select", settings.awgAutoSelect)
            .putBoolean("awg_check_loc", settings.awgCheckLoc)
            .putBoolean("enable_doh", settings.enableDoh)
            .putString("doh_endpoints", settings.dohEndpoints)
            .putBoolean("enable_supercell_dns", settings.enableSupercellDns)
            .putBoolean("enable_tgws", settings.enableTgws)
            .putString("tgws_addr", settings.tgwsAddr)
            .putString("tgws_cf_workers", settings.tgwsCfWorkers)
            .putBoolean("enable_dpi", settings.enableDpi)
            .putString("dpi_addr", settings.dpiAddr)
            .putBoolean("dpi_chain_offered", true)
            .putString("dpi_preset_or_args", settings.dpiPresetOrArgs)
            .putString("dpi_yt_domains", settings.dpiYtDomains)
            .putString("dpi_dc_domains", settings.dpiDcDomains)
            .putString("dpi_extra_domains", settings.dpiExtraDomains)
            .putString("dpi_network_cache_json", settings.dpiNetworkCacheJson)
            .putString("custom_policy_json", settings.customPolicyJson)
            .putBoolean("bypass_lan", settings.bypassLan)
            .putString("ext_socks_addr", settings.extSocksAddr)
            .putString("ext_socks_mode", settings.extSocksMode)
            .putBoolean("auto_start", settings.autoStart)
            .apply()
    }
}
