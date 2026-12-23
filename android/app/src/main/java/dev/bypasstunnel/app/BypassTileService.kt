package dev.bypasstunnel.app

import android.app.PendingIntent
import android.content.Intent
import android.net.VpnService
import android.os.Build
import android.service.quicksettings.Tile
import android.service.quicksettings.TileService
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch

class BypassTileService : TileService() {
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)

    override fun onStartListening() {
        super.onStartListening()
        syncTile(BypassVpnService.state.value)
        scope.launch {
            BypassVpnService.state.collect { syncTile(it) }
        }
    }

    override fun onStopListening() {
        scope.cancel()
        super.onStopListening()
    }

    override fun onClick() {
        super.onClick()
        when (BypassVpnService.state.value) {
            is TunnelState.Connected, is TunnelState.Connecting -> {
                BypassVpnService.stop(this)
            }

            else -> {
                val settings = SettingsStore(this).load()
                val profile = ProfileStore(this).selectedProfile()
                val needsPermission = VpnService.prepare(this) != null
                if (needsPermission || (settings.enableAwg && profile == null)) {
                    openApp()
                    return
                }
                BypassVpnService.start(this, profile)
            }
        }
    }

    private fun openApp() {
        val intent = Intent(this, MainActivity::class.java).apply {
            addFlags(Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            val pi = PendingIntent.getActivity(
                this,
                0,
                intent,
                PendingIntent.FLAG_IMMUTABLE or PendingIntent.FLAG_UPDATE_CURRENT,
            )
            startActivityAndCollapse(pi)
        } else {
            @Suppress("DEPRECATION")
            startActivityAndCollapse(intent)
        }
    }

    private fun syncTile(state: TunnelState) {
        val tile = qsTile ?: return
        when (state) {
            is TunnelState.Connected -> {
                tile.state = Tile.STATE_ACTIVE
                tile.label = getString(R.string.app_name)
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    tile.subtitle = state.label
                }
            }

            is TunnelState.Connecting -> {
                tile.state = Tile.STATE_ACTIVE
                tile.label = getString(R.string.status_connecting)
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    tile.subtitle = state.label
                }
            }

            else -> {
                tile.state = Tile.STATE_INACTIVE
                tile.label = getString(R.string.app_name)
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    tile.subtitle = getString(R.string.status_idle)
                }
            }
        }
        tile.updateTile()
    }
}
