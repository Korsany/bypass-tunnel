package dev.bypasstunnel.app

import android.content.Intent
import android.os.Bundle
import androidx.appcompat.app.AppCompatActivity
import core.Core
import dev.bypasstunnel.app.databinding.ActivityAboutBinding

class AboutActivity : AppCompatActivity() {
    private lateinit var binding: ActivityAboutBinding

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        binding = ActivityAboutBinding.inflate(layoutInflater)
        setContentView(binding.root)

        binding.btnBack.setOnClickListener { finish() }
        binding.tvAboutVersion.text = "Версия v${UpdateChecker.currentVersion(this)}"

        binding.cardDonate.setOnClickListener {
            SharedUiHelpers.openUrl(this, SharedUiHelpers.DONATE_URL)
        }
        binding.cardGoogleAi.setOnClickListener {
            SharedUiHelpers.openUrl(this, SharedUiHelpers.GOOGLE_AI_MODE_URL)
        }
        binding.cardGame.setOnClickListener {
            startActivity(Intent(this, GameActivity::class.java))
        }
        binding.cardPuzzle.setOnClickListener {
            startActivity(Intent(this, PuzzleActivity::class.java))
        }
    }

    override fun onResume() {
        super.onResume()
        val puzzleStore = TokenStore(this)
        binding.tvPuzzleStats.text = "Баллы: ${puzzleStore.tokens} · Уровень ${puzzleStore.level}"
        binding.tvEngineInfo.text = buildString {
            appendLine("engine: Go + gVisor netstack + amneziawg-go/v3 + ciadpi v17.3")
            appendLine("mode:   ${Core.currentMode()}")
            appendLine("router: ${if (Core.isRouterRunning()) "up" else "down"}")
            appendLine("awg:    ${if (Core.isRunning()) "up (${Core.currentProfile()})" else "down"}")
            appendLine("doh:    ${if (Core.isDoHRunning()) "up" else "down"}")
            appendLine("tgws:   ${if (Core.isTGWSRunning()) "up" else "down"}")
            appendLine("dpi:    ${if (Core.isDPIRunning()) "up (${Core.dpiActivePreset()})" else "down"}")
        }.trim()
    }
}
