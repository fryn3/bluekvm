// Serialize touch, physical keyboard and on-screen input for the Mac.
//
// Tap a modifier for one action or double-tap to keep it held.
package io.github.bluekvm.input

import io.github.bluekvm.Log
import io.github.bluekvm.hid.ABS_MAX
import io.github.bluekvm.hid.COMMAND
import io.github.bluekvm.hid.CONTROL
import io.github.bluekvm.hid.KeyboardState
import io.github.bluekvm.hid.MOD_FIRST
import io.github.bluekvm.hid.MacKey
import io.github.bluekvm.hid.OPTION
import io.github.bluekvm.hid.Report
import io.github.bluekvm.hid.SHIFT
import io.github.bluekvm.hid.mouseReport
import io.github.bluekvm.typer.Layout
import io.github.bluekvm.typer.Pause
import io.github.bluekvm.typer.Speed
import io.github.bluekvm.typer.plan
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import java.util.concurrent.Executors
import kotlin.math.roundToInt

enum class Sticky { Off, Once, Locked }

/** On-screen modifiers in Mac order. */
val STICKY_KEYS = listOf(CONTROL, OPTION, COMMAND, SHIFT)

/** Idle interval in milliseconds before a Shift tap. */
const val STAY_AWAKE_MS = 30_000L

