// Place controls beside the video so the main content remains visible.
package io.github.bluekvm.ui

import io.github.bluekvm.BuildConfig
import io.github.bluekvm.KvmService
import io.github.bluekvm.tr

import android.content.ClipboardManager
import android.content.res.Configuration
import android.os.SystemClock
import android.widget.Toast
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.horizontalScroll
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.ExperimentalLayoutApi
import androidx.compose.foundation.layout.isImeVisible
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.Spacer
import androidx.compose.foundation.layout.WindowInsets
import androidx.compose.foundation.layout.displayCutout
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.ime
import androidx.compose.foundation.layout.imePadding
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.layout.windowInsetsPadding
import androidx.compose.foundation.rememberScrollState
import androidx.compose.foundation.shape.CircleShape
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.verticalScroll
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.DropdownMenu
import androidx.compose.material3.DropdownMenuItem
import androidx.compose.material3.FilterChip
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Slider
import androidx.compose.material3.Surface
import androidx.compose.material3.Switch
import androidx.compose.material3.Text
import androidx.compose.material3.TextButton
import androidx.compose.material3.darkColorScheme
import androidx.compose.runtime.Composable
import androidx.compose.runtime.LaunchedEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.platform.LocalConfiguration
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.text.font.Font
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.viewinterop.AndroidView
import androidx.compose.ui.window.Dialog
import io.github.bluekvm.Kvm
import io.github.bluekvm.Options
import io.github.bluekvm.R
import io.github.bluekvm.audio.SoundState
import io.github.bluekvm.diagnosticReport
import io.github.bluekvm.hid.COMMAND
import io.github.bluekvm.hid.CONTROL
import io.github.bluekvm.hid.MacKey
import io.github.bluekvm.hid.OPTION
import io.github.bluekvm.hid.SHIFT
import io.github.bluekvm.input.Mode
import io.github.bluekvm.input.STICKY_KEYS
import io.github.bluekvm.input.Sticky
import io.github.bluekvm.link.LinkState
import io.github.bluekvm.link.Transport
import io.github.bluekvm.link.acceptsInput
import io.github.bluekvm.typer.Speed
import io.github.bluekvm.typer.layout
import io.github.bluekvm.video.VideoState

internal val Lucide = FontFamily(Font(R.font.lucide))
internal val Accent = Color(0xFF3584E4)
private val Green = Color(0xFF33D17A)
private val Yellow = Color(0xFFF6D32D)
private val Red = Color(0xFFE01B24)
internal val PanelBg = Color(0xFF242424)

private object Ic {
    const val COFFEE = ""
    const val KEYBOARD = ""
    const val COMMAND = ""
    const val CLIPBOARD = ""
    const val SETTINGS = ""
    const val TRACKPAD = "" // mouse-pointer-2
    const val TOUCH = "" // Pointer hand icon.
    const val ZOOM_OUT = ""
    const val BT = ""
    const val BT_OFF = ""
    const val BT_SEARCH = ""
    const val VOLUME = "" // volume-2
    const val VOLUME_OFF = "" // volume-x
}

private enum class Sheet { Settings, Type }

