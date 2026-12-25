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
import java.util.TreeMap
import java.util.UUID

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
    val streamEnabled: Boolean = true,
) {
    val isConfigured: Boolean
        get() = baseUrl.isNotBlank() && apiKey.isNotBlank()
}

sealed class AiStreamEvent {
    data class ReasoningDelta(val text: String) : AiStreamEvent()
    data class ContentDelta(val text: String) : AiStreamEvent()
    data class AgentUpdate(val run: AgentRun) : AiStreamEvent()
}

data class ChatTurnResult(
    val text: String,
    val reasoning: String = "",
    val reasoningMs: Long = 0L,
    val agents: List<AgentRun> = emptyList(),
    val toolsFallbackUsed: Boolean = false,
    val nonStreamNote: String? = null,
)

/** Ошибку бросай исключением: токен тогда вернётся. */
fun interface AiBackend {
    suspend fun reply(history: List<ChatMessage>): String

    suspend fun replyTurn(
        history: List<ChatMessage>,
        onEvent: (AiStreamEvent) -> Unit,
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
        add(
            JSONObject()
                .put("role", if (m.fromUser) "user" else "assistant")
                .put("content", m.text),
        )
    }
}

private fun optNonNullString(obj: JSONObject, key: String): String {
    val v = obj.opt(key)
    return if (v is String && v != "null") v else ""
}

/** Extracts text whether provider returns a plain string or an array of `{type:"text", text:"..."}` parts. */
private fun extractTextField(obj: JSONObject, key: String): String {
    val v = obj.opt(key) ?: return ""
    return when (v) {
        is String -> if (v == "null") "" else v
        is JSONArray -> buildString {
            for (i in 0 until v.length()) {
                val part = v.opt(i)
                when (part) {
                    is String -> append(part)
                    is JSONObject -> {
                        val t = optNonNullString(part, "text")
                        if (t.isNotEmpty()) append(t)
                    }
                }
            }
        }
        else -> ""
    }
}

