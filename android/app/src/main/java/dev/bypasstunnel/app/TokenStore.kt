package dev.bypasstunnel.app

import android.content.Context

/** Локальные баллы и уровень для мини-игры «Туннель-пазл». */
class TokenStore(context: Context) {
    private val p = context.applicationContext.getSharedPreferences("ai_tokens", Context.MODE_PRIVATE)

    val tokens: Int
        get() = p.getInt("tokens", 0)
    val level: Int
        get() = p.getInt("level", 1)

    /** Начисляет баллы и переводит на следующий уровень одной записью. */
    fun completeLevel(reward: Int) {
        p.edit().putInt("tokens", tokens + reward).putInt("level", level + 1).apply()
    }
}
