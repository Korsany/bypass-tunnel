package dev.bypasstunnel.app

import android.content.Context
import android.net.Uri
import core.Core
import org.json.JSONArray
import org.json.JSONObject
import java.io.ByteArrayOutputStream
import java.io.File
import java.util.zip.ZipEntry
import java.util.zip.ZipInputStream
import java.util.zip.ZipOutputStream

data class BackupSummary(
    val prefKeys: Int,
    val profileFiles: Int,
)

object BackupManager {
    private const val BACKUP_JSON_ENTRY = "backup.json"
    private const val PROFILES_PREFIX = "profiles/"
    private const val KEY_SELECTED_PROFILE = "selected_profile"

    private val PREF_NAMES = listOf(
        "bypass_tunnel_settings",
        "bypass_tunnel_prefs",
        "fruit_ninja_save",
    )

    fun exportToUri(context: Context, uri: Uri): BackupSummary {
        val profilesDir = File(context.filesDir, "profiles")
        val prefsJson = JSONObject()
        var totalKeys = 0

        for (name in PREF_NAMES) {
            val sp = context.getSharedPreferences(name, Context.MODE_PRIVATE)
            val all = sp.all
            val obj = JSONObject()
            for ((k, v) in all) {
                if (v == null) continue
                val encoded = encodePrefValue(v) ?: continue
                obj.put(k, encoded)
                totalKeys++
            }
            prefsJson.put(name, obj)
        }

        val manifest = JSONObject().apply {
            put("version", 1)
            put("app", "dev.bypasstunnel.app")
            put("exported_at", System.currentTimeMillis())
            put("prefs", prefsJson)
        }

        val profileFiles = profilesDir.listFiles()
            ?.filter { it.isFile }
            ?.sortedBy { it.name }
            .orEmpty()

        val outStream = context.contentResolver.openOutputStream(uri)
            ?: error("Не удалось открыть файл для записи")

        outStream.use { rawOut ->
            ZipOutputStream(rawOut.buffered()).use { zip ->
                zip.putNextEntry(ZipEntry(BACKUP_JSON_ENTRY))
                zip.write(manifest.toString().toByteArray(Charsets.UTF_8))
                zip.closeEntry()

                for (file in profileFiles) {
                    zip.putNextEntry(ZipEntry(PROFILES_PREFIX + file.name))
                    file.inputStream().buffered().use { it.copyTo(zip) }
                    zip.closeEntry()
                }
            }
        }
        return BackupSummary(prefKeys = totalKeys, profileFiles = profileFiles.size)
    }

