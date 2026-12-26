package dev.bypasstunnel.app

import android.app.Activity
import android.content.Context
import android.content.Intent
import android.os.Build
import android.widget.ProgressBar
import android.widget.LinearLayout
import android.widget.TextView
import android.widget.Toast
import androidx.core.content.FileProvider
import com.google.android.material.dialog.MaterialAlertDialogBuilder
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.launch
import kotlinx.coroutines.withContext
import org.json.JSONObject
import java.io.File
import java.net.HttpURLConnection
import java.net.URL
import java.security.MessageDigest

data class ReleaseInfo(
    val version: String,
    val notes: String,
    val apkUrl: String,
    val apkSize: Long,
    val sha256: String = "",
    val isRebuild: Boolean = false,
)

object UpdateChecker {
    private const val RELEASES_API = "https://api.github.com/repos/Korsany/bypass-tunnel/releases/latest"
    private const val PREFS = "bypass_tunnel_update"
    private const val KEY_LAST_CHECK = "last_check_ms"
    private const val KEY_CACHED_SHA_META = "cached_sha_meta"
    private const val KEY_CACHED_SHA_VAL = "cached_sha_val"
    private const val CHECK_INTERVAL_MS = 2 * 60 * 1000L

    @Volatile
    var availableUpdate: ReleaseInfo? = null
        private set

    fun currentVersion(context: Context): String {
        return runCatching {
            val pi = context.packageManager.getPackageInfo(context.packageName, 0)
            pi.versionName.orEmpty()
        }.getOrDefault("0.0.0")
    }

    fun checkAuto(
        activity: Activity,
        scope: CoroutineScope,
        onFinished: ((hasUpdate: Boolean) -> Unit)? = null,
    ) {
        val prefs = activity.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
        val now = System.currentTimeMillis()
        val cached = availableUpdate
        if (cached != null) {
            showUpdateDialog(activity, scope, cached)
            onFinished?.invoke(true)
            return
        }
        if (now - prefs.getLong(KEY_LAST_CHECK, 0L) < CHECK_INTERVAL_MS) {
            onFinished?.invoke(false)
            return
        }
        prefs.edit().putLong(KEY_LAST_CHECK, now).apply()
        check(activity, scope, silent = true, onFinished = onFinished)
    }

    fun cleanupStaleCache(context: Context) {
        runCatching {
            File(context.cacheDir, "updates").deleteRecursively()
            File(context.filesDir, "ai_chats").deleteRecursively()
            File(context.cacheDir, "WebView").deleteRecursively()
            File(context.cacheDir, "org.chromium.android_webview").deleteRecursively()
            val webViewDir = File(context.applicationInfo.dataDir, "app_webview")
            if (webViewDir.isDirectory) {
                File(webViewDir, "Default/Cache").deleteRecursively()
                File(webViewDir, "Default/Code Cache").deleteRecursively()
                File(webViewDir, "Default/GPUCache").deleteRecursively()
                File(webViewDir, "Default/DawnGraphiteCache").deleteRecursively()
                File(webViewDir, "Default/DawnWebGPUCache").deleteRecursively()
                File(webViewDir, "Default/Service Worker").deleteRecursively()
            }
        }
    }

    fun check(
        activity: Activity,
        scope: CoroutineScope,
        silent: Boolean = false,
        onFinished: ((hasUpdate: Boolean) -> Unit)? = null,
    ) {
        val appCtx = activity.applicationContext
        scope.launch {
            val res = withContext(Dispatchers.IO) { fetchLatest(appCtx, currentVersion(appCtx)) }
            if (activity.isFinishing || activity.isDestroyed) return@launch
            res.onSuccess { info ->
                availableUpdate = info
                if (info == null) {
                    withContext(Dispatchers.IO) { cleanupStaleCache(appCtx) }
                    if (!silent) {
                        Toast.makeText(activity, "Установлена последняя версия (${currentVersion(activity)})", Toast.LENGTH_SHORT).show()
                    }
                    onFinished?.invoke(false)
                } else {
                    showUpdateDialog(activity, scope, info)
                    onFinished?.invoke(true)
                }
            }.onFailure { err ->
                if (!silent) {
                    Toast.makeText(activity, "Не удалось проверить: ${err.message}", Toast.LENGTH_SHORT).show()
                }
                onFinished?.invoke(false)
            }
        }
    }

