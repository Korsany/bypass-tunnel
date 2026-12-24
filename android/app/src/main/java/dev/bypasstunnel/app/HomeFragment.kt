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
        binding.btnOpenModules.setOnClickListener {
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
        } else {
            binding.tvProfileName.text = profile.displayName()
            binding.tvProfileMeta.text = "Нажми, чтобы сменить или проверить пинг"
        }
    }

    private fun setDot(view: View, color: Int) {
        view.backgroundTintList = ColorStateList.valueOf(color)
    }

    private fun setPill(tv: android.widget.TextView, light: Boolean, text: String) {
        tv.text = text
        tv.setBackgroundResource(if (light) R.drawable.bg_mono_pill_light else R.drawable.bg_mono_pill_dark)
        tv.setTextColor(if (light) 0xFF121212.toInt() else 0xFF9A9A9A.toInt())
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

        val isWhitelist = settings.filterMode == "whitelist"
        binding.tvSiteListsBadge.text = if (isWhitelist) "Белый список" else "Чёрный список"
        val appCount = if (isWhitelist) settings.parsedWhitelistApps().size else settings.parsedBlacklistApps().size
        binding.tvSiteListsDesc.text = buildString {
            append(if (isWhitelist) "Только выбранные в туннеле" else "*.ru мимо туннеля")
            if (appCount > 0) append(" • прилож.: $appCount")
        }

        val inkColor = ctx.getColor(R.color.mono_ink)
        val idleDot = 0xFF8A8A8A.toInt()

        when (state) {
            TunnelState.Idle -> {
                setDot(binding.dotStatus, idleDot)
                binding.tvStatus.text = getString(R.string.status_idle)
                binding.tvStatus.setTextColor(inkColor)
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
                    "Запуск: ${enabled.joinToString(" · ")}"
                }

                binding.tvModAiState.text = if (settings.enableAi) {
                    if (settings.aiDnsMode == "manual" && settings.aiDnsProvider.isNotBlank()) settings.aiDnsProvider else "GeoHide / DoH"
                } else "Выкл"

                binding.tvModDpiState.text = if (settings.enableDpi) settings.dpiPresetOrArgs else "Выкл"

                binding.tvModAwgState.text = when {
                    settings.enableAwg && settings.enableDoh -> "VPN + DoH\n${if (settings.awgAutoSelect) "Авто-пинг" else "Вручную"}"
                    settings.enableAwg -> "VPN\n${if (settings.awgAutoSelect) "Авто-пинг" else "Вручную"}"
                    settings.enableDoh -> "DoH"
                    else -> "Выкл"
                }

                setPill(binding.tvModTgState, settings.enableTgws, if (settings.enableTgws) "Вкл при старте" else "Выкл")
                binding.tvModTgDesc.text = if (settings.tgwsCfWorkers.isNotBlank()) "WS + CF Worker" else "Работает отдельно от VPN"
            }

            is TunnelState.Connecting -> {
                setDot(binding.dotStatus, inkColor)
                binding.tvStatus.text = getString(R.string.status_connecting)
                binding.tvStatus.setTextColor(inkColor)
                binding.tvDetail.text = state.label
                binding.btnToggle.text = getString(R.string.action_disconnect)
                binding.btnToggle.isEnabled = true
            }

            is TunnelState.Connected -> {
                setDot(binding.dotStatus, inkColor)
                binding.tvStatus.text = getString(R.string.status_connected)
                binding.tvStatus.setTextColor(inkColor)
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

                val liveAiDns = Core.activeAIDNSProvider().ifBlank { state.aiDns }.ifBlank { "авто" }
                binding.tvModAiState.text = if (settings.enableAi) liveAiDns else "Выкл"

                binding.tvModDpiState.text = if (state.dpiPreset.isNotBlank()) state.dpiPreset else "Через AWG"

                binding.tvModAwgState.text = when {
                    state.awgActive && state.dohActive -> "VPN + DoH\n${state.endpoint}"
                    state.awgActive -> "VPN\n${state.endpoint}"
                    state.dohActive -> "DoH"
                    else -> "Выкл"
                }

                val tgOn = state.tgwsLink.isNotBlank()
                setPill(binding.tvModTgState, tgOn, if (tgOn) "Открыть →" else "Выкл")
                binding.tvModTgDesc.text = if (tgOn) settings.tgwsAddr else "Нажми, чтобы включить"
                clearError()
            }

            is TunnelState.Error -> {
                setDot(binding.dotStatus, ctx.getColor(R.color.status_error))
                binding.tvStatus.text = getString(R.string.status_idle)
                binding.tvStatus.setTextColor(inkColor)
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
