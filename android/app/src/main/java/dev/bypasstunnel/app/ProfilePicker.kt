package dev.bypasstunnel.app

import android.content.Context
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.ArrayAdapter
import android.widget.TextView
import com.google.android.material.dialog.MaterialAlertDialogBuilder

object ProfilePicker {
    fun show(
        context: Context,
        profiles: List<AwgProfile>,
        current: AwgProfile?,
        onSelected: (AwgProfile) -> Unit,
    ) {
        if (profiles.isEmpty()) return

        val checkedIdx = profiles.indexOfFirst {
            current != null && it.sourcePath == current.sourcePath && it.name == current.name
        }

        val adapter = object : ArrayAdapter<AwgProfile>(context, android.R.layout.simple_list_item_2, android.R.id.text1, profiles) {
            override fun getView(position: Int, convertView: View?, parent: ViewGroup): View {
                val view = convertView ?: LayoutInflater.from(context)
                    .inflate(android.R.layout.simple_list_item_2, parent, false)
                val item = profiles[position]
                val isSelected = position == checkedIdx
                val t1 = view.findViewById<TextView>(android.R.id.text1)
                val t2 = view.findViewById<TextView>(android.R.id.text2)
                t1.text = if (isSelected) "●  ${item.displayName()}" else "    ${item.displayName()}"
                t1.setTextColor(context.getColor(if (isSelected) R.color.accent_primary else R.color.text_primary))
                t1.textSize = 15f
                t2.text = "    ${item.summaryLine()}"
                t2.setTextColor(context.getColor(R.color.text_secondary))
                t2.textSize = 12f
                view.setPadding(24, 18, 24, 18)
                return view
            }
        }

        MaterialAlertDialogBuilder(context)
            .setTitle("Выбор профиля AmneziaWG (${profiles.size})")
            .setAdapter(adapter) { dialog, which ->
                onSelected(profiles[which])
                dialog.dismiss()
            }
            .setNegativeButton("Отмена", null)
            .show()
    }
}
