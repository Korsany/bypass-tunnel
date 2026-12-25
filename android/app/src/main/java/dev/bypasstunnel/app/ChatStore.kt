package dev.bypasstunnel.app

import android.content.Context
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.util.UUID

data class ChatMessage(
    val fromUser: Boolean,
    val text: String,
    val id: String = UUID.randomUUID().toString(),
    val reasoning: String = "",
    val reasoningMs: Long = 0L,
    val agents: List<AgentRun> = emptyList(),
    val status: String? = null, // null | "stopped" | "error"
    val createdAt: Long = System.currentTimeMillis(),
)

data class Conversation(
    val id: String = UUID.randomUUID().toString(),
    var title: String = "Новый чат",
    var updatedAt: Long = System.currentTimeMillis(),
    val messages: MutableList<ChatMessage> = mutableListOf(),
) {
    fun meta(): ConversationMeta {
        val preview = messages.asReversed()
            .firstOrNull { it.fromUser }
            ?.text
            ?.let { shortenTitle(it, 64) }
            .orEmpty()
        return ConversationMeta(
            id = id,
            title = title,
            updatedAt = updatedAt,
            messageCount = messages.size,
            preview = preview,
        )
    }

    fun updateAutoTitle() {
        val firstUser = messages.firstOrNull { it.fromUser }?.text ?: return
        title = shortenTitle(firstUser, 44).ifBlank { "Новый чат" }
    }

    /**
     * Prepares a retry/regenerate:
     * - for a user message: keeps it and drops everything after it;
     * - for an assistant message: drops it and everything after it so the preceding user prompt re-runs.
     */
    fun prepareRetry(msgId: String): Boolean {
        val idx = messages.indexOfFirst { it.id == msgId }
        if (idx < 0) return false
        val target = messages[idx]
        if (target.fromUser) {
            while (messages.size > idx + 1) messages.removeAt(messages.lastIndex)
        } else {
            while (messages.size > idx) messages.removeAt(messages.lastIndex)
            if (messages.lastOrNull()?.fromUser != true) return false
        }
        updatedAt = System.currentTimeMillis()
        return true
    }

    companion object {
        fun shortenTitle(raw: String, limit: Int): String {
            val clean = raw.replace(Regex("\\s+"), " ").trim()
            return if (clean.length <= limit) clean else clean.take(limit).trimEnd() + "…"
        }
    }
}

data class ConversationMeta(
    val id: String,
    val title: String,
    val updatedAt: Long,
    val messageCount: Int,
    val preview: String,
)

/**
 * Local JSON storage for AI chats under filesDir/ai_chats (excluded from .zip settings backup).
 */
class ChatStore(context: Context) {
    private val appCtx = context.applicationContext
    private val dir = File(appCtx.filesDir, "ai_chats").apply { mkdirs() }
    private val prefs = appCtx.getSharedPreferences("ai_tokens", Context.MODE_PRIVATE)

    var lastActiveChatId: String
        get() = prefs.getString(KEY_LAST_CHAT_ID, "").orEmpty()
        set(value) = prefs.edit().putString(KEY_LAST_CHAT_ID, value).apply()

    fun list(): List<ConversationMeta> {
        val files = dir.listFiles { f -> f.isFile && f.extension == "json" }.orEmpty()
        return files.mapNotNull { file ->
            runCatching { parseConversation(file.readText(Charsets.UTF_8)).meta() }.getOrNull()
        }.sortedByDescending { it.updatedAt }
    }

    fun load(id: String): Conversation? {
        if (id.isBlank()) return null
        val file = fileFor(id)
        if (!file.isFile) return null
        return runCatching { parseConversation(file.readText(Charsets.UTF_8)) }.getOrNull()
    }

