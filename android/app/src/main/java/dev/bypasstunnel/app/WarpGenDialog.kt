package dev.bypasstunnel.app

import android.content.Context
import android.content.Intent
import android.net.Uri
import android.view.LayoutInflater
import android.view.View
import android.widget.ArrayAdapter
import android.widget.AutoCompleteTextView
import android.widget.TextView
import android.widget.Toast
import com.google.android.material.chip.ChipGroup
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import com.google.android.material.materialswitch.MaterialSwitch
import core.Core
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject

object WarpGenDialog {
    private const val GENERATOR_URL = "https://warp-generation-config.github.io/"

    private val dnsOptions = listOf(
        "1111" to "1.1.1.1 (Cloudflare)",
        "8888" to "8.8.8.8 (Google)",
        "bezmezhau" to "bezmezhau.com",
        "geodema" to "dns.geodema.love",
        "geohide" to "geohide.ru",
        "malw" to "dns.malw.link",
    )

    fun show(
        context: Context,
        scope: CoroutineScope,
        profileStore: ProfileStore,
        onGenerated: (AwgProfile) -> Unit,
    ) {
        val view = LayoutInflater.from(context).inflate(R.layout.dialog_warp_gen, null)
        val cgType = view.findViewById<ChipGroup>(R.id.cgWarpType)
        val actvDns = view.findViewById<AutoCompleteTextView>(R.id.actvWarpDns)
        val swIpv6 = view.findViewById<MaterialSwitch>(R.id.swWarpIpv6)
        val tvStatus = view.findViewById<TextView>(R.id.tvWarpGenStatus)

        var selectedDns = dnsOptions.first().first
        actvDns.setAdapter(
            ArrayAdapter(context, android.R.layout.simple_dropdown_item_1line, dnsOptions.map { it.second })
        )
        actvDns.setText(dnsOptions.first().second, false)
        actvDns.setOnItemClickListener { _, _, position, _ ->
            selectedDns = dnsOptions.getOrNull(position)?.first ?: "1111"
        }

        val dialog = MaterialAlertDialogBuilder(context)
            .setTitle("Генератор WARP / AWG")
            .setView(view)
            .setPositiveButton("Создать", null)
            .setNeutralButton("Открыть сайт") { _, _ ->
                runCatching {
                    context.startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(GENERATOR_URL)))
                }
            }
            .setNegativeButton("Отмена", null)
            .create()

        dialog.show()

        val createBtn = dialog.getButton(android.content.DialogInterface.BUTTON_POSITIVE)
        createBtn?.setOnClickListener {
            val type = when (cgType.checkedChipId) {
                R.id.chipAwg3 -> "awg3"
                R.id.chipAwg31 -> "awg31"
                R.id.chipWg -> "wg"
                else -> "awg2"
            }
            val ipv6 = swIpv6.isChecked
            createBtn.isEnabled = false
            tvStatus.visibility = View.VISIBLE
            tvStatus.text = "Регистрация ключа в Cloudflare WARP…"
            tvStatus.setTextColor(context.getColor(R.color.text_secondary))

            scope.launch {
                val res = withContext(Dispatchers.IO) {
                    runCatching {
                        val json = Core.generateWarpConfigJSON(type, selectedDns, ipv6, null)
                        val obj = JSONObject(json)
                        val name = obj.getString("name")
                        val conf = obj.getString("config")
                        profileStore.saveGeneratedConf(name, conf)
                    }
                }
                res.onSuccess { profile ->
                    onGenerated(profile)
                    Toast.makeText(context, "Создан и выбран: ${profile.displayName()}", Toast.LENGTH_SHORT).show()
                    dialog.dismiss()
                }.onFailure { err ->
                    createBtn.isEnabled = true
                    tvStatus.text = "Ошибка: ${err.message ?: err.javaClass.simpleName}"
                    tvStatus.setTextColor(context.getColor(R.color.status_error))
                }
            }
        }
    }
}
