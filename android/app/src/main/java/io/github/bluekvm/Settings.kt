package io.github.bluekvm

import android.content.Context
import io.github.bluekvm.input.Mode
import io.github.bluekvm.link.Transport
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/** Apply and persist preferences immediately, as on desktop. */
data class Options(
    val language: String = "en",
    /** Prefer Classic HID when available and fall back to BLE automatically. */
    val transport: Transport? = null,
    val classicMac: String? = null,
    val leMac: String? = null,
    /** Notification bits written by this LE host, stored together with its address. */
    val leSubscriptions: Int = 0,
    val macName: String? = null,
    val mode: Mode = Mode.Trackpad,
    val keyboardType: String = "ansi",
    /** Configure a primary source and optional second source for Control + Space. */
    val macLayouts: Pair<String, String?> = "abc" to "russian_pc",
    /** Active source index. */
    val macLayoutNow: Int = 0,
    /** Map Alt to Command and Win to Option for external keyboards. */
    val swapAltCmd: Boolean = false,
    val pointerSpeed: Float = 1f,
    val scrollSpeed: Float = 1f,
    val reverseScroll: Boolean = false,
    val videoWidth: Int = 1920,
    val videoHeight: Int = 1080,
    val videoFps: Int = 60,
    /** Route Mac capture audio to this device. */
    val sound: Boolean = true,
    /** Tap Shift after 30 seconds of idle time while both the card and Mac are connected. */
    val stayAwake: Boolean = false,
    /** Use the custom floating keyboard over video. */
    val floatingKeyboard: Boolean = false,
    /** Store position as a fraction of available travel on each axis. */
    val floatingX: Float = 0.5f,
    val floatingY: Float = 1f,
    val floatingScale: Float = 1f,
)

class Settings(private val context: Context) {
    private val prefs = context.getSharedPreferences("bluekvm", Context.MODE_PRIVATE)
    private val _options = MutableStateFlow(load().also { loadLanguage(context, it.language) })
    val options: StateFlow<Options> = _options

    private fun load(): Options {
        val d = Options()
        return Options(
            language = languageFor(prefs.getString("language", "en")).code,
            transport = prefs.getString("transport", null)?.let { t -> Transport.entries.firstOrNull { it.name == t } },
            classicMac = prefs.getString("classic_mac", null),
            leMac = prefs.getString("le_mac", null),
            leSubscriptions = prefs.getInt("le_subscriptions", 0),
            macName = prefs.getString("mac_name", null),
            mode = prefs.getString("mode", null)?.let { m -> Mode.entries.firstOrNull { it.name == m } } ?: d.mode,
            keyboardType = prefs.getString("keyboard_type", d.keyboardType)!!,
            // An empty secondary source selects ABC only.
            macLayouts = (prefs.getString("mac_layout_1", d.macLayouts.first)!!) to
                prefs.getString("mac_layout_2", d.macLayouts.second)?.takeIf { it.isNotEmpty() },
            macLayoutNow = prefs.getInt("mac_layout_now", 0),
            swapAltCmd = prefs.getBoolean("swap_alt_cmd", d.swapAltCmd),
            pointerSpeed = prefs.getFloat("pointer_speed", d.pointerSpeed),
            scrollSpeed = prefs.getFloat("scroll_speed", d.scrollSpeed),
            reverseScroll = prefs.getBoolean("reverse_scroll", d.reverseScroll),
            videoWidth = prefs.getInt("video_width", d.videoWidth),
            videoHeight = prefs.getInt("video_height", d.videoHeight),
            videoFps = prefs.getInt("video_fps", d.videoFps),
            sound = prefs.getBoolean("sound", d.sound),
            stayAwake = prefs.getBoolean("stay_awake", d.stayAwake),
            floatingKeyboard = prefs.getBoolean("floating_keyboard", d.floatingKeyboard),
            floatingX = prefs.getFloat("floating_x", d.floatingX),
            floatingY = prefs.getFloat("floating_y", d.floatingY),
            floatingScale = prefs.getFloat("floating_scale", d.floatingScale),
        )
    }

    fun update(change: (Options) -> Options) {
        val o = change(_options.value)
        if (o.language != _options.value.language) loadLanguage(context, o.language)
        _options.value = o
        prefs.edit()
            .putString("language", o.language)
            .putString("transport", o.transport?.name)
            .putString("classic_mac", o.classicMac)
            .putString("le_mac", o.leMac)
            .putInt("le_subscriptions", o.leSubscriptions)
            .putString("mac_name", o.macName)
            .putString("mode", o.mode.name)
            .putString("keyboard_type", o.keyboardType)
            .putString("mac_layout_1", o.macLayouts.first)
            .putString("mac_layout_2", o.macLayouts.second ?: "")
            .putInt("mac_layout_now", o.macLayoutNow)
            .putBoolean("swap_alt_cmd", o.swapAltCmd)
            .putFloat("pointer_speed", o.pointerSpeed)
            .putFloat("scroll_speed", o.scrollSpeed)
            .putBoolean("reverse_scroll", o.reverseScroll)
            .putInt("video_width", o.videoWidth)
            .putInt("video_height", o.videoHeight)
            .putInt("video_fps", o.videoFps)
            .putBoolean("sound", o.sound)
            .putBoolean("stay_awake", o.stayAwake)
            .putBoolean("floating_keyboard", o.floatingKeyboard)
            .putFloat("floating_x", o.floatingX)
            .putFloat("floating_y", o.floatingY)
            .putFloat("floating_scale", o.floatingScale)
            .apply()
    }
}
