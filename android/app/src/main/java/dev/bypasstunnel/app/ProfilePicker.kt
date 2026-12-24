package dev.bypasstunnel.app

import android.content.Context
import android.content.DialogInterface
import android.content.res.ColorStateList
import android.graphics.Color
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.BaseAdapter
import android.widget.CheckBox
import android.widget.ImageButton
import android.widget.ListView
import android.widget.ScrollView
import android.widget.TextView
import android.widget.Toast
import androidx.activity.result.contract.ActivityResultContracts
import androidx.appcompat.app.AlertDialog
import androidx.fragment.app.Fragment
import androidx.lifecycle.lifecycleScope
import com.google.android.material.button.MaterialButton
import com.google.android.material.button.MaterialButtonToggleGroup
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import com.google.android.material.textfield.TextInputEditText
import com.google.android.material.textfield.TextInputLayout
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.cancel
import kotlinx.coroutines.coroutineScope
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.util.concurrent.ConcurrentHashMap

/**
 * Registers ActivityResult CreateDocument launchers on a Fragment so ProfilePicker
 * can export 1 profile as .conf or >1 profiles as a .zip archive.
 */
class ProfileExportHelper(private val fragment: Fragment) {
    private var pendingProfiles: List<AwgProfile> = emptyList()
    private var pendingStore: ProfileStore? = null

    private val confLauncher = fragment.registerForActivityResult(
        ActivityResultContracts.CreateDocument("text/plain")
    ) { uri ->
        if (uri != null) writeToUri(uri)
    }

    private val zipLauncher = fragment.registerForActivityResult(
        ActivityResultContracts.CreateDocument("application/zip")
    ) { uri ->
        if (uri != null) writeToUri(uri)
    }

    fun export(store: ProfileStore, profiles: List<AwgProfile>) {
        if (profiles.isEmpty()) return
        pendingStore = store
        pendingProfiles = profiles.toList()
        if (profiles.size == 1) {
            val base = profiles.first().displayName().replace(Regex("[/\\\\:*?\"<>|]"), "_").ifBlank { "profile" }
            confLauncher.launch("$base.conf")
        } else {
            zipLauncher.launch("awg-profiles-${profiles.size}.zip")
        }
    }

    private fun writeToUri(uri: android.net.Uri) {
        val ctx = fragment.context ?: return
        val store = pendingStore ?: return
        val toExport = pendingProfiles
        pendingProfiles = emptyList()
        if (toExport.isEmpty()) return

        fragment.viewLifecycleOwner.lifecycleScope.launch {
            val res = withContext(Dispatchers.IO) {
                runCatching {
                    ctx.contentResolver.openOutputStream(uri)?.use { out ->
                        store.exportProfiles(toExport, out)
                    } ?: error("Не удалось открыть файл для записи")
                }
            }
            res.onSuccess {
                val label = if (toExport.size == 1) {
                    "Экспортирован: ${toExport.first().displayName()}.conf"
                } else {
                    "Экспортировано профилей: ${toExport.size} (.zip)"
                }
                Toast.makeText(ctx, label, Toast.LENGTH_SHORT).show()
            }.onFailure { err ->
                Toast.makeText(ctx, err.message ?: "Ошибка экспорта", Toast.LENGTH_LONG).show()
            }
        }
    }
}

object ProfilePicker {
    // Cached ping results (endpoint host -> latency ms, or -1 if unreachable)
    private val pingCache = ConcurrentHashMap<String, Long>()
    @Volatile
    private var lastPingAtMs: Long = 0L
    private const val PING_TTL_MS = 5 * 60 * 1000L