private fun parseToolCalls(message: JSONObject): List<ToolCall> {
    val arr = message.optJSONArray("tool_calls") ?: return emptyList()
    return buildList {
        for (i in 0 until arr.length()) {
            val obj = arr.optJSONObject(i) ?: continue
            val fn = obj.optJSONObject("function") ?: continue
            val name = optNonNullString(fn, "name").trim()
            if (name.isEmpty()) continue
            val id = optNonNullString(obj, "id").trim().ifEmpty { "call_$i" }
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

/** Stitches streamed OpenAI tool_call delta chunks by index. */
private class ToolAccumulator {
    private class Slot(var id: String = "", var name: String = "", val args: StringBuilder = StringBuilder())
    private val slots = TreeMap<Int, Slot>()

    fun apply(deltaArr: JSONArray) {
        for (i in 0 until deltaArr.length()) {
            val raw = deltaArr.optJSONObject(i) ?: continue
            val idx = raw.optInt("index", i)
            val slot = slots.getOrPut(idx) { Slot() }
            val id = optNonNullString(raw, "id")
            if (id.isNotEmpty()) slot.id = id
            val fn = raw.optJSONObject("function") ?: continue
            val name = optNonNullString(fn, "name")
            if (name.isNotEmpty()) slot.name = name
            val args = optNonNullString(fn, "arguments")
            if (args.isNotEmpty()) slot.args.append(args)
        }
    }

    fun finish(): List<ToolCall> = slots.entries.mapNotNull { (idx, slot) ->
        if (slot.name.isBlank()) return@mapNotNull null
        ToolCall(
            id = slot.id.ifBlank { "call_$idx" },
            name = slot.name,
            arguments = slot.args.toString(),
        )
    }
}

private data class RoundOutcome(
    val content: String,
    val reasoning: String,
    val reasoningMs: Long,
    val toolCalls: List<ToolCall>,
    val nonStreamNote: String? = null,
)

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
            ?.let { optNonNullString(it, "content").trim() }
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
        onEvent: (AiStreamEvent) -> Unit,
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
        var nonStreamNote: String? = null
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

        val totalContent = StringBuilder()
        val totalReasoning = StringBuilder()
        var totalReasoningMs = 0L

        for (round in 0 until maxRounds) {
            val startMode = when {
                !toolsEnabled -> MODE_NO_TOOLS
                forceFirst -> MODE_TOOLS_REQUIRED
                else -> MODE_TOOLS_AUTO
            }
            val (outcome, usedMode) = callRoundWithFallback(
                messages = messages,
                toolDef = toolDef,
                startMode = startMode,
                onEvent = onEvent,
            )
            if (usedMode > startMode && startMode < MODE_NO_TOOLS) {
                toolsFallbackUsed = true
            }
            if (usedMode == MODE_NO_TOOLS) {
                toolsEnabled = false
            }
            if (outcome.nonStreamNote != null) {
                nonStreamNote = outcome.nonStreamNote
            }

            if (outcome.reasoning.isNotEmpty()) {
                totalReasoning.append(outcome.reasoning)
            }
            totalReasoningMs += outcome.reasoningMs
            if (outcome.content.isNotEmpty()) {
                totalContent.append(outcome.content)
            }

            val toolCalls = outcome.toolCalls
            if (toolCalls.isEmpty() || !toolsEnabled) {
                val finalText = totalContent.toString().trim()
                if (finalText.isBlank()) error("Пустой ответ от модели")
                return ChatTurnResult(
                    text = finalText,
                    reasoning = totalReasoning.toString().trim(),
                    reasoningMs = totalReasoningMs,
                    agents = allRuns.toList(),
                    toolsFallbackUsed = toolsFallbackUsed,
                    nonStreamNote = nonStreamNote,
                )
            }

            messages += JSONObject()
                .put("role", "assistant")
                .put("content", outcome.content)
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
                callIdx to AgentRun(
                    title = spec.title,
                    task = spec.task,
                    role = spec.role,
                    model = model,
                    state = AgentState.RUNNING,
                )
            }

            for ((_, run) in runningPairs) {
                allRuns += run
                onEvent(AiStreamEvent.AgentUpdate(run))
            }

            val finishedPairs = try {
                coroutineScope {
                    runningPairs.map { (callIdx, run) ->
                        async {
                            val finished = runSubagent(run, transcript)
                            onEvent(AiStreamEvent.AgentUpdate(finished))
                            callIdx to finished
                        }
                    }.awaitAll()
                }
            } catch (e: CancellationException) {
                for (i in allRuns.indices) {
                    if (allRuns[i].state == AgentState.RUNNING) {
                        val stopped = allRuns[i].copy(state = AgentState.STOPPED)
                        allRuns[i] = stopped
                        onEvent(AiStreamEvent.AgentUpdate(stopped))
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

        // Round cap reached: one final streaming round without tools for synthesis.
        val finalOutcome = callRoundStream(messages, toolDef, MODE_NO_TOOLS, onEvent)
        if (finalOutcome.reasoning.isNotEmpty()) totalReasoning.append(finalOutcome.reasoning)
        totalReasoningMs += finalOutcome.reasoningMs
        if (finalOutcome.content.isNotEmpty()) totalContent.append(finalOutcome.content)
        val finalText = totalContent.toString().trim()
        if (finalText.isBlank()) error("Пустой ответ от модели")
        return ChatTurnResult(
            text = finalText,
            reasoning = totalReasoning.toString().trim(),
            reasoningMs = totalReasoningMs,
            agents = allRuns.toList(),
            toolsFallbackUsed = toolsFallbackUsed,
        )
    }

    private suspend fun callRoundWithFallback(
        messages: List<JSONObject>,
        toolDef: JSONObject,
        startMode: Int,
        onEvent: (AiStreamEvent) -> Unit,
    ): Pair<RoundOutcome, Int> {
        var mode = startMode
        while (true) {
            try {
                return callRoundStream(messages, toolDef, mode, onEvent) to mode
            } catch (e: HttpApiException) {
                if (mode < MODE_NO_TOOLS && isToolRejection(e)) {
                    mode++
                    continue
                }
                throw e
            }
        }
    }

    private suspend fun callRoundStream(
        messages: List<JSONObject>,
        toolDef: JSONObject,
        mode: Int,
        onEvent: (AiStreamEvent) -> Unit,
    ): RoundOutcome = withContext(Dispatchers.IO) {
        val wantStream = config.streamEnabled
        val body = JSONObject()
            .put("model", mainModel)
            .put("stream", wantStream)
            .put("messages", JSONArray(messages))
        if (mode < MODE_NO_TOOLS) {
            body.put("tools", JSONArray().put(toolDef))
            body.put("tool_choice", if (mode == MODE_TOOLS_REQUIRED) "required" else "auto")
        }

        val conn = (URL(chatEndpoint).openConnection() as HttpURLConnection).apply {
            requestMethod = "POST"
            doOutput = true
            useCaches = false
            connectTimeout = 15_000
            readTimeout = 120_000
            setRequestProperty("User-Agent", "BypassTunnel/1.3")
            setRequestProperty("Content-Type", "application/json; charset=utf-8")
            setRequestProperty("Accept", if (wantStream) "text/event-stream" else "application/json")
            // Prevent transparent gzip buffering that stalls live SSE chunks until stream end.
            setRequestProperty("Accept-Encoding", "identity")
            setRequestProperty("Cache-Control", "no-cache")
            if (apiKey.isNotBlank()) {
                setRequestProperty("Authorization", "Bearer $apiKey")
            }
        }
        val cancelHandle = currentCoroutineContext().job.invokeOnCompletion { cause ->
            if (cause is CancellationException) {
                Thread { runCatching { conn.disconnect() } }.start()
            }
        }
        try {
            val bytes = body.toString().toByteArray(Charsets.UTF_8)
            conn.setFixedLengthStreamingMode(bytes.size)
            conn.outputStream.use { it.write(bytes) }

            val code = conn.responseCode
            if (code !in 200..299) {
                val raw = conn.errorStream?.bufferedReader(Charsets.UTF_8)?.use { it.readText() }.orEmpty()
                throw HttpApiException(code, raw, extractApiError(code, raw))
            }

            val contentType = conn.contentType.orEmpty().lowercase()
            val input = conn.inputStream
            if (!wantStream || contentType.contains("json")) {
                val raw = input.bufferedReader(Charsets.UTF_8).use { it.readText() }
                if (raw.trimStart().startsWith("{")) {
                    val obj = JSONObject(raw)
                    val msg = obj.optJSONArray("choices")
                        ?.optJSONObject(0)
                        ?.optJSONObject("message")
                        ?: error("Пустой ответ от модели")
                    val reasoning = extractTextField(msg, "reasoning_content")
                        .ifEmpty { extractTextField(msg, "reasoning") }
                    val content = extractTextField(msg, "content")
                    if (reasoning.isNotEmpty()) onEvent(AiStreamEvent.ReasoningDelta(reasoning))
                    if (content.isNotEmpty()) onEvent(AiStreamEvent.ContentDelta(content))
                    return@withContext RoundOutcome(
                        content = content,
                        reasoning = reasoning,
                        reasoningMs = 0L,
                        toolCalls = parseToolCalls(msg),
                        nonStreamNote = if (wantStream) "Провайдер ответил без стрима (JSON)" else null,
                    )
                }
                val dec = SseDecoder()
                val contentBuf = StringBuilder()
                val reasoningBuf = StringBuilder()
                val tools = ToolAccumulator()
                for (payload in dec.push(raw.toByteArray(Charsets.UTF_8)) + dec.finish()) {
                    if (payload.trim() != "[DONE]") {
                        processSsePayload(payload, contentBuf, reasoningBuf, tools, onEvent)
                    }
                }
                return@withContext RoundOutcome(
                    content = contentBuf.toString(),
                    reasoning = reasoningBuf.toString(),
                    reasoningMs = 0L,
                    toolCalls = tools.finish(),
                )
            }

            val decoder = SseDecoder()
            val buf = ByteArray(1024)
            val contentBuf = StringBuilder()
            val reasoningBuf = StringBuilder()
            val rawFallback = StringBuilder()
            val tools = ToolAccumulator()
            var seenEvent = false
            var reasoningStartMs: Long? = null
            var reasoningTotalMs = 0L
            var done = false

            while (!done) {
                val read = input.read(buf)
                if (read < 0) break
                if (!seenEvent && rawFallback.length < 256 * 1024) {
                    rawFallback.append(String(buf, 0, read, Charsets.UTF_8))
                }
                val payloads = decoder.push(buf, read)
                for (payload in payloads) {
                    seenEvent = true
                    if (payload.trim() == "[DONE]") {
                        done = true
                        break
                    }
                    val hadContent = contentBuf.length
                    val hadReasoning = reasoningBuf.length
                    processSsePayload(payload, contentBuf, reasoningBuf, tools, onEvent)
                    if (reasoningBuf.length > hadReasoning && reasoningStartMs == null) {
                        reasoningStartMs = System.currentTimeMillis()
                    }
                    if (contentBuf.length > hadContent && reasoningStartMs != null) {
                        reasoningTotalMs += System.currentTimeMillis() - reasoningStartMs
                        reasoningStartMs = null
                    }
                }
            }
            if (!done) {
                for (payload in decoder.finish()) {
                    seenEvent = true
                    if (payload.trim() != "[DONE]") {
                        processSsePayload(payload, contentBuf, reasoningBuf, tools, onEvent)
                    }
                }
            }
            // Fallback for proxies that return plain JSON without application/json header.
            if (!seenEvent && rawFallback.toString().trimStart().startsWith("{")) {
                val msg = JSONObject(rawFallback.toString())
                    .optJSONArray("choices")
                    ?.optJSONObject(0)
                    ?.optJSONObject("message")
                    ?: error("Пустой ответ от модели")
                val reasoning = extractTextField(msg, "reasoning_content")
                    .ifEmpty { extractTextField(msg, "reasoning") }
                val content = extractTextField(msg, "content")
                if (reasoning.isNotEmpty()) onEvent(AiStreamEvent.ReasoningDelta(reasoning))
                if (content.isNotEmpty()) onEvent(AiStreamEvent.ContentDelta(content))
                return@withContext RoundOutcome(
                    content = content,
                    reasoning = reasoning,
                    reasoningMs = 0L,
                    toolCalls = parseToolCalls(msg),
                    nonStreamNote = "Провайдер ответил без стрима (JSON)",
                )
            }
            if (reasoningStartMs != null) {
                reasoningTotalMs += System.currentTimeMillis() - reasoningStartMs
            }

            RoundOutcome(
                content = contentBuf.toString(),
                reasoning = reasoningBuf.toString(),
                reasoningMs = reasoningTotalMs,
                toolCalls = tools.finish(),
            )
        } finally {
            cancelHandle.dispose()
            conn.disconnect()
        }
    }

    private fun processSsePayload(
        payload: String,
        contentBuf: StringBuilder,
        reasoningBuf: StringBuilder,
        tools: ToolAccumulator,
        onEvent: (AiStreamEvent) -> Unit,
    ) {
        val chunk = runCatching { JSONObject(payload) }.getOrNull() ?: return
        val choices = chunk.optJSONArray("choices") ?: return
        for (i in 0 until choices.length()) {
            val delta = choices.optJSONObject(i)?.optJSONObject("delta") ?: continue
            val reasoning = extractTextField(delta, "reasoning_content")
                .ifEmpty { extractTextField(delta, "reasoning") }
            if (reasoning.isNotEmpty()) {
                reasoningBuf.append(reasoning)
                onEvent(AiStreamEvent.ReasoningDelta(reasoning))
            }
            val content = extractTextField(delta, "content")
            if (content.isNotEmpty()) {
                contentBuf.append(content)
                onEvent(AiStreamEvent.ContentDelta(content))
            }
            val toolCalls = delta.optJSONArray("tool_calls")
            if (toolCalls != null && toolCalls.length() > 0) {
                tools.apply(toolCalls)
            }
        }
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
                ?.let { optNonNullString(it, "content").trim() }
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
                val owner = optNonNullString(item, "owned_by").trim()
                result += ModelInfo(id = id, ownedBy = owner)
            }
            result.sortBy { it.id.lowercase() }
            return result
        }
    }
}
