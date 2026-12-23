package dev.bypasstunnel.app

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.net.VpnService
import android.os.Build
import android.os.Bundle
import android.view.View
import android.widget.ArrayAdapter
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import androidx.lifecycle.lifecycleScope
import dev.bypasstunnel.app.databinding.ActivityMainBinding
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

class MainActivity : AppCompatActivity() {
    private lateinit var binding: ActivityMainBinding
    private lateinit var store: ProfileStore
    private var profiles: List<AwgProfile> = emptyList()
    private var selected: AwgProfile? = null
    private var pendingConnect: AwgProfile? = null

    private val importLauncher = registerForActivityResult(ActivityResultContracts.OpenDocument()) { uri ->
        if (uri == null) return@registerForActivityResult
        clearError()
        lifecycleScope.launch {
            runCatching {
                withContext(Dispatchers.IO) { store.importFromUri(this@MainActivity, uri) }
            }.onSuccess {
                reloadProfiles()
            }.onFailure { err ->
                showError("Ошибка импорта: ${err.message ?: err.javaClass.simpleName}")
            }
        }
    }

    private val vpnPermissionLauncher = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { res ->
        val profile = pendingConnect
        pendingConnect = null
        if (res.resultCode == RESULT_OK && profile != null) {
            BypassVpnService.start(this, profile)
        }
    }

    private val notifPermissionLauncher = registerForActivityResult(ActivityResultContracts.RequestPermission()) { _ ->
        pendingConnect?.let { launchVpn(it) }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        binding = ActivityMainBinding.inflate(layoutInflater)
        setContentView(binding.root)

        store = ProfileStore(this)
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
                is TunnelState.Connected, is TunnelState.Connecting -> BypassVpnService.stop(this)
                else -> {
                    val profile = selected
                    if (profile == null) {
                        showError(getString(R.string.hint_no_profiles))
                        return@setOnClickListener
                    }
                    requestPermissionsAndStart(profile)
                }
            }
        }

        lifecycleScope.launch {
            BypassVpnService.state.collect { renderState(it) }
        }
    }

    private fun reloadProfiles() {
        lifecycleScope.launch {
            val loaded = withContext(Dispatchers.IO) { store.listAll() }
            profiles = loaded
            selected = store.selectedProfile(loaded)

            val names = loaded.map { it.name }
            binding.actvProfile.setAdapter(
                ArrayAdapter(this@MainActivity, android.R.layout.simple_dropdown_item_1line, names)
            )
            binding.actvProfile.setText(selected?.name.orEmpty(), false)
            binding.profileInputLayout.isEnabled = loaded.isNotEmpty()
            renderState(BypassVpnService.state.value)
        }
    }

    private fun requestPermissionsAndStart(profile: AwgProfile) {
        pendingConnect = profile
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
            ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) {
            notifPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
            return
        }
        launchVpn(profile)
    }

    private fun launchVpn(profile: AwgProfile) {
        val prepareIntent: Intent? = VpnService.prepare(this)
        if (prepareIntent != null) {
            vpnPermissionLauncher.launch(prepareIntent)
        } else {
            pendingConnect = null
            BypassVpnService.start(this, profile)
        }
    }

    private fun renderState(state: TunnelState) {
        when (state) {
            TunnelState.Idle -> {
                binding.tvStatus.text = getString(R.string.status_idle)
                binding.tvStatus.setTextColor(getColor(R.color.text_primary))
                binding.btnToggle.text = getString(R.string.action_connect)
                binding.btnToggle.isEnabled = selected != null
                renderProfileDetail(selected)
            }

            is TunnelState.Connecting -> {
                binding.tvStatus.text = getString(R.string.status_connecting)
                binding.tvStatus.setTextColor(getColor(R.color.accent_primary))
                binding.tvDetail.text = state.profileName
                binding.btnToggle.text = getString(R.string.action_disconnect)
                binding.btnToggle.isEnabled = true
            }

            is TunnelState.Connected -> {
                binding.tvStatus.text = getString(R.string.status_connected)
                binding.tvStatus.setTextColor(getColor(R.color.status_active))
                binding.tvDetail.text = "${state.profileName} • ${state.endpoint}"
                binding.btnToggle.text = getString(R.string.action_disconnect)
                binding.btnToggle.isEnabled = true
                clearError()
            }

            is TunnelState.Error -> {
                binding.tvStatus.text = getString(R.string.status_idle)
                binding.tvStatus.setTextColor(getColor(R.color.text_primary))
                binding.btnToggle.text = getString(R.string.action_connect)
                binding.btnToggle.isEnabled = selected != null
                showError(state.message)
            }
        }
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
}
