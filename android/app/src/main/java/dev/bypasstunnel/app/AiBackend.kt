package dev.bypasstunnel.app

import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.job
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URI
import java.net.URL
import java.util.UUID

data class ChatMessage(val fromUser: Boolean, val text: String)

data class ModelInfo(
    val id: String,
    val ownedBy: String = "",
)

data class AiProviderProfile(
    val id: String = UUID.randomUUID().toString(),
    val name: String = "",
    val baseUrl: String = "",
    val apiKey: String = "",
    val model: String = "",
) {
    val isConfigured: Boolean
        get() = baseUrl.isNotBlank() && apiKey.isNotBlank()

    val displayName: String
        get() = name.trim().ifBlank {
            runCatching { URI(CustomOpenAiBackend.normalizeBaseUrl(baseUrl)).host }
                .getOrNull()
                ?.takeIf { it.isNotBlank() }
                ?: "Провайдер"
        }
}

data class CustomAiConfig(
    val baseUrl: String = "",
    val apiKey: String = "",
    val model: String = "",
    val thinkingLevel: ThinkingLevel = ThinkingLevel.AUTO,
    val agentMode: AgentMode = AgentMode.OFF,
    val maxAgentsPerCall: Int = AiAgents.MAX_AGENTS_LIMIT,
    val maxRounds: Int = AiAgents.MAX_ROUNDS_LIMIT,
) {
    val isConfigured: Boolean
        get() = baseUrl.isNotBlank() && apiKey.isNotBlank()
}

data class ChatTurnResult(
    val text: String,
    val agents: List<AgentRun> = emptyList(),
    val toolsFallbackUsed: Boolean = false,
)

/** Ошибку бросай исключением: токен тогда вернётся. */
fun interface AiBackend {
    suspend fun reply(history: List<ChatMessage>): String

    suspend fun replyTurn(
        history: List<ChatMessage>,
        onAgentUpdate: (AgentRun) -> Unit,
    ): ChatTurnResult = ChatTurnResult(text = reply(history))
}

private class HttpApiException(
    val status: Int,
    val rawBody: String,
    message: String,
) : RuntimeException(message)

private suspend fun executeHttp(
    url: String,
    method: String,
    apiKey: String?,
    jsonBody: String? = null,
    readTimeoutMs: Int = 45_000,
    onHttpError: ((Int, String) -> String?)? = null,
): String = withContext(Dispatchers.IO) {
    val conn = (URL(url).openConnection() as HttpURLConnection).apply {
        requestMethod = method
        connectTimeout = 15_000
        readTimeout = readTimeoutMs
        setRequestProperty("User-Agent", "BypassTunnel/1.3")
        if (!apiKey.isNullOrBlank()) {
            setRequestProperty("Authorization", "Bearer $apiKey")
        }
        if (jsonBody != null) {
            doOutput = true
            setRequestProperty("Content-Type", "application/json; charset=utf-8")
        }
    }
    val cancelHandle = currentCoroutineContext().job.invokeOnCompletion { cause ->
        if (cause is CancellationException) {
            Thread { runCatching { conn.disconnect() } }.start()
        }
    }
    try {
        if (jsonBody != null) {
            val bytes = jsonBody.toByteArray(Charsets.UTF_8)
            conn.setFixedLengthStreamingMode(bytes.size)
            conn.outputStream.use { it.write(bytes) }
        }
        val code = conn.responseCode
        val stream = if (code in 200..299) conn.inputStream else conn.errorStream
        val raw = stream?.bufferedReader(Charsets.UTF_8)?.use { it.readText() }.orEmpty()
        if (code !in 200..299) {
            val customMsg = onHttpError?.invoke(code, raw)
            throw HttpApiException(code, raw, customMsg ?: extractApiError(code, raw))
        }
        raw
    } finally {
        cancelHandle.dispose()
        conn.disconnect()
    }
}

private fun extractApiError(code: Int, raw: String): String {
    val msg = runCatching {
        val obj = JSONObject(raw)
        obj.optJSONObject("error")?.optString("message")?.takeIf { it.isNotBlank() }
            ?: obj.optString("message").takeIf { it.isNotBlank() }
    }.getOrNull()
    return if (msg != null) "HTTP $code: ${msg.take(180)}" else "HTTP $code"
}

private fun isToolRejection(err: HttpApiException): Boolean {
    if (err.status != 400 && err.status != 422) return false
    val lowered = err.rawBody.lowercase()
    return lowered.contains("tool") || lowered.contains("function") || lowered.contains("tool_choice")
}