@OptIn(ExperimentalLayoutApi::class)
@Composable
fun Main(
    kvm: Kvm,
    video: VideoSurface,
    onPair: () -> Unit,
    onBluetoothOn: () -> Unit,
    onAskPermissions: () -> Unit,
    onUsbPermission: () -> Unit,
    onSoundPermission: () -> Unit,
) {
    val link by kvm.linkState.collectAsState()
    val videoState by kvm.capture.state.collectAsState()
    val o by kvm.settings.options.collectAsState()
    val transport by kvm.transport.collectAsState()
    var keyboard by remember { mutableStateOf(false) }
    var sheet by remember { mutableStateOf<Sheet?>(null) }
    var zoomed by remember { mutableStateOf(false) }
    val landscape = LocalConfiguration.current.orientation == Configuration.ORIENTATION_LANDSCAPE

    LaunchedEffect(o) {
        video.gestures.mode = o.mode
        video.gestures.pointerSpeed = o.pointerSpeed.toDouble()
        video.gestures.scrollSpeed = o.scrollSpeed.toDouble()
        video.gestures.reverseScroll = o.reverseScroll
    }
    LaunchedEffect(link) {
        video.syncInputSession()
    }
    LaunchedEffect(videoState) {
        (videoState as? VideoState.Streaming)?.let { video.setVideoSize(it.width, it.height) }
        // Keep the display awake for passive viewing.
        video.keepScreenOn = videoState is VideoState.Streaming
    }
    LaunchedEffect(keyboard, o.floatingKeyboard) { video.showKeyboard(keyboard && !o.floatingKeyboard) }
    // Show the accessory row only when its keyboard is open and account for Back and settings dialogs.
    val imeVisible = WindowInsets.isImeVisible
    var imeWasVisible by remember { mutableStateOf(false) }
    LaunchedEffect(imeVisible) {
        if (imeWasVisible != imeVisible && !o.floatingKeyboard) keyboard = imeVisible
        imeWasVisible = imeVisible
    }
    video.onKeyboardToggle = { keyboard = !keyboard }
    video.onTouchWhileOffline = { kvm.reconnect() }
    video.onZoom = { zoomed = it }

    MaterialTheme(colorScheme = darkColorScheme(primary = Accent, background = Color.Black, surface = PanelBg)) {
        Box(
            Modifier.fillMaxSize().background(Color.Black)
                .windowInsetsPadding(WindowInsets.displayCutout).imePadding()
        ) {
            val panel = @Composable { vertical: Boolean ->
                Panel(
                    vertical = vertical, kvm = kvm, o = o, link = link, keyboard = keyboard, zoomed = zoomed,
                    onKeyboard = { keyboard = !keyboard },
                    onSheet = { sheet = it },
                    onUnzoom = { video.resetZoom(); zoomed = false },
                    onPair = onPair,
                    onSoundPermission = onSoundPermission,
                )
            }
            val area = @Composable { modifier: Modifier ->
                Column(modifier) {
                    Banner(link, transport, o, kvm, onPair, onBluetoothOn, onAskPermissions)
                    Box(Modifier.weight(1f).fillMaxWidth()) {
                        AndroidView(factory = { video }, modifier = Modifier.fillMaxSize())
                        // Route individual pointers to the video, floating keyboard or buttons independently.
                        Box(Modifier.fillMaxSize().pointerInput(Unit) { awaitPointerEventScope { while (true) video.onPointers(awaitPointerEvent()) } })
                        Center(videoState, link, kvm, onUsbPermission)
                        if (keyboard && o.floatingKeyboard) FloatingKeyboard(kvm, o) { keyboard = false }
                    }
                    if (keyboard && !o.floatingKeyboard) {
                        ExtraKeys(kvm, o)
                        // A floating IME can report zero height while still reserving buttons at the bottom
                        // edge.
                        if (imeVisible && WindowInsets.ime.getBottom(LocalDensity.current) == 0) Spacer(Modifier.height(48.dp))
                    }
                }
            }
            if (landscape) Row(Modifier.fillMaxSize()) {
                area(Modifier.weight(1f).fillMaxHeight())
                panel(true)
            } else Column(Modifier.fillMaxSize()) {
                panel(false)
                area(Modifier.weight(1f).fillMaxWidth())
            }
        }
        when (sheet) {
            Sheet.Settings -> SettingsDialog(kvm, o, transport, link, onPair, onSoundPermission) { sheet = null }
            Sheet.Type -> TypeDialog(kvm) { sheet = null }
            null -> {}
        }
    }
}

// Control panel