    /** Probes all distinct profile endpoints in parallel when cache is empty, incomplete, or stale. */
    suspend fun measurePings(profiles: List<AwgProfile>, force: Boolean = false) {
        val hosts = profiles.map { extractHost(it.endpoint) }.distinct().filter { it.isNotBlank() }
        if (hosts.isEmpty()) return
        val stale = (System.currentTimeMillis() - lastPingAtMs) > PING_TTL_MS
        val toProbe = if (force || stale) hosts else hosts.filter { !pingCache.containsKey(it) }
        if (toProbe.isEmpty()) return

        coroutineScope {
            toProbe.map { host ->
                async(Dispatchers.IO) {
                    pingCache[host] = icmpPingMs(host)
                }
            }.awaitAll()
        }
        lastPingAtMs = System.currentTimeMillis()
    }

    /** Returns profiles sorted strictly by lowest ICMP ping (personal breaks exact ties; timeouts last). */
    fun sortByLowestPing(profiles: List<AwgProfile>): List<AwgProfile> {
        return profiles.sortedWith(
            compareBy(
                { p ->
                    val ms = pingCache[extractHost(p.endpoint)]
                    when {
                        ms == null -> 100_000L
                        ms < 0 -> 1_000_000L
                        else -> ms
                    }
                },
                { p -> if (p.isZip) 1 else 0 },
            )
        )
    }

