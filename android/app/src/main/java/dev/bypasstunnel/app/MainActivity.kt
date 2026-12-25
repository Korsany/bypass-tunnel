package dev.bypasstunnel.app

import android.Manifest
import android.content.Intent
import android.content.pm.PackageManager
import android.net.VpnService
import android.os.Build
import android.os.Bundle
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import androidx.core.content.ContextCompat
import androidx.fragment.app.Fragment
import androidx.lifecycle.lifecycleScope
import dev.bypasstunnel.app.databinding.ActivityMainBinding
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch

class MainActivity : AppCompatActivity() {
    private lateinit var binding: ActivityMainBinding
    private var pendingProfile: AwgProfile? = null
    private var hasPendingStart = false

    private val vpnPermissionLauncher = registerForActivityResult(ActivityResultContracts.StartActivityForResult()) { res ->
        val shouldStart = hasPendingStart
        val profile = pendingProfile
        hasPendingStart = false
        pendingProfile = null
        if (res.resultCode == RESULT_OK && shouldStart) {
            BypassVpnService.start(this, profile)
        }
    }

    private val notifPermissionLauncher = registerForActivityResult(ActivityResultContracts.RequestPermission()) { _ ->
        if (hasPendingStart) {
            launchVpn(pendingProfile)
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        binding = ActivityMainBinding.inflate(layoutInflater)
        setContentView(binding.root)

        if (savedInstanceState == null) {
            switchTab(HomeFragment())
            lifecycleScope.launch(kotlinx.coroutines.Dispatchers.IO) {
                UpdateChecker.cleanupStaleCache(applicationContext)
            }
            UpdateChecker.checkAuto(this, lifecycleScope) { hasUpdate ->
                (supportFragmentManager.findFragmentById(R.id.fragmentContainer) as? HomeFragment)?.refreshUpdateBanner()
                if (!hasUpdate) {
                    FeedbackDialog.maybePrompt(this, lifecycleScope)
                }
            }
        }

        binding.bottomNav.setOnItemSelectedListener { item ->
            when (item.itemId) {
                R.id.nav_home -> switchTab(HomeFragment())
                R.id.nav_auto -> switchTab(ModulesFragment())
                R.id.nav_tools -> switchTab(ToolsFragment())
                else -> return@setOnItemSelectedListener false
            }
            true
        }
    }

    fun requestPermissionsAndStart(profile: AwgProfile?) {
        pendingProfile = profile
        hasPendingStart = true
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.TIRAMISU &&
            ContextCompat.checkSelfPermission(this, Manifest.permission.POST_NOTIFICATIONS) != PackageManager.PERMISSION_GRANTED
        ) {
            notifPermissionLauncher.launch(Manifest.permission.POST_NOTIFICATIONS)
            return
        }
        launchVpn(profile)
    }

    private fun launchVpn(profile: AwgProfile?) {
        val prepareIntent: Intent? = VpnService.prepare(this)
        if (prepareIntent != null) {
            vpnPermissionLauncher.launch(prepareIntent)
        } else {
            hasPendingStart = false
            pendingProfile = null
            BypassVpnService.start(this, profile)
        }
    }

    fun openTab(itemId: Int) {
        binding.bottomNav.selectedItemId = itemId
    }

    private fun switchTab(fragment: Fragment) {
        supportFragmentManager.beginTransaction()
            .replace(R.id.fragmentContainer, fragment)
            .commit()
    }
}
