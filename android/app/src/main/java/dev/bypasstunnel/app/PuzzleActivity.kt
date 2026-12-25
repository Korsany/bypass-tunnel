package dev.bypasstunnel.app

import android.os.Bundle
import android.view.Gravity
import android.view.View
import android.widget.ImageButton
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import androidx.appcompat.app.AppCompatActivity

class PuzzleActivity : AppCompatActivity() {
    private lateinit var store: TokenStore
    private lateinit var titleText: TextView
    private lateinit var balanceCount: TextView
    private lateinit var board: TunnelPuzzleView
    private lateinit var nextBtn: LinearLayout
    private lateinit var nextLabel: TextView

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        store = TokenStore(this)

        val root = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER_HORIZONTAL
            setBackgroundColor(getColor(R.color.bg_surface))
        }

        // Top bar matching the rest of the app
        val header = LinearLayout(this).apply {
            gravity = Gravity.CENTER_VERTICAL
            setPadding(dp(16), dp(12), dp(16), dp(8))
        }
        header.addView(ImageButton(this).apply {
            setImageResource(R.drawable.ic_back)
            background = getDrawable(R.drawable.bg_glass_icon_btn)
            scaleType = ImageView.ScaleType.CENTER_INSIDE
            setPadding(dp(8), dp(8), dp(8), dp(8))
            contentDescription = "Назад"
            setOnClickListener { finish() }
        }, LinearLayout.LayoutParams(dp(40), dp(40)))

        titleText = label("", 20f).apply {
            setTypeface(typeface, android.graphics.Typeface.BOLD)
            setPadding(dp(12), 0, 0, 0)
        }
        header.addView(titleText, LinearLayout.LayoutParams(0, -2, 1f))

        val balancePill = LinearLayout(this).apply {
            gravity = Gravity.CENTER_VERTICAL
            background = rounded(R.color.bg_card, 20)
            setPadding(dp(12), dp(8), dp(13), dp(8))
        }
        balancePill.addView(ImageView(this).apply {
            setImageResource(R.drawable.ic_token)
            contentDescription = null
        }, LinearLayout.LayoutParams(dp(16), dp(16)).apply { marginEnd = dp(6) })
        balanceCount = label("", 14f).apply {
            setTypeface(typeface, android.graphics.Typeface.BOLD)
        }
        balancePill.addView(balanceCount)
        header.addView(balancePill)
        root.addView(header)

        root.addView(
            label("Поверни плитки так, чтобы соединить вход слева сверху с выходом справа снизу.", 13f, R.color.text_secondary)
                .apply {
                    gravity = Gravity.CENTER
                    setPadding(dp(20), dp(4), dp(20), dp(12))
                },
        )

        // Group entry badge, board, and exit badge so they stay tightly attached and centered
        val boardGroup = LinearLayout(this).apply {
            orientation = LinearLayout.VERTICAL
            gravity = Gravity.CENTER
        }

        // Entry badge (clean monochrome pill, no emoji/triangle/phone text)
        val entryRow = LinearLayout(this).apply {
            gravity = Gravity.START or Gravity.CENTER_VERTICAL
            setPadding(dp(16), 0, dp(16), dp(6))
        }
        val entryBadge = LinearLayout(this).apply {
            gravity = Gravity.CENTER_VERTICAL
            background = rounded(R.color.bg_card, 12)
            setPadding(dp(10), dp(5), dp(10), dp(5))
        }
        entryBadge.addView(label("ВХОД", 11f, R.color.text_primary).apply {
            setTypeface(typeface, android.graphics.Typeface.BOLD)
        })
        entryBadge.addView(ImageView(this).apply {
            setImageResource(R.drawable.ic_arrow_right)
            contentDescription = null
        }, LinearLayout.LayoutParams(dp(14), dp(14)).apply { marginStart = dp(6) })
        entryRow.addView(entryBadge)
        boardGroup.addView(entryRow, LinearLayout.LayoutParams(-1, -2))

        board = TunnelPuzzleView(this)
        val holder = LinearLayout(this).apply { gravity = Gravity.CENTER }
        holder.addView(board)
        boardGroup.addView(holder, LinearLayout.LayoutParams(-1, -2).apply { setMargins(dp(12), 0, dp(12), 0) })

        // Exit badge (clean monochrome pill, no emoji/triangle/server text)
        val exitRow = LinearLayout(this).apply {
            gravity = Gravity.END or Gravity.CENTER_VERTICAL
            setPadding(dp(16), dp(6), dp(16), 0)
        }
        val exitBadge = LinearLayout(this).apply {
            gravity = Gravity.CENTER_VERTICAL
            background = rounded(R.color.bg_card, 12)
            setPadding(dp(10), dp(5), dp(10), dp(5))
        }
        exitBadge.addView(ImageView(this).apply {
            setImageResource(R.drawable.ic_arrow_right)
            contentDescription = null
        }, LinearLayout.LayoutParams(dp(14), dp(14)).apply { marginEnd = dp(6) })
        exitBadge.addView(label("ВЫХОД", 11f, R.color.text_primary).apply {
            setTypeface(typeface, android.graphics.Typeface.BOLD)
        })
        exitRow.addView(exitBadge)
        boardGroup.addView(exitRow, LinearLayout.LayoutParams(-1, -2))

        root.addView(boardGroup, LinearLayout.LayoutParams(-1, 0, 1f))

        // Next level pill button with dark vector token icon
        nextBtn = LinearLayout(this).apply {
            gravity = Gravity.CENTER
            background = rounded(R.color.mono_light, 16)
            setPadding(dp(16), dp(15), dp(16), dp(15))
            isClickable = true
            isFocusable = true
            setOnClickListener { showLevel() }
        }
        nextBtn.addView(ImageView(this).apply {
            setImageResource(R.drawable.ic_token_dark)
            contentDescription = null
        }, LinearLayout.LayoutParams(dp(18), dp(18)).apply { marginEnd = dp(8) })
        nextLabel = label("", 15f, R.color.mono_ink).apply {
            setTypeface(typeface, android.graphics.Typeface.BOLD)
        }
        nextBtn.addView(nextLabel)
        root.addView(nextBtn, LinearLayout.LayoutParams(-1, -2).apply { setMargins(dp(16), dp(12), dp(16), dp(16)) })

        board.onSolved = {
            val reward = board.size - 3
            store.completeLevel(reward)
            titleText.text = "Пройдено"
            balanceCount.text = store.tokens.toString()
            nextLabel.text = "+$reward · Дальше"
            nextBtn.visibility = View.VISIBLE
        }
        setInsetContent(root)
        showLevel()
    }

    private fun showLevel() {
        board.load(store.level)
        titleText.text = "Уровень ${store.level}"
        balanceCount.text = store.tokens.toString()
        nextBtn.visibility = View.INVISIBLE
    }
}
