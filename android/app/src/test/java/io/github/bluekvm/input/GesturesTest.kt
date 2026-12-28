package io.github.bluekvm.input

import io.github.bluekvm.input.Action.Buttons
import io.github.bluekvm.input.Action.Move
import io.github.bluekvm.link.LinkState
import io.github.bluekvm.link.inputSession
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Before
import org.junit.Test

/** Replay gestures with a 1000 × 500 image filling the test screen. */
class GesturesTest {
    private lateinit var view: Viewport
    private lateinit var g: Gestures
    private var t = 1000L

    @Before
    fun setUp() {
        view = Viewport()
        view.layout(1000f, 500f, 2f)
        g = Gestures(density = 1f, picture = view)
    }

    private fun tap(x: Float, y: Float, id: Int = 0): List<Action> {
        val out = g.down(id, x, y, t) + g.up(id, x, y, t + 60)
        t += 60
        return out
    }

    private fun drag(id: Int, from: Pair<Float, Float>, to: Pair<Float, Float>, steps: Int = 10, ms: Long = 400): List<Action> {
        val out = mutableListOf<Action>()
        out += g.down(id, from.first, from.second, t)
        for (i in 1..steps) {
            val k = i.toFloat() / steps
            t += ms / steps
            out += g.move(mapOf(id to (from.first + (to.first - from.first) * k to from.second + (to.second - from.second) * k)), t)
        }
        out += g.up(id, to.first, to.second, t)
        return out
    }

    private fun twoFingers(dx: Float, dy: Float, spread: Float = 0f, steps: Int = 10): List<Action> {
        val out = mutableListOf<Action>()
        out += g.down(0, 400f, 250f, t)
        out += g.down(1, 600f, 250f, t + 10)
        for (i in 1..steps) {
            val k = i.toFloat() / steps
            t += 20
            out += g.move(mapOf(0 to (400f + dx * k - spread * k to 250f + dy * k), 1 to (600f + dx * k + spread * k to 250f + dy * k)), t)
        }
        out += g.up(1, 600f + dx + spread, 250f + dy, t)
        out += g.up(0, 400f + dx - spread, 250f + dy, t + 5)
        t += 400
        return out
    }

    @Test
    fun trackpadTapClicksWhereTheCursorIs() {
        g.mode = Mode.Trackpad
        assertEquals(listOf(Buttons(1), Buttons(0)), tap(900f, 400f))
        assertEquals(0.5, g.cursorX, 1e-9)
    }

    @Test
    fun trackpadMovesRelativelyAndSlowlyOneToOne() {
        g.mode = Mode.Trackpad
        val out = drag(0, 100f to 100f, 200f to 100f, steps = 50, ms = 2000) // Slow motion at 0.05 dp/ms.
        assertTrue(out.none { it is Buttons })
        assertEquals(0.5 + 92.0 / 1000, g.cursorX, 0.005) // The initial eight points are touch slop.
        assertEquals(0.5, g.cursorY, 1e-9)
    }

    @Test
    fun fastMovesAccelerate() {
        g.mode = Mode.Trackpad
        drag(0, 100f to 100f, 200f to 100f, steps = 10, ms = 100) // One dp per millisecond.
        assertTrue(g.cursorX - 0.5 > 0.15) // Unaccelerated movement would be 0.1.
    }

    @Test
    fun twoFingerTapIsRightClick() {
        g.mode = Mode.Trackpad
        assertEquals(listOf(Buttons(2), Buttons(0)), twoFingers(0f, 0f, steps = 0))
        g.mode = Mode.Touch
        val out = twoFingers(0f, 0f, steps = 0)
        assertEquals(listOf(Move(0.4, 0.5), Buttons(2), Buttons(0)), out)
    }

    @Test
    fun longPressIsRightClickWithHaptic() {
        g.mode = Mode.Touch
        assertTrue(g.down(0, 250f, 125f, t).isEmpty())
        assertEquals(t + Gestures.LONG_PRESS_MS, g.longPressAt)
        assertTrue(g.tick(t + 100).isEmpty())
        assertEquals(listOf(Action.Haptic, Move(0.25, 0.25), Buttons(2), Buttons(0)), g.tick(t + 500))
        assertTrue(g.up(0, 250f, 125f, t + 700).isEmpty())
    }

