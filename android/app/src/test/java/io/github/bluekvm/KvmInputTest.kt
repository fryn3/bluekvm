package io.github.bluekvm

import io.github.bluekvm.hid.COMMAND
import io.github.bluekvm.hid.KeyboardState
import io.github.bluekvm.hid.Report
import io.github.bluekvm.input.InputController
import io.github.bluekvm.link.Link
import io.github.bluekvm.link.LinkState
import io.github.bluekvm.link.Transport
import io.github.bluekvm.link.inputSession
import io.github.bluekvm.typer.ABC
import io.github.bluekvm.typer.Speed
import kotlinx.coroutines.flow.MutableStateFlow
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

class KvmInputTest {
    private class FakeLink(override val transport: Transport) : Link {
        override val state = MutableStateFlow<LinkState>(LinkState.Connected("Mac", 1))
        val sent = mutableListOf<Report>()
        override fun send(report: Report, session: LinkState) {
            if (state.value.inputSession === session) sent += report
        }
        override fun reconnect() {}
        override fun startPairing() {}
        override fun setKeyboardType(type: String) {}
        override fun close() {}
    }

    private val input = InputController(null, { ABC to null }, {}, { "ansi" })
    private val classic = FakeLink(Transport.Classic)
    private val le = FakeLink(Transport.Le)
    private val a = KeyboardState(keys = mutableListOf(0x04)).report()
    private val idle = KeyboardState().report()

    @After
    fun close() = input.close()

    private fun drain() {
        val done = CountDownLatch(1)
        input.afterQueued { done.countDown() }
        assertTrue(done.await(5, TimeUnit.SECONDS))
    }

    @Test
    fun `switching transport stops a paste and releases only the old link`() {
        input.bind(classic, classic.state.value, null)
        input.typeAll("ab", Speed.Normal, pressReturn = true) { _, _ ->
            input.bind(le, le.state.value, null)
        }
        drain()
        assertEquals(listOf(a, idle), classic.sent)
        assertTrue(le.sent.isEmpty())
        input.type("a")
        drain()
        assertEquals(listOf(a, idle), le.sent)
    }

    @Test
    fun `restored LE allows a manual test and confirmation keeps key release on the same session`() {
        val restored = LinkState.LeRestored()
        le.state.value = restored
        input.bind(le, restored, null)
        input.key(0x04, true)
        le.state.value = LinkState.Connected("Mac", 2, restored)
        input.key(0x04, false)
        le.state.value = LinkState.LeRestored()
        input.key(0x04, true)
        assertEquals(listOf(a, idle), le.sent)
    }

    @Test
    fun `a rapid reconnect rejects stale input before the state collector resumes`() {
        input.bind(le, le.state.value, null)
        var progress = 0
        input.typeAll("ab", Speed.Normal, pressReturn = true) { _, _ ->
            progress++
            le.state.value = LinkState.Lost("disconnected", true)
            le.state.value = LinkState.Connected("Mac", 2)
        }
        drain()
        assertEquals(1, progress)
        input.bind(le, le.state.value, null)
        assertEquals(listOf(a), le.sent)
        input.key(0x04, true)
        assertEquals(listOf(a, a), le.sent)
    }

    @Test
    fun `offline input is dropped and dry typing works both offline and online`() {
        val dry = mutableListOf<Report>()
        val hook: (Report) -> Boolean = { dry.add(it); false }
        input.tapSticky(COMMAND, 1_000)
        input.typeAll("ab", Speed.Normal, pressReturn = true)
        input.bind(null, LinkState.BluetoothOff, hook)
        input.type("a")
        drain()
        assertEquals(listOf(a, idle), dry)
        input.bind(classic, classic.state.value, hook)
        dry.clear()
        input.type("a")
        drain()
        assertEquals(listOf(a, idle), dry)
        input.bind(classic, classic.state.value, null)
        assertTrue(classic.sent.isEmpty())
        input.key(0x04, true)
        assertEquals(listOf(a), classic.sent)
    }
}
