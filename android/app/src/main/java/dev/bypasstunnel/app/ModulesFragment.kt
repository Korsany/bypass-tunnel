package dev.bypasstunnel.app

import android.graphics.Typeface
import android.os.Bundle
import android.view.Gravity
import android.view.LayoutInflater
import android.view.View
import android.view.ViewGroup
import android.widget.ImageView
import android.widget.LinearLayout
import android.widget.TextView
import androidx.fragment.app.Fragment
import com.google.android.material.materialswitch.MaterialSwitch
import core.Core
import dev.bypasstunnel.app.databinding.FragmentModulesBinding

class ModulesFragment : Fragment() {
    private var _binding: FragmentModulesBinding? = null
    private val binding get() = _binding!!
    private lateinit var settingsStore: SettingsStore
    private lateinit var profileStore: ProfileStore

    override fun onCreateView(inflater: LayoutInflater, container: ViewGroup?, savedInstanceState: Bundle?): View {
        _binding = FragmentModulesBinding.inflate(inflater, container, false)
        return binding.root
    }

    override fun onViewCreated(view: View, savedInstanceState: Bundle?) {
        settingsStore = SettingsStore(requireContext())
        profileStore = ProfileStore(requireContext())

        binding.btnMenu.setOnClickListener {
            QuickMenuSheet.show(requireActivity())
        }

        val current = settingsStore.load()
        when (current.routingMode) {
            "awg_all" -> binding.chipAwgAll.isChecked = true
            "dpi_only" -> binding.chipDpiOnly.isChecked = true
            else -> binding.chipSmart.isChecked = true
        }
        updateModeSummary(current.routingMode)

        binding.chipGroupMode.setOnCheckedStateChangeListener { _, checkedIds ->
            val mode = when (checkedIds.firstOrNull()) {
                R.id.chipAwgAll -> "awg_all"
                R.id.chipDpiOnly -> "dpi_only"
                else -> "smart"
            }
            updateModeSummary(mode)
            val updated = settingsStore.load().copy(routingMode = mode)
            settingsStore.save(updated)
            runCatching { Core.setPolicyJSON(updated.buildPolicyJson(Core.getPolicyJSON(mode))) }
        }

        renderCards()
    }

    override fun onResume() {
        super.onResume()
        if (_binding != null) renderCards()
    }

    private fun updateModeSummary(mode: String) {
        binding.tvModeSummary.text = when (mode) {
            "awg_all" -> "Весь трафик (кроме Ч/Б списка и ИИ) идёт через AmneziaWG."
            "dpi_only" -> "YouTube/Discord и основной трафик через ciadpi (без VPN)."
            else -> "ИИ через умный DNS, YouTube/Discord — DPI или AWG, остальное — AWG."
        }
    }

