// Convert text to Mac HID reports using the same planner as the Rust desktop implementation.
//
// The Mac interprets physical key positions according to its active input source.
//
// Layout mappings follow Unicode CLDR for macOS ABC, Russian PC and Apple Russian.
package io.github.bluekvm.typer

import io.github.bluekvm.hid.KeyboardState
import io.github.bluekvm.hid.Report

/** Left Control, Shift and Alt modifier bits. Alt acts as Option on macOS. */
internal const val CTRL = 0x01
internal const val SHIFT = 0x02
internal const val OPTION = 0x04

internal const val RETURN = 0x28
internal const val TAB = 0x2B
internal const val SPACE = 0x2C

/** macOS swaps the grave accent and extra ISO key usages on ISO hardware. */
internal const val GRAVE = 0x35
internal const val ISO_KEY = 0x64

/** Key rows use ABC labels. The section sign marks the extra ISO key next to Left Shift. */
internal const val LABELS = "`1234567890-=" + "qwertyuiop[]\\" + "asdfghjkl;'" + "§zxcvbnm,./"

/** ANSI HID usages indexed by reference label. */
internal val USAGES = intArrayOf(
    0x35, 0x1E, 0x1F, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x2D, 0x2E,
    0x14, 0x1A, 0x08, 0x15, 0x17, 0x1C, 0x18, 0x0C, 0x12, 0x13, 0x2F, 0x30, 0x31,
    0x04, 0x16, 0x07, 0x09, 0x0A, 0x0B, 0x0D, 0x0E, 0x0F, 0x33, 0x34,
    0x64, 0x1D, 0x1B, 0x06, 0x19, 0x05, 0x11, 0x10, 0x36, 0x37, 0x38,
)

internal fun cps(s: String): IntArray = s.codePoints().toArray()

/** Press this dead key with Option before a letter to produce the corresponding composed result. */
class Dead(val key: Char, letters: String, results: String) {
    internal val letters = cps(letters)
    internal val results = cps(results)
}

/** macOS input source. */
class Layout(
    /** Saved source identifier. */
    val id: String,
    /** Name displayed on macOS. */
    val name: String,
    plain: String,
    shift: String,
    option: Pair<String, String>,
    optionShift: Pair<String, String>,
    val dead: List<Dead> = emptyList(),
) {
    internal val plain = cps(plain)
    internal val shift = cps(shift)
    internal val option = cps(option.first) to option.second
    internal val optionShift = cps(optionShift.first) to optionShift.second

    /** A character can require a second stroke after a dead key. */
    internal fun find(c: Int): Pair<Stroke, Stroke?>? {
        val layers = listOf(
            Triple(plain, LABELS, 0),
            Triple(shift, LABELS, SHIFT),
            Triple(option.first, option.second, OPTION),
            Triple(optionShift.first, optionShift.second, OPTION or SHIFT),
        )
        for ((chars, keys, modifiers) in layers) {
            val i = chars.indexOf(c)
            if (i < 0) continue
            val key = keys.getOrNull(i)?.let { keyOf(it) } ?: continue
            return Stroke(key, modifiers) to null
        }
        for (d in dead) {
            val i = d.results.indexOf(c)
            if (i < 0) continue
            val letter = find(d.letters[i])?.first ?: continue
            val key = keyOf(d.key) ?: continue
            return Stroke(key, OPTION) to letter
        }
        return null
    }

    /** Check whether a source can produce a character. */
    fun has(c: Int): Boolean = find(c) != null

    /** Resolve a single-stroke character to an ANSI usage and modifier mask for shortcuts. */
    fun keyFor(c: Int): Pair<Int, Int>? {
        val (stroke, second) = find(c) ?: return null
        return if (second == null) stroke.key to stroke.modifiers else null
    }
}

