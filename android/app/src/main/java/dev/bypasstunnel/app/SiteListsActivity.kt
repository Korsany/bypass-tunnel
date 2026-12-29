package dev.bypasstunnel.app

import android.content.Context
import android.content.Intent
import android.os.Bundle
import android.view.View
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast
import androidx.appcompat.app.AppCompatActivity
import androidx.lifecycle.lifecycleScope
import com.google.android.material.button.MaterialButton
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import com.google.android.material.card.MaterialCardView
import com.google.android.material.materialswitch.MaterialSwitch
import core.Core
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject

class SiteListsActivity : AppCompatActivity() {
    private lateinit var settingsStore: SettingsStore
    private lateinit var tvAutoSaved: TextView
    private var saveAction: (() -> Unit)? = null

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_site_lists)
        settingsStore = SettingsStore(this)

        val mode = intent.getStringExtra(EXTRA_MODE) ?: MODE_FILTER
        val tvTitle = findViewById<TextView>(R.id.tvScreenTitle)
        val btnBack = findViewById<MaterialButton>(R.id.btnBack)
        tvAutoSaved = findViewById(R.id.tvAutoSaved)
        val container = findViewById<LinearLayout>(R.id.listsContainer)

        btnBack.setOnClickListener {
            saveAction?.invoke()
            finish()
        }

        val s = settingsStore.load()
        when (mode) {
            MODE_AI -> {
                tvTitle.text = "ИИ-список"
                setupAiMode(container, s)
            }
            MODE_DPI -> {
                tvTitle.text = "Домены стратегий (DPI)"
                setupDpiMode(container, s)
            }
            else -> {
                tvTitle.text = "Чёрный / белый список"
                setupFilterMode(container, s)
            }
        }
    }

    override fun onPause() {
        saveAction?.invoke()
        super.onPause()
    }

    private fun markSaved(updated: AppSettings) {
        settingsStore.save(updated)
        runCatching {
            val base = Core.getPolicyJSON(updated.routingMode)
            Core.setPolicyJSON(updated.buildPolicyJson(base))
        }
        tvAutoSaved.text = "Сохранено"
        tvAutoSaved.setTextColor(getColor(R.color.accent_primary))
    }

    private fun setupFilterMode(container: LinearLayout, s: AppSettings) {
        var selectedBlApps = s.parsedBlacklistApps()
        var selectedWlApps = s.parsedWhitelistApps()
        lateinit var swWhitelist: MaterialSwitch
        lateinit var swBypassLan: MaterialSwitch
        lateinit var blDomains: DomainListView
        lateinit var wlDomains: DomainListView

        val saveNow = {
            markSaved(
                settingsStore.load().copy(
                    filterMode = if (swWhitelist.isChecked) "whitelist" else "blacklist",
                    bypassLan = swBypassLan.isChecked,
                    blacklistDomains = blDomains.text,
                    blacklistApps = selectedBlApps.joinToString(", "),
                    whitelistDomains = wlDomains.text,
                    whitelistApps = selectedWlApps.joinToString(", "),
                )
            )
        }
        saveAction = saveNow

        val swCard = makeCard()
        val swBody = makeCardBody(swCard)
        swWhitelist = MaterialSwitch(this).apply {
            text = "Режим «Белый список» (иначе «Чёрный»)"
            isChecked = s.filterMode == "whitelist"
            setTextColor(getColor(R.color.text_primary))
            textSize = 14f
            setOnCheckedChangeListener { _, _ -> saveNow() }
        }
        swBody.addView(swWhitelist)
        swBypassLan = MaterialSwitch(this).apply {
            text = "Обход локальной сети (LAN)"
            isChecked = s.bypassLan
            setTextColor(getColor(R.color.text_primary))
            textSize = 14f
            setPadding(0, dp(8), 0, 0)
            setOnCheckedChangeListener { _, _ ->
                saveNow()
                if (BypassVpnService.state.value is TunnelState.Connected) {
                    Toast.makeText(
                        this@SiteListsActivity,
                        "Переподключи VPN, чтобы применить обход LAN",
                        Toast.LENGTH_SHORT,
                    ).show()
                }
            }
        }
        swBody.addView(swBypassLan)
        swBody.addView(TextView(this).apply {
            text = "192.168.*, 10.*, 172.16–31.*, 100.64.*, mDNS — мимо туннеля (DNS 10.0.0.1 остаётся в VPN)."
            textSize = 12f
            setTextColor(getColor(R.color.text_secondary))
        })
        container.addView(swCard, cardParams())

        // Blacklist card
        val blCard = makeCard()
        val blBody = makeCardBody(blCard)
        blDomains = DomainListView(this, "Сайты мимо туннеля", s.blacklistDomains) { saveNow() }
        val btnBlApps = makePickerButton("Приложения мимо туннеля (${selectedBlApps.size})") { btn ->
            AppPickerDialog.show(
                this,
                lifecycleScope,
                "Чёрный список",
                selectedBlApps.toSet(),
            ) { picked ->
                selectedBlApps = picked
                btn.text = "Приложения мимо туннеля (${selectedBlApps.size})"
                saveNow()
            }
        }
        blBody.addView(btnBlApps)
        blBody.addView(spacer(6))
        blBody.addView(makePickerButton("Добавить российские приложения") { _ ->
            val found = installedRussianApps(this).filter { it.first !in selectedBlApps }
            val dialog = MaterialAlertDialogBuilder(this)
            if (found.isEmpty()) {
                dialog.setMessage("Новых не нашлось.").setPositiveButton("Ок", null)
            } else {
                dialog.setTitle("Пустить мимо туннеля: ${found.size}")
                    .setMessage(found.joinToString("\n") { it.second })
                    .setNegativeButton("Отмена", null)
                    .setPositiveButton("Добавить") { _, _ ->
                        selectedBlApps = selectedBlApps + found.map { it.first }
                        btnBlApps.text = "Приложения мимо туннеля (${selectedBlApps.size})"
                        saveNow()
                    }
            }
            dialog.show()
        })
        blBody.addView(spacer(10))
        blBody.addView(blDomains)
        container.addView(blCard, cardParams())

        // Whitelist card
        val wlCard = makeCard()
        val wlBody = makeCardBody(wlCard)
        wlDomains = DomainListView(this, "Сайты через туннель", s.whitelistDomains) { saveNow() }
        val btnWlApps = makePickerButton("Приложения через туннель (${selectedWlApps.size})") { btn ->
            AppPickerDialog.show(
                this,
                lifecycleScope,
                "Белый список",
                selectedWlApps.toSet(),
            ) { picked ->
                selectedWlApps = picked
                btn.text = "Приложения через туннель (${selectedWlApps.size})"
                saveNow()
            }
        }
        wlBody.addView(btnWlApps)
        wlBody.addView(spacer(10))
        wlBody.addView(wlDomains)
        container.addView(wlCard, cardParams())
    }

    private fun setupAiMode(container: LinearLayout, s: AppSettings) {
        var selectedAiApps = s.parsedAiApps().toList()
        lateinit var aiDomains: DomainListView

        val saveNow = {
            markSaved(
                settingsStore.load().copy(
                    aiDomains = aiDomains.text,
                    aiApps = selectedAiApps.joinToString(", "),
                )
            )
        }
        saveAction = saveNow

        val card = makeCard()
        val body = makeCardBody(card)

        val tvInfo = TextView(this).apply {
            text = "Только белый список. Изменения сохраняются автоматически."
            setTextColor(getColor(R.color.text_secondary))
            textSize = 12f
        }
        val btnProbeDns = MaterialButton(
            this,
            null,
            com.google.android.material.R.attr.materialButtonOutlinedStyle,
        ).apply {
            text = "Подобрать AI DNS"
            isAllCaps = false
            setTextColor(getColor(R.color.accent_primary))
            setOnClickListener {
                Toast.makeText(
                    this@SiteListsActivity,
                    "Проверка eu.geohide.ru / sync.bezmezhau.com / geodema / malw / comss…",
                    Toast.LENGTH_SHORT,
                ).show()
                isEnabled = false
                lifecycleScope.launch {
                    val active = withContext(Dispatchers.IO) {
                        runCatching {
                            JSONObject(Core.selectBestAIDNSJSON("chatgpt.com", null)).optString("active")
                        }.getOrDefault("")
                    }
                    isEnabled = true
                    Toast.makeText(
                        this@SiteListsActivity,
                        if (active.isNotBlank()) "AI DNS: $active" else "Рабочий AI DNS не найден",
                        Toast.LENGTH_SHORT,
                    ).show()
                }
            }
        }
        val btnAiApps = makePickerButton("ИИ-приложения (${selectedAiApps.size})") { btn ->
            AppPickerDialog.show(
                this,
                lifecycleScope,
                "Приложения ИИ",
                selectedAiApps.toSet(),
            ) { picked ->
                selectedAiApps = picked
                btn.text = "ИИ-приложения (${selectedAiApps.size})"
                saveNow()
            }
        }
        aiDomains = DomainListView(this, "Сайты ИИ", s.aiDomains) { saveNow() }

        body.addView(tvInfo)
        body.addView(spacer(10))
        body.addView(btnProbeDns)
        body.addView(spacer(6))
        body.addView(btnAiApps)
        body.addView(spacer(10))
        body.addView(aiDomains)
        container.addView(card, cardParams())
    }

    private fun setupDpiMode(container: LinearLayout, s: AppSettings) {
        lateinit var ytDomains: DomainListView
        lateinit var dcDomains: DomainListView
        lateinit var extraDomains: DomainListView

        val saveNow = {
            markSaved(
                settingsStore.load().copy(
                    dpiYtDomains = ytDomains.text.ifBlank { AppSettings.DEFAULT_DPI_YT_DOMAINS },
                    dpiDcDomains = dcDomains.text.ifBlank { AppSettings.DEFAULT_DPI_DC_DOMAINS },
                    dpiExtraDomains = extraDomains.text,
                )
            )
        }
        saveAction = saveNow

        val ytCard = makeCard()
        val ytBody = makeCardBody(ytCard)
        ytDomains = DomainListView(this, "YouTube", s.dpiYtDomains) { saveNow() }
        ytBody.addView(ytDomains)
        container.addView(ytCard, cardParams())

        val dcCard = makeCard()
        val dcBody = makeCardBody(dcCard)
        dcDomains = DomainListView(this, "Discord", s.dpiDcDomains) { saveNow() }
        dcBody.addView(dcDomains)
        container.addView(dcCard, cardParams())

        val extraCard = makeCard()
        val extraBody = makeCardBody(extraCard)
        val extraInfo = TextView(this).apply {
            text = "Дополнительные домены для обхода через ciadpi (или AWG, если DPI выключен). Изменения сохраняются автоматически."
            setTextColor(getColor(R.color.text_secondary))
            textSize = 12f
        }
        extraDomains = DomainListView(this, "Доп. домены стратегии", s.dpiExtraDomains) { saveNow() }
        extraBody.addView(extraInfo)
        extraBody.addView(spacer(8))
        extraBody.addView(extraDomains)
        container.addView(extraCard, cardParams())
    }

    private fun makeCard(): MaterialCardView = MaterialCardView(this).apply {
        setCardBackgroundColor(getColor(R.color.bg_card))
        radius = 16 * resources.displayMetrics.density
        cardElevation = 0f
        strokeColor = getColor(R.color.divider)
        strokeWidth = (1 * resources.displayMetrics.density).toInt()
    }

    private fun makeCardBody(card: MaterialCardView): LinearLayout {
        val pad = (16 * resources.displayMetrics.density).toInt()
        return LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(pad, pad, pad, pad)
            card.addView(this)
        }
    }

    private fun cardParams(): LinearLayout.LayoutParams {
        val bottom = (12 * resources.displayMetrics.density).toInt()
        return LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT,
            LinearLayout.LayoutParams.WRAP_CONTENT,
        ).apply { bottomMargin = bottom }
    }

    private fun makePickerButton(label: String, onClick: (MaterialButton) -> Unit): MaterialButton {
        return MaterialButton(this).apply {
            text = label
            isAllCaps = false
            setBackgroundColor(getColor(R.color.accent_primary_container))
            setTextColor(getColor(R.color.accent_primary))
            setOnClickListener { onClick(this) }
        }
    }

    private fun spacer(dp: Int): View = View(this).apply {
        layoutParams = LinearLayout.LayoutParams(
            LinearLayout.LayoutParams.MATCH_PARENT,
            (dp * resources.displayMetrics.density).toInt(),
        )
    }

    companion object {
        private const val EXTRA_MODE = "mode"
        const val MODE_FILTER = "filter"
        const val MODE_AI = "ai"
        const val MODE_DPI = "dpi"

        fun createIntent(context: Context, mode: String): Intent =
            Intent(context, SiteListsActivity::class.java).putExtra(EXTRA_MODE, mode)
    }
}
