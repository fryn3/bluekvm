// Virtual HID keyboard, pointer, key state and Mac shortcuts.
//
// Match the desktop HID descriptor byte for byte, including physical layout and absolute pointer support.
package io.github.bluekvm.hid

const val KEYBOARD_ID = 1
const val MOUSE_ID = 2

/** Absolute coordinate range on each pointer axis. */
const val ABS_MAX = 32767

/** Map physical keyboard types to US 101, ISO 102 and JIS 106. */
val KEYBOARD_TYPES = listOf("ansi" to 1, "iso" to 3, "jis" to 5)

private fun bytes(vararg v: Int) = ByteArray(v.size) { v[it].toByte() }

@Suppress("ktlint")
val REPORT_DESCRIPTOR: ByteArray = bytes(
    0x05, 0x01,        // Usage Page (Generic Desktop)
    0x09, 0x06,        // Usage (Keyboard)
    0xA1, 0x01,        // Collection (Application)
    0x85, KEYBOARD_ID, //   Report ID (1)
    0x05, 0x07,        //   Usage Page (Keyboard/Keypad)
    0x19, 0xE0,        //   Usage Minimum (Left Control)
    0x29, 0xE7,        //   Usage Maximum (Right GUI)
    0x15, 0x00,        //   Logical Minimum (0)
    0x25, 0x01,        //   Logical Maximum (1)
    0x75, 0x01,        //   Report Size (1)
    0x95, 0x08,        //   Report Count (8)
    0x81, 0x02,        // Input (Data, Variable, Absolute) — modifiers
    0x75, 0x08,        //   Report Size (8)
    0x95, 0x01,        //   Report Count (1)
    0x81, 0x01,        // Input (Constant) — reserved byte
    0x05, 0x08,        //   Usage Page (LEDs)
    0x19, 0x01,        //   Usage Minimum (Num Lock)
    0x29, 0x05,        //   Usage Maximum (Kana)
    0x75, 0x01,        //   Report Size (1)
    0x95, 0x05,        //   Report Count (5)
    0x91, 0x02,        // Output (Data, Variable, Absolute) — keyboard LEDs
    0x75, 0x03,        //   Report Size (3)
    0x95, 0x01,        //   Report Count (1)
    0x91, 0x01,        //   Output (Constant)
    0x05, 0x07,        //   Usage Page (Keyboard/Keypad)
    0x19, 0x00,        //   Usage Minimum (0)
    0x2A, 0xFF, 0x00,  //   Usage Maximum (255)
    0x15, 0x00,        //   Logical Minimum (0)
    0x26, 0xFF, 0x00,  //   Logical Maximum (255)
    0x75, 0x08,        //   Report Size (8)
    0x95, 0x06,        //   Report Count (6)
    0x81, 0x00,        // Input (Data, Array) — up to six keys
    0x05, 0x0C,        //   Usage Page (Consumer)
    0x0A, 0xC0, 0x02,  //   Usage (Extended Keyboard Attributes Collection)
    0xA1, 0x02,        //   Collection (Logical)
    0x0A, 0xC3, 0x02,  //     Usage (Keyboard Physical Layout)
    0x15, 0x00,        //     Logical Minimum (0)
    0x25, 0x06,        //     Logical Maximum (6)
    0x75, 0x08,        //     Report Size (8)
    0x95, 0x01,        //     Report Count (1)
    0xB1, 0x03,        // Feature (Constant, Variable, Absolute) — physical keyboard type
    0xC0,              //   End Collection
    0xC0,              // End Collection

    0x05, 0x01,        // Usage Page (Generic Desktop)
    0x09, 0x02,        // Usage (Mouse)
    0xA1, 0x01,        // Collection (Application)
    0x85, MOUSE_ID,    //   Report ID (2)
    0x09, 0x01,        //   Usage (Pointer)
    0xA1, 0x00,        //   Collection (Physical)
    0x05, 0x09,        //     Usage Page (Button)
    0x19, 0x01,        //     Usage Minimum (1)
    0x29, 0x05,        //     Usage Maximum (5)
    0x15, 0x00,        //     Logical Minimum (0)
    0x25, 0x01,        //     Logical Maximum (1)
    0x75, 0x01,        //     Report Size (1)
    0x95, 0x05,        //     Report Count (5)
    0x81, 0x02,        // Input (Data, Variable, Absolute) — buttons
    0x75, 0x03,        //     Report Size (3)
    0x95, 0x01,        //     Report Count (1)
    0x81, 0x01,        //     Input (Constant)
    0x05, 0x01,        //     Usage Page (Generic Desktop)
    0x09, 0x30,        //     Usage (X)
    0x09, 0x31,        //     Usage (Y)
    0x15, 0x00,        //     Logical Minimum (0)
    0x26, 0xFF, 0x7F,  //     Logical Maximum (32767)
    0x35, 0x00,        //     Physical Minimum (0)
    0x46, 0xFF, 0x7F,  //     Physical Maximum (32767)
    0x75, 0x10,        //     Report Size (16)
    0x95, 0x02,        //     Report Count (2)
    0x81, 0x02,        //     Input (Data, Variable, Absolute) — X, Y
    0x09, 0x38,        //     Usage (Wheel)
    0x15, 0x81,        //     Logical Minimum (-127)
    0x25, 0x7F,        //     Logical Maximum (127)
    0x35, 0x00,        //     Physical Minimum (0)
    0x45, 0x00,        //     Physical Maximum (0)
    0x75, 0x08,        //     Report Size (8)
    0x95, 0x01,        //     Report Count (1)
    0x81, 0x06,        // Input (Data, Variable, Relative) — wheel
    0x05, 0x0C,        //     Usage Page (Consumer)
    0x0A, 0x38, 0x02,  //     Usage (AC Pan)
    0x95, 0x01,        //     Report Count (1)
    0x81, 0x06,        // Input (Data, Variable, Relative) — horizontal pan
    0xC0,              //   End Collection
    0xC0,              // End Collection
)

