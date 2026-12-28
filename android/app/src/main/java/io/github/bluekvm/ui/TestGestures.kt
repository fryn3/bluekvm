// Dedicated debug builds with -PtestInput=true accept semicolon-separated adb test steps. Events traverse
// Compose, gestures, reports and Bluetooth. Coordinates are fractions of the image. Examples include
// tap:0.5,0.5, long, drag, tapdrag, two, scroll, pinch, three, touch and wait. Use sticky, press, cursor, type,
// print or ime to test input. dry:1 logs reports without transmitting. log:1 also transmits. Changes to mode,
// float and reverse persist, so restore the original settings after testing.
package io.github.bluekvm.ui

import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import android.view.MotionEvent
import android.view.inputmethod.EditorInfo
import io.github.bluekvm.BuildConfig
import io.github.bluekvm.DiagnosticLog
import io.github.bluekvm.Kvm
import io.github.bluekvm.Log
import io.github.bluekvm.hid.COMMAND
import io.github.bluekvm.hid.CONTROL
import io.github.bluekvm.hid.KEYBOARD_ID
import io.github.bluekvm.hid.MOUSE_ID
import io.github.bluekvm.hid.OPTION
import io.github.bluekvm.hid.Report
import io.github.bluekvm.hid.SHIFT
import io.github.bluekvm.input.Action
import io.github.bluekvm.input.Mode
import io.github.bluekvm.typer.Speed

class TestGestures(private val view: VideoSurface, private val kvm: Kvm) {
    private val main = Handler(Looper.getMainLooper())
    private var at = 0L
    private var downTime = 0L

