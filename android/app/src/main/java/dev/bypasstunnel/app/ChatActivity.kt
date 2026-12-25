package dev.bypasstunnel.app

import android.content.Intent
import android.os.Bundle
import android.text.InputType
import android.view.Gravity
import android.view.View
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.ImageButton
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import androidx.appcompat.app.AppCompatActivity
import androidx.lifecycle.lifecycleScope
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import com.google.android.material.textfield.TextInputEditText
import com.google.android.material.textfield.TextInputLayout
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

class ChatActivity : AppCompatActivity() {
    private val history = mutableListOf<ChatMessage>()
    private lateinit var store: TokenStore
    private lateinit var balancePill: LinearLayout
    private lateinit var balanceIcon: ImageView
    private lateinit var balanceCount: TextView
    private lateinit var costHint: TextView
    private lateinit var messages: LinearLayout
    private lateinit var scroll: ScrollView
    private lateinit var greeting: TextView
    private lateinit var input: EditText
    private lateinit var send: ImageButton

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        store = TokenStore(this)

        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(getColor(R.color.bg_surface))
        }

        val header = LinearLayout(this).apply {
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(16), dp(12), dp(16), dp(10))
        }
        header.addView(ImageButton(this).apply {
            setImageResource(R.drawable.ic_back)
            background = getDrawable(R.drawable.bg_glass_icon_btn)
            scaleType = ImageView.ScaleType.CENTER_INSIDE
            setPadding(dp(8), dp(8), dp(8), dp(8))
            contentDescription = "Назад"
            setOnClickListener { finish() }
        }, LinearLayout.LayoutParams(dp(40), dp(40)))

        header.addView(label("Чат с ИИ", 20f).apply {
            setTypeface(typeface, android.graphics.Typeface.BOLD)
            setPadding(dp(12), 0, 0, 0)
        }, LinearLayout.LayoutParams(0, -2, 1f))

        balancePill = LinearLayout(this).apply {
            gravity = Gravity.CENTER_VERTICAL
            background = rounded(R.color.bg_card, 20)
            setPadding(dp(12), dp(8), dp(13), dp(8))
            isClickable = true
            isFocusable = true
            setOnClickListener {
                if (store.loadCustomAi().isConfigured) {
                    showProviderDialog()
                } else {
                    startActivity(Intent(this@ChatActivity, PuzzleActivity::class.java))
                }
            }
        }
        balanceIcon = ImageView(this).apply {
            setImageResource(R.drawable.ic_token)
            contentDescription = null
        }
        balancePill.addView(balanceIcon, LinearLayout.LayoutParams(dp(16), dp(16)).apply { marginEnd = dp(6) })
        balanceCount = label("", 14f).apply {
            setTypeface(typeface, android.graphics.Typeface.BOLD)
        }
        balancePill.addView(balanceCount)
        header.addView(balancePill, LinearLayout.LayoutParams(-2, -2).apply { marginEnd = dp(8) })

        header.addView(ImageButton(this).apply {
            setImageResource(R.drawable.ic_pro)
            background = getDrawable(R.drawable.bg_glass_icon_btn)
            scaleType = ImageView.ScaleType.CENTER_INSIDE
            setPadding(dp(10), dp(10), dp(10), dp(10))
            setColorFilter(getColor(R.color.text_primary))
            contentDescription = "Свой провайдер"
            setOnClickListener { showProviderDialog() }
        }, LinearLayout.LayoutParams(dp(40), dp(40)))

        root.addView(header)

        messages = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(18), dp(8), dp(18), dp(8))
        }
        scroll = ScrollView(this).apply { addView(messages) }
        greeting = label("Чем помочь?", 24f).apply {
            gravity = Gravity.CENTER
            setTypeface(typeface, android.graphics.Typeface.BOLD)
            setTextColor(getColor(R.color.text_secondary))
        }
        val body = FrameLayout(this)
        body.addView(scroll, FrameLayout.LayoutParams(-1, -1))
        body.addView(greeting, FrameLayout.LayoutParams(-1, -1))
        root.addView(body, LinearLayout.LayoutParams(-1, 0, 1f))

        val composer = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            background = rounded(R.color.bg_card, 22)
            setPadding(dp(16), dp(10), dp(10), dp(10))
        }
        input = EditText(this).apply {
            hint = "Напиши сообщение"
            background = null
            textSize = 15f
            maxLines = 6
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE or
                InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
            setTextColor(getColor(R.color.text_primary))
            setHintTextColor(getColor(R.color.text_secondary))
        }
        composer.addView(input, LinearLayout.LayoutParams(-1, -2))
        val bottom = LinearLayout(this).apply {
            gravity = Gravity.CENTER_VERTICAL
            setPadding(0, dp(4), 0, 0)
        }
        costHint = label("1 сообщение = 1 токен", 12f, R.color.text_secondary).apply {
            setOnClickListener { showProviderDialog() }
        }
        bottom.addView(costHint, LinearLayout.LayoutParams(0, -2, 1f))
        send = ImageButton(this).apply {
            setImageResource(R.drawable.ic_send_up)
            background = rounded(R.color.mono_light, 22)
            scaleType = ImageView.ScaleType.CENTER_INSIDE
            setPadding(dp(10), dp(10), dp(10), dp(10))
            contentDescription = "Отправить"
            setOnClickListener { submit() }
        }
        bottom.addView(send, LinearLayout.LayoutParams(dp(44), dp(44)))
        composer.addView(bottom)
        root.addView(composer, LinearLayout.LayoutParams(-1, -2).apply { setMargins(dp(14), dp(4), dp(14), dp(12)) })

        setInsetContent(root)
    }

    override fun onResume() {
        super.onResume()
        refreshBalance()
    }

    private fun refreshBalance() {
        val custom = store.loadCustomAi()
        if (custom.isConfigured) {
            balanceIcon.visibility = View.GONE
            balanceCount.text = "API"
            costHint.text = "Свой провайдер · без токенов"
        } else {
            balanceIcon.visibility = View.VISIBLE
            balanceCount.text = store.tokens.toString()
            costHint.text = "1 сообщение = 1 токен · свой API ›"
        }
    }

    private fun showProviderDialog() {
        val cur = store.loadCustomAi()
        val pad = dp(18)
        val container = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(pad, dp(8), pad, 0)
        }

        fun makeField(hint: String, value: String, secret: Boolean = false): TextInputEditText {
            val til = TextInputLayout(this).apply {
                this.hint = hint
                boxBackgroundMode = TextInputLayout.BOX_BACKGROUND_OUTLINE
                if (secret) endIconMode = TextInputLayout.END_ICON_PASSWORD_TOGGLE
                layoutParams = LinearLayout.LayoutParams(-1, -2).apply { bottomMargin = dp(10) }
            }
            val et = TextInputEditText(til.context).apply {
                setText(value)
                textSize = 14f
                setTextColor(getColor(R.color.text_primary))
                inputType = if (secret) {
                    InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD
                } else {
                    InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI
                }
            }
            til.addView(et)
            container.addView(til)
            return et
        }

        container.addView(label(
            "OpenAI-совместимый API (OpenRouter, Groq, Gemini, OmniRoute). При активном ключе токены не тратятся. Ключ хранится только на устройстве.",
            12f,
            R.color.text_secondary,
        ).apply {
            setPadding(0, 0, 0, dp(10))
        })

        val etUrl = makeField("Base URL (напр. https://openrouter.ai/api/v1)", cur.baseUrl)
        val etKey = makeField("API Key", cur.apiKey, secret = true)
        val etModel = makeField("Модель (напр. gpt-4o-mini)", cur.model)

        MaterialAlertDialogBuilder(this)
            .setTitle("Свой провайдер ИИ")
            .setView(container)
            .setPositiveButton("Сохранить") { _, _ ->
                val cfg = CustomAiConfig(
                    baseUrl = etUrl.text?.toString()?.trim().orEmpty(),
                    apiKey = etKey.text?.toString()?.trim().orEmpty(),
                    model = etModel.text?.toString()?.trim().orEmpty(),
                )
                store.saveCustomAi(cfg)
                refreshBalance()
                if (cfg.isConfigured) {
                    Toast.makeText(this, "Свой API включён — токены не тратятся", Toast.LENGTH_SHORT).show()
                } else {
                    Toast.makeText(this, "Укажи URL и ключ — пока работает встроенный", Toast.LENGTH_SHORT).show()
                }
            }
            .setNeutralButton("Сбросить") { _, _ ->
                store.saveCustomAi(CustomAiConfig())
                refreshBalance()
                Toast.makeText(this, "Возвращён встроенный провайдер", Toast.LENGTH_SHORT).show()
            }
            .setNegativeButton("Отмена", null)
            .show()
    }

    private fun submit() {
        val text = input.text.toString().trim()
        if (text.isEmpty() || !send.isEnabled) return

        val custom = store.loadCustomAi()
        val usingCustom = custom.isConfigured
        val backend: AiBackend = if (usingCustom) CustomOpenAiBackend(custom) else PollinationsBackend

        if (!usingCustom && !store.spend(1)) {
            startActivity(Intent(this, PuzzleActivity::class.java))
            return
        }
        refreshBalance()
        input.setText("")
        greeting.visibility = View.GONE
        history += ChatMessage(true, text)
        addBubble(text, true)
        val answer = addBubble("…", false)
        setBusy(true)
        lifecycleScope.launch {
            try {
                val reply = backend.reply(history.toList())
                history += ChatMessage(false, reply)
                answer.text = reply
            } catch (e: CancellationException) {
                if (!usingCustom) store.refund(1)
                throw e
            } catch (e: Exception) {
                if (!usingCustom) store.refund(1)
                history.removeAt(history.lastIndex)
                val suffix = if (usingCustom) "" else " Токен вернулся."
                answer.text = "Ошибка: ${e.message ?: "не получилось ответить"}.$suffix"
                refreshBalance()
            }
            setBusy(false)
            scrollDown()
        }
    }

    private fun setBusy(busy: Boolean) {
        send.isEnabled = !busy
        send.alpha = if (busy) 0.4f else 1f
    }

    private fun addBubble(text: String, fromUser: Boolean): TextView {
        val view = label(text, 15f).apply {
            setTextIsSelectable(true)
            setLineSpacing(0f, 1.25f)
            if (fromUser) {
                background = rounded(R.color.bg_card_elevated, 18)
                setPadding(dp(15), dp(10), dp(15), dp(10))
                maxWidth = (resources.displayMetrics.widthPixels * 0.8f).toInt()
            }
        }
        val params = LinearLayout.LayoutParams(if (fromUser) -2 else -1, -2).apply {
            gravity = if (fromUser) Gravity.END else Gravity.START
            topMargin = dp(14)
        }
        messages.addView(view, params)
        scrollDown()
        return view
    }

    private fun scrollDown() {
        scroll.post { scroll.fullScroll(View.FOCUS_DOWN) }
    }
}
