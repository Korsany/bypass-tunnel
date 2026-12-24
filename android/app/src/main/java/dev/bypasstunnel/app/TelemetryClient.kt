package dev.bypasstunnel.app

import android.content.Context
import android.os.Build
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.launch
import org.json.JSONObject
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest
import java.util.Locale
import java.util.UUID

/**
 * Anonymous, cached telemetry + feedback sender.
 * Never transmits IPs, user domains, custom flags, WG keys, CF workers, or PII.
 */
object TelemetryClient {
    private val baseUrl: String get() = BuildConfig.STATS_BASE.trimEnd('/')
    private val pingPath: String get() = BuildConfig.STATS_P
    private val feedbackPath: String get() = BuildConfig.STATS_F
    private const val PREFS = "bypass_tunnel_telemetry"
    private const val KEY_INSTALL_ID = "install_id"
    private const val KEY_LAST_SENT_MS = "last_sent_ms"
    private const val KEY_LAST_HASH = "last_hash"
    private const val MIN_INTERVAL_MS = 6 * 60 * 60 * 1000L

    private val KNOWN_PRESETS = setOf(
        "general_alt12", "general_alt11", "general_alt10",
        "general_alt8", "general_alt6", "general_alt2",
        "general", "auto_fallback", "direct",
    )

    private val bgScope = CoroutineScope(SupervisorJob() + Dispatchers.IO)

    fun installId(context: Context): String {
        val sp = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val existing = sp.getString(KEY_INSTALL_ID, null)
        if (!existing.isNullOrBlank()) return existing
        val created = UUID.randomUUID().toString()
        sp.edit().putString(KEY_INSTALL_ID, created).apply()
        return created
    }

    /** Sends cached anonymous settings snapshot only when configured and >6h passed or changed. */
    fun pingAsync(context: Context) {
        if (baseUrl.isBlank() || pingPath.isBlank()) return
        val appCtx = context.applicationContext
        bgScope.launch {
            runCatching {
                val sp = appCtx.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
                val s = SettingsStore(appCtx).load()
                val preset = s.dpiPresetOrArgs.trim().let { if (it in KNOWN_PRESETS) it else "custom" }
                val device = "${Build.MANUFACTURER.orEmpty().trim()} ${Build.MODEL.orEmpty().trim()}"
                    .trim()
                    .take(48)
                val payload = JSONObject().apply {
                    put("install_id", installId(appCtx))
                    put("app_version", UpdateChecker.currentVersion(appCtx))
                    put("android_sdk", Build.VERSION.SDK_INT)
                    put("android_rel", Build.VERSION.RELEASE.orEmpty().take(16))
                    put("device", device)
                    put("lang", Locale.getDefault().language.orEmpty().take(8))
                    put("routing_mode", s.routingMode)
                    put("filter_mode", s.filterMode)
                    put("enable_awg", s.enableAwg)
                    put("awg_auto", s.awgAutoSelect)
                    put("enable_doh", s.enableDoh)
                    put("enable_dpi", s.enableDpi)
                    put("enable_tgws", s.enableTgws)
                    put("dpi_preset", preset)
                    put("bl_apps_cnt", s.parsedBlacklistApps().size)
                    put("wl_apps_cnt", s.parsedWhitelistApps().size)
                    put("ai_apps_cnt", s.parsedAiApps().size)
                }
                val raw = payload.toString()
                val hash = sha256Short(raw)
                val now = System.currentTimeMillis()
                val lastMs = sp.getLong(KEY_LAST_SENT_MS, 0L)
                val lastHash = sp.getString(KEY_LAST_HASH, "")
                if (hash == lastHash && (now - lastMs) < MIN_INTERVAL_MS) return@runCatching

                val code = postJson("$baseUrl$pingPath", raw)
                if (code in 200..299) {
                    sp.edit()
                        .putLong(KEY_LAST_SENT_MS, now)
                        .putString(KEY_LAST_HASH, hash)
                        .apply()
                }
            }
        }
    }

    fun sendFeedback(
        context: Context,
        kind: String,
        rating: Int,
        message: String,
    ): Result<Unit> = runCatching {
        if (baseUrl.isBlank() || feedbackPath.isBlank()) error("Сервер отзывов не настроен")
        val payload = JSONObject().apply {
            put("install_id", installId(context))
            put("app_version", UpdateChecker.currentVersion(context))
            put("kind", kind)
            put("rating", rating.coerceIn(0, 5))
            put("message", message.trim().take(2000))
        }.toString()
        val code = postJson("$baseUrl$feedbackPath", payload)
        if (code !in 200..299) error("HTTP $code")
    }

    private fun postJson(url: String, jsonBody: String): Int {
        val conn = (URL(url).openConnection() as HttpURLConnection).apply {
            requestMethod = "POST"
            doOutput = true
            connectTimeout = 6000
            readTimeout = 6000
            setRequestProperty("Content-Type", "application/json; charset=utf-8")
        }
        return try {
            val bytes = jsonBody.toByteArray(Charsets.UTF_8)
            conn.setFixedLengthStreamingMode(bytes.size)
            conn.outputStream.use { it.write(bytes) }
            conn.responseCode
        } finally {
            conn.disconnect()
        }
    }

    private fun sha256Short(s: String): String {
        val md = MessageDigest.getInstance("SHA-256").digest(s.toByteArray(Charsets.UTF_8))
        return md.take(8).joinToString("") { "%02x".format(it) }
    }
}