@Composable
private fun Panel(
    vertical: Boolean, kvm: Kvm, o: Options, link: LinkState, keyboard: Boolean, zoomed: Boolean,
    onKeyboard: () -> Unit, onSheet: (Sheet) -> Unit, onUnzoom: () -> Unit, onPair: () -> Unit, onSoundPermission: () -> Unit,
) {
    val sound by kvm.sound.state.collectAsState()
    val content = @Composable {
        StatusButton(kvm, link, onPair)
        PanelButton(if (o.mode == Mode.Trackpad) Ic.TRACKPAD else Ic.TOUCH, tr(o.mode.title), false) {
            kvm.settings.update { it.copy(mode = if (it.mode == Mode.Trackpad) Mode.Touch else Mode.Trackpad) }
        }
        PanelButton(Ic.KEYBOARD, tr("Keyboard"), keyboard, onClick = onKeyboard)
        MacKeysButton(kvm)
        PanelButton(Ic.CLIPBOARD, tr("Text"), false) { onSheet(Sheet.Type) }
        PanelButton(Ic.COFFEE, tr("Keep awake"), o.stayAwake) { kvm.settings.update { it.copy(stayAwake = !it.stayAwake) } }
        when {
            !o.sound -> PanelButton(Ic.VOLUME_OFF, tr("Audio"), false) { kvm.setSound(true) }
            sound == SoundState.NoPermission -> PanelButton(Ic.VOLUME_OFF, tr("Audio"), false, Yellow, onSoundPermission)
            sound is SoundState.Failed || sound is SoundState.NoInput -> PanelButton(Ic.VOLUME_OFF, tr("Audio"), true, Red) { kvm.setSound(false) }
            else -> PanelButton(Ic.VOLUME, tr("Audio"), true) { kvm.setSound(false) }
        }
        if (zoomed) PanelButton(Ic.ZOOM_OUT, tr("Fit"), false, onClick = onUnzoom)
        PanelButton(Ic.SETTINGS, tr("Settings"), false) { onSheet(Sheet.Settings) }
    }
    if (vertical) {
        Column(
            Modifier.fillMaxHeight().width(64.dp).background(PanelBg).verticalScroll(rememberScrollState()),
            horizontalAlignment = Alignment.CenterHorizontally,
            verticalArrangement = Arrangement.spacedBy(2.dp, Alignment.CenterVertically),
        ) { content() }
    } else {
        Row(
            Modifier.fillMaxWidth().height(56.dp).background(PanelBg).horizontalScroll(rememberScrollState()),
            verticalAlignment = Alignment.CenterVertically,
            horizontalArrangement = Arrangement.spacedBy(2.dp),
        ) { content() }
    }
}

@Composable
private fun PanelButton(icon: String, label: String, active: Boolean, color: Color = Color.White, onClick: () -> Unit) {
    Column(
        Modifier.size(width = 62.dp, height = 52.dp).clip(RoundedCornerShape(8.dp))
            .background(if (active) Accent.copy(alpha = 0.35f) else Color.Transparent)
            .clickable(onClick = onClick).padding(top = 6.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
    ) {
        Text(icon, fontFamily = Lucide, fontSize = 20.sp, color = color)
        Text(label, fontSize = 10.sp, lineHeight = 11.sp, color = Color(0xFFDEDDDA), textAlign = TextAlign.Center, maxLines = 2)
    }
}

@Composable
private fun StatusButton(kvm: Kvm, link: LinkState, onPair: () -> Unit) {
    var open by remember { mutableStateOf(false) }
    val (icon, color) = when (link) {
        is LinkState.Connected -> Ic.BT to Green
        is LinkState.Connecting, is LinkState.Pairing, is LinkState.LeRestored -> Ic.BT_SEARCH to Yellow
        is LinkState.Lost -> Ic.BT_OFF to Yellow
        else -> Ic.BT_OFF to Red
    }
    val name = kvm.settings.options.value.macName ?: "Mac"
    Box {
        PanelButton(icon, name, false, color) { open = true }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            Text(linkText(link), Modifier.padding(horizontal = 16.dp, vertical = 8.dp).widthIn(max = 280.dp), fontSize = 14.sp)
            HorizontalDivider()
            DropdownMenuItem(text = { Text(tr("Reconnect")) }, onClick = { open = false; kvm.reconnect() })
            DropdownMenuItem(text = { Text(tr("Pair again…")) }, onClick = { open = false; onPair() })
        }
    }
}

@Composable
private fun MacKeysButton(kvm: Kvm) {
    var open by remember { mutableStateOf(false) }
    val connected = kvm.linkState.collectAsState().value.acceptsInput
    Box {
        PanelButton(Ic.COMMAND, tr("Shortcuts"), false) { open = true }
        DropdownMenu(expanded = open, onDismissRequest = { open = false }) {
            for (k in MacKey.entries) {
                DropdownMenuItem(
                    enabled = connected,
                    text = {
                        Row(Modifier.widthIn(min = 260.dp)) {
                            Text(tr(k.title), Modifier.weight(1f))
                            Text(k.hint, color = Color.Gray)
                        }
                    },
                    onClick = { open = false; if (k == MacKey.InputSource) kvm.switchMacLayout() else kvm.input.chord(k) },
                )
            }
            if (!connected) Text(tr("Mac disconnected"), Modifier.padding(16.dp), color = Color.Gray)
        }
    }
}