    fun show(
        context: Context,
        profiles: List<AwgProfile>,
        current: AwgProfile?,
        store: ProfileStore? = null,
        exporter: ProfileExportHelper? = null,
        onChanged: (() -> Unit)? = null,
        onSelected: (AwgProfile) -> Unit,
    ) {
        if (profiles.isEmpty()) return

        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
        val settingsStore = SettingsStore(context)
        var autoSelect = settingsStore.load().awgAutoSelect
        val items = profiles.toMutableList()
        val checkedKeys = linkedSetOf<String>()
        var multiSelect = false
        var selectedProfile = current

        val root = LayoutInflater.from(context).inflate(R.layout.dialog_profile_picker, null)
        val headerNormal = root.findViewById<View>(R.id.headerNormal)
        val llAutoSelectBar = root.findViewById<View>(R.id.llAutoSelectBar)
        val cbAutoSelect = root.findViewById<CheckBox>(R.id.cbAutoSelectAwg)
        val tvAutoHint = root.findViewById<TextView>(R.id.tvAutoSelectHint)
        val headerMulti = root.findViewById<View>(R.id.headerMulti)
        val tvTitle = root.findViewById<TextView>(R.id.tvPickerTitle)
        val tvSelectedCount = root.findViewById<TextView>(R.id.tvSelectedCount)
        val btnSelectAll = root.findViewById<MaterialButton>(R.id.btnSelectAll)
        val btnCancelMulti = root.findViewById<MaterialButton>(R.id.btnCancelMulti)
        val btnExportSelected = root.findViewById<MaterialButton>(R.id.btnExportSelected)
        val btnDeleteSelected = root.findViewById<MaterialButton>(R.id.btnDeleteSelected)
        val lvProfiles = root.findViewById<ListView>(R.id.lvProfiles)
        val btnPingAll = root.findViewById<MaterialButton>(R.id.btnPingAll)
        val btnClose = root.findViewById<MaterialButton>(R.id.btnClosePicker)

        var dialogRef: AlertDialog? = null
        var refreshPingsFn: ((Boolean) -> Unit)? = null
        lateinit var adapter: BaseAdapter

        fun updateAutoHint() {
            tvAutoHint.text = if (autoSelect) {
                "Выбирается профиль с мин. пингом. Сними для ручного выбора"
            } else {
                "Ручной выбор — выбранный профиль используется всегда"
            }
        }
        cbAutoSelect.isChecked = autoSelect
        updateAutoHint()
        cbAutoSelect.setOnCheckedChangeListener { _, checked ->
            autoSelect = checked
            settingsStore.save(settingsStore.load().copy(awgAutoSelect = checked))
            updateAutoHint()
            onChanged?.invoke()
        }
        llAutoSelectBar.setOnClickListener {
            cbAutoSelect.isChecked = !cbAutoSelect.isChecked
        }

        fun keyOf(p: AwgProfile): String = store?.profileKey(p) ?: "${p.sourcePath}::${p.name}"

        fun updateHeaders() {
            tvTitle.text = "Профили AmneziaWG (${items.size})"
            if (multiSelect) {
                headerNormal.visibility = View.GONE
                llAutoSelectBar.visibility = View.GONE
                headerMulti.visibility = View.VISIBLE
                tvSelectedCount.text = "Выбрано: ${checkedKeys.size}"
                val allChecked = items.isNotEmpty() && checkedKeys.size == items.size
                btnSelectAll.text = if (allChecked) "Снять все" else "Все"
                btnExportSelected.isEnabled = checkedKeys.isNotEmpty() && exporter != null && store != null
                btnDeleteSelected.isEnabled = checkedKeys.isNotEmpty() && store != null
                btnExportSelected.text = if (checkedKeys.size > 1) "Экспорт (.zip)" else "Экспорт"
                btnClose.text = "Готово"
            } else {
                headerNormal.visibility = View.VISIBLE
                llAutoSelectBar.visibility = View.VISIBLE
                headerMulti.visibility = View.GONE
                btnClose.text = "Закрыть"
            }
        }

        fun exitMultiSelect() {
            multiSelect = false
            checkedKeys.clear()
            updateHeaders()
            adapter.notifyDataSetChanged()
        }

        fun toggleMultiItem(profile: AwgProfile) {
            val k = keyOf(profile)
            if (!checkedKeys.add(k)) {
                checkedKeys.remove(k)
            }
            updateHeaders()
            adapter.notifyDataSetChanged()
        }

        fun enterMultiSelect(initial: AwgProfile) {
            if (store == null) return
            multiSelect = true
            checkedKeys.clear()
            checkedKeys.add(keyOf(initial))
            updateHeaders()
            adapter.notifyDataSetChanged()
        }

        fun reloadList(autoPingNew: Boolean = true) {
            val profileStore = store ?: return
            val updated = profileStore.listAll()
            items.clear()
            items.addAll(updated)
            val validKeys = items.map { keyOf(it) }.toSet()
            checkedKeys.retainAll(validKeys)
            selectedProfile = profileStore.selectedProfile(updated)
            onChanged?.invoke()
            if (items.isEmpty()) {
                dialogRef?.dismiss()
                return
            }
            if (multiSelect && checkedKeys.isEmpty()) {
                multiSelect = false
            }
            updateHeaders()
            adapter.notifyDataSetChanged()
            if (autoPingNew) {
                refreshPingsFn?.invoke(false)
            }
        }

        fun openActions(profile: AwgProfile) {
            val profileStore = store ?: run {
                onSelected(profile)
                dialogRef?.dismiss()
                return
            }
            val actions = buildList {
                add("Выбрать")
                add("Изменить")
                add("Переименовать")
                if (exporter != null) add("Экспорт (.conf)")
                add("Удалить")
            }.toTypedArray()

            MaterialAlertDialogBuilder(context)
                .setTitle(profile.displayName())
                .setItems(actions) { _, which ->
                    when (actions[which]) {
                        "Выбрать" -> {
                            onSelected(profile)
                            dialogRef?.dismiss()
                        }
                        "Изменить" -> showEditDialog(context, scope, profileStore, profile) {
                            reloadList(autoPingNew = true)
                        }
                        "Переименовать" -> showRenameDialog(context, scope, profileStore, profile) {
                            reloadList(autoPingNew = false)
                        }
                        "Экспорт (.conf)" -> {
                            exporter?.export(profileStore, listOf(profile))
                        }
                        "Удалить" -> showDeleteConfirm(context, scope, profileStore, listOf(profile)) {
                            reloadList(autoPingNew = false)
                        }
                    }
                }
                .setNegativeButton("Отмена", null)
                .show()
        }

        adapter = object : BaseAdapter() {
            override fun getCount(): Int = items.size
            override fun getItem(position: Int): AwgProfile = items[position]
            override fun getItemId(position: Int): Long = position.toLong()

            override fun getView(position: Int, convertView: View?, parent: ViewGroup): View {
                val view = convertView ?: LayoutInflater.from(context)
                    .inflate(R.layout.item_profile_picker, parent, false)
                val item = items[position]
                val itemKey = keyOf(item)
                val isSelected = selectedProfile != null &&
                    item.sourcePath == selectedProfile?.sourcePath &&
                    item.name == selectedProfile?.name
                val isChecked = multiSelect && itemKey in checkedKeys

                val row = view.findViewById<View>(R.id.rootRow)
                val cbSelect = view.findViewById<CheckBox>(R.id.cbSelect)
                val dot = view.findViewById<View>(R.id.vDot)
                val name = view.findViewById<TextView>(R.id.tvName)
                val ping = view.findViewById<TextView>(R.id.tvPing)
                val btnMore = view.findViewById<ImageButton>(R.id.btnMore)

                if (multiSelect) {
                    cbSelect.visibility = View.VISIBLE
                    cbSelect.isChecked = isChecked
                    dot.visibility = View.GONE
                    btnMore.visibility = View.GONE
                    row.setBackgroundColor(
                        if (isChecked) context.getColor(R.color.accent_primary_container)
                        else Color.TRANSPARENT
                    )
                } else {
                    cbSelect.visibility = View.GONE
                    dot.visibility = View.VISIBLE
                    btnMore.visibility = if (store != null) View.VISIBLE else View.GONE
                    row.setBackgroundResource(resolveSelectableBackground(context))
                    dot.backgroundTintList = ColorStateList.valueOf(
                        context.getColor(if (isSelected) R.color.accent_primary else R.color.divider)
                    )
                }

                name.text = item.displayName()
                val highlight = if (multiSelect) isChecked else isSelected
                name.setTextColor(context.getColor(if (highlight) R.color.accent_primary else R.color.text_primary))
                name.paint.isFakeBoldText = highlight

                val host = extractHost(item.endpoint)
                val ms = pingCache[host]
                when {
                    ms == null -> {
                        ping.text = "…"
                        ping.setTextColor(context.getColor(R.color.text_secondary))
                    }
                    ms < 0 -> {
                        ping.text = "timeout"
                        ping.setTextColor(context.getColor(R.color.status_error))
                    }
                    else -> {
                        ping.text = "${ms} ms"
                        ping.setTextColor(context.getColor(R.color.accent_primary))
                    }
                }

                // Tapping empty space on the row selects manually only when Auto-select is unchecked.
                row.setOnClickListener {
                    if (multiSelect) {
                        toggleMultiItem(item)
                    } else if (autoSelect) {
                        Toast.makeText(context, "Снимите галочку «Автовыбор» для ручного выбора", Toast.LENGTH_SHORT).show()
                    } else {
                        onSelected(item)
                        dialogRef?.dismiss()
                    }
                }
                row.setOnLongClickListener {
                    if (store == null) return@setOnLongClickListener false
                    if (!multiSelect) {
                        enterMultiSelect(item)
                    } else {
                        toggleMultiItem(item)
                    }
                    true
                }

                btnMore.setOnClickListener { openActions(item) }
                return view
            }
        }

        lvProfiles.adapter = adapter
        updateHeaders()

        btnSelectAll.setOnClickListener {
            val allChecked = items.isNotEmpty() && checkedKeys.size == items.size
            checkedKeys.clear()
            if (!allChecked) {
                items.forEach { checkedKeys.add(keyOf(it)) }
            }
            updateHeaders()
            adapter.notifyDataSetChanged()
        }

        btnCancelMulti.setOnClickListener { exitMultiSelect() }

        btnExportSelected.setOnClickListener {
            val profileStore = store ?: return@setOnClickListener
            val exp = exporter ?: return@setOnClickListener
            val selectedItems = items.filter { keyOf(it) in checkedKeys }
            if (selectedItems.isEmpty()) return@setOnClickListener
            exp.export(profileStore, selectedItems)
        }

        btnDeleteSelected.setOnClickListener {
            val profileStore = store ?: return@setOnClickListener
            val selectedItems = items.filter { keyOf(it) in checkedKeys }
            if (selectedItems.isEmpty()) return@setOnClickListener
            showDeleteConfirm(context, scope, profileStore, selectedItems) {
                exitMultiSelect()
                reloadList(autoPingNew = false)
            }
        }

        btnClose.setOnClickListener {
            if (multiSelect) {
                exitMultiSelect()
            } else {
                dialogRef?.dismiss()
            }
        }

        val dialog = MaterialAlertDialogBuilder(context)
            .setView(root)
            .create()

        dialogRef = dialog
        dialog.setOnDismissListener { scope.cancel() }
        dialog.show()

        fun refreshPings(force: Boolean) {
            val hosts = items.map { extractHost(it.endpoint) }.distinct().filter { it.isNotBlank() }
            val toProbe = if (force) hosts else hosts.filter { !pingCache.containsKey(it) }
            if (toProbe.isEmpty()) return
            if (force) toProbe.forEach { pingCache.remove(it) }
            adapter.notifyDataSetChanged()

            scope.launch {
                toProbe.map { host ->
                    async(Dispatchers.IO) {
                        val ms = icmpPingMs(host)
                        pingCache[host] = ms
                    }
                }.awaitAll()
                lastPingAtMs = System.currentTimeMillis()
                withContext(Dispatchers.Main) {
                    adapter.notifyDataSetChanged()
                }
            }
        }

        refreshPingsFn = ::refreshPings
        refreshPings(force = false)
        btnPingAll.setOnClickListener { refreshPings(force = true) }
    }

