package dev.bypasstunnel.app

import android.content.Context
import android.content.Intent
import android.graphics.Color
import android.graphics.Typeface
import android.graphics.drawable.GradientDrawable
import android.os.Bundle
import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.EditText
import android.widget.HorizontalScrollView
import android.widget.LinearLayout
import android.widget.ProgressBar
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import androidx.appcompat.app.AppCompatActivity
import androidx.lifecycle.lifecycleScope
import com.google.android.material.button.MaterialButton
import core.Core
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject

/**
 * ByeByeDPI-style visual tester for raw ciadpi CLI strategies with per-target badges.
 */
class DpiTesterActivity : AppCompatActivity() {
    private lateinit var settingsStore: SettingsStore
    private lateinit var resultsBox: LinearLayout
    private lateinit var tvProgress: TextView
    private lateinit var progressBar: ProgressBar
    private lateinit var btnToggle: MaterialButton
    private lateinit var etSni: EditText

    private var selectedService = "youtube"
    private var listenAddr = "127.0.0.1:1080"
    private var scanJob: Job? = null
    private var appliedNew = false

    private var wasRunning = false
    private var prevAddr = ""
    private var prevPreset = ""

    private data class TargetOutcome(
        val label: String,
        val ok: Boolean,
        val bytes: Long,
        val latencyMs: Long,
        val error: String,
    )

    private data class StrategyOutcome(
        val args: String,
        val ok: Boolean,
        val passed: Int,
        val total: Int,
        val bytes: Long,
        val latencyMs: Long,
        val error: String,
        val targets: List<TargetOutcome>,
        val running: Boolean = false,
    )

