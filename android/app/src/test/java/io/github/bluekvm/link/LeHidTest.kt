package io.github.bluekvm.link

import android.bluetooth.BluetoothDevice.BOND_BONDED
import android.bluetooth.BluetoothDevice.BOND_BONDING
import android.bluetooth.BluetoothDevice.BOND_NONE
import android.bluetooth.BluetoothGatt
import io.github.bluekvm.hid.KEYBOARD_ID
import io.github.bluekvm.hid.KeyboardState
import io.github.bluekvm.hid.MOUSE_ID
import io.github.bluekvm.hid.Report
import io.github.bluekvm.hid.idleReport
import io.github.bluekvm.hid.mouseReport
import io.github.bluekvm.input.RELEASE_ALL
import org.junit.Assert.*
import org.junit.Test

/** Simulate Android callbacks and elapsed time without a radio or sleeps. */
class LeHidTest {
    private class Timer(val at: Long, val token: Any, val task: () -> Unit)

    private class Radio(mac: String? = "mac", saved: Int = 0) : LeHid.Port {
        val hid = LeHid(mac, saved, this)
        private val timers = mutableListOf<Timer>()
        private var time = 0L
        var bond = BOND_BONDED
        var up = true
        var encrypted = true
        var accepting = true
        var probeAccepted = true
        var advertising = false
        var reads = 0
        var probes = mutableListOf<Long>()
        var changes = mutableListOf<Pair<String, Int>>()
        var sent = mutableListOf<Pair<String, Report>>()
        val state get() = hid.state.value

        override fun now() = time
        override fun after(token: Any, ms: Long, task: () -> Unit) {
            timers += Timer(time + ms, token, task)
        }
        override fun cancel(token: Any) {
            timers.removeAll { it.token === token }
        }
        fun advance(ms: Long) {
            val end = time + ms
            while (true) {
                val next = timers.minByOrNull { it.at } ?: break
                if (next.at > end) break
                timers.remove(next)
                time = next.at
                next.task()
            }
            time = end
        }

        override fun bond(address: String) = bond
        override fun connected(address: String) = up
        override fun encrypted(address: String) = encrypted
        override fun name(address: String) = address
        override fun save(address: String, subscriptions: Int) { changes += address to subscriptions }
        override fun advertise(on: Boolean) { advertising = on }
        override fun readPhy(address: String) { reads++ }
        override fun databaseChanged(done: (Boolean) -> Unit) {
            probes += time
            done(probeAccepted)
        }
        override fun notify(address: String, report: Report): Boolean {
            sent += address to report
            return accepting
        }
        fun subscribeBoth(address: String = "mac") {
            hid.subscribe(address, KEYBOARD_ID, true)
            hid.subscribe(address, MOUSE_ID, true)
        }
        fun start() {
            hid.published()
            hid.connected("mac")
            subscribeBoth()
            hid.sent("mac", true)
            assertTrue(state.connected)
        }
    }

    @Test fun focusLossInvalidatesPostedInputButKeepsTheLastButtonRelease() = with(Radio()) {
        start()
        val old = hid.inputToken!!
        val down = mouseReport(1, 123, 456)
        val up = mouseReport(0, 123, 456)
        val enter = KeyboardState(keys = mutableListOf(0x28)).report()
        hid.send(old, down)
        hid.send(old, enter)
        hid.send(old, up)
        hid.send(old, RELEASE_ALL)
        hid.send(hid.inputToken!!, RELEASE_ALL)
        hid.send(old, enter)
        assertEquals(2, sent.size)
        hid.sent("mac", true) // Finish the in-flight drag.
        hid.sent("mac", true)
        hid.sent("mac", true)
        assertEquals(listOf(idleReport(KEYBOARD_ID), down, RELEASE_ALL, up), sent.map { it.second })
        assertTrue(state.connected)
    }

    @Test fun confirmationKeepsTheRestoredInputSession() = with(Radio(saved = 3)) {
        hid.published()
        hid.connected("mac")
        hid.phyRead("mac", true)
        advance(4000)
        hid.sent("mac", true)
        val restored = state as LinkState.LeRestored
        val token = hid.inputToken
        hid.confirmInput(restored)
        assertSame(restored, state.inputSession)
        assertSame(token, hid.inputToken)
    }

