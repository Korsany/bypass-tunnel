package dev.bypasstunnel.app

import android.content.Context

/** Локальный баланс. Его можно подделать, поэтому платный API ограничивай на сервере. */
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

    fun loadCustomAi(): CustomAiConfig = CustomAiConfig(
        baseUrl = p.getString("custom_base_url", "").orEmpty(),
        apiKey = p.getString("custom_api_key", "").orEmpty(),
        model = p.getString("custom_model", "").orEmpty(),
        thinkingLevel = ThinkingLevel.fromId(p.getString("thinking_level", null)),
        agentMode = AgentMode.fromId(p.getString("agent_mode", null)),
        maxAgentsPerCall = AiAgents.clampAgents(p.getInt("max_agents_per_call", AiAgents.MAX_AGENTS_LIMIT)),
        maxRounds = AiAgents.clampRounds(p.getInt("max_rounds", AiAgents.MAX_ROUNDS_LIMIT)),
    )

    fun saveCustomAi(config: CustomAiConfig) {
        val prevBase = CustomOpenAiBackend.normalizeBaseUrl(p.getString("custom_base_url", "").orEmpty())
        val nextBase = CustomOpenAiBackend.normalizeBaseUrl(config.baseUrl)
        val edit = p.edit()
            .putString("custom_base_url", config.baseUrl.trim())
            .putString("custom_api_key", config.apiKey.trim())
            .putString("custom_model", config.model.trim())
            .putString("thinking_level", config.thinkingLevel.id)
            .putString("agent_mode", config.agentMode.id)
            .putInt("max_agents_per_call", AiAgents.clampAgents(config.maxAgentsPerCall))
            .putInt("max_rounds", AiAgents.clampRounds(config.maxRounds))
        if (prevBase != nextBase) {
            edit.remove("models_cache_json").remove("models_cache_url").remove("models_cached_at")
        }
        edit.apply()
    }

    fun loadModelsCache(baseUrl: String): List<ModelInfo> {
        val normalized = CustomOpenAiBackend.normalizeBaseUrl(baseUrl)
        if (normalized.isBlank() || p.getString("models_cache_url", "") != normalized) {
            return emptyList()
        }
        val raw = p.getString("models_cache_json", null) ?: return emptyList()
        return runCatching {
            val arr = org.json.JSONArray(raw)
            buildList {
                for (i in 0 until arr.length()) {
                    val obj = arr.optJSONObject(i) ?: continue
                    val id = obj.optString("id").trim()
                    if (id.isNotEmpty()) {
                        add(ModelInfo(id = id, ownedBy = obj.optString("ownedBy").trim()))
                    }
                }
            }
        }.getOrDefault(emptyList())
    }

    fun saveModelsCache(baseUrl: String, models: List<ModelInfo>) {
        val normalized = CustomOpenAiBackend.normalizeBaseUrl(baseUrl)
        val arr = org.json.JSONArray()
        for (m in models) {
            arr.put(org.json.JSONObject().put("id", m.id).put("ownedBy", m.ownedBy))
        }
        p.edit()
            .putString("models_cache_url", normalized)
            .putString("models_cache_json", arr.toString())
            .putLong("models_cached_at", System.currentTimeMillis())
            .apply()
    }
}
