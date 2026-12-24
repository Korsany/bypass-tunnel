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
import androidx.lifecycle.lifecycleScope
import core.Core
import dev.bypasstunnel.app.databinding.FragmentHomeBinding
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject

class HomeFragment : Fragment() {
    private var _binding: FragmentHomeBinding? = null
    private val binding get() = _binding!!

    private lateinit var store: ProfileStore
    private lateinit var settingsStore: SettingsStore
    private var selected: AwgProfile? = null

    override fun onCreateView(inflater: LayoutInflater, container: ViewGroup?, savedInstanceState: Bundle?): View {
        _binding = FragmentHomeBinding.inflate(inflater, container, false)
        return binding.root
    }

    override fun onViewCreated(view: View, savedInstanceState: Bundle?) {
        store = ProfileStore(requireContext())
        settingsStore = SettingsStore(requireContext())
        selected = store.selectedProfile()

        binding.btnToggle.setOnClickListener {
            clearError()
            when (BypassVpnService.state.value) {
                is TunnelState.Connected, is TunnelState.Connecting -> BypassVpnService.stop(requireContext())
                else -> {
                    selected = store.selectedProfile()
                    (activity as? MainActivity)?.requestPermissionsAndStart(selected)
                }
            }
        }

        binding.btnFixYoutube.setOnClickListener { fixVideoOrChat("youtube", "YouTube") }
        binding.btnFixDiscord.setOnClickListener { fixVideoOrChat("discord", "Discord") }
        binding.btnFixTelegram.setOnClickListener { fixTelegram() }
        binding.btnFixAi.setOnClickListener { fixAi() }

        viewLifecycleOwner.lifecycleScope.launch {
            BypassVpnService.state.collect { state ->
                if (_binding != null) {
                    renderState(state)
                    renderServiceRows(state)
                }
            }
        }
    }

    override fun onResume() {
        super.onResume()
        selected = store.selectedProfile()
        renderServiceRows(BypassVpnService.state.value)
    }

    private fun renderState(state: TunnelState) {
        when (state) {
            is TunnelState.Idle -> {
                setStatusDot(R.color.text_secondary)
                binding.tvStatus.text = "Отключено"
                binding.tvStatus.setTextColor(requireContext().getColor(R.color.text_secondary))
                binding.btnToggle.isEnabled = true
                binding.btnToggle.text = "Подключить"
                binding.btnToggle.backgroundTintList = ColorStateList.valueOf(requireContext().getColor(R.color.accent_primary))
                binding.btnToggle.setTextColor(requireContext().getColor(R.color.accent_on_primary))
            }

            is TunnelState.Connecting -> {
                setStatusDot(R.color.accent_primary)
                binding.tvStatus.text = "Подключение…"
                binding.tvStatus.setTextColor(requireContext().getColor(R.color.accent_primary))
                binding.btnToggle.isEnabled = false
                binding.btnToggle.text = "Подключение…"
            }

            is TunnelState.Connected -> {
                setStatusDot(R.color.status_ok)
                binding.tvStatus.text = "Подключено"
                binding.tvStatus.setTextColor(requireContext().getColor(R.color.status_ok))
                binding.btnToggle.isEnabled = true
                binding.btnToggle.text = "Отключить"
                binding.btnToggle.backgroundTintList = ColorStateList.valueOf(requireContext().getColor(R.color.accent_primary_container))
                binding.btnToggle.setTextColor(requireContext().getColor(R.color.accent_primary))
            }

            is TunnelState.Error -> {
                setStatusDot(R.color.status_error)
                binding.tvStatus.text = "Ошибка"
                binding.tvStatus.setTextColor(requireContext().getColor(R.color.status_error))
                binding.btnToggle.isEnabled = true
                binding.btnToggle.text = "Подключить"
                binding.btnToggle.backgroundTintList = ColorStateList.valueOf(requireContext().getColor(R.color.accent_primary))
                binding.btnToggle.setTextColor(requireContext().getColor(R.color.accent_on_primary))
                showError(state.message)
            }
        }
    }

    private fun renderServiceRows(state: TunnelState) {
        val ctx = context ?: return
        val connected = state is TunnelState.Connected
        val netKey = DpiNetworkCache.currentNetworkKey(ctx)
        val settings = settingsStore.load()

        // YouTube
        val ytCached = DpiNetworkCache.getStrategy(settingsStore, netKey, "youtube").isNotBlank()
        when {
            !connected -> setRow(binding.dotYoutube, binding.tvYoutubeStatus, R.color.text_secondary, "Ожидание")
            ytCached -> setRow(binding.dotYoutube, binding.tvYoutubeStatus, R.color.status_ok, "Работает напрямую")
            else -> setRow(binding.dotYoutube, binding.tvYoutubeStatus, R.color.accent_primary, "Работает через сеть")
        }

        // Discord
        val dcCached = DpiNetworkCache.getStrategy(settingsStore, netKey, "discord").isNotBlank()
        when {
            !connected -> setRow(binding.dotDiscord, binding.tvDiscordStatus, R.color.text_secondary, "Ожидание")
            dcCached -> setRow(binding.dotDiscord, binding.tvDiscordStatus, R.color.status_ok, "Работает напрямую")
            else -> setRow(binding.dotDiscord, binding.tvDiscordStatus, R.color.accent_primary, "Работает через сеть")
        }

        // Telegram
        val tgActive = connected && (state as TunnelState.Connected).tgwsLink.isNotBlank()
        when {
            tgActive -> setRow(binding.dotTelegram, binding.tvTelegramStatus, R.color.status_ok, "Подключено")
            settings.enableTgws && !connected -> setRow(binding.dotTelegram, binding.tvTelegramStatus, R.color.text_secondary, "Включится при старте")
            else -> setRow(binding.dotTelegram, binding.tvTelegramStatus, R.color.text_secondary, "Выключено")
        }

        // AI
        val aiReady = Core.activeAIDNSProvider().isNotBlank()
        when {
            !connected -> setRow(binding.dotAi, binding.tvAiStatus, R.color.text_secondary, "Ожидание")
            aiReady -> setRow(binding.dotAi, binding.tvAiStatus, R.color.status_ok, "Работает")
            else -> setRow(binding.dotAi, binding.tvAiStatus, R.color.accent_primary, "Автоподбор активен")
        }
    }

