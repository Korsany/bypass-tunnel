package dev.bypasstunnel.app

import android.content.Intent
import android.os.Bundle
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.fragment.app.Fragment
import androidx.lifecycle.lifecycleScope
import dev.bypasstunnel.app.databinding.FragmentToolsBinding
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

class ToolsFragment : Fragment() {
    private var _binding: FragmentToolsBinding? = null
    private val binding get() = _binding!!

    private val saveZipLauncher = registerForActivityResult(
        ActivityResultContracts.CreateDocument("application/zip")
    ) { uri ->
        if (uri == null) return@registerForActivityResult
        viewLifecycleOwner.lifecycleScope.launch {
            runCatching {
                withContext(Dispatchers.IO) {
                    requireContext().assets.open(SharedUiHelpers.BASE_AWG_ASSET).use { input ->
                        requireContext().contentResolver.openOutputStream(uri)?.use { output ->
                            input.copyTo(output)
                        } ?: error("Не удалось открыть файл для записи")
                    }
                }
            }.onSuccess {
                Toast.makeText(requireContext(), "Архив awg-configs-base.zip сохранён", Toast.LENGTH_SHORT).show()
            }.onFailure { err ->
                Toast.makeText(requireContext(), "Ошибка: ${err.message}", Toast.LENGTH_SHORT).show()
            }
        }
    }

    private val exportBackupLauncher = registerForActivityResult(
        ActivityResultContracts.CreateDocument("application/zip")
    ) { uri ->
        if (uri == null) return@registerForActivityResult
        viewLifecycleOwner.lifecycleScope.launch {
            runCatching {
                withContext(Dispatchers.IO) { BackupManager.exportToUri(requireContext(), uri) }
            }.onSuccess { s ->
                Toast.makeText(
                    requireContext(),
                    "Экспорт готов: параметров ${s.prefKeys}, профилей ${s.profileFiles}",
                    Toast.LENGTH_LONG,
                ).show()
            }.onFailure { err ->
                Toast.makeText(requireContext(), "Ошибка экспорта: ${err.message}", Toast.LENGTH_LONG).show()
            }
        }
    }

    private val importBackupLauncher = registerForActivityResult(
        ActivityResultContracts.OpenDocument()
    ) { uri ->
        if (uri == null) return@registerForActivityResult
        viewLifecycleOwner.lifecycleScope.launch {
            runCatching {
                withContext(Dispatchers.IO) { BackupManager.importFromUri(requireContext(), uri) }
            }.onSuccess { s ->
                Toast.makeText(
                    requireContext(),
                    "Импортировано: параметров ${s.prefKeys}, профилей ${s.profileFiles}",
                    Toast.LENGTH_LONG,
                ).show()
            }.onFailure { err ->
                Toast.makeText(requireContext(), "Ошибка импорта: ${err.message}", Toast.LENGTH_LONG).show()
            }
        }
    }

    override fun onCreateView(inflater: LayoutInflater, container: ViewGroup?, savedInstanceState: Bundle?): View {
        _binding = FragmentToolsBinding.inflate(inflater, container, false)
        return binding.root
    }

    override fun onViewCreated(view: View, savedInstanceState: Bundle?) {
        val profileStore = ProfileStore(requireContext())

        binding.btnMenu.setOnClickListener {
            QuickMenuSheet.show(requireActivity(), onOpenTools = {
                Toast.makeText(requireContext(), "Ты уже в «Инструментах»", Toast.LENGTH_SHORT).show()
            })
        }

        binding.btnTraffic.setOnClickListener {
            startActivity(Intent(requireContext(), TrafficActivity::class.java))
        }
        binding.btnSpeedTest.setOnClickListener {
            showAwgSpeedTest(requireContext(), viewLifecycleOwner.lifecycleScope)
        }

        binding.btnExportAll.setOnClickListener {
            exportBackupLauncher.launch("bypass-tunnel-backup.zip")
        }
        binding.btnImportAll.setOnClickListener {
            importBackupLauncher.launch(arrayOf("application/zip", "*/*"))
        }

        binding.btnOpenWarpGen.setOnClickListener {
            WarpGenDialog.show(requireContext(), viewLifecycleOwner.lifecycleScope, profileStore) {}
        }
        binding.btnSaveBaseAwg.setOnClickListener {
            saveZipLauncher.launch(SharedUiHelpers.BASE_AWG_ASSET)
        }

        binding.btnPinMiniWidget.setOnClickListener {
            BypassWidgets.requestPin(requireContext(), MiniWidgetProvider::class.java)
        }
        binding.btnPinToggleWidget.setOnClickListener {
            BypassWidgets.requestPin(requireContext(), ToggleWidgetProvider::class.java)
        }
        binding.btnPinStatusWidget.setOnClickListener {
            BypassWidgets.requestPin(requireContext(), StatusWidgetProvider::class.java)
        }
        binding.btnCustomizeWidgets.setOnClickListener {
            SharedUiHelpers.showWidgetsDialog(requireContext())
        }

        binding.tvAppVersionInfo.text =
            "Версия v${UpdateChecker.currentVersion(requireContext())}. Проверка релизов на GitHub, отзывы уходят анонимно."
        binding.btnCheckUpdate.setOnClickListener {
            UpdateChecker.check(requireActivity(), viewLifecycleOwner.lifecycleScope, silent = false)
        }
        binding.btnSendFeedback.setOnClickListener {
            FeedbackDialog.show(requireActivity(), viewLifecycleOwner.lifecycleScope)
        }

        binding.cardFaq.setOnClickListener {
            startActivity(Intent(requireContext(), FaqActivity::class.java))
        }

        binding.cardAbout.setOnClickListener {
            startActivity(Intent(requireContext(), AboutActivity::class.java))
        }

        binding.cardFlowLog.setOnClickListener {
            startActivity(Intent(requireContext(), FlowLogActivity::class.java))
        }
    }

    override fun onDestroyView() {
        super.onDestroyView()
        _binding = null
    }
}