private fun buildHistoryMessages(
    history: List<ChatMessage>,
    systemPrompt: String,
): MutableList<JSONObject> = mutableListOf<JSONObject>().apply {
    add(JSONObject().put("role", "system").put("content", systemPrompt))
    for (m in history.takeLast(12)) {
        val content = if (m.fromUser) m.text else AiWidgets.stripWidgets(m.text)
        add(
            JSONObject()
                .put("role", if (m.fromUser) "user" else "assistant")
                .put("content", content),
        )
    }
}

private fun parseToolCalls(message: JSONObject): List<ToolCall> {
    val arr = message.optJSONArray("tool_calls") ?: return emptyList()
    return buildList {
        for (i in 0 until arr.length()) {
            val obj = arr.optJSONObject(i) ?: continue
            val fn = obj.optJSONObject("function") ?: continue
            val name = fn.optString("name").trim()
            if (name.isEmpty()) continue
            val id = obj.optString("id").trim().ifEmpty { "call_$i" }
            val args = when (val raw = fn.opt("arguments")) {
                is String -> raw
                is JSONObject -> raw.toString()
                else -> ""
            }
            add(ToolCall(id = id, name = name, arguments = args))
        }
    }
}

private fun toWireToolCalls(calls: List<ToolCall>): JSONArray = JSONArray().apply {
    for (c in calls) {
        put(
            JSONObject()
                .put("id", c.id)
                .put("type", "function")
                .put(
                    "function",
                    JSONObject()
                        .put("name", c.name)
                        .put("arguments", c.arguments),
                ),
        )
    }
}

class PollinationsBackend(
    private val thinkingLevel: ThinkingLevel = ThinkingLevel.AUTO,
) : AiBackend {
    override suspend fun reply(history: List<ChatMessage>): String {
        val systemPrompt = AiAgents.mainSystemPrompt(
            thinkingLevel = thinkingLevel,
            agentMode = AgentMode.OFF,
            maxAgents = 0,
            toolsActive = false,
        )
        val body = JSONObject()
            .put("model", "openai")
            .put("messages", JSONArray(buildHistoryMessages(history, systemPrompt)))
            .toString()

        val raw = executeHttp(
            url = ENDPOINT,
            method = "POST",
            apiKey = null,
            jsonBody = body,
            onHttpError = { code, rawBody ->
                if (code == 402 || code == 429) {
                    val wait = Regex("""(\d+)\s*s""", RegexOption.IGNORE_CASE).find(rawBody)?.groupValues?.get(1)
                    if (wait != null) "Лимит бесплатного API: подожди $wait сек"
                    else "Лимит бесплатного API: попробуй через ~45 сек"
                } else {
                    null
                }
            },
        )
        val content = JSONObject(raw)
            .optJSONArray("choices")
            ?.optJSONObject(0)
            ?.optJSONObject("message")
            ?.optString("content")
            ?.trim()
            .orEmpty()
        if (content.isBlank()) error("Пустой ответ от модели")
        return content
    }

    companion object {
        private const val ENDPOINT = "https://text.pollinations.ai/openai"
    }
}

class CustomOpenAiBackend(private val config: CustomAiConfig) : AiBackend {
    private val baseUrl: String = normalizeBaseUrl(config.baseUrl)
    private val chatEndpoint: String = "$baseUrl/chat/completions"
    private val apiKey: String = config.apiKey.trim()
    private val mainModel: String = config.model.trim().ifBlank { "gpt-4o-mini" }

    override suspend fun reply(history: List<ChatMessage>): String =
        replyTurn(history) {}.text

