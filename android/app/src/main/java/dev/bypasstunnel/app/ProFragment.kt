package dev.bypasstunnel.app

import android.os.Bundle
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.Toast
import androidx.fragment.app.Fragment
import core.Core
import dev.bypasstunnel.app.databinding.FragmentProBinding
import org.json.JSONObject

class ProFragment : Fragment() {
    private var _binding: FragmentProBinding? = null
    private val binding get() = _binding!!

    private lateinit var settingsStore: SettingsStore

    override fun onCreateView(inflater: LayoutInflater, container: ViewGroup?, savedInstanceState: Bundle?): View {
        _binding = FragmentProBinding.inflate(inflater, container, false)
        return binding.root
    }

    override fun onViewCreated(view: View, savedInstanceState: Bundle?) {
        settingsStore = SettingsStore(requireContext())
        val current = settingsStore.load()

        when (current.routingMode) {
            "awg_all" -> binding.chipAwgAll.isChecked = true
            "dpi_only" -> binding.chipDpiOnly.isChecked = true
            else -> binding.chipSmart.isChecked = true
        }
        binding.etDohEndpoints.setText(current.dohEndpoints)
        binding.etTgwsAddr.setText(current.tgwsAddr)
        binding.etDpiAddr.setText(current.dpiAddr)
        binding.etDpiCustom.setText(current.dpiPresetOrArgs)

        updatePolicyPreview(current.routingMode)

        binding.chipGroupMode.setOnCheckedStateChangeListener { _, checkedIds ->
            val mode = modeFromChecked(checkedIds.firstOrNull())
            updatePolicyPreview(mode)
        }

        binding.btnSavePro.setOnClickListener {
            val mode = modeFromChecked(binding.chipGroupMode.checkedChipId)
            val updated = settingsStore.load().copy(
                routingMode = mode,
                dohEndpoints = binding.etDohEndpoints.text?.toString()?.trim().orEmpty(),
                tgwsAddr = binding.etTgwsAddr.text?.toString()?.trim().orEmpty().ifBlank { "127.0.0.1:1443" },
                dpiAddr = binding.etDpiAddr.text?.toString()?.trim().orEmpty().ifBlank { "127.0.0.1:1080" },
                dpiPresetOrArgs = binding.etDpiCustom.text?.toString()?.trim().orEmpty().ifBlank { "general_alt12" },
            )
            settingsStore.save(updated)
            runCatching { Core.setPolicyJSON(Core.getPolicyJSON(mode)) }
            updatePolicyPreview(mode)
            Toast.makeText(requireContext(), "Сохранено (переподключите туннель)", Toast.LENGTH_SHORT).show()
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

    override fun onDestroyView() {
        super.onDestroyView()
        _binding = null
    }
}