// Connection banner and centered video status

fun linkText(s: LinkState): String = when (s) {
    is LinkState.Connected -> tr("Connected to {0}", s.name)
    is LinkState.LeRestored -> tr("Test the keyboard and pointer. If either fails, reconnect on the Mac.")
    LinkState.LeNotDetected -> tr("No Bluetooth LE connection. To switch from Classic, forget the pairing on both devices and pair again in LE mode.")
    LinkState.LeUnavailable -> tr("Bluetooth LE input is offline. Reconnect on the Mac or choose Classic Bluetooth.")
    LinkState.Connecting -> tr("Connecting to the Mac…")
    is LinkState.Lost -> "${tr(s.why)}." +
        if (s.macReconnects) tr(" It will reconnect automatically when awake.") else ""
    LinkState.BluetoothOff -> tr("Bluetooth off")
    LinkState.NoAdapter -> tr("Bluetooth unavailable. You can still view the Mac.")
    LinkState.NoPermission -> tr("Allow Nearby devices to control the Mac")
    is LinkState.Unsupported -> tr("Missing {0}", s.what)
    LinkState.NotPaired -> tr("Mac not paired")
    is LinkState.Pairing -> tr("Waiting for Mac · {0} s left", s.secondsLeft)
    is LinkState.Error -> tr("Bluetooth error: {0}", s.message)
}

@Composable
private fun pairingText(link: LinkState.Pairing, transport: Transport?): String {
    val ctx = LocalContext.current
    @Suppress("MissingPermission")
    val name = remember {
        runCatching { ctx.getSystemService(android.bluetooth.BluetoothManager::class.java).adapter.name }.getOrNull() ?: tr("this device")
    }
    val first = if (transport == Transport.Le) "" else tr("Allow Android to make this device discoverable. ")
    return first + tr("On the Mac, open System Settings → Bluetooth and click Connect next to “{0}”. If the codes match, confirm on both devices. {1} s left", name, link.secondsLeft)
}

@Composable
private fun Banner(
    link: LinkState, transport: Transport?, o: Options, kvm: Kvm,
    onPair: () -> Unit, onBluetoothOn: () -> Unit, onAskPermissions: () -> Unit,
) {
    if (link is LinkState.Connected) return
    // Older builds could save the same Mac for both profiles without ever establishing LE.
    val switching = transport == Transport.Le && o.classicMac != null && o.leSubscriptions == 0 &&
        (o.leMac == null || o.leMac == o.classicMac) && (link is LinkState.Lost || link == LinkState.NotPaired)
    val banner: Pair<Color, Pair<String, () -> Unit>?> = when (link) {
        LinkState.Connecting -> Yellow to null
        is LinkState.LeRestored -> Yellow to (tr("Input works") to { kvm.confirmLeInput(link) })
        LinkState.LeNotDetected -> Red to (tr("Classic Bluetooth") to { kvm.setTransport(Transport.Classic) })
        LinkState.LeUnavailable -> Red to (tr("Try again") to { kvm.restartLink() })
        is LinkState.Pairing -> Yellow to (tr("Cancel") to { kvm.restartLink() })
        is LinkState.Lost -> Yellow to when {
            switching -> tr("Pair again…") to onPair
            link.macReconnects -> null
            else -> tr("Reconnect") to { kvm.reconnect() }
        }
        LinkState.BluetoothOff -> Red to (tr("Turn on Bluetooth") to onBluetoothOn)
        LinkState.NoPermission -> Red to (tr("Allow") to onAskPermissions)
        LinkState.NotPaired -> Yellow to (tr("Pair…") to onPair)
        is LinkState.Unsupported -> Red to if (transport == Transport.Classic) ("Bluetooth LE" to { kvm.setTransport(Transport.Le) }) else null
        else -> Red to null
    }
    val (color, action) = banner
    Row(
        Modifier.fillMaxWidth().background(color.copy(alpha = 0.18f)).padding(horizontal = 12.dp, vertical = 4.dp),
        verticalAlignment = Alignment.CenterVertically,
    ) {
        Box(Modifier.size(10.dp).clip(CircleShape).background(color))
        Spacer(Modifier.width(8.dp))
        // Keep pairing instructions beside the image so the tablet can serve as the Mac display during setup.
        val text = when {
            link is LinkState.Pairing -> pairingText(link, transport)
            switching -> linkText(LinkState.LeNotDetected)
            else -> linkText(link)
        }
        val detail = switching || link is LinkState.Pairing || link is LinkState.LeRestored ||
            link == LinkState.LeUnavailable || link == LinkState.LeNotDetected
        Text(text, Modifier.weight(1f), fontSize = 13.sp, color = Color.White, maxLines = if (detail) 4 else 2)
        if (action != null) TextButton(onClick = action.second) { Text(action.first) }
    }
}

