package dev.bypasstunnel.app

import android.os.Bundle
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AppCompatActivity
import core.Core
import dev.bypasstunnel.app.databinding.ActivityFlowLogBinding
import org.json.JSONArray
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

class FlowLogActivity : AppCompatActivity() {
    private lateinit var binding: ActivityFlowLogBinding
    private var currentLogText: String = ""

    private val exportLauncher = registerForActivityResult(
        ActivityResultContracts.CreateDocument("text/plain")
    ) { uri ->
        if (uri == null) return@registerForActivityResult
        runCatching {
            contentResolver.openOutputStream(uri)?.use { out ->
                out.write(currentLogText.toByteArray(Charsets.UTF_8))
            } ?: error("Не удалось открыть файл для записи")
        }.onSuccess {
            Toast.makeText(this, "Лог сохранён в .txt", Toast.LENGTH_SHORT).show()
        }.onFailure { err ->
            Toast.makeText(this, "Ошибка экспорта: ${err.message}", Toast.LENGTH_SHORT).show()
        }
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        binding = ActivityFlowLogBinding.inflate(layoutInflater)
        setContentView(binding.root)

        binding.btnBack.setOnClickListener { finish() }
        binding.btnClose.setOnClickListener { finish() }
        binding.btnRefresh.setOnClickListener { render() }

        binding.btnCopy.setOnClickListener {
            if (currentLogText.isBlank()) {
                Toast.makeText(this, "Лог пуст", Toast.LENGTH_SHORT).show()
            } else {
                SharedUiHelpers.copyToClipboard(this, "bypass-tunnel-log", currentLogText, "Лог скопирован")
            }
        }

        binding.btnExport.setOnClickListener {
            if (currentLogText.isBlank()) {
                Toast.makeText(this, "Лог пуст", Toast.LENGTH_SHORT).show()
            } else {
                val stamp = SimpleDateFormat("yyyyMMdd-HHmm", Locale.US).format(Date())
                exportLauncher.launch("bypass-tunnel-log-$stamp.txt")
            }
        }

        binding.btnClear.setOnClickListener {
            runCatching { Core.clearFlowLog() }
            render()
            Toast.makeText(this, "Лог очищен", Toast.LENGTH_SHORT).show()
        }

        render()
    }

    override fun onResume() {
        super.onResume()
        runCatching { Core.setFlowLogEnabled(true) }
        render()
    }

    override fun onPause() {
        runCatching { Core.setFlowLogEnabled(false) }
        super.onPause()
    }

    private fun render() {
        val raw = runCatching { Core.getFlowLogJSON() }.getOrDefault("[]")
        val arr = runCatching { JSONArray(raw) }.getOrNull()
        if (arr == null || arr.length() == 0) {
            currentLogText = ""
            binding.tvLog.text = "Запись лога идёт, пока открыт этот экран (для экономии батареи). Открой любое приложение или нажми «Обновить»."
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
        currentLogText = sb.toString().trimEnd()
        binding.tvLog.text = currentLogText
    }
}
