package dev.bypasstunnel.app

import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.fragment.app.Fragment
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import core.Core
import dev.bypasstunnel.app.databinding.FragmentHomeBinding
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray

class HomeFragment : Fragment() {
    private var _binding: FragmentHomeBinding? = null
    private val binding get() = _binding!!

    private lateinit var store: ProfileStore
    private lateinit var settingsStore: SettingsStore
    private var profiles: List<AwgProfile> = emptyList()
    private var selected: AwgProfile? = null
    private val profileExporter = ProfileExportHelper(this)

    private val importLauncher = registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri == null) return@registerForActivityResult
        clearError()
        viewLifecycleOwner.lifecycleScope.launch {
            runCatching {
                withContext(Dispatchers.IO) { store.importFromUri(requireContext(), uri) }
            }.onSuccess {
                reloadProfiles()
            }.onFailure { err ->
                showError("Ошибка импорта: ${err.message ?: err.javaClass.simpleName}")
            }
        }
    }

    override fun onCreateView(inflater: LayoutInflater, container: ViewGroup?, savedInstanceState: Bundle?): View {
        _binding = FragmentHomeBinding.inflate(inflater, container, false)
        return binding.root
    }

    override fun onViewCreated(view: View, savedInstanceState: Bundle?) {
        store = ProfileStore(requireContext())
        settingsStore = SettingsStore(requireContext())
        reloadProfiles()

        binding.btnImport.setOnClickListener {
            importLauncher.launch(arrayOf("*/*"))
        }

        binding.cardPickProfile.setOnClickListener {
            if (profiles.isEmpty()) {
                importLauncher.launch(arrayOf("*/*"))
                return@setOnClickListener
            }
            ProfilePicker.show(
                context = requireContext(),
                profiles = profiles,
                current = selected,
                store = store,
                exporter = profileExporter,
                onChanged = { reloadProfiles() },
            ) { profile ->
                selected = profile
                store.selectProfile(profile)
                renderProfileCard(profile)
                renderState(BypassVpnService.state.value)
            }
        }

        binding.tvModeBadge.setOnClickListener {
            (activity as? MainActivity)?.openTab(R.id.nav_auto)
        }

        binding.btnToggle.setOnClickListener {
            clearError()
            when (BypassVpnService.state.value) {
                is TunnelState.Connected, is TunnelState.Connecting -> {
                    binding.btnToggle.text = getString(R.string.action_connect)
                    BypassVpnService.stop(requireContext())
                }
                else -> {
                    val settings = settingsStore.load()
                    if (settings.enableAwg && !settings.awgAutoSelect && selected == null) {
                        showError(getString(R.string.hint_no_profiles))
                        return@setOnClickListener
                    }
                    binding.btnToggle.text = getString(R.string.action_disconnect)
                    (activity as? MainActivity)?.requestPermissionsAndStart(selected)
                }
            }
        }

        binding.btnProbe.setOnClickListener { runProbe() }

        binding.cardModTg.setOnClickListener {
            val link = Core.tgwsProxyLink()
            if (link.isNotBlank()) {
                runCatching {
                    startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(link)))
                }.onFailure {
                    Toast.makeText(requireContext(), "Telegram не найден", Toast.LENGTH_SHORT).show()
                }
            } else {
                (activity as? MainActivity)?.openTab(R.id.nav_auto)
            }
        }
        binding.cardModDpi.setOnClickListener {
            (activity as? MainActivity)?.openTab(R.id.nav_auto)
        }
        binding.btnHomeUpdate.text = "v${UpdateChecker.currentVersion(requireContext())} ↻"
        binding.btnHomeUpdate.setOnClickListener {
            UpdateChecker.check(requireActivity(), viewLifecycleOwner.lifecycleScope, silent = false) {
                refreshUpdateBanner()
            }
        }
        binding.cardUpdateBanner.setOnClickListener {
            UpdateChecker.promptDownload(requireActivity(), viewLifecycleOwner.lifecycleScope)
        }
        refreshUpdateBanner()

        binding.cardModAwg.setOnClickListener {
            (activity as? MainActivity)?.openTab(R.id.nav_auto)
        }
        binding.cardModAi.setOnClickListener {
            startActivity(SiteListsActivity.createIntent(requireContext(), SiteListsActivity.MODE_AI))
        }
        binding.cardSiteLists.setOnClickListener {
            startActivity(SiteListsActivity.createIntent(requireContext(), SiteListsActivity.MODE_FILTER))
        }

        viewLifecycleOwner.lifecycleScope.launch {
            viewLifecycleOwner.repeatOnLifecycle(Lifecycle.State.STARTED) {
                BypassVpnService.state.collect { renderState(it) }
            }
        }
    }

    override fun onResume() {
        super.onResume()
        if (_binding != null) {
            reloadProfiles()
            refreshUpdateBanner()
        }
    }

    fun refreshUpdateBanner() {
        val b = _binding ?: return
        val info = UpdateChecker.availableUpdate
        if (info != null) {
            b.cardUpdateBanner.visibility = View.VISIBLE
            b.tvUpdateBanner.text = if (info.isRebuild) {
                "Обновлённая сборка v${info.version}"
            } else {
                "Доступна версия v${info.version}"
            }
        } else {
            b.cardUpdateBanner.visibility = View.GONE
        }
    }

    private fun runProbe() {
        binding.btnProbe.isEnabled = false
        binding.tvProbeSummary.visibility = View.VISIBLE
        binding.tvProbeSummary.text = "Проверка сервисов…"
        viewLifecycleOwner.lifecycleScope.launch {
            val resultText = withContext(Dispatchers.IO) {
                runCatching {
                    val socks = if (Core.isDPIRunning()) Core.dpiListenAddr() else ""
                    val arr = JSONArray(Core.probeServicesJSON(socks, 4500, null))
                    buildString {
                        for (i in 0 until arr.length()) {
                            val obj = arr.getJSONObject(i)
                            val mark = if (obj.optBoolean("ok")) "OK  " else "FAIL"
                            val id = obj.optString("id")
                            val lat = obj.optLong("latency_ms")
                            val code = obj.optInt("status_code")
                            appendLine("$mark ${id.padEnd(14)} $code  ${lat}ms")
                        }
                    }.trim()
                }.getOrElse { "Ошибка проб: ${it.message}" }
            }
            if (_binding != null) {
                binding.tvProbeSummary.text = resultText
                binding.btnProbe.isEnabled = true
            }
        }
    }

    private fun reloadProfiles() {
        viewLifecycleOwner.lifecycleScope.launch {
            val loaded = withContext(Dispatchers.IO) { store.listAll() }
            if (_binding == null) return@launch
            profiles = loaded
            selected = store.selectedProfile(loaded)
            renderProfileCard(selected)
            renderState(BypassVpnService.state.value)
        }
    }

    private fun renderProfileCard(profile: AwgProfile?) {
        if (profile == null) {
            binding.tvProfileName.text = "Не выбран"
            binding.tvProfileMeta.text = getString(R.string.hint_no_profiles)
            binding.tvProfileMeta.visibility = View.VISIBLE
        } else {
            binding.tvProfileName.text = profile.displayName()
            binding.tvProfileMeta.visibility = View.GONE
        }
    }

    private fun renderState(state: TunnelState) {
        val ctx = context ?: return
        val settings = settingsStore.load()
        binding.tvModeBadge.text = when (settings.routingMode) {
            "awg_all" -> "AWG All"
            "dpi_only" -> "DPI Only"
            else -> "Smart"
        }

        val activeColor = ctx.getColor(R.color.accent_primary)
        val idleColor = ctx.getColor(R.color.text_secondary)

        when (state) {
            TunnelState.Idle -> {
                binding.dotStatus.backgroundTintList = android.content.res.ColorStateList.valueOf(ctx.getColor(R.color.divider))
                binding.tvStatus.text = getString(R.string.status_idle)
                binding.tvStatus.setTextColor(ctx.getColor(R.color.text_primary))
                binding.btnToggle.text = getString(R.string.action_connect)
                binding.btnToggle.isEnabled = true

                val enabled = buildList {
                    if (settings.enableAwg) add("VPN")
                    if (settings.enableTgws) add("TG-WS")
                    if (settings.enableDpi) add("DPI")
                    if (settings.enableDoh) add("DoH")
                }
                binding.tvDetail.text = if (enabled.isEmpty()) {
                    "Все модули выключены — открой «Модули»"
                } else {
                    "Будет запущено: ${enabled.joinToString(" + ")}"
                }

                binding.tvModTgState.text = if (settings.enableTgws) "Вкл при старте" else "Выкл"
                binding.tvModTgState.setTextColor(idleColor)
                val workerHint = if (settings.tgwsCfWorkers.isNotBlank()) " + CF Worker" else ""
                binding.tvModTgDesc.text = "WS$workerHint • работает отдельно от VPN"

                binding.tvModDpiState.text = if (settings.enableDpi) settings.dpiPresetOrArgs else "Выкл"
                binding.tvModDpiState.setTextColor(idleColor)
                binding.tvModDpiDesc.text = "Быстрее VPN; если тормозит — AWG"

                binding.tvModAwgState.text = if (settings.enableAwg || settings.enableDoh) "Готов" else "Выкл"
                binding.tvModAwgState.setTextColor(idleColor)
                binding.tvModAwgDesc.text = buildAwgSummary(settings)

                binding.tvModAiState.text = "Готов"
                binding.tvModAiState.setTextColor(idleColor)
                binding.tvModAiDesc.text = "Умный DNS (GeoHide / DoH) • нажми для списка"

                val modeHint = if (settings.filterMode == "whitelist") "Белый список" else "Чёрный список (*.ru)"
                val appCount = if (settings.filterMode == "whitelist") {
                    settings.parsedWhitelistApps().size
                } else {
                    settings.parsedBlacklistApps().size
                }
                binding.tvSiteListsDesc.text = if (appCount > 0) "$modeHint • прилож.: $appCount" else modeHint
            }

            is TunnelState.Connecting -> {
                binding.dotStatus.backgroundTintList = android.content.res.ColorStateList.valueOf(activeColor)
                binding.tvStatus.text = getString(R.string.status_connecting)
                binding.tvStatus.setTextColor(activeColor)
                binding.tvDetail.text = state.label
                binding.btnToggle.text = getString(R.string.action_disconnect)
                binding.btnToggle.isEnabled = true
            }

            is TunnelState.Connected -> {
                binding.dotStatus.backgroundTintList = android.content.res.ColorStateList.valueOf(activeColor)
                binding.tvStatus.text = getString(R.string.status_connected)
                binding.tvStatus.setTextColor(activeColor)
                binding.tvDetail.text = buildString {
                    append(state.label)
                    if (state.endpoint.isNotBlank()) append(" • ${state.endpoint}")
                }
                if (profiles.isNotEmpty()) {
                    store.selectedProfile(profiles)?.let {
                        selected = it
                        renderProfileCard(it)
                    }
                }
                binding.btnToggle.text = getString(R.string.action_disconnect)
                binding.btnToggle.isEnabled = true

                if (state.tgwsLink.isNotBlank()) {
                    binding.tvModTgState.text = "Открыть →"
                    binding.tvModTgState.setTextColor(activeColor)
                    binding.tvModTgDesc.text = "Активен (${settings.tgwsAddr}) • нажми для TG"
                } else {
                    binding.tvModTgState.text = "Выкл"
                    binding.tvModTgState.setTextColor(idleColor)
                    binding.tvModTgDesc.text = "Нажми, чтобы включить в «Модули»"
                }

                if (state.dpiPreset.isNotBlank()) {
                    binding.tvModDpiState.text = "Вкл"
                    binding.tvModDpiState.setTextColor(activeColor)
                    binding.tvModDpiDesc.text = "${state.dpiPreset} • ${state.dpiAddr}"
                } else {
                    binding.tvModDpiState.text = "Выкл"
                    binding.tvModDpiState.setTextColor(idleColor)
                    binding.tvModDpiDesc.text = "Нажми, чтобы включить в «Модули»"
                }

                val awgLabel = when {
                    state.awgActive && state.dohActive -> "VPN + DoH"
                    state.awgActive -> "VPN"
                    state.dohActive -> "DoH"
                    else -> "Выкл"
                }
                binding.tvModAwgState.text = awgLabel
                binding.tvModAwgState.setTextColor(if (state.awgActive || state.dohActive) activeColor else idleColor)
                binding.tvModAwgDesc.text = buildString {
                    if (state.awgActive) append(state.endpoint)
                    if (state.awgActive && state.dohActive) append(" • ")
                    if (state.dohActive) append("DoH 127.0.0.1:5335")
                    if (!state.awgActive && !state.dohActive) append("Выключено в «Модули»")
                }

                val liveAiDns = Core.activeAIDNSProvider().ifBlank { state.aiDns }.ifBlank { "GeoHide / авто" }
                binding.tvModAiState.text = "Вкл"
                binding.tvModAiState.setTextColor(activeColor)
                binding.tvModAiDesc.text = "Разблокировка ИИ • DNS: $liveAiDns"

                val modeHint = if (settings.filterMode == "whitelist") "Белый список" else "Чёрный список (*.ru)"
                val appCount = if (settings.filterMode == "whitelist") {
                    settings.parsedWhitelistApps().size
                } else {
                    settings.parsedBlacklistApps().size
                }
                binding.tvSiteListsDesc.text = if (appCount > 0) "$modeHint • прилож.: $appCount" else modeHint
                clearError()
            }

            is TunnelState.Error -> {
                binding.dotStatus.backgroundTintList = android.content.res.ColorStateList.valueOf(ctx.getColor(R.color.status_error))
                binding.tvStatus.text = getString(R.string.status_idle)
                binding.tvStatus.setTextColor(ctx.getColor(R.color.text_primary))
                binding.btnToggle.text = getString(R.string.action_connect)
                binding.btnToggle.isEnabled = true
                showError(state.message)
            }
        }
    }

    private fun buildAwgSummary(settings: AppSettings): String {
        val parts = mutableListOf<String>()
        if (settings.enableAwg) parts += "AmneziaWG"
        if (settings.enableDoh) parts += "DoH DNS"
        return if (parts.isEmpty()) "Выключено" else parts.joinToString(" + ")
    }

    private fun showError(message: String) {
        binding.tvError.text = message
        binding.tvError.visibility = View.VISIBLE
    }

    private fun clearError() {
        binding.tvError.text = ""
        binding.tvError.visibility = View.GONE
    }

    override fun onDestroyView() {
        super.onDestroyView()
        _binding = null
    }
}
