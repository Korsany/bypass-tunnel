package dev.bypasstunnel.app

import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL

data class ChatMessage(val fromUser: Boolean, val text: String)

data class CustomAiConfig(
    val baseUrl: String = "",
    val apiKey: String = "",
    val model: String = "",
) {
    val isConfigured: Boolean
        get() = baseUrl.isNotBlank() && apiKey.isNotBlank()
}

/** Подключи сюда свою модель. Ошибку бросай исключением: токен тогда вернётся. */
fun interface AiBackend {
    suspend fun reply(history: List<ChatMessage>): String
}

private const val DEFAULT_SYSTEM_PROMPT =
    "Ты встроенный помощник в Android-приложении Bypass Tunnel. Отвечай кратко, по делу и на русском языке, если пользователь не просит другой язык."

private suspend fun callOpenAiChat(
    endpoint: String,
    apiKey: String?,
    model: String,
    history: List<ChatMessage>,
    onHttpError: ((Int, String) -> String?)? = null,
): String = withContext(Dispatchers.IO) {
    val messages = JSONArray().apply {
        put(JSONObject().put("role", "system").put("content", DEFAULT_SYSTEM_PROMPT))
        for (m in history.takeLast(12)) {
            put(
                JSONObject()
                    .put("role", if (m.fromUser) "user" else "assistant")
                    .put("content", m.text),
            )
        }
    }
    val body = JSONObject().apply {
        if (model.isNotBlank()) put("model", model)
        put("messages", messages)
    }.toString()

    val conn = (URL(endpoint).openConnection() as HttpURLConnection).apply {
        requestMethod = "POST"
        doOutput = true
        connectTimeout = 15_000
        readTimeout = 45_000
        setRequestProperty("Content-Type", "application/json; charset=utf-8")
        setRequestProperty("User-Agent", "BypassTunnel/1.3")
        if (!apiKey.isNullOrBlank()) {
            setRequestProperty("Authorization", "Bearer $apiKey")
        }
    }
    try {
        val bytes = body.toByteArray(Charsets.UTF_8)
        conn.setFixedLengthStreamingMode(bytes.size)
        conn.outputStream.use { it.write(bytes) }
        val code = conn.responseCode
        val stream = if (code in 200..299) conn.inputStream else conn.errorStream
        val raw = stream?.bufferedReader(Charsets.UTF_8)?.use { it.readText() }.orEmpty()
        if (code !in 200..299) {
            val customMsg = onHttpError?.invoke(code, raw)
            error(customMsg ?: extractApiError(code, raw))
        }
        val json = JSONObject(raw)
        val content = json.optJSONArray("choices")
            ?.optJSONObject(0)
            ?.optJSONObject("message")
            ?.optString("content")
            ?.trim()
            .orEmpty()
        if (content.isBlank()) error("Пустой ответ от модели")
        content
    } finally {
        conn.disconnect()
    }
}

private fun extractApiError(code: Int, raw: String): String {
    val msg = runCatching {
        val obj = JSONObject(raw)
        obj.optJSONObject("error")?.optString("message")?.takeIf { it.isNotBlank() }
            ?: obj.optString("message").takeIf { it.isNotBlank() }
    }.getOrNull()
    return if (msg != null) "HTTP $code: ${msg.take(120)}" else "HTTP $code"
}

object PollinationsBackend : AiBackend {
    private const val ENDPOINT = "https://text.pollinations.ai/openai"

    override suspend fun reply(history: List<ChatMessage>): String = callOpenAiChat(
        endpoint = ENDPOINT,
        apiKey = null,
        model = "openai",
        history = history,
        onHttpError = { code, raw ->
            if (code == 402 || code == 429) {
                val wait = Regex("""(\d+)\s*s""", RegexOption.IGNORE_CASE).find(raw)?.groupValues?.get(1)
                if (wait != null) "Лимит бесплатного API: подожди ${wait} сек"
                else "Лимит бесплатного API: попробуй через ~45 сек"
            } else {
                null
            }
        },
    )
}

class CustomOpenAiBackend(private val config: CustomAiConfig) : AiBackend {
    private val endpoint: String = normalizeEndpoint(config.baseUrl)

    override suspend fun reply(history: List<ChatMessage>): String = callOpenAiChat(
        endpoint = endpoint,
        apiKey = config.apiKey.trim(),
        model = config.model.trim().ifBlank { "gpt-4o-mini" },
        history = history,
    )

    companion object {
        fun normalizeEndpoint(raw: String): String {
            val base = raw.trim().trimEnd('/')
            return when {
                base.endsWith("/chat/completions") -> base
                base.endsWith("/v1") -> "$base/chat/completions"
                else -> "$base/v1/chat/completions"
            }
        }
    }
}
