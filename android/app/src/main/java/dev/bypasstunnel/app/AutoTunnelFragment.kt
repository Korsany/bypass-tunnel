package dev.bypasstunnel.app

import android.content.ClipData
import android.content.ClipboardManager
import android.content.Context
import android.content.Intent
import android.net.Uri
import android.os.Bundle
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.ArrayAdapter
import android.widget.Toast
import androidx.fragment.app.Fragment
import androidx.lifecycle.lifecycleScope
import core.Core
import dev.bypasstunnel.app.databinding.FragmentAutoBinding
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONArray
import org.json.JSONObject

class AutoTunnelFragment : Fragment() {
    private var _binding: FragmentAutoBinding? = null
    private val binding get() = _binding!!

    private lateinit var settingsStore: SettingsStore
    private lateinit var profileStore: ProfileStore
    private var presetIds: List<String> = emptyList()
    private val profileExporter = ProfileExportHelper(this)

    override fun onCreateView(inflater: LayoutInflater, container: ViewGroup?, savedInstanceState: Bundle?): View {
        _binding = FragmentAutoBinding.inflate(inflater, container, false)
        return binding.root
    }

    override fun onViewCreated(view: View, savedInstanceState: Bundle?) {
        settingsStore = SettingsStore(requireContext())
        profileStore = ProfileStore(requireContext())
        val current = settingsStore.load()

        // Routing mode
        when (current.routingMode) {
            "awg_all" -> binding.chipAwgAll.isChecked = true
            "dpi_only" -> binding.chipDpiOnly.isChecked = true
            else -> binding.chipSmart.isChecked = true
        }
        updatePolicyPreview(current.routingMode)
        binding.chipGroupMode.setOnCheckedStateChangeListener { _, checkedIds ->
            val mode = modeFromChecked(checkedIds.firstOrNull())
            updatePolicyPreview(mode)
            settingsStore.save(settingsStore.load().copy(routingMode = mode))
            runCatching { Core.setPolicyJSON(Core.getPolicyJSON(mode)) }
        }

        // Switches
        binding.swAwg.isChecked = current.enableAwg
        binding.swDoh.isChecked = current.enableDoh
        binding.swTgws.isChecked = current.enableTgws
        binding.swDpi.isChecked = current.enableDpi

        val saveToggles = {
            settingsStore.save(
                settingsStore.load().copy(
                    enableAwg = binding.swAwg.isChecked,
                    enableDoh = binding.swDoh.isChecked,
                    enableTgws = binding.swTgws.isChecked,
                    enableDpi = binding.swDpi.isChecked,
                )
            )
        }
        binding.swAwg.setOnCheckedChangeListener { _, _ -> saveToggles() }
        binding.swDoh.setOnCheckedChangeListener { _, _ -> saveToggles() }
        binding.swTgws.setOnCheckedChangeListener { _, _ -> saveToggles() }
        binding.swDpi.setOnCheckedChangeListener { _, _ -> saveToggles() }

        // Stage 7 Pro controls
        binding.swAwgAuto.isChecked = current.awgAutoSelect
        binding.swAwgAuto.setOnCheckedChangeListener { _, checked ->
            settingsStore.save(settingsStore.load().copy(awgAutoSelect = checked))
        }
        refreshProStatus()

        binding.btnEditLists.setOnClickListener { showListsDialog() }
        binding.btnEditAiList.setOnClickListener { showAiListDialog() }
        binding.btnAutoDpiYt.setOnClickListener { runDpiAutoSelect("youtube") }
        binding.btnAutoDpiDc.setOnClickListener { runDpiAutoSelect("discord") }

        // AWG profile picker
        refreshAwgSummary()
        binding.btnPickAwg.setOnClickListener {
            val profiles = profileStore.listAll()
            if (profiles.isEmpty()) {
                toast("Сначала импортируйте профиль на вкладке «Главная»")
                return@setOnClickListener
            }
            ProfilePicker.show(
                context = requireContext(),
                profiles = profiles,
                current = profileStore.selectedProfile(profiles),
                store = profileStore,
                exporter = profileExporter,
                onChanged = { refreshAwgSummary() },
            ) { picked ->
                profileStore.selectProfile(picked)
                refreshAwgSummary()
                toast("Выбран: ${picked.displayName()}")
            }
        }

        binding.btnOpenWarpGen.setOnClickListener {
            WarpGenDialog.show(requireContext(), viewLifecycleOwner.lifecycleScope, profileStore) {
                refreshAwgSummary()
            }
        }

        // Telegram CF Workers + address
        binding.etTgwsWorkers.setText(current.tgwsCfWorkers)
        binding.etTgwsAddr.setText(current.tgwsAddr)

        binding.btnCopyTg.setOnClickListener {
            val link = Core.tgwsProxyLink()
            if (link.isBlank()) {
                toast("Сначала включи туннель с tg-ws-proxy")
                return@setOnClickListener
            }
            val cm = requireContext().getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
            cm.setPrimaryClip(ClipData.newPlainText("tg-ws-proxy", link))
            toast("Ссылка скопирована")
        }

        binding.btnOpenTg.setOnClickListener {
            val link = Core.tgwsProxyLink()
            if (link.isBlank()) {
                toast("Сначала включи туннель с tg-ws-proxy")
                return@setOnClickListener
            }
            runCatching {
                startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(link)))
            }.onFailure {
                toast("Не найден клиент Telegram для tg://proxy")
            }
        }

        // DPI presets + custom args
        binding.etDpiAddr.setText(current.dpiAddr)
        binding.etDpiCustom.setText(current.dpiPresetOrArgs)
        loadPresets(current.dpiPresetOrArgs)

        binding.actvDpiPreset.setOnItemClickListener { _, _, position, _ ->
            presetIds.getOrNull(position)?.let { id ->
                binding.etDpiCustom.setText(id)
                settingsStore.save(settingsStore.load().copy(dpiPresetOrArgs = id))
                val netKey = DpiNetworkCache.currentNetworkKey(requireContext())
                DpiNetworkCache.saveStrategy(settingsStore, netKey, "youtube", id)
                DpiNetworkCache.saveStrategy(settingsStore, netKey, "discord", id)
                refreshProStatus()
            }
        }

        binding.btnAutoSelectDpi.setOnClickListener { runAutoSelect() }
        binding.btnEditDpiDomains.setOnClickListener {
            startActivity(SiteListsActivity.createIntent(requireContext(), SiteListsActivity.MODE_DPI))
        }

        // DoH presets + custom URLs
        binding.etDohEndpoints.setText(current.dohEndpoints)
        binding.chipDohCf.setOnClickListener { binding.etDohEndpoints.setText(AppSettings.CLOUDFLARE_DOH) }
        binding.chipDohGoogle.setOnClickListener { binding.etDohEndpoints.setText(AppSettings.GOOGLE_DOH) }
        binding.chipDohQuad9.setOnClickListener { binding.etDohEndpoints.setText(AppSettings.QUAD9_DOH) }

        // Save all editable text settings and auto-restart if active
        binding.btnSaveAll.setOnClickListener {
            val updated = settingsStore.load().copy(
                routingMode = modeFromChecked(binding.chipGroupMode.checkedChipId),
                tgwsCfWorkers = binding.etTgwsWorkers.text?.toString()?.trim().orEmpty(),
                tgwsAddr = binding.etTgwsAddr.text?.toString()?.trim().orEmpty().ifBlank { "127.0.0.1:1443" },
                dpiAddr = binding.etDpiAddr.text?.toString()?.trim().orEmpty().ifBlank { "127.0.0.1:1080" },
                dpiPresetOrArgs = binding.etDpiCustom.text?.toString()?.trim().orEmpty().ifBlank { "general_alt12" },
                dohEndpoints = binding.etDohEndpoints.text?.toString()?.trim().orEmpty().ifBlank { AppSettings.DEFAULT_DOH_ENDPOINTS },
            )
            settingsStore.save(updated)
            val active = BypassVpnService.state.value
            if (active is TunnelState.Connected || active is TunnelState.Connecting) {
                BypassVpnService.start(requireContext(), profileStore.selectedProfile())
                toast("Сохранено — туннель перезапускается")
            } else {
                toast("Настройки сохранены")
            }
        }
    }

    private fun refreshAwgSummary() {
        val current = profileStore.selectedProfile()
        binding.tvAwgCurrent.text = if (current == null) {
            "Профиль не выбран. Нужен для Claude/Gemini и если DPI не спасает YouTube."
        } else {
            "Выбран: ${current.displayName()}\nДля YouTube DPI быстрее; AWG стабильнее при сильной блокировке."
        }
    }

    private fun modeFromChecked(id: Int?): String = when (id) {
        R.id.chipAwgAll -> "awg_all"
        R.id.chipDpiOnly -> "dpi_only"
        else -> "smart"
    }

    private fun updatePolicyPreview(mode: String) {
        val text = runCatching {
            val policy = JSONObject(Core.getPolicyJSON(mode))
            val services = policy.optJSONArray("services")
            val defaultAction = actionLabel(policy.optString("default_action"))
            buildString {
                if (services != null) {
                    for (i in 0 until services.length()) {
                        val s = services.getJSONObject(i)
                        appendLine("${s.optString("title").padEnd(10)} → ${actionLabel(s.optString("action"))}")
                    }
                }
                append("Остальное  → $defaultAction")
            }.trim()
        }.getOrElse { "Ошибка политики: ${it.message}" }
        binding.tvPolicyPreview.text = text
    }

    private fun actionLabel(action: String): String = when (action) {
        "tgws" -> "tg-ws-proxy"
        "dpi" -> "ciadpi (DPI)"
        "awg" -> "AmneziaWG (VPN)"
        "direct" -> "напрямую"
        else -> action
    }

    private fun loadPresets(selectedPreset: String) {
        val arr = JSONArray(Core.dpiPresetsJSON())
        val ids = mutableListOf<String>()
        val labels = mutableListOf<String>()
        for (i in 0 until arr.length()) {
            val obj = arr.getJSONObject(i)
            ids += obj.getString("id")
            labels += obj.getString("title")
        }
        presetIds = ids
        binding.actvDpiPreset.setAdapter(
            ArrayAdapter(requireContext(), android.R.layout.simple_dropdown_item_1line, labels)
        )
        val idx = ids.indexOf(selectedPreset)
        if (idx >= 0) {
            binding.actvDpiPreset.setText(labels[idx], false)
        } else {
            binding.actvDpiPreset.setText(selectedPreset, false)
        }
    }

    private fun runAutoSelect() {
        val settings = settingsStore.load()
        val addr = binding.etDpiAddr.text?.toString()?.trim().orEmpty().ifBlank { settings.dpiAddr }
        val netKey = DpiNetworkCache.currentNetworkKey(requireContext())
        binding.btnAutoSelectDpi.isEnabled = false
        binding.tvAutoLog.visibility = View.VISIBLE
        binding.tvAutoLog.text = "Подбор стратегии ciadpi (YouTube, googlevideo, Discord)…"
        viewLifecycleOwner.lifecycleScope.launch {
            val (winner, logText) = withContext(Dispatchers.IO) {
                runCatching {
                    val json = Core.autoSelectDPIJSON(addr, requireContext().cacheDir.absolutePath, 2500, null)
                    val obj = JSONObject(json)
                    val best = obj.optString("winner")
                    val reports = obj.optJSONArray("reports") ?: JSONArray()
                    val text = buildString {
                        if (best.isNotBlank()) appendLine("Лучший: $best\n")
                        for (i in 0 until reports.length()) {
                            val r = reports.getJSONObject(i)
                            appendLine("${r.optString("preset_id").padEnd(15)} ${r.optInt("passed")}/${r.optInt("total")}  ${r.optLong("avg_latency_ms")}ms")
                        }
                    }.trim()
                    best to text
                }.getOrElse { "" to "Ошибка автоподбора: ${it.message}" }
            }
            if (_binding != null) {
                binding.tvAutoLog.text = logText
                binding.btnAutoSelectDpi.isEnabled = true
                if (winner.isNotBlank()) {
                    settingsStore.save(settingsStore.load().copy(dpiPresetOrArgs = winner))
                    DpiNetworkCache.saveStrategy(settingsStore, netKey, "youtube", winner)
                    DpiNetworkCache.saveStrategy(settingsStore, netKey, "discord", winner)
                    binding.etDpiCustom.setText(winner)
                    loadPresets(winner)
                    refreshProStatus()
                }
            }
        }
    }

    override fun onResume() {
        super.onResume()
        if (_binding != null) {
            refreshProStatus()
        }
    }

    private fun refreshProStatus() {
        val ctx = context ?: return
        val s = settingsStore.load()
        val netKey = DpiNetworkCache.currentNetworkKey(ctx)
        val yt = DpiNetworkCache.getStrategy(settingsStore, netKey, "youtube").ifBlank { "—" }
        val dc = DpiNetworkCache.getStrategy(settingsStore, netKey, "discord").ifBlank { "—" }
        val aiDns = Core.activeAIDNSProvider().ifBlank { "авто" }
        val modeLabel = if (s.filterMode == "whitelist") "белый" else "чёрный"
        _binding?.tvProStatus?.text = "Режим: $modeLabel • Сеть: $netKey • YT: $yt • DC: $dc • AI DNS: $aiDns"
    }

    private fun showListsDialog() {
        startActivity(SiteListsActivity.createIntent(requireContext(), SiteListsActivity.MODE_FILTER))
    }

    private fun showAiListDialog() {
        startActivity(SiteListsActivity.createIntent(requireContext(), SiteListsActivity.MODE_AI))
    }

    private fun runDpiAutoSelect(serviceId: String) {
        val ctx = requireContext()
        val settings = settingsStore.load()
        val netKey = DpiNetworkCache.currentNetworkKey(ctx)
        binding.btnAutoDpiYt.isEnabled = false
        binding.btnAutoDpiDc.isEnabled = false
        binding.tvProStatus.text = "Подбор ciadpi для $serviceId ($netKey)…"

        viewLifecycleOwner.lifecycleScope.launch {
            val (ok, preset, detail) = withContext(Dispatchers.IO) {
                runCatching {
                    val json = Core.autoSelectDPIForServiceJSON(
                        serviceId,
                        settings.dpiAddr,
                        ctx.cacheDir.absolutePath,
                        null,
                    )
                    val obj = JSONObject(json)
                    val ok = obj.optBoolean("ok", false)
                    val preset = obj.optString("preset")
                    val ms = obj.optLong("latency_ms", 0)
                    val bytes = obj.optLong("bytes", 0)
                    val err = obj.optString("error")
                    Triple(ok, preset, if (ok) "$preset (${ms}мс, ${bytes}Б)" else "не найдено ($err)")
                }.getOrElse { Triple(false, "", it.message ?: "ошибка") }
            }
            if (_binding != null) {
                binding.btnAutoDpiYt.isEnabled = true
                binding.btnAutoDpiDc.isEnabled = true
                if (ok && preset.isNotBlank()) {
                    DpiNetworkCache.saveStrategy(settingsStore, netKey, serviceId, preset)
                    toast("$serviceId: $detail")
                } else {
                    DpiNetworkCache.saveStrategy(settingsStore, netKey, serviceId, "")
                    toast("$serviceId: ciadpi не подошёл → AWG")
                }
                refreshProStatus()
            }
        }
    }

    private fun toast(msg: String) {
        Toast.makeText(requireContext(), msg, Toast.LENGTH_SHORT).show()
    }

    override fun onDestroyView() {
        super.onDestroyView()
        _binding = null
    }
}
