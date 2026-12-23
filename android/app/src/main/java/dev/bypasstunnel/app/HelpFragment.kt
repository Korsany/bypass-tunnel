package dev.bypasstunnel.app

import android.os.Bundle
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import androidx.fragment.app.Fragment
import core.Core
import dev.bypasstunnel.app.databinding.FragmentHelpBinding

class HelpFragment : Fragment() {
    private var _binding: FragmentHelpBinding? = null
    private val binding get() = _binding!!

    override fun onCreateView(inflater: LayoutInflater, container: ViewGroup?, savedInstanceState: Bundle?): View {
        _binding = FragmentHelpBinding.inflate(inflater, container, false)
        return binding.root
    }

    override fun onResume() {
        super.onResume()
        _binding?.tvEngineInfo?.text = buildString {
            appendLine("engine: Go + amneziawg-go/v3 + ciadpi v17.3 (CGo)")
            appendLine("mode:   ${Core.currentMode()}")
            appendLine("awg:    ${if (Core.isRunning()) "up (${Core.currentProfile()})" else "down"}")
            appendLine("doh:    ${if (Core.isDoHRunning()) "up" else "down"}")
            appendLine("tgws:   ${if (Core.isTGWSRunning()) "up" else "down"}")
            appendLine("dpi:    ${if (Core.isDPIRunning()) "up (${Core.dpiActivePreset()})" else "down"}")
        }.trim()
    }

    override fun onDestroyView() {
        super.onDestroyView()
        _binding = null
    }
}
