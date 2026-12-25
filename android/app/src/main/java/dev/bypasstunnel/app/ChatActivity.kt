package dev.bypasstunnel.app

import android.content.Intent
import android.os.Bundle
import android.text.InputType
import android.view.Gravity
import android.view.View
import android.widget.EditText
import android.widget.FrameLayout
import android.widget.LinearLayout
import android.widget.ScrollView
import android.widget.TextView
import androidx.appcompat.app.AppCompatActivity
import androidx.lifecycle.lifecycleScope
import kotlinx.coroutines.CancellationException
import kotlinx.coroutines.launch

class ChatActivity : AppCompatActivity() {
    private val backend: AiBackend = StubBackend
    private val history = mutableListOf<ChatMessage>()
    private lateinit var store: TokenStore
    private lateinit var balance: TextView
    private lateinit var messages: LinearLayout
    private lateinit var scroll: ScrollView
    private lateinit var greeting: TextView
    private lateinit var input: EditText
    private lateinit var send: TextView

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        store = TokenStore(this)

        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setBackgroundColor(getColor(R.color.bg_surface))
        }

        val header = LinearLayout(this).apply {
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(8), dp(8), dp(16), dp(8))
        }
        header.addView(label("‹", 30f).apply {
            gravity = Gravity.CENTER
            contentDescription = "Назад"
            setOnClickListener { finish() }
        }, LinearLayout.LayoutParams(dp(48), dp(48)))
        header.addView(label("Чат", 18f), LinearLayout.LayoutParams(0, -2, 1f))
        balance = label("", 14f).apply {
            background = rounded(R.color.bg_card, 20)
            setPadding(dp(14), dp(8), dp(14), dp(8))
            setOnClickListener { startActivity(Intent(this@ChatActivity, PuzzleActivity::class.java)) }
        }
        header.addView(balance)
        root.addView(header)

        messages = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(dp(18), dp(8), dp(18), dp(8))
        }
        scroll = ScrollView(this).apply { addView(messages) }
        greeting = label("Чем помочь?", 28f).apply {
            gravity = Gravity.CENTER
            typeface = android.graphics.Typeface.SERIF
        }
        val body = FrameLayout(this)
        body.addView(scroll, FrameLayout.LayoutParams(-1, -1))
        body.addView(greeting, FrameLayout.LayoutParams(-1, -1))
        root.addView(body, LinearLayout.LayoutParams(-1, 0, 1f))

        val composer = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            background = rounded(R.color.bg_card, 26)
            setPadding(dp(16), dp(8), dp(10), dp(10))
        }
        input = EditText(this).apply {
            hint = "Напиши сообщение"
            background = null
            textSize = 16f
            maxLines = 6
            inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_FLAG_MULTI_LINE or
                InputType.TYPE_TEXT_FLAG_CAP_SENTENCES
            setTextColor(getColor(R.color.text_primary))
            setHintTextColor(getColor(R.color.text_secondary))
        }
        composer.addView(input, LinearLayout.LayoutParams(-1, -2))
        val bottom = LinearLayout(this).apply { gravity = Gravity.CENTER_VERTICAL }
        bottom.addView(label("1 сообщение = 1 токен", 12f, R.color.text_secondary), LinearLayout.LayoutParams(0, -2, 1f))
        send = label("↑", 22f, R.color.mono_ink).apply {
            gravity = Gravity.CENTER
            contentDescription = "Отправить"
            background = rounded(R.color.mono_light, 22)
            setOnClickListener { submit() }
        }
        bottom.addView(send, LinearLayout.LayoutParams(dp(44), dp(44)))
        composer.addView(bottom)
        root.addView(composer, LinearLayout.LayoutParams(-1, -2).apply { setMargins(dp(10), dp(4), dp(10), dp(10)) })

        setInsetContent(root)
    }

    override fun onResume() {
        super.onResume()
        refreshBalance()
    }

    private fun refreshBalance() {
        balance.text = "◆ ${store.tokens}"
    }

    private fun submit() {
        val text = input.text.toString().trim()
        if (text.isEmpty() || !send.isEnabled) return
        if (!store.spend(1)) {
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
                store.refund(1)
                throw e
            } catch (e: Exception) {
                store.refund(1)
                history.removeAt(history.lastIndex)
                answer.text = "Не получилось ответить. Токен вернулся."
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
        val view = label(text, 16f).apply {
            setTextIsSelectable(true)
            setLineSpacing(0f, 1.2f)
            if (fromUser) {
                background = rounded(R.color.bg_card_elevated, 20)
                setPadding(dp(16), dp(10), dp(16), dp(10))
                maxWidth = (resources.displayMetrics.widthPixels * 0.8f).toInt()
            }
        }
        val params = LinearLayout.LayoutParams(if (fromUser) -2 else -1, -2).apply {
            gravity = if (fromUser) Gravity.END else Gravity.START
            topMargin = dp(16)
        }
        messages.addView(view, params)
        scrollDown()
        return view
    }

    private fun scrollDown() {
        scroll.post { scroll.fullScroll(View.FOCUS_DOWN) }
    }
}
