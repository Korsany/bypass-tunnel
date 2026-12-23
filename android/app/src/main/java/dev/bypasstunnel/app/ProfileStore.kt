package dev.bypasstunnel.app

import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import core.Core
import org.json.JSONArray
import org.json.JSONObject
import java.io.File

data class AwgProfile(
    val sourcePath: String,
    val isZip: Boolean,
    val name: String,
    val address: List<String>,
    val dns: List<String>,
    val mtu: Int,
    val endpoint: String,
    val routes: List<String>,
    val awgVersion: String = "AWG",
) {
    fun displayName(): String = name.removeSuffix(".conf")

    fun summaryLine(): String {
        val dnsStr = if (dns.isNotEmpty()) dns.joinToString(", ") else "auto"
        return "$awgVersion • $endpoint • DNS: $dnsStr"
    }
}

class ProfileStore(context: Context) {
    private val profilesDir = File(context.filesDir, "profiles").apply { mkdirs() }
    private val prefs = context.getSharedPreferences("bypass_tunnel_prefs", Context.MODE_PRIVATE)

    fun importFromUri(context: Context, uri: Uri): List<AwgProfile> {
        val displayName = resolveDisplayName(context, uri) ?: "imported.conf"
        val isZip = displayName.endsWith(".zip", ignoreCase = true)
        val safeName = displayName.replace(Regex("[^A-Za-z0-9._-]"), "_")
        val dest = File(profilesDir, safeName)

        context.contentResolver.openInputStream(uri)?.use { input ->
            dest.outputStream().use { output -> input.copyTo(output) }
        } ?: error("Не удалось прочитать файл $displayName")

        return try {
            val loaded = if (isZip) {
                parseZip(dest)
            } else {
                listOf(parseConf(dest))
            }
            if (loaded.isNotEmpty() && selectedProfileId() == null) {
                selectProfile(loaded.first())
            }
            loaded
        } catch (e: Exception) {
            dest.delete()
            throw e
        }
    }

    fun listAll(): List<AwgProfile> {
        val files = profilesDir.listFiles()?.sortedBy { it.name } ?: return emptyList()
        val result = mutableListOf<AwgProfile>()
        for (file in files) {
            runCatching {
                if (file.extension.equals("zip", ignoreCase = true)) {
                    result += parseZip(file)
                } else if (file.extension.equals("conf", ignoreCase = true)) {
                    result += parseConf(file)
                }
            }
        }
        return result
    }

    fun selectProfile(profile: AwgProfile) {
        prefs.edit().putString(KEY_SELECTED, profileId(profile)).apply()
    }

    fun selectedProfile(profiles: List<AwgProfile> = listAll()): AwgProfile? {
        val saved = selectedProfileId()
        return profiles.firstOrNull { profileId(it) == saved } ?: profiles.firstOrNull()
    }

    private fun selectedProfileId(): String? = prefs.getString(KEY_SELECTED, null)

    private fun profileId(profile: AwgProfile): String = "${profile.sourcePath}::${profile.name}"

    private fun parseZip(file: File): List<AwgProfile> {
        val json = Core.listProfilesFromZip(file.absolutePath)
        val arr = JSONArray(json)
        return buildList(arr.length()) {
            for (i in 0 until arr.length()) {
                add(fromJson(file.absolutePath, isZip = true, obj = arr.getJSONObject(i)))
            }
        }
    }

    private fun parseConf(file: File): AwgProfile {
        val text = file.readText()
        val json = Core.parseAwgConfigJSON(file.name, text)
        return fromJson(file.absolutePath, isZip = false, obj = JSONObject(json))
    }

    private fun fromJson(sourcePath: String, isZip: Boolean, obj: JSONObject): AwgProfile = AwgProfile(
        sourcePath = sourcePath,
        isZip = isZip,
        name = obj.getString("name"),
        address = obj.optStringList("address"),
        dns = obj.optStringList("dns"),
        mtu = obj.optInt("mtu", 0),
        endpoint = obj.getString("endpoint"),
        routes = obj.optStringList("routes"),
        awgVersion = obj.optString("awg_version", "AWG"),
    )

    private fun JSONObject.optStringList(key: String): List<String> {
        val arr = optJSONArray(key) ?: return emptyList()
        return buildList(arr.length()) {
            for (i in 0 until arr.length()) {
                val item = arr.optString(i)
                if (item.isNotBlank()) add(item)
            }
        }
    }

    private fun resolveDisplayName(context: Context, uri: Uri): String? {
        context.contentResolver.query(uri, arrayOf(OpenableColumns.DISPLAY_NAME), null, null, null)
            ?.use { cursor ->
                if (cursor.moveToFirst()) {
                    val idx = cursor.getColumnIndex(OpenableColumns.DISPLAY_NAME)
                    if (idx >= 0) return cursor.getString(idx)
                }
            }
        return uri.lastPathSegment
    }

    companion object {
        private const val KEY_SELECTED = "selected_profile"
    }
}
