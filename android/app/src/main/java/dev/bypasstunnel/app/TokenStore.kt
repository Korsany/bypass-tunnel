package dev.bypasstunnel.app

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject

/** Локальный баланс и настройки провайдеров (не попадают в .zip-бэкап). */
class TokenStore(context: Context) {
    private val p = context.applicationContext.getSharedPreferences("ai_tokens", Context.MODE_PRIVATE)

    var tokens: Int
        get() = p.getInt("tokens", 3)
        private set(v) = p.edit().putInt("tokens", v).apply()
    val level: Int get() = p.getInt("level", 1)

    fun spend(n: Int): Boolean {
        if (tokens < n) return false
        tokens -= n
        return true
    }

    fun refund(n: Int) {
        tokens += n
    }

    /** Награда и переход на следующий уровень одной записью. */
    fun completeLevel(reward: Int) {
        p.edit().putInt("tokens", tokens + reward).putInt("level", level + 1).apply()
    }

    fun loadProviders(): List<AiProviderProfile> {
        ensureMigrated()
        val raw = p.getString(KEY_PROVIDERS, null) ?: return emptyList()
        return runCatching {
            val arr = JSONArray(raw)
            buildList {
                for (i in 0 until arr.length()) {
                    val obj = arr.optJSONObject(i) ?: continue
                    val id = obj.optString("id").trim()
                    if (id.isEmpty()) continue
                    add(
                        AiProviderProfile(
                            id = id,
                            name = obj.optString("name").trim(),
                            baseUrl = obj.optString("baseUrl").trim(),
                            apiKey = obj.optString("apiKey").trim(),
                            model = obj.optString("model").trim(),
                        ),
                    )
                }
            }
        }.getOrDefault(emptyList())
    }

    fun activeProviderId(): String {
        ensureMigrated()
        return p.getString(KEY_ACTIVE_PROVIDER_ID, "").orEmpty()
    }

    fun activeProvider(): AiProviderProfile? {
        val id = activeProviderId()
        if (id.isBlank()) return null
        return loadProviders().firstOrNull { it.id == id && it.isConfigured }
    }

    fun setActiveProvider(id: String) {
        p.edit().putString(KEY_ACTIVE_PROVIDER_ID, id.trim()).apply()
    }

    fun upsertProvider(profile: AiProviderProfile, makeActive: Boolean = false) {
        val list = loadProviders().toMutableList()
        val normalized = profile.copy(
            name = profile.name.trim(),
            baseUrl = profile.baseUrl.trim(),
            apiKey = profile.apiKey.trim(),
            model = profile.model.trim(),
        )
        val idx = list.indexOfFirst { it.id == normalized.id }
        if (idx >= 0) list[idx] = normalized else list += normalized
        val nextActive = if (makeActive && normalized.isConfigured) {
            normalized.id
        } else {
            activeProviderId()
        }
        saveProviders(list, nextActive)
    }

    fun deleteProvider(id: String) {
        val list = loadProviders().filterNot { it.id == id }
        val currentActive = activeProviderId()
        val nextActive = if (currentActive == id) {
            list.firstOrNull { it.isConfigured }?.id.orEmpty()
        } else {
            currentActive
        }
        saveProviders(list, nextActive)
    }

    private fun saveProviders(list: List<AiProviderProfile>, activeId: String) {
        val arr = JSONArray()
        for (item in list) {
            arr.put(
                JSONObject()
                    .put("id", item.id)
                    .put("name", item.name)
                    .put("baseUrl", item.baseUrl)
                    .put("apiKey", item.apiKey)
                    .put("model", item.model),
            )
        }
        p.edit()
            .putString(KEY_PROVIDERS, arr.toString())
            .putString(KEY_ACTIVE_PROVIDER_ID, activeId)
            .apply()
    }

    /** One-time migration from single custom_* keys to providers list. */
    private fun ensureMigrated() {
        if (p.contains(KEY_PROVIDERS)) return
        val legacyUrl = p.getString("custom_base_url", "").orEmpty().trim()
        val legacyKey = p.getString("custom_api_key", "").orEmpty().trim()
        val legacyModel = p.getString("custom_model", "").orEmpty().trim()
        if (legacyUrl.isNotEmpty() || legacyKey.isNotEmpty()) {
            val migrated = AiProviderProfile(
                name = "",
                baseUrl = legacyUrl,
                apiKey = legacyKey,
                model = legacyModel,
            )
            saveProviders(listOf(migrated), if (migrated.isConfigured) migrated.id else "")
        } else {
            saveProviders(emptyList(), "")
        }
    }

