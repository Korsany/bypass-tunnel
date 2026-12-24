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
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.fragment.app.Fragment
import androidx.lifecycle.lifecycleScope
import core.Core
import dev.bypasstunnel.app.databinding.FragmentHelpBinding
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

class HelpFragment : Fragment() {
    private var _binding: FragmentHelpBinding? = null
    private val binding get() = _binding!!

    private val saveZipLauncher = registerForActivityResult(
        ActivityResultContracts.CreateDocument("application/zip")
    ) { uri ->
        if (uri == null) return@registerForActivityResult
        viewLifecycleOwner.lifecycleScope.launch {
            runCatching {
                withContext(Dispatchers.IO) {
                    requireContext().assets.open(BASE_AWG_ASSET).use { input ->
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
                withContext(Dispatchers.IO) {
                    BackupManager.exportToUri(requireContext(), uri)
                }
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
                withContext(Dispatchers.IO) {
                    BackupManager.importFromUri(requireContext(), uri)
                }
            }.onSuccess { s ->
                Toast.makeText(
                    requireContext(),
                    "Импортировано: параметров ${s.prefKeys}, профилей ${s.profileFiles}. Переподключи туннель при необходимости.",
                    Toast.LENGTH_LONG,
                ).show()
            }.onFailure { err ->
                Toast.makeText(requireContext(), "Ошибка импорта: ${err.message}", Toast.LENGTH_LONG).show()
            }
        }
    }

    override fun onCreateView(inflater: LayoutInflater, container: ViewGroup?, savedInstanceState: Bundle?): View {
        _binding = FragmentHelpBinding.inflate(inflater, container, false)
        return binding.root
    }

    override fun onViewCreated(view: View, savedInstanceState: Bundle?) {
        val profileStore = ProfileStore(requireContext())

        binding.btnImportBaseAwg.setOnClickListener {
            viewLifecycleOwner.lifecycleScope.launch {
                runCatching {
                    withContext(Dispatchers.IO) {
                        profileStore.importFromAsset(requireContext(), BASE_AWG_ASSET)
                    }
                }.onSuccess { loaded ->
                    Toast.makeText(requireContext(), "Добавлено профилей: ${loaded.size}", Toast.LENGTH_SHORT).show()
                }.onFailure { err ->
                    Toast.makeText(requireContext(), "Ошибка импорта: ${err.message}", Toast.LENGTH_SHORT).show()
                }
            }
        }

        binding.btnSaveBaseAwg.setOnClickListener {
            saveZipLauncher.launch(BASE_AWG_ASSET)
        }

        binding.btnOpenWarpGenHelp.setOnClickListener {
            WarpGenDialog.show(requireContext(), viewLifecycleOwner.lifecycleScope, profileStore) { }
        }

        binding.btnCopyWorkerCode.setOnClickListener {
            val cm = requireContext().getSystemService(Context.CLIPBOARD_SERVICE) as ClipboardManager
            cm.setPrimaryClip(ClipData.newPlainText("cf-worker.js", FLOWSEAL_WORKER_JS))
            Toast.makeText(requireContext(), "Код Cloudflare Worker скопирован", Toast.LENGTH_SHORT).show()
        }

        binding.btnOpenFlowsealGuide.setOnClickListener {
            runCatching {
                startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(FLOWSEAL_GUIDE_URL)))
            }.onFailure {
                Toast.makeText(requireContext(), "Не удалось открыть браузер", Toast.LENGTH_SHORT).show()
            }
        }

        binding.btnDownloadTiktokMod.setOnClickListener {
            com.google.android.material.dialog.MaterialAlertDialogBuilder(requireContext())
                .setTitle("Внешний файл (TikTok Mod)")
                .setMessage(
                    "Вы переходите к скачиванию стороннего APK.\n\n" +
                        "Разработчик Bypass Tunnel никак не связан с этим модом, не проверяет его содержимое " +
                        "и не несёт ответственности за любые происшествия, блокировки или ущерб."
                )
                .setNegativeButton("Отмена", null)
                .setPositiveButton("Перейти") { _, _ ->
                    startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(TIKTOK_MOD_URL)))
                }
                .show()
        }

        binding.btnOpenGoogleAi.setOnClickListener {
            startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(GOOGLE_AI_MODE_URL)))
        }

        binding.btnOpenSiteListsHelp.setOnClickListener {
            startActivity(SiteListsActivity.createIntent(requireContext(), SiteListsActivity.MODE_FILTER))
        }

        binding.btnExportAll.setOnClickListener {
            exportBackupLauncher.launch("bypass-tunnel-backup.zip")
        }

        binding.btnImportAll.setOnClickListener {
            importBackupLauncher.launch(arrayOf("application/zip", "*/*"))
        }

        binding.tvAppVersionInfo.text =
            "Версия v${UpdateChecker.currentVersion(requireContext())}. Проверка релизов на GitHub, отзывы уходят анонимно."

        binding.btnCheckUpdate.setOnClickListener {
            UpdateChecker.check(requireActivity(), viewLifecycleOwner.lifecycleScope, silent = false)
        }

        binding.btnSendFeedback.setOnClickListener {
            showFeedbackDialog()
        }

        binding.btnFlowLog.setOnClickListener {
            showFlowLogDialog()
        }

        binding.btnOpenGame.setOnClickListener {
            startActivity(Intent(requireContext(), GameActivity::class.java))
        }
    }

    private fun showFeedbackDialog() {
        val ctx = requireContext()
        val d = resources.displayMetrics.density
        val pad = (18 * d).toInt()
        val root = android.widget.LinearLayout(ctx).apply {
            orientation = android.widget.LinearLayout.VERTICAL
            setPadding(pad, pad / 2, pad, 0)
        }

        val kindGroup = com.google.android.material.chip.ChipGroup(ctx).apply {
            isSingleSelection = true
            isSelectionRequired = true
        }
        val kinds = listOf("review" to "Отзыв", "bug" to "Баг", "idea" to "Идея")
        val chipIds = mutableMapOf<Int, String>()
        for ((key, label) in kinds) {
            val chip = com.google.android.material.chip.Chip(ctx).apply {
                id = View.generateViewId()
                text = label
                isCheckable = true
                isChecked = key == "review"
            }
            chipIds[chip.id] = key
            kindGroup.addView(chip)
        }
        root.addView(kindGroup)

        val ratingGroup = com.google.android.material.chip.ChipGroup(ctx).apply {
            isSingleSelection = true
        }
        val ratingIds = mutableMapOf<Int, Int>()
        for (r in 1..5) {
            val chip = com.google.android.material.chip.Chip(ctx).apply {
                id = View.generateViewId()
                text = "$r★"
                isCheckable = true
                isChecked = r == 5
            }
            ratingIds[chip.id] = r
            ratingGroup.addView(chip)
        }
        root.addView(ratingGroup)

        val til = com.google.android.material.textfield.TextInputLayout(ctx).apply {
            hint = "Напиши отзыв, баг или идею…"
            boxBackgroundMode = com.google.android.material.textfield.TextInputLayout.BOX_BACKGROUND_OUTLINE
        }
        val input = com.google.android.material.textfield.TextInputEditText(til.context).apply {
            minLines = 3
            maxLines = 6
            setTextColor(ctx.getColor(R.color.text_primary))
        }
        til.addView(input)
        root.addView(til)

        val note = android.widget.TextView(ctx).apply {
            text = "Анонимно: отправляются только текст, оценка и версия приложения."
            textSize = 11f
            setTextColor(ctx.getColor(R.color.text_secondary))
            setPadding(0, (8 * d).toInt(), 0, 0)
        }
        root.addView(note)

        val dialog = com.google.android.material.dialog.MaterialAlertDialogBuilder(ctx)
            .setTitle("Отправить отзыв")
            .setView(root)
            .setNegativeButton("Отмена", null)
            .setPositiveButton("Отправить", null)
            .create()

        dialog.show()
        dialog.getButton(android.content.DialogInterface.BUTTON_POSITIVE)?.setOnClickListener { btn ->
            val msg = input.text?.toString()?.trim().orEmpty()
            if (msg.length < 3) {
                til.error = "Минимум 3 символа"
                return@setOnClickListener
            }
            til.error = null
            btn.isEnabled = false
            val kind = chipIds[kindGroup.checkedChipId] ?: "review"
            val rating = ratingIds[ratingGroup.checkedChipId] ?: 0
            viewLifecycleOwner.lifecycleScope.launch {
                val res = withContext(Dispatchers.IO) {
                    TelemetryClient.sendFeedback(ctx, kind, rating, msg)
                }
                if (_binding == null) return@launch
                res.onSuccess {
                    Toast.makeText(ctx, "Спасибо! Отзыв отправлен", Toast.LENGTH_SHORT).show()
                    dialog.dismiss()
                }.onFailure { err ->
                    btn.isEnabled = true
                    Toast.makeText(ctx, "Не отправилось: ${err.message}", Toast.LENGTH_LONG).show()
                }
            }
        }
    }

    private fun showFlowLogDialog() {
        val ctx = requireContext()
        val scroll = android.widget.ScrollView(ctx)
        val tv = android.widget.TextView(ctx).apply {
            typeface = android.graphics.Typeface.MONOSPACE
            textSize = 11f
            setTextColor(ctx.getColor(R.color.text_primary))
            val pad = (16 * resources.displayMetrics.density).toInt()
            setPadding(pad, pad / 2, pad, pad / 2)
            setTextIsSelectable(true)
        }
        scroll.addView(tv)

        fun render() {
            val raw = runCatching { Core.getFlowLogJSON() }.getOrDefault("[]")
            val arr = runCatching { org.json.JSONArray(raw) }.getOrNull()
            if (arr == null || arr.length() == 0) {
                tv.text = "Лог пуст. Включите туннель и откройте любое приложение."
                return
            }
            val sb = StringBuilder()
            for (i in 0 until arr.length()) {
                val obj = arr.optJSONObject(i) ?: continue
                val ts = obj.optString("ts")
                val proto = obj.optString("proto")
                val domain = obj.optString("domain")
                val dst = obj.optString("dst")
                val app = obj.optString("app")
                val route = obj.optString("route")
                val reason = obj.optString("reason")
                val target = domain.ifBlank { dst }
                sb.append(ts).append(" [").append(proto).append("] ").append(target)
                if (app.isNotBlank()) sb.append(" (").append(app).append(")")
                sb.append(" → ").append(route).append(" (").append(reason).append(")\n")
            }
            tv.text = sb.toString().trimEnd()
        }

        render()
        val dialog = com.google.android.material.dialog.MaterialAlertDialogBuilder(ctx)
            .setTitle("Лог маршрутизации")
            .setView(scroll)
            .setPositiveButton("Закрыть", null)
            .setNeutralButton("Обновить", null)
            .setNegativeButton("Очистить", null)
            .create()
        dialog.show()
        dialog.getButton(android.content.DialogInterface.BUTTON_NEUTRAL)?.setOnClickListener {
            render()
        }
        dialog.getButton(android.content.DialogInterface.BUTTON_NEGATIVE)?.setOnClickListener {
            runCatching { Core.clearFlowLog() }
            render()
        }
    }

    override fun onResume() {
        super.onResume()
        _binding?.tvEngineInfo?.text = buildString {
            appendLine("engine: Go + gVisor netstack + amneziawg-go/v3 + ciadpi v17.3")
            appendLine("mode:   ${Core.currentMode()}")
            appendLine("router: ${if (Core.isRouterRunning()) "up" else "down"}")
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

    companion object {
        private const val BASE_AWG_ASSET = "awg-configs-base.zip"
        private const val TIKTOK_MOD_URL = "https://dl.yze.ee/TikTok_You-5.3-48.2.4.apk"
        private const val GOOGLE_AI_MODE_URL = "https://www.google.com/search?udm=50"
        private const val FLOWSEAL_GUIDE_URL =
            "https://github.com/Flowseal/tg-ws-proxy/blob/main/docs/RU/CfWorker.md"

        private const val FLOWSEAL_WORKER_JS = """import { connect } from "cloudflare:sockets";

function toBytes(data) {
	if (data instanceof ArrayBuffer) return new Uint8Array(data);
	if (typeof data === "string") return new TextEncoder().encode(data);
	if (data && typeof data.arrayBuffer === "function") {
		return data.arrayBuffer().then((ab) => new Uint8Array(ab));
	}
	return new Uint8Array();
}

export default {
	async fetch(request) {
		if ((request.headers.get("Upgrade") || "").toLowerCase() !== "websocket") {
			return new Response("Expected websocket", { status: 426 });
		}
		const url = new URL(request.url);
		if (url.pathname !== "/apiws") {
			return new Response("Not found", { status: 404 });
		}
		const dst = url.searchParams.get("dst");
		const pair = new WebSocketPair();
		const client = pair[0];
		const server = pair[1];
		server.accept();

		const socket = connect({ hostname: dst, port: 443 });
		const tcpReader = socket.readable.getReader();
		const tcpWriter = socket.writable.getWriter();

		server.addEventListener("message", async (event) => {
			try {
				await tcpWriter.write(await toBytes(event.data));
			} catch {
				try { server.close(1011, "tcp write failed"); } catch {}
			}
		});

		server.addEventListener("close", async () => {
			try { await tcpWriter.close(); } catch {}
			try { socket.close(); } catch {}
		});

		(async () => {
			try {
				while (true) {
					const { value, done } = await tcpReader.read();
					if (done) break;
					if (value) server.send(value);
				}
			} catch {
			} finally {
				try { server.close(); } catch {}
				try { tcpReader.releaseLock(); } catch {}
				try { socket.close(); } catch {}
			}
		})();

		return new Response(null, { status: 101, webSocket: client });
	},
};
"""
    }
}