    fun run(script: String) {
        at = SystemClock.uptimeMillis() + 300
        Log.i("gesture test: started")
        for (step in script.split(';').map { it.trim() }.filter { it.isNotEmpty() }) {
            val name = step.substringBefore(':')
            val a = step.substringAfter(':', "").split(',').filter { it.isNotEmpty() }
            val n = a.mapNotNull { it.toFloatOrNull() }
            when (name) {
                "wait" -> at += ((n.getOrElse(0) { 1f }) * 1000).toLong()
                "tap" -> { touch(listOf(p(n[0], n[1])), listOf(p(n[0], n[1])), 60); at += 400 }
                "long" -> { touch(listOf(p(n[0], n[1])), listOf(p(n[0], n[1])), 800); at += 400 }
                "drag" -> { touch(listOf(p(n[0], n[1])), listOf(p(n[2], n[3])), 500); at += 400 }
                "tapdrag" -> {
                    touch(listOf(p(n[0], n[1])), listOf(p(n[0], n[1])), 60)
                    at += 120
                    touch(listOf(p(n[0], n[1])), listOf(p(n[2], n[3])), 600)
                    at += 400
                }
                "two" -> {
                    val c = p(n[0], n[1])
                    val d = 40f * view.resources.displayMetrics.density
                    val pts = listOf(c.first - d to c.second, c.first + d to c.second)
                    touch(pts, pts, 80)
                    at += 400
                }
                "scroll" -> {
                    val c = p(n[0], n[1])
                    val d = 40f * view.resources.displayMetrics.density
                    val dx = n[2] * view.viewport.width
                    val dy = n[3] * view.viewport.height
                    touch(
                        listOf(c.first - d to c.second, c.first + d to c.second),
                        listOf(c.first - d + dx to c.second + dy, c.first + d + dx to c.second + dy), 500,
                    )
                    at += 400
                }
                "pinch" -> {
                    val c = p(n[0], n[1])
                    val d = 60f * view.resources.displayMetrics.density
                    val k = n.getOrElse(2) { 2f }
                    touch(
                        listOf(c.first - d to c.second, c.first + d to c.second),
                        listOf(c.first - d * k to c.second, c.first + d * k to c.second), 500,
                    )
                    at += 400
                }
                "three" -> {
                    val c = p(0.5f, 0.5f)
                    val d = 50f * view.resources.displayMetrics.density
                    val m = 120f * view.resources.displayMetrics.density
                    val (dx, dy) = when (a.getOrNull(0)) {
                        "up" -> 0f to -m
                        "down" -> 0f to m
                        "left" -> -m to 0f
                        "right" -> m to 0f
                        else -> 0f to 0f
                    }
                    val from = listOf(c.first - d to c.second, c.first to c.second, c.first + d to c.second)
                    touch(from, from.map { it.first + dx to it.second + dy }, if (dx == 0f && dy == 0f) 80 else 300)
                    at += 400
                }
                "touch" -> {
                    val pts = n.dropLast(3).chunked(2).map { p(it[0], it[1]) }
                    val (dx, dy, ms) = n.takeLast(3)
                    touch(pts, pts.map { it.first + dx * view.viewport.width to it.second + dy * view.viewport.height }, ms.toLong())
                    at += 400
                }
                "mode" -> {
                    val mode = Mode.entries.firstOrNull { it.name == a.firstOrNull() }
                    if (mode == null) Log.w("gesture test: unknown mode")
                    else later { kvm.settings.update { it.copy(mode = mode) } }
                }
                "float" -> later { kvm.settings.update { it.copy(floatingKeyboard = a[0] == "1") } }
                "reverse" -> later { kvm.settings.update { it.copy(reverseScroll = a[0] == "1") } }
                "sticky" -> {
                    val modifier = MODIFIERS[a.firstOrNull()]
                    if (modifier == null) Log.w("gesture test: unknown modifier")
                    else later { kvm.input.tapSticky(modifier, SystemClock.uptimeMillis()) }
                }
                "press" -> {
                    val parts = a.firstOrNull().orEmpty().split('+')
                    val mods = parts.dropLast(1).mapNotNull { MODIFIERS[it] }
                    val key = usage(parts.last())
                    if (mods.size != parts.size - 1 || key == null) Log.w("gesture test: unknown shortcut")
                    else later { kvm.input.chord(mods, key) }
                }
                "cursor" -> later {
                    view.gestures.setCursor(n[0].toDouble(), n[1].toDouble())
                    kvm.input.apply(Action.Move(n[0].toDouble(), n[1].toDouble()))
                }
                "type" -> { val text = step.substringAfter(':'); later { kvm.input.type(text) } }
                "print" -> { val text = step.substringAfter(':'); later { kvm.input.typeAll(text, Speed.Normal, pressReturn = false) } }
                "ime" -> { val text = step.substringAfter(':'); later { view.onCreateInputConnection(EditorInfo()).commitText(text, 1) } }
                "dry" -> later {
                    if (a[0] == "1") {
                        if (dryLayout == null) dryLayout = kvm.settings.options.value.macLayoutNow
                        kvm.reportHook = { r -> Log.traceTestReport(r); false }
                    } else {
                        afterTyping()
                    }
                }
                "log" -> later { kvm.reportHook = if (a[0] == "1") ({ r -> Log.traceTestReport(r); true }) else null }
                else -> Log.w("gesture test: unknown step")
            }
        }
        // Always clear dry mode so subsequent keep-awake input reaches the Mac.
        post(at + 500) { afterTyping() }
    }

    /** Remember the real source before a dry run changes the local layout state. */
    private var dryLayout: Int? = null

    /**
     * Wait for queued typing before disabling dry mode or logging so a long operation cannot spill into real
     * input.
     */
    private fun afterTyping() = kvm.input.afterQueued {
        main.post {
            dryLayout?.let { l -> kvm.settings.update { it.copy(macLayoutNow = l) } }
            dryLayout = null
            kvm.reportHook = null
        }
    }

    /** Schedule non-touch steps between gestures. */
    private fun later(block: () -> Unit) {
        post(at, block)
        at += 200
    }

    private fun usage(name: String): Int? = when {
        name.length == 1 && name[0] in 'a'..'z' -> 0x04 + (name[0] - 'a')
        else -> mapOf(
            "return" to 0x28, "esc" to 0x29, "tab" to 0x2B, "space" to 0x2C, "right" to 0x4F, "left" to 0x50,
            "down" to 0x51, "up" to 0x52, "f13" to 0x68,
        )[name]
    }

