package dev.bypasstunnel.app

import android.content.Context
import android.content.Intent
import android.graphics.Typeface
import android.net.Uri
import android.os.Bundle
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.ArrayAdapter
import android.widget.LinearLayout
import android.widget.RadioButton
import android.widget.RadioGroup
import android.widget.TextView
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.lifecycle.lifecycleScope
import com.google.android.material.button.MaterialButton
import com.google.android.material.checkbox.MaterialCheckBox
import com.google.android.material.chip.Chip
import com.google.android.material.chip.ChipGroup
import com.google.android.material.materialswitch.MaterialSwitch
import com.google.android.material.textfield.MaterialAutoCompleteTextView
import com.google.android.material.textfield.TextInputEditText
import com.google.android.material.textfield.TextInputLayout
import core.Core
import dev.bypasstunnel.app.databinding.ActivityModuleSettingsBinding
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject

class ModuleSettingsActivity : AppCompatActivity() {
    private lateinit var binding: ActivityModuleSettingsBinding
    private lateinit var settingsStore: SettingsStore
    private lateinit var profileStore: ProfileStore
    private var awgStatusRefresh: (() -> Unit)? = null

    private val importAwgLauncher = registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri == null) return@registerForActivityResult
        lifecycleScope.launch {
            runCatching {
                withContext(Dispatchers.IO) { profileStore.importFromUri(this@ModuleSettingsActivity, uri) }
            }.onSuccess {
                toast("Профиль импортирован")
                awgStatusRefresh?.invoke()
            }.onFailure { err ->
                toast("Ошибка импорта: ${err.message ?: err.javaClass.simpleName}")
            }
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        binding = ActivityModuleSettingsBinding.inflate(layoutInflater)
        setContentView(binding.root)
        settingsStore = SettingsStore(this)
        profileStore = ProfileStore(this)

        binding.btnBack.setOnClickListener { finish() }

        when (intent.getStringExtra(EXTRA_MODE)) {
            MODE_AI -> renderAiScreen()
            MODE_DPI -> renderDpiScreen()
            MODE_AWG -> renderAwgScreen()
            MODE_TG -> renderTgScreen()
            MODE_DOH -> renderDohScreen()
            else -> finish()
        }
    }

    private fun dp(v: Int): Int = (v * resources.displayMetrics.density).toInt()

    private fun card(): LinearLayout = LinearLayout(this).apply {
        orientation = LinearLayout.VERTICAL
        background = getDrawable(R.drawable.bg_glass_card)
        setPadding(dp(16), dp(14), dp(16), dp(14))
        layoutParams = LinearLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT,
            ViewGroup.LayoutParams.WRAP_CONTENT,
        ).apply { bottomMargin = dp(10) }
    }

    private fun cardTitle(text: String): TextView = TextView(this).apply {
        this.text = text
        textSize = 14f
        setTypeface(typeface, Typeface.BOLD)
        setTextColor(getColor(R.color.text_primary))
        layoutParams = LinearLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT,
            ViewGroup.LayoutParams.WRAP_CONTENT,
        ).apply { bottomMargin = dp(6) }
    }

    private fun hintText(text: String): TextView = TextView(this).apply {
        this.text = text
        textSize = 12f
        setTextColor(getColor(R.color.text_secondary))
        layoutParams = LinearLayout.LayoutParams(
            ViewGroup.LayoutParams.MATCH_PARENT,
            ViewGroup.LayoutParams.WRAP_CONTENT,
        ).apply { bottomMargin = dp(6) }
    }

    private fun switchRow(
        title: String,
        subtitle: String? = null,
        checked: Boolean,
        onToggle: (Boolean) -> Unit,
    ): LinearLayout = LinearLayout(this).apply {
        orientation = LinearLayout.HORIZONTAL
        gravity = Gravity.CENTER_VERTICAL
        setPadding(0, dp(4), 0, dp(4))
        val col = LinearLayout(this@ModuleSettingsActivity).apply {
            orientation = LinearLayout.VERTICAL
            layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
        }
        col.addView(TextView(this@ModuleSettingsActivity).apply {
            text = title
            textSize = 14f
            setTypeface(typeface, Typeface.BOLD)
            setTextColor(getColor(R.color.text_primary))
        })
        if (!subtitle.isNullOrBlank()) {
            col.addView(TextView(this@ModuleSettingsActivity).apply {
                text = subtitle
                textSize = 12f
                setTextColor(getColor(R.color.text_secondary))
            })
        }
        addView(col)
        addView(MaterialSwitch(this@ModuleSettingsActivity).apply {
            isChecked = checked
            setOnCheckedChangeListener { _, isChecked -> onToggle(isChecked) }
        })
    }

    private fun primaryBtn(label: String, onClick: () -> Unit): MaterialButton =
        MaterialButton(this).apply {
            text = label
            isAllCaps = false
            cornerRadius = dp(12)
            setTextColor(getColor(R.color.accent_on_primary))
            setBackgroundColor(getColor(R.color.accent_primary))
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
            ).apply { topMargin = dp(8) }
            setOnClickListener { onClick() }
        }

    private fun tonalBtn(label: String, onClick: () -> Unit): MaterialButton =
        MaterialButton(this).apply {
            text = label
            isAllCaps = false
            cornerRadius = dp(12)
            setTextColor(getColor(R.color.accent_primary))
            setBackgroundColor(getColor(R.color.accent_primary_container))
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
            ).apply { topMargin = dp(6) }
            setOnClickListener { onClick() }
        }

    private fun outlinedBtn(label: String, onClick: () -> Unit): MaterialButton =
        MaterialButton(
            this,
            null,
            com.google.android.material.R.attr.materialButtonOutlinedStyle,
        ).apply {
            text = label
            isAllCaps = false
            cornerRadius = dp(12)
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
            ).apply { topMargin = dp(6) }
            setOnClickListener { onClick() }
        }

    private fun textInput(hint: String, initial: String): Pair<TextInputLayout, TextInputEditText> {
        val til = TextInputLayout(this).apply {
            this.hint = hint
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
            ).apply { bottomMargin = dp(6) }
        }
        val et = TextInputEditText(til.context).apply {
            setText(initial)
            textSize = 14f
        }
        til.addView(et)
        return til to et
    }

    private fun applyLivePolicy() {
        val s = settingsStore.load()
        val preferred = if (s.aiDnsMode == "manual") s.aiDnsProvider else ""
        runCatching { Core.setAIConfig(s.aiPlainFirst, preferred) }
        if (BypassVpnService.state.value is TunnelState.Connected) {
            runCatching { Core.setPolicyJSON(s.buildPolicyJson(Core.getPolicyJSON(s.routingMode))) }
        }
    }

    private fun restartIfActive() {
        val active = BypassVpnService.state.value
        if (active is TunnelState.Connected || active is TunnelState.Connecting) {
            BypassVpnService.start(this, profileStore.selectedProfile())
            toast("Сохранено — туннель перезапускается")
        } else {
            toast("Настройки сохранены")
        }
    }

    // -------------------------------------------------------------------------
    // MODE_AI: Dedicated ИИ-фикс screen
    // -------------------------------------------------------------------------
    private fun renderAiScreen() {
        binding.tvTitle.text = "ИИ-фикс"
        val c = binding.content
        val s0 = settingsStore.load()

        // 1. Main toggle
        c.addView(card().apply {
            addView(switchRow(
                "Включить ИИ-фикс",
                "Умный DNS назначается строго доменам ИИ — остальные сайты его не используют.",
                s0.enableAi,
            ) { on ->
                settingsStore.save(settingsStore.load().copy(enableAi = on))
                applyLivePolicy()
            })
        })

        // 2. Services checkboxes
        c.addView(card().apply {
            addView(cardTitle("Сервисы"))
            fun addSvc(label: String, checked: Boolean, save: (Boolean) -> Unit) {
                addView(MaterialCheckBox(this@ModuleSettingsActivity).apply {
                    text = label
                    isChecked = checked
                    setTextColor(getColor(R.color.text_primary))
                    setOnCheckedChangeListener { _, isChecked ->
                        save(isChecked)
                        applyLivePolicy()
                    }
                })
            }
            addSvc("ChatGPT / Codex (openai.com, chatgpt.com)", s0.aiSvcChatGpt) { on ->
                settingsStore.save(settingsStore.load().copy(aiSvcChatGpt = on))
            }
            addSvc("Claude / Claude Code (claude.ai, anthropic.com)", s0.aiSvcClaude) { on ->
                settingsStore.save(settingsStore.load().copy(aiSvcClaude = on))
            }
            addSvc("Gemini / AI Studio / NotebookLM / Flow", s0.aiSvcGemini) { on ->
                settingsStore.save(settingsStore.load().copy(aiSvcGemini = on))
            }
            addSvc("Прочие (Grok, Perplexity, Kimi, OpenRouter…)", s0.aiSvcOthers) { on ->
                settingsStore.save(settingsStore.load().copy(aiSvcOthers = on))
            }
        })

        // 2b. AI desktop/IDE/CLI tools (separate block)
        c.addView(card().apply {
            addView(cardTitle("ИИ-программы"))
            addView(
                switchRow(
                    "Antigravity, Cursor, OpenCode, Copilot, Windsurf",
                    "Включает Antigravity 2.0 / IDE / CLI / VS Code (cloudcode-pa, aicode, antigravity-unleash), Cursor, OpenCode, GitHub Copilot API, Windsurf, Codeium и v0.",
                    s0.aiSvcApps,
                ) { on ->
                    settingsStore.save(settingsStore.load().copy(aiSvcApps = on))
                    applyLivePolicy()
                },
            )
        })

        // 3. Custom domains
        c.addView(card().apply {
            addView(cardTitle("Свои домены ИИ"))
            addView(hintText("Все поддомены включаются автоматически. Например: z.ai"))
            lateinit var dlv: DomainListView
            dlv = DomainListView(this@ModuleSettingsActivity, "Доп. домены", s0.aiCustomDomains) {
                settingsStore.save(settingsStore.load().copy(aiCustomDomains = dlv.text))
                applyLivePolicy()
            }
            addView(dlv)
        })

        // 4. Smart DNS selector + ping probe + cache clear
        c.addView(card().apply {
            addView(cardTitle("Умный DNS"))
            val tvProbeResult = hintText(
                "Текущий активный: ${Core.activeAIDNSProvider().ifBlank { "авто (GeoHide → DoH)" }}"
            )
            val modeGroup = ChipGroup(this@ModuleSettingsActivity).apply {
                isSingleSelection = true
                isSelectionRequired = true
            }
            val chipAuto = Chip(this@ModuleSettingsActivity).apply {
                id = View.generateViewId()
                text = "Авто"
                isCheckable = true
            }
            val chipManual = Chip(this@ModuleSettingsActivity).apply {
                id = View.generateViewId()
                text = "Вручную"
                isCheckable = true
            }
            modeGroup.addView(chipAuto)
            modeGroup.addView(chipManual)
            addView(modeGroup)

            val rgProviders = RadioGroup(this@ModuleSettingsActivity).apply {
                orientation = RadioGroup.VERTICAL
            }
            val providerRadios = mutableMapOf<String, RadioButton>()
            for ((id, label) in AppSettings.AI_DNS_PROVIDERS) {
                val rb = RadioButton(this@ModuleSettingsActivity).apply {
                    this.id = View.generateViewId()
                    text = label
                    setTextColor(getColor(R.color.text_primary))
                    setOnClickListener {
                        settingsStore.save(settingsStore.load().copy(aiDnsMode = "manual", aiDnsProvider = id))
                        applyLivePolicy()
                        toast("Выбран DNS: $id")
                    }
                }
                providerRadios[id] = rb
                rgProviders.addView(rb)
            }
            val curProv = s0.aiDnsProvider.ifBlank { "geohide" }
            providerRadios[curProv]?.isChecked = true
            rgProviders.visibility = if (s0.aiDnsMode == "manual") View.VISIBLE else View.GONE
            addView(rgProviders)

            if (s0.aiDnsMode == "manual") chipManual.isChecked = true else chipAuto.isChecked = true
            modeGroup.setOnCheckedStateChangeListener { _, ids ->
                val manual = ids.firstOrNull() == chipManual.id
                rgProviders.visibility = if (manual) View.VISIBLE else View.GONE
                val prov = settingsStore.load().aiDnsProvider.ifBlank { "geohide" }
                settingsStore.save(
                    settingsStore.load().copy(
                        aiDnsMode = if (manual) "manual" else "auto",
                        aiDnsProvider = prov,
                    )
                )
                applyLivePolicy()
            }

            addView(tvProbeResult)
            addView(tonalBtn("Проверить DNS (с пингом)") {
                tvProbeResult.text = "Проверка провайдеров на chatgpt.com…"
                lifecycleScope.launch {
                    val summary = withContext(Dispatchers.IO) {
                        runCatching {
                            val obj = JSONObject(Core.selectBestAIDNSJSON("chatgpt.com", null))
                            val active = obj.optString("active")
                            val arr = obj.optJSONArray("results") ?: JSONArray()
                            buildString {
                                if (active.isNotBlank()) appendLine("Лучший: $active")
                                for (i in 0 until arr.length()) {
                                    val r = arr.getJSONObject(i)
                                    val mark = when {
                                        r.optBoolean("region_blocked") -> "GEO "
                                        r.optBoolean("ok") -> "OK  "
                                        else -> "ERR "
                                    }
                                    appendLine("$mark ${r.optString("id").padEnd(11)} ${r.optLong("latency_ms")}ms")
                                }
                            }.trim()
                        }.getOrElse { "Ошибка: ${it.message}" }
                    }
                    tvProbeResult.text = summary
                }
            })
            addView(tonalBtn("Проверить ИИ (Gemini / Antigravity)") {
                tvProbeResult.text = "Проверка Gemini, Antigravity, ChatGPT, Claude…"
                lifecycleScope.launch {
                    val summary = withContext(Dispatchers.IO) {
                        runCatching {
                            val obj = JSONObject(Core.probeAIHostsJSON("", 10000, null))
                            val arr = obj.optJSONArray("results") ?: JSONArray()
                            buildString {
                                for (i in 0 until arr.length()) {
                                    val r = arr.getJSONObject(i)
                                    val mark = when {
                                        r.optBoolean("region_blocked") -> "GEO "
                                        r.optBoolean("ok") -> "OK  "
                                        else -> "ERR "
                                    }
                                    val sub = if (r.optBoolean("substituted")) "подмена" else "прямо"
                                    val prov = r.optString("provider").ifBlank { "-" }
                                    val host = r.optString("host").removeSuffix(".googleapis.com").removeSuffix(".clients6.google.com")
                                    appendLine("$mark $host · $prov ($sub) ${r.optLong("latency_ms")}ms")
                                }
                            }.trim()
                        }.getOrElse { "Ошибка: ${it.message}" }
                    }
                    tvProbeResult.text = summary
                }
            })
            addView(outlinedBtn("Сбросить кэш AI DNS") {
                runCatching { Core.clearAIDNSCache() }
                tvProbeResult.text = "Кэш очищен"
                toast("Кэш AI DNS сброшен")
            })
        })

        // 5. Route mode + 3 real toggles
        c.addView(card().apply {
            addView(cardTitle("Маршрутизация ИИ"))
            addView(switchRow(
                "Вести через AWG",
                "Вкл: трафик ИИ идёт через AWG с умным DNS. Выкл: только DNS напрямую.",
                s0.aiRouteAwg,
            ) { on ->
                settingsStore.save(settingsStore.load().copy(aiRouteAwg = on))
                applyLivePolicy()
            })
            addView(switchRow(
                "GeoHide plain сначала (UDP 53)",
                "Пробовать 37.221.93.141/128 перед DoH-переборщиком.",
                s0.aiPlainFirst,
            ) { on ->
                settingsStore.save(settingsStore.load().copy(aiPlainFirst = on))
                applyLivePolicy()
            })
            addView(switchRow(
                "Блокировать QUIC (UDP 443)",
                "Принуждает приложения откатиться на TCP с видимым SNI.",
                s0.aiQuicDrop,
            ) { on ->
                settingsStore.save(settingsStore.load().copy(aiQuicDrop = on))
                applyLivePolicy()
            })
            addView(switchRow(
                "Резерв через AWG при сбое DNS",
                "Если умный DNS не ответил, пробовать открыть через AWG.",
                s0.aiFallbackAwg,
            ) { on ->
                settingsStore.save(settingsStore.load().copy(aiFallbackAwg = on))
                applyLivePolicy()
            })
            addView(switchRow(
                "Прочий трафик ИИ-приложений → AWG",
                "Телеметрия и ассеты ChatGPT/Claude/Gemini идут через VPN.",
                s0.aiAppsViaAwg,
            ) { on ->
                settingsStore.save(settingsStore.load().copy(aiAppsViaAwg = on))
                applyLivePolicy()
            })
        })

        // 6. AI Apps picker + access probe
        c.addView(card().apply {
            addView(cardTitle("Приложения ИИ и проверка"))
            val tvApps = hintText("Выбрано приложений: ${s0.parsedAiApps().size}")
            addView(tvApps)
            addView(tonalBtn("Выбрать приложения ИИ") {
                val cur = settingsStore.load().parsedAiApps()
                AppPickerDialog.show(
                    context = this@ModuleSettingsActivity,
                    scope = lifecycleScope,
                    title = "Приложения ИИ",
                    preselected = cur,
                ) { picked ->
                    settingsStore.save(settingsStore.load().copy(aiApps = picked.joinToString(",")))
                    tvApps.text = "Выбрано приложений: ${picked.size}"
                    applyLivePolicy()
                }
            })

            val tvAccess = hintText("Проверка доступности через текущий маршрут приложения.")
            addView(tvAccess)
            addView(primaryBtn("Проверить доступ к ИИ") {
                tvAccess.text = "Проверка сервисов…"
                lifecycleScope.launch {
                    val text = withContext(Dispatchers.IO) {
                        runCatching {
                            val socks = if (Core.isDPIRunning()) Core.dpiListenAddr() else ""
                            val arr = JSONArray(Core.probeServicesJSON(socks, 4500, null))
                            val aiIds = setOf("claude", "gemini", "chatgpt", "openai")
                            val filtered = buildString {
                                for (i in 0 until arr.length()) {
                                    val obj = arr.getJSONObject(i)
                                    val id = obj.optString("id").lowercase()
                                    if (aiIds.any { id.contains(it) }) {
                                        val mark = if (obj.optBoolean("ok")) "OK  " else "FAIL"
                                        appendLine("$mark ${obj.optString("id").padEnd(12)} ${obj.optInt("status_code")}  ${obj.optLong("latency_ms")}ms")
                                    }
                                }
                            }.trim()
                            filtered.ifBlank {
                                buildString {
                                    for (i in 0 until arr.length()) {
                                        val obj = arr.getJSONObject(i)
                                        val mark = if (obj.optBoolean("ok")) "OK  " else "FAIL"
                                        appendLine("$mark ${obj.optString("id").padEnd(12)} ${obj.optInt("status_code")}  ${obj.optLong("latency_ms")}ms")
                                    }
                                }.trim()
                            }
                        }.getOrElse { "Ошибка: ${it.message}" }
                    }
                    tvAccess.text = text
                }
            })
        })
    }

    // -------------------------------------------------------------------------
    // MODE_DPI: YouTube и Discord (ciadpi)
    // -------------------------------------------------------------------------
    private fun renderDpiScreen() {
        binding.tvTitle.text = "YouTube и Discord"
        val c = binding.content
        val s0 = settingsStore.load()

        c.addView(card().apply {
            addView(switchRow(
                "Включить ciadpi (DPI-desync)",
                "Без AWG: YouTube и Discord (чат/медиа) идут через ciadpi, QUIC (UDP 443) отключается для отката на TCP. Голос Discord без VPN может резаться провайдером.",
                s0.enableDpi,
            ) { on ->
                settingsStore.save(settingsStore.load().copy(enableDpi = on))
                if (BypassVpnService.state.value is TunnelState.Connected) {
                    restartIfActive()
                } else {
                    applyLivePolicy()
                }
            })
        })

        val (tilAddr, etAddr) = textInput("Локальный адрес SOCKS5", s0.dpiAddr)
        val (tilCustom, etCustom) = textInput("Пресет или аргументы ByeByeDPI / ciadpi", s0.dpiPresetOrArgs)

        val arr = JSONArray(Core.dpiPresetsJSON())
        val presetIds = mutableListOf<String>()
        val presetLabels = mutableListOf<String>()
        val presetDescs = mutableMapOf<String, String>()
        for (i in 0 until arr.length()) {
            val obj = arr.getJSONObject(i)
            val id = obj.getString("id")
            presetIds += id
            presetLabels += obj.getString("title")
            presetDescs[id] = obj.optString("description")
        }

        val tvPresetDesc = hintText(
            presetDescs[s0.dpiPresetOrArgs]
                ?: "Можно вставить любые аргументы командной строки из ByeByeDPI (напр. -o1 -At,r,s,c -r1+s)."
        )

        val tilPreset = TextInputLayout(
            this,
            null,
            com.google.android.material.R.attr.textInputOutlinedExposedDropdownMenuStyle,
        ).apply {
            hint = "Стратегия"
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
            ).apply { bottomMargin = dp(8) }
        }
        val actvPreset = MaterialAutoCompleteTextView(tilPreset.context).apply {
            setAdapter(ArrayAdapter(this@ModuleSettingsActivity, android.R.layout.simple_dropdown_item_1line, presetLabels))
            val idx = presetIds.indexOf(s0.dpiPresetOrArgs)
            setText(if (idx >= 0) presetLabels[idx] else s0.dpiPresetOrArgs, false)
            setOnItemClickListener { _, _, position, _ ->
                presetIds.getOrNull(position)?.let { id ->
                    etCustom.setText(id)
                    tvPresetDesc.text = presetDescs[id].orEmpty()
                    settingsStore.save(settingsStore.load().copy(dpiPresetOrArgs = id))
                    val netKey = DpiNetworkCache.currentNetworkKey(this@ModuleSettingsActivity)
                    DpiNetworkCache.saveBoth(settingsStore, netKey, id)
                }
            }
        }
        tilPreset.addView(actvPreset)

        fun syncPresetDropdown(presetOrArgs: String) {
            val idx = presetIds.indexOf(presetOrArgs)
            actvPreset.setText(if (idx >= 0) presetLabels[idx] else presetOrArgs, false)
            tvPresetDesc.text = presetDescs[presetOrArgs]
                ?: "Пользовательские аргументы ciadpi"
        }

        val tvAutoLog = hintText("Автоподбор проверяет реальную загрузку байт и сразу применяет лучшую стратегию.")
        fun refreshCacheHint() {
            val nk = DpiNetworkCache.currentNetworkKey(this)
            val yt = DpiNetworkCache.getStrategy(settingsStore, nk, "youtube").ifBlank { "—" }
            val dc = DpiNetworkCache.getStrategy(settingsStore, nk, "discord").ifBlank { "—" }
            val running = if (Core.isDPIRunning()) "активен: ${Core.dpiActivePreset()}" else "остановлен"
            tvAutoLog.text = "Сеть: $nk • ciadpi: $running\nКэш YT: $yt • DC: $dc"
        }
        refreshCacheHint()

        c.addView(card().apply {
            addView(cardTitle("Стратегия ciadpi"))
            addView(tilPreset)
            addView(tvPresetDesc)
            addView(tilCustom)
            addView(tilAddr)
            addView(tvAutoLog)

            fun applySelectedPreset(preset: String, nk: String, saveBoth: Boolean, serviceId: String? = null) {
                settingsStore.save(settingsStore.load().copy(dpiPresetOrArgs = preset, enableDpi = true))
                if (saveBoth) {
                    DpiNetworkCache.saveBoth(settingsStore, nk, preset)
                } else if (serviceId != null) {
                    DpiNetworkCache.saveStrategy(settingsStore, nk, serviceId, preset)
                }
                etCustom.setText(preset)
                syncPresetDropdown(preset)
                refreshCacheHint()
                restartIfActive()
            }

            var autoSelectRunning = false

            fun runServiceAuto(serviceId: String) {
                if (autoSelectRunning) {
                    toast("Автоподбор уже идёт…")
                    return
                }
                autoSelectRunning = true
                val addr = etAddr.text?.toString()?.trim().orEmpty().ifBlank { "127.0.0.1:1080" }
                val nk = DpiNetworkCache.currentNetworkKey(this@ModuleSettingsActivity)
                tvAutoLog.text = "Подбор для $serviceId ($nk) — проверяю рабочие TTL-стратегии…"
                lifecycleScope.launch {
                    try {
                        val (ok, preset, detail) = withContext(Dispatchers.IO) {
                            runCatching {
                                val obj = JSONObject(
                                    Core.autoSelectDPIForServiceJSON(serviceId, addr, cacheDir.absolutePath, null)
                                )
                                val foundOk = obj.optBoolean("ok", false)
                                val p = obj.optString("preset")
                                val passed = obj.optInt("passed")
                                val total = obj.optInt("total")
                                val kb = obj.optLong("bytes") / 1024
                                val ms = obj.optLong("latency_ms")
                                val summary = if (foundOk) {
                                    "$p ($passed/$total, ${kb}KB, ${ms}мс) — применено"
                                } else if (p.isNotBlank() && passed > 0) {
                                    "частично: $p ($passed/$total, ${kb}KB)"
                                } else {
                                    "не найдено (${obj.optString("error").ifBlank { "нет ответа" }})"
                                }
                                Triple(foundOk, p, summary)
                            }.getOrElse { Triple(false, "", it.message ?: "ошибка") }
                        }
                        if (ok && preset.isNotBlank()) {
                            applySelectedPreset(preset, nk, saveBoth = false, serviceId = serviceId)
                        } else {
                            if (!ok) DpiNetworkCache.saveStrategy(settingsStore, nk, serviceId, "")
                            tvAutoLog.text = "$serviceId: $detail"
                        }
                        toast("$serviceId: $detail")
                    } finally {
                        autoSelectRunning = false
                    }
                }
            }

            addView(primaryBtn("Подбор команд (как ByeByeDPI)") {
                val addr = etAddr.text?.toString()?.trim().orEmpty().ifBlank { "127.0.0.1:1080" }
                startActivity(DpiTesterActivity.createIntent(this@ModuleSettingsActivity, addr))
            })
            addView(tonalBtn("Быстрый автоподбор (YouTube + Discord)") {
                if (autoSelectRunning) {
                    toast("Автоподбор уже идёт…")
                    return@tonalBtn
                }
                autoSelectRunning = true
                val addr = etAddr.text?.toString()?.trim().orEmpty().ifBlank { "127.0.0.1:1080" }
                val nk = DpiNetworkCache.currentNetworkKey(this@ModuleSettingsActivity)
                tvAutoLog.text = "Подбор общей стратегии ($nk)… проверяю реальные потоки YT и Discord…"
                lifecycleScope.launch {
                    try {
                        val (winner, logText) = withContext(Dispatchers.IO) {
                            runCatching {
                                val obj = JSONObject(Core.autoSelectDPIJSON(addr, cacheDir.absolutePath, 4000, null))
                                val best = obj.optString("winner")
                                val reports = obj.optJSONArray("reports") ?: JSONArray()
                                val text = buildString {
                                    if (best.isNotBlank()) appendLine("Применено: $best")
                                    for (i in 0 until reports.length()) {
                                        val r = reports.getJSONObject(i)
                                        val kb = r.optLong("bytes") / 1024
                                        appendLine(
                                            "${r.optString("preset_id").padEnd(20)} ${r.optInt("passed")}/${r.optInt("total")}  ${kb}KB  ${r.optLong("avg_latency_ms")}ms"
                                        )
                                    }
                                }.trim()
                                best to text
                            }.getOrElse { "" to "Ошибка: ${it.message}" }
                        }
                        if (winner.isNotBlank()) {
                            applySelectedPreset(winner, nk, saveBoth = true)
                            toast("Найдено: $winner")
                        } else {
                            toast("Рабочая стратегия не найдена")
                        }
                        tvAutoLog.text = logText
                    } finally {
                        autoSelectRunning = false
                    }
                }
            })
            addView(tonalBtn("Проверить только YouTube") { runServiceAuto("youtube") })
            addView(tonalBtn("Проверить только Discord") { runServiceAuto("discord") })
            addView(outlinedBtn("Сбросить кэш для текущей сети") {
                val nk = DpiNetworkCache.currentNetworkKey(this@ModuleSettingsActivity)
                DpiNetworkCache.clearNetwork(settingsStore, nk)
                refreshCacheHint()
                toast("Кэш сброшен для $nk")
            })
            addView(outlinedBtn("Редактор доменов стратегии") {
                startActivity(SiteListsActivity.createIntent(this@ModuleSettingsActivity, SiteListsActivity.MODE_DPI))
            })
            addView(primaryBtn("Сохранить") {
                val addr = etAddr.text?.toString()?.trim().orEmpty().ifBlank { "127.0.0.1:1080" }
                val preset = etCustom.text?.toString()?.trim().orEmpty().ifBlank { "fake_ttl4_r6" }
                val nk = DpiNetworkCache.currentNetworkKey(this@ModuleSettingsActivity)
                settingsStore.save(
                    settingsStore.load().copy(
                        dpiAddr = addr,
                        dpiPresetOrArgs = preset,
                    )
                )
                DpiNetworkCache.saveBoth(settingsStore, nk, preset)
                syncPresetDropdown(preset)
                refreshCacheHint()
                restartIfActive()
                toast("Сохранено: $preset")
            })
        })
    }

    // -------------------------------------------------------------------------
    // MODE_AWG: AmneziaWG (VPN)
    // -------------------------------------------------------------------------
    private fun renderAwgScreen() {
        binding.tvTitle.text = "AmneziaWG (VPN)"
        val c = binding.content
        val s0 = settingsStore.load()

        c.addView(card().apply {
            addView(switchRow(
                "Включить AmneziaWG",
                "Основной зашифрованный туннель с обфускацией.",
                s0.enableAwg,
            ) { on ->
                settingsStore.save(settingsStore.load().copy(enableAwg = on))
            })
            addView(switchRow(
                "Автовыбор (мин. пинг)",
                "Автоматически выбирать самый быстрый рабочий профиль и переключаться при сбое.",
                s0.awgAutoSelect,
            ) { on ->
                settingsStore.save(settingsStore.load().copy(awgAutoSelect = on))
            })
            addView(switchRow(
                "Отсекать RU-выход (trace)",
                "Выкл по умолчанию: доп. проверка cloudflare trace замедляет подключение.",
                s0.awgCheckLoc,
            ) { on ->
                settingsStore.save(settingsStore.load().copy(awgCheckLoc = on))
            })
        })

        c.addView(card().apply {
            addView(cardTitle("Внешний SOCKS5 (Aether / Xray / Throne)"))
            addView(hintText("Необязательно: направить ИИ или заменить AWG через внешний прокси."))
            val (tilExtAddr, etExtAddr) = textInput("Адрес SOCKS5 (напр. 127.0.0.1:1819)", s0.extSocksAddr)
            addView(tilExtAddr)
            var extMode = s0.extSocksMode
            val modeRow = android.widget.LinearLayout(this@ModuleSettingsActivity).apply {
                orientation = android.widget.LinearLayout.HORIZONTAL
            }
            val modeBtns = mutableListOf<Pair<String, com.google.android.material.button.MaterialButton>>()
            fun paintModes() {
                for ((id, b) in modeBtns) {
                    val active = id == extMode
                    b.setBackgroundColor(getColor(if (active) R.color.accent_primary else R.color.bg_card_elevated))
                    b.setTextColor(getColor(if (active) R.color.accent_on_primary else R.color.text_primary))
                }
            }
            for ((id, label) in listOf("off" to "Выкл", "ai" to "Только ИИ", "awg" to "Вместо AWG")) {
                val b = tonalBtn(label) {
                    extMode = id
                    paintModes()
                }.apply {
                    layoutParams = android.widget.LinearLayout.LayoutParams(0, android.view.ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                        marginEnd = dp(4)
                    }
                }
                modeBtns += id to b
                modeRow.addView(b)
            }
            paintModes()
            addView(modeRow)
            addView(tonalBtn("Сохранить внешний SOCKS5") {
                val addr = etExtAddr.text?.toString()?.trim().orEmpty()
                settingsStore.save(settingsStore.load().copy(extSocksAddr = addr, extSocksMode = extMode))
                runCatching { Core.setExternalSOCKS(addr, extMode) }
                toast(if (extMode == "off") "Внешний SOCKS5 выключен" else "Внешний SOCKS5: $extMode ($addr)")
            })
        })

        c.addView(card().apply {
            addView(cardTitle("Профиль"))
            val tvCurrent = hintText("")
            val refresh = {
                val p = profileStore.selectedProfile()
                tvCurrent.text = if (p == null) {
                    "Профиль не выбран. Импортируй .conf/.zip или создай личный WARP."
                } else {
                    "Выбран: ${p.displayName()}"
                }
            }
            awgStatusRefresh = refresh
            refresh()
            addView(tvCurrent)

            addView(tonalBtn("Выбрать профиль") {
                val list = profileStore.listAll()
                if (list.isEmpty()) {
                    importAwgLauncher.launch(arrayOf("*/*"))
                    return@tonalBtn
                }
                ProfilePicker.show(
                    context = this@ModuleSettingsActivity,
                    profiles = list,
                    current = profileStore.selectedProfile(list),
                    store = profileStore,
                    exporter = null,
                    onChanged = { refresh() },
                ) { picked ->
                    profileStore.selectProfile(picked)
                    refresh()
                    toast("Выбран: ${picked.displayName()}")
                }
            })
            addView(outlinedBtn("Импорт .conf / .zip") {
                importAwgLauncher.launch(arrayOf("*/*"))
            })
            addView(primaryBtn("Генератор WARP / AWG") {
                WarpGenDialog.show(this@ModuleSettingsActivity, lifecycleScope, profileStore) { refresh() }
            })
            addView(outlinedBtn("Добавить базовый набор") {
                lifecycleScope.launch {
                    runCatching {
                        withContext(Dispatchers.IO) {
                            profileStore.importFromAsset(this@ModuleSettingsActivity, SharedUiHelpers.BASE_AWG_ASSET)
                        }
                    }.onSuccess { loaded ->
                        refresh()
                        toast("Добавлено профилей: ${loaded.size}")
                    }.onFailure { err ->
                        toast("Ошибка: ${err.message}")
                    }
                }
            })
        })

        c.addView(card().apply {
            addView(cardTitle("Проверка туннеля"))
            val tvHealth = hintText("Проверяет WireGuard handshake и реальный HTTPS-запрос через AWG.")
            addView(tvHealth)
            addView(tonalBtn("Проверить соединение") {
                tvHealth.text = "Проверка…"
                lifecycleScope.launch {
                    val msg = withContext(Dispatchers.IO) {
                        runCatching {
                            Core.checkAWGHealth(6000)
                            "OK — handshake и HTTPS работают"
                        }.getOrElse { "Ошибка: ${it.message}" }
                    }
                    tvHealth.text = msg
                }
            })
        })
    }

    // -------------------------------------------------------------------------
    // MODE_TG: Telegram (tg-ws-proxy)
    // -------------------------------------------------------------------------
    private fun renderTgScreen() {
        binding.tvTitle.text = "Telegram"
        val c = binding.content
        val s0 = settingsStore.load()

        c.addView(card().apply {
            addView(switchRow(
                "Включить tg-ws-proxy",
                "Встроенный MTProto-over-WebSocket прокси, работает отдельно от VPN.",
                s0.enableTgws,
            ) { on ->
                settingsStore.save(settingsStore.load().copy(enableTgws = on))
            })
        })

        val (tilWorkers, etWorkers) = textInput("Cloudflare Worker домен (резерв)", s0.tgwsCfWorkers)
        val (tilAddr, etAddr) = textInput("Локальный адрес прокси", s0.tgwsAddr)

        c.addView(card().apply {
            addView(cardTitle("Подключение"))
            addView(tilWorkers)
            addView(tilAddr)
            addView(hintText("Worker нужен как резерв, если напрямую не грузятся иконки или медиа."))

            addView(primaryBtn("Сохранить") {
                settingsStore.save(
                    settingsStore.load().copy(
                        tgwsCfWorkers = etWorkers.text?.toString()?.trim().orEmpty(),
                        tgwsAddr = etAddr.text?.toString()?.trim().orEmpty().ifBlank { "127.0.0.1:1443" },
                    )
                )
                restartIfActive()
            })
            addView(tonalBtn("Открыть в Telegram") {
                val link = Core.tgwsProxyLink()
                if (link.isBlank()) {
                    toast("Сначала включи туннель с tg-ws-proxy")
                } else {
                    runCatching { startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(link))) }
                        .onFailure { toast("Telegram не найден") }
                }
            })
            addView(outlinedBtn("Скопировать ссылку tg://proxy") {
                val link = Core.tgwsProxyLink()
                if (link.isBlank()) toast("Сначала включи туннель с tg-ws-proxy")
                else SharedUiHelpers.copyToClipboard(this@ModuleSettingsActivity, "tg-ws-proxy", link, "Ссылка скопирована")
            })
        })

        c.addView(card().apply {
            addView(cardTitle("Cloudflare Worker"))
            addView(hintText("Скопируй код ws-релея или открой инструкцию Flowseal."))
            addView(outlinedBtn("Скопировать код Worker (JS)") {
                SharedUiHelpers.copyToClipboard(
                    this@ModuleSettingsActivity,
                    "cf-worker.js",
                    SharedUiHelpers.FLOWSEAL_WORKER_JS,
                    "Код Cloudflare Worker скопирован",
                )
            })
            addView(outlinedBtn("Открыть гайд Flowseal") {
                runCatching { startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(SharedUiHelpers.FLOWSEAL_GUIDE_URL))) }
            })
        })
    }

    // -------------------------------------------------------------------------
    // MODE_DOH: DNS (DoH)
    // -------------------------------------------------------------------------
    private fun renderDohScreen() {
        binding.tvTitle.text = "DNS (DoH)"
        val c = binding.content
        val s0 = settingsStore.load()

        c.addView(card().apply {
            addView(switchRow(
                "Включить защищённый DNS (DoH)",
                "Шифрованный DNS для всех обычных сайтов (не затрагивает AI-список).",
                s0.enableDoh,
            ) { on ->
                settingsStore.save(settingsStore.load().copy(enableDoh = on))
            })
        })

        c.addView(card().apply {
            addView(switchRow(
                "Обход Supercell (Null's Proxy DNS)",
                "Brawl Stars, Clash Royale, Clash of Clans, Hay Day и др. через dns.nullsproxy.com напрямую — работает независимо от общего DoH.",
                s0.enableSupercellDns,
            ) { on ->
                settingsStore.save(settingsStore.load().copy(enableSupercellDns = on))
                applyLivePolicy()
            })
        })

        val (tilEndpoints, etEndpoints) = textInput("DoH URL через запятую", s0.dohEndpoints)
        c.addView(card().apply {
            addView(cardTitle("Провайдеры"))
            val cg = ChipGroup(this@ModuleSettingsActivity)
            fun presetChip(label: String, value: String) = Chip(this@ModuleSettingsActivity).apply {
                text = label
                setOnClickListener { etEndpoints.setText(value) }
            }
            cg.addView(presetChip("Cloudflare", AppSettings.CLOUDFLARE_DOH))
            cg.addView(presetChip("Google", AppSettings.GOOGLE_DOH))
            cg.addView(presetChip("Quad9", AppSettings.QUAD9_DOH))
            addView(cg)
            addView(tilEndpoints)
            addView(primaryBtn("Сохранить") {
                settingsStore.save(
                    settingsStore.load().copy(
                        dohEndpoints = etEndpoints.text?.toString()?.trim().orEmpty()
                            .ifBlank { AppSettings.DEFAULT_DOH_ENDPOINTS },
                    )
                )
                restartIfActive()
            })
        })
    }

    private fun toast(msg: String) {
        Toast.makeText(this, msg, Toast.LENGTH_SHORT).show()
    }

    companion object {
        const val EXTRA_MODE = "mode"
        const val MODE_AI = "ai"
        const val MODE_DPI = "dpi"
        const val MODE_AWG = "awg"
        const val MODE_TG = "tg"
        const val MODE_DOH = "doh"

        fun createIntent(context: Context, mode: String): Intent =
            Intent(context, ModuleSettingsActivity::class.java).putExtra(EXTRA_MODE, mode)
    }
}