    private fun resolveSelectableBackground(context: Context): Int {
        val outValue = android.util.TypedValue()
        context.theme.resolveAttribute(android.R.attr.selectableItemBackground, outValue, true)
        return outValue.resourceId
    }

    private fun showRenameDialog(
        context: Context,
        scope: CoroutineScope,
        store: ProfileStore,
        profile: AwgProfile,
        onSaved: () -> Unit,
    ) {
        val density = context.resources.displayMetrics.density
        val padH = (20 * density).toInt()
        val padT = (12 * density).toInt()

        val til = TextInputLayout(context).apply {
            hint = "Новое название"
            boxBackgroundMode = TextInputLayout.BOX_BACKGROUND_OUTLINE
            setPadding(padH, padT, padH, 0)
        }
        val input = TextInputEditText(til.context).apply {
            setText(profile.displayName())
            setSelection(text?.length ?: 0)
            maxLines = 1
            setTextColor(context.getColor(R.color.text_primary))
        }
        til.addView(input)

        val dialog = MaterialAlertDialogBuilder(context)
            .setTitle("Переименовать профиль")
            .setView(til)
            .setNegativeButton("Отмена", null)
            .setPositiveButton("Сохранить", null)
            .create()

        dialog.show()
        dialog.getButton(DialogInterface.BUTTON_POSITIVE)?.setOnClickListener {
            val newName = input.text?.toString().orEmpty().trim()
            if (newName.isEmpty()) {
                til.error = "Введите название"
                return@setOnClickListener
            }
            til.error = null
            scope.launch {
                val res = withContext(Dispatchers.IO) {
                    runCatching { store.updateProfile(profile, newDisplayName = newName) }
                }
                res.onSuccess { updated ->
                    Toast.makeText(context, "Переименовано: ${updated.displayName()}", Toast.LENGTH_SHORT).show()
                    onSaved()
                    dialog.dismiss()
                }.onFailure { err ->
                    til.error = err.message ?: "Ошибка переименования"
                }
            }
        }
    }

