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
    )

    fun saveCustomAi(config: CustomAiConfig) {
        p.edit()
            .putString("custom_base_url", config.baseUrl.trim())
            .putString("custom_api_key", config.apiKey.trim())
            .putString("custom_model", config.model.trim())
            .apply()
    }
}
