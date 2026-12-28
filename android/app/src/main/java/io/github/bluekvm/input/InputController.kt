// Serialize touch, physical keyboard and on-screen input for the Mac.
//
// Tap a modifier for one action or double-tap to keep it held.
package io.github.bluekvm.input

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
import java.util.concurrent.CancellationException
import java.util.concurrent.CountDownLatch
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit
import kotlin.math.roundToInt

enum class Sticky { Off, Once, Locked }

/** On-screen modifiers in Mac order. */
val STICKY_KEYS = listOf(CONTROL, OPTION, COMMAND, SHIFT)

/** Idle interval in milliseconds before a Shift tap. */
const val STAY_AWAKE_MS = 30_000L

/** ReportSender recognizes this instance as a reset. Ordinary key-ups between strokes have identical bytes. */
internal val RELEASE_ALL = KeyboardState().report()

class InputController(
    /** Send one HID report. */
    private var sendReport: ((Report) -> Unit)?,
    /** Current source and alternate selected by Control + Space. */
    private val layouts: () -> Pair<Layout, Layout?>,
    /** Remember completed input source changes. */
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
    private var lastSentMs = System.nanoTime() / 1_000_000

    /** Serialize timed text and shortcut sequences. */
    private val jobs = Executors.newSingleThreadExecutor { Thread(it, "typing").apply { isDaemon = true } }
    private var session = Session()
    private var isCurrent: () -> Boolean = { true }
    private val active get() = sendReport != null && isCurrent()

    /** Only hold the input lock for a transition, never for planning, progress updates or delays. */
    private inner class Session {
        val cancelled = CountDownLatch(1)
        var pending = 0

        fun <T> step(block: () -> T): T = synchronized(this@InputController) {
            if (this !== session || !active) throw CancellationException()
            block()
        }

        fun pause(ms: Long) {
            if (cancelled.await(ms, TimeUnit.MILLISECONDS)) throw CancellationException()
        }

        fun sendFor(report: Report, ms: Long) {
            step { send(report) }
            pause(ms)
        }
    }

    @Synchronized
    private fun enqueue(block: Session.() -> Unit) {
        if (!active) return
        val current = session
        current.pending++
        jobs.execute {
            try {
                if (current.cancelled.count != 0L) current.block()
            } catch (_: CancellationException) {
                // The connection changed or releaseAll stopped this sequence.
            } finally {
                synchronized(this) { current.pending-- }
            }
        }
    }

    private fun send(report: Report) {
        lastSentMs = System.nanoTime() / 1_000_000
        sendReport?.invoke(report)
    }

    /** Send an idle Shift tap only after 30 seconds with no active input or held controls. */
    @Synchronized
    fun keepAwake(nowMs: Long = System.nanoTime() / 1_000_000): Boolean {
        if (!active || session.pending != 0) return false
        if (buttons != 0 || kbd.modifiers != 0 || kbd.keys.isNotEmpty() || stickyBits() != 0) return false
        if (nowMs - lastSentMs < STAY_AWAKE_MS) return false
        send(KeyboardState(1 shl (SHIFT - MOD_FIRST)).report())
        send(KeyboardState().report())
        lastSentMs = nowMs
        return true
    }

    // Mouse input

    @Synchronized
    fun apply(a: Action) {
        if (!active) return
        when (a) {
            is Action.Move -> {
                x = (a.x * ABS_MAX).roundToInt()
                y = (a.y * ABS_MAX).roundToInt()
                sendMouse()
            }
            is Action.Buttons -> {
                if (a.mask == buttons) return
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
    @Synchronized
    fun tapSticky(usage: Int, now: Long) {
        if (!active) return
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

    private fun pressSticky(): Boolean {
        val bits = stickyBits()
        if (bits or kbd.modifiers == kbd.modifiers) return false
        send(KeyboardState(kbd.modifiers or bits, kbd.keys.toMutableList()).report())
        return true
    }

    private fun releaseOnce() {
        val s = _sticky.value
        if (s.values.none { it == Sticky.Once }) return
        _sticky.value = s.mapValues { if (it.value == Sticky.Once) Sticky.Off else it.value }
        send(KeyboardState(kbd.modifiers or stickyBits(), kbd.keys.toMutableList()).report())
    }

    // Keyboard input

    /** Forward physical keyboard transitions. */
    @Synchronized
    fun key(usage: Int, down: Boolean) {
        if (!active) return
        val changed = if (down) kbd.press(usage) else kbd.release(usage)
        if (!changed) return
        send(KeyboardState(kbd.modifiers or stickyBits(), kbd.keys.toMutableList()).report())
        if (!down && usage !in 0xE0..0xE7) releaseOnce()
    }

    /** Use real key transitions so macOS controls repeat for the floating keyboard. */
    fun softKey(usage: Int, down: Boolean) {
        enqueue {
            if (down && step { pressSticky() }) pause(15)
            step { key(usage, down) }
        }
    }

    /** Tap an on-screen action key with the current sticky modifiers. */
    fun tap(usage: Int, extraModifiers: Int = 0) {
        enqueue {
            val (held, physical) = step { (stickyBits() or kbd.modifiers) to kbd.modifiers }
            val bits = held or extraModifiers
            if (bits != physical) sendFor(KeyboardState(bits).report(), 15)
            tapKey(usage, bits, held)
        }
    }

    private fun Session.tapKey(usage: Int, bits: Int, held: Int) {
        sendFor(KeyboardState(bits, mutableListOf(usage)).report(), 15)
        step {
            send(KeyboardState(held).report())
            releaseOnce()
            if (stickyBits() == 0) send(kbd.report())
        }
    }

    /** Schedule modifier and main-key transitions with explicit delays. */
    fun chord(key: MacKey) {
        enqueue {
            holdChord(key.modifiers, key.key)
            if (key == MacKey.InputSource) step { onLayoutSwitched() }
        }
    }

    /** Use production chord timing for arbitrary test combinations. */
    fun chord(modifiers: List<Int>, key: Int) {
        enqueue { holdChord(modifiers, key) }
    }

    /** Dry-run cleanup must run even when earlier input was cancelled. */
    @Synchronized
    fun afterQueued(block: () -> Unit) {
        if (!jobs.isShutdown) jobs.execute(block)
    }

    /** Map three-finger swipes to Control + arrow commands. */
    fun swipe(s: Swipe) {
        chord(listOf(CONTROL), s.arrow)
    }

    private fun Session.holdChord(modifiers: List<Int>, key: Int) {
        val k = KeyboardState()
        modifiers.forEach { k.press(it) }
        sendFor(k.report(), 100)
        k.press(key)
        sendFor(k.report(), 100)
        k.release(key)
        sendFor(k.report(), 30)
        step { send(KeyboardState().report()) }
    }

    // Text entry

    /** Convert committed text to physical keystrokes for the current Mac input source. */
    fun type(text: String) {
        if (text.isEmpty()) return
        enqueue {
            val (current, other) = layouts()
            val bits = step { stickyBits() }
            if (bits != 0 && text.codePointCount(0, text.length) == 1) {
                // With Command held, treat C as a shortcut.
                val c = text.codePointAt(0)
                val key = current.keyFor(c) ?: other?.keyFor(c)
                if (key != null) {
                    val modifiers = bits or typerToHid(key.second)
                    sendFor(KeyboardState(modifiers).report(), 15)
                    tapKey(key.first, modifiers, bits)
                    return@enqueue
                }
            }
            val p = plan(text, current, other, keyboardType(), restore = false)
            for (step in p.steps) {
                sendFor(step.report, Speed.Normal.waitMs(step.pause).coerceAtLeast(if (step.pause == Pause.Key) 10L else 0L))
            }
            if (p.endLayout == 1) step { onLayoutSwitched() }
        }
    }

    /** Type clipboard content with the same delays and layout restoration as desktop. */
    fun typeAll(text: String, speed: Speed, pressReturn: Boolean, progress: (Int, Int) -> Unit = { _, _ -> }) {
        enqueue {
            val (current, other) = layouts()
            val p = plan(text, current, other, keyboardType())
            if (pressReturn) p.pressReturn()
            for (s in p.steps) {
                step { send(s.report) }
                progress(s.done, p.total)
                pause(speed.waitMs(s.pause))
            }
        }
    }

    /** Release all Mac input on focus loss or shutdown. */
    @Synchronized
    fun releaseAll() {
        session.cancelled.countDown()
        session = Session()
        kbd.clear()
        _sticky.value = STICKY_KEYS.associateWith { Sticky.Off }
        lastStickyTap = 0L to 0
        send(RELEASE_ALL)
        if (buttons != 0) {
            buttons = 0
            sendMouse()
        }
    }

    /** Stop work bound to the previous connection before accepting new input. */
    @Synchronized
    internal fun setOutput(output: ((Report) -> Unit)?, isCurrent: () -> Boolean = { true }) {
        if (jobs.isShutdown) return
        releaseAll()
        sendReport = output
        this.isCurrent = isCurrent
    }

    @Synchronized
    fun close() {
        setOutput(null)
        jobs.shutdown()
    }

    /** Control, Shift and Option use the same modifier bits in the typer and HID reports. */
    private fun typerToHid(bits: Int) = bits
}