    private fun showEditDialog(
        context: Context,
        scope: CoroutineScope,
        store: ProfileStore,
        profile: AwgProfile,
        onSaved: () -> Unit,
    ) {
        val view = LayoutInflater.from(context).inflate(R.layout.dialog_profile_edit, null)
        val tilName = view.findViewById<TextInputLayout>(R.id.tilName)
        val etName = view.findViewById<TextInputEditText>(R.id.etName)
        val tgMode = view.findViewById<MaterialButtonToggleGroup>(R.id.tgEditMode)
        val svFields = view.findViewById<ScrollView>(R.id.svFields)
        val tilContent = view.findViewById<TextInputLayout>(R.id.tilContent)
        val etContent = view.findViewById<TextInputEditText>(R.id.etContent)
        val tvError = view.findViewById<TextView>(R.id.tvEditError)

        val etEndpoint = view.findViewById<TextInputEditText>(R.id.etEndpoint)
        val etDns = view.findViewById<TextInputEditText>(R.id.etDns)
        val etMtu = view.findViewById<TextInputEditText>(R.id.etMtu)
        val etKeepalive = view.findViewById<TextInputEditText>(R.id.etKeepalive)
        val etAllowedIps = view.findViewById<TextInputEditText>(R.id.etAllowedIps)
        val etAddress = view.findViewById<TextInputEditText>(R.id.etAddress)
        val etJc = view.findViewById<TextInputEditText>(R.id.etJc)
        val etJmin = view.findViewById<TextInputEditText>(R.id.etJmin)
        val etJmax = view.findViewById<TextInputEditText>(R.id.etJmax)
        val etS1 = view.findViewById<TextInputEditText>(R.id.etS1)
        val etS2 = view.findViewById<TextInputEditText>(R.id.etS2)

        var currentRaw = ""
        var isRawMode = false
        var loaded = false

        fun fillFieldsFromRaw(raw: String) {
            val f = ConfEditor.parse(raw)
            etEndpoint.setText(f.endpoint)
            etDns.setText(f.dns)
            etMtu.setText(f.mtu)
            etKeepalive.setText(f.keepalive)
            etAllowedIps.setText(f.allowedIps)
            etAddress.setText(f.address)
            etJc.setText(f.jc)
            etJmin.setText(f.jmin)
            etJmax.setText(f.jmax)
            etS1.setText(f.s1)
            etS2.setText(f.s2)
        }

        fun collectRawFromFields(): String {
            val f = ConfEditor.Fields(
                address = etAddress.text?.toString().orEmpty(),
                dns = etDns.text?.toString().orEmpty(),
                mtu = etMtu.text?.toString().orEmpty(),
                jc = etJc.text?.toString().orEmpty(),
                jmin = etJmin.text?.toString().orEmpty(),
                jmax = etJmax.text?.toString().orEmpty(),
                s1 = etS1.text?.toString().orEmpty(),
                s2 = etS2.text?.toString().orEmpty(),
                endpoint = etEndpoint.text?.toString().orEmpty(),
                allowedIps = etAllowedIps.text?.toString().orEmpty(),
                keepalive = etKeepalive.text?.toString().orEmpty(),
            )
            return ConfEditor.apply(currentRaw, f)
        }

        etName.setText(profile.displayName())
        etContent.isEnabled = false
        tgMode.isEnabled = false

        val dialog = MaterialAlertDialogBuilder(context)
            .setTitle("Редактировать профиль")
            .setView(view)
            .setNegativeButton("Отмена", null)
            .setPositiveButton("Сохранить", null)
            .create()

        dialog.show()

        val saveBtn = dialog.getButton(DialogInterface.BUTTON_POSITIVE)
        saveBtn?.isEnabled = false

        tgMode.addOnButtonCheckedListener { _, checkedId, isChecked ->
            if (!isChecked || !loaded) return@addOnButtonCheckedListener
            val wantRaw = checkedId == R.id.btnModeRaw
            if (wantRaw == isRawMode) return@addOnButtonCheckedListener
            if (wantRaw) {
                currentRaw = collectRawFromFields()
                etContent.setText(currentRaw)
                svFields.visibility = View.GONE
                tilContent.visibility = View.VISIBLE
            } else {
                currentRaw = etContent.text?.toString().orEmpty()
                fillFieldsFromRaw(currentRaw)
                tilContent.visibility = View.GONE
                svFields.visibility = View.VISIBLE
            }
            isRawMode = wantRaw
            tvError.visibility = View.GONE
        }

        scope.launch {
            val rawRes = withContext(Dispatchers.IO) {
                runCatching { store.readRawConfig(profile) }
            }
            rawRes.onSuccess { raw ->
                currentRaw = raw
                loaded = true
                fillFieldsFromRaw(raw)
                etContent.setText(raw)
                etContent.isEnabled = true
                tgMode.isEnabled = true
                saveBtn?.isEnabled = true
            }.onFailure { err ->
                tvError.text = err.message ?: "Не удалось прочитать конфиг"
                tvError.visibility = View.VISIBLE
            }
        }

        saveBtn?.setOnClickListener {
            val newName = etName.text?.toString().orEmpty().trim()
            if (newName.isEmpty()) {
                tilName.error = "Введите название"
                return@setOnClickListener
            }
            tilName.error = null
            tvError.visibility = View.GONE
            val finalContent = if (isRawMode) etContent.text?.toString().orEmpty() else collectRawFromFields()
            saveBtn.isEnabled = false

            scope.launch {
                val res = withContext(Dispatchers.IO) {
                    runCatching { store.updateProfile(profile, newDisplayName = newName, newContent = finalContent) }
                }
                res.onSuccess { updated ->
                    Toast.makeText(context, "Сохранено: ${updated.displayName()}", Toast.LENGTH_SHORT).show()
                    onSaved()
                    dialog.dismiss()
                }.onFailure { err ->
                    tvError.text = err.message ?: "Ошибка сохранения конфига"
                    tvError.visibility = View.VISIBLE
                    saveBtn.isEnabled = true
                }
            }
        }
    }

