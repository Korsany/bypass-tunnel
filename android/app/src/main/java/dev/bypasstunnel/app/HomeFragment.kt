package dev.bypasstunnel.app

import android.os.Bundle
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.ArrayAdapter
import androidx.activity.result.contract.ActivityResultContracts
import androidx.fragment.app.Fragment
import androidx.lifecycle.Lifecycle
import androidx.lifecycle.lifecycleScope
import androidx.lifecycle.repeatOnLifecycle
import com.google.android.material.chip.Chip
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

        binding.actvProfile.setOnItemClickListener { _, _, position, _ ->
            profiles.getOrNull(position)?.let { profile ->
                selected = profile
                store.selectProfile(profile)
                renderProfileDetail(profile)
            }
        }

        binding.btnToggle.setOnClickListener {
            clearError()
            when (BypassVpnService.state.value) {
                is TunnelState.Connected, is TunnelState.Connecting -> BypassVpnService.stop(requireContext())
                else -> {
                    val settings = settingsStore.load()
                    if (settings.enableAwg && selected == null) {
                        showError(getString(R.string.hint_no_profiles))
                        return@setOnClickListener
                    }
                    (activity as? MainActivity)?.requestPermissionsAndStart(selected)
                }
            }
        }

        binding.btnProbe.setOnClickListener {
            runProbe()
        }

        viewLifecycleOwner.lifecycleScope.launch {
            viewLifecycleOwner.repeatOnLifecycle(Lifecycle.State.STARTED) {
                BypassVpnService.state.collect { renderState(it) }
            }
        }
    }

    private fun runProbe() {
        binding.btnProbe.isEnabled = false
        binding.tvProbeSummary.visibility = View.VISIBLE
        binding.tvProbeSummary.text = "Проверка…"
        viewLifecycleOwner.lifecycleScope.launch {
            val resultText = withContext(Dispatchers.IO) {
                runCatching {
                    val socks = if (Core.isDPIRunning()) Core.dpiListenAddr() else ""
                    val arr = JSONArray(Core.probeServicesJSON(socks, 4500, null))
                    buildString {
                        for (i in 0 until arr.length()) {
                            val obj = arr.getJSONObject(i)
                            val mark = if (obj.optBoolean("ok")) "OK" else "FAIL"
                            val id = obj.optString("id")
                            val lat = obj.optLong("latency_ms")
                            val code = obj.optInt("status_code")
                            appendLine("$mark  ${id.padEnd(14)} ${code}  ${lat}ms")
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
            binding.actvProfile.setAdapter(
                ArrayAdapter(requireContext(), android.R.layout.simple_dropdown_item_1line, loaded.map { it.name })
            )
            binding.actvProfile.setText(selected?.name.orEmpty(), false)
            binding.profileInputLayout.isEnabled = loaded.isNotEmpty()
            renderState(BypassVpnService.state.value)
        }
    }

    private fun renderState(state: TunnelState) {
        val ctx = context ?: return
        binding.chipActiveServices.removeAllViews()

        when (state) {
            TunnelState.Idle -> {
                binding.tvStatus.text = getString(R.string.status_idle)
                binding.tvStatus.setTextColor(ctx.getColor(R.color.text_primary))
                binding.btnToggle.text = getString(R.string.action_connect)
                binding.btnToggle.isEnabled = true
                renderProfileDetail(selected)
            }

            is TunnelState.Connecting -> {
                binding.tvStatus.text = getString(R.string.status_connecting)
                binding.tvStatus.setTextColor(ctx.getColor(R.color.accent_primary))
                binding.tvDetail.text = state.label
                binding.btnToggle.text = getString(R.string.action_disconnect)
                binding.btnToggle.isEnabled = true
            }

            is TunnelState.Connected -> {
                binding.tvStatus.text = getString(R.string.status_connected)
                binding.tvStatus.setTextColor(ctx.getColor(R.color.status_active))
                binding.tvDetail.text = buildString {
                    append(state.label)
                    if (state.endpoint.isNotBlank()) append(" • ${state.endpoint}")
                }
                if (state.awgActive) addChip("AWG")
                if (state.dohActive) addChip("DoH")
                if (state.tgwsLink.isNotBlank()) addChip("TG-WS")
                if (state.dpiPreset.isNotBlank()) addChip("DPI: ${state.dpiPreset}")
                binding.btnToggle.text = getString(R.string.action_disconnect)
                binding.btnToggle.isEnabled = true
                clearError()
            }

            is TunnelState.Error -> {
                binding.tvStatus.text = getString(R.string.status_idle)
                binding.tvStatus.setTextColor(ctx.getColor(R.color.text_primary))
                binding.btnToggle.text = getString(R.string.action_connect)
                binding.btnToggle.isEnabled = true
                showError(state.message)
            }
        }
    }

    private fun addChip(label: String) {
        val chip = Chip(requireContext()).apply {
            text = label
            isClickable = false
            isCheckable = false
        }
        binding.chipActiveServices.addView(chip)
    }

    private fun renderProfileDetail(profile: AwgProfile?) {
        binding.tvDetail.text = if (profile == null) {
            getString(R.string.hint_no_profiles)
        } else {
            "${profile.endpoint} • ${profile.address.joinToString(", ")}"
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
