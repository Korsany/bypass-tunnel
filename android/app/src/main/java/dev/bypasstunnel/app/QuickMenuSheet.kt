package dev.bypasstunnel.app

import android.view.Gravity
import android.view.View
import android.view.ViewGroup
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import androidx.fragment.app.FragmentActivity
import androidx.lifecycle.lifecycleScope
import com.google.android.material.bottomsheet.BottomSheetDialog

object QuickMenuSheet {
    fun show(
        activity: FragmentActivity,
        onOpenTools: (() -> Unit)? = null,
    ) {
        val ctx = activity
        val dialog = BottomSheetDialog(ctx)
        val density = ctx.resources.displayMetrics.density
        val dp = { v: Int -> (v * density).toInt() }

        val root = LinearLayout(ctx).apply {
            orientation = LinearLayout.VERTICAL
            background = ctx.getDrawable(R.drawable.bg_glass_sheet)
            setPadding(dp(20), dp(14), dp(20), dp(26))
        }

        // Drag handle
        val handle = View(ctx).apply {
            background = ctx.getDrawable(R.drawable.bg_glass_pill)
            alpha = 0.45f
            layoutParams = LinearLayout.LayoutParams(dp(40), dp(4)).apply {
                gravity = Gravity.CENTER_HORIZONTAL
                bottomMargin = dp(16)
            }
        }
        root.addView(handle)

        val title = TextView(ctx).apply {
            text = "Быстрое меню"
            textSize = 18f
            setTypeface(typeface, android.graphics.Typeface.BOLD)
            setTextColor(ctx.getColor(R.color.text_primary))
            layoutParams = LinearLayout.LayoutParams(
                ViewGroup.LayoutParams.MATCH_PARENT,
                ViewGroup.LayoutParams.WRAP_CONTENT,
            ).apply { bottomMargin = dp(12) }
        }
        root.addView(title)

        fun addItem(label: String, subtitle: String, subtle: Boolean = false, onClick: () -> Unit) {
            val row = LinearLayout(ctx).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
                background = ctx.getDrawable(R.drawable.bg_glass_card)
                if (subtle) alpha = 0.82f
                isClickable = true
                isFocusable = true
                setPadding(dp(16), dp(12), dp(14), dp(12))
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                ).apply { bottomMargin = dp(8) }
                setOnClickListener {
                    dialog.dismiss()
                    onClick()
                }
            }
            val textCol = LinearLayout(ctx).apply {
                orientation = LinearLayout.VERTICAL
                layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
            }
            textCol.addView(TextView(ctx).apply {
                text = label
                textSize = 14f
                setTypeface(typeface, android.graphics.Typeface.BOLD)
                setTextColor(
                    ctx.getColor(if (subtle) R.color.text_secondary else R.color.text_primary)
                )
            })
            textCol.addView(TextView(ctx).apply {
                text = subtitle
                textSize = 12f
                setTextColor(ctx.getColor(R.color.text_secondary))
            })
            row.addView(textCol)
            row.addView(ImageView(ctx).apply {
                setImageResource(R.drawable.ic_chevron_right)
                layoutParams = LinearLayout.LayoutParams(dp(20), dp(20))
            })
            root.addView(row)
        }

        addItem(
            "Экспорт / импорт настроек",
            "Перенос всех параметров и профилей (.zip)",
        ) {
            if (onOpenTools != null) onOpenTools()
            else (activity as? MainActivity)?.openTab(R.id.nav_tools)
        }
        addItem(
            "Генератор WARP / AWG",
            "Личные ключи Cloudflare WARP",
        ) {
            WarpGenDialog.show(ctx, activity.lifecycleScope, ProfileStore(ctx)) {}
        }
        addItem(
            "Виджеты на рабочий стол",
            "Мини 1×1, кнопка 2×1 и статус 3×1",
        ) {
            SharedUiHelpers.showWidgetsDialog(ctx)
        }
        addItem(
            "Справка (FAQ)",
            "Гайд по CF Worker, модулям и спискам",
        ) {
            ctx.startActivity(android.content.Intent(ctx, FaqActivity::class.java))
        }
        addItem(
            "Написать отзыв",
            "Сообщить об ошибке или идее",
        ) {
            FeedbackDialog.show(activity, activity.lifecycleScope)
        }
        addItem(
            "Поддержать проект",
            "DonationAlerts · на развитие и фиксы",
        ) {
            SharedUiHelpers.openUrl(ctx, SharedUiHelpers.DONATE_URL)
        }
        addItem(
            "О приложении",
            "v${UpdateChecker.currentVersion(ctx)} • Fruit Ninja • Google ИИ",
        ) {
            ctx.startActivity(android.content.Intent(ctx, AboutActivity::class.java))
        }

        // Flow log deliberately placed at the very bottom for developer diagnostics.
        addItem(
            "Лог маршрутизации",
            "Диагностика, копирование и экспорт .txt",
            subtle = true,
        ) {
            ctx.startActivity(android.content.Intent(ctx, FlowLogActivity::class.java))
        }

        dialog.setContentView(root)
        // Let the glass sheet background show cleanly without opaque Material frame.
        (root.parent as? View)?.setBackgroundColor(android.graphics.Color.TRANSPARENT)
        dialog.show()
    }
}
