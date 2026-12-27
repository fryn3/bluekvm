// Floating keyboard rows, key widths and visible labels.
package io.github.bluekvm.input

import io.github.bluekvm.hid.COMMAND
import io.github.bluekvm.hid.CONTROL
import io.github.bluekvm.hid.OPTION
import io.github.bluekvm.hid.SHIFT
import io.github.bluekvm.typer.GRAVE
import io.github.bluekvm.typer.ISO_KEY
import io.github.bluekvm.typer.Layout
import io.github.bluekvm.typer.USAGES

/** Key usage and width in standard units. Derive missing labels from the active layout. */
data class KeyCap(val usage: Int, val width: Float = 1f, val label: String? = null, val small: Boolean = false)

/** The globe key sends Control + Space to change input source. */
const val GLOBE_KEY = -1

/** Common row width in key units. */
const val KEYBOARD_COLUMNS = 15

/** Shorten Left Shift on ISO to make room for the additional key. */
fun macKeyboardRows(iso: Boolean): List<List<KeyCap>> {
    // Usages follow the physical number and letter rows, including the extra ISO position.
    fun keys(range: IntRange) = range.map { KeyCap(USAGES[it]) }
    val leftShift = if (iso) listOf(KeyCap(SHIFT, 1.25f, "⇧"), KeyCap(USAGES[37])) else listOf(KeyCap(SHIFT, 2.25f, "⇧"))
    return listOf(
        listOf(KeyCap(0x29, 1.25f, "esc", small = true)) +
            (0 until 12).map { KeyCap(0x3A + it, 1f, "F${it + 1}", small = true) } +
            KeyCap(0x4C, 1.75f, "⌦", small = true),
        keys(0..12) + KeyCap(0x2A, 2f, "⌫"),
        listOf(KeyCap(0x2B, 1.5f, "⇥")) + keys(13..24) + KeyCap(USAGES[25], 1.5f),
        listOf(KeyCap(0x39, 1.75f, "⇪")) + keys(26..36) + KeyCap(0x28, 2.25f, "⏎"),
        leftShift + keys(38..47) + KeyCap(SHIFT, 2.75f, "⇧"),
        listOf(
            KeyCap(GLOBE_KEY, 1.25f), KeyCap(CONTROL, 1.25f, "⌃"), KeyCap(OPTION, 1.25f, "⌥"), KeyCap(COMMAND, 1.5f, "⌘"),
            KeyCap(0x2C, 5.75f, ""), KeyCap(0x50, 1f, "←"), KeyCap(0x52, 1f, "↑"), KeyCap(0x51, 1f, "↓"), KeyCap(0x4F, 1f, "→"),
        ),
    )
}

/** Resolve a key label for the active source and Shift state. */
fun KeyCap.text(layout: Layout, shift: Boolean): String {
    label?.let { return it }
    val i = USAGES.indexOf(usage)
    if (i < 0) return ""
    return String(Character.toChars((if (shift) layout.shift else layout.plain)[i]))
}

/** Apply the same ISO usage swap as clipboard typing. */
fun wireUsage(usage: Int, iso: Boolean): Int = when {
    iso && usage == GRAVE -> ISO_KEY
    iso && usage == ISO_KEY -> GRAVE
    else -> usage
}