    @Test fun rejectPreparedPartialAndIndicationWrites() {
        val notify = byteArrayOf(1, 0)
        assertEquals(BluetoothGatt.GATT_SUCCESS, cccdStatus(false, 0, notify))
        assertEquals(BluetoothGatt.GATT_SUCCESS, cccdStatus(false, 0, byteArrayOf(0, 0)))
        assertEquals(BluetoothGatt.GATT_REQUEST_NOT_SUPPORTED, cccdStatus(true, 0, notify))
        assertEquals(BluetoothGatt.GATT_INVALID_OFFSET, cccdStatus(false, 1, notify))
        for (value in listOf(null, byteArrayOf(1), byteArrayOf(1, 0, 0), byteArrayOf(2, 0), byteArrayOf(3, 0), byteArrayOf(1, 1))) {
            assertNotEquals(BluetoothGatt.GATT_SUCCESS, cccdStatus(false, 0, value))
        }
        assertTrue(validLePhy(1, 2, BluetoothGatt.GATT_SUCCESS))
        assertFalse(validLePhy(0, 0, BluetoothGatt.GATT_SUCCESS))
        assertFalse(validLePhy(1, 1, BluetoothGatt.GATT_FAILURE))
    }

    @Test fun pairingBeforePublicationAndPasskeyNeedsBothReportsAndSendCompletion() = with(Radio(mac = null)) {
        hid.pairing()
        hid.connected("mac")
        bond = BOND_BONDING
        hid.subscribe("mac", MOUSE_ID, true)
        advance(500)
        assertTrue(changes.isEmpty())
        bond = BOND_BONDED
        advance(500)
        assertEquals(listOf("mac" to 2), changes)
        hid.subscribe("mac", KEYBOARD_ID, true)
        assertFalse(state.acceptsInput)
        assertTrue(sent.isEmpty())
        hid.published()
        assertEquals(listOf("mac" to idleReport(KEYBOARD_ID)), sent)
        assertEquals(LinkState.Connecting, state)
        hid.sent("other", true)
        assertFalse(state.connected)
        hid.sent("mac", true)
        assertTrue(state.connected)
        assertEquals("mac" to 3, changes.last())
        assertFalse(advertising)
        advance(1999)
        assertTrue(probes.isEmpty())
        advance(40_000)
        assertEquals(listOf(3000L), probes)
        assertTrue(state.connected)
    }

    @Test fun phyCannotInventCccdsAndSilentMacGetsBoundedRediscovery() = with(Radio()) {
        hid.connected("mac")
        hid.published()
        hid.phyRead("mac", true)
        assertFalse(hid.subscribed("mac", KEYBOARD_ID))
        advance(34_999)
        assertEquals(listOf(4000L, 10_000L, 30_000L), probes)
        assertEquals(LinkState.Connecting, state)
        advance(1)
        assertEquals(LinkState.LeUnavailable, state)
        assertTrue(sent.isEmpty())
        subscribeBoth()
        hid.sent("mac", true)
        assertTrue(state.connected)
    }

    @Test fun restoredReportsWorkWithoutNewWritesButNeedConfirmation() = with(Radio(saved = 3)) {
        hid.published()
        hid.connected("mac")
        hid.phyRead("mac", true)
        assertTrue(hid.subscribed("mac", MOUSE_ID))
        assertTrue(hid.subscribed("mac", KEYBOARD_ID))
        assertFalse(state.acceptsInput)
        advance(4000)
        assertFalse(state.acceptsInput)
        hid.sent("mac", true)
        val restored = state as LinkState.LeRestored
        assertTrue(state.acceptsInput)
        val token = hid.inputToken!!
        val click = mouseReport(1, 123, 456)
        val key = KeyboardState(1).report()
        hid.send(token, click)
        hid.send(token, key)
        assertEquals(click, sent.last().second)
        hid.sent("mac", true)
        assertEquals(key, sent.last().second)
        hid.sent("mac", true)
        advance(31_000)
        assertEquals(restored, state)
        hid.confirmInput(restored)
        assertTrue(state.connected)
    }

    @Test fun latestExplicitWriteOverridesSavedBitsAndLatePhy() = with(Radio(saved = 3)) {
        hid.published()
        hid.connected("mac")
        hid.subscribe("mac", KEYBOARD_ID, false)
        hid.subscribe("mac", MOUSE_ID, true)
        hid.phyRead("mac", true)
        advance(35_000)
        assertTrue(sent.isEmpty())
        assertFalse(hid.subscribed("mac", KEYBOARD_ID))
        assertEquals(listOf("mac" to 2), changes)
        hid.disconnected("mac")
        hid.connected("mac")
        hid.phyRead("mac", true)
        advance(4000)
        assertFalse(state.acceptsInput)
        assertTrue(sent.isEmpty())
        hid.subscribe("mac", KEYBOARD_ID, true)
        hid.sent("mac", true)
        assertTrue(state is LinkState.LeRestored)
        hid.subscribe("mac", MOUSE_ID, true)
        assertTrue(state.connected)
        hid.subscribe("mac", MOUSE_ID, false)
        assertFalse(state.acceptsInput)
        assertNull(hid.inputToken)
        assertEquals("mac" to 1, changes.last())
    }