    private fun renderCards() {
        val ctx = context ?: return
        val s = settingsStore.load()
        val container = binding.containerModules
        container.removeAllViews()

        val density = resources.displayMetrics.density
        val dp = { v: Int -> (v * density).toInt() }

        fun addCard(
            title: String,
            status: String,
            hasSwitch: Boolean,
            checked: Boolean,
            onToggle: ((Boolean) -> Unit)? = null,
            onConfigure: () -> Unit,
        ) {
            val card = LinearLayout(ctx).apply {
                orientation = LinearLayout.VERTICAL
                background = ctx.getDrawable(R.drawable.bg_glass_card)
                setPadding(dp(16), dp(14), dp(16), dp(12))
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                ).apply { bottomMargin = dp(10) }
                isClickable = true
                isFocusable = true
                setOnClickListener { onConfigure() }
            }

            val topRow = LinearLayout(ctx).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
            }
            val titleCol = LinearLayout(ctx).apply {
                orientation = LinearLayout.VERTICAL
                layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
            }
            val pill = TextView(ctx).apply {
                text = when {
                    !hasSwitch -> "Правила"
                    checked -> "Вкл"
                    else -> "Выкл"
                }
                textSize = 10f
                setTypeface(typeface, Typeface.BOLD)
                setBackgroundResource(if (!hasSwitch || checked) R.drawable.bg_mono_pill_light else R.drawable.bg_mono_pill_dark)
                setTextColor(if (!hasSwitch || checked) 0xFF121212.toInt() else 0xFF9A9A9A.toInt())
                setPadding(dp(10), dp(3), dp(10), dp(3))
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                ).apply { bottomMargin = dp(6) }
            }
            titleCol.addView(pill)
            titleCol.addView(TextView(ctx).apply {
                text = title
                textSize = 15f
                setTypeface(typeface, Typeface.BOLD)
                setTextColor(ctx.getColor(R.color.text_primary))
            })
            titleCol.addView(TextView(ctx).apply {
                text = status
                textSize = 12f
                setTextColor(ctx.getColor(R.color.text_secondary))
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    ViewGroup.LayoutParams.WRAP_CONTENT,
                ).apply { topMargin = dp(2) }
            })
            topRow.addView(titleCol)

            if (hasSwitch) {
                topRow.addView(MaterialSwitch(ctx).apply {
                    isChecked = checked
                    setOnCheckedChangeListener { _, isChecked ->
                        pill.text = if (isChecked) "Вкл" else "Выкл"
                        pill.setBackgroundResource(if (isChecked) R.drawable.bg_mono_pill_light else R.drawable.bg_mono_pill_dark)
                        pill.setTextColor(if (isChecked) 0xFF121212.toInt() else 0xFF9A9A9A.toInt())
                        onToggle?.invoke(isChecked)
                        // Re-apply policy live for AI/DPI switches when running.
                        if (BypassVpnService.state.value is TunnelState.Connected) {
                            val updated = settingsStore.load()
                            runCatching { Core.setPolicyJSON(updated.buildPolicyJson(Core.getPolicyJSON(updated.routingMode))) }
                        }
                    }
                })
            }
            card.addView(topRow)

            // Divider + "Настроить ›" footer
            card.addView(View(ctx).apply {
                setBackgroundColor(0x16FFFFFF)
                layoutParams = LinearLayout.LayoutParams(
                    ViewGroup.LayoutParams.MATCH_PARENT,
                    dp(1),
                ).apply {
                    topMargin = dp(10)
                    bottomMargin = dp(8)
                }
            })

            val footer = LinearLayout(ctx).apply {
                orientation = LinearLayout.HORIZONTAL
                gravity = Gravity.CENTER_VERTICAL
            }
            footer.addView(TextView(ctx).apply {
                text = "Настроить"
                textSize = 13f
                setTypeface(typeface, Typeface.BOLD)
                setTextColor(ctx.getColor(R.color.text_primary))
                layoutParams = LinearLayout.LayoutParams(0, ViewGroup.LayoutParams.WRAP_CONTENT, 1f)
            })
            footer.addView(ImageView(ctx).apply {
                setImageResource(R.drawable.ic_chevron_right)
                layoutParams = LinearLayout.LayoutParams(dp(18), dp(18))
            })
            card.addView(footer)

            container.addView(card)
        }

        // 1. ИИ-фикс
        val aiDnsLabel = when {
            !s.enableAi -> "Выключен"
            s.aiDnsMode == "manual" && s.aiDnsProvider.isNotBlank() -> "Вкл • DNS: ${s.aiDnsProvider}"
            else -> "Вкл • Умный DNS: авто (${s.effectiveAiDomains().size} доменов)"
        }
        addCard(
            title = "ИИ-фикс",
            status = aiDnsLabel,
            hasSwitch = true,
            checked = s.enableAi,
            onToggle = { on -> settingsStore.save(settingsStore.load().copy(enableAi = on)) },
            onConfigure = {
                startActivity(ModuleSettingsActivity.createIntent(ctx, ModuleSettingsActivity.MODE_AI))
            },
        )

        // 2. YouTube и Discord
        val netKey = DpiNetworkCache.currentNetworkKey(ctx)
        val ytCached = DpiNetworkCache.getStrategy(settingsStore, netKey, "youtube")
        val dpiStatus = when {
            !s.enableDpi && ytCached.isBlank() -> "Выкл • трафик идёт через AWG"
            ytCached.isNotBlank() -> "Авто-кэш: $ytCached"
            else -> "Стратегия: ${s.dpiPresetOrArgs}"
        }
        addCard(
            title = "YouTube и Discord",
            status = dpiStatus,
            hasSwitch = true,
            checked = s.enableDpi,
            onToggle = { on -> settingsStore.save(settingsStore.load().copy(enableDpi = on)) },
            onConfigure = {
                startActivity(ModuleSettingsActivity.createIntent(ctx, ModuleSettingsActivity.MODE_DPI))
            },
        )

        // 3. AmneziaWG (VPN)
        val prof = profileStore.selectedProfile()
        val awgStatus = when {
            !s.enableAwg -> "Выключен"
            prof != null -> "${if (s.awgAutoSelect) "Авто" else "Вручную"} • ${prof.displayName()}"
            else -> "Профиль не выбран"
        }
        addCard(
            title = "AmneziaWG (VPN)",
            status = awgStatus,
            hasSwitch = true,
            checked = s.enableAwg,
            onToggle = { on -> settingsStore.save(settingsStore.load().copy(enableAwg = on)) },
            onConfigure = {
                startActivity(ModuleSettingsActivity.createIntent(ctx, ModuleSettingsActivity.MODE_AWG))
            },
        )

        // 4. Telegram (tg-ws-proxy)
        val tgStatus = when {
            !s.enableTgws -> "Выкл • работает отдельно от VPN"
            s.tgwsCfWorkers.isNotBlank() -> "Вкл • ${s.tgwsAddr} + CF Worker"
            else -> "Вкл • ${s.tgwsAddr}"
        }
        addCard(
            title = "Telegram (tg-ws-proxy)",
            status = tgStatus,
            hasSwitch = true,
            checked = s.enableTgws,
            onToggle = { on -> settingsStore.save(settingsStore.load().copy(enableTgws = on)) },
            onConfigure = {
                startActivity(ModuleSettingsActivity.createIntent(ctx, ModuleSettingsActivity.MODE_TG))
            },
        )

        // 5. DNS (DoH)
        val dohStatus = if (s.enableDoh) {
            when {
                s.dohEndpoints.contains("quad9") -> "Вкл • Quad9"
                s.dohEndpoints.contains("dns.google") && !s.dohEndpoints.contains("1.1.1.1") -> "Вкл • Google DoH"
                else -> "Вкл • Cloudflare + Google"
            }
        } else {
            "Выключен"
        }
        addCard(
            title = "DNS (DoH)",
            status = dohStatus,
            hasSwitch = true,
            checked = s.enableDoh,
            onToggle = { on -> settingsStore.save(settingsStore.load().copy(enableDoh = on)) },
            onConfigure = {
                startActivity(ModuleSettingsActivity.createIntent(ctx, ModuleSettingsActivity.MODE_DOH))
            },
        )

        // 6. Списки (Ч/Б) — no toggle, opens full-screen SiteListsActivity
        val listMode = if (s.filterMode == "whitelist") "Белый список" else "Чёрный список (*.ru)"
        val listCount = if (s.filterMode == "whitelist") {
            s.parsedWhitelistApps().size
        } else {
            s.parsedBlacklistApps().size
        }
        val lanLabel = if (s.bypassLan) "LAN: мимо VPN" else "LAN: в туннель"
        val filterStatus = buildString {
            append(listMode)
            if (listCount > 0) append(" • прилож.: $listCount")
            append(" • ")
            append(lanLabel)
        }
        addCard(
            title = "Списки (Ч/Б)",
            status = filterStatus,
            hasSwitch = false,
            checked = false,
            onConfigure = {
                startActivity(SiteListsActivity.createIntent(ctx, SiteListsActivity.MODE_FILTER))
            },
        )
    }

    override fun onDestroyView() {
        super.onDestroyView()
        _binding = null
    }
}
