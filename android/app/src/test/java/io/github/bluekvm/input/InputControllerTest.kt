package io.github.bluekvm.input

import io.github.bluekvm.hid.BUTTON_LEFT
import io.github.bluekvm.hid.COMMAND
import io.github.bluekvm.hid.KEYBOARD_ID
import io.github.bluekvm.hid.MOD_FIRST
import io.github.bluekvm.hid.Report
import io.github.bluekvm.hid.SHIFT
import io.github.bluekvm.typer.ABC
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** Verify idle Shift timing against desktop keep-awake behavior. */
class InputControllerTest {
    private val sent = mutableListOf<Report>()
    private val input = InputController({ sent += it }, { ABC to null }, {}, { "ansi" })
    private val t0 = System.nanoTime() / 1_000_000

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
