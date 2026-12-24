package dev.bypasstunnel.app

import android.content.Intent
import android.content.res.ColorStateList
import android.net.Uri
import android.os.Bundle
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.Toast
import androidx.fragment.app.Fragment
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import core.Core
import dev.bypasstunnel.app.databinding.FragmentHomeBinding
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

class HomeFragment : Fragment() {
    private var _binding: FragmentHomeBinding? = null
    private val binding get() = _binding!!

    private lateinit var store: ProfileStore
    private lateinit var settingsStore: SettingsStore
    private var profiles: List<AwgProfile> = emptyList()
    private var selected: AwgProfile? = null
    private val profileExporter = ProfileExportHelper(this)

    override fun onCreateView(inflater: LayoutInflater, container: ViewGroup?, savedInstanceState: Bundle?): View {
        _binding = FragmentHomeBinding.inflate(inflater, container, false)
        return binding.root
    }

    override fun onViewCreated(view: View, savedInstanceState: Bundle?) {
        store = ProfileStore(requireContext())
        settingsStore = SettingsStore(requireContext())
        reloadProfiles()

        binding.btnMenu.setOnClickListener {
            QuickMenuSheet.show(requireActivity())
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

        binding.tvModeBadge.setOnClickListener {
            (activity as? MainActivity)?.openTab(R.id.nav_auto)
        }

        binding.cardPickProfile.setOnClickListener {
            if (profiles.isEmpty()) {
                startActivity(ModuleSettingsActivity.createIntent(requireContext(), ModuleSettingsActivity.MODE_AWG))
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

        binding.cardSiteLists.setOnClickListener {
            startActivity(SiteListsActivity.createIntent(requireContext(), SiteListsActivity.MODE_FILTER))
        }
        binding.cardModAi.setOnClickListener {
            startActivity(ModuleSettingsActivity.createIntent(requireContext(), ModuleSettingsActivity.MODE_AI))
        }
        binding.cardModDpi.setOnClickListener {
            startActivity(ModuleSettingsActivity.createIntent(requireContext(), ModuleSettingsActivity.MODE_DPI))
        }
        binding.cardModAwg.setOnClickListener {
            startActivity(ModuleSettingsActivity.createIntent(requireContext(), ModuleSettingsActivity.MODE_AWG))
        }
        binding.cardModTg.setOnClickListener {
            val link = Core.tgwsProxyLink()
            if (link.isNotBlank() && BypassVpnService.state.value is TunnelState.Connected) {
                runCatching {
                    startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(link)))
                }.onFailure {
                    Toast.makeText(requireContext(), "Telegram не найден", Toast.LENGTH_SHORT).show()
                }
            } else {
                startActivity(ModuleSettingsActivity.createIntent(requireContext(), ModuleSettingsActivity.MODE_TG))
            }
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
        val settings = settingsStore.load()
        binding.cardPickProfile.visibility = if (settings.enableAwg) View.VISIBLE else View.GONE
        if (!settings.enableAwg) return

        binding.tvProfileBadge.text = if (settings.awgAutoSelect) "Авто" else "Вручную"
        if (profile == null) {
            binding.tvProfileName.text = "Профиль не выбран"
            binding.tvProfileMeta.text = "Нажми, чтобы импортировать или создать WARP"
            binding.tvProfileMeta.visibility = View.VISIBLE
        } else {
            binding.tvProfileName.text = profile.displayName()
            binding.tvProfileMeta.visibility = View.GONE
        }
    }

    private fun setDot(view: View, color: Int) {
        view.backgroundTintList = ColorStateList.valueOf(color)
    }

    private fun renderState(state: TunnelState) {
        val ctx = context ?: return
        val settings = settingsStore.load()
        binding.cardPickProfile.visibility = if (settings.enableAwg) View.VISIBLE else View.GONE
        binding.tvModeBadge.text = when (settings.routingMode) {
            "awg_all" -> "AWG All"
            "dpi_only" -> "DPI Only"
            else -> "Smart"
        }

        val modeHint = if (settings.filterMode == "whitelist") "Белый список" else "Чёрный список (*.ru)"
        val appCount = if (settings.filterMode == "whitelist") {
            settings.parsedWhitelistApps().size
        } else {
            settings.parsedBlacklistApps().size
        }
        binding.tvSiteListsDesc.text = if (appCount > 0) "$modeHint • прилож.: $appCount" else modeHint

        val activeColor = ctx.getColor(R.color.accent_primary)
        val idleColor = ctx.getColor(R.color.text_secondary)
        val dimColor = ctx.getColor(R.color.divider)

        when (state) {
            TunnelState.Idle -> {
                setDot(binding.dotStatus, dimColor)
                binding.tvStatus.text = getString(R.string.status_idle)
                binding.tvStatus.setTextColor(ctx.getColor(R.color.text_primary))
                binding.btnToggle.text = getString(R.string.action_connect)
                binding.btnToggle.isEnabled = true

                val enabled = buildList {
                    if (settings.enableAwg) add("VPN")
                    if (settings.enableAi) add("ИИ")
                    if (settings.enableDpi) add("DPI")
                    if (settings.enableTgws) add("TG-WS")
                    if (settings.enableDoh) add("DoH")
                }
                binding.tvDetail.text = if (enabled.isEmpty()) {
                    "Все модули выключены — открой «Модули»"
                } else {
                    "Будет запущено: ${enabled.joinToString(" + ")}"
                }

                // AI tile
                setDot(binding.dotModAi, if (settings.enableAi) activeColor else dimColor)
                binding.tvModAiState.text = if (settings.enableAi) "Готов" else "Выкл"
                binding.tvModAiState.setTextColor(if (settings.enableAi) activeColor else idleColor)
                binding.tvModAiDesc.text = if (settings.aiDnsMode == "manual" && settings.aiDnsProvider.isNotBlank()) {
                    settings.aiDnsProvider
                } else {
                    "GeoHide / DoH"
                }

                // DPI tile
                setDot(binding.dotModDpi, if (settings.enableDpi) activeColor else dimColor)
                binding.tvModDpiState.text = if (settings.enableDpi) settings.dpiPresetOrArgs else "Выкл"
                binding.tvModDpiState.setTextColor(if (settings.enableDpi) activeColor else idleColor)
                binding.tvModDpiDesc.text = "ciadpi / AWG"

                // AWG tile
                setDot(binding.dotModAwg, if (settings.enableAwg || settings.enableDoh) activeColor else dimColor)
                binding.tvModAwgState.text = when {
                    settings.enableAwg && settings.enableDoh -> "VPN + DoH"
                    settings.enableAwg -> "VPN"
                    settings.enableDoh -> "DoH"
                    else -> "Выкл"
                }
                binding.tvModAwgState.setTextColor(if (settings.enableAwg || settings.enableDoh) activeColor else idleColor)
                binding.tvModAwgDesc.text = if (settings.awgAutoSelect) "Автовыбор пинга" else "Ручной профиль"

                // TG tile
                setDot(binding.dotModTg, if (settings.enableTgws) activeColor else dimColor)
                binding.tvModTgState.text = if (settings.enableTgws) "Вкл при старте" else "Выкл"
                binding.tvModTgState.setTextColor(if (settings.enableTgws) activeColor else idleColor)
                binding.tvModTgDesc.text = if (settings.tgwsCfWorkers.isNotBlank()) "WS + CF Worker" else "tg-ws-proxy"
            }

            is TunnelState.Connecting -> {
                setDot(binding.dotStatus, activeColor)
                binding.tvStatus.text = getString(R.string.status_connecting)
                binding.tvStatus.setTextColor(activeColor)
                binding.tvDetail.text = state.label
                binding.btnToggle.text = getString(R.string.action_disconnect)
                binding.btnToggle.isEnabled = true
            }

            is TunnelState.Connected -> {
                setDot(binding.dotStatus, activeColor)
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

                // AI tile
                val liveAiDns = Core.activeAIDNSProvider().ifBlank { state.aiDns }.ifBlank { "авто" }
                setDot(binding.dotModAi, if (settings.enableAi) activeColor else dimColor)
                binding.tvModAiState.text = if (settings.enableAi) "Активен" else "Выкл"
                binding.tvModAiState.setTextColor(if (settings.enableAi) activeColor else idleColor)
                binding.tvModAiDesc.text = if (settings.enableAi) liveAiDns else "Отключён"

                // DPI tile
                val dpiOn = state.dpiPreset.isNotBlank()
                setDot(binding.dotModDpi, if (dpiOn) activeColor else dimColor)
                binding.tvModDpiState.text = if (dpiOn) "Вкл" else "Через AWG"
                binding.tvModDpiState.setTextColor(if (dpiOn) activeColor else idleColor)
                binding.tvModDpiDesc.text = if (dpiOn) state.dpiPreset else "ciadpi выключен"

                // AWG tile
                val awgLabel = when {
                    state.awgActive && state.dohActive -> "VPN + DoH"
                    state.awgActive -> "VPN"
                    state.dohActive -> "DoH"
                    else -> "Выкл"
                }
                setDot(binding.dotModAwg, if (state.awgActive || state.dohActive) activeColor else dimColor)
                binding.tvModAwgState.text = awgLabel
                binding.tvModAwgState.setTextColor(if (state.awgActive || state.dohActive) activeColor else idleColor)
                binding.tvModAwgDesc.text = if (state.awgActive) state.endpoint else "Без VPN"

                // TG tile
                val tgOn = state.tgwsLink.isNotBlank()
                setDot(binding.dotModTg, if (tgOn) activeColor else dimColor)
                binding.tvModTgState.text = if (tgOn) "Открыть →" else "Выкл"
                binding.tvModTgState.setTextColor(if (tgOn) activeColor else idleColor)
                binding.tvModTgDesc.text = if (tgOn) settings.tgwsAddr else "Нажми, чтобы включить"
                clearError()
            }

            is TunnelState.Error -> {
                setDot(binding.dotStatus, ctx.getColor(R.color.status_error))
                binding.tvStatus.text = getString(R.string.status_idle)
                binding.tvStatus.setTextColor(ctx.getColor(R.color.text_primary))
                binding.btnToggle.text = getString(R.string.action_connect)
                binding.btnToggle.isEnabled = true
                showError(state.message)
            }
        }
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
