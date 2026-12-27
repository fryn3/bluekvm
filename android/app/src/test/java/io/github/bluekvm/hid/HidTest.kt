package io.github.bluekvm.hid

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Assert.assertNotEquals
import org.junit.Test

/** Use the same reference bytes as the Rust HID tests. */
class HidTest {
    private fun hex(b: ByteArray) = b.joinToString("") { "%02x".format(it.toInt() and 0xFF) }

    @Test
    fun sameAsDesktop() {
        assertEquals(
            "05010906a1018501050719e029e715002501750195088102750895018101050819012905750195059102" +
                "750395019101050719002aff00150026ff00750895068100050c0ac002a1020ac3021500250675089501" +
                "b103c0c005010902a10185020901a10005091901290515002501750195058102750395018101050109300" +
                "931150026ff7f350046ff7f75109502810209381581257f35004500750895018106050c0a380295018106" +
                "c0c0",
            hex(REPORT_DESCRIPTOR),
        )
        assertEquals("0205ff3fff7ffd02", mouseReport(5, 16383, 32767, -3, 2).hex())
        val k = KeyboardState()
        k.press(0xE1)
        k.press(4)
        k.press(5)
        assertEquals("010200040500000000", k.report().hex())
        assertArrayEquals(byteArrayOf(1, 3), featureReport(KEYBOARD_ID, "iso"))
        assertEquals("00000000000000", hex(mouseReport(0, 0, 0).data)) // Payload excludes the report ID.
    }

    @Test
    fun macKeys() {
        fun reports(key: MacKey) = key.reports().map { it.hex() }
        assertEquals(
            listOf("010800000000000000", "0108002c0000000000", "010800000000000000", "010000000000000000"),
            reports(MacKey.Spotlight),
        )
        assertEquals("010100520000000000", reports(MacKey.MissionControl)[1])
        assertEquals("0101002c0000000000", reports(MacKey.InputSource)[1])
        assertEquals("010c00290000000000", reports(MacKey.ForceQuit)[1])
        assertEquals("010900140000000000", reports(MacKey.Lock)[1])
        for (key in MacKey.entries) {
            val (held, down, up, released) = key.reports()
            assertEquals(held, up)
            assertNotEquals(held, down)
            assertEquals(idleReport(KEYBOARD_ID), released)
        }
    }

    @Test
    fun staleMotion() {
        fun m(b: Int, x: Int) = mouseReport(b, x, 0)
        val reports = mutableListOf(m(0, 1), m(0, 2), m(0, 3), m(1, 4), m(1, 5))
        dropStaleMotion(reports)
        assertEquals(listOf(m(0, 1), m(0, 3), m(1, 4), m(1, 5)), reports)
    }

    @Test
    fun clampsCoordinatesAndWheel() {
        assertEquals("0201ff7f00007f81", mouseReport(1, 40000, -5, 300, -300).hex())
    }
}
