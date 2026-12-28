package io.github.bluekvm.ui

import android.view.MotionEvent
import androidx.compose.ui.input.pointer.PointerButtons
import androidx.compose.ui.input.pointer.PointerEventType
import io.github.bluekvm.hid.BUTTON_LEFT
import io.github.bluekvm.hid.BUTTON_RIGHT
import io.github.bluekvm.hid.MOUSE_ID
import io.github.bluekvm.hid.Report
import io.github.bluekvm.input.InputController
import io.github.bluekvm.typer.ABC
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test

class MouseButtonsTest {
    private val sent = mutableListOf<Int>()
    private val input = InputController(::record, { ABC to null }, {}, { "ansi" })

    private fun record(report: Report) {
        if (report.id == MOUSE_ID) sent += report.bytes[1].toInt()
    }

    @After
    fun close() = input.close()

    private fun event(type: PointerEventType, buttons: Int) {
        mouseButtonAction(type, PointerButtons(buttons))?.let(input::apply)
    }

    @Test
    fun firstClickAfterFocusLossWorksEvenIfReleasedOutsideTheWindow() {
        event(PointerEventType.Press, MotionEvent.BUTTON_PRIMARY)
        input.releaseAll()
        event(PointerEventType.Press, MotionEvent.BUTTON_PRIMARY)
        event(PointerEventType.Release, 0)
        assertEquals(listOf(BUTTON_LEFT, 0, BUTTON_LEFT, 0), sent)
    }

    @Test
    fun heldButtonDoesNotRestartADragOnTheNewConnection() {
        event(PointerEventType.Press, MotionEvent.BUTTON_SECONDARY)
        input.setOutput(::record)
        sent.clear()
        event(PointerEventType.Enter, MotionEvent.BUTTON_SECONDARY)
        event(PointerEventType.Move, MotionEvent.BUTTON_SECONDARY)
        event(PointerEventType.Release, 0)
        assertTrue(sent.isEmpty())

        event(PointerEventType.Press, MotionEvent.BUTTON_SECONDARY)
        event(PointerEventType.Release, 0)
        assertEquals(listOf(BUTTON_RIGHT, 0), sent)
    }
}