    override suspend fun replyTurn(
        history: List<ChatMessage>,
        onAgentUpdate: (AgentRun) -> Unit,
    ): ChatTurnResult {
        val maxAgents = AiAgents.clampAgents(config.maxAgentsPerCall)
        val maxRounds = AiAgents.clampRounds(config.maxRounds)
        val initialMode = when (config.agentMode) {
            AgentMode.OFF -> MODE_NO_TOOLS
            AgentMode.AUTO -> MODE_TOOLS_AUTO
            AgentMode.REQUIRED -> MODE_TOOLS_REQUIRED
        }

        var toolsEnabled = initialMode < MODE_NO_TOOLS
        var forceFirst = initialMode == MODE_TOOLS_REQUIRED
        var toolsFallbackUsed = false
        val allRuns = mutableListOf<AgentRun>()
        val transcript = AiAgents.buildTranscript(history)
        val toolDef = AiAgents.toolDefinition(maxAgents)

        val messages = buildHistoryMessages(
            history = history,
            systemPrompt = AiAgents.mainSystemPrompt(
                thinkingLevel = config.thinkingLevel,
                agentMode = config.agentMode,
                maxAgents = maxAgents,
                toolsActive = toolsEnabled,
            ),
        )

        var lastContent = ""

        for (round in 0 until maxRounds) {
            val startMode = when {
                !toolsEnabled -> MODE_NO_TOOLS
                forceFirst -> MODE_TOOLS_REQUIRED
                else -> MODE_TOOLS_AUTO
            }
            val (message, usedMode) = callRoundWithFallback(
                messages = messages,
                toolDef = toolDef,
                startMode = startMode,
            )
            if (usedMode > startMode && startMode < MODE_NO_TOOLS) {
                toolsFallbackUsed = true
            }
            if (usedMode == MODE_NO_TOOLS) {
                toolsEnabled = false
            }

            val content = message.optString("content").let { if (it == "null") "" else it.trim() }
            if (content.isNotEmpty()) lastContent = content

            val toolCalls = parseToolCalls(message)
            if (toolCalls.isEmpty() || !toolsEnabled) {
                if (lastContent.isBlank()) error("Пустой ответ от модели")
                return ChatTurnResult(
                    text = lastContent,
                    agents = allRuns.toList(),
                    toolsFallbackUsed = toolsFallbackUsed,
                )
            }

            messages += JSONObject()
                .put("role", "assistant")
                .put("content", content)
                .put("tool_calls", toWireToolCalls(toolCalls))
            forceFirst = false

            val jobs = mutableListOf<Pair<Int, AgentSpec>>()
            val callErrors = arrayOfNulls<String>(toolCalls.size)

            toolCalls.forEachIndexed { idx, call ->
                if (call.name != AiAgents.TOOL_NAME) {
                    callErrors[idx] = "неизвестный инструмент: ${call.name}"
                    return@forEachIndexed
                }
                val parsed = AiAgents.parseArgs(call.arguments, maxAgents)
                parsed.onSuccess { specs ->
                    for (spec in specs) {
                        if (jobs.size >= maxAgents) break
                        jobs += idx to spec
                    }
                }.onFailure { err ->
                    callErrors[idx] = err.message ?: "ошибка аргументов"
                }
            }

            val runningPairs = jobs.map { (callIdx, spec) ->
                val model = spec.model.trim().ifBlank { mainModel }
                val run = AgentRun(
                    title = spec.title,
                    task = spec.task,
                    role = spec.role,
                    model = model,
                    state = AgentState.RUNNING,
                )
                callIdx to run
            }

            for ((_, run) in runningPairs) {
                allRuns += run
                onAgentUpdate(run)
            }

            val finishedPairs = try {
                coroutineScope {
                    runningPairs.map { (callIdx, run) ->
                        async {
                            val finished = runSubagent(run, transcript)
                            onAgentUpdate(finished)
                            callIdx to finished
                        }
                    }.awaitAll()
                }
            } catch (e: CancellationException) {
                for (i in allRuns.indices) {
                    if (allRuns[i].state == AgentState.RUNNING) {
                        val stopped = allRuns[i].copy(state = AgentState.STOPPED)
                        allRuns[i] = stopped
                        onAgentUpdate(stopped)
                    }
                }
                throw e
            }

            val byId = finishedPairs.associate { it.second.id to it.second }
            for (i in allRuns.indices) {
                byId[allRuns[i].id]?.let { allRuns[i] = it }
            }

            val perCall = Array(toolCalls.size) { mutableListOf<AgentRun>() }
            for ((callIdx, run) in finishedPairs) {
                perCall[callIdx] += run
            }

            toolCalls.forEachIndexed { idx, call ->
                val err = callErrors[idx]
                val body = if (err != null) {
                    "Ошибка аргументов инструмента: $err. Исправь вызов."
                } else {
                    AiAgents.renderReports(perCall[idx])
                }
                messages += JSONObject()
                    .put("role", "tool")
                    .put("tool_call_id", call.id)
                    .put("content", body)
            }
        }

        // Round cap reached: ask once more without tools for a clean final synthesis.
        val finalMsg = callRound(messages, toolDef, MODE_NO_TOOLS)
        val finalText = finalMsg.optString("content").let { if (it == "null") "" else it.trim() }
            .ifBlank { lastContent }
        if (finalText.isBlank()) error("Пустой ответ от модели")
        return ChatTurnResult(
            text = finalText,
            agents = allRuns.toList(),
            toolsFallbackUsed = toolsFallbackUsed,
        )
    }

    private suspend fun callRoundWithFallback(
        messages: List<JSONObject>,
        toolDef: JSONObject,
        startMode: Int,
    ): Pair<JSONObject, Int> {
        var mode = startMode
        while (true) {
            try {
                return callRound(messages, toolDef, mode) to mode
            } catch (e: HttpApiException) {
                if (mode < MODE_NO_TOOLS && isToolRejection(e)) {
                    mode++
                    continue
                }
                throw e
            }
        }
    }