    fun loadCustomAi(): CustomAiConfig {
        val active = activeProvider()
        return CustomAiConfig(
            baseUrl = active?.baseUrl.orEmpty(),
            apiKey = active?.apiKey.orEmpty(),
            model = active?.model.orEmpty(),
            thinkingLevel = ThinkingLevel.fromId(p.getString("thinking_level", null)),
            agentMode = AgentMode.fromId(p.getString("agent_mode", null)),
            maxAgentsPerCall = AiAgents.clampAgents(p.getInt("max_agents_per_call", AiAgents.MAX_AGENTS_LIMIT)),
            maxRounds = AiAgents.clampRounds(p.getInt("max_rounds", AiAgents.MAX_ROUNDS_LIMIT)),
            streamEnabled = p.getBoolean("stream_enabled", true),
        )
    }

    fun saveAiPreferences(
        thinkingLevel: ThinkingLevel,
        agentMode: AgentMode,
        maxAgentsPerCall: Int,
        maxRounds: Int,
        streamEnabled: Boolean = p.getBoolean("stream_enabled", true),
    ) {
        p.edit()
            .putString("thinking_level", thinkingLevel.id)
            .putString("agent_mode", agentMode.id)
            .putInt("max_agents_per_call", AiAgents.clampAgents(maxAgentsPerCall))
            .putInt("max_rounds", AiAgents.clampRounds(maxRounds))
            .putBoolean("stream_enabled", streamEnabled)
            .apply()
    }

    fun loadModelsCache(baseUrl: String): List<ModelInfo> {
        val normalized = CustomOpenAiBackend.normalizeBaseUrl(baseUrl)
        if (normalized.isBlank()) return emptyList()
        val rawMap = p.getString(KEY_MODELS_CACHES, null)
        if (!rawMap.isNullOrBlank()) {
            return runCatching {
                val root = JSONObject(rawMap)
                val entry = root.optJSONObject(normalized) ?: return@runCatching emptyList()
                val arr = entry.optJSONArray("models") ?: return@runCatching emptyList()
                parseModelsArray(arr)
            }.getOrDefault(emptyList())
        }
        // Fallback read from single-provider cache written by v1.3.2.
        if (p.getString("models_cache_url", "") != normalized) return emptyList()
        val legacyRaw = p.getString("models_cache_json", null) ?: return emptyList()
        return runCatching { parseModelsArray(JSONArray(legacyRaw)) }.getOrDefault(emptyList())
    }

    fun saveModelsCache(baseUrl: String, models: List<ModelInfo>) {
        val normalized = CustomOpenAiBackend.normalizeBaseUrl(baseUrl)
        if (normalized.isBlank()) return
        val root = runCatching {
            val existing = p.getString(KEY_MODELS_CACHES, null)
            if (existing.isNullOrBlank()) JSONObject() else JSONObject(existing)
        }.getOrDefault(JSONObject())
        val arr = JSONArray()
        for (m in models) {
            arr.put(JSONObject().put("id", m.id).put("ownedBy", m.ownedBy))
        }
        root.put(
            normalized,
            JSONObject()
                .put("cachedAt", System.currentTimeMillis())
                .put("models", arr),
        )
        p.edit().putString(KEY_MODELS_CACHES, root.toString()).apply()
    }

    private fun parseModelsArray(arr: JSONArray): List<ModelInfo> = buildList {
        for (i in 0 until arr.length()) {
            val obj = arr.optJSONObject(i) ?: continue
            val id = obj.optString("id").trim()
            if (id.isNotEmpty()) {
                add(ModelInfo(id = id, ownedBy = obj.optString("ownedBy").trim()))
            }
        }
    }

    companion object {
        private const val KEY_PROVIDERS = "providers_json"
        private const val KEY_ACTIVE_PROVIDER_ID = "active_provider_id"
        private const val KEY_MODELS_CACHES = "models_caches_json"
    }
}
