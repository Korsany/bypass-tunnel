package dev.bypasstunnel.app

import android.content.Context

/** Банки, маркетплейсы и сервисы, которые лучше пускать мимо туннеля. */
private val knownRussianApps = setOf(
    "com.idamob.tinkoff.android", "com.wildberries.ru", "com.avito.android", "com.vkontakte.android",
    "com.vk.vkvideo", "com.yandex.browser", "com.yandex.bank",
)

/** Установленные из списка плюс все сторонние пакеты «ru.*». Возвращает пакет и название. */
fun installedRussianApps(context: Context): List<Pair<String, String>> {
    val pm = context.packageManager
    return pm.getInstalledApplications(0)
        .filter { it.packageName != context.packageName }
        .filter { it.packageName.startsWith("ru.") || it.packageName in knownRussianApps }
        .filter { pm.getLaunchIntentForPackage(it.packageName) != null }
        .map { it.packageName to pm.getApplicationLabel(it).toString() }
        .sortedBy { it.second.lowercase() }
}
