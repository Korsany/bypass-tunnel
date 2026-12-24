package dev.bypasstunnel.app

import android.content.Intent
import android.graphics.Typeface
import android.net.Uri
import android.os.Bundle
import android.view.ViewGroup
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast
import androidx.appcompat.app.AppCompatActivity
import com.google.android.material.button.MaterialButton
import dev.bypasstunnel.app.databinding.ActivityFaqBinding

class FaqActivity : AppCompatActivity() {
    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        val binding = ActivityFaqBinding.inflate(layoutInflater)
        setContentView(binding.root)

        binding.btnBack.setOnClickListener { finish() }

        val c = binding.faqContent
        val d = resources.displayMetrics.density
        val dp = { v: Int -> (v * d).toInt() }

        fun addCard(title: String, body: String, extra: (LinearLayout.() -> Unit)? = null) {
            val card = LinearLayout(this).apply {
                orientation = LinearLayout.VERTICAL
                background = getDrawable(R.drawable.bg_glass_card)
                setPadding(dp(16), dp(16), dp(16), dp(16))
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                ).apply { bottomMargin = dp(10) }
            }
            card.addView(TextView(this).apply {
                text = title
                textSize = 15f
                setTypeface(typeface, Typeface.BOLD)
                setTextColor(getColor(R.color.text_primary))
            })
            card.addView(TextView(this).apply {
                text = body
                textSize = 13f
                setLineSpacing(0f, 1.25f)
                setTextColor(getColor(R.color.text_secondary))
                setTextIsSelectable(true)
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                ).apply { topMargin = dp(6) }
            })
            extra?.invoke(card)
            c.addView(card)
        }

        // Put CF Worker prominently right at the top or keep numbered order from strings.xml —
        // let's put CF Worker first so it's immediately visible, then the rest clearly readable!
        addCard(
            getString(R.string.help_cf_title),
            getString(R.string.help_cf_body),
        ) {
            val row = LinearLayout(this@FaqActivity).apply {
                orientation = LinearLayout.HORIZONTAL
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                ).apply { topMargin = dp(14) }
            }
            row.addView(MaterialButton(this@FaqActivity).apply {
                text = "Копировать код"
                isAllCaps = false
                cornerRadius = dp(12)
                setTextColor(getColor(R.color.mono_ink))
                setBackgroundColor(getColor(R.color.mono_light))
                layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                    marginEnd = dp(5)
                }
                setOnClickListener {
                    SharedUiHelpers.copyToClipboard(
                        this@FaqActivity,
                        "cf-worker.js",
                        SharedUiHelpers.FLOWSEAL_WORKER_JS,
                        "Код Cloudflare Worker скопирован",
                    )
                }
            })
            row.addView(MaterialButton(
                this@FaqActivity,
                null,
                com.google.android.material.R.attr.materialButtonOutlinedStyle,
            ).apply {
                text = "Гайд Flowseal"
                isAllCaps = false
                cornerRadius = dp(12)
                setTextColor(getColor(R.color.text_primary))
                layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f).apply {
                    marginStart = dp(5)
                }
                setOnClickListener {
                    runCatching {
                        startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(SharedUiHelpers.FLOWSEAL_GUIDE_URL)))
                    }.onFailure {
                        Toast.makeText(this@FaqActivity, "Не удалось открыть браузер", Toast.LENGTH_SHORT).show()
                    }
                }
            })
            addView(row)
        }

        addCard(getString(R.string.help_awg_title), getString(R.string.help_awg_body))
        addCard(getString(R.string.help_tg_title), getString(R.string.help_tg_body))
        addCard(getString(R.string.help_dpi_title), getString(R.string.help_dpi_body))
        addCard(getString(R.string.help_doh_title), getString(R.string.help_doh_body))
        addCard(getString(R.string.help_lists_title), getString(R.string.help_lists_body))
        addCard(
            "7. ИИ-фикс (ChatGPT / Claude / Gemini)",
            "Умный DNS назначается строго доменам выбранных ИИ-сервисов — обычные сайты его не используют. " +
                "Сначала пробуется GeoHide plain (UDP 53), затем DoH-переборщик (GeoHide, Bezmezhau, Geodema, Malw, Comss). " +
                "Настроить список доменов и провайдера можно в «Модули» → «ИИ-фикс».",
        )
    }
}
