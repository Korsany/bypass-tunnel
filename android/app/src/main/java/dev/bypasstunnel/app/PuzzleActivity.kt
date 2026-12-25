package dev.bypasstunnel.app

import android.os.Bundle
import android.view.Gravity
import android.view.View
import android.widget.LinearLayout
import android.widget.TextView
import androidx.appcompat.app.AppCompatActivity

class PuzzleActivity : AppCompatActivity() {
    private lateinit var store: TokenStore
    private lateinit var title: TextView
    private lateinit var board: TunnelPuzzleView
    private lateinit var next: TextView

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        store = TokenStore(this)
        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER_HORIZONTAL
            setBackgroundColor(getColor(R.color.bg_surface))
        }
        title = label("", 22f).apply { gravity = Gravity.CENTER }
        root.addView(title, LinearLayout.LayoutParams(-1, -2).apply { topMargin = dp(20) })
        root.addView(
            label("Крути трубы: проведи пакет от входа слева сверху к выходу справа снизу.", 14f, R.color.text_secondary)
                .apply {
                    gravity = Gravity.CENTER
                    setPadding(dp(24), dp(8), dp(24), dp(8))
                },
        )
        root.addView(label("▼ телефон", 13f), LinearLayout.LayoutParams(-1, -2).apply { marginStart = dp(16) })

        board = TunnelPuzzleView(this)
        val holder = LinearLayout(this).apply { gravity = Gravity.CENTER_HORIZONTAL }
        holder.addView(board)
        root.addView(holder, LinearLayout.LayoutParams(-1, 0, 1f).apply { setMargins(dp(12), 0, dp(12), 0) })

        root.addView(label("сервер ▲", 13f).apply {
            gravity = Gravity.END
        }, LinearLayout.LayoutParams(-1, -2).apply { marginEnd = dp(16) })

        next = label("", 16f, R.color.mono_ink).apply {
            gravity = Gravity.CENTER
            background = rounded(R.color.mono_light, 18)
            setPadding(dp(16), dp(16), dp(16), dp(16))
            setOnClickListener { showLevel() }
        }
        root.addView(next, LinearLayout.LayoutParams(-1, -2).apply { setMargins(dp(16), dp(12), dp(16), dp(16)) })

        board.onSolved = {
            val reward = board.size - 3
            store.completeLevel(reward)
            title.text = "Туннель проложен · ◆ ${store.tokens}"
            next.text = "+$reward ◆ · Дальше"
            next.visibility = View.VISIBLE
        }
        setInsetContent(root)
        showLevel()
    }

    private fun showLevel() {
        board.load(store.level)
        title.text = "Уровень ${store.level} · ◆ ${store.tokens}"
        next.visibility = View.INVISIBLE
    }
}
