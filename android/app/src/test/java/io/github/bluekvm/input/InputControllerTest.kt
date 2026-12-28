package io.github.bluekvm.input

import io.github.bluekvm.hid.BUTTON_LEFT
import io.github.bluekvm.hid.COMMAND
import io.github.bluekvm.hid.KEYBOARD_ID
import io.github.bluekvm.hid.KeyboardState
import io.github.bluekvm.hid.MOD_FIRST
import io.github.bluekvm.hid.MacKey
import io.github.bluekvm.hid.Report
import io.github.bluekvm.hid.SHIFT
import io.github.bluekvm.typer.ABC
import io.github.bluekvm.typer.RUSSIAN_PC
import io.github.bluekvm.typer.Speed
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

class InputControllerTest {
    private val sent = mutableListOf<Report>()
    private var switches = 0
    private val input = InputController({ sent += it }, { ABC to null }, { switches++ }, { "ansi" })
    private val t0 = System.nanoTime() / 1_000_000
    private val idle = KeyboardState().report()

    @After
    fun close() = input.close()

    private fun InputController.drain() {
        val done = CountDownLatch(1)
        afterQueued { done.countDown() }
        assertTrue(done.await(5, TimeUnit.SECONDS))
    }

    @Test
    fun `focus loss cancels running paste and queued input but permits a fresh paste with Return`() {
        val started = CountDownLatch(1)
        val resume = CountDownLatch(1)
        var progress = 0
        var cleanedUp = false
        input.typeAll("abc", Speed.Slow, pressReturn = true) { _, _ ->
            progress++
            started.countDown()
            resume.await(5, TimeUnit.SECONDS)
        }
        try {
            assertTrue(started.await(5, TimeUnit.SECONDS))
            assertFalse(input.keepAwake(t0 + STAY_AWAKE_MS * 2))
            input.type("x")
            input.typeAll("y", Speed.Normal, pressReturn = true)
            input.tap(0x29)
            input.softKey(0x06, true)
            input.chord(MacKey.Lock)
            input.chord(MacKey.InputSource)
            input.swipe(Swipe.Up)
            input.afterQueued { cleanedUp = true }
            input.releaseAll()
            // The Activity loses focus when the dialog opens. Typing starts before it regains focus.
            input.typeAll("z", Speed.Normal, pressReturn = true)
        } finally {
            resume.countDown()
        }
        input.drain()
        assertTrue(cleanedUp)
        assertEquals(1, progress)
        assertEquals(0, switches)
        assertEquals(listOf(pressed(0x04), idle, pressed(0x1D), idle, pressed(0x28), idle), sent)
    }

    @Test
    fun `release clears held keys and both sticky modes without moving the pointer`() {
        input.apply(Action.Move(0.1, 0.7))
        input.key(SHIFT, true)
        input.softKey(0x04, true)
        input.drain()
        input.tapSticky(COMMAND, 1_000)
        input.tapSticky(COMMAND, 1_100)
        input.tapSticky(SHIFT, 1_200)
        sent.clear()
        input.releaseAll()
        assertTrue(input.sticky.value.values.all { it == Sticky.Off })
        assertEquals(listOf(idle), sent)
        assertFalse(input.keepAwake())
        input.key(0x05, true)
        assertEquals(pressed(0x05), sent.last())
    }

    @Test
    fun `release a drag at its last position only once`() {
        input.apply(Action.Move(0.3, 0.8))
        val up = sent.last()
        input.apply(Action.Buttons(BUTTON_LEFT))
        sent.clear()
        input.releaseAll()
        input.releaseAll()
        input.apply(Action.Buttons(0))
        assertEquals(listOf(idle, up, idle), sent)
    }

    @Test
    fun `a completed input source chord updates the layout exactly once`() {
        input.chord(MacKey.InputSource)
        input.drain()
        assertEquals(MacKey.InputSource.reports(), sent)
        assertEquals(1, switches)
    }

    @Test
    fun `cancel a layout change during its timer without updating the next session`() {
        var switched = false
        lateinit var controller: InputController
        controller = InputController(
            { r ->
                sent += r
                if (sent.size == 1) controller.releaseAll()
            },
            { ABC to RUSSIAN_PC }, { switched = true }, { "ansi" },
        )
        try {
            controller.type("я")
            controller.drain()
            assertFalse(switched)
            assertEquals(listOf(KeyboardState(1).report(), idle), sent)
        } finally {
            controller.close()
        }
    }

    @Test
    fun `close stops the running job and ignores later timers and input`() {
        val closed = CountDownLatch(1)
        input.typeAll("abc", Speed.Normal, pressReturn = true) { _, _ ->
            input.close()
            closed.countDown()
        }
        assertTrue(closed.await(5, TimeUnit.SECONDS))
        input.key(COMMAND, true)
        input.tap(0x04)
        input.apply(Action.Buttons(BUTTON_LEFT))
        assertFalse(input.keepAwake(t0 + STAY_AWAKE_MS * 2))
        assertEquals(listOf(pressed(0x04), idle), sent)
    }

    private fun pressed(key: Int) = KeyboardState(keys = mutableListOf(key)).report()

    @Test
    fun `Shift is sent only after 30 seconds of inactivity`() {
        assertFalse(input.keepAwake(t0 + 20_000))
        assertTrue(sent.isEmpty())
        val later = t0 + STAY_AWAKE_MS + 5_000
        assertTrue(input.keepAwake(later))
        assertEquals(2, sent.size)
        assertFalse(input.keepAwake(later + 20_000))
        assertTrue(input.keepAwake(later + STAY_AWAKE_MS))
    }

    @Test
    fun `tap Shift without moving the pointer`() {
        input.apply(Action.Move(0.3, 0.7))
        sent.clear()
        input.keepAwake(t0 + STAY_AWAKE_MS * 2)
        assertTrue(sent.all { it.id == KEYBOARD_ID })
        assertEquals(1 shl (SHIFT - MOD_FIRST), sent[0].bytes[1].toInt())
        assertEquals(0, sent[1].bytes[1].toInt())
    }

    @Test
    fun `wait while a sticky modifier is active`() {
        input.tapSticky(COMMAND, 1_000)
        assertFalse(input.keepAwake(t0 + STAY_AWAKE_MS * 3))
        assertTrue(sent.isEmpty())
    }

    @Test
    fun `unlocking a modifier immediately releases it on the Mac`() {
        input.tapSticky(COMMAND, 1_000)
        input.tapSticky(COMMAND, 1_100) // Double-tap to latch the modifier.
        input.apply(Action.Buttons(BUTTON_LEFT))
        input.apply(Action.Buttons(0))
        assertEquals(1 shl (COMMAND - MOD_FIRST), sent.first().bytes[1].toInt()) // Command is down when the Mac receives the click.
        assertEquals(1 shl (COMMAND - MOD_FIRST), sent.filter { it.id == KEYBOARD_ID }.last().bytes[1].toInt()) // It remains latched afterward.
        input.tapSticky(COMMAND, 5_000)
        assertEquals(KEYBOARD_ID, sent.last().id)
        assertEquals(0, sent.last().bytes[1].toInt())
    }

    @Test
    fun `wait while a button is held`() {
        input.apply(Action.Buttons(BUTTON_LEFT))
        val before = sent.size
        assertFalse(input.keepAwake(t0 + STAY_AWAKE_MS * 3))
        assertEquals(before, sent.size)
    }
}