/** Left Control through Right GUI (Command on the Mac). */
const val MOD_FIRST = 0xE0
const val MOD_LAST = 0xE7

/** Use left Control, Shift, Alt for Option and GUI for Command. */
const val CONTROL = 0xE0
const val SHIFT = 0xE1
const val OPTION = 0xE2
const val COMMAND = 0xE3

/** Mouse button bit masks. */
const val BUTTON_LEFT = 1
const val BUTTON_RIGHT = 2
const val BUTTON_MIDDLE = 4

/** Bluetooth expects separate report IDs and payloads. */
class Report(val bytes: ByteArray) {
    val id: Int get() = bytes[0].toInt()
    /** Payload without the ID for BluetoothHidDevice.sendReport. */
    val data: ByteArray get() = bytes.copyOfRange(1, bytes.size)
    fun hex(): String = bytes.joinToString("") { "%02x".format(it.toInt() and 0xFF) }
    override fun equals(other: Any?) = other is Report && other.bytes.contentEquals(bytes)
    override fun hashCode() = bytes.contentHashCode()
    // A default Object.toString would also expose a hash derived from the keystrokes.
    override fun toString() = "HID report"
}

/** Each keyboard report describes all held keys. */
class KeyboardState(var modifiers: Int = 0, val keys: MutableList<Int> = mutableListOf()) {
    fun copy() = KeyboardState(modifiers, keys.toMutableList())

    /** Return false for a repeated key press. */
    fun press(usage: Int): Boolean {
        if (usage in MOD_FIRST..MOD_LAST) {
            val bit = 1 shl (usage - MOD_FIRST)
            val changed = modifiers and bit == 0
            modifiers = modifiers or bit
            return changed
        }
        if (usage in keys) return false
        keys.add(usage)
        return true
    }