    fun promptDownload(activity: Activity, scope: CoroutineScope) {
        val info = availableUpdate
        if (info != null) {
            showUpdateDialog(activity, scope, info)
        } else {
            check(activity, scope, silent = false)
        }
    }

    private fun installedApkSha256(context: Context): String {
        return runCatching {
            val apk = File(context.applicationInfo.sourceDir)
            if (!apk.isFile) return ""
            val meta = "${apk.absolutePath}:${apk.length()}:${apk.lastModified()}"
            val sp = context.getSharedPreferences(PREFS, Context.MODE_PRIVATE)
            if (sp.getString(KEY_CACHED_SHA_META, null) == meta) {
                return sp.getString(KEY_CACHED_SHA_VAL, "").orEmpty()
            }
            val hex = sha256File(apk)
            sp.edit()
                .putString(KEY_CACHED_SHA_META, meta)
                .putString(KEY_CACHED_SHA_VAL, hex)
                .apply()
            hex
        }.getOrDefault("")
    }

    private fun sha256File(file: File): String {
        val md = MessageDigest.getInstance("SHA-256")
        file.inputStream().buffered().use { input ->
            val buf = ByteArray(16 * 1024)
            while (true) {
                val n = input.read(buf)
                if (n <= 0) break
                md.update(buf, 0, n)
            }
        }
        return md.digest().joinToString("") { "%02x".format(it) }
    }

    private fun fetchLatest(context: Context, installedVersion: String): Result<ReleaseInfo?> = runCatching {
        val conn = (URL(RELEASES_API).openConnection() as HttpURLConnection).apply {
            connectTimeout = 6000
            readTimeout = 6000
            setRequestProperty("Accept", "application/vnd.github+json")
            setRequestProperty("User-Agent", "BypassTunnel/$installedVersion")
        }
        try {
            val code = conn.responseCode
            if (code !in 200..299) error("HTTP $code")
            val json = JSONObject(conn.inputStream.bufferedReader().use { it.readText() })
            val tag = json.optString("tag_name").trim().removePrefix("v").removePrefix("V")
            if (tag.isBlank()) return@runCatching null

            val assets = json.optJSONArray("assets") ?: return@runCatching null
            var apkUrl = ""
            var apkSize = 0L
            var remoteSha = ""
            for (i in 0 until assets.length()) {
                val a = assets.getJSONObject(i)
                val name = a.optString("name")
                if (name.endsWith(".apk", ignoreCase = true)) {
                    apkUrl = a.optString("browser_download_url")
                    apkSize = a.optLong("size", 0L)
                    remoteSha = a.optString("digest")
                        .trim()
                        .removePrefix("sha256:")
                        .removePrefix("SHA256:")
                        .lowercase()
                    break
                }
            }
            if (apkUrl.isBlank()) return@runCatching null

            val verCmp = compareVersions(tag, installedVersion)
            val isRebuild = if (verCmp > 0) {
                false
            } else if (verCmp == 0 && remoteSha.length == 64) {
                val localSha = installedApkSha256(context)
                if (localSha.length == 64 && !remoteSha.equals(localSha, ignoreCase = true)) {
                    true
                } else {
                    return@runCatching null
                }
            } else {
                return@runCatching null
            }

            ReleaseInfo(
                version = tag,
                notes = json.optString("body").trim().take(1200),
                apkUrl = apkUrl,
                apkSize = apkSize,
                sha256 = remoteSha,
                isRebuild = isRebuild,
            )
        } finally {
            conn.disconnect()
        }
    }

    private fun compareVersions(remote: String, local: String): Int {
        val r = remote.split('.').map { it.takeWhile(Char::isDigit).toIntOrNull() ?: 0 }
        val l = local.split('.').map { it.takeWhile(Char::isDigit).toIntOrNull() ?: 0 }
        val n = maxOf(r.size, l.size)
        for (i in 0 until n) {
            val rv = r.getOrElse(i) { 0 }
            val lv = l.getOrElse(i) { 0 }
            if (rv != lv) return rv.compareTo(lv)
        }
        return 0
    }