    @Test fun classicGattOtherPeersAndStalePhyAreNotInput() = with(Radio(saved = 3)) {
        hid.published()
        hid.connected("other")
        subscribeBoth("other")
        hid.connected("mac")
        hid.disconnected("mac")
        hid.connected("mac")
        hid.phyRead("mac", true) // From the previous connection
        assertEquals(2, reads)
        hid.phyRead("mac", false)
        advance(35_000)
        assertEquals(LinkState.LeUnavailable, state)
        assertTrue(sent.isEmpty())
        assertTrue(probes.isEmpty())
        assertTrue(changes.isEmpty())
    }

    @Test fun pairingExpiryDisconnectAndCloseInvalidateDelayedBondWork() {
        for (event in listOf("expire", "disconnect", "close", "cancel")) with(Radio(mac = null)) {
            hid.published()
            hid.pairing()
            hid.connected("candidate")
            bond = BOND_BONDING
            subscribeBoth("candidate")
            when (event) {
                "expire" -> advance(120_000)
                "disconnect" -> hid.disconnected("candidate")
                "close" -> hid.close()
                "cancel" -> {
                    hid.subscribe("candidate", KEYBOARD_ID, false)
                    hid.subscribe("candidate", MOUSE_ID, false)
                }
            }
            bond = BOND_BONDED
            advance(121_000)
            assertTrue(event, changes.isEmpty())
            assertTrue(event, sent.isEmpty())
            assertFalse(event, state.acceptsInput)
        }
    }

    @Test fun missingDisconnectCallbackAndLostBondStopInput() {
        for (lostBond in listOf(false, true)) with(Radio()) {
            start()
            if (lostBond) bond = BOND_NONE else up = false
            advance(5000)
            assertFalse(state.acceptsInput)
            assertNull(hid.inputToken)
            if (lostBond) {
                assertEquals(LinkState.NotPaired, state)
                assertEquals("mac" to 0, changes.last())
            } else {
                assertTrue(state is LinkState.Lost)
                assertTrue(advertising)
            }
        }
    }

    @Test fun failedCallbackRetriesSameReleaseBeforeFollowingReports() = with(Radio()) {
        start()
        val token = hid.inputToken!!
        val release = mouseReport(0, 125, 126)
        val key = KeyboardState(2).report()
        hid.send(token, release)
        hid.send(token, key)
        hid.sent("mac", false)
        advance(20)
        assertEquals(listOf(release, release), sent.takeLast(2).map { it.second })
        hid.sent("mac", true)
        assertEquals(key, sent.last().second)
        hid.sent("mac", true)
        assertTrue(state.connected)
    }

    @Test fun disconnectDoesNotReplayQueuedInputOrCountAnOldCompletion() = with(Radio()) {
        start()
        val stale = hid.inputToken!!
        hid.send(stale, KeyboardState(3).report())
        hid.send(stale, mouseReport(1, 20, 30))
        hid.disconnected("mac")
        hid.connected("mac")
        subscribeBoth()
        assertEquals(2, sent.size)
        hid.sent("mac", true)
        assertFalse(state.connected)
        assertEquals(idleReport(KEYBOARD_ID), sent.last().second)
        hid.sent("mac", true)
        assertTrue(state.connected)
        hid.send(stale, KeyboardState(4).report())
        assertEquals(3, sent.size)
        advance(2000)
        assertEquals(listOf(2000L), probes)
    }

    @Test fun replacingMacClearsCachedSubscriptionsAndOldTimers() = with(Radio()) {
        start()
        val stale = hid.inputToken!!
        advance(500)
        hid.pairing()
        hid.connected("new")
        hid.subscribe("new", MOUSE_ID, true)
        hid.phyRead("mac", true)
        subscribeBoth("mac")
        advance(2000)
        assertTrue(probes.isEmpty())
        assertFalse(state.acceptsInput)
        assertFalse(hid.subscribed("new", KEYBOARD_ID))
        hid.subscribe("new", KEYBOARD_ID, true)
        hid.sent("new", true)
        assertEquals("new", (state as LinkState.Connected).name)
        hid.send(stale, KeyboardState(1).report())
        hid.disconnected("mac")
        assertEquals(2, sent.size)
        assertEquals("new" to 3, changes.last())
        assertTrue(state.connected)
    }

