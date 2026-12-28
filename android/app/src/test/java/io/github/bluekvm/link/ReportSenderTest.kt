package io.github.bluekvm.link

import io.github.bluekvm.hid.BUTTON_LEFT
import io.github.bluekvm.hid.KeyboardState
import io.github.bluekvm.hid.Report
import io.github.bluekvm.hid.mouseReport
import io.github.bluekvm.input.RELEASE_ALL
import org.junit.Assert.assertEquals
import org.junit.Assert.assertTrue
import org.junit.Test
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit

class ReportSenderTest {
    private val connected = LinkState.Connected("Mac", 1)
    private val next = LinkState.Connected("Mac", 2)
    private val lost = LinkState.Lost("disconnected", true)

    @Test
    fun `disconnect and immediate reconnect discard retries, drained reports and pending reports`() {
        interruptBatch { sender ->
            sender.set(lost)
            sender.send(pressed(0x09))
            sender.set(connected)
        }
    }

    @Test
    fun `a replacement connection also invalidates the batch without an observed disconnect`() {
        interruptBatch { it.set(next) }
    }

    @Test
    fun `focus reset cancels the batch and a regular key up preserves it`() {
        interruptBatch(released = true) { it.send(RELEASE_ALL) }
    }

    @Test
    fun `a second focus reset preserves a pending mouse release on the same connection`() {
        val down = mouseReport(BUTTON_LEFT, 20, 30)
        val up = mouseReport(0, 20, 30)
        val fresh = pressed(0x07)
        val sent = mutableListOf<Report>()
        val started = CountDownLatch(1)
        val resume = CountDownLatch(1)
        val finished = CountDownLatch(1)
        val sender = ReportSender("test-drag") { r ->
            sent += r
            if (r == down) {
                started.countDown()
                resume.await(5, TimeUnit.SECONDS)
            }
            if (r == fresh) finished.countDown()
            true
        }
        try {
            sender.set(connected)
            sender.send(down)
            assertTrue(started.await(5, TimeUnit.SECONDS))
            sender.send(RELEASE_ALL)
            sender.send(up)
            sender.send(RELEASE_ALL)
            sender.send(fresh)
            resume.countDown()
            assertTrue(finished.await(5, TimeUnit.SECONDS))
        } finally {
            resume.countDown()
            sender.close()
        }
        assertEquals(listOf(down, RELEASE_ALL, up, fresh), sent)
    }

    /** Block the first send to force the next two reports into one batch. Then interrupt a busy send. */
    private fun interruptBatch(released: Boolean = false, interrupt: (ReportSender) -> Unit) {
        val first = pressed(0x04)
        val busy = pressed(0x05)
        val fresh = pressed(0x1D)
        val idle = KeyboardState().report()
        val sent = mutableListOf<Report>()
        val started = CountDownLatch(1)
        val takeBatch = CountDownLatch(1)
        val inBatch = CountDownLatch(1)
        val resume = CountDownLatch(1)
        val finished = CountDownLatch(1)
        var freshAttempts = 0
        val sender = ReportSender("test-send") { r ->
            sent += r
            when (r) {
                first -> {
                    started.countDown()
                    takeBatch.await(5, TimeUnit.SECONDS)
                }
                busy -> {
                    inBatch.countDown()
                    resume.await(5, TimeUnit.SECONDS)
                }
                fresh -> {
                    if (++freshAttempts == 1) return@ReportSender false
                    finished.countDown()
                }
            }
            r != busy
        }
        try {
            sender.set(connected)
            sender.send(first)
            assertTrue(started.await(5, TimeUnit.SECONDS))
            sender.send(busy)
            sender.send(pressed(0x28))
            takeBatch.countDown()
            assertTrue(inBatch.await(5, TimeUnit.SECONDS))
            sender.send(pressed(0x06))
            interrupt(sender)
            sender.send(pressed(0x07))
            sender.send(idle)
            sender.send(fresh)
            resume.countDown()
            assertTrue(finished.await(5, TimeUnit.SECONDS))
        } finally {
            takeBatch.countDown()
            resume.countDown()
            sender.close()
        }
        val reset = if (released) listOf(idle) else emptyList()
        assertEquals(listOf(first, busy) + reset + listOf(pressed(0x07), idle, fresh, fresh), sent)
    }

    private fun pressed(key: Int) = KeyboardState(keys = mutableListOf(key)).report()
}
