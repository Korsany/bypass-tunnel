package dev.bypasstunnel.app

import android.content.Context
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL
import java.util.UUID

/**
 * Anonymous feedback sender. No telemetry, pings, device info, or persistent install IDs.
 */
object FeedbackClient {
    private val baseUrl: String get() = BuildConfig.STATS_BASE.trimEnd('/')
    private val feedbackPath: String get() = BuildConfig.STATS_F

    fun sendFeedback(
        context: Context,
        kind: String,
        rating: Int,
        message: String,
    ): Result<Unit> = runCatching {
        if (baseUrl.isBlank() || feedbackPath.isBlank()) error("Сервер отзывов не настроен")
        val payload = JSONObject().apply {
            // Ephemeral per-request ID avoids colliding on the server's shared anon rate-limit bucket.
            put("install_id", UUID.randomUUID().toString())
            put("app_version", UpdateChecker.currentVersion(context))
            put("kind", kind)
            put("rating", rating.coerceIn(0, 5))
            put("message", message.trim().take(2000))
        }.toString()
        val code = postJson("$baseUrl$feedbackPath", payload)
        if (code !in 200..299) error("HTTP $code")
    }

    private fun postJson(url: String, jsonBody: String): Int {
        val conn = (URL(url).openConnection() as HttpURLConnection).apply {
            requestMethod = "POST"
            doOutput = true
            connectTimeout = 6000
            readTimeout = 6000
            setRequestProperty("Content-Type", "application/json; charset=utf-8")
        }
        return try {
            val bytes = jsonBody.toByteArray(Charsets.UTF_8)
            conn.setFixedLengthStreamingMode(bytes.size)
            conn.outputStream.use { it.write(bytes) }
            conn.responseCode
        } finally {
            conn.disconnect()
        }
    }
}