/** ABC, also known as U.S. */
val ABC = Layout(
    id = "abc",
    name = "ABC",
    plain = "`1234567890-=" + "qwertyuiop[]\\" + "asdfghjkl;'" + "§zxcvbnm,./",
    shift = "~!@#\$%^&*()_+" + "QWERTYUIOP{}|" + "ASDFGHJKL:\"" + "±ZXCVBNM<>?",
    option = ("¡™£¢∞§¶•ªº–≠" + "œ∑®†¥øπ“‘«" + "åß∂ƒ©˙∆˚¬…æ" + "Ω≈ç√∫µ≤≥÷") to
        ("1234567890-=" + "qwrtyop[]\\" + "asdfghjkl;'" + "zxcvbm,./"),
    optionShift = ("⁄€‹›ﬁﬂ‡°·‚—" + "Œ„´‰ˇÁ¨ˆØ∏”’»" + "ÅÍÎÏ˝ÓÔÒÚÆ" + "¸˛Ç◊ı˜Â¯˘¿") to
        ("1234567890-" + "qwertyuiop[]\\" + "asdfghjl;'" + "zxcvbnm,./"),
    dead = listOf(
        Dead('`', "aAeEiIoOuU", "àÀèÈìÌòÒùÙ"),
        Dead('e', "aAeEiIoOuU", "áÁéÉíÍóÓúÚ"),
        Dead('u', "aAeEiIoOuUyY", "äÄëËïÏöÖüÜÿŸ"),
        Dead('i', "aAeEiIoOuU", "âÂêÊîÎôÔûÛ"),
        Dead('n', "aAnNoO", "ãÃñÑõÕ"),
    ),
)

/** Russian PC uses the grave key for the letter yo. Switch to ABC for square brackets. */
val RUSSIAN_PC = Layout(
    id = "russian_pc",
    name = "Russian – PC",
    plain = "ё1234567890-=" + "йцукенгшщзхъ\\" + "фывапролджэ" + "ёячсмитьбю.",
    shift = "Ё!\"№;%:?*()_+" + "ЙЦУКЕНГШЩЗХЪ/" + "ФЫВАПРОЛДЖЭ" + "ЁЯЧСМИТЬБЮ,",
    option = "–«…“‘" to "-]g[p",
    optionShift = "—»”’„" to "-][po",
)

/** Apple Russian uses Shift + 7 and Shift + 6 for period and comma. */
val RUSSIAN = Layout(
    id = "russian",
    name = "Russian",
    plain = "]1234567890-=" + "йцукенгшщзхъё" + "фывапролджэ" + ">ячсмитьбю/",
    shift = "[!\"№%:,.;()_+" + "ЙЦУКЕНГШЩЗХЪЁ" + "ФЫВАПРОЛДЖЭ" + "<ЯЧСМИТЬБЮ?",
    option = "–»…“‘" to "-=;[p",
    optionShift = "—«”’„" to "-=[p/",
)

/** Supported input sources. */
val LAYOUTS = listOf(ABC, RUSSIAN_PC, RUSSIAN)

fun layout(id: String): Layout? = LAYOUTS.firstOrNull { it.id == id }

/** One physical keystroke with ANSI usage and modifiers. */
internal data class Stroke(val key: Int, val modifiers: Int)

/** Find the HID usage for an ABC label. */
internal fun keyOf(label: Char): Int? = LABELS.indexOf(label).takeIf { it >= 0 }?.let { USAGES[it] }

/** Keys shared by every supported layout. */
internal fun sameEverywhere(c: Int): Int? = when (c) {
    '\n'.code, '\r'.code, 0x2028, 0x2029 -> RETURN
    '\t'.code -> TAB
    // Normalize special spaces to plain space to avoid invoking Option + Space launchers.
    ' '.code, 0xA0, in 0x2000..0x200A, 0x202F, 0x205F, 0x3000 -> SPACE
    else -> null
}

/** Recognize controls, soft hyphens and zero-width characters. */
internal fun invisible(c: Int): Boolean =
    Character.getType(c) == Character.CONTROL.toInt() ||
        c == 0xAD || c in 0x200B..0x200F || c in 0x2060..0x2064 || c in 0xFE00..0xFE0F || c == 0xFEFF

/** Delay after a report, converted to milliseconds by Speed. */
enum class Pause {
    /** Normal interval between keys. */
    Key,
    /** Allow the Control + Space chord to register. */
    Hold,
    /** Wait for macOS to finish switching sources. */
    Settle,
}

/** Slow mode gives less responsive applications additional time. */
enum class Speed {
    Normal, Slow;

    fun waitMs(pause: Pause): Long = when (pause) {
        Pause.Key -> if (this == Normal) 8 else 30
        Pause.Hold -> 100
        Pause.Settle -> if (this == Normal) 300 else 600
    }
}

/** Report, following delay and number of characters completed. */
data class Step(val report: Report, val pause: Pause, val done: Int)