@Composable
private fun Center(v: VideoState, link: LinkState, kvm: Kvm, onUsbPermission: () -> Unit) {
    val message: Triple<String, String, Pair<String, () -> Unit>?> = when (v) {
        is VideoState.Streaming -> return
        VideoState.NoCard -> Triple(
            tr("Capture card disconnected"),
            tr("Plug the capture card into USB-C with an OTG adapter if needed. Video starts automatically.") +
                if (link is LinkState.Connected) tr(" Keyboard and mouse still work.") else "",
            null,
        )
        is VideoState.NeedPermission -> Triple(tr("Access required for “{0}”", v.name), tr("Android will ask to let bluekvm use the capture card."), tr("Allow") to onUsbPermission)
        is VideoState.Opening -> Triple(tr("Opening “{0}”…", v.name), "", null)
        is VideoState.NoSignal -> Triple(tr("No signal"), tr("No frames from “{0}”. Check Mac power and HDMI output.", v.name), null)
        is VideoState.MacScreenOff -> Triple(
            tr("Mac display asleep"), "", if (link.acceptsInput) (tr("Wake Mac") to { kvm.input.tap(0xE1) }) else null,
        )
        is VideoState.Failed -> Triple(tr("Cannot open “{0}”", v.name), tr(v.why), tr("Try again") to { kvm.capture.scan() })
    }
    val (title, hint, action) = message
    Column(
        Modifier.fillMaxSize().padding(24.dp),
        horizontalAlignment = Alignment.CenterHorizontally,
        verticalArrangement = Arrangement.Center,
    ) {
        Text(title, fontSize = 18.sp, fontWeight = FontWeight.SemiBold, color = Color.White, textAlign = TextAlign.Center)
        if (hint.isNotEmpty()) Text(hint, Modifier.padding(top = 6.dp), fontSize = 13.sp, color = Color(0xFFC0BFBC), textAlign = TextAlign.Center)
        if (action != null) Button(onClick = action.second, Modifier.padding(top = 12.dp)) { Text(action.first) }
    }
}

// Accessory key row

private data class K(val label: String, val usage: Int)

private val KEYS = listOf(
    K("Esc", 0x29), K("Tab", 0x2B), K("←", 0x50), K("↑", 0x52), K("↓", 0x51), K("→", 0x4F),
    K("⌫", 0x2A), K("⌦", 0x4C), K("⏎", 0x28),
) + (1..12).map { K("F$it", 0x3A + it - 1) } + listOf(
    K("Home", 0x4A), K("End", 0x4D), K("PgUp", 0x4B), K("PgDn", 0x4E),
)

internal fun stickyLabel(u: Int) = when (u) {
    CONTROL -> "⌃"
    OPTION -> "⌥"
    COMMAND -> "⌘"
    SHIFT -> "⇧"
    else -> "?"
}