    private fun fixVideoOrChat(serviceId: String, title: String) {
        val ctx = requireContext()
        val settings = settingsStore.load()
        val netKey = DpiNetworkCache.currentNetworkKey(ctx)
        val dot = if (serviceId == "youtube") binding.dotYoutube else binding.dotDiscord
        val status = if (serviceId == "youtube") binding.tvYoutubeStatus else binding.tvDiscordStatus
        val btn = if (serviceId == "youtube") binding.btnFixYoutube else binding.btnFixDiscord

        btn.isEnabled = false
        setRow(dot, status, R.color.accent_primary, "Проверка…")

        viewLifecycleOwner.lifecycleScope.launch {
            val (ok, preset) = withContext(Dispatchers.IO) {
                runCatching {
                    val json = Core.autoSelectDPIForServiceJSON(
                        serviceId,
                        settings.dpiAddr,
                        ctx.cacheDir.absolutePath,
                        null,
                    )
                    val obj = JSONObject(json)
                    obj.optBoolean("ok", false) to obj.optString("preset")
                }.getOrDefault(false to "")
            }
            if (_binding == null) return@launch
            btn.isEnabled = true
            if (ok && preset.isNotBlank()) {
                DpiNetworkCache.saveStrategy(settingsStore, netKey, serviceId, preset)
                setRow(dot, status, R.color.status_ok, "Исправлено")
                toast("$title настроен")
                if (BypassVpnService.state.value is TunnelState.Connected) {
                    (activity as? MainActivity)?.requestPermissionsAndStart(store.selectedProfile())
                }
            } else {
                DpiNetworkCache.saveStrategy(settingsStore, netKey, serviceId, "")
                setRow(dot, status, R.color.accent_primary, "Через основной канал")
                toast("$title оставлен через основной канал")
            }
        }
    }

    private fun fixTelegram() {
        val settings = settingsStore.load()
        if (!settings.enableTgws) {
            settingsStore.save(settings.copy(enableTgws = true))
            toast("Подключение для Telegram включено")
            if (BypassVpnService.state.value is TunnelState.Connected) {
                (activity as? MainActivity)?.requestPermissionsAndStart(store.selectedProfile())
            }
            return
        }
        val link = Core.tgwsProxyLink()
        if (link.isBlank()) {
            (activity as? MainActivity)?.requestPermissionsAndStart(store.selectedProfile())
            return
        }
        runCatching {
            startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(link)))
        }.onFailure {
            toast("Не удалось открыть Telegram")
        }
    }

    private fun fixAi() {
        binding.btnFixAi.isEnabled = false
        setRow(binding.dotAi, binding.tvAiStatus, R.color.accent_primary, "Проверка…")
        viewLifecycleOwner.lifecycleScope.launch {
            val active = withContext(Dispatchers.IO) {
                runCatching {
                    JSONObject(Core.selectBestAIDNSJSON("chatgpt.com", null)).optString("active")
                }.getOrDefault("")
            }
            if (_binding == null) return@launch
            binding.btnFixAi.isEnabled = true
            if (active.isNotBlank()) {
                setRow(binding.dotAi, binding.tvAiStatus, R.color.status_ok, "Исправлено")
                toast("Сервисы ИИ настроены")
            } else {
                setRow(binding.dotAi, binding.tvAiStatus, R.color.status_error, "Недоступно")
                toast("Не удалось подобрать маршрут для ИИ")
            }
        }
    }

    private fun setRow(dot: View, label: android.widget.TextView, colorRes: Int, text: String) {
        val color = requireContext().getColor(colorRes)
        dot.backgroundTintList = ColorStateList.valueOf(color)
        label.text = text
        label.setTextColor(color)
    }

    private fun setStatusDot(colorRes: Int) {
        binding.vStatusDot.backgroundTintList = ColorStateList.valueOf(requireContext().getColor(colorRes))
    }

    private fun showError(msg: String) {
        binding.tvError.text = msg
        binding.tvError.visibility = View.VISIBLE
    }

    private fun clearError() {
        binding.tvError.visibility = View.GONE
    }

    private fun toast(msg: String) {
        Toast.makeText(requireContext(), msg, Toast.LENGTH_SHORT).show()
    }

    override fun onDestroyView() {
        super.onDestroyView()
        _binding = null
    }
}