    private suspend fun callRound(
        messages: List<JSONObject>,
        toolDef: JSONObject,
        mode: Int,
    ): JSONObject {
        val body = JSONObject()
            .put("model", mainModel)
            .put("stream", false)
            .put("messages", JSONArray(messages))
        if (mode < MODE_NO_TOOLS) {
            body.put("tools", JSONArray().put(toolDef))
            body.put("tool_choice", if (mode == MODE_TOOLS_REQUIRED) "required" else "auto")
        }
        val raw = executeHttp(
            url = chatEndpoint,
            method = "POST",
            apiKey = apiKey,
            jsonBody = body.toString(),
            readTimeoutMs = 90_000,
        )
        return JSONObject(raw)
            .optJSONArray("choices")
            ?.optJSONObject(0)
            ?.optJSONObject("message")
            ?: error("Пустой ответ от модели")
    }

    private suspend fun runSubagent(run: AgentRun, transcript: String): AgentRun {
        val started = System.currentTimeMillis()
        val prompt = buildString {
            if (transcript.isNotBlank()) {
                append("Контекст разговора пользователя с ведущим агентом:\n")
                append(transcript.trim())
                append("\n\n")
            }
            append("Задача от ведущего агента:\n")
            append(run.task.trim())
            append("\n\nВерни готовый результат без вступления и пересказа задания.")
        }
        val messages = JSONArray()
            .put(JSONObject().put("role", "system").put("content", AiAgents.subagentSystemPrompt(run.role)))
            .put(JSONObject().put("role", "user").put("content", prompt))
        val body = JSONObject()
            .put("model", run.model.ifBlank { mainModel })
            .put("stream", false)
            .put("messages", messages)
            .toString()

        return try {
            val raw = executeHttp(
                url = chatEndpoint,
                method = "POST",
                apiKey = apiKey,
                jsonBody = body,
                readTimeoutMs = 90_000,
            )
            val content = JSONObject(raw)
                .optJSONArray("choices")
                ?.optJSONObject(0)
                ?.optJSONObject("message")
                ?.optString("content")
                ?.let { if (it == "null") "" else it.trim() }
                .orEmpty()
            val ms = System.currentTimeMillis() - started
            if (content.isBlank()) {
                run.copy(state = AgentState.FAILED, error = "субагент вернул пустой ответ", ms = ms)
            } else {
                run.copy(
                    state = AgentState.DONE,
                    output = AiAgents.clamp(content, AiAgents.MAX_OUTPUT_CHARS),
                    error = null,
                    ms = ms,
                )
            }
        } catch (e: CancellationException) {
            throw e
        } catch (e: Exception) {
            val ms = System.currentTimeMillis() - started
            run.copy(
                state = AgentState.FAILED,
                error = (e.message ?: "ошибка запроса").take(400),
                ms = ms,
            )
        }
    }

    companion object {
        private const val MODE_TOOLS_REQUIRED = 0
        private const val MODE_TOOLS_AUTO = 1
        private const val MODE_NO_TOOLS = 2

        fun normalizeBaseUrl(raw: String): String {
            var base = raw.trim().trimEnd('/')
            if (base.isEmpty()) return ""
            if (base.endsWith("/chat/completions")) {
                base = base.removeSuffix("/chat/completions").trimEnd('/')
            }
            if (base.endsWith("/models")) {
                base = base.removeSuffix("/models").trimEnd('/')
            }
            return if (base.endsWith("/v1")) base else "$base/v1"
        }

        fun normalizeEndpoint(raw: String): String {
            val base = normalizeBaseUrl(raw)
            return if (base.isEmpty()) "" else "$base/chat/completions"
        }

        suspend fun fetchModels(baseUrl: String, apiKey: String): List<ModelInfo> {
            val base = normalizeBaseUrl(baseUrl)
            if (base.isEmpty()) error("Укажи Base URL")
            val raw = executeHttp(
                url = "$base/models",
                method = "GET",
                apiKey = apiKey.trim().ifBlank { null },
                readTimeoutMs = 20_000,
            )
            val arr = runCatching {
                val obj = JSONObject(raw)
                obj.optJSONArray("data")
            }.getOrNull() ?: runCatching { JSONArray(raw) }.getOrNull() ?: JSONArray()

            val seen = HashSet<String>()
            val result = mutableListOf<ModelInfo>()
            for (i in 0 until arr.length()) {
                val item = arr.optJSONObject(i) ?: continue
                val id = item.optString("id").trim()
                if (id.isEmpty() || !seen.add(id)) continue
                val owner = item.optString("owned_by").let { if (it == "null") "" else it.trim() }
                result += ModelInfo(id = id, ownedBy = owner)
            }
            result.sortBy { it.id.lowercase() }
            return result
        }
    }
}