    private val outcomes = mutableListOf<StrategyOutcome>()

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        settingsStore = SettingsStore(this)
        listenAddr = intent.getStringExtra(EXTRA_ADDR)?.trim().orEmpty().ifBlank {
            settingsStore.load().dpiAddr.ifBlank { "127.0.0.1:1080" }
        }
        val netKey = DpiNetworkCache.currentNetworkKey(this)

        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(getColor(R.color.bg_surface))
            setPadding(dp(16), dp(12), dp(16), dp(24))
        }

        // Header
        root.addView(label("‹  Подбор команд DPI", 22f).apply {
            setTypeface(typeface, Typeface.BOLD)
            setOnClickListener { finish() }
        })
        root.addView(label("Сеть: $netKey • Текущий ciadpi ставится на паузу и вернётся после теста.", 12f, R.color.text_secondary).apply {
            setPadding(0, dp(4), 0, dp(12))
        })

        // Service selector row
        val serviceRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            setPadding(0, 0, 0, dp(8))
        }
        val serviceChips = mutableListOf<Pair<String, TextView>>()
        fun updateServiceChips() {
            for ((id, tv) in serviceChips) {
                val active = id == selectedService
                tv.background = pillDrawable(if (active) 0xFFE2E2E2.toInt() else 0xFF262626.toInt(), 12)
                tv.setTextColor(if (active) 0xFF121212.toInt() else 0xFFCFCFCF.toInt())
            }
        }
        for ((id, title) in listOf("youtube" to "YouTube", "discord" to "Discord", "all" to "Всё")) {
            val chip = TextView(this).apply {
                text = title
                textSize = 13f
                setTypeface(typeface, Typeface.BOLD)
                setPadding(dp(14), dp(7), dp(14), dp(7))
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                ).apply { marginEnd = dp(8) }
                setOnClickListener {
                    if (scanJob?.isActive == true) return@setOnClickListener
                    selectedService = id
                    updateServiceChips()
                }
            }
            serviceChips += id to chip
            serviceRow.addView(chip)
        }
        updateServiceChips()
        root.addView(serviceRow)

        // Fake SNI field + presets
        root.addView(label("Fake SNI (для фейковых пакетов):", 12f, R.color.text_secondary))
        etSni = EditText(this).apply {
            setText("www.gosuslugi.ru")
            setTextColor(getColor(R.color.text_primary))
            setHintTextColor(getColor(R.color.text_secondary))
            textSize = 14f
            typeface = Typeface.MONOSPACE
            setSingleLine(true)
            background = pillDrawable(0xFF1E1E1E.toInt(), 10, 0x26FFFFFF)
            setPadding(dp(12), dp(9), dp(12), dp(9))
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
            ).apply {
                topMargin = dp(4)
                bottomMargin = dp(6)
            }
        }
        root.addView(etSni)

        val sniScroll = HorizontalScrollView(this).apply {
            isHorizontalScrollBarEnabled = false
            setPadding(0, 0, 0, dp(10))
        }
        val sniRow = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
        for (sni in listOf("www.gosuslugi.ru", "www.google.com", "ya.ru", "ozon.ru")) {
            sniRow.addView(TextView(this).apply {
                text = sni
                textSize = 11f
                setTextColor(0xFFCFCFCF.toInt())
                background = pillDrawable(0xFF232323.toInt(), 10, 0x1FFFFFFF)
                setPadding(dp(10), dp(5), dp(10), dp(5))
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                ).apply { marginEnd = dp(6) }
                setOnClickListener {
                    if (scanJob?.isActive == true) return@setOnClickListener
                    etSni.setText(sni)
                }
            })
        }
        sniScroll.addView(sniRow)
        root.addView(sniScroll)

        // Start / Stop button + progress
        btnToggle = MaterialButton(this).apply {
            text = "Начать подбор"
            isAllCaps = false
            cornerRadius = dp(12)
            setBackgroundColor(getColor(R.color.accent_primary))
            setTextColor(getColor(R.color.accent_on_primary))
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                dp(48),
            )
            setOnClickListener {
                if (scanJob?.isActive == true) stopScan(restore = true) else startScan(netKey)
            }
        }
        root.addView(btnToggle)

        progressBar = ProgressBar(this, null, android.R.attr.progressBarStyleHorizontal).apply {
            isIndeterminate = false
            max = 100
            progress = 0
            visibility = View.GONE
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                dp(6),
            ).apply { topMargin = dp(10) }
        }
        root.addView(progressBar)

        tvProgress = label("Нажми «Начать подбор», чтобы проверить 30 команд ciadpi.", 12f, R.color.text_secondary).apply {
            setPadding(0, dp(8), 0, dp(10))
        }
        root.addView(tvProgress)

        resultsBox = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }
        root.addView(resultsBox)

        setInsetContent(ScrollView(this).apply {
            setBackgroundColor(getColor(R.color.bg_surface))
            addView(root)
        })
    }

    override fun onDestroy() {
        if (scanJob?.isActive == true) {
            scanJob?.cancel()
            if (!appliedNew) restorePreviousSync()
        }
        super.onDestroy()
    }

    private fun startScan(netKey: String) {
        val sni = etSni.text?.toString()?.trim().orEmpty().ifBlank { "www.gosuslugi.ru" }
        val candidatesJson = JSONArray(Core.dpiCandidateStrategiesJSON(sni))
        val candidates = (0 until candidatesJson.length()).map { candidatesJson.getString(it) }
        if (candidates.isEmpty()) return

        appliedNew = false
        wasRunning = Core.isDPIRunning()
        prevAddr = Core.dpiListenAddr().ifBlank { listenAddr }
        prevPreset = Core.dpiActivePreset().ifBlank { settingsStore.load().dpiPresetOrArgs }

        outcomes.clear()
        btnToggle.text = "Стоп"
        progressBar.visibility = View.VISIBLE
        progressBar.max = candidates.size
        progressBar.progress = 0
        etSni.isEnabled = false
        renderResults(netKey)

        scanJob = lifecycleScope.launch {
            try {
                for ((idx, cmd) in candidates.withIndex()) {
                    ensureActive()
                    val placeholder = StrategyOutcome(
                        args = cmd,
                        ok = false,
                        passed = 0,
                        total = 0,
                        bytes = 0,
                        latencyMs = 0,
                        error = "",
                        targets = emptyList(),
                        running = true,
                    )
                    outcomes.add(0, placeholder)
                    tvProgress.text = "Проверяю ${idx + 1}/${candidates.size} • рабочих: ${outcomes.count { it.ok }}"
                    renderResults(netKey)

                    val res = withContext(Dispatchers.IO) {
                        parseResult(cmd, Core.verifyDPIStrategyJSON(cmd, selectedService, listenAddr, cacheDir.absolutePath, null))
                    }
                    outcomes.removeAt(0)
                    outcomes.add(res)
                    progressBar.progress = idx + 1
                    val okCount = outcomes.count { it.ok }
                    tvProgress.text = "Проверено ${idx + 1}/${candidates.size} • рабочих: $okCount (нажми на карточку, чтобы применить)"
                    renderResults(netKey)
                }
                val okCount = outcomes.count { it.ok }
                tvProgress.text = if (okCount > 0) {
                    "Готово! Рабочих: $okCount из ${candidates.size}. Нажми на нужную, чтобы применить."
                } else {
                    "Готово. Полностью рабочих не нашлось — попробуй другой Fake SNI или проверь частичные."
                }
            } finally {
                btnToggle.text = "Начать подбор"
                etSni.isEnabled = true
                if (!appliedNew) {
                    withContext(Dispatchers.IO) { restorePreviousSync() }
                }
            }
        }
    }

    private fun stopScan(restore: Boolean) {
        scanJob?.cancel()
        scanJob = null
        btnToggle.text = "Начать подбор"
        etSni.isEnabled = true
        tvProgress.text = "Остановлено. Проверено: ${outcomes.count { !it.running }}."
        if (restore && !appliedNew) {
            lifecycleScope.launch(Dispatchers.IO) { restorePreviousSync() }
        }
    }

    private fun restorePreviousSync() {
        runCatching {
            Core.stopDPI()
            if (wasRunning && prevPreset.isNotBlank()) {
                Core.startDPI(prevAddr.ifBlank { listenAddr }, prevPreset, cacheDir.absolutePath, null)
            }
        }
    }

    private fun applyStrategy(cmd: String, netKey: String) {
        appliedNew = true
        scanJob?.cancel()
        scanJob = null
        settingsStore.save(settingsStore.load().copy(dpiPresetOrArgs = cmd))
        when (selectedService) {
            "youtube" -> DpiNetworkCache.saveStrategy(settingsStore, netKey, "youtube", cmd)
            "discord" -> DpiNetworkCache.saveStrategy(settingsStore, netKey, "discord", cmd)
            else -> {
                DpiNetworkCache.saveStrategy(settingsStore, netKey, "youtube", cmd)
                DpiNetworkCache.saveStrategy(settingsStore, netKey, "discord", cmd)
            }
        }
        val restartNeeded = wasRunning || Core.isDPIRunning() || BypassVpnService.state.value is TunnelState.Connected
        lifecycleScope.launch {
            if (restartNeeded) {
                withContext(Dispatchers.IO) {
                    runCatching {
                        Core.stopDPI()
                        Core.startDPI(listenAddr, cmd, cacheDir.absolutePath, null)
                    }
                }
            }
            Toast.makeText(this@DpiTesterActivity, "Стратегия применена для $netKey", Toast.LENGTH_SHORT).show()
            setResult(RESULT_OK)
            finish()
        }
    }

    private fun renderResults(netKey: String) {
        resultsBox.removeAllViews()
        val sorted = outcomes.sortedWith(
            compareByDescending<StrategyOutcome> { it.running }
                .thenByDescending { it.ok }
                .thenByDescending { it.passed }
                .thenBy { if (it.latencyMs > 0) it.latencyMs else Long.MAX_VALUE }
                .thenByDescending { it.bytes },
        )
        for (item in sorted) {
            resultsBox.addView(buildCard(item, netKey))
        }
    }

    private fun buildCard(item: StrategyOutcome, netKey: String): View {
        val card = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            background = getDrawable(R.drawable.bg_glass_card)
            setPadding(dp(12), dp(10), dp(12), dp(10))
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
            ).apply { bottomMargin = dp(8) }
            if (!item.running) {
                isClickable = true
                isFocusable = true
                setOnClickListener { applyStrategy(item.args, netKey) }
            }
        }

        val topRow = LinearLayout(this).apply {
            orientation = LinearLayout.HORIZONTAL
            gravity = Gravity.CENTER_VERTICAL
        }

        val (badgeText, badgeBg, badgeFg) = when {
            item.running -> Triple("Тест…", 0xFF2C2C2C.toInt(), 0xFFD0D0D0.toInt())
            item.ok -> Triple("OK ${item.passed}/${item.total}", 0x334ADE80, 0xFF4ADE80.toInt())
            item.passed > 0 -> Triple("Частично ${item.passed}/${item.total}", 0x33FBBF24, 0xFFFBBF24.toInt())
            else -> Triple("Fail 0/${item.total}", 0x33E57373, 0xFFE57373.toInt())
        }
        topRow.addView(TextView(this).apply {
            text = badgeText
            textSize = 11f
            setTypeface(typeface, Typeface.BOLD)
            setTextColor(badgeFg)
            background = pillDrawable(badgeBg, 8)
            setPadding(dp(8), dp(3), dp(8), dp(3))
        })

        val spacer = View(this).apply {
            layoutParams = LinearLayout.LayoutParams(0, 1, 1f)
        }
        topRow.addView(spacer)

        if (!item.running) {
            val kb = item.bytes / 1024
            topRow.addView(TextView(this).apply {
                text = "${kb} КБ · ${item.latencyMs} мс"
                textSize = 11f
                setTextColor(getColor(R.color.text_secondary))
            })
        }
        card.addView(topRow)

        card.addView(TextView(this).apply {
            text = item.args
            textSize = 11.5f
            typeface = Typeface.MONOSPACE
            setTextColor(getColor(R.color.text_primary))
            setPadding(0, dp(6), 0, 0)
        })

        if (item.targets.isNotEmpty()) {
            val targetScroll = HorizontalScrollView(this).apply {
                isHorizontalScrollBarEnabled = false
                setPadding(0, dp(6), 0, 0)
            }
            val targetRow = LinearLayout(this).apply { orientation = LinearLayout.HORIZONTAL }
            for (t in item.targets) {
                val mark = if (t.ok) "✓" else "✗"
                val fg = if (t.ok) 0xFF4ADE80.toInt() else 0xFFE57373.toInt()
                val bg = if (t.ok) 0x1F4ADE80 else 0x1FE57373
                val detail = if (t.ok) "${t.latencyMs}ms" else if (t.bytes > 0) "${t.bytes / 1024}K" else ""
                targetRow.addView(TextView(this).apply {
                    text = if (detail.isNotEmpty()) "$mark ${t.label} $detail" else "$mark ${t.label}"
                    textSize = 10.5f
                    setTextColor(fg)
                    background = pillDrawable(bg, 6)
                    setPadding(dp(7), dp(2), dp(7), dp(2))
                    layoutParams = LinearLayout.LayoutParams(
                        ViewGroup.LayoutParams.WRAP_CONTENT,
                        ViewGroup.LayoutParams.WRAP_CONTENT,
                    ).apply { marginEnd = dp(5) }
                })
            }
            targetScroll.addView(targetRow)
            card.addView(targetScroll)
        }

        if (!item.running && item.passed < item.total) {
            val errLine = item.targets
                .filter { !it.ok && it.error.isNotBlank() }
                .joinToString(" · ") { "${it.label}: ${it.error}" }
                .ifBlank { item.error }
            if (errLine.isNotBlank()) {
                card.addView(TextView(this).apply {
                    text = errLine.take(180)
                    textSize = 10f
                    setTextColor(getColor(R.color.text_secondary))
                    setPadding(0, dp(4), 0, 0)
                })
            }
        }
        return card
    }

    private fun parseResult(args: String, json: String): StrategyOutcome {
        return runCatching {
            val o = JSONObject(json)
            val arr = o.optJSONArray("targets") ?: JSONArray()
            val tList = (0 until arr.length()).map { i ->
                val t = arr.getJSONObject(i)
                TargetOutcome(
                    label = t.optString("label"),
                    ok = t.optBoolean("ok", false),
                    bytes = t.optLong("bytes", 0L),
                    latencyMs = t.optLong("latency_ms", 0L),
                    error = t.optString("error"),
                )
            }
            StrategyOutcome(
                args = args,
                ok = o.optBoolean("ok", false),
                passed = o.optInt("passed", 0),
                total = o.optInt("total", tList.size),
                bytes = o.optLong("bytes", 0L),
                latencyMs = o.optLong("latency_ms", 0L),
                error = o.optString("error"),
                targets = tList,
            )
        }.getOrElse {
            StrategyOutcome(
                args = args,
                ok = false,
                passed = 0,
                total = 0,
                bytes = 0,
                latencyMs = 0,
                error = it.message ?: "parse error",
                targets = emptyList(),
            )
        }
    }

    private fun pillDrawable(fill: Int, radiusDp: Int, stroke: Int = Color.TRANSPARENT): GradientDrawable =
        GradientDrawable().apply {
            shape = GradientDrawable.RECTANGLE
            cornerRadius = dp(radiusDp).toFloat()
            setColor(fill)
            if (stroke != Color.TRANSPARENT) setStroke(dp(1), stroke)
        }

    companion object {
        private const val EXTRA_ADDR = "dpi_addr"

        fun createIntent(context: Context, addr: String): Intent =
            Intent(context, DpiTesterActivity::class.java).putExtra(EXTRA_ADDR, addr)
    }
}