/** Compiled typing sequence for the Mac. */
class Plan(
    val steps: MutableList<Step>,
    /** Skip unsupported characters and list each distinct character once. */
    val skipped: List<Int>,
    /** Number of Control + Space input source changes. */
    val switches: Int,
    /** Total input length in characters. */
    val total: Int,
    /** Resulting source index relative to the starting source when restoration is disabled. */
    val endLayout: Int,
) {
    fun durationMs(speed: Speed): Long = steps.sumOf { speed.waitMs(it.pause) }

    /** Append Return only after restoring the starting source. */
    fun pressReturn() {
        val keys = Keys(iso = false)
        keys.tap(Stroke(RETURN, 0), total)
        steps.addAll(keys.steps)
    }

    /** On cancellation finish pending source changes, release held keys and restore the original layout. */
    fun stop(sent: Int) {
        val n = sent.coerceAtMost(steps.size)
        if (n == 0) {
            steps.clear()
            return
        }
        val last = steps[n - 1]
        var end = n
        if (last.pause == Pause.Hold) {
            val rest = steps.subList(n, steps.size)
            val i = rest.indexOfFirst { it.pause == Pause.Settle }
            end += if (i < 0) rest.size else i + 1
        }
        while (steps.size > end) steps.removeAt(steps.size - 1)
        val switched = steps.count { it.pause == Pause.Settle }
        val done = steps.lastOrNull()?.done ?: last.done
        val keys = Keys(iso = false)
        if (steps.lastOrNull()?.let { it.report != keys.kbd.report() } == true) keys.send(Pause.Key, done)
        if (switched % 2 == 1) keys.switch(done)
        steps.addAll(keys.steps)
    }
}

/** Plan typing with the current layout and an optional alternate selected by Control + Space. */
fun plan(text: String, current: Layout, other: Layout?, keyboardType: String, restore: Boolean = true): Plan {
    val layouts = arrayOf(current, other)
    val chars = cps(text)
    val keys = Keys(iso = keyboardType == "iso")
    val skipped = mutableListOf<Int>()
    var switches = 0
    var on = 0
    var i = 0
    while (i < chars.size) {
        val c = chars[i]
        val start = i
        i++
        if (c == '\r'.code && chars.getOrNull(i) == '\n'.code) i++ // Treat CRLF as one Return.
        val same = sameEverywhere(c)
        if (same != null) {
            keys.tap(Stroke(same, 0), i)
            continue
        }
        if (invisible(c)) continue
        // Try the current source first and switch only when needed.
        var found: Pair<Int, Pair<Stroke, Stroke?>>? = null
        for (l in intArrayOf(on, 1 - on)) {
            val f = layouts[l]?.find(c) ?: continue
            found = l to f
            break
        }
        if (found == null) {
            if (c !in skipped) skipped.add(c)
            continue
        }
        val (l, strokes) = found
        if (l != on) {
            keys.switch(start)
            on = l
            switches++
        }
        keys.tap(strokes.first, i)
        strokes.second?.let { keys.tap(it, i) }
    }
    if (restore && on != 0) {
        keys.switch(chars.size) // Restore the starting input source.
        switches++
        on = 0
    }
    keys.setModifiers(0, chars.size)
    return Plan(keys.steps, skipped, switches, chars.size, on)
}

/** Send modifier changes separately before the main key. */
internal class Keys(val iso: Boolean) {
    val kbd = KeyboardState()
    val steps = mutableListOf<Step>()

    fun send(pause: Pause, done: Int) {
        steps.add(Step(kbd.report(), pause, done))
    }

    fun setModifiers(modifiers: Int, done: Int) {
        if (kbd.modifiers != modifiers) {
            kbd.modifiers = modifiers
            send(Pause.Key, done)
        }
    }

    /** Press and release one key. */
    fun tap(stroke: Stroke, done: Int) {
        setModifiers(stroke.modifiers, done)
        val usage = when {
            stroke.key == GRAVE && iso -> ISO_KEY
            stroke.key == ISO_KEY && iso -> GRAVE
            else -> stroke.key
        }
        kbd.press(usage)
        send(Pause.Key, done)
        kbd.release(usage)
        send(Pause.Key, done)
    }

    /** A source change always uses four Control + Space reports. */
    fun switch(done: Int) {
        kbd.modifiers = CTRL
        send(Pause.Hold, done)
        kbd.press(SPACE)
        send(Pause.Hold, done)
        kbd.release(SPACE)
        send(Pause.Hold, done)
        kbd.modifiers = 0
        send(Pause.Settle, done)
    }
}