    /** Return false when releasing an inactive key. */
    fun release(usage: Int): Boolean {
        if (usage in MOD_FIRST..MOD_LAST) {
            val bit = 1 shl (usage - MOD_FIRST)
            val changed = modifiers and bit != 0
            modifiers = modifiers and bit.inv()
            return changed
        }
        return keys.remove(usage)
    }

    fun clear(): Boolean {
        val changed = modifiers != 0 || keys.isNotEmpty()
        modifiers = 0
        keys.clear()
        return changed
    }

    fun report(): Report {
        val data = ByteArray(9)
        data[0] = KEYBOARD_ID.toByte()
        data[1] = modifiers.toByte()
        if (keys.size <= 6) {
            keys.forEachIndexed { i, k -> data[3 + i] = k.toByte() }
        } else {
            for (i in 3 until 9) data[i] = 0x01 // ErrorRollOver
        }
        return Report(data)
    }
}

fun mouseReport(buttons: Int, x: Int, y: Int, wheel: Int = 0, pan: Int = 0): Report {
    val cx = x.coerceIn(0, ABS_MAX)
    val cy = y.coerceIn(0, ABS_MAX)
    return Report(
        bytes(
            MOUSE_ID, buttons and 0x1F,
            cx and 0xFF, cx shr 8, cy and 0xFF, cy shr 8,
            wheel.coerceIn(-127, 127) and 0xFF, pan.coerceIn(-127, 127) and 0xFF,
        )
    )
}

/** Reply to GET_REPORT before the first input with all controls released. */
fun idleReport(id: Int): Report? = when (id) {
    KEYBOARD_ID -> KeyboardState().report()
    MOUSE_ID -> mouseReport(0, ABS_MAX / 2, ABS_MAX / 2)
    else -> null
}

/** macOS requests the physical keyboard type on every connection. */
fun featureReport(id: Int, keyboardType: String): ByteArray? {
    val layout = KEYBOARD_TYPES.firstOrNull { it.first == keyboardType }?.second ?: return null
    return if (id == KEYBOARD_ID) bytes(KEYBOARD_ID, layout) else null
}

/** Coalesce intermediate absolute movement while preserving button and scroll transitions. */
fun dropStaleMotion(reports: MutableList<Report>) {
    val mouse = reports.indices.filter { reports[it].id == MOUSE_ID }
    val stale = BooleanArray(reports.size)
    for (w in mouse.windowed(3)) {
        val (prev, cur, next) = Triple(reports[w[0]].bytes, reports[w[1]].bytes, reports[w[2]].bytes)
        if (cur[6].toInt() == 0 && cur[7].toInt() == 0 && prev[1] == cur[1] && cur[1] == next[1]) {
            stale[w[1]] = true
        }
    }
    var i = 0
    reports.retainAll { !stale[i++] }
}

/** macOS commands sent by the Mac shortcuts menu. */
enum class MacKey(val title: String, val hint: String, val modifiers: List<Int>, val key: Int) {
    MissionControl("Mission Control", "⌃↑", listOf(CONTROL), 0x52),
    Spotlight("Spotlight", "⌘ Space", listOf(COMMAND), 0x2C),
    InputSource("Switch input source", "⌃ Space", listOf(CONTROL), 0x2C),
    ForceQuit("Force Quit…", "⌥⌘ Esc", listOf(OPTION, COMMAND), 0x29),
    Lock("Lock Mac", "⌃⌘ Q", listOf(CONTROL, COMMAND), 0x14),
    AppSwitcher("Switch apps", "⌘ Tab", listOf(COMMAND), 0x2B),
    Screenshot("Save screenshot on Mac", "⇧⌘ 5", listOf(SHIFT, COMMAND), 0x22);

    /** Press modifiers first, then the main key, and release in reverse order. */
    fun reports(): List<Report> {
        val keys = KeyboardState()
        modifiers.forEach { keys.press(it) }
        val held = keys.report()
        keys.press(key)
        return listOf(held, keys.report(), held, KeyboardState().report())
    }
}
