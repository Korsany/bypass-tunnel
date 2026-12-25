package dev.bypasstunnel.app

import android.app.Activity
import android.content.Context
import android.graphics.drawable.GradientDrawable
import android.view.View
import android.widget.TextView
import androidx.core.view.ViewCompat
import androidx.core.view.WindowInsetsCompat

fun Context.dp(v: Int): Int = (v * resources.displayMetrics.density).toInt()

fun Context.rounded(colorRes: Int, radius: Int) = GradientDrawable().apply {
    setColor(getColor(colorRes))
    cornerRadius = dp(radius).toFloat()
}

fun Context.label(value: String, size: Float, colorRes: Int = R.color.text_primary) = TextView(this).apply {
    text = value
    textSize = size
    setTextColor(getColor(colorRes))
}

/** Отступы под системные панели и клавиатуру (targetSdk 36 рисует edge-to-edge). */
fun Activity.setInsetContent(root: View) {
    setContentView(root)
    ViewCompat.setOnApplyWindowInsetsListener(root) { v, insets ->
        val b = insets.getInsets(WindowInsetsCompat.Type.systemBars() or WindowInsetsCompat.Type.ime())
        v.setPadding(b.left, b.top, b.right, b.bottom)
        WindowInsetsCompat.CONSUMED
    }
}