    @Test
    fun touchTapClicksUnderTheFingerAndDoubleTapReusesTheSpot() {
        g.mode = Mode.Touch
        assertEquals(listOf(Move(0.1, 0.2), Buttons(1), Buttons(0)), tap(100f, 100f))
        t += 150
        // Keep nearby taps at the same position so macOS recognizes a double-click.
        assertEquals(listOf(Move(0.1, 0.2), Buttons(1), Buttons(0)), tap(112f, 96f))
    }

    @Test
    fun tapThenDragDragsWithTheLeftButton() {
        g.mode = Mode.Touch
        tap(100f, 100f)
        t += 100
        val out = drag(0, 100f to 100f, 300f to 100f)
        assertEquals(Move(0.1, 0.2), out[0])
        assertEquals(Buttons(1), out[1])
        assertEquals(Buttons(0), out.last())
        assertEquals(Move(0.3, 0.2), out[out.size - 2])
    }

    @Test
    fun tapThenHoldGrabs() {
        g.mode = Mode.Trackpad
        tap(500f, 250f)
        t += 100
        g.down(0, 500f, 250f, t)
        assertEquals(listOf(Action.Haptic, Buttons(1)), g.tick(t + Gestures.LONG_PRESS_MS))
        assertEquals(listOf(Buttons(0)), g.up(0, 500f, 250f, t + 900))
    }

    @Test
    fun cancelDisarmsLongPressAndIgnoresTheRemainingTouch() {
        g.down(0, 100f, 100f, t)
        assertTrue(g.cancel().isEmpty())
        assertNull(g.longPressAt)
        assertTrue(g.move(mapOf(0 to (200f to 100f)), t + 20).isEmpty())
        assertTrue(g.up(0, 200f, 100f, t + 40).isEmpty())
        assertTrue(g.tick(t + Gestures.LONG_PRESS_MS).isEmpty())
        t += 600
        assertEquals(listOf(Buttons(1), Buttons(0)), tap(100f, 100f))
    }

    @Test
    fun cancelBetweenTapsForgetsThePreviousClick() {
        g.mode = Mode.Touch
        tap(100f, 100f)
        g.cancel()
        t += 50
        assertEquals(listOf(Move(0.12, 0.2), Buttons(1), Buttons(0)), tap(120f, 100f))
    }

    @Test
    fun cancelReleasesAnActiveDragOnlyOnce() {
        tap(100f, 100f)
        g.down(0, 100f, 100f, t)
        assertTrue(Buttons(1) in g.move(mapOf(0 to (200f to 100f)), t + 20))
        assertEquals(listOf(Buttons(0)), g.cancel())
        assertTrue(g.cancel().isEmpty())
        assertTrue(g.up(0, 200f, 100f, t + 40).isEmpty())
    }

    @Test
    fun disconnectDisarmsTheTimerBeforeTheNextMacConnects() {
        g.cancelIfSessionChanged(LinkState.Connected("Mac", 1).inputSession)
        g.down(0, 100f, 100f, t)
        assertTrue(g.cancelIfSessionChanged(null))
        assertNull(g.longPressAt)
        g.cancelIfSessionChanged(LinkState.Connected("Other Mac", 2).inputSession)
        assertTrue(g.tick(t + Gestures.LONG_PRESS_MS).isEmpty())
        assertTrue(g.up(0, 100f, 100f, t + 600).isEmpty())
        t += 700
        assertEquals(listOf(Buttons(1), Buttons(0)), tap(100f, 100f))
    }

    @Test
    fun newSessionCancelsASecondPressEvenWithoutAnOfflineEvent() {
        val mac = LinkState.Connected("Mac", 1)
        g.cancelIfSessionChanged(mac.inputSession)
        tap(100f, 100f)
        g.down(0, 100f, 100f, t)
        assertTrue(g.cancelIfSessionChanged(mac.copy().inputSession))
        assertTrue(g.move(mapOf(0 to (200f to 100f)), t + 20).isEmpty())
        assertTrue(g.up(0, 200f, 100f, t + 40).isEmpty())
        t += 50
        g.down(0, 100f, 100f, t)
        assertEquals(listOf(Action.Haptic, Buttons(2), Buttons(0)), g.tick(t + Gestures.LONG_PRESS_MS))
    }