@Composable
private fun ExtraKeys(kvm: Kvm, o: Options) {
    val sticky by kvm.input.sticky.collectAsState()
    val ctx = LocalContext.current
    Row(
        Modifier.fillMaxWidth().background(PanelBg).horizontalScroll(rememberScrollState()).padding(4.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        val now = o.macLayouts.let { if (o.macLayoutNow == 1) it.second else it.first }
        if (o.macLayouts.second != null) {
            Key(if (now == "abc") "ABC" else "RU", false, Color(0xFF99C1F1)) {
                // Let the user identify the active Mac layout because HID cannot read it.
                kvm.settings.update { it.copy(macLayoutNow = 1 - it.macLayoutNow) }
                Toast.makeText(ctx, tr("Current Mac layout: {0}", layout(if (now == "abc") o.macLayouts.second!! else "abc")?.name), Toast.LENGTH_SHORT).show()
            }
        }
        for (u in STICKY_KEYS) {
            val s = sticky[u] ?: Sticky.Off
            Key(stickyLabel(u) + if (s == Sticky.Locked) "̲" else "", s != Sticky.Off) {
                kvm.input.tapSticky(u, SystemClock.uptimeMillis())
            }
        }
        for (k in KEYS) Key(k.label, false) { kvm.input.tap(k.usage) }
    }
}

@Composable
private fun Key(label: String, active: Boolean, color: Color = Color.White, onClick: () -> Unit) {
    Box(
        Modifier.height(40.dp).widthIn(min = 44.dp).clip(RoundedCornerShape(6.dp))
            .background(if (active) Accent else Color(0xFF3A3A3A)).clickable(onClick = onClick).padding(horizontal = 10.dp),
        contentAlignment = Alignment.Center,
    ) { Text(label, color = color, fontSize = 16.sp) }
}

// Dialogs

@Composable
private fun SheetDialog(title: String, onClose: () -> Unit, content: @Composable () -> Unit) {
    Dialog(onDismissRequest = onClose) {
        Surface(shape = RoundedCornerShape(14.dp), color = PanelBg) {
            Column(Modifier.widthIn(max = 560.dp).padding(20.dp).verticalScroll(rememberScrollState())) {
                Row(verticalAlignment = Alignment.CenterVertically) {
                    Text(title, Modifier.weight(1f), fontSize = 20.sp, fontWeight = FontWeight.SemiBold)
                    TextButton(onClick = onClose) { Text(tr("Close")) }
                }
                content()
            }
        }
    }
}

@Composable
private fun Section(title: String) {
    Text(title, Modifier.padding(top = 18.dp, bottom = 6.dp), fontSize = 13.sp, color = Color(0xFF99C1F1), fontWeight = FontWeight.SemiBold)
}

@Composable
private fun <T> Choice(options: List<Pair<T, String>>, selected: T, onSelect: (T) -> Unit) {
    Row(Modifier.horizontalScroll(rememberScrollState()), horizontalArrangement = Arrangement.spacedBy(6.dp)) {
        for ((value, label) in options) FilterChip(selected = value == selected, onClick = { onSelect(value) }, label = { Text(label) })
    }
}

fun soundText(s: SoundState): String = when (s) {
    SoundState.Off -> tr("Off")
    SoundState.NoPermission -> tr("Allow Microphone to hear capture card audio")
    SoundState.NoCard -> tr("No capture card with audio")
    is SoundState.NoInput -> tr("Android does not list “{0}” as an audio input. This card cannot provide audio on this device.", s.name)
    SoundState.Sleeping -> tr("Audio will resume when the display wakes")
    is SoundState.Listening -> tr("Playing audio from “{0}” when the Mac produces sound", s.name)
    is SoundState.Failed -> tr("Audio error: {0}. Retrying…", s.why)
}

@Composable
private fun SettingsDialog(
    kvm: Kvm, o: Options, transport: Transport?, link: LinkState, onPair: () -> Unit, onSoundPermission: () -> Unit, onClose: () -> Unit,
) {
    val ctx = LocalContext.current
    val sound by kvm.sound.state.collectAsState()
    SheetDialog(tr("Settings"), onClose) {
        Section(tr("App language"))
        LanguagePicker(o.language) { code ->
            kvm.settings.update { it.copy(language = code) }
            KvmService.start(ctx)
        }
        Section(tr("Mac connection"))
        Text(linkText(link), fontSize = 14.sp)
        Text(tr("Connection type"), Modifier.padding(top = 10.dp), fontSize = 14.sp)
        Choice(listOf(null to tr("Automatic"), Transport.Classic to tr("Classic Bluetooth"), Transport.Le to "Bluetooth LE"), o.transport) {
            kvm.setTransport(it)
        }
        Text(
            tr("Current: {0}. Classic Bluetooth works like bluekvm on Linux. Bluetooth LE works like the Windows version and can be used when Classic HID is unavailable.", transport?.title?.let { tr(it) } ?: "—"),
            fontSize = 12.sp, color = Color.Gray,
        )
        Button(onClick = { onClose(); onPair() }, Modifier.padding(top = 8.dp)) { Text(tr("Pair again…")) }

        Section(tr("Control"))
        Choice(listOf(Mode.Trackpad to tr("Trackpad"), Mode.Touch to tr("Touch")), o.mode) { m -> kvm.settings.update { it.copy(mode = m) } }
        Text(tr("Pointer speed: {0}×", "%.1f".format(o.pointerSpeed)), Modifier.padding(top = 8.dp), fontSize = 14.sp)
        Slider(o.pointerSpeed, { v -> kvm.settings.update { it.copy(pointerSpeed = v) } }, valueRange = 0.5f..3f)
        Text(tr("Scroll speed: {0}×", "%.1f".format(o.scrollSpeed)), fontSize = 14.sp)
        Slider(o.scrollSpeed, { v -> kvm.settings.update { it.copy(scrollSpeed = v) } }, valueRange = 0.25f..4f)
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(tr("Reverse scrolling when Natural scrolling is off on the Mac"), Modifier.weight(1f), fontSize = 14.sp)
            Switch(o.reverseScroll, { v -> kvm.settings.update { it.copy(reverseScroll = v) } })
        }

        Section(tr("Gestures"))
        GestureHelp()

        Section(tr("Sleep"))
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(tr("Keep Mac awake"), Modifier.weight(1f), fontSize = 14.sp)
            Switch(o.stayAwake, { v -> kvm.settings.update { it.copy(stayAwake = v) } })
        }
        Text(
            tr("While connected, tap Shift on the Mac after 30 seconds of inactivity. This works with the display off and uses battery power."),
            fontSize = 12.sp, color = Color.Gray,
        )

        Section(tr("Keyboard"))
        Text(tr("On-screen keyboard"), fontSize = 14.sp)
        Choice(listOf(false to tr("System"), true to tr("Floating")), o.floatingKeyboard) { v ->
            kvm.settings.update { it.copy(floatingKeyboard = v) }
        }
        Text(
            tr("The system keyboard resizes the video and uses Android text input. The floating Mac keyboard sits over the video. Drag its title bar to move it or use − and + to resize."),
            fontSize = 12.sp, color = Color.Gray,
        )
        Text(tr("Mac keyboard type"), Modifier.padding(top = 8.dp), fontSize = 14.sp)
        Choice(listOf("ansi" to "ANSI", "iso" to "ISO", "jis" to "JIS"), o.keyboardType) { kvm.setKeyboardType(it) }
        Text(
            tr("If macOS asks you to identify the keyboard, select the same type here. This affects the grave accent key and the extra ISO key next to Shift."),
            fontSize = 12.sp, color = Color.Gray,
        )
        Text(tr("Mac input sources for typing"), Modifier.padding(top = 8.dp), fontSize = 14.sp)
        Choice(
            listOf(("abc" to "russian_pc") to tr("ABC and Russian – PC"), ("abc" to "russian") to tr("ABC and Russian"), ("abc" to null) to tr("ABC only")),
            o.macLayouts,
        ) { l -> kvm.settings.update { it.copy(macLayouts = l, macLayoutNow = 0) } }
        Text(tr("External keyboard modifiers"), Modifier.padding(top = 8.dp), fontSize = 14.sp)
        Choice(listOf(false to tr("As labeled: Win = Cmd"), true to tr("Mac layout: Alt = Cmd")), o.swapAltCmd) { v ->
            kvm.settings.update { it.copy(swapAltCmd = v) }
        }

        Section(tr("Video"))
        Choice(
            listOf(Triple(1920, 1080, 60) to "1080p · 60", Triple(1920, 1080, 30) to "1080p · 30", Triple(1280, 720, 60) to "720p · 60", Triple(1280, 720, 30) to "720p · 30"),
            Triple(o.videoWidth, o.videoHeight, o.videoFps),
        ) { (w, h, f) -> kvm.setQuality(w, h, f) }
        val v = kvm.capture.state.collectAsState().value
        if (v is VideoState.Streaming) {
            Text(tr("{0}: {1}×{2}, capture {3} fps, displayed {4}, decode {5} ms", v.name, v.width, v.height, v.fps, v.shown, "%.1f".format(v.decodeMs)), fontSize = 12.sp, color = Color.Gray)
        }

        Section(tr("Audio"))
        Row(verticalAlignment = Alignment.CenterVertically) {
            Text(tr("Play Mac audio"), Modifier.weight(1f), fontSize = 14.sp)
            Switch(o.sound, { kvm.setSound(it) })
        }
        Text(soundText(sound), fontSize = 14.sp)
        if (sound == SoundState.NoPermission) Button(onClick = onSoundPermission, Modifier.padding(top = 8.dp)) { Text(tr("Allow")) }
        Text(
            tr("Use the Android volume buttons to adjust your speakers or headphones. With the screen off, audio continues until the Mac has been silent for a minute. It resumes when the screen wakes. Android requires Microphone permission for capture card audio and shows a green dot. bluekvm uses the card’s audio input."),
            fontSize = 12.sp, color = Color.Gray,
        )

        Section(tr("About bluekvm") + "  " + BuildConfig.VERSION_NAME)
        Text(tr("bluekvm for Android · Control your Mac from a phone or tablet with HDMI capture and Bluetooth input."), fontSize = 13.sp)
        TextButton(onClick = {
            val cm = ctx.getSystemService(ClipboardManager::class.java)
            cm.setPrimaryClip(android.content.ClipData.newPlainText("bluekvm", diagnosticReport(o, transport, link, v, sound)))
            Toast.makeText(ctx, tr("Report copied to clipboard"), Toast.LENGTH_SHORT).show()
        }) { Text(tr("Copy report")) }
    }
}

