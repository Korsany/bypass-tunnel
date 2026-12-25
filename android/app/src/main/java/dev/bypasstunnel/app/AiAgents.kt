package dev.bypasstunnel.app

import org.json.JSONArray
import org.json.JSONObject
import java.util.UUID

enum class ThinkingLevel(val id: String, val label: String, val note: String) {
    AUTO("auto", "Авто", "Сам выбирает глубину под вопрос"),
    FAST("fast", "Быстрый", "Коротко, без длинных рассуждений"),
    MEDIUM("medium", "Средний", "Ключевые шаги без повторов"),
    DEEP("deep", "Глубокий", "Проверка шагов и альтернатив");

    companion object {
        fun fromId(raw: String?): ThinkingLevel =
            entries.firstOrNull { it.id.equals(raw?.trim(), ignoreCase = true) } ?: AUTO
    }
}

enum class AgentMode(val id: String, val label: String, val shortLabel: String, val note: String) {
    OFF("off", "Выкл", "Выкл", "Обычный чат без субагентов"),
    AUTO("auto", "Авто", "Авто", "Модель сама решает, когда вызывать субагентов"),
    REQUIRED("required", "Принудительно", "Принуд.", "Обязательный вызов субагентов на 1-м шаге");

    companion object {
        fun fromId(raw: String?): AgentMode =
            entries.firstOrNull { it.id.equals(raw?.trim(), ignoreCase = true) } ?: OFF
    }
}

enum class AgentState(val id: String, val label: String) {
    RUNNING("running", "работает…"),
    DONE("done", "готово"),
    FAILED("failed", "ошибка"),
    STOPPED("stopped", "остановлен"),
}

data class AgentRun(
    val id: String = UUID.randomUUID().toString(),
    val title: String,
    val task: String,
    val role: String,
    val model: String,
    val state: AgentState,
    val output: String = "",
    val error: String? = null,
    val ms: Long = 0L,
)

data class AgentSpec(
    val title: String,
    val task: String,
    val role: String,
    val model: String,
)

data class ToolCall(
    val id: String,
    val name: String,
    val arguments: String,
)

object AiAgents {
    const val TOOL_NAME = "spawn_agents"
    const val MIN_AGENTS = 1
    const val MAX_AGENTS_LIMIT = 4
    const val MIN_ROUNDS = 1
    const val MAX_ROUNDS_LIMIT = 6

    const val MAX_TASK_CHARS = 6_000
    const val MAX_ROLE_CHARS = 600
    const val MAX_OUTPUT_CHARS = 12_000
    const val MAX_MODEL_CHARS = 120
    const val TRANSCRIPT_MESSAGES = 12
    const val TRANSCRIPT_MESSAGE_CHARS = 2_000
    const val TRANSCRIPT_TOTAL_CHARS = 12_000

    fun clampAgents(value: Int): Int = value.coerceIn(MIN_AGENTS, MAX_AGENTS_LIMIT)
    fun clampRounds(value: Int): Int = value.coerceIn(MIN_ROUNDS, MAX_ROUNDS_LIMIT)