    @Test
    fun confirmingRestoredLeKeepsThePendingDrag() {
        val restored = LinkState.LeRestored()
        g.cancelIfSessionChanged(restored.inputSession)
        tap(100f, 100f)
        g.down(0, 100f, 100f, t)
        assertFalse(g.cancelIfSessionChanged(LinkState.Connected("Mac", 2, restored).inputSession))
        assertEquals(listOf(Action.Haptic, Buttons(1)), g.tick(t + Gestures.LONG_PRESS_MS))
        assertEquals(listOf(Buttons(0)), g.up(0, 100f, 100f, t + 600))
    }

    @Test
    fun touchDragHoversOrPans() {
        g.mode = Mode.Touch
        val hover = drag(0, 100f to 100f, 200f to 100f)
        assertTrue(hover.none { it is Buttons })
        assertEquals(Move(0.2, 0.2), hover.last { it is Move })
        t += 1000
        view.zoom(2f, 500f, 250f)
        val pan = drag(0, 100f to 100f, 200f to 100f)
        assertTrue(pan.all { it is Action.Pan })
    }

    @Test
    fun twoFingersScrollNaturally() {
        g.mode = Mode.Trackpad
        val up = twoFingers(0f, -56f).filterIsInstance<Action.Scroll>()
        assertEquals(4, up.sumOf { it.wheel }) // With natural scrolling, an upward swipe moves the content up.
        g.reverseScroll = true
        assertEquals(-4, twoFingers(0f, -56f).filterIsInstance<Action.Scroll>().sumOf { it.wheel })
        g.reverseScroll = false
        assertEquals(3, twoFingers(42f, 0f).filterIsInstance<Action.Scroll>().sumOf { it.pan })
    }

    @Test
    fun pinchZoomsThePictureNotTheMac() {
        val out = twoFingers(0f, 0f, spread = 100f)
        assertTrue(out.any { it is Action.Zoom })
        assertTrue(out.none { it is Buttons || it is Action.Scroll })
        val factor = out.filterIsInstance<Action.Zoom>().fold(1f) { acc, z -> acc * z.factor }
        assertEquals(2f, factor, 0.01f) // Double the finger separation from 200 to 400 points.
    }

    @Test
    fun threeFingers() {
        fun three(dy: Float): List<Action> {
            val out = mutableListOf<Action>()
            out += g.down(0, 400f, 250f, t)
            out += g.down(1, 500f, 250f, t + 5)
            out += g.down(2, 600f, 250f, t + 10)
            for (i in 1..5) {
                t += 20
                val y = 250f + dy * i / 5
                out += g.move(mapOf(0 to (400f to y), 1 to (500f to y), 2 to (600f to y)), t)
            }
            out += g.up(2, 600f, 250f + dy, t)
            out += g.up(1, 500f, 250f + dy, t)
            out += g.up(0, 400f, 250f + dy, t)
            t += 500
            return out
        }
        assertEquals(listOf(Action.Keyboard), three(0f))
        assertEquals(listOf(Action.MacSwipe(Swipe.Up)), three(-120f))
        assertEquals(listOf(Action.MacSwipe(Swipe.Down)), three(120f))
    }

    @Test
    fun viewportZoomPanAndFollow() {
        assertEquals(0.5 to 0.5, view.toMac(500f, 250f))
        assertEquals(0.0 to 1.0, view.toMac(-50f, 900f)) // Clamp positions beyond the image.
        view.zoom(2f, 0f, 0f)
        assertEquals(2000f, view.width)
        assertEquals(0.25 to 0.25, view.toMac(500f, 250f))
        view.pan(-5000f, 0f)
        assertEquals(-1000f, view.offX) // Stop panning at the edge.
        view.follow(0.1, 0.5, 50f)
        assertEquals(50f - 200f, view.offX) // Move a cursor 200 image points from the edge to a 50-point screen margin.
        view.zoom(0.1f, 0f, 0f)
        assertEquals(1f, view.scale)
        assertEquals(0f, view.offX)
    }

    @Test
    fun narrowAreaCentersThePicture() {
        view.layout(1000f, 1000f, 2f) // Center the image vertically on a portrait phone.
        assertEquals(250f, view.offY)
        assertEquals(0.5 to 0.0, view.toMac(500f, 100f))
    }
}
