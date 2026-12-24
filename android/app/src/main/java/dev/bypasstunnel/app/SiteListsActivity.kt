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
import com.google.android.material.card.MaterialCardView
import com.google.android.material.materialswitch.MaterialSwitch
import core.Core
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject

class SiteListsActivity : AppCompatActivity() {
    private lateinit var settingsStore: SettingsStore

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        setContentView(R.layout.activity_site_lists)
        settingsStore = SettingsStore(this)

        val mode = intent.getStringExtra(EXTRA_MODE) ?: MODE_FILTER
        val tvTitle = findViewById<TextView>(R.id.tvScreenTitle)
        val btnBack = findViewById<MaterialButton>(R.id.btnBack)
        val btnSave = findViewById<MaterialButton>(R.id.btnSaveLists)
        val container = findViewById<LinearLayout>(R.id.listsContainer)

        btnBack.setOnClickListener { finish() }

        val s = settingsStore.load()
        when (mode) {
            MODE_AI -> {
                tvTitle.text = "ИИ-список"
                setupAiMode(container, btnSave, s)
            }
            MODE_DPI -> {
                tvTitle.text = "Домены стратегий (DPI)"
                setupDpiMode(container, btnSave, s)
            }
            else -> {
                tvTitle.text = "Чёрный / белый список"
                setupFilterMode(container, btnSave, s)
            }
        }
    }

    private fun setupFilterMode(container: LinearLayout, btnSave: MaterialButton, s: AppSettings) {
        var selectedBlApps = s.parsedBlacklistApps()
        var selectedWlApps = s.parsedWhitelistApps()

        val swCard = makeCard()
        val swBody = makeCardBody(swCard)
        val swWhitelist = MaterialSwitch(this).apply {
            text = "Режим «Белый список» (иначе «Чёрный»)"
            isChecked = s.filterMode == "whitelist"
            setTextColor(getColor(R.color.text_primary))
            textSize = 14f
        }
        swBody.addView(swWhitelist)
        container.addView(swCard, cardParams())

        // Blacklist card
        val blCard = makeCard()
        val blBody = makeCardBody(blCard)
        val blDomains = DomainListView(this, "Сайты мимо туннеля", s.blacklistDomains)
        val btnBlApps = makePickerButton("Приложения мимо туннеля (${selectedBlApps.size})") { btn ->
            AppPickerDialog.show(
                this,
                lifecycleScope,
                "Чёрный список",
                selectedBlApps.toSet(),
            ) { picked ->
                selectedBlApps = picked
                btn.text = "Приложения мимо туннеля (${selectedBlApps.size})"
            }
        }
        blBody.addView(btnBlApps)
        blBody.addView(spacer(10))
        blBody.addView(blDomains)
        container.addView(blCard, cardParams())

        // Whitelist card
        val wlCard = makeCard()
        val wlBody = makeCardBody(wlCard)
        val wlDomains = DomainListView(this, "Сайты через туннель", s.whitelistDomains)
        val btnWlApps = makePickerButton("Приложения через туннель (${selectedWlApps.size})") { btn ->
            AppPickerDialog.show(
                this,
                lifecycleScope,
                "Белый список",
                selectedWlApps.toSet(),
            ) { picked ->
                selectedWlApps = picked
                btn.text = "Приложения через туннель (${selectedWlApps.size})"
            }
        }
        wlBody.addView(btnWlApps)
        wlBody.addView(spacer(10))
        wlBody.addView(wlDomains)
        container.addView(wlCard, cardParams())

        btnSave.setOnClickListener {
            val updated = settingsStore.load().copy(
                filterMode = if (swWhitelist.isChecked) "whitelist" else "blacklist",
                blacklistDomains = blDomains.text,
                blacklistApps = selectedBlApps.joinToString(", "),
                whitelistDomains = wlDomains.text,
                whitelistApps = selectedWlApps.joinToString(", "),
            )
            settingsStore.save(updated)
            val base = Core.getPolicyJSON(updated.routingMode)
            runCatching { Core.setPolicyJSON(updated.buildPolicyJson(base)) }
            Toast.makeText(this, "Списки сохранены", Toast.LENGTH_SHORT).show()
            finish()
        }
    }

    private fun setupAiMode(container: LinearLayout, btnSave: MaterialButton, s: AppSettings) {
        var selectedAiApps = s.parsedAiApps().toList()

        val card = makeCard()
        val body = makeCardBody(card)

        val tvInfo = TextView(this).apply {
            text = "Только белый список. Домены ИИ идут напрямую через умный DNS; остальной трафик ИИ-приложений идёт через основной канал."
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
            }
        }
        val aiDomains = DomainListView(this, "Сайты ИИ", s.aiDomains)

        body.addView(tvInfo)
        body.addView(spacer(10))
        body.addView(btnProbeDns)
        body.addView(spacer(6))
        body.addView(btnAiApps)
        body.addView(spacer(10))
        body.addView(aiDomains)
        container.addView(card, cardParams())

        btnSave.setOnClickListener {
            val updated = settingsStore.load().copy(
                aiDomains = aiDomains.text,
                aiApps = selectedAiApps.joinToString(", "),
            )
            settingsStore.save(updated)
            val base = Core.getPolicyJSON(updated.routingMode)
            runCatching { Core.setPolicyJSON(updated.buildPolicyJson(base)) }
            Toast.makeText(this, "ИИ-список сохранён", Toast.LENGTH_SHORT).show()
            finish()
        }
    }

    private fun setupDpiMode(container: LinearLayout, btnSave: MaterialButton, s: AppSettings) {
        val ytCard = makeCard()
        val ytBody = makeCardBody(ytCard)
        val ytDomains = DomainListView(this, "YouTube", s.dpiYtDomains)
        ytBody.addView(ytDomains)
        container.addView(ytCard, cardParams())

        val dcCard = makeCard()
        val dcBody = makeCardBody(dcCard)
        val dcDomains = DomainListView(this, "Discord", s.dpiDcDomains)
        dcBody.addView(dcDomains)
        container.addView(dcCard, cardParams())

        val extraCard = makeCard()
        val extraBody = makeCardBody(extraCard)
        val extraInfo = TextView(this).apply {
            text = "Дополнительные домены для обхода через ciadpi (или AWG, если DPI выключен)."
            setTextColor(getColor(R.color.text_secondary))
            textSize = 12f
        }
        val extraDomains = DomainListView(this, "Доп. домены стратегии", s.dpiExtraDomains)
        extraBody.addView(extraInfo)
        extraBody.addView(spacer(8))
        extraBody.addView(extraDomains)
        container.addView(extraCard, cardParams())

        btnSave.setOnClickListener {
            val updated = settingsStore.load().copy(
                dpiYtDomains = ytDomains.text.ifBlank { AppSettings.DEFAULT_DPI_YT_DOMAINS },
                dpiDcDomains = dcDomains.text.ifBlank { AppSettings.DEFAULT_DPI_DC_DOMAINS },
                dpiExtraDomains = extraDomains.text,
            )
            settingsStore.save(updated)
            val base = Core.getPolicyJSON(updated.routingMode)
            runCatching { Core.setPolicyJSON(updated.buildPolicyJson(base)) }
            Toast.makeText(this, "Домены стратегий сохранены", Toast.LENGTH_SHORT).show()
            finish()
        }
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
