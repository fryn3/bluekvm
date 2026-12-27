package io.github.bluekvm.audio

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class MacSoundTest {
    @Test
    fun almostEmptyQueueGetsSilence() {
        assertEquals(RAISE_STEP, pace(0, 30000))
        assertEquals(RAISE_STEP, pace(LOW - 1, 0, QUEUED, false))
    }

    @Test
    fun normalQueueTakesTheChunkAsIs() {
        assertEquals(0, pace(LOW, 30000))
        assertEquals(0, pace(TARGET, 30000))
        assertEquals(0, pace(QUEUED, 0))
    }

    @Test
    fun faintChunksOverQueuedAreDropped_soundStaysUntilFull() {
        assertNull(pace(QUEUED + 1, 0))
        assertNull(pace(QUEUED + 1, FAINT))
        assertEquals(0, pace(QUEUED + 1, FAINT + 1))
        assertEquals(0, pace(FULL, 30000))
        assertNull(pace(FULL + 1, 30000))
    }

    @Test
    fun queueBelowTrimIsRaisedOnlyInQuietPlaces() {
        val low = QUEUED - RAISE_BELOW - 1
        assertEquals("Pad quiet audio", RAISE_STEP, pace(low, FAINT))
        assertEquals("Leave audible samples unchanged", 0, pace(low, FAINT + 1))
        assertEquals("Keep buffers within range", 0, pace(QUEUED - RAISE_BELOW, 0))
        assertEquals("Wait for buffered data after a read pause", 0, pace(low, 0, QUEUED, false))
    }

    @Test
    fun readingIsCalmSomeTimeAfterALongPause() {
        val p = ReadPauses()
        p.add(1000)
        p.add(1020)
        assertEquals("Regular 20 ms interval", true, p.calm)
        p.add(1100)
        assertEquals("80 ms pause", false, p.calm)
        p.add(1300)
        assertEquals("Another long pause", false, p.calm)
        var t = 1300L
        while (t < 1520) { t += 20; p.add(t) }
        assertEquals("Exactly 200 ms", true, p.calm)
    }

    @Test
    fun trimFollowsTheLongestReadPause() {
        assertEquals("Drop quiet audio above threshold", null, pace(QUEUED + 1, 0, QUEUED))
        assertEquals("Higher threshold retains quiet audio", 0, pace(QUEUED + 1, 0, QUEUED + RAISE_BELOW))
        val p = ReadPauses()
        assertEquals(QUEUED, p.trim)
        p.add(1000)
        p.add(1020)
        assertEquals(20, p.longest)
        assertEquals("Short pauses use the default threshold", QUEUED, p.trim)
        p.add(1096)
        assertEquals(76, p.longest)
        assertEquals("76 ms pause and 40 ms margin", 48 * 116, p.trim)
    }

    @Test
    fun longPauseIsForgottenAfterAWhile() {
        val p = ReadPauses()
        p.add(1000)
        p.add(1100)
        assertEquals(100, p.longest)
        var t = 1100L
        while (t < 5900) { t += 20; p.add(t) }
        assertEquals("Still remembered", 100, p.longest)
        while (t < 12000) { t += 20; p.add(t) }
        assertEquals("Forgotten", 20, p.longest)
    }

    @Test
    fun trimNeverExceedsFull() {
        val p = ReadPauses()
        p.add(1000)
        p.add(3000)
        assertEquals(FULL, p.trim)
    }

    @Test
    fun peakIsTheLoudestOfTheFirstSamples() {
        assertEquals(8, peakOf(shortArrayOf(0, 0, 8, -8), 4))
        assertEquals(9, peakOf(shortArrayOf(0, -9), 2))
        assertEquals("Absolute value of -32768 does not overflow", 32768, peakOf(shortArrayOf(Short.MIN_VALUE), 1))
        assertEquals("Only initial samples count", 0, peakOf(shortArrayOf(0, 1000), 1))
        assertEquals(0, peakOf(shortArrayOf(), 0))
    }

    /** Generate identical left and right samples. */
    private fun stereo(vararg v: Int) = ShortArray(v.size * CHANNELS) { v[it / CHANNELS].toShort() }

    private fun mono(s: ShortArray, frames: Int) = List(frames) { s[it * CHANNELS].toInt() }

    /** Run the trimming filter and inspect the left channel. */
    private fun cut(c: ZeroCut, vararg v: Int): List<Int> {
        val s = stereo(*v)
        return mono(s, c.filter(s, v.size))
    }

    @Test
    fun zerosRightAfterAPauseDisappearAndTheSoundJoins() {
        val c = ZeroCut()
        assertEquals(listOf(19860), cut(c, 19860))
        c.afterPause()
        assertEquals(listOf(21000, 22000), cut(c, *IntArray(3840), 21000, 22000))
    }

    @Test
    fun insertionAcrossChunksDisappearsToo() {
        val c = ZeroCut()
        c.afterPause()
        repeat(16) { assertEquals(emptyList<Int>(), cut(c, *IntArray(240))) }
        assertEquals("Play original audio after zeros", listOf(21000, 22000), cut(c, 21000, 22000))
    }

    @Test
    fun zerosWithoutAPauseStay() {
        assertEquals(listOf(5, 0, 0, 0, 6), cut(ZeroCut(), 5, 0, 0, 0, 6))
        assertEquals("Silence with sparse samples", 3841, cut(ZeroCut(), *IntArray(3840), 4).size)
    }

    @Test
    fun afterTheFirstSoundZerosStayAgain() {
        val c = ZeroCut()
        c.afterPause()
        assertEquals(listOf(5, 0, 0, 6), cut(c, 0, 0, 5, 0, 0, 6))
    }

    @Test
    fun oneChannelZeroIsNotSilence() {
        val c = ZeroCut()
        c.afterPause()
        assertEquals(3, c.filter(shortArrayOf(0, 7, 0, 7, 7, 0), 3))
    }

    @Test
    fun longSilenceAfterAPausePassesAfterMaxZero() {
        val c = ZeroCut()
        c.afterPause()
        assertEquals(emptyList<Int>(), cut(c, *IntArray(MAX_ZERO)))
        assertEquals(100, cut(c, *IntArray(100)).size)
    }

    @Test
    fun longPauseIsReported() {
        val p = ReadPauses()
        assertEquals(false, p.add(1000))
        assertEquals(false, p.add(1020))
        assertEquals(true, p.add(1080))
        assertEquals(false, p.add(1080))
    }

    private fun choose(card: String?, vararg inputs: String) = chooseInput(card, inputs.toList()) { it }

    @Test
    fun inputNamedLikeTheCardWins() {
        assertEquals("UGREEN 25854", choose("UGREEN 25854", "USB Headset", "UGREEN 25854"))
        assertEquals("USB-Audio - UGREEN 25854", choose("ugreen 25854", "Headset", "USB-Audio - UGREEN 25854"))
    }

    @Test
    fun singleInputIsTheCardEvenIfNamedOtherwise() {
        assertEquals("USB Audio", choose("UGREEN 25854", "USB Audio"))
        assertEquals("USB Audio", choose(null, "USB Audio"))
    }

    @Test
    fun severalUnknownInputsAreNotGuessed() {
        assertNull(choose("UGREEN 25854", "Headset 1", "Headset 2"))
        assertNull(choose(null, "Headset 1", "Headset 2"))
        assertNull(choose("UGREEN 25854"))
    }
}