    /** Convert image fractions to screen coordinates. */
    private fun p(x: Float, y: Float): Pair<Float, Float> =
        view.viewport.offX + x * view.viewport.width to view.viewport.offY + y * view.viewport.height

    /** Press at the initial positions, move over the requested duration and release. */
    private fun touch(from: List<Pair<Float, Float>>, to: List<Pair<Float, Float>>, ms: Long) {
        val count = from.size
        val steps = (ms / 16).coerceAtLeast(1)
        val start = at
        post(start) { downTime = SystemClock.uptimeMillis(); emit(MotionEvent.ACTION_DOWN, 0, listOf(from[0])) }
        for (i in 1 until count) post(start + i * 5L) { emit(MotionEvent.ACTION_POINTER_DOWN, i, from.take(i + 1)) }
        val moveStart = start + count * 5L
        for (s in 1..steps) {
            val k = s.toFloat() / steps
            val pts = from.indices.map { from[it].first + (to[it].first - from[it].first) * k to from[it].second + (to[it].second - from[it].second) * k }
            post(moveStart + s * ms / steps) { emit(MotionEvent.ACTION_MOVE, 0, pts) }
        }
        val end = moveStart + ms + 10
        for (i in count - 1 downTo 1) post(end + (count - 1 - i) * 5L) { emit(MotionEvent.ACTION_POINTER_UP, i, to.take(i + 1)) }
        post(end + count * 5L) { emit(MotionEvent.ACTION_UP, 0, listOf(to[0])) }
        at = end + count * 5L
    }

    private fun post(t: Long, block: () -> Unit) {
        main.postAtTime(block, t)
    }

    private fun emit(action: Int, index: Int, pts: List<Pair<Float, Float>>) {
        val props = Array(pts.size) { MotionEvent.PointerProperties().apply { id = it; toolType = MotionEvent.TOOL_TYPE_FINGER } }
        // Dispatch window coordinates from the root so test input follows real touch routing.
        val at = IntArray(2).also { view.getLocationInWindow(it) }
        val coords = Array(pts.size) { MotionEvent.PointerCoords().apply { x = pts[it].first + at[0]; y = pts[it].second + at[1]; pressure = 1f; size = 1f } }
        val act = if (action == MotionEvent.ACTION_POINTER_DOWN || action == MotionEvent.ACTION_POINTER_UP) {
            action or (index shl MotionEvent.ACTION_POINTER_INDEX_SHIFT)
        } else action
        val e = MotionEvent.obtain(downTime, SystemClock.uptimeMillis(), act, pts.size, props, coords, 0, 0, 1f, 1f, 0, 0,
            android.view.InputDevice.SOURCE_TOUCHSCREEN, 0)
        view.rootView.dispatchTouchEvent(e)
        e.recycle()
    }

    private companion object {
        val MODIFIERS = mapOf("cmd" to COMMAND, "ctrl" to CONTROL, "opt" to OPTION, "shift" to SHIFT)
    }
}

/** Only the explicit dry:1 and log:1 test steps may trace input, and only in dedicated builds. */
internal fun DiagnosticLog.traceTestReport(r: Report) {
    if (!BuildConfig.DEBUG || !BuildConfig.TEST_INPUT) return
    val b = r.bytes.map { it.toInt() and 0xFF }
    val description = when (r.id) {
        MOUSE_ID -> "mouse buttons ${b[1]} x ${(b[2] or (b[3] shl 8)) * 100 / 32767}% y ${(b[4] or (b[5] shl 8)) * 100 / 32767}% " +
            "wheel ${r.bytes[6]} pan ${r.bytes[7]}"
        KEYBOARD_ID -> "keyboard modifiers %02x keys %s".format(b[1], b.drop(3).filter { it != 0 }.joinToString(",") { "%02x".format(it) })
        else -> r.hex()
    }
    d("report: $description")
}
