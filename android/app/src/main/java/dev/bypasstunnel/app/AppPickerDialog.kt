package dev.bypasstunnel.app

import android.content.Context
import android.content.pm.ApplicationInfo
import android.graphics.drawable.Drawable
import android.text.Editable
import android.text.TextWatcher
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.BaseAdapter
import android.widget.CheckBox
import android.widget.EditText
import android.widget.ImageView
import android.widget.ListView
import android.widget.TextView
import com.google.android.material.button.MaterialButton
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.util.concurrent.ConcurrentHashMap

object AppPickerDialog {
    private data class AppItem(
        val label: String,
        val pkg: String,
    )

    // In-memory caches so reopening the picker is instant and icons load lazily per visible row.
    @Volatile
    private var cachedApps: List<AppItem>? = null
    private val iconCache = ConcurrentHashMap<String, Drawable>()

    fun show(
        context: Context,
        scope: CoroutineScope,
        title: String,
        preselected: Set<String>,
        onSaved: (List<String>) -> Unit,
    ) {
        val view = LayoutInflater.from(context).inflate(R.layout.dialog_app_picker, null)
        val tvTitle = view.findViewById<TextView>(R.id.tvAppPickerTitle)
        val etSearch = view.findViewById<EditText>(R.id.etAppSearch)
        val lvApps = view.findViewById<ListView>(R.id.lvApps)
        val llLoading = view.findViewById<View>(R.id.llAppLoading)
        val tvEmpty = view.findViewById<TextView>(R.id.tvAppEmpty)
        val flWrap = view.findViewById<View>(R.id.flAppListWrap)
        val btnDone = view.findViewById<MaterialButton>(R.id.btnAppDone)

        val maxListHeight = (context.resources.displayMetrics.heightPixels * 0.42f).toInt()
        if (maxListHeight > 0) {
            flWrap.layoutParams = flWrap.layoutParams.apply { height = maxListHeight }
        }

        val pm = context.packageManager
        val selected = preselected.toMutableSet()
        val allApps = mutableListOf<AppItem>()
        val filtered = mutableListOf<AppItem>()
        var loaded = false
        var dirty = false

        fun updateTitle() {
            tvTitle.text = if (loaded) "$title (${selected.size})" else "$title…"
        }
        updateTitle()

        val adapter = object : BaseAdapter() {
            override fun getCount(): Int = filtered.size
            override fun getItem(position: Int): AppItem = filtered[position]
            override fun getItemId(position: Int): Long = position.toLong()

            override fun getView(position: Int, convertView: View?, parent: ViewGroup): View {
                val row = convertView ?: LayoutInflater.from(context)
                    .inflate(R.layout.item_app_picker, parent, false)
                val item = filtered[position]
                val ivIcon = row.findViewById<ImageView>(R.id.ivAppIcon)
                row.findViewById<TextView>(R.id.tvAppLabel).text = item.label
                row.findViewById<TextView>(R.id.tvAppPkg).text = item.pkg
                row.findViewById<CheckBox>(R.id.cbApp).isChecked = item.pkg in selected

                ivIcon.tag = item.pkg
                val cachedIcon = iconCache[item.pkg]
                if (cachedIcon != null) {
                    ivIcon.setImageDrawable(cachedIcon)
                } else {
                    ivIcon.setImageResource(R.drawable.ic_shield)
                    scope.launch(Dispatchers.IO) {
                        val icon = runCatching { pm.getApplicationIcon(item.pkg) }.getOrNull()
                        if (icon != null) {
                            iconCache[item.pkg] = icon
                            withContext(Dispatchers.Main) {
                                if (ivIcon.tag == item.pkg) {
                                    ivIcon.setImageDrawable(icon)
                                }
                            }
                        }
                    }
                }
                return row
            }
        }
        lvApps.adapter = adapter

        fun applyFilter(query: String) {
            val q = query.trim().lowercase()
            filtered.clear()
            for (item in allApps) {
                if (q.isEmpty() || item.label.lowercase().contains(q) || item.pkg.lowercase().contains(q)) {
                    filtered.add(item)
                }
            }
            adapter.notifyDataSetChanged()
            if (loaded) {
                llLoading.visibility = View.GONE
                tvEmpty.visibility = if (filtered.isEmpty()) View.VISIBLE else View.GONE
                lvApps.visibility = if (filtered.isEmpty()) View.GONE else View.VISIBLE
            }
        }

        lvApps.setOnItemClickListener { _, _, position, _ ->
            val item = filtered.getOrNull(position) ?: return@setOnItemClickListener
            if (!selected.add(item.pkg)) {
                selected.remove(item.pkg)
            }
            dirty = true
            updateTitle()
            adapter.notifyDataSetChanged()
            // Save immediately so Back / tap-outside never discards user selection.
            onSaved(selected.sorted())
        }

        etSearch.addTextChangedListener(object : TextWatcher {
            override fun beforeTextChanged(s: CharSequence?, start: Int, count: Int, after: Int) = Unit
            override fun onTextChanged(s: CharSequence?, start: Int, before: Int, count: Int) = Unit
            override fun afterTextChanged(s: Editable?) {
                applyFilter(s?.toString().orEmpty())
            }
        })

        val dialog = MaterialAlertDialogBuilder(context)
            .setView(view)
            .create()

        dialog.setOnDismissListener {
            if (dirty) onSaved(selected.sorted())
        }
        btnDone.setOnClickListener { dialog.dismiss() }

        // Fast path: reuse cached metadata immediately if available.
        val existingCache = cachedApps
        if (existingCache != null) {
            loaded = true
            allApps.addAll(
                existingCache.sortedWith(
                    compareByDescending<AppItem> { it.pkg in selected }.thenBy { it.label.lowercase() }
                )
            )
            updateTitle()
            applyFilter("")
            dialog.show()
            return
        }

        llLoading.visibility = View.VISIBLE
        lvApps.visibility = View.GONE
        tvEmpty.visibility = View.GONE
        dialog.show()

        scope.launch {
            val loadedList = withContext(Dispatchers.IO) {
                val selfPkg = context.packageName
                val items = pm.getInstalledApplications(0)
                    .asSequence()
                    .filter { it.packageName != selfPkg }
                    .filter { info ->
                        (info.flags and ApplicationInfo.FLAG_SYSTEM) == 0 ||
                            pm.getLaunchIntentForPackage(info.packageName) != null ||
                            info.packageName in selected
                    }
                    .map { info ->
                        val label = runCatching { pm.getApplicationLabel(info).toString() }
                            .getOrDefault(info.packageName)
                        AppItem(label = label, pkg = info.packageName)
                    }
                    .toList()
                cachedApps = items
                items.sortedWith(compareByDescending<AppItem> { it.pkg in selected }.thenBy { it.label.lowercase() })
            }
            loaded = true
            allApps.clear()
            allApps.addAll(loadedList)
            updateTitle()
            applyFilter(etSearch.text?.toString().orEmpty())
        }
    }
}
