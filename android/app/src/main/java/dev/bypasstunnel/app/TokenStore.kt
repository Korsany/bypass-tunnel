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
}