    private fun showUpdateDialog(activity: Activity, scope: CoroutineScope, info: ReleaseInfo) {
        val sizeMb = if (info.apkSize > 0) " (${String.format("%.1f", info.apkSize / 1048576.0)} МБ)" else ""
        val body = buildString {
            if (info.isRebuild) {
                appendLine("Доступна обновлённая сборка v${info.version}$sizeMb")
                appendLine("Хеш APK отличается от установленного")
            } else {
                appendLine("Доступна версия v${info.version}$sizeMb")
                appendLine("Установлена: v${currentVersion(activity)}")
            }
            if (info.notes.isNotBlank()) {
                appendLine()
                append(info.notes)
            }
        }
        MaterialAlertDialogBuilder(activity)
            .setTitle("Обновление Bypass Tunnel")
            .setMessage(body)
            .setNegativeButton("Позже", null)
            .setPositiveButton("Скачать") { _, _ ->
                downloadAndInstall(activity, scope, info)
            }
            .show()
    }

    private fun downloadAndInstall(activity: Activity, scope: CoroutineScope, info: ReleaseInfo) {
        val pad = (20 * activity.resources.displayMetrics.density).toInt()
        val label = TextView(activity).apply {
            text = "Загрузка v${info.version}…"
            setTextColor(activity.getColor(R.color.text_primary))
        }
        val bar = ProgressBar(activity, null, android.R.attr.progressBarStyleHorizontal).apply {
            max = 100
            isIndeterminate = info.apkSize <= 0
        }
        val box = LinearLayout(activity).apply {
            orientation = LinearLayout.VERTICAL
            setPadding(pad, pad / 2, pad, pad / 2)
            addView(label)
            addView(bar)
        }
        val dlg = MaterialAlertDialogBuilder(activity)
            .setTitle("Скачивание обновления")
            .setView(box)
            .setCancelable(false)
            .create()
        dlg.show()

        scope.launch {
            val res = withContext(Dispatchers.IO) {
                runCatching {
                    val dir = File(activity.cacheDir, "updates").apply { mkdirs() }
                    dir.listFiles()?.forEach { it.delete() }
                    val outFile = File(dir, "BypassTunnel_v${info.version}.apk")
                    val conn = (URL(info.apkUrl).openConnection() as HttpURLConnection).apply {
                        instanceFollowRedirects = true
                        connectTimeout = 10_000
                        readTimeout = 30_000
                    }
                    try {
                        val total = if (conn.contentLengthLong > 0) conn.contentLengthLong else info.apkSize
                        var readTotal = 0L
                        var lastPct = -1
                        conn.inputStream.use { input ->
                            outFile.outputStream().use { output ->
                                val buf = ByteArray(16 * 1024)
                                while (true) {
                                    val n = input.read(buf)
                                    if (n <= 0) break
                                    output.write(buf, 0, n)
                                    readTotal += n
                                    if (total > 0) {
                                        val pct = ((readTotal * 100) / total).toInt().coerceIn(0, 100)
                                        if (pct != lastPct) {
                                            lastPct = pct
                                            withContext(Dispatchers.Main) {
                                                bar.isIndeterminate = false
                                                bar.progress = pct
                                                label.text = "Загрузка v${info.version}: $pct%"
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        if (outFile.length() < 1024 * 1024) error("Файл обновления повреждён")
                        if (info.sha256.length == 64 && !sha256File(outFile).equals(info.sha256, ignoreCase = true)) {
                            outFile.delete()
                            error("Хеш скачанного APK не совпал")
                        }
                        outFile
                    } finally {
                        conn.disconnect()
                    }
                }
            }
            dlg.dismiss()
            res.onSuccess { file ->
                launchInstaller(activity, file)
            }.onFailure { err ->
                Toast.makeText(activity, "Ошибка загрузки: ${err.message}", Toast.LENGTH_LONG).show()
            }
        }
    }

    private fun launchInstaller(activity: Activity, file: File) {
        val uri = FileProvider.getUriForFile(activity, "${activity.packageName}.fileprovider", file)
        val intent = Intent(Intent.ACTION_VIEW).apply {
            setDataAndType(uri, "application/vnd.android.package-archive")
            addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION or Intent.FLAG_ACTIVITY_NEW_TASK)
        }
        runCatching {
            activity.startActivity(intent)
        }.onFailure {
            val hint = if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
                "Разреши установку неизвестных приложений для Bypass Tunnel"
            } else {
                "Не удалось открыть установщик"
            }
            Toast.makeText(activity, hint, Toast.LENGTH_LONG).show()
        }
    }
}