class InputController(
    /** Send one HID report. */
    private val sendReport: (Report) -> Unit,
    /** Current source and alternate selected by Control + Space. */
    private val layouts: () -> Pair<Layout, Layout?>,
    /** Remember changes made during automatic typing. */
    private val onLayoutSwitched: () -> Unit,
    private val keyboardType: () -> String,
) {
    private val kbd = KeyboardState()
    private var buttons = 0
    private var x = ABS_MAX / 2
    private var y = ABS_MAX / 2
    private val _sticky = MutableStateFlow(STICKY_KEYS.associateWith { Sticky.Off })
    val sticky: StateFlow<Map<Int, Sticky>> = _sticky
    private var lastStickyTap = 0L to 0
    /** Monotonic time of the most recent report in milliseconds. */
    @Volatile private var lastSentMs = System.nanoTime() / 1_000_000

    /** Serialize timed text and shortcut sequences. */
    private val jobs = Executors.newSingleThreadExecutor { Thread(it, "typing").apply { isDaemon = true } }

    private fun send(report: Report) {
        lastSentMs = System.nanoTime() / 1_000_000
        sendReport(report)
    }

    /** Send an idle Shift tap only after 30 seconds with no active input or held controls. */
    fun keepAwake(nowMs: Long = System.nanoTime() / 1_000_000): Boolean {
        if (buttons != 0 || kbd.modifiers != 0 || kbd.keys.isNotEmpty() || stickyBits() != 0) return false
        if (nowMs - lastSentMs < STAY_AWAKE_MS) return false
        send(KeyboardState(1 shl (SHIFT - MOD_FIRST)).report())
        send(KeyboardState().report())
        lastSentMs = nowMs
        return true
    }

    // Mouse input

    fun apply(a: Action) {
        when (a) {
            is Action.Move -> {
                x = (a.x * ABS_MAX).roundToInt()
                y = (a.y * ABS_MAX).roundToInt()
                sendMouse()
            }
            is Action.Buttons -> {
                if (a.mask != 0 && buttons == 0) pressSticky()
                buttons = a.mask
                sendMouse()
                if (a.mask == 0) releaseOnce()
            }
            is Action.Scroll -> send(mouseReport(buttons, x, y, a.wheel, a.pan))
            else -> {}
        }
    }

    private fun sendMouse() = send(mouseReport(buttons, x, y))

    // Sticky modifiers

    /** Tap once for the next action or twice to latch. */
    fun tapSticky(usage: Int, now: Long) {
        val cur = _sticky.value[usage] ?: return
        val double = lastStickyTap.second == usage && now - lastStickyTap.first < 350
        lastStickyTap = now to usage
        val next = when {
            double && cur == Sticky.Once -> Sticky.Locked
            cur == Sticky.Off -> Sticky.Once
            else -> Sticky.Off
        }
        _sticky.value = _sticky.value + (usage to next)
        // Release a latched modifier immediately if the Mac may still see it pressed.
        if (next == Sticky.Off) send(KeyboardState(kbd.modifiers or stickyBits(), kbd.keys.toMutableList()).report())
    }

    private fun stickyBits(): Int = _sticky.value.entries
        .filter { it.value != Sticky.Off }
        .fold(0) { acc, e -> acc or (1 shl (e.key - MOD_FIRST)) }

    private fun pressSticky() {
        val bits = stickyBits()
        if (bits == 0) return
        send(KeyboardState(kbd.modifiers or bits, kbd.keys.toMutableList()).report())
    }

    private fun releaseOnce() {
        val s = _sticky.value
        if (s.values.none { it == Sticky.Once }) return
        _sticky.value = s.mapValues { if (it.value == Sticky.Once) Sticky.Off else it.value }
        send(KeyboardState(kbd.modifiers or stickyBits(), kbd.keys.toMutableList()).report())
    }

    // Keyboard input

    /** Forward physical keyboard transitions. */
    fun key(usage: Int, down: Boolean) {
        val changed = if (down) kbd.press(usage) else kbd.release(usage)
        if (!changed) return
        send(KeyboardState(kbd.modifiers or stickyBits(), kbd.keys.toMutableList()).report())
        if (!down && usage !in 0xE0..0xE7) releaseOnce()
    }

    /** Use real key transitions so macOS controls repeat for the floating keyboard. */
    fun softKey(usage: Int, down: Boolean) {
        jobs.execute {
            if (down) {
                val bits = stickyBits()
                if (bits or kbd.modifiers != kbd.modifiers) {
                    send(KeyboardState(kbd.modifiers or bits, kbd.keys.toMutableList()).report())
                    Thread.sleep(15)
                }
                kbd.press(usage)
                send(KeyboardState(kbd.modifiers or bits, kbd.keys.toMutableList()).report())
            } else {
                kbd.release(usage)
                send(KeyboardState(kbd.modifiers or stickyBits(), kbd.keys.toMutableList()).report())
                releaseOnce()
            }
        }
    }

    /** Tap an on-screen action key with the current sticky modifiers. */
    fun tap(usage: Int, extraModifiers: Int = 0) {
        jobs.execute {
            val bits = stickyBits() or extraModifiers or kbd.modifiers
            if (bits != kbd.modifiers) {
                send(KeyboardState(bits).report())
                Thread.sleep(15)
            }
            send(KeyboardState(bits, mutableListOf(usage)).report())
            Thread.sleep(15)
            send(KeyboardState(bits).report())
            releaseOnce()
            if (_sticky.value.values.none { it != Sticky.Off }) send(kbd.report())
        }
    }

    /** Schedule modifier and main-key transitions with explicit delays. */
    fun chord(key: MacKey) {
        jobs.execute { holdChord(key.modifiers, key.key) }
    }

    /** Use production chord timing for arbitrary test combinations. */
    fun chord(modifiers: List<Int>, key: Int) {
        jobs.execute { holdChord(modifiers, key) }
    }

    /** Run a test callback after earlier typing operations complete. */
    fun afterQueued(block: () -> Unit) {
        jobs.execute(block)
    }

    /** Map three-finger swipes to Control + arrow commands. */
    fun swipe(s: Swipe) {
        jobs.execute { holdChord(listOf(CONTROL), s.arrow) }
    }

    private fun holdChord(modifiers: List<Int>, key: Int) {
        val k = KeyboardState()
        modifiers.forEach { k.press(it) }
        send(k.report())
        Thread.sleep(100)
        k.press(key)
        send(k.report())
        Thread.sleep(100)
        k.release(key)
        send(k.report())
        Thread.sleep(30)
        send(KeyboardState().report())
    }

    // Text entry

    /** Convert committed text to physical keystrokes for the current Mac input source. */
    fun type(text: String) {
        if (text.isEmpty()) return
        val bits = stickyBits()
        if (bits != 0 && text.codePointCount(0, text.length) == 1) {
            // With Command held, treat C as a shortcut.
            val (current, other) = layouts()
            val c = text.codePointAt(0)
            val key = current.keyFor(c) ?: other?.keyFor(c)
            if (key != null) {
                jobs.execute {
                    send(KeyboardState(bits or typerToHid(key.second)).report())
                    Thread.sleep(15)
                    send(KeyboardState(bits or typerToHid(key.second), mutableListOf(key.first)).report())
                    Thread.sleep(15)
                    send(KeyboardState(bits).report())
                    releaseOnce()
                    if (_sticky.value.values.none { it != Sticky.Off }) send(kbd.report())
                }
                return
            }
        }
        jobs.execute {
            val (current, other) = layouts()
            val p = plan(text, current, other, keyboardType(), restore = false)
            if (p.skipped.isNotEmpty()) Log.i("typing: skipped ${p.skipped.size} characters unavailable in Mac layouts")
            for (step in p.steps) {
                send(step.report)
                Thread.sleep(Speed.Normal.waitMs(step.pause).coerceAtLeast(if (step.pause == Pause.Key) 10L else 0L))
            }
            if (p.endLayout == 1) onLayoutSwitched()
        }
    }

    /** Type clipboard content with the same delays and layout restoration as desktop. */
    fun typeAll(text: String, speed: Speed, pressReturn: Boolean, progress: (Int, Int) -> Unit = { _, _ -> }) {
        jobs.execute {
            val (current, other) = layouts()
            val p = plan(text, current, other, keyboardType())
            if (pressReturn) p.pressReturn()
            for (step in p.steps) {
                send(step.report)
                progress(step.done, p.total)
                Thread.sleep(speed.waitMs(step.pause))
            }
        }
    }

    /** Release all Mac input on focus loss or shutdown. */
    fun releaseAll() {
        kbd.clear()
        buttons = 0
        send(KeyboardState().report())
        sendMouse()
    }

    fun close() {
        jobs.shutdownNow()
    }

    /** Control, Shift and Option use the same modifier bits in the typer and HID reports. */
    private fun typerToHid(bits: Int) = bits
}
