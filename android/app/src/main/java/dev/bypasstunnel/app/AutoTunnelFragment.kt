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
    private var presetIds: List<String> = emptyList()

    override fun onCreateView(inflater: LayoutInflater, container: ViewGroup?, savedInstanceState: Bundle?): View {
        _binding = FragmentAutoBinding.inflate(inflater, container, false)
        return binding.root
    }

    override fun onViewCreated(view: View, savedInstanceState: Bundle?) {
        settingsStore = SettingsStore(requireContext())
        val current = settingsStore.load()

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

        loadPresets(current.dpiPresetOrArgs)

        binding.actvDpiPreset.setOnItemClickListener { _, _, position, _ ->
            presetIds.getOrNull(position)?.let { id ->
                settingsStore.save(settingsStore.load().copy(dpiPresetOrArgs = id))
            }
        }

        binding.btnAutoSelectDpi.setOnClickListener {
            runAutoSelect()
        }

        binding.btnCopyTg.setOnClickListener {
            val link = Core.tgwsProxyLink()
            if (link.isBlank()) {
                toast("Сначала запустите туннель с tg-ws-proxy")
                return@setOnClickListener
            }
            val cm = requireContext().getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
            cm.setPrimaryClip(ClipData.newPlainText("tg-ws-proxy", link))
            toast("Ссылка скопирована")
        }

        binding.btnOpenTg.setOnClickListener {
            val link = Core.tgwsProxyLink()
            if (link.isBlank()) {
                toast("Сначала запустите туннель с tg-ws-proxy")
                return@setOnClickListener
            }
            runCatching {
                startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(link)))
            }.onFailure {
                toast("Не найден клиент Telegram для tg://proxy")
            }
        }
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
        binding.btnAutoSelectDpi.isEnabled = false
        binding.tvAutoLog.visibility = View.VISIBLE
        binding.tvAutoLog.text = "Подбор пресета ciadpi…"
        viewLifecycleOwner.lifecycleScope.launch {
            val (winner, logText) = withContext(Dispatchers.IO) {
                runCatching {
                    val json = Core.autoSelectDPIJSON(settings.dpiAddr, requireContext().cacheDir.absolutePath, 4000, null)
                    val obj = JSONObject(json)
                    val best = obj.optString("winner")
                    val reports = obj.optJSONArray("reports") ?: JSONArray()
                    val text = buildString {
                        if (best.isNotBlank()) appendLine("Победитель: $best\n")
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
                    loadPresets(winner)
                }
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