    fun mainSystemPrompt(
        thinkingLevel: ThinkingLevel,
        agentMode: AgentMode,
        maxAgents: Int,
        toolsActive: Boolean,
    ): String = buildString {
        append(
            "Ты встроенный помощник в Android-приложении Bypass Tunnel. " +
                "Отвечай кратко, по делу и на русском языке, если пользователь не просит другой язык.",
        )
        append("\n\n## Интерактивные виджеты\n")
        append(
            "1. Простые виджеты прямо в чате (счётчик, кликер, ползунок, переключатель, прогресс) — блок ` ```ui ` с JSON:\n" +
                "```ui\n" +
                "{\"title\":\"Кликер\",\"items\":[{\"type\":\"counter\",\"id\":\"c\",\"label\":\"Арбузики\",\"emoji\":\"🍉\",\"value\":0,\"step\":1},{\"type\":\"progress\",\"label\":\"Цель\",\"bind\":\"c\",\"max\":20},{\"type\":\"button\",\"label\":\"Сброс\",\"action\":\"reset\"}]}\n" +
                "```\n" +
                "Типы `items`: `text` (`text`, `bold`, поддерживает `{id}`), `counter` (`id`, `label`, `emoji`, `value`, `step`), `slider` (`id`, `label`, `min`, `max`, `value`, `unit`), `switch` (`id`, `label`, `checked`), `progress` (`label`, `bind` или `value`, `max`), `button` (`label`, `action`: `reset` | `inc:<id>` | `dec:<id>` | `copy:<id>`).\n" +
                "2. Сложные демки, игры, анимации, графики, 3D — самодостаточный HTML/CSS/JS в блоке ` ```widget title=\"Название\" ` (откроется кнопкой в системном браузере, тёмная тема `#121212` / `#F2F2F2`).",
        )
        append("\n\n## Режим\n")
        append(
            when (thinkingLevel) {
                ThinkingLevel.FAST ->
                    "Уровень размышлений: быстрый. Отвечай сразу, без длинных рассуждений."
                ThinkingLevel.MEDIUM ->
                    "Уровень размышлений: средний. Продумывай ход решения, ключевые шаги списком, без повторов."
                ThinkingLevel.DEEP ->
                    "Уровень размышлений: глубокий. Проверяй промежуточные шаги и альтернативы, но в ответ выноси проверенный вывод."
                ThinkingLevel.AUTO ->
                    "Уровень размышлений: авто. Сам выбирай глубину под сложность вопроса."
            },
        )
        if (toolsActive && agentMode != AgentMode.OFF) {
            val capped = clampAgents(maxAgents)
            append("\n\n## Субагенты\n")
            if (agentMode == AgentMode.REQUIRED) {
                append(
                    "У тебя есть инструмент `spawn_agents`. Он обязателен на первом шаге содержательного ответа. " +
                        "Сам отвечай сразу только на приветствие или короткое уточнение.\n",
                )
            } else {
                append(
                    "У тебя есть инструмент `spawn_agents`. Вызывай его, когда задачу полезно разделить на исследование, проверку или расчёт.\n",
                )
            }
            append(
                "- За один вызов можно передать от 1 до $capped задач; они выполняются параллельно.\n" +
                    "- Формулируй `task` полностью: субагент не видит твоего ответа, передавай контекст и специализацию в `role`.\n" +
                    "- Синтезируй отчёты сам, без дословного копирования и без служебных деталей вызова.",
            )
        }
    }

    fun subagentSystemPrompt(role: String): String = buildString {
        append(
            "Ты — субагент помощника Bypass Tunnel. Ведущий агент дал тебе одну узкую задачу; " +
                "ты работаешь в изолированном контексте и возвращаешь готовый результат.\n" +
                "Правила:\n" +
                "- Не задавай вопросов и не проси уточнений: реши задачу с тем, что есть.\n" +
                "- Не пересказывай задание и не пиши вступления.\n" +
                "- Проверяй факты и вычисления; если не уверен, скажи одной строкой.\n" +
                "- Виджеты не делай: это работа ведущего агента.\n" +
                "- Компактно, без воды.",
        )
        val trimmedRole = role.trim()
        if (trimmedRole.isNotEmpty()) {
            append("\n\nСпециализация:\n")
            append(trimmedRole)
        }
    }

    fun toolDefinition(maxAgents: Int): JSONObject {
        val capped = clampAgents(maxAgents)
        return JSONObject()
            .put("type", "function")
            .put(
                "function",
                JSONObject()
                    .put("name", TOOL_NAME)
                    .put(
                        "description",
                        "Запускает субагентов в изолированном контексте параллельно (до $capped за вызов) " +
                            "для исследования, проверки, расчётов или разбора альтернатив.",
                    )
                    .put(
                        "parameters",
                        JSONObject()
                            .put("type", "object")
                            .put(
                                "properties",
                                JSONObject().put(
                                    "tasks",
                                    JSONObject()
                                        .put("type", "array")
                                        .put("minItems", 1)
                                        .put("maxItems", capped)
                                        .put(
                                            "items",
                                            JSONObject()
                                                .put("type", "object")
                                                .put(
                                                    "properties",
                                                    JSONObject()
                                                        .put(
                                                            "title",
                                                            JSONObject()
                                                                .put("type", "string")
                                                                .put("description", "Короткое имя задачи, 2–6 слов."),
                                                        )
                                                        .put(
                                                            "task",
                                                            JSONObject()
                                                                .put("type", "string")
                                                                .put("description", "Полное задание: что проверить, посчитать или вернуть."),
                                                        )
                                                        .put(
                                                            "role",
                                                            JSONObject()
                                                                .put("type", "string")
                                                                .put("description", "Специализация субагента. Необязательно."),
                                                        )
                                                        .put(
                                                            "model",
                                                            JSONObject()
                                                                .put("type", "string")
                                                                .put("description", "id модели для субагента. Необязательно."),
                                                        ),
                                                )
                                                .put("required", JSONArray().put("title").put("task")),
                                        ),
                                ),
                            )
                            .put("required", JSONArray().put("tasks")),
                    ),
            )
    }