    private fun showDeleteConfirm(
        context: Context,
        scope: CoroutineScope,
        store: ProfileStore,
        profiles: List<AwgProfile>,
        onDeleted: () -> Unit,
    ) {
        val title = if (profiles.size == 1) {
            "Удалить профиль?"
        } else {
            "Удалить профили (${profiles.size})?"
        }
        val msg = if (profiles.size == 1) {
            "«${profiles.first().displayName()}» будет удалён без возможности восстановления."
        } else {
            "Выбранные профили (${profiles.size}) будут удалены без возможности восстановления."
        }

        MaterialAlertDialogBuilder(context)
            .setTitle(title)
            .setMessage(msg)
            .setNegativeButton("Отмена", null)
            .setPositiveButton("Удалить") { _, _ ->
                scope.launch {
                    val res = withContext(Dispatchers.IO) {
                        runCatching { store.deleteProfiles(profiles) }
                    }
                    res.onSuccess { count ->
                        val text = if (count == 1) "Удалено: 1 профиль" else "Удалено профилей: $count"
                        Toast.makeText(context, text, Toast.LENGTH_SHORT).show()
                        onDeleted()
                    }.onFailure { err ->
                        Toast.makeText(context, err.message ?: "Ошибка удаления", Toast.LENGTH_SHORT).show()
                    }
                }
            }
            .show()
    }

    private fun extractHost(endpoint: String): String {
        val trimmed = endpoint.trim()
        if (trimmed.startsWith("[")) {
            val end = trimmed.indexOf(']')
            if (end > 1) return trimmed.substring(1, end)
        }
        val colon = trimmed.lastIndexOf(':')
        return if (colon > 0) trimmed.substring(0, colon) else trimmed
    }

    private fun icmpPingMs(host: String): Long {
        return runCatching {
            val proc = ProcessBuilder("/system/bin/ping", "-c", "1", "-W", "1", host)
                .redirectErrorStream(true)
                .start()
            val out = proc.inputStream.bufferedReader().use { it.readText() }
            val code = proc.waitFor()
            if (code != 0) return -1L
            val match = Regex("time=([0-9.]+)\\s*ms").find(out) ?: return -1L
            match.groupValues[1].toDouble().toLong().coerceAtLeast(1L)
        }.getOrDefault(-1L)
    }
}
