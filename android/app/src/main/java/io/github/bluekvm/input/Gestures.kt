// Map touch gestures to Mac input in Trackpad and Touch modes.
//
// Trackpad uses relative motion. Touch uses absolute positions and pans a zoomed view. Both support taps,
// dragging, two-finger scrolling and three-finger commands.
//
// Keep gesture recognition in pure Kotlin so tests can replay touch sequences.
package io.github.bluekvm.input

import kotlin.math.abs
import kotlin.math.hypot
import kotlin.math.max
import kotlin.math.min

enum class Mode(val title: String) { Trackpad("Trackpad"), Touch("Touch") }

/** Send Control and an arrow for a three-finger swipe. */
enum class Swipe(val arrow: Int, val title: String) {
    Up(0x52, "Mission Control"),
    Down(0x51, "App windows"),
    Left(0x4F, "Desktop to the right"),
    Right(0x50, "Desktop to the left"),
}

sealed interface Action {
    /** Normalized Mac pointer coordinates. */
    data class Move(val x: Double, val y: Double) : Action
    /** Pressed mouse button mask. */
    data class Buttons(val mask: Int) : Action
    /** Vertical and horizontal wheel steps. */
    data class Scroll(val wheel: Int, val pan: Int) : Action
    /** Zoom the local view around the touch position. */
    data class Zoom(val factor: Float, val fx: Float, val fy: Float) : Action
    /** Pan the local image in screen coordinates. */
    data class Pan(val dx: Float, val dy: Float) : Action
    data class MacSwipe(val swipe: Swipe) : Action
    /** Toggle the on-screen keyboard. */
    data object Keyboard : Action
    /** Haptic confirmation for a recognized long press. */
    data object Haptic : Action
}

/** Mac image geometry within the display. */
interface Picture {
    /** Clamp a screen point to the image and normalize both coordinates. */
    fun toMac(x: Float, y: Float): Pair<Double, Double>
    /** Current dimensions of the complete scaled image. */
    val width: Float
    val height: Float
    /** Whether magnification exceeds fit-to-window scale. */
    val zoomed: Boolean
}

private const val LEFT = 1
private const val RIGHT = 2
private const val NO_TAP = Long.MIN_VALUE / 2

class Gestures(private val density: Float, private val picture: Picture) {
    var mode = Mode.Trackpad
    /** At unit speed the finger and pointer travel the same screen distance. */
    var pointerSpeed = 1.0
    /** Unit scroll speed sends one wheel step per 14 dp. */
    var scrollSpeed = 1.0
    /** Reverse scrolling for a Mac with natural scrolling disabled. */
    var reverseScroll = false

    /** Keep the normalized pointer position for the absolute HID device. */
    var cursorX = 0.5
        private set
    var cursorY = 0.5
        private set

    // Thresholds follow Android touch configuration.
    private val slop = 8 * density
    private val doubleTapSlop = 48 * density
    private val pinchSlop = 24 * density
    private val swipeSlop = 40 * density
    private val scrollStep: Float get() = (14 * density / scrollSpeed).toFloat()

    private class P(val startX: Float, val startY: Float, var x: Float, var y: Float)

    private val pts = LinkedHashMap<Int, P>()
    private var inputSession: Any? = null
    private var startT = 0L
    private var maxPointers = 0
    private var moved = false
    private var longPressed = false
    private var secondTap = false
    private var dragging = false
    private var lastTapT = NO_TAP
    private var lastTapX = 0f
    private var lastTapY = 0f
    private var lastTapMac = 0.5 to 0.5
    private var lastMoveT = 0L

    private enum class Multi { Undecided, Scroll, Pinch, Swipe, Done }

    private var multi = Multi.Undecided
    private var startCx = 0f
    private var startCy = 0f
    private var lastCx = 0f
    private var lastCy = 0f
    private var startDist = 0f
    private var lastDist = 0f
    private var scrollAccX = 0f
    private var scrollAccY = 0f

