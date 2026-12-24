package dev.bypasstunnel.app

import android.app.Activity
import android.content.Context
import android.content.DialogInterface
import android.view.View
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast
import com.google.android.material.chip.Chip
import com.google.android.material.chip.ChipGroup
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import com.google.android.material.textfield.TextInputEditText
import com.google.android.material.textfield.TextInputLayout
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext

object FeedbackDialog {
    private const val PREFS = "bypass_tunnel_telemetry"
    private const val KEY_FIRST_OPEN_MS = "fb_first_open_ms"
    private const val KEY_OPEN_COUNT = "fb_open_count"
    private const val KEY_SENT = "fb_sent"
    private const val KEY_DONT_ASK = "fb_dont_ask"
    private const val KEY_LAST_PROMPT_MS = "fb_last_prompt_ms"

    private const val MIN_OPENS = 3
    private const val MIN_AGE_MS = 24 * 60 * 60 * 1000L
    private const val SNOOZE_MS = 3 * 24 * 60 * 60 * 1000L

    /** Records an app launch and periodically asks the user to leave feedback. */
    fun maybePrompt(activity: Activity, scope: CoroutineScope) {
        val sp = activity.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val now = System.currentTimeMillis()
        val firstOpen = sp.getLong(KEY_FIRST_OPEN_MS, 0L).let {
            if (it == 0L) {
                sp.edit().putLong(KEY_FIRST_OPEN_MS, now).apply()
                now
            } else it
        }
        val opens = sp.getInt(KEY_OPEN_COUNT, 0) + 1
        sp.edit().putInt(KEY_OPEN_COUNT, opens).apply()

        if (sp.getBoolean(KEY_SENT, false) || sp.getBoolean(KEY_DONT_ASK, false)) return
        if (opens < MIN_OPENS || (now - firstOpen) < MIN_AGE_MS) return
        if (now - sp.getLong(KEY_LAST_PROMPT_MS, 0L) < SNOOZE_MS) return

        sp.edit().putLong(KEY_LAST_PROMPT_MS, now).apply()
        if (activity.isFinishing || activity.isDestroyed) return

        MaterialAlertDialogBuilder(activity)
            .setTitle("Нравится Bypass Tunnel?")
            .setMessage("Напиши короткий отзыв, идею или найденный баг — это помогает улучшать приложение.")
            .setPositiveButton("Написать") { _, _ ->
                show(activity, scope)
            }
            .setNeutralButton("Позже", null)
            .setNegativeButton("Не спрашивать") { _, _ ->
                sp.edit().putBoolean(KEY_DONT_ASK, true).apply()
            }
            .show()
    }

    fun show(activity: Activity, scope: CoroutineScope) {
        val d = activity.resources.displayMetrics.density
        val pad = (18 * d).toInt()
        val root = LinearLayout(activity).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(pad, pad / 2, pad, 0)
        }

        val kindGroup = ChipGroup(activity).apply {
            isSingleSelection = true
            isSelectionRequired = true
        }
        val kinds = listOf("review" to "Отзыв", "bug" to "Баг", "idea" to "Идея")
        val chipIds = mutableMapOf<Int, String>()
        for ((key, label) in kinds) {
            val chip = Chip(activity).apply {
                id = View.generateViewId()
                text = label
                isCheckable = true
                isChecked = key == "review"
            }
            chipIds[chip.id] = key
            kindGroup.addView(chip)
        }
        root.addView(kindGroup)

        val ratingGroup = ChipGroup(activity).apply {
            isSingleSelection = true
        }
        val ratingIds = mutableMapOf<Int, Int>()
        for (r in 1..5) {
            val chip = Chip(activity).apply {
                id = View.generateViewId()
                text = "$r★"
                isCheckable = true
                isChecked = r == 5
            }
            ratingIds[chip.id] = r
            ratingGroup.addView(chip)
        }
        root.addView(ratingGroup)

        val til = TextInputLayout(activity).apply {
            hint = "Напиши отзыв, баг или идею…"
            boxBackgroundMode = TextInputLayout.BOX_BACKGROUND_OUTLINE
        }
        val input = TextInputEditText(til.context).apply {
            minLines = 3
            maxLines = 6
            setTextColor(activity.getColor(R.color.text_primary))
        }
        til.addView(input)
        root.addView(til)

        val note = TextView(activity).apply {
            text = "Анонимно: отправляются только текст, оценка и версия приложения."
            textSize = 11f
            setTextColor(activity.getColor(R.color.text_secondary))
            setPadding(0, (8 * d).toInt(), 0, 0)
        }
        root.addView(note)

        val dialog = MaterialAlertDialogBuilder(activity)
            .setTitle("Отправить отзыв")
            .setView(root)
            .setNegativeButton("Отмена", null)
            .setPositiveButton("Отправить", null)
            .create()

        dialog.show()
        dialog.getButton(DialogInterface.BUTTON_POSITIVE)?.setOnClickListener { btn ->
            val msg = input.text?.toString()?.trim().orEmpty()
            if (msg.length < 3) {
                til.error = "Минимум 3 символа"
                return@setOnClickListener
            }
            til.error = null
            btn.isEnabled = false
            val kind = chipIds[kindGroup.checkedChipId] ?: "review"
            val rating = ratingIds[ratingGroup.checkedChipId] ?: 0
            scope.launch {
                val res = withContext(Dispatchers.IO) {
                    TelemetryClient.sendFeedback(activity, kind, rating, msg)
                }
                if (activity.isFinishing || activity.isDestroyed) return@launch
                res.onSuccess {
                    activity.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
                        .edit().putBoolean(KEY_SENT, true).apply()
                    Toast.makeText(activity, "Спасибо! Отзыв отправлен", Toast.LENGTH_SHORT).show()
                    dialog.dismiss()
                }.onFailure { err ->
                    btn.isEnabled = true
                    Toast.makeText(activity, "Не отправилось: ${err.message}", Toast.LENGTH_LONG).show()
                }
            }
        }
    }
}