    fun parseArgs(raw: String, maxAgents: Int): Result<List<AgentSpec>> {
        if (raw.isBlank()) return Result.failure(IllegalArgumentException("пустые аргументы"))
        val obj = runCatching { JSONObject(raw) }
            .getOrElse { return Result.failure(IllegalArgumentException("не JSON: ${it.message}")) }
        val limit = clampAgents(maxAgents)
        val specs = mutableListOf<AgentSpec>()

        val tasksArr = obj.optJSONArray("tasks")
        if (tasksArr != null) {
            for (i in 0 until tasksArr.length()) {
                if (specs.size >= limit) break
                val item = tasksArr.optJSONObject(i) ?: continue
                val text = clean(item.optString("task"), MAX_TASK_CHARS) ?: continue
                specs += AgentSpec(
                    title = clean(item.optString("title"), 64) ?: headline(text),
                    task = text,
                    role = clean(item.optString("role"), MAX_ROLE_CHARS).orEmpty(),
                    model = clean(item.optString("model"), MAX_MODEL_CHARS).orEmpty(),
                )
            }
        }

        // Flat form fallback: some models skip the tasks array.
        if (specs.isEmpty()) {
            val flatTask = clean(obj.optString("task"), MAX_TASK_CHARS)
            if (flatTask != null) {
                specs += AgentSpec(
                    title = clean(obj.optString("title"), 64) ?: headline(flatTask),
                    task = flatTask,
                    role = clean(obj.optString("role"), MAX_ROLE_CHARS).orEmpty(),
                    model = clean(obj.optString("model"), MAX_MODEL_CHARS).orEmpty(),
                )
            }
        }

        if (specs.isEmpty()) {
            return Result.failure(IllegalArgumentException("ни одной задачи в tasks"))
        }
        return Result.success(specs)
    }

    fun buildTranscript(history: List<ChatMessage>): String {
        val picked = mutableListOf<String>()
        var total = 0
        for (msg in history.asReversed()) {
            if (picked.size >= TRANSCRIPT_MESSAGES) break
            val body = msg.text.trim()
            if (body.isEmpty()) continue
            val clipped = if (body.length > TRANSCRIPT_MESSAGE_CHARS) {
                body.take(TRANSCRIPT_MESSAGE_CHARS) + "…"
            } else {
                body
            }
            val role = if (msg.fromUser) "пользователь" else "ассистент"
            val line = "$role: $clipped\n"
            total += line.length
            picked += line
            if (total >= TRANSCRIPT_TOTAL_CHARS) break
        }
        picked.reverse()
        val combined = picked.joinToString("")
        return if (combined.length > TRANSCRIPT_TOTAL_CHARS) {
            "…" + combined.takeLast(TRANSCRIPT_TOTAL_CHARS)
        } else {
            combined
        }
    }

    fun renderReports(runs: List<AgentRun>): String {
        if (runs.isEmpty()) return "Субагенты не дали результата."
        val out = StringBuilder()
        runs.forEachIndexed { idx, run ->
            val stateLabel = when (run.state) {
                AgentState.DONE -> String.format(java.util.Locale.US, "%.1f с", run.ms / 1000.0)
                AgentState.STOPPED -> "остановлен"
                else -> "ошибка"
            }
            val modelPart = if (run.model.isBlank()) "" else " · ${run.model}"
            out.append("[субагент ${idx + 1} · «${run.title}» · $stateLabel$modelPart]\n")
            if (!run.error.isNullOrBlank()) {
                out.append("Ошибка: ${run.error}\n")
            }
            val body = run.output.trim()
            out.append(if (body.isEmpty()) "Пустой отчёт." else body)
            out.append("\n\n")
        }
        return clamp(out.toString(), MAX_OUTPUT_CHARS * MAX_AGENTS_LIMIT)
    }

    fun clamp(text: String, limit: Int): String =
        if (text.length <= limit) text else text.take(limit) + "…"

    private fun clean(value: String?, limit: Int): String? {
        val trimmed = value?.trim().orEmpty()
        if (trimmed.isEmpty() || trimmed == "null") return null
        return trimmed.take(limit)
    }

    private fun headline(text: String): String {
        val line = text.lineSequence().firstOrNull()?.trim().orEmpty().ifEmpty { text.trim() }
        return if (line.length <= 48) line else line.take(47).trimEnd() + "…"
    }
}