    /** Deadline for firing the long-press timer, if armed. */
    val longPressAt: Long?
        get() = if (pts.size == 1 && maxPointers == 1 && !moved && !longPressed && !dragging) startT + LONG_PRESS_MS else null

    fun setCursor(x: Double, y: Double) {
        cursorX = x.coerceIn(0.0, 1.0)
        cursorY = y.coerceIn(0.0, 1.0)
    }

    fun down(id: Int, x: Float, y: Float, t: Long): List<Action> {
        val out = mutableListOf<Action>()
        if (pts.isEmpty()) {
            startT = t
            maxPointers = 0
            moved = false
            longPressed = false
            multi = Multi.Undecided
            secondTap = t - lastTapT <= DOUBLE_TAP_MS && hypot(x - lastTapX, y - lastTapY) <= doubleTapSlop
            lastMoveT = t
            firstStartX = x
            firstStartY = y
        }
        pts[id] = P(x, y, x, y)
        maxPointers = max(maxPointers, pts.size)
        if (pts.size >= 2) {
            if (dragging) { // Release the drag when a second finger arrives.
                dragging = false
                out += Action.Buttons(0)
            }
            startMulti()
        }
        return out
    }

    private fun startMulti() {
        val (cx, cy) = centroid()
        startCx = cx; startCy = cy; lastCx = cx; lastCy = cy
        startDist = spread(); lastDist = startDist
        scrollAccX = 0f; scrollAccY = 0f
        if (multi != Multi.Done) multi = Multi.Undecided
    }

    fun move(points: Map<Int, Pair<Float, Float>>, t: Long): List<Action> {
        val out = mutableListOf<Action>()
        if (pts.isEmpty()) return out
        if (pts.size == 1 && maxPointers == 1) {
            val (id, p) = pts.entries.first()
            val (x, y) = points[id] ?: return out
            val dx = x - p.x
            val dy = y - p.y
            val dt = max(1L, t - lastMoveT)
            lastMoveT = t
            p.x = x; p.y = y
            if (!moved) {
                if (hypot(x - p.startX, y - p.startY) <= slop) return out
                moved = true
                if (secondTap && !dragging && !longPressed) {
                    // A tap followed by motion starts a drag at the original point.
                    if (mode == Mode.Touch) out += moveTo(picture.toMac(p.startX, p.startY))
                    dragging = true
                    out += Action.Buttons(LEFT)
                }
            }
            when {
                mode == Mode.Trackpad -> out += relative(dx, dy, dt)
                dragging -> out += moveTo(picture.toMac(x, y))
                picture.zoomed -> out += Action.Pan(dx, dy)
                else -> out += moveTo(picture.toMac(x, y)) // Move without pressing a button.
            }
            return out
        }
        // Multiple simultaneous touches.
        for ((id, p) in pts) points[id]?.let { (x, y) -> p.x = x; p.y = y }
        if (pts.size < 2) return out
        val (cx, cy) = centroid()
        val dist = spread()
        if (hypot(cx - startCx, cy - startCy) > slop || abs(dist - startDist) > slop) moved = true
        if (multi == Multi.Undecided) {
            val travel = hypot(cx - startCx, cy - startCy)
            val stretch = abs(dist - startDist)
            multi = when {
                maxPointers >= 3 && travel > swipeSlop -> Multi.Swipe
                maxPointers >= 3 -> Multi.Undecided
                stretch > pinchSlop && stretch > travel -> Multi.Pinch
                travel > slop * 1.5f -> Multi.Scroll
                else -> Multi.Undecided
            }
            if (multi != Multi.Undecided) {
                // Include motion before the recognition threshold in the first gesture update.
                lastCx = startCx; lastCy = startCy; lastDist = startDist
            }
        }
        val dcx = cx - lastCx
        val dcy = cy - lastCy
        when (multi) {
            Multi.Pinch -> {
                if (lastDist > 0 && dist > 0) out += Action.Zoom(dist / lastDist, cx, cy)
                if (dcx != 0f || dcy != 0f) out += Action.Pan(dcx, dcy)
            }
            Multi.Scroll -> {
                scrollAccX += dcx
                scrollAccY += dcy
                val step = scrollStep
                val sy = (scrollAccY / step).toInt()
                val sx = (scrollAccX / step).toInt()
                if (sy != 0 || sx != 0) {
                    scrollAccY -= sy * step
                    scrollAccX -= sx * step
                    // With natural scrolling, content follows the fingers.
                    val sign = if (reverseScroll) -1 else 1
                    out += Action.Scroll(wheel = -sy * sign, pan = sx * sign)
                }
            }
            Multi.Swipe -> {
                val tx = cx - startCx
                val ty = cy - startCy
                val swipe = if (abs(ty) >= abs(tx)) (if (ty < 0) Swipe.Up else Swipe.Down)
                else (if (tx < 0) Swipe.Left else Swipe.Right)
                out += Action.MacSwipe(swipe)
                multi = Multi.Done
            }
            else -> {}
        }
        lastCx = cx; lastCy = cy; lastDist = dist
        return out
    }

