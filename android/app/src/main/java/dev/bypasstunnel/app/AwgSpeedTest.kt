package dev.bypasstunnel.app

import android.content.Context
import androidx.appcompat.app.AlertDialog
import androidx.lifecycle.LifecycleCoroutineScope
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import core.Core
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.ensureActive
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.util.Locale

/** Замеряет профили по очереди через отдельный временный туннель. */
fun showAwgSpeedTest(context: Context, scope: LifecycleCoroutineScope) {
    if (Core.isRunning()) {
        MaterialAlertDialogBuilder(context)
            .setMessage("Выключи туннель: тест поднимает свой и мешал бы текущему.")
            .setPositiveButton("Ок", null)
            .show()
        return
    }
    val store = ProfileStore(context)
    val profiles = store.listAll()
    MaterialAlertDialogBuilder(context)
        .setTitle("Тест скорости AWG")
        .setMessage("Профилей: ${profiles.size}. Каждый скачивает до 3 МБ, всего до ${profiles.size * 3} МБ трафика.")
        .setPositiveButton("Начать") { _, _ -> runSpeedTest(context, scope, store, profiles) }
        .setNegativeButton("Отмена", null)
        .show()
}

private fun runSpeedTest(
    context: Context,
    scope: LifecycleCoroutineScope,
    store: ProfileStore,
    profiles: List<AwgProfile>,
) {
    val dialog: AlertDialog = MaterialAlertDialogBuilder(context)
        .setTitle("Тест скорости AWG")
        .setMessage("Запуск…")
        .setPositiveButton("Выбрать лучший", null)
        .setNegativeButton("Закрыть", null)
        .show()
    val pick = dialog.getButton(AlertDialog.BUTTON_POSITIVE)
    pick.isEnabled = false

    val job = scope.launch {
        val results = mutableListOf<Pair<AwgProfile, Double?>>()
        fun render(current: String?) {
            val lines = results.sortedByDescending { it.second ?: -1.0 }.map { (p, speed) ->
                val value = speed?.let { String.format(Locale.US, "%.1f Мбит/с", it) } ?: "не работает"
                "${p.displayName()} — $value"
            }
            val progress = current?.let { "Проверяю $it (${results.size + 1}/${profiles.size})\n\n" }.orEmpty()
            dialog.setMessage(progress + lines.joinToString("\n"))
        }
        for (profile in profiles) {
            ensureActive()
            render(profile.displayName())
            val speed = withContext(Dispatchers.IO) {
                runCatching {
                    val info = JSONObject(Core.parseAwgConfigJSON(profile.name, store.readRawConfig(profile)))
                    val endpoint = Core.resolveEndpoint(info.getString("endpoint"))
                    Core.speedTestAWG(profile.name, store.readRawConfig(profile), endpoint, null)
                }.getOrNull()
            }
            results += profile to speed
        }
        render(null)
        val best = results.filter { it.second != null }.maxByOrNull { it.second!! }?.first
        if (best != null) {
            pick.isEnabled = true
            pick.setOnClickListener {
                store.selectProfile(best)
                // Иначе автовыбор по пингу заменит этот профиль при включении.
                val settings = SettingsStore(context)
                settings.save(settings.load().copy(awgAutoSelect = false))
                dialog.dismiss()
            }
        }
    }
    dialog.setOnDismissListener { job.cancel() }
}