    fun save(conv: Conversation) {
        if (conv.messages.isEmpty()) return
        conv.updatedAt = System.currentTimeMillis()
        val json = serializeConversation(conv).toString()
        val target = fileFor(conv.id)
        val tmp = File(dir, "${conv.id}.json.tmp")
        tmp.writeText(json, Charsets.UTF_8)
        if (!tmp.renameTo(target)) {
            target.writeText(json, Charsets.UTF_8)
            tmp.delete()
        }
        lastActiveChatId = conv.id
    }

    fun delete(id: String) {
        fileFor(id).delete()
        if (lastActiveChatId == id) {
            lastActiveChatId = list().firstOrNull()?.id.orEmpty()
        }
    }

    private fun fileFor(id: String): File {
        val safe = id.replace(Regex("[^a-zA-Z0-9_-]"), "")
        return File(dir, "$safe.json")
    }

    private fun serializeConversation(conv: Conversation): JSONObject = JSONObject().apply {
        put("id", conv.id)
        put("title", conv.title)
        put("updatedAt", conv.updatedAt)
        val msgs = JSONArray()
        for (m in conv.messages) {
            msgs.put(JSONObject().apply {
                put("id", m.id)
                put("fromUser", m.fromUser)
                put("text", m.text)
                if (m.reasoning.isNotEmpty()) put("reasoning", m.reasoning)
                if (m.reasoningMs > 0L) put("reasoningMs", m.reasoningMs)
                if (m.status != null) put("status", m.status)
                put("createdAt", m.createdAt)
                if (m.agents.isNotEmpty()) {
                    val agentsArr = JSONArray()
                    for (a in m.agents) {
                        agentsArr.put(JSONObject().apply {
                            put("id", a.id)
                            put("title", a.title)
                            put("task", a.task)
                            put("role", a.role)
                            put("model", a.model)
                            put("state", a.state.id)
                            put("output", a.output)
                            if (a.error != null) put("error", a.error)
                            put("ms", a.ms)
                        })
                    }
                    put("agents", agentsArr)
                }
            })
        }
        put("messages", msgs)
    }

    private fun parseConversation(raw: String): Conversation {
        val obj = JSONObject(raw)
        val conv = Conversation(
            id = obj.optString("id").ifBlank { UUID.randomUUID().toString() },
            title = obj.optString("title").ifBlank { "Новый чат" },
            updatedAt = obj.optLong("updatedAt", 0L),
        )
        val msgs = obj.optJSONArray("messages") ?: JSONArray()
        for (i in 0 until msgs.length()) {
            val m = msgs.optJSONObject(i) ?: continue
            val agentsList = mutableListOf<AgentRun>()
            val agentsArr = m.optJSONArray("agents")
            if (agentsArr != null) {
                for (j in 0 until agentsArr.length()) {
                    val a = agentsArr.optJSONObject(j) ?: continue
                    val stateId = a.optString("state")
                    val state = AgentState.entries.firstOrNull { it.id == stateId } ?: AgentState.DONE
                    agentsList += AgentRun(
                        id = a.optString("id").ifBlank { UUID.randomUUID().toString() },
                        title = a.optString("title"),
                        task = a.optString("task"),
                        role = a.optString("role"),
                        model = a.optString("model"),
                        state = state,
                        output = a.optString("output"),
                        error = a.optString("error").takeIf { it.isNotEmpty() && it != "null" },
                        ms = a.optLong("ms", 0L),
                    )
                }
            }
            conv.messages += ChatMessage(
                fromUser = m.optBoolean("fromUser"),
                text = m.optString("text"),
                id = m.optString("id").ifBlank { UUID.randomUUID().toString() },
                reasoning = m.optString("reasoning"),
                reasoningMs = m.optLong("reasoningMs", 0L),
                agents = agentsList,
                status = m.optString("status").takeIf { it.isNotEmpty() && it != "null" },
                createdAt = m.optLong("createdAt", 0L),
            )
        }
        return conv
    }

    companion object {
        private const val KEY_LAST_CHAT_ID = "ai_chats_last_id"
    }
}