    fun up(id: Int, x: Float, y: Float, t: Long): List<Action> {
        val out = mutableListOf<Action>()
        val p = pts[id] ?: return out
        p.x = x; p.y = y
        if (pts.size > 1) {
            pts.remove(id)
            if (pts.size >= 2) startMulti() else {
                // Ignore the remaining finger after a pinch or scroll.
                val (cx, cy) = centroid()
                lastCx = cx; lastCy = cy
            }
            return out
        }
        pts.remove(id)
        val duration = t - startT
        when {
            dragging -> {
                dragging = false
                out += Action.Buttons(0)
            }
            maxPointers == 1 && !moved && !longPressed && duration < LONG_PRESS_MS -> {
                // A tap is a left click.
                if (mode == Mode.Touch) {
                    val point = if (secondTap) lastTapMac else picture.toMac(p.startX, p.startY)
                    out += moveTo(point)
                    lastTapMac = point
                }
                out += click(LEFT)
                lastTapT = t
                lastTapX = p.startX
                lastTapY = p.startY
            }
            maxPointers == 2 && !moved && duration < MULTI_TAP_MS -> out += rightClickAt(firstStart())
            maxPointers >= 3 && !moved && multi != Multi.Done && duration < MULTI_TAP_MS -> out += Action.Keyboard
        }
        if (maxPointers > 1) lastTapT = NO_TAP
        return out
    }

    private var firstStartX = 0f
    private var firstStartY = 0f

    private fun firstStart(): Pair<Float, Float> = firstStartX to firstStartY

    /** InputController has already released the old session. Never send its drag release to the new one. */
    internal fun cancelIfSessionChanged(session: Any?): Boolean {
        if (inputSession === session) return false
        inputSession = session
        cancel()
        return true
    }

    fun cancel(): List<Action> {
        pts.clear()
        lastTapT = NO_TAP
        secondTap = false
        if (dragging) {
            dragging = false
            return listOf(Action.Buttons(0))
        }
        return emptyList()
    }

    /** Fire a pending long press. */
    fun tick(t: Long): List<Action> {
        val at = longPressAt ?: return emptyList()
        if (t < at) return emptyList()
        longPressed = true
        val p = pts.values.first()
        if (secondTap) {
            // Tap and hold to grab an item before dragging.
            dragging = true
            val out = mutableListOf<Action>(Action.Haptic)
            if (mode == Mode.Touch) out += moveTo(picture.toMac(p.startX, p.startY))
            out += Action.Buttons(LEFT)
            return out
        }
        return listOf(Action.Haptic) + rightClickAt(p.startX to p.startY)
    }

    private fun rightClickAt(point: Pair<Float, Float>): List<Action> {
        val out = mutableListOf<Action>()
        if (mode == Mode.Touch) out += moveTo(picture.toMac(point.first, point.second))
        out += click(RIGHT)
        return out
    }

    private fun click(button: Int) = listOf(Action.Buttons(button), Action.Buttons(0))

