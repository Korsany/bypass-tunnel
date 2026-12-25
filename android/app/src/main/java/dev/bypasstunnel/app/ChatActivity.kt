package dev.bypasstunnel.app

import android.annotation.SuppressLint
import android.app.Dialog
import android.content.Intent
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.net.Uri
import android.os.Bundle
import android.text.Editable
import android.text.InputType
import android.text.TextUtils
import android.text.TextWatcher
import android.view.Gravity
import android.view.MotionEvent
import android.view.View
import android.view.ViewGroup
import android.webkit.JavascriptInterface
import android.webkit.WebResourceRequest
import android.webkit.WebSettings
import android.webkit.WebView
import android.webkit.WebViewClient
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.HorizontalScrollView
import android.widget.ImageButton
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.SeekBar
import android.widget.TextView
import android.widget.Toast
import androidx.appcompat.app.AppCompatActivity
import androidx.lifecycle.lifecycleScope
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import com.google.android.material.textfield.TextInputEditText
import com.google.android.material.textfield.TextInputLayout
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.util.Locale

class ChatActivity : AppCompatActivity() {
    private val history = mutableListOf<ChatMessage>()
    private val widgetWebViews = mutableListOf<WebView>()
    private lateinit var store: TokenStore
    private lateinit var balancePill: LinearLayout
    private lateinit var balanceIcon: ImageView
    private lateinit var balanceCount: TextView
    private lateinit var modelChip: TextView
    private lateinit var thinkingChip: TextView
    private lateinit var agentsChip: TextView
    private lateinit var costHint: TextView
    private lateinit var messages: LinearLayout
    private lateinit var scroll: ScrollView
    private lateinit var greeting: TextView
    private lateinit var input: EditText
    private lateinit var send: ImageButton
    private var activeJob: Job? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        store = TokenStore(this)

        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(getColor(R.color.bg_surface))
        }

        val header = LinearLayout(this).apply {
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(16), dp(12), dp(16), dp(8))
        }
        header.addView(ImageButton(this).apply {
            setImageResource(R.drawable.ic_back)
            background = getDrawable(R.drawable.bg_glass_icon_btn)
            scaleType = ImageView.ScaleType.CENTER_INSIDE
            setPadding(dp(8), dp(8), dp(8), dp(8))
            contentDescription = "Назад"
            setOnClickListener { finish() }
        }, LinearLayout.LayoutParams(dp(40), dp(40)))

        header.addView(label("Чат с ИИ", 20f).apply {
            setTypeface(typeface, Typeface.BOLD)
            setPadding(dp(12), 0, 0, 0)
        }, LinearLayout.LayoutParams(0, -2, 1f))

        balancePill = LinearLayout(this).apply {
            gravity = Gravity.CENTER_VERTICAL
            background = rounded(R.color.bg_card, 20)
            setPadding(dp(12), dp(8), dp(13), dp(8))
            isClickable = true
            isFocusable = true
            setOnClickListener {
                if (store.activeProvider() != null) {
                    showProvidersDialog()
                } else {
                    startActivity(Intent(this@ChatActivity, PuzzleActivity::class.java))
                }
            }
        }
        balanceIcon = ImageView(this).apply {
            setImageResource(R.drawable.ic_token)
            contentDescription = null
        }
        balancePill.addView(balanceIcon, LinearLayout.LayoutParams(dp(16), dp(16)).apply { marginEnd = dp(6) })
        balanceCount = label("", 14f).apply {
            setTypeface(typeface, Typeface.BOLD)
        }
        balancePill.addView(balanceCount)
        header.addView(balancePill, LinearLayout.LayoutParams(-2, -2).apply { marginEnd = dp(8) })

        header.addView(ImageButton(this).apply {
            setImageResource(R.drawable.ic_pro)
            background = getDrawable(R.drawable.bg_glass_icon_btn)
            scaleType = ImageView.ScaleType.CENTER_INSIDE
            setPadding(dp(10), dp(10), dp(10), dp(10))
            setColorFilter(getColor(R.color.text_primary))
            contentDescription = "Провайдеры ИИ"
            setOnClickListener { showProvidersDialog() }
        }, LinearLayout.LayoutParams(dp(40), dp(40)))

        root.addView(header)

        // Compact control bar: active provider/model picker, thinking level, multi-agent limits & mode.
        val controlsScroll = HorizontalScrollView(this).apply {
            isHorizontalScrollBarEnabled = false
            setPadding(dp(16), 0, dp(16), dp(6))
        }
        val controlsRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }
        modelChip = makeChip {
            val active = store.activeProvider()
            if (active != null) {
                showModelPickerDialog(active.baseUrl, active.apiKey, active.model) { picked ->
                    store.upsertProvider(active.copy(model = picked), makeActive = true)
                    refreshControls()
                }
            } else {
                showProvidersDialog()
            }
        }
        thinkingChip = makeChip { showThinkingDialog() }
        agentsChip = makeChip { showAgentsDialog() }

        controlsRow.addView(modelChip, LinearLayout.LayoutParams(-2, -2).apply { marginEnd = dp(8) })
        controlsRow.addView(thinkingChip, LinearLayout.LayoutParams(-2, -2).apply { marginEnd = dp(8) })
        controlsRow.addView(agentsChip, LinearLayout.LayoutParams(-2, -2))
        controlsScroll.addView(controlsRow)
        root.addView(controlsScroll)

        messages = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(18), dp(8), dp(18), dp(8))
        }
        scroll = ScrollView(this).apply { addView(messages) }
        greeting = label("Чем помочь?", 24f).apply {
            gravity = Gravity.CENTER
            setTypeface(typeface, Typeface.BOLD)
            setTextColor(getColor(R.color.text_secondary))
        }
        val body = FrameLayout(this)
        body.addView(scroll, FrameLayout.LayoutParams(-1, -1))
        body.addView(greeting, FrameLayout.LayoutParams(-1, -1))
        root.addView(body, LinearLayout.LayoutParams(-1, 0, 1f))

        val composer = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            background = rounded(R.color.bg_card, 22)
            setPadding(dp(16), dp(10), dp(10), dp(10))
        }
        input = EditText(this).apply {
            hint = "Напиши сообщение"
            background = null
            textSize = 15f
            maxLines = 6
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE or
                InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
            setTextColor(getColor(R.color.text_primary))
            setHintTextColor(getColor(R.color.text_secondary))
        }
        composer.addView(input, LinearLayout.LayoutParams(-1, -2))
        val bottom = LinearLayout(this).apply {
            gravity = Gravity.CENTER_VERTICAL
            setPadding(0, dp(4), 0, 0)
        }
        costHint = label("1 сообщение = 1 токен", 12f, R.color.text_secondary).apply {
            setOnClickListener { showProvidersDialog() }
        }
        bottom.addView(costHint, LinearLayout.LayoutParams(0, -2, 1f))
        send = ImageButton(this).apply {
            setImageResource(R.drawable.ic_send_up)
            background = rounded(R.color.mono_light, 22)
            scaleType = ImageView.ScaleType.CENTER_INSIDE
            setPadding(dp(10), dp(10), dp(10), dp(10))
            contentDescription = "Отправить"
            setOnClickListener {
                if (activeJob?.isActive == true) {
                    activeJob?.cancel()
                } else {
                    submit()
                }
            }
        }
        bottom.addView(send, LinearLayout.LayoutParams(dp(44), dp(44)))
        composer.addView(bottom)
        root.addView(composer, LinearLayout.LayoutParams(-1, -2).apply { setMargins(dp(14), dp(4), dp(14), dp(12)) })

        setInsetContent(root)
    }

    override fun onResume() {
        super.onResume()
        refreshControls()
    }

    override fun onDestroy() {
        for (wv in widgetWebViews) {
            runCatching { wv.destroy() }
        }
        widgetWebViews.clear()
        super.onDestroy()
    }

    private fun makeChip(onClick: () -> Unit): TextView = label("", 12f, R.color.text_primary).apply {
        background = GradientDrawable().apply {
            setColor(getColor(R.color.bg_card))
            cornerRadius = dp(16).toFloat()
            setStroke(dp(1), getColor(R.color.divider))
        }
        setPadding(dp(12), dp(6), dp(12), dp(6))
        maxLines = 1
        ellipsize = TextUtils.TruncateAt.END
        isClickable = true
        isFocusable = true
        setOnClickListener { onClick() }
    }

    private fun refreshControls() {
        val active = store.activeProvider()
        val cfg = store.loadCustomAi()
        if (active != null) {
            balanceIcon.visibility = View.GONE
            balanceCount.text = "API"
            costHint.text = "${active.displayName} · без токенов ›"
            modelChip.visibility = View.VISIBLE
            val modelLabel = active.model.trim().ifBlank { "gpt-4o-mini" }
            modelChip.text = "Модель: ${shortenModel(modelLabel)}"
        } else {
            balanceIcon.visibility = View.VISIBLE
            balanceCount.text = store.tokens.toString()
            costHint.text = "1 сообщение = 1 токен · провайдеры ›"
            modelChip.visibility = View.GONE
        }

        thinkingChip.text = "Мышление: ${cfg.thinkingLevel.label}"

        agentsChip.text = if (cfg.agentMode == AgentMode.OFF) {
            "Агенты: Выкл"
        } else {
            "Агенты: ${cfg.agentMode.shortLabel} · ${cfg.maxAgentsPerCall}×${cfg.maxRounds}"
        }
        agentsChip.alpha = if (active == null && cfg.agentMode != AgentMode.OFF) 0.55f else 1f
    }

    private fun shortenModel(raw: String): String {
        val tail = raw.substringAfterLast('/')
        return if (tail.length <= 22) tail else tail.take(21) + "…"
    }

    private fun showThinkingDialog() {
        val cur = store.loadCustomAi()
        val levels = ThinkingLevel.entries
        val titles = levels.map { "${it.label} — ${it.note}" }.toTypedArray()
        val checked = levels.indexOf(cur.thinkingLevel).coerceAtLeast(0)

        MaterialAlertDialogBuilder(this)
            .setTitle("Уровень размышлений")
            .setSingleChoiceItems(titles, checked) { dialog, which ->
                store.saveAiPreferences(
                    thinkingLevel = levels[which],
                    agentMode = cur.agentMode,
                    maxAgentsPerCall = cur.maxAgentsPerCall,
                    maxRounds = cur.maxRounds,
                )
                refreshControls()
                dialog.dismiss()
            }
            .setNegativeButton("Отмена", null)
            .show()
    }

    private fun showAgentsDialog(onSaved: (() -> Unit)? = null) {
        val cur = store.loadCustomAi()
        var selectedMode = cur.agentMode
        var maxAgents = cur.maxAgentsPerCall
        var maxRounds = cur.maxRounds

        val container = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(18), dp(8), dp(18), dp(4))
        }

        if (!cur.isConfigured) {
            container.addView(label(
                "Субагенты (tool calling) работают со своим OpenAI-совместимым API. На встроенном Pollinations они не запускаются.",
                12f,
                R.color.text_secondary,
            ).apply { setPadding(0, 0, 0, dp(10)) })
        }

        container.addView(label("Режим", 13f).apply {
            setTypeface(typeface, Typeface.BOLD)
            setPadding(0, 0, 0, dp(6))
        })

        val modeRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, 0, 0, dp(4))
        }
        val modeNote = label(selectedMode.note, 12f, R.color.text_secondary).apply {
            setPadding(0, dp(4), 0, dp(14))
        }
        val modeButtons = mutableMapOf<AgentMode, TextView>()

        fun paintModes() {
            modeButtons.forEach { (mode, btn) ->
                val active = mode == selectedMode
                btn.background = GradientDrawable().apply {
                    setColor(getColor(if (active) R.color.mono_light else R.color.bg_card_elevated))
                    cornerRadius = dp(12).toFloat()
                }
                btn.setTextColor(getColor(if (active) R.color.mono_ink else R.color.text_primary))
            }
            modeNote.text = selectedMode.note
        }

        AgentMode.entries.forEachIndexed { idx, mode ->
            val btn = label(mode.shortLabel, 13f).apply {
                gravity = Gravity.CENTER
                setTypeface(typeface, Typeface.BOLD)
                setPadding(dp(8), dp(9), dp(8), dp(9))
                isClickable = true
                isFocusable = true
                setOnClickListener {
                    selectedMode = mode
                    paintModes()
                }
            }
            modeButtons[mode] = btn
            modeRow.addView(btn, LinearLayout.LayoutParams(0, -2, 1f).apply {
                if (idx > 0) marginStart = dp(6)
            })
        }
        paintModes()
        container.addView(modeRow)
        container.addView(modeNote)

        val agentsValue = label("Макс. субагентов за вызов: $maxAgents", 13f).apply {
            setPadding(0, 0, 0, dp(2))
        }
        val agentsSeek = SeekBar(this).apply {
            max = AiAgents.MAX_AGENTS_LIMIT - AiAgents.MIN_AGENTS
            progress = maxAgents - AiAgents.MIN_AGENTS
            setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
                override fun onProgressChanged(sb: SeekBar?, progress: Int, fromUser: Boolean) {
                    maxAgents = AiAgents.MIN_AGENTS + progress
                    agentsValue.text = "Макс. субагентов за вызов: $maxAgents"
                }
                override fun onStartTrackingTouch(sb: SeekBar?) = Unit
                override fun onStopTrackingTouch(sb: SeekBar?) = Unit
            })
        }
        container.addView(agentsValue)
        container.addView(agentsSeek, LinearLayout.LayoutParams(-1, -2).apply { bottomMargin = dp(12) })

        val roundsValue = label("Макс. раундов за ответ: $maxRounds", 13f).apply {
            setPadding(0, 0, 0, dp(2))
        }
        val roundsSeek = SeekBar(this).apply {
            max = AiAgents.MAX_ROUNDS_LIMIT - AiAgents.MIN_ROUNDS
            progress = maxRounds - AiAgents.MIN_ROUNDS
            setOnSeekBarChangeListener(object : SeekBar.OnSeekBarChangeListener {
                override fun onProgressChanged(sb: SeekBar?, progress: Int, fromUser: Boolean) {
                    maxRounds = AiAgents.MIN_ROUNDS + progress
                    roundsValue.text = "Макс. раундов за ответ: $maxRounds"
                }
                override fun onStartTrackingTouch(sb: SeekBar?) = Unit
                override fun onStopTrackingTouch(sb: SeekBar?) = Unit
            })
        }
        container.addView(roundsValue)
        container.addView(roundsSeek, LinearLayout.LayoutParams(-1, -2).apply { bottomMargin = dp(6) })

        container.addView(label(
            "Если провайдер не поддерживает tool calling, чат автоматически откатится к обычному ответу. Во время работы кнопку отправки можно нажать, чтобы остановить запрос и всех субагентов.",
            12f,
            R.color.text_secondary,
        ).apply { setPadding(0, dp(6), 0, 0) })

        MaterialAlertDialogBuilder(this)
            .setTitle("Мультиагентность")
            .setView(container)
            .setPositiveButton("Сохранить") { _, _ ->
                store.saveAiPreferences(
                    thinkingLevel = cur.thinkingLevel,
                    agentMode = selectedMode,
                    maxAgentsPerCall = maxAgents,
                    maxRounds = maxRounds,
                )
                refreshControls()
                onSaved?.invoke()
            }
            .setNegativeButton("Отмена", null)
            .show()
    }

    private fun showModelPickerDialog(
        baseUrl: String,
        apiKey: String,
        currentModel: String,
        onPicked: (String) -> Unit,
    ) {
        if (baseUrl.isBlank()) {
            Toast.makeText(this, "Сначала укажи Base URL", Toast.LENGTH_SHORT).show()
            return
        }

        val container = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(16), dp(8), dp(16), 0)
        }

        val topRow = LinearLayout(this).apply {
            gravity = Gravity.CENTER_VERTICAL
            setPadding(0, 0, 0, dp(8))
        }
        val status = label("", 12f, R.color.text_secondary)
        val refreshBtn = ImageButton(this).apply {
            setImageResource(R.drawable.ic_refresh)
            background = getDrawable(R.drawable.bg_glass_icon_btn)
            scaleType = ImageView.ScaleType.CENTER_INSIDE
            setPadding(dp(8), dp(8), dp(8), dp(8))
            setColorFilter(getColor(R.color.text_primary))
            contentDescription = "Обновить список моделей"
        }
        topRow.addView(status, LinearLayout.LayoutParams(0, -2, 1f))
        topRow.addView(refreshBtn, LinearLayout.LayoutParams(dp(36), dp(36)))
        container.addView(topRow)

        val search = EditText(this).apply {
            hint = "Поиск модели…"
            textSize = 14f
            maxLines = 1
            background = rounded(R.color.bg_card_elevated, 12)
            setPadding(dp(12), dp(9), dp(12), dp(9))
            setTextColor(getColor(R.color.text_primary))
            setHintTextColor(getColor(R.color.text_secondary))
        }
        container.addView(search, LinearLayout.LayoutParams(-1, -2).apply { bottomMargin = dp(8) })

        val listHost = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        val listScroll = ScrollView(this).apply { addView(listHost) }
        val maxHeight = (resources.displayMetrics.heightPixels * 0.45f).toInt()
        container.addView(listScroll, LinearLayout.LayoutParams(-1, maxHeight))

        var cachedModels: List<ModelInfo> = store.loadModelsCache(baseUrl)
        val dialog = MaterialAlertDialogBuilder(this)
            .setTitle("Выбор модели")
            .setView(container)
            .setNegativeButton("Закрыть", null)
            .create()

        fun renderList(query: String) {
            listHost.removeAllViews()
            val needle = query.trim().lowercase(Locale.ROOT)
            val rows = buildList {
                add(ModelInfo(id = "auto", ownedBy = "router"))
                addAll(cachedModels.filterNot { it.id.equals("auto", ignoreCase = true) })
            }.filter { m ->
                needle.isEmpty() ||
                    m.id.lowercase(Locale.ROOT).contains(needle) ||
                    m.ownedBy.lowercase(Locale.ROOT).contains(needle)
            }
            if (rows.isEmpty()) {
                listHost.addView(label("Ничего не нашлось", 13f, R.color.text_secondary).apply {
                    gravity = Gravity.CENTER
                    setPadding(0, dp(20), 0, dp(20))
                })
                return
            }
            for (m in rows) {
                val active = m.id == currentModel.trim() ||
                    (currentModel.isBlank() && m.id == "auto")
                val row = LinearLayout(this).apply {
                    orientation = LinearLayout.HORIZONTAL
                    gravity = Gravity.CENTER_VERTICAL
                    background = rounded(if (active) R.color.bg_card_elevated else R.color.bg_surface, 12)
                    setPadding(dp(12), dp(10), dp(12), dp(10))
                    isClickable = true
                    isFocusable = true
                    setOnClickListener {
                        onPicked(m.id)
                        dialog.dismiss()
                    }
                }
                val textCol = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
                textCol.addView(label(if (m.id == "auto") "Auto" else m.id, 14f).apply {
                    setTypeface(typeface, if (active) Typeface.BOLD else Typeface.NORMAL)
                    maxLines = 1
                    ellipsize = TextUtils.TruncateAt.END
                })
                if (m.ownedBy.isNotEmpty()) {
                    textCol.addView(label(m.ownedBy, 11f, R.color.text_secondary).apply {
                        maxLines = 1
                        ellipsize = TextUtils.TruncateAt.END
                    })
                }
                row.addView(textCol, LinearLayout.LayoutParams(0, -2, 1f))
                if (active) {
                    row.addView(label("✓", 14f, R.color.mono_light).apply {
                        setTypeface(typeface, Typeface.BOLD)
                        setPadding(dp(8), 0, 0, 0)
                    })
                }
                listHost.addView(row, LinearLayout.LayoutParams(-1, -2).apply { bottomMargin = dp(4) })
            }
        }

        fun fetchAndUpdate() {
            status.text = "Загрузка /models…"
            refreshBtn.isEnabled = false
            refreshBtn.alpha = 0.5f
            lifecycleScope.launch {
                try {
                    val models = CustomOpenAiBackend.fetchModels(baseUrl, apiKey)
                    withContext(Dispatchers.Main) {
                        cachedModels = models
                        store.saveModelsCache(baseUrl, models)
                        status.text = "${models.size} моделей · кэш обновлён"
                        renderList(search.text.toString())
                    }
                } catch (e: CancellationException) {
                    throw e
                } catch (e: Exception) {
                    status.text = "Ошибка: ${e.message ?: "не удалось загрузить"}"
                } finally {
                    refreshBtn.isEnabled = true
                    refreshBtn.alpha = 1f
                }
            }
        }

        search.addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) = Unit
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) = Unit
            override fun afterTextChanged(s: Editable?) {
                renderList(s?.toString().orEmpty())
            }
        })
        refreshBtn.setOnClickListener { fetchAndUpdate() }

        renderList("")
        if (cachedModels.isNotEmpty()) {
            status.text = "${cachedModels.size} моделей (из кэша)"
        } else {
            fetchAndUpdate()
        }
        dialog.show()
    }

    private fun showProvidersDialog() {
        val container = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(16), dp(8), dp(16), dp(4))
        }
        val listHost = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        val scrollBox = ScrollView(this).apply { addView(listHost) }
        val maxListHeight = (resources.displayMetrics.heightPixels * 0.48f).toInt()
        container.addView(scrollBox, LinearLayout.LayoutParams(-1, maxListHeight.coerceAtMost(dp(360))))

        val addBtn = label("+ Добавить провайдер", 14f, R.color.mono_ink).apply {
            background = rounded(R.color.mono_light, 14)
            gravity = Gravity.CENTER
            setTypeface(typeface, Typeface.BOLD)
            setPadding(dp(12), dp(11), dp(12), dp(11))
            isClickable = true
            isFocusable = true
        }
        container.addView(addBtn, LinearLayout.LayoutParams(-1, -2).apply { topMargin = dp(10) })

        val agentsBtn = label("", 12f, R.color.text_secondary).apply {
            gravity = Gravity.CENTER
            setPadding(dp(4), dp(10), dp(4), dp(2))
            isClickable = true
            isFocusable = true
        }
        container.addView(agentsBtn)

        val dialog = MaterialAlertDialogBuilder(this)
            .setTitle("Провайдеры ИИ")
            .setView(container)
            .setNegativeButton("Закрыть", null)
            .create()

        fun paintAgentsBtn() {
            val latest = store.loadCustomAi()
            agentsBtn.text = "Мышление: ${latest.thinkingLevel.label} · Агенты: ${latest.agentMode.shortLabel} (${latest.maxAgentsPerCall}×${latest.maxRounds}) ›"
        }

        fun renderProviders() {
            listHost.removeAllViews()
            val providers = store.loadProviders()
            val activeId = store.activeProvider()?.id.orEmpty()

            // Built-in Pollinations row
            val freeActive = activeId.isEmpty()
            val freeRow = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                background = GradientDrawable().apply {
                    setColor(getColor(if (freeActive) R.color.bg_card_elevated else R.color.bg_card))
                    cornerRadius = dp(12).toFloat()
                    setStroke(dp(1), getColor(if (freeActive) R.color.mono_light else R.color.divider))
                }
                setPadding(dp(12), dp(10), dp(12), dp(10))
                isClickable = true
                isFocusable = true
                setOnClickListener {
                    store.setActiveProvider("")
                    refreshControls()
                    renderProviders()
                }
            }
            val freeCol = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
            freeCol.addView(label("Pollinations (встроенный)", 14f).apply {
                setTypeface(typeface, if (freeActive) Typeface.BOLD else Typeface.NORMAL)
            })
            freeCol.addView(label("Бесплатно · тратятся токены", 11f, R.color.text_secondary))
            freeRow.addView(freeCol, LinearLayout.LayoutParams(0, -2, 1f))
            if (freeActive) {
                freeRow.addView(label("✓", 14f, R.color.mono_light).apply {
                    setTypeface(typeface, Typeface.BOLD)
                })
            }
            listHost.addView(freeRow, LinearLayout.LayoutParams(-1, -2).apply { bottomMargin = dp(8) })

            if (providers.isEmpty()) {
                listHost.addView(
                    label(
                        "Свои провайдеры не добавлены. Подключи OpenRouter, Groq, Gemini, ReformBoss или OmniRoute — ключи хранятся только на устройстве и не попадают в бэкап.",
                        12f,
                        R.color.text_secondary,
                    ).apply { setPadding(dp(4), dp(4), dp(4), dp(4)) },
                )
            }

            for (p in providers) {
                val active = p.id == activeId
                val row = LinearLayout(this).apply {
                    orientation = LinearLayout.HORIZONTAL
                    gravity = Gravity.CENTER_VERTICAL
                    background = GradientDrawable().apply {
                        setColor(getColor(if (active) R.color.bg_card_elevated else R.color.bg_card))
                        cornerRadius = dp(12).toFloat()
                        setStroke(dp(1), getColor(if (active) R.color.mono_light else R.color.divider))
                    }
                    setPadding(dp(12), dp(10), dp(8), dp(10))
                    isClickable = true
                    isFocusable = true
                    setOnClickListener {
                        if (p.isConfigured) {
                            store.setActiveProvider(p.id)
                            refreshControls()
                            renderProviders()
                        } else {
                            showProviderEditorDialog(p) {
                                refreshControls()
                                renderProviders()
                            }
                        }
                    }
                }
                val col = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
                col.addView(label(p.displayName, 14f).apply {
                    setTypeface(typeface, if (active) Typeface.BOLD else Typeface.NORMAL)
                    maxLines = 1
                    ellipsize = TextUtils.TruncateAt.END
                })
                val sub = if (p.isConfigured) {
                    val m = p.model.ifBlank { "gpt-4o-mini" }
                    "${shortenModel(m)} · ${CustomOpenAiBackend.normalizeBaseUrl(p.baseUrl).removePrefix("https://").removePrefix("http://")}"
                } else {
                    "Не указан URL или ключ"
                }
                col.addView(label(sub, 11f, R.color.text_secondary).apply {
                    maxLines = 1
                    ellipsize = TextUtils.TruncateAt.END
                })
                row.addView(col, LinearLayout.LayoutParams(0, -2, 1f))
                if (active) {
                    row.addView(label("✓", 14f, R.color.mono_light).apply {
                        setTypeface(typeface, Typeface.BOLD)
                        setPadding(dp(4), 0, dp(4), 0)
                    })
                }
                row.addView(label("✎", 14f, R.color.text_secondary).apply {
                    setPadding(dp(8), dp(4), dp(8), dp(4))
                    isClickable = true
                    isFocusable = true
                    setOnClickListener {
                        showProviderEditorDialog(p) {
                            refreshControls()
                            renderProviders()
                        }
                    }
                })
                row.addView(label("×", 18f, R.color.status_error).apply {
                    setPadding(dp(8), dp(2), dp(8), dp(2))
                    isClickable = true
                    isFocusable = true
                    setOnClickListener {
                        MaterialAlertDialogBuilder(this@ChatActivity)
                            .setTitle("Удалить «${p.displayName}»?")
                            .setMessage("Ключ и настройки этого провайдера будут удалены с устройства.")
                            .setPositiveButton("Удалить") { _, _ ->
                                store.deleteProvider(p.id)
                                refreshControls()
                                renderProviders()
                            }
                            .setNegativeButton("Отмена", null)
                            .show()
                    }
                })
                listHost.addView(row, LinearLayout.LayoutParams(-1, -2).apply { bottomMargin = dp(8) })
            }
        }

        addBtn.setOnClickListener {
            showProviderEditorDialog(null) {
                refreshControls()
                renderProviders()
            }
        }
        agentsBtn.setOnClickListener { showAgentsDialog { paintAgentsBtn() } }

        paintAgentsBtn()
        renderProviders()
        dialog.show()
    }

    private fun showProviderEditorDialog(
        existing: AiProviderProfile?,
        onSaved: () -> Unit,
    ) {
        val container = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(18), dp(8), dp(18), 0)
        }

        fun makeField(hint: String, value: String, inputType: Int, secret: Boolean = false): TextInputEditText {
            val til = TextInputLayout(this).apply {
                this.hint = hint
                boxBackgroundMode = TextInputLayout.BOX_BACKGROUND_OUTLINE
                if (secret) endIconMode = TextInputLayout.END_ICON_PASSWORD_TOGGLE
                layoutParams = LinearLayout.LayoutParams(-1, -2).apply { bottomMargin = dp(10) }
            }
            val et = TextInputEditText(til.context).apply {
                setText(value)
                textSize = 14f
                setTextColor(getColor(R.color.text_primary))
                this.inputType = inputType
            }
            til.addView(et)
            container.addView(til)
            return et
        }

        val etName = makeField(
            "Название (напр. OpenRouter)",
            existing?.name.orEmpty(),
            InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_CAP_WORDS,
        )
        val etUrl = makeField(
            "Base URL (напр. https://openrouter.ai/api/v1)",
            existing?.baseUrl.orEmpty(),
            InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI,
        )
        val etKey = makeField(
            "API Key",
            existing?.apiKey.orEmpty(),
            InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD,
            secret = true,
        )
        val etModel = makeField(
            "Модель (напр. auto или gpt-4o-mini)",
            existing?.model.orEmpty(),
            InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI,
        )

        val pickBtn = label("Выбрать модель из /models ›", 13f, R.color.mono_light).apply {
            background = rounded(R.color.bg_card_elevated, 12)
            gravity = Gravity.CENTER
            setPadding(dp(12), dp(10), dp(12), dp(10))
            isClickable = true
            isFocusable = true
            setOnClickListener {
                showModelPickerDialog(
                    baseUrl = etUrl.text?.toString()?.trim().orEmpty(),
                    apiKey = etKey.text?.toString()?.trim().orEmpty(),
                    currentModel = etModel.text?.toString()?.trim().orEmpty(),
                ) { picked ->
                    etModel.setText(picked)
                }
            }
        }
        container.addView(pickBtn, LinearLayout.LayoutParams(-1, -2).apply { bottomMargin = dp(6) })

        MaterialAlertDialogBuilder(this)
            .setTitle(if (existing == null) "Новый провайдер" else "Редактировать провайдер")
            .setView(container)
            .setPositiveButton("Сохранить") { _, _ ->
                val profile = (existing ?: AiProviderProfile()).copy(
                    name = etName.text?.toString()?.trim().orEmpty(),
                    baseUrl = etUrl.text?.toString()?.trim().orEmpty(),
                    apiKey = etKey.text?.toString()?.trim().orEmpty(),
                    model = etModel.text?.toString()?.trim().orEmpty(),
                )
                store.upsertProvider(profile, makeActive = true)
                onSaved()
                if (profile.isConfigured) {
                    Toast.makeText(this, "Активен: ${profile.displayName}", Toast.LENGTH_SHORT).show()
                } else {
                    Toast.makeText(this, "Укажи URL и ключ, чтобы включить провайдер", Toast.LENGTH_SHORT).show()
                }
            }
            .setNegativeButton("Отмена", null)
            .show()
    }

    private fun submit() {
        val text = input.text.toString().trim()
        if (text.isEmpty() || activeJob?.isActive == true) return

        val custom = store.loadCustomAi()
        val usingCustom = custom.isConfigured
        val backend: AiBackend = if (usingCustom) {
            CustomOpenAiBackend(custom)
        } else {
            PollinationsBackend(custom.thinkingLevel)
        }

        if (!usingCustom && !store.spend(1)) {
            startActivity(Intent(this, PuzzleActivity::class.java))
            return
        }
        refreshControls()
        input.setText("")
        greeting.visibility = View.GONE
        history += ChatMessage(true, text)
        addBubble(text, true)

        val agentsHost = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            visibility = View.GONE
        }
        messages.addView(agentsHost, LinearLayout.LayoutParams(-1, -2).apply { topMargin = dp(14) })
        val agentViews = mutableMapOf<String, AgentCardHolder>()

        val answerHost = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
        }
        val placeholder = label("…", 15f).apply {
            setLineSpacing(0f, 1.25f)
        }
        answerHost.addView(placeholder, LinearLayout.LayoutParams(-1, -2))
        messages.addView(answerHost, LinearLayout.LayoutParams(-1, -2).apply { topMargin = dp(6) })
        setBusy(true)

        activeJob = lifecycleScope.launch {
            try {
                val result = backend.replyTurn(history.toList()) { run ->
                    runOnUiThread {
                        upsertAgentCard(agentsHost, agentViews, run)
                    }
                }
                history += ChatMessage(false, result.text)
                renderAssistantAnswer(answerHost, result.text)
                if (result.toolsFallbackUsed) {
                    answerHost.addView(
                        label("Провайдер не поддержал tool calling — ответ без субагентов.", 11f, R.color.text_secondary).apply {
                            setPadding(0, dp(6), 0, 0)
                        },
                        LinearLayout.LayoutParams(-1, -2),
                    )
                }
            } catch (e: CancellationException) {
                if (!usingCustom) store.refund(1)
                if (history.isNotEmpty()) history.removeAt(history.lastIndex)
                placeholder.text = "Остановлено."
                refreshControls()
                throw e
            } catch (e: Exception) {
                if (!usingCustom) store.refund(1)
                if (history.isNotEmpty()) history.removeAt(history.lastIndex)
                val suffix = if (usingCustom) "" else " Токен вернулся."
                placeholder.text = "Ошибка: ${e.message ?: "не получилось ответить"}.$suffix"
                refreshControls()
            } finally {
                activeJob = null
                setBusy(false)
                scrollDown()
            }
        }
    }

    private fun renderAssistantAnswer(host: LinearLayout, rawText: String) {
        host.removeAllViews()
        val blocks = AiWidgets.parseBlocks(rawText)
        if (blocks.isEmpty()) {
            host.addView(label(rawText, 15f).apply {
                setTextIsSelectable(true)
                setLineSpacing(0f, 1.25f)
            }, LinearLayout.LayoutParams(-1, -2))
            return
        }
        blocks.forEachIndexed { idx, block ->
            val topMargin = if (idx == 0) 0 else dp(10)
            when (block) {
                is ChatBlock.Text -> {
                    host.addView(label(block.content, 15f).apply {
                        setTextIsSelectable(true)
                        setLineSpacing(0f, 1.25f)
                    }, LinearLayout.LayoutParams(-1, -2).apply { this.topMargin = topMargin })
                }
                is ChatBlock.Widget -> {
                    host.addView(buildWidgetCard(block), LinearLayout.LayoutParams(-1, -2).apply {
                        this.topMargin = topMargin
                    })
                }
            }
        }
    }

    private fun buildWidgetCard(widget: ChatBlock.Widget): View {
        val card = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            background = GradientDrawable().apply {
                setColor(getColor(R.color.bg_card))
                cornerRadius = dp(14).toFloat()
                setStroke(dp(1), getColor(R.color.divider))
            }
            clipToOutline = true
        }

        val head = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(12), dp(8), dp(8), dp(8))
        }
        head.addView(label(widget.title, 13f).apply {
            setTypeface(typeface, Typeface.BOLD)
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
        }, LinearLayout.LayoutParams(0, -2, 1f))

        if (!widget.pending) {
            val expandBtn = label("Развернуть", 11f, R.color.mono_light).apply {
                background = rounded(R.color.bg_card_elevated, 10)
                setPadding(dp(9), dp(5), dp(9), dp(5))
                isClickable = true
                isFocusable = true
                setOnClickListener { openWidgetFullscreen(widget) }
            }
            head.addView(expandBtn, LinearLayout.LayoutParams(-2, -2).apply { marginStart = dp(8) })
        }
        card.addView(head)

        if (widget.pending) {
            card.addView(label("Генерация виджета…", 12f, R.color.text_secondary).apply {
                setPadding(dp(12), dp(4), dp(12), dp(12))
            })
            return card
        }

        val divider = View(this).apply { setBackgroundColor(getColor(R.color.divider)) }
        card.addView(divider, LinearLayout.LayoutParams(-1, dp(1)))

        val wv = createSandboxedWebView(widget.html, widget.size) { heightPx ->
            val lp = heightPx.coerceIn(dp(widget.size.minDp), dp(widget.size.maxDp))
            return@createSandboxedWebView lp
        }
        widgetWebViews += wv
        card.addView(wv, LinearLayout.LayoutParams(-1, dp(widget.size.defaultDp)))
        return card
    }

    private fun openWidgetFullscreen(widget: ChatBlock.Widget) {
        val dialog = Dialog(this, android.R.style.Theme_Black_NoTitleBar_Fullscreen)
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(getColor(R.color.bg_surface))
        }
        val topBar = LinearLayout(this).apply {
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(16), dp(14), dp(12), dp(10))
        }
        topBar.addView(label(widget.title, 16f).apply {
            setTypeface(typeface, Typeface.BOLD)
            maxLines = 1
            ellipsize = TextUtils.TruncateAt.END
        }, LinearLayout.LayoutParams(0, -2, 1f))
        val closeBtn = label("Закрыть", 13f, R.color.mono_light).apply {
            background = rounded(R.color.bg_card, 12)
            setPadding(dp(12), dp(7), dp(12), dp(7))
            isClickable = true
            isFocusable = true
            setOnClickListener { dialog.dismiss() }
        }
        topBar.addView(closeBtn)
        root.addView(topBar)
        root.addView(View(this).apply { setBackgroundColor(getColor(R.color.divider)) }, LinearLayout.LayoutParams(-1, dp(1)))

        val wv = createSandboxedWebView(widget.html, WidgetSize.FULL, clampHeight = null)
        root.addView(wv, LinearLayout.LayoutParams(-1, 0, 1f))
        dialog.setContentView(root)
        dialog.setOnDismissListener {
            runCatching { wv.destroy() }
        }
        dialog.show()
    }

    @SuppressLint("SetJavaScriptEnabled", "ClickableViewAccessibility")
    private fun createSandboxedWebView(
        html: String,
        size: WidgetSize,
        clampHeight: ((Int) -> Int)?,
    ): WebView {
        lateinit var wv: WebView
        wv = WebView(this).apply {
            setBackgroundColor(Color.parseColor("#121212"))
            isVerticalScrollBarEnabled = false
            isHorizontalScrollBarEnabled = false
            settings.apply {
                javaScriptEnabled = true
                domStorageEnabled = false
                databaseEnabled = false
                allowFileAccess = false
                allowContentAccess = false
                @Suppress("DEPRECATION")
                allowFileAccessFromFileURLs = false
                @Suppress("DEPRECATION")
                allowUniversalAccessFromFileURLs = false
                setSupportMultipleWindows(false)
                mixedContentMode = WebSettings.MIXED_CONTENT_NEVER_ALLOW
                cacheMode = WebSettings.LOAD_NO_CACHE
            }
            webViewClient = object : WebViewClient() {
                override fun shouldOverrideUrlLoading(view: WebView, request: WebResourceRequest): Boolean {
                    openExternalSafe(request.url?.toString())
                    return true
                }
            }
            addJavascriptInterface(
                object {
                    @JavascriptInterface
                    fun onHeight(cssHeight: Int) {
                        if (clampHeight == null || cssHeight <= 0) return
                        val targetPx = clampHeight(dp(cssHeight))
                        runOnUiThread {
                            val lp = wv.layoutParams ?: return@runOnUiThread
                            if (Math.abs(lp.height - targetPx) >= dp(4)) {
                                lp.height = targetPx
                                wv.layoutParams = lp
                            }
                        }
                    }

                    @JavascriptInterface
                    fun onLink(url: String?) {
                        runOnUiThread { openExternalSafe(url) }
                    }
                },
                "__btWidget",
            )
            // Keep interactive canvas/sliders draggable inside parent ScrollView.
            if (clampHeight != null) {
                setOnTouchListener { v, event ->
                    when (event.actionMasked) {
                        MotionEvent.ACTION_DOWN, MotionEvent.ACTION_MOVE ->
                            v.parent?.requestDisallowInterceptTouchEvent(true)
                        MotionEvent.ACTION_UP, MotionEvent.ACTION_CANCEL ->
                            v.parent?.requestDisallowInterceptTouchEvent(false)
                    }
                    false
                }
            }
            layoutParams = ViewGroup.LayoutParams(-1, dp(size.defaultDp))
            // Opaque null origin: matches sandbox="allow-scripts" with no access to app files or storage.
            loadDataWithBaseURL(null, html, "text/html", "UTF-8", null)
        }
        return wv
    }

    private fun openExternalSafe(rawUrl: String?) {
        val url = rawUrl?.trim().orEmpty()
        if (!url.startsWith("https://", ignoreCase = true) && !url.startsWith("http://", ignoreCase = true)) return
        runCatching {
            startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(url)))
        }
    }

    private class AgentCardHolder(
        val dot: View,
        val title: TextView,
        val meta: TextView,
        val body: LinearLayout,
        val roleView: TextView,
        val taskView: TextView,
        val errorView: TextView,
        val outputView: TextView,
    )

    private fun upsertAgentCard(
        host: LinearLayout,
        holders: MutableMap<String, AgentCardHolder>,
        run: AgentRun,
    ) {
        host.visibility = View.VISIBLE
        val holder = holders.getOrPut(run.id) {
            val card = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                background = GradientDrawable().apply {
                    setColor(getColor(R.color.bg_card))
                    cornerRadius = dp(12).toFloat()
                    setStroke(dp(1), getColor(R.color.divider))
                }
                setPadding(dp(12), dp(9), dp(12), dp(9))
            }
            val head = LinearLayout(this).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
            }
            val dot = View(this)
            val title = label(run.title, 13f).apply {
                setTypeface(typeface, Typeface.BOLD)
                maxLines = 1
                ellipsize = TextUtils.TruncateAt.END
            }
            val meta = label("", 11f, R.color.text_secondary).apply {
                maxLines = 1
                setPadding(dp(8), 0, 0, 0)
            }
            head.addView(dot, LinearLayout.LayoutParams(dp(8), dp(8)).apply { marginEnd = dp(8) })
            head.addView(title, LinearLayout.LayoutParams(0, -2, 1f))
            head.addView(meta)
            card.addView(head)

            val body = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                visibility = View.GONE
                setPadding(0, dp(8), 0, 0)
            }
            val roleView = label("", 11f, R.color.text_secondary).apply {
                setPadding(0, 0, 0, dp(4))
            }
            val taskView = label("", 12f, R.color.text_secondary).apply {
                setTextIsSelectable(true)
                setPadding(0, 0, 0, dp(6))
            }
            val errorView = label("", 12f, R.color.status_error).apply {
                setTextIsSelectable(true)
                setPadding(0, 0, 0, dp(6))
            }
            val outputView = label("", 12f).apply {
                setTextIsSelectable(true)
                setLineSpacing(0f, 1.2f)
            }
            body.addView(roleView)
            body.addView(taskView)
            body.addView(errorView)
            body.addView(outputView)
            card.addView(body)

            head.setOnClickListener {
                body.visibility = if (body.visibility == View.VISIBLE) View.GONE else View.VISIBLE
            }
            host.addView(card, LinearLayout.LayoutParams(-1, -2).apply { bottomMargin = dp(6) })
            AgentCardHolder(dot, title, meta, body, roleView, taskView, errorView, outputView)
        }

        val dotColor = when (run.state) {
            AgentState.DONE -> R.color.mono_light
            AgentState.FAILED -> R.color.status_error
            AgentState.RUNNING -> R.color.mono_light_muted
            AgentState.STOPPED -> R.color.text_secondary
        }
        holder.dot.background = GradientDrawable().apply {
            shape = GradientDrawable.OVAL
            setColor(getColor(dotColor))
        }
        holder.title.text = run.title
        val stateMeta = when (run.state) {
            AgentState.DONE -> String.format(Locale.US, "%.1f с", run.ms / 1000.0)
            else -> run.state.label
        }
        holder.meta.text = if (run.model.isNotBlank()) "${shortenModel(run.model)} · $stateMeta" else stateMeta

        holder.roleView.visibility = if (run.role.isNotBlank()) View.VISIBLE else View.GONE
        holder.roleView.text = "Роль: ${run.role}"
        holder.taskView.text = "Задача: ${run.task}"
        holder.errorView.visibility = if (!run.error.isNullOrBlank()) View.VISIBLE else View.GONE
        holder.errorView.text = "Ошибка: ${run.error}"
        holder.outputView.text = run.output.trim().ifEmpty {
            if (run.state == AgentState.RUNNING) "Готовит отчёт…" else "Пусто"
        }
        scrollDown()
    }

    private fun setBusy(busy: Boolean) {
        if (busy) {
            send.setImageResource(R.drawable.ic_stop)
            send.contentDescription = "Остановить"
            send.alpha = 1f
        } else {
            send.setImageResource(R.drawable.ic_send_up)
            send.contentDescription = "Отправить"
            send.alpha = 1f
        }
    }

    private fun addBubble(text: String, fromUser: Boolean, topMarginDp: Int = 14): TextView {
        val view = label(text, 15f).apply {
            setTextIsSelectable(true)
            setLineSpacing(0f, 1.25f)
            if (fromUser) {
                background = rounded(R.color.bg_card_elevated, 18)
                setPadding(dp(15), dp(10), dp(15), dp(10))
                maxWidth = (resources.displayMetrics.widthPixels * 0.8f).toInt()
            }
        }
        val params = LinearLayout.LayoutParams(if (fromUser) -2 else -1, -2).apply {
            gravity = if (fromUser) Gravity.END else Gravity.START
            topMargin = dp(topMarginDp)
        }
        messages.addView(view, params)
        scrollDown()
        return view
    }

    private fun scrollDown() {
        scroll.post { scroll.fullScroll(View.FOCUS_DOWN) }
    }
}