    fun importFromUri(context: Context, uri: Uri): BackupSummary {
        val inStream = context.contentResolver.openInputStream(uri)
            ?: error("Не удалось прочитать файл резервной копии")

        var manifestBytes: ByteArray? = null
        val importedProfiles = linkedMapOf<String, ByteArray>()

        inStream.use { rawIn ->
            ZipInputStream(rawIn.buffered()).use { zip ->
                while (true) {
                    val entry = zip.nextEntry ?: break
                    try {
                        if (entry.isDirectory) continue
                        val name = entry.name
                        when {
                            name == BACKUP_JSON_ENTRY -> {
                                manifestBytes = readEntryBytes(zip)
                            }
                            name.startsWith(PROFILES_PREFIX) -> {
                                val fileName = name.removePrefix(PROFILES_PREFIX)
                                // Guard against nested or traversal paths.
                                if (fileName.isNotBlank() && !fileName.contains('/') && !fileName.contains('\\') && fileName != ".." && fileName != ".") {
                                    importedProfiles[fileName] = readEntryBytes(zip)
                                }
                            }
                        }
                    } finally {
                        zip.closeEntry()
                    }
                }
            }
        }

        val rawManifest = manifestBytes ?: error("В архиве не найден backup.json")
        val manifest = JSONObject(rawManifest.toString(Charsets.UTF_8))
        val prefsJson = manifest.optJSONObject("prefs") ?: error("Повреждён backup.json: нет раздела prefs")

        // Write profiles first (safely into filesDir/profiles).
        val profilesDir = File(context.filesDir, "profiles").apply { mkdirs() }
        val canonicalRoot = profilesDir.canonicalPath + File.separator
        if (importedProfiles.isNotEmpty()) {
            profilesDir.listFiles()?.forEach { if (it.isFile) it.delete() }
            for ((fileName, bytes) in importedProfiles) {
                val dest = File(profilesDir, fileName)
                if (!dest.canonicalPath.startsWith(canonicalRoot)) continue
                dest.writeBytes(bytes)
            }
        }

        // Restore all SharedPreferences atomically with original value types.
        var restoredKeys = 0
        for (prefName in PREF_NAMES) {
            val section = prefsJson.optJSONObject(prefName) ?: continue
            val editor = context.getSharedPreferences(prefName, Context.MODE_PRIVATE).edit()
            editor.clear()
            val keys = section.keys()
            while (keys.hasNext()) {
                val key = keys.next()
                val entry = section.optJSONObject(key) ?: continue
                if (putPrefValue(editor, prefName, key, entry, profilesDir)) {
                    restoredKeys++
                }
            }
            editor.commit()
        }

        // Apply restored routing policy immediately to running Go core (if any).
        runCatching {
            val settings = SettingsStore(context).load()
            val base = Core.getPolicyJSON(settings.routingMode)
            Core.setPolicyJSON(settings.buildPolicyJson(base))
        }

        return BackupSummary(prefKeys = restoredKeys, profileFiles = importedProfiles.size)
    }

    private fun readEntryBytes(zip: ZipInputStream): ByteArray {
        val out = ByteArrayOutputStream()
        val buf = ByteArray(8192)
        while (true) {
            val n = zip.read(buf)
            if (n <= 0) break
            out.write(buf, 0, n)
        }
        return out.toByteArray()
    }

    private fun encodePrefValue(value: Any): JSONObject? = when (value) {
        is String -> JSONObject().put("t", "s").put("v", value)
        is Boolean -> JSONObject().put("t", "b").put("v", value)
        is Int -> JSONObject().put("t", "i").put("v", value)
        is Long -> JSONObject().put("t", "l").put("v", value)
        is Float -> JSONObject().put("t", "f").put("v", value.toDouble())
        is Set<*> -> JSONObject().put("t", "ss").put("v", JSONArray(value.filterIsInstance<String>()))
        else -> null
    }

    private fun putPrefValue(
        editor: android.content.SharedPreferences.Editor,
        prefName: String,
        key: String,
        entry: JSONObject,
        profilesDir: File,
    ): Boolean {
        return when (entry.optString("t")) {
            "s" -> {
                var value = entry.optString("v", "")
                // Rewrite selected_profile sourcePath to this device's filesDir/profiles.
                if (prefName == "bypass_tunnel_prefs" && key == KEY_SELECTED_PROFILE && value.contains("::")) {
                    val pathPart = value.substringBeforeLast("::")
                    val namePart = value.substringAfterLast("::")
                    val fileName = File(pathPart).name
                    if (fileName.isNotBlank()) {
                        value = "${File(profilesDir, fileName).absolutePath}::$namePart"
                    }
                }
                editor.putString(key, value)
                true
            }
            "b" -> {
                editor.putBoolean(key, entry.optBoolean("v"))
                true
            }
            "i" -> {
                editor.putInt(key, entry.optInt("v"))
                true
            }
            "l" -> {
                editor.putLong(key, entry.optLong("v"))
                true
            }
            "f" -> {
                editor.putFloat(key, entry.optDouble("v").toFloat())
                true
            }
            "ss" -> {
                val arr = entry.optJSONArray("v") ?: JSONArray()
                val set = linkedSetOf<String>()
                for (i in 0 until arr.length()) {
                    set.add(arr.optString(i))
                }
                editor.putStringSet(key, set)
                true
            }
            else -> false
        }
    }
}