/** Keep help text consistent with the gesture recognizer. */
@Composable
private fun GestureHelp() {
    val rows = listOf(
        tr("Tap") to tr("Click at the pointer in Trackpad mode or under your finger in Touch mode"),
        tr("Slide one finger") to tr("Move the pointer. In Touch mode, drag to pan a zoomed image."),
        tr("Tap, then drag") to tr("Select text or move a window"),
        tr("Long press") to tr("Right-click"),
        tr("Two-finger tap") to tr("Right-click"),
        tr("Slide two fingers") to tr("Scroll"),
        tr("Pinch") to tr("Zoom on this device"),
        tr("Three-finger tap") to tr("Show keyboard"),
        tr("Swipe up or down with three fingers") to tr("Mission Control or app windows"),
        tr("Swipe left or right with three fingers") to tr("Switch desktops"),
    )
    for ((g, what) in rows) {
        Row(Modifier.padding(vertical = 2.dp)) {
            Text(g, Modifier.width(150.dp), fontSize = 13.sp, fontWeight = FontWeight.SemiBold)
            Text(what, fontSize = 13.sp, color = Color(0xFFDEDDDA))
        }
    }
}

@Composable
private fun TypeDialog(kvm: Kvm, onClose: () -> Unit) {
    val ctx = LocalContext.current
    val clip = remember {
        ctx.getSystemService(ClipboardManager::class.java).primaryClip?.getItemAt(0)?.coerceToText(ctx)?.toString().orEmpty()
    }
    var text by remember { mutableStateOf(clip.take(20_000)) }
    var enter by remember { mutableStateOf(false) }
    var slow by remember { mutableStateOf(false) }
    val connected = kvm.linkState.collectAsState().value.acceptsInput
    SheetDialog(tr("Type on Mac"), onClose) {
        Text(tr("Send text as keystrokes. bluekvm switches Mac input sources using ⌃ Space."), fontSize = 13.sp, color = Color.Gray)
        OutlinedTextField(text, { text = it.take(20_000) }, Modifier.fillMaxWidth().height(160.dp).padding(top = 8.dp))
        Row(verticalAlignment = Alignment.CenterVertically) {
            Checkbox(enter, { enter = it }); Text(tr("Press Return at the end"), fontSize = 14.sp)
        }
        Row(verticalAlignment = Alignment.CenterVertically) {
            Checkbox(slow, { slow = it }); Text(tr("Type slowly for apps that miss fast keystrokes"), fontSize = 14.sp)
        }
        Button(
            onClick = {
                kvm.input.typeAll(text, if (slow) Speed.Slow else Speed.Normal, enter)
                Toast.makeText(ctx, tr("Typing {0} characters on Mac", text.length), Toast.LENGTH_SHORT).show()
                onClose()
            },
            enabled = connected && text.isNotEmpty(),
            modifier = Modifier.padding(top = 8.dp),
        ) { Text(if (connected) tr("Type") else tr("Mac disconnected")) }
    }
}