    private fun moveTo(point: Pair<Double, Double>): Action.Move {
        setCursor(point.first, point.second)
        return Action.Move(cursorX, cursorY)
    }

    /** Accelerate rapid relative pointer movement in Trackpad mode. */
    private fun relative(dx: Float, dy: Float, dt: Long): List<Action> {
        val w = picture.width
        val h = picture.height
        if (w <= 0f || h <= 0f) return emptyList()
        val speed = hypot(dx, dy) / density / dt // Velocity in dp per millisecond.
        val gain = pointerSpeed * (1.0 + 1.5 * smoothstep(0.25, 1.5, speed.toDouble()))
        setCursor(cursorX + dx / w * gain, cursorY + dy / h * gain)
        return listOf(Action.Move(cursorX, cursorY))
    }

    private fun centroid(): Pair<Float, Float> {
        var x = 0f
        var y = 0f
        for (p in pts.values) { x += p.x; y += p.y }
        return x / pts.size to y / pts.size
    }

    private fun spread(): Float {
        val list = pts.values.toList()
        if (list.size < 2) return 0f
        return hypot(list[0].x - list[1].x, list[0].y - list[1].y)
    }

    private fun smoothstep(a: Double, b: Double, v: Double): Double {
        val t = ((v - a) / (b - a)).coerceIn(0.0, 1.0)
        return t * t * (3 - 2 * t)
    }

    companion object {
        const val LONG_PRESS_MS = 500L
        const val DOUBLE_TAP_MS = 300L
        const val MULTI_TAP_MS = 300L
    }
}

/** Local pan and zoom, with scale one fitting the entire image. */
class Viewport(var areaW: Float = 1f, var areaH: Float = 1f, var aspect: Float = 16f / 9f) : Picture {
    var scale = 1f
        private set
    /** Position of the image origin relative to the viewport. */
    var offX = 0f
        private set
    var offY = 0f
        private set

    private val fitW get() = min(areaW, areaH * aspect)
    private val fitH get() = fitW / aspect
    override val width get() = fitW * scale
    override val height get() = fitH * scale
    override val zoomed get() = scale > 1.01f

    fun layout(w: Float, h: Float, aspect: Float) {
        areaW = w; areaH = h; this.aspect = aspect
        clamp()
    }

    fun zoom(factor: Float, fx: Float, fy: Float) {
        val s = (scale * factor).coerceIn(1f, MAX_ZOOM)
        val k = s / scale
        offX = fx - (fx - offX) * k
        offY = fy - (fy - offY) * k
        scale = s
        clamp()
    }

    fun pan(dx: Float, dy: Float) {
        offX += dx; offY += dy
        clamp()
    }

    fun reset() {
        scale = 1f
        clamp()
    }

    /** Center smaller images and prevent blank margins when zoomed. */
    private fun clamp() {
        offX = if (width <= areaW) (areaW - width) / 2 else offX.coerceIn(areaW - width, 0f)
        offY = if (height <= areaH) (areaH - height) / 2 else offY.coerceIn(areaH - height, 0f)
    }

    /** Pan just enough to keep the pointer inside the visible area with the requested margin. */
    fun follow(x: Double, y: Double, margin: Float) {
        if (!zoomed) return
        val sx = offX + (x * width).toFloat()
        val sy = offY + (y * height).toFloat()
        var dx = 0f
        var dy = 0f
        if (sx < margin) dx = margin - sx else if (sx > areaW - margin) dx = areaW - margin - sx
        if (sy < margin) dy = margin - sy else if (sy > areaH - margin) dy = areaH - margin - sy
        if (dx != 0f || dy != 0f) pan(dx, dy)
    }

    override fun toMac(x: Float, y: Float): Pair<Double, Double> {
        val nx = ((x.toDouble() - offX) / width).coerceIn(0.0, 1.0)
        val ny = ((y.toDouble() - offY) / height).coerceIn(0.0, 1.0)
        return nx to ny
    }

    companion object {
        const val MAX_ZOOM = 5f
    }
}
