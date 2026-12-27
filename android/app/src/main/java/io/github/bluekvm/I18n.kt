package io.github.bluekvm

import android.content.Context
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.setValue
import org.json.JSONObject

/** The desktop app reads the same UTF-8 catalogs. English message keys are the fallback. */
internal data class AppLanguage(val code: String, val label: String, val flag: String)

internal val appLanguages = listOf(
    AppLanguage("en", "English", "us"),
    AppLanguage("de", "Deutsch", "de"),
    AppLanguage("es", "Español", "es"),
    AppLanguage("fr", "Français", "fr"),
    AppLanguage("it", "Italiano", "it"),
    AppLanguage("pt", "Português", "br"),
    AppLanguage("ru", "Русский", "ru"),
    AppLanguage("tr", "Türkçe", "tr"),
    AppLanguage("zh", "简体中文", "cn"),
    AppLanguage("ja", "日本語", "jp"),
    AppLanguage("ko", "한국어", "kr"),
)

internal fun languageFor(code: String?) = appLanguages.firstOrNull { it.code == code } ?: appLanguages.first()

private var messages by mutableStateOf<Map<String, String>>(emptyMap())

internal fun loadLanguage(context: Context, code: String) {
    val selected = languageFor(code)
    messages = if (selected.code == "en") emptyMap() else {
        val json = context.assets.open("${selected.code}.json").bufferedReader().use { JSONObject(it.readText()) }
        json.keys().asSequence().associateWith { json.getString(it) }
    }
}

private val field = Regex("""\{(\d+)\}""")

/** Interpolate once, even when device names contain braces. */
internal fun tr(key: String, vararg values: Any?): String {
    val label = messages[key] ?: key
    if (values.isEmpty()) return label
    return field.replace(label) { match ->
        val i = match.groupValues[1].toInt()
        if (i in values.indices) values[i].toString() else match.value
    }
}
