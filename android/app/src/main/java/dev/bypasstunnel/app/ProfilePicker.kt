package dev.bypasstunnel.app

import android.content.Context
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.BaseAdapter
import android.widget.TextView
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.async
import kotlinx.coroutines.awaitAll
import kotlinx.coroutines.cancel
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import java.util.concurrent.ConcurrentHashMap

object ProfilePicker {
    // Cached ping results (endpoint host -> latency ms, or -1 if unreachable)
    private val pingCache = ConcurrentHashMap<String, Long>()

    fun show(
        context: Context,
        profiles: List<AwgProfile>,
        current: AwgProfile?,
        onSelected: (AwgProfile) -> Unit,
    ) {
        if (profiles.isEmpty()) return

        val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
        val checkedIdx = profiles.indexOfFirst {
            current != null && it.sourcePath == current.sourcePath && it.name == current.name
        }

        val adapter = object : BaseAdapter() {
            override fun getCount(): Int = profiles.size
            override fun getItem(position: Int): AwgProfile = profiles[position]
            override fun getItemId(position: Int): Long = position.toLong()

            override fun getView(position: Int, convertView: View?, parent: ViewGroup): View {
                val view = convertView ?: LayoutInflater.from(context)
                    .inflate(R.layout.item_profile_picker, parent, false)
                val item = profiles[position]
                val isSelected = position == checkedIdx

                val dot = view.findViewById<View>(R.id.vDot)
                val name = view.findViewById<TextView>(R.id.tvName)
                val ping = view.findViewById<TextView>(R.id.tvPing)

                dot.backgroundTintList = android.content.res.ColorStateList.valueOf(
                    context.getColor(if (isSelected) R.color.accent_primary else R.color.divider)
                )
                name.text = item.displayName()
                name.setTextColor(context.getColor(if (isSelected) R.color.accent_primary else R.color.text_primary))
                name.paint.isFakeBoldText = isSelected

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
                return view
            }
        }

        val dialog = MaterialAlertDialogBuilder(context)
            .setTitle("Профили AmneziaWG (${profiles.size})")
            .setAdapter(adapter) { d, which ->
                onSelected(profiles[which])
                d.dismiss()
            }
            .setNegativeButton("Отмена", null)
            .setNeutralButton("Пинг", null)
            .create()

        dialog.setOnDismissListener { scope.cancel() }
        dialog.show()

        fun refreshPings(force: Boolean) {
            val hosts = profiles.map { extractHost(it.endpoint) }.distinct().filter { it.isNotBlank() }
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
                withContext(Dispatchers.Main) {
                    adapter.notifyDataSetChanged()
                }
            }
        }

        // Auto-measure uncached hosts on open; Neutral button forces re-ping.
        refreshPings(force = false)
        dialog.getButton(android.content.DialogInterface.BUTTON_NEUTRAL)?.setOnClickListener {
            refreshPings(force = true)
        }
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
