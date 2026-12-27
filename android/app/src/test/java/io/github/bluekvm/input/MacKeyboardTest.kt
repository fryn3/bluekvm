package io.github.bluekvm.input

import io.github.bluekvm.hid.SHIFT
import io.github.bluekvm.typer.ABC
import io.github.bluekvm.typer.RUSSIAN_PC
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class MacKeyboardTest {
    private fun cap(usage: Int) = macKeyboardRows(false).flatten().first { it.usage == usage }

    @Test
    fun `rows have equal widths`() {
        for (iso in listOf(false, true)) {
            for (row in macKeyboardRows(iso)) assertEquals(KEYBOARD_COLUMNS.toFloat(), row.sumOf { it.width.toDouble() }.toFloat(), 0.001f)
        }
    }

    @Test
    fun `regular keys have distinct labels`() {
        for (iso in listOf(false, true)) {
            val usages = macKeyboardRows(iso).flatten().map { it.usage }.filter { it != SHIFT }
            assertEquals(usages.size, usages.toSet().size)
        }
    }

    @Test
    fun `labels follow the Mac layout`() {
        assertEquals("q", cap(0x14).text(ABC, false))
        assertEquals("Q", cap(0x14).text(ABC, true))
        assertEquals("й", cap(0x14).text(RUSSIAN_PC, false))
        assertEquals("Й", cap(0x14).text(RUSSIAN_PC, true))
        assertEquals("ё", cap(0x35).text(RUSSIAN_PC, false))
        assertEquals("⏎", cap(0x28).text(RUSSIAN_PC, false))
    }

    @Test
    fun `extra ISO key appears only on ISO keyboards`() {
        assertFalse(macKeyboardRows(false).flatten().any { it.usage == 0x64 })
        assertTrue(macKeyboardRows(true).flatten().any { it.usage == 0x64 })
    }

    @Test
    fun `ISO swaps the same keys as text entry`() {
        assertEquals(0x35, wireUsage(0x35, iso = false))
        assertEquals(0x64, wireUsage(0x35, iso = true))
        assertEquals(0x35, wireUsage(0x64, iso = true))
        assertEquals(0x14, wireUsage(0x14, iso = true))
    }
}
