package dev.bypasstunnel.app

import android.content.Context
import android.text.InputType
import android.view.inputmethod.EditorInfo
import android.widget.EditText
import android.widget.LinearLayout
import android.widget.TextView
import com.google.android.material.button.MaterialButton

/** Editable list of sites: input + "Add", one row per entry with a remove button. */
class DomainListView(
    context: Context,
    private val title: String,
    initial: String,
    private val onChanged: (() -> Unit)? = null,
) : LinearLayout(context) {
    private val items = LinkedHashSet<String>()
    private val header = TextView(context)
    private val rows = LinearLayout(context).apply { orientation = VERTICAL }
    private val input = EditText(context).apply {
        hint = "example.com или *.ru"
        textSize = 14f
        inputType = InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_URI
        imeOptions = EditorInfo.IME_ACTION_DONE
        setTextColor(context.getColor(R.color.text_primary))
    }

    /** Comma-separated value, including text typed but not yet added. */
    val text: String
        get() = (items + parse(input.text.toString())).joinToString(",")

    init {
        orientation = VERTICAL
        items.addAll(parse(initial))
        header.setTextColor(context.getColor(R.color.text_secondary))
        addView(header)
        val line = LinearLayout(context).apply { orientation = HORIZONTAL }
        line.addView(input, LayoutParams(0, LayoutParams.WRAP_CONTENT, 1f))
        line.addView(MaterialButton(context).apply {
            text = "Добавить"
            isAllCaps = false
            setOnClickListener { addFromInput() }
        })
        addView(line)
        addView(rows)
        input.setOnEditorActionListener { _, action, _ ->
            if (action == EditorInfo.IME_ACTION_DONE) {
                addFromInput()
                true
            } else {
                false
            }
        }
        render()
    }

    private fun addFromInput() {
        val added = parse(input.text.toString())
        if (added.isNotEmpty()) {
            items.addAll(added)
            input.setText("")
            render()
            onChanged?.invoke()
        } else {
            input.setText("")
        }
    }

    /** Accepts pasted links: https://Site.com/page becomes site.com. */
    private fun parse(raw: String): List<String> = raw
        .split(',', ';', ' ', '\n', '\r')
        .map { it.trim().lowercase().substringAfter("://").substringBefore('/').trimEnd('.') }
        .filter { it.contains('.') }
        .distinct()

    private fun render() {
        header.text = "$title (${items.size})"
        rows.removeAllViews()
        // Newest first so a just-added site is visible.
        for (domain in items.toList().asReversed()) {
            val row = LinearLayout(context).apply { orientation = HORIZONTAL }
            row.addView(TextView(context).apply {
                text = domain
                textSize = 14f
                setTextColor(context.getColor(R.color.text_primary))
            }, LayoutParams(0, LayoutParams.WRAP_CONTENT, 1f))
            row.addView(android.widget.ImageButton(context).apply {
                setImageResource(R.drawable.ic_close)
                background = context.getDrawable(R.drawable.bg_glass_icon_btn)
                scaleType = android.widget.ImageView.ScaleType.CENTER_INSIDE
                setColorFilter(context.getColor(R.color.text_secondary))
                contentDescription = "Удалить $domain"
                val pad = (7 * resources.displayMetrics.density).toInt()
                setPadding(pad, pad, pad, pad)
                setOnClickListener {
                    items.remove(domain)
                    render()
                    onChanged?.invoke()
                }
            }, LayoutParams(
                (32 * resources.displayMetrics.density).toInt(),
                (32 * resources.displayMetrics.density).toInt(),
            ))
            rows.addView(row)
        }
    }
}
