package dev.bypasstunnel.app

import android.content.Context
import android.net.Uri
import android.provider.OpenableColumns
import core.Core
import org.json.JSONArray
import org.json.JSONObject
import java.io.File
import java.io.OutputStream
import java.util.zip.ZipEntry
import java.util.zip.ZipFile
import java.util.zip.ZipOutputStream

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

    fun summaryLine(): String = ""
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

    fun importFromAsset(context: Context, assetName: String, destName: String = assetName): List<AwgProfile> {
        val dest = File(profilesDir, destName)
        context.assets.open(assetName).use { input ->
            dest.outputStream().use { output -> input.copyTo(output) }
        }
        val loaded = if (destName.endsWith(".zip", ignoreCase = true)) {
            filterZipToStandardDns(dest)
            parseZip(dest)
        } else {
            listOf(parseConf(dest))
        }
        if (loaded.isNotEmpty() && selectedProfileId() == null) {
            selectProfile(loaded.first())
        }
        return loaded
    }

    private fun filterZipToStandardDns(zipFile: File) {
        val tmp = File(zipFile.parentFile ?: profilesDir, "${zipFile.name}.dnsfilter.tmp")
        var kept = 0
        try {
            ZipFile(zipFile).use { zip ->
                ZipOutputStream(tmp.outputStream().buffered()).use { out ->
                    val entries = zip.entries()
                    while (entries.hasMoreElements()) {
                        val entry = entries.nextElement()
                        if (entry.isDirectory || !entry.name.endsWith(".conf", ignoreCase = true)) continue
                        val raw = zip.getInputStream(entry).readBytes()
                        val text = raw.decodeToString()
                        if (hasStandardDns(text)) {
                            out.putNextEntry(ZipEntry(entry.name))
                            out.write(raw)
                            out.closeEntry()
                            kept++
                        }
                    }
                }
            }
            if (kept > 0) {
                if (!tmp.renameTo(zipFile)) {
                    tmp.copyTo(zipFile, overwrite = true)
                    tmp.delete()
                }
            } else {
                tmp.delete()
            }
        } catch (_: Exception) {
            tmp.delete()
        }
    }

    private fun hasStandardDns(confText: String): Boolean {
        for (line in confText.lineSequence()) {
            val trimmed = line.trim()
            if (trimmed.startsWith("DNS", ignoreCase = true) && trimmed.contains('=')) {
                val value = trimmed.substringAfter('=').trim()
                return value.contains("1.1.1.1") || value.contains("8.8.8.8")
            }
        }
        return false
    }

    fun saveGeneratedConf(name: String, content: String): AwgProfile {
        val safeName = name.replace(Regex("[^A-Za-z0-9._-]"), "_")
        val dest = File(profilesDir, safeName)
        dest.writeText(content)
        val profile = parseConf(dest)
        selectProfile(profile)
        return profile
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

    fun readRawConfig(profile: AwgProfile): String {
        val file = File(profile.sourcePath)
        if (!file.exists()) error("Файл профиля не найден")
        if (!profile.isZip) return file.readText()

        ZipFile(file).use { zip ->
            val entry = findZipEntry(zip, profile.name)
                ?: error("Профиль «${profile.displayName()}» не найден в архиве")
            return zip.getInputStream(entry).bufferedReader().use { it.readText() }
        }
    }

    /**
     * Renames and/or updates the raw .conf content of a profile (standalone or inside a .zip).
     * Throws with a user-readable message if the name collides or the config fails validation.
     */
    fun updateProfile(
        profile: AwgProfile,
        newDisplayName: String,
        newContent: String? = null,
    ): AwgProfile {
        val cleanedName = normalizeConfName(newDisplayName)
        val rawContent = newContent ?: readRawConfig(profile)
        // Validate syntax via Go core before writing anything to disk.
        val parsedJson = Core.parseAwgConfigJSON(cleanedName, rawContent)
        val wasSelected = selectedProfileId() == profileId(profile)

        val file = File(profile.sourcePath)
        if (!file.exists()) error("Файл профиля не найден")

        val updated: AwgProfile = if (!profile.isZip) {
            val dest = File(file.parentFile ?: profilesDir, cleanedName)
            if (dest.absolutePath != file.absolutePath && dest.exists()) {
                error("Профиль «${cleanedName.removeSuffix(".conf")}» уже существует")
            }
            dest.writeText(rawContent)
            if (dest.absolutePath != file.absolutePath) {
                file.delete()
            }
            fromJson(dest.absolutePath, isZip = false, obj = JSONObject(parsedJson))
        } else {
            val newEntryName = rewriteZip(
                zipFile = file,
                targetName = profile.name,
                newBaseName = cleanedName,
                newContent = rawContent,
                deleteEntry = false,
            ) ?: error("Профиль «${profile.displayName()}» не найден в архиве")

            val reloaded = parseZip(file)
            reloaded.firstOrNull {
                it.name == newEntryName || it.name == cleanedName || it.name.substringAfterLast('/') == cleanedName
            } ?: fromJson(file.absolutePath, isZip = true, obj = JSONObject(parsedJson))
        }

        if (wasSelected) {
            selectProfile(updated)
        }
        return updated
    }

    fun deleteProfile(profile: AwgProfile): Boolean {
        val file = File(profile.sourcePath)
        if (!file.exists()) return false
        val wasSelected = selectedProfileId() == profileId(profile)

        if (!profile.isZip) {
            file.delete()
        } else {
            val remainingConfs = rewriteZip(
                zipFile = file,
                targetName = profile.name,
                newBaseName = null,
                newContent = null,
                deleteEntry = true,
            )
            if (remainingConfs == null) return false
            val hasConfs = runCatching { parseZip(file).isNotEmpty() }.getOrDefault(false)
            if (!hasConfs) {
                file.delete()
            }
        }

        if (wasSelected) {
            val next = listAll().firstOrNull()
            if (next != null) {
                selectProfile(next)
            } else {
                prefs.edit().remove(KEY_SELECTED).apply()
            }
        }
        return true
    }

    /**
     * Deletes multiple profiles in a single pass, rewriting each affected .zip archive at most once.
     */
    fun deleteProfiles(profiles: List<AwgProfile>): Int {
        if (profiles.isEmpty()) return 0
        val currentSelected = selectedProfileId()
        val deletedIds = profiles.map { profileId(it) }.toSet()
        var deletedCount = 0

        val (zipProfiles, confProfiles) = profiles.partition { it.isZip }

        for (p in confProfiles) {
            val file = File(p.sourcePath)
            if (file.exists() && file.delete()) {
                deletedCount++
            }
        }

        val byZip = zipProfiles.groupBy { it.sourcePath }
        for ((zipPath, items) in byZip) {
            val zipFile = File(zipPath)
            if (!zipFile.exists()) continue
            val targetNames = items.map { it.name }.toSet()
            val removed = deleteZipEntries(zipFile, targetNames)
            deletedCount += removed
            val hasConfs = runCatching { parseZip(zipFile).isNotEmpty() }.getOrDefault(false)
            if (!hasConfs) {
                zipFile.delete()
            }
        }

        if (currentSelected != null && currentSelected in deletedIds) {
            val next = listAll().firstOrNull()
            if (next != null) {
                selectProfile(next)
            } else {
                prefs.edit().remove(KEY_SELECTED).apply()
            }
        }
        return deletedCount
    }

    /**
     * Writes 1 profile as raw .conf bytes, or >1 profiles as a .zip archive with unique entry names.
     */
    fun exportProfiles(profiles: List<AwgProfile>, output: OutputStream) {
        if (profiles.isEmpty()) error("Нет выбранных профилей для экспорта")
        if (profiles.size == 1) {
            output.write(readRawConfig(profiles.first()).toByteArray())
            output.flush()
            return
        }

        val usedNames = mutableSetOf<String>()
        ZipOutputStream(output.buffered()).use { zos ->
            for (p in profiles) {
                val base = p.displayName().replace(Regex("[/\\\\:*?\"<>|]"), "_").ifBlank { "profile" }
                var entryName = "$base.conf"
                var idx = 2
                while (!usedNames.add(entryName.lowercase())) {
                    entryName = "${base}_$idx.conf"
                    idx++
                }
                val content = runCatching { readRawConfig(p) }.getOrNull() ?: continue
                zos.putNextEntry(ZipEntry(entryName))
                zos.write(content.toByteArray())
                zos.closeEntry()
            }
        }
    }

    private fun deleteZipEntries(zipFile: File, targetNames: Set<String>): Int {
        val tmp = File(zipFile.parentFile ?: profilesDir, "${zipFile.name}.tmp")
        var removedCount = 0
        val writtenNames = mutableSetOf<String>()

        try {
            ZipFile(zipFile).use { zip ->
                val targetFullNames = mutableSetOf<String>()
                for (name in targetNames) {
                    findZipEntry(zip, name)?.let { targetFullNames.add(it.name) }
                }
                if (targetFullNames.isEmpty()) return 0

                ZipOutputStream(tmp.outputStream().buffered()).use { out ->
                    val entries = zip.entries()
                    while (entries.hasMoreElements()) {
                        val entry = entries.nextElement()
                        if (entry.name in targetFullNames) {
                            removedCount++
                            continue
                        }
                        if (writtenNames.add(entry.name)) {
                            out.putNextEntry(ZipEntry(entry.name))
                            if (!entry.isDirectory) {
                                zip.getInputStream(entry).use { it.copyTo(out) }
                            }
                            out.closeEntry()
                        }
                    }
                }
            }

            if (removedCount == 0) {
                tmp.delete()
                return 0
            }
            if (!tmp.renameTo(zipFile)) {
                tmp.copyTo(zipFile, overwrite = true)
                tmp.delete()
            }
            return removedCount
        } catch (e: Exception) {
            tmp.delete()
            throw e
        }
    }

    fun profileKey(profile: AwgProfile): String = profileId(profile)

    private fun normalizeConfName(input: String): String {
        val trimmed = input.trim().removeSuffix(".conf").trim()
        if (trimmed.isEmpty()) error("Введите название профиля")
        val safe = trimmed.replace(Regex("[/\\\\:*?\"<>|]"), "_").trim('.')
        if (safe.isEmpty()) error("Некорректное название профиля")
        return "$safe.conf"
    }

    private fun findZipEntry(zip: ZipFile, targetName: String): ZipEntry? {
        zip.getEntry(targetName)?.let { return it }
        val entries = zip.entries()
        while (entries.hasMoreElements()) {
            val e = entries.nextElement()
            if (!e.isDirectory && (e.name == targetName || e.name.substringAfterLast('/') == targetName)) {
                return e
            }
        }
        return null
    }

    /**
     * Rewrites a zip archive atomically to update, rename, or delete a single .conf entry.
     * Returns the resulting entry name (or "" when deleted), or null if the target wasn't found.
     */
    private fun rewriteZip(
        zipFile: File,
        targetName: String,
        newBaseName: String?,
        newContent: String?,
        deleteEntry: Boolean,
    ): String? {
        val tmp = File(zipFile.parentFile ?: profilesDir, "${zipFile.name}.tmp")
        var matched = false
        var resultingEntryName = ""
        val writtenNames = mutableSetOf<String>()

        try {
            ZipFile(zipFile).use { zip ->
                val targetEntry = findZipEntry(zip, targetName) ?: return null
                val targetFullName = targetEntry.name

                if (!deleteEntry && newBaseName != null) {
                    val dir = if (targetFullName.contains('/')) targetFullName.substringBeforeLast('/') + "/" else ""
                    val candidate = dir + newBaseName
                    val existsOther = candidate != targetFullName && zip.getEntry(candidate) != null
                    if (existsOther) {
                        error("Профиль «${newBaseName.removeSuffix(".conf")}» уже существует в архиве")
                    }
                    resultingEntryName = candidate
                }

                ZipOutputStream(tmp.outputStream().buffered()).use { out ->
                    val entries = zip.entries()
                    while (entries.hasMoreElements()) {
                        val entry = entries.nextElement()
                        if (entry.name == targetFullName) {
                            matched = true
                            if (deleteEntry) continue
                            val outName = resultingEntryName.ifEmpty { entry.name }
                            if (writtenNames.add(outName)) {
                                out.putNextEntry(ZipEntry(outName))
                                val bytes = (newContent ?: zip.getInputStream(entry).readBytes().decodeToString()).toByteArray()
                                out.write(bytes)
                                out.closeEntry()
                            }
                        } else if (writtenNames.add(entry.name)) {
                            out.putNextEntry(ZipEntry(entry.name))
                            if (!entry.isDirectory) {
                                zip.getInputStream(entry).use { it.copyTo(out) }
                            }
                            out.closeEntry()
                        }
                    }
                }
            }

            if (!matched) {
                tmp.delete()
                return null
            }
            if (!tmp.renameTo(zipFile)) {
                tmp.copyTo(zipFile, overwrite = true)
                tmp.delete()
            }
            return resultingEntryName
        } catch (e: Exception) {
            tmp.delete()
            throw e
        }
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