    @Test fun missingCompletionStopsTheQueueAndDoesNotGrantExtraCredits() = with(Radio()) {
        start()
        val token = hid.inputToken!!
        hid.send(token, KeyboardState(2).report())
        hid.send(token, mouseReport(1, 123, 456))
        hid.sent("other", true)
        advance(2000)
        assertEquals(LinkState.LeUnavailable, state)
        hid.sent("mac", true)
        hid.send(token, mouseReport(0, 123, 456))
        assertEquals(2, sent.size)
        assertFalse(state.acceptsInput)
    }

    @Test fun refusalsAreBoundedEvenIfStackKeepsRejectingNotifications() = with(Radio()) {
        start()
        accepting = false
        hid.send(hid.inputToken!!, KeyboardState(2).report())
        advance(150)
        assertEquals(LinkState.LeUnavailable, state)
        assertNull(hid.inputToken)
        hid.phyRead("mac", true)
        advance(100_000)
        assertEquals(5, sent.size)
        assertEquals(3, probes.size)
    }

    @Test fun encryptedInputWaitsForEncryptionAndRecoversWhenItBecomesAvailable() = with(Radio()) {
        encrypted = false
        hid.published()
        hid.connected("mac")
        subscribeBoth()
        advance(3000)
        assertTrue(sent.isEmpty())
        assertFalse(state.connected)
        encrypted = true
        advance(2200)
        hid.sent("mac", true)
        assertTrue(state.connected)
    }

    @Test fun disconnectDuringNotificationDoesNotReplaceLostWithAnOldTimeout() = with(Radio()) {
        start()
        hid.send(hid.inputToken!!, KeyboardState(2).report())
        hid.disconnected("mac")
        advance(10_000)
        assertTrue(state is LinkState.Lost)
        assertTrue(probes.isEmpty())
    }

    @Test fun databaseChangeFailureRetriesWithoutTakingDownWorkingHid() = with(Radio()) {
        probeAccepted = false
        start()
        advance(40_000)
        assertEquals(listOf(2000L, 4000L, 6000L), probes)
        assertTrue(state.connected)
        hid.send(hid.inputToken!!, mouseReport(0, 128, 128))
        assertEquals(MOUSE_ID, sent.last().second.id)
    }

    @Test fun repeatedCallbackErrorsRequireFreshSubscriptions() = with(Radio()) {
        start()
        val old = hid.inputToken!!
        hid.send(old, KeyboardState(2).report())
        repeat(4) {
            hid.sent("mac", false)
            advance(100)
        }
        assertEquals(LinkState.LeUnavailable, state)
        advance(5000)
        assertNull(hid.inputToken)
        subscribeBoth()
        hid.sent("mac", true)
        assertTrue(state.connected)
        assertNotSame(old, hid.inputToken)
    }

    @Test fun disconnectDuringRecoveryCancelsProbesAndManualConfirmation() = with(Radio(saved = 3)) {
        hid.published()
        hid.connected("mac")
        hid.phyRead("mac", true)
        advance(4000)
        hid.sent("mac", true)
        val restored = state as LinkState.LeRestored
        hid.disconnected("mac")
        hid.connected("mac")
        hid.phyRead("mac", true)
        advance(4000)
        hid.sent("mac", true)
        hid.confirmInput(restored)
        assertTrue(state is LinkState.LeRestored)
        hid.close()
        advance(40_000)
        assertFalse(state.acceptsInput)
        assertEquals(listOf(4000L, 8000L), probes)
    }

    @Test fun unsubscribeBeforePublicationSurvivesTheNextConnection() = with(Radio(saved = 3)) {
        hid.connected("mac")
        hid.subscribe("mac", MOUSE_ID, false)
        hid.disconnected("mac")
        hid.published()
        hid.connected("mac")
        hid.phyRead("mac", true)
        advance(35_000)
        assertTrue(sent.isEmpty())
        assertEquals(listOf("mac" to 1), changes)
    }

    @Test fun movementCoalescesButButtonTransitionsAndKeysStayOrdered() = with(Radio()) {
        start()
        val token = hid.inputToken!!
        for (x in 1..10) hid.send(token, mouseReport(0, x, 42))
        val down = mouseReport(1, 10, 42)
        val up = mouseReport(0, 10, 42)
        val key = KeyboardState(1).report()
        hid.send(token, down)
        hid.send(token, key)
        hid.send(token, up)
        repeat(5) { hid.sent("mac", true) }
        assertEquals(listOf(mouseReport(0, 1, 42), mouseReport(0, 10, 42), down, key, up), sent.drop(1).map { it.second })
    }
}
