// Move and resize the floating keyboard over the Mac image without shrinking the video.
package io.github.bluekvm.ui

import android.os.SystemClock
import android.view.HapticFeedbackConstants
import android.widget.Toast
import io.github.bluekvm.tr
import androidx.compose.foundation.background
import androidx.compose.foundation.clickable
import androidx.compose.foundation.gestures.awaitEachGesture
import androidx.compose.foundation.gestures.awaitFirstDown
import androidx.compose.foundation.gestures.detectDragGestures
import androidx.compose.foundation.gestures.waitForUpOrCancellation
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxWithConstraints
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxHeight
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.offset
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.layout.width
import androidx.compose.foundation.layout.widthIn
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableFloatStateOf
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.rememberUpdatedState
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.draw.clip
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.input.pointer.pointerInput
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalDensity
import androidx.compose.ui.platform.LocalView
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.IntOffset
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import io.github.bluekvm.Kvm
import io.github.bluekvm.Options
import io.github.bluekvm.hid.SHIFT
import io.github.bluekvm.input.GLOBE_KEY
import io.github.bluekvm.input.KEYBOARD_COLUMNS
import io.github.bluekvm.input.KeyCap
import io.github.bluekvm.input.STICKY_KEYS
import io.github.bluekvm.input.Sticky
import io.github.bluekvm.input.macKeyboardRows
import io.github.bluekvm.input.text
import io.github.bluekvm.input.wireUsage
import io.github.bluekvm.link.LinkState
import io.github.bluekvm.typer.ABC
import io.github.bluekvm.typer.layout
import kotlin.math.roundToInt

private const val GLOBE = ""
private const val GRIP = ""
private val BASE_KEY = 34.dp
private val KeyBg = Color(0xFF3A3A3A)
private const val SCALE_MIN = 0.6f
private const val SCALE_MAX = 1.6f

@Composable
fun FloatingKeyboard(kvm: Kvm, o: Options, onClose: () -> Unit) {
    val sticky by kvm.input.sticky.collectAsState()
    val ctx = LocalContext.current
    val density = LocalDensity.current
    val iso = o.keyboardType == "iso"
    val now = if (o.macLayoutNow == 1) o.macLayouts.second else o.macLayouts.first
    val current = now?.let { layout(it) } ?: ABC
    val shifted = (sticky[SHIFT] ?: Sticky.Off) != Sticky.Off
    val rows = remember(iso) { macKeyboardRows(iso) }
    var x by remember { mutableFloatStateOf(o.floatingX) }
    var y by remember { mutableFloatStateOf(o.floatingY) }

    fun rescale(step: Float) = kvm.settings.update {
        it.copy(floatingScale = (it.floatingScale + step).coerceIn(SCALE_MIN, SCALE_MAX))
    }

    BoxWithConstraints(Modifier.fillMaxSize()) {
        val gap = 4.dp
        val unit = minOf(BASE_KEY * o.floatingScale, (maxWidth - gap * 2) / KEYBOARD_COLUMNS)
        val rowHeight = unit * 1.05f
        val topRowHeight = unit * 0.7f
        val headerHeight = maxOf(unit * 0.85f, 28.dp)
        val width = unit * KEYBOARD_COLUMNS + gap * 2
        val height = headerHeight + topRowHeight + rowHeight * (rows.size - 1) + gap * 2
        val freeX = with(density) { (maxWidth - width).toPx() }.coerceAtLeast(0f)
        val freeY = with(density) { (maxHeight - height).toPx() }.coerceAtLeast(0f)
        Column(
            Modifier
                .offset { IntOffset((x * freeX).roundToInt(), (y * freeY).roundToInt()) }
                .size(width, height)
                .clip(RoundedCornerShape(10.dp))
                .background(PanelBg.copy(alpha = 0.88f))
                // Consume touches in the gaps between keys.
                .pointerInput(Unit) { awaitEachGesture { awaitFirstDown(requireUnconsumed = false); waitForUpOrCancellation() } }
                .padding(gap),
        ) {
            Row(Modifier.fillMaxWidth().height(headerHeight), verticalAlignment = Alignment.CenterVertically) {
                if (o.macLayouts.second != null) {
                    HeaderButton(if (now == "abc") "ABC" else "RU", Color(0xFF99C1F1)) {
                        // Let the user identify the active Mac layout because HID cannot read it.
                        kvm.settings.update { it.copy(macLayoutNow = 1 - it.macLayoutNow) }
                        Toast.makeText(ctx, tr("Current Mac layout: {0}", layout(if (now == "abc") o.macLayouts.second!! else "abc")?.name), Toast.LENGTH_SHORT).show()
                    }
                }
                Box(
                    Modifier.weight(1f).fillMaxHeight().pointerInput(freeX, freeY) {
                        detectDragGestures(
                            onDragEnd = { kvm.settings.update { it.copy(floatingX = x, floatingY = y) } },
                        ) { change, drag ->
                            change.consume()
                            if (freeX > 0) x = (x + drag.x / freeX).coerceIn(0f, 1f)
                            if (freeY > 0) y = (y + drag.y / freeY).coerceIn(0f, 1f)
                        }
                    },
                    contentAlignment = Alignment.Center,
                ) { Text(GRIP, fontFamily = Lucide, fontSize = 16.sp, color = Color.Gray) }
                HeaderButton("−", Color.White) { rescale(-0.1f) }
                HeaderButton("+", Color.White) { rescale(0.1f) }
                HeaderButton("×", Color.White, onClick = onClose)
            }
            rows.forEachIndexed { i, row ->
                Row(Modifier.height(if (i == 0) topRowHeight else rowHeight)) {
                    for (cap in row) {
                        val state = sticky[cap.usage] ?: Sticky.Off
                        KeyView(
                            cap = cap,
                            text = if (cap.usage in STICKY_KEYS) stickyLabel(cap.usage) + if (state == Sticky.Locked) "̲" else "" else cap.text(current, shifted),
                            width = unit * cap.width,
                            active = state != Sticky.Off,
                            fontSize = unit.value * if (cap.small) 0.3f else 0.42f,
                            onDown = { press(kvm, cap, iso) },
                            onUp = { release(kvm, cap, iso) },
                        )
                    }
                }
            }
        }
    }
}

private fun press(kvm: Kvm, cap: KeyCap, iso: Boolean) {
    if (kvm.linkState.value !is LinkState.Connected) kvm.reconnect()
    when (cap.usage) {
        GLOBE_KEY -> kvm.switchMacLayout()
        in STICKY_KEYS -> kvm.input.tapSticky(cap.usage, SystemClock.uptimeMillis())
        else -> kvm.input.softKey(wireUsage(cap.usage, iso), true)
    }
}

private fun release(kvm: Kvm, cap: KeyCap, iso: Boolean) {
    if (cap.usage != GLOBE_KEY && cap.usage !in STICKY_KEYS) kvm.input.softKey(wireUsage(cap.usage, iso), false)
}

@Composable
private fun HeaderButton(label: String, color: Color, onClick: () -> Unit) {
    Box(
        Modifier.fillMaxHeight().widthIn(min = 40.dp).clip(RoundedCornerShape(6.dp)).clickable(onClick = onClick).padding(horizontal = 8.dp),
        contentAlignment = Alignment.Center,
    ) { Text(label, color = color, fontSize = 14.sp, maxLines = 1) }
}

@Composable
private fun KeyView(cap: KeyCap, text: String, width: Dp, active: Boolean, fontSize: Float, onDown: () -> Unit, onUp: () -> Unit) {
    var pressed by remember { mutableStateOf(false) }
    val view = LocalView.current
    val down by rememberUpdatedState(onDown)
    val up by rememberUpdatedState(onUp)
    Box(
        Modifier.width(width).fillMaxHeight().padding(1.dp).clip(RoundedCornerShape(5.dp))
            .background(if (pressed || active) Accent else KeyBg)
            .pointerInput(Unit) {
                awaitEachGesture {
                    val first = awaitFirstDown(requireUnconsumed = false)
                    first.consume()
                    pressed = true
                    view.performHapticFeedback(HapticFeedbackConstants.KEYBOARD_TAP)
                    down()
                    // Keep the key down through pointer drift and release it even when the key leaves
                    // composition.
                    try {
                        do {
                            val event = awaitPointerEvent()
                            event.changes.forEach { if (it.id == first.id) it.consume() }
                        } while (event.changes.any { it.id == first.id && it.pressed })
                    } finally {
                        pressed = false
                        up()
                    }
                }
            },
        contentAlignment = Alignment.Center,
    ) {
        if (cap.usage == GLOBE_KEY) Text(GLOBE, fontFamily = Lucide, fontSize = fontSize.sp, color = Color.White)
        else Text(text, fontFamily = FontFamily.Default, fontSize = fontSize.sp, color = Color.White, maxLines = 1, softWrap = false)
    }
}
