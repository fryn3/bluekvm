package io.github.bluekvm.link

import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothGatt
import android.os.Build
import io.github.bluekvm.hid.KEYBOARD_ID
import io.github.bluekvm.hid.MOUSE_ID
import io.github.bluekvm.hid.Report
import io.github.bluekvm.hid.dropStaleMotion
import io.github.bluekvm.hid.idleReport
import io.github.bluekvm.input.RELEASE_ALL
import kotlinx.coroutines.flow.MutableStateFlow

/** The GATT server only offers notifications. Never treat a malformed write as an unsubscribe. */
internal fun cccdStatus(prepared: Boolean, offset: Int, value: ByteArray?): Int = when {
    prepared -> BluetoothGatt.GATT_REQUEST_NOT_SUPPORTED
    offset != 0 -> BluetoothGatt.GATT_INVALID_OFFSET
    value == null || value.size != 2 -> BluetoothGatt.GATT_INVALID_ATTRIBUTE_LENGTH
    value[1].toInt() != 0 || value[0].toInt() !in 0..1 -> BluetoothGatt.GATT_REQUEST_NOT_SUPPORTED
    else -> BluetoothGatt.GATT_SUCCESS
}

internal fun validLePhy(tx: Int, rx: Int, status: Int): Boolean {
    fun valid(phy: Int) = phy in BluetoothDevice.PHY_LE_1M..BluetoothDevice.PHY_LE_CODED ||
        (Build.VERSION.SDK_INT >= 37 && phy == BluetoothDevice.PHY_LE_HDT)
    return status == BluetoothGatt.GATT_SUCCESS && valid(tx) && valid(rx)
}

/** All events run on one handler. Peer and Output identities outlive individual delayed callbacks. */
internal class LeHid(private var mac: String?, private var saved: Int, private val port: Port) {
    interface Port {
        fun now(): Long
        fun after(token: Any, ms: Long, task: () -> Unit)
        fun cancel(token: Any)
        fun bond(address: String): Int
        fun connected(address: String): Boolean
        fun encrypted(address: String): Boolean
        fun name(address: String): String
        fun save(address: String, subscriptions: Int)
        fun advertise(on: Boolean)
        fun readPhy(address: String)
        fun databaseChanged(done: (Boolean) -> Unit = {})
        fun notify(address: String, report: Report): Boolean
    }

    /** Subscriptions include the bonded cache. Fresh tracks only enables written on this connection. */
    private class Peer(val address: String, var subscriptions: Int) {
        var fresh = 0
        var phy = false
        var canRestore = false
        var requireFresh = false
        var started = false
        var bondDeadline = 0L
        var announced = false
        var waitForRefresh = subscriptions == BOTH
        var refreshing = false
        var mapServed = false
        val discovery = Any()
        val announce = Any()
    }

    private class Output(val peer: Peer) {
        // Check the send path and release any stuck keys. An absolute idle mouse would move the pointer.
        val queue = mutableListOf(idleReport(KEYBOARD_ID)!!)
        var buttonChange: Report? = null
        var retries = 0
        var ready = false
    }

    val state = MutableStateFlow<LinkState>(LinkState.Connecting)
    private var published = false
    private var closed = false
    private val peers = mutableMapOf<String, Peer>()
    private var host: Peer? = null
    private var pairingUntil = 0L
    private val pairingTimer = Any()
    private val phyRequests = mutableMapOf<String, Peer>()
    private var output: Output? = null
    private var pending: Output? = null
    private val missingCallbacks = mutableSetOf<String>()
    // Captured by input producers before posting to the handler. Never deliver an old batch to a new host.
    @Volatile var inputToken: Any? = null
        private set

    fun published() {
        if (closed || published) return
        published = true
        val peer = host
        when {
            pairingUntil != 0L -> port.advertise(true)
            peer != null -> start(peer)
            else -> waitForMac()
        }
    }

    private fun waitForMac() {
        val address = mac
        if (address == null || port.bond(address) == BluetoothDevice.BOND_NONE) {
            if (address != null && saved != 0) remember(address, 0)
            state.value = LinkState.NotPaired
            port.advertise(false)
        } else {
            state.value = LinkState.Lost("Mac disconnected", macReconnects = true)
            port.advertise(true)
        }
    }

    fun connected(address: String) {
        if (closed || address in peers) return
        val known = address == mac && pairingUntil == 0L
        val bonded = known && port.bond(address) == BluetoothDevice.BOND_BONDED
        val peer = Peer(address, if (bonded) saved and BOTH else 0)
        peers[address] = peer
        if (known && host == null) {
            host = peer
            start(peer)
        }
    }

    fun disconnected(address: String) {
        val peer = peers.remove(address) ?: return
        if (host === peer) {
            forgetHost()
            if (!closed && published && pairingUntil == 0L) waitForMac()
        }
    }

    private fun forgetHost() {
        host?.let {
            port.cancel(it)
            port.cancel(it.discovery)
            port.cancel(it.announce)
        }
        host = null
        stopOutput()
    }

    fun pairing() {
        if (closed) return
        forgetHost()
        // An existing GATT connection may stay open while the user chooses a different Mac.
        peers.replaceAll { address, _ -> Peer(address, 0) }
        port.cancel(pairingTimer)
        pairingUntil = port.now() + 120_000
        if (published) port.advertise(true)
        tick()
    }

    private fun tick() {
        if (closed || pairingUntil == 0L) return
        val remaining = pairingUntil - port.now()
        if (remaining <= 0) {
            pairingUntil = 0
            forgetHost()
            val previous = mac
            if (previous != null && peers.remove(previous) != null) connected(previous)
            else if (published) waitForMac()
            return
        }
        state.value = LinkState.Pairing(((remaining + 999) / 1000).toInt())
        port.after(pairingTimer, minOf(remaining, 1000)) { tick() }
    }

    fun accepts(address: String): Boolean = !closed && address in peers &&
        (if (pairingUntil != 0L) port.now() < pairingUntil && (host == null || host?.address == address)
        else address == (host?.address ?: mac))

    fun subscribed(address: String, id: Int): Boolean =
        accepts(address) && (peers.getValue(address).subscriptions and bit(id)) != 0

    /** Only validated writes to encrypted input CCCDs reach here. */
    fun subscribe(address: String, id: Int, on: Boolean) {
        if (!accepts(address)) return
        val field = bit(id)
        if (field == 0) return
        val bond = port.bond(address)
        if (bond == BluetoothDevice.BOND_NONE) return disconnected(address)
        val peer = peers.getValue(address)
        peer.subscriptions = if (on) peer.subscriptions or field else peer.subscriptions and field.inv()
        peer.fresh = if (on) peer.fresh or field else peer.fresh and field.inv()
        if (host == null && on) host = peer
        if (host !== peer) return
        if (!on) {
            stopOutput()
            port.cancel(peer.announce)
            if (pairingUntil != 0L && peer.fresh == 0) return forgetHost()
        }
        if (bond != BluetoothDevice.BOND_BONDED) {
            if (!peer.started) start(peer)
            else disconnected(address)
            return
        }
        // Even before LE is verified, a disable must invalidate the corresponding cached bit.
        if (!peer.phy && !on && address == mac) remember(address, saved and field.inv())
        if (!peer.started) return start(peer)
        if (peer.phy) remember(address, peer.subscriptions)
        if (!on || state.value == LinkState.LeUnavailable) {
            state.value = LinkState.Connecting
            discover(peer)
        }
        ready(peer)
    }

    private fun remember(address: String, mask: Int) {
        if (address == mac && saved == mask) return
        mac = address
        saved = mask
        port.save(address, mask)
    }

    /** A Mac may subscribe before the passkey is confirmed or connect before publication. */
    private fun start(peer: Peer) {
        if (closed || host !== peer || peer.started) return
        port.cancel(peer)
        if (pairingUntil != 0L && port.now() >= pairingUntil) return tick()
        when (port.bond(peer.address)) {
            BluetoothDevice.BOND_BONDING -> {
                if (peer.bondDeadline == 0L) peer.bondDeadline = port.now() + 120_000
                if (port.now() >= peer.bondDeadline) {
                    forgetHost()
                    state.value = LinkState.LeUnavailable
                    return
                }
                port.after(peer, 300) { start(peer) }
                return
            }
            BluetoothDevice.BOND_BONDED -> {
                if (peer.fresh != 0) {
                    pairingUntil = 0
                    port.cancel(pairingTimer)
                }
            }
            else -> {
                forgetHost()
                if (published && pairingUntil == 0L) waitForMac()
                return
            }
        }
        if (!published || pairingUntil != 0L) return
        peer.started = true
        state.value = LinkState.Connecting
        // macOS also discovers HID, writes both CCCDs and acknowledges sends over Classic GATT.
        // Verify every connection, even if both writes arrived before publication or bonding.
        requestPhy(peer)
        discover(peer)
        monitor(peer)
    }

    private fun requestPhy(peer: Peer) {
        // Android only echoes the address. Drain an earlier request before reusing the same address.
        if (phyRequests.putIfAbsent(peer.address, peer) == null) port.readPhy(peer.address)
    }

    fun phyRead(address: String, le: Boolean) {
        val requested = phyRequests.remove(address) ?: return
        val peer = host ?: return
        if (peer.address != address || !peer.started) return
        if (requested !== peer) return requestPhy(peer)
        if (!live(peer)) return disconnected(address)
        if (!le) {
            state.value = LinkState.LeNotDetected
            return
        }
        peer.phy = true
        if (state.value == LinkState.LeNotDetected) {
            // A delayed answer can arrive after the last scheduled probe.
            state.value = LinkState.Connecting
            discover(peer)
        }
        if (peer.fresh != 0) remember(address, peer.subscriptions)
        ready(peer)
    }

    private fun live(peer: Peer) = port.connected(peer.address) && port.bond(peer.address) == BluetoothDevice.BOND_BONDED

    private fun monitor(peer: Peer) {
        port.after(peer, 5000) {
            if (host !== peer) return@after
            if (!live(peer) || (output != null && !port.encrypted(peer.address))) disconnected(peer.address)
            else monitor(peer)
        }
    }

    private fun discover(peer: Peer) {
        port.cancel(peer.discovery)
        // The Mac can ignore database changes sent before encryption. Always leave time for rediscovery.
        for (delay in listOf(4000L, 10_000L, 30_000L)) {
            port.after(peer.discovery, delay) {
                if (host !== peer || state.value.connected) return@after
                if (!peer.phy) requestPhy(peer)
                else if (peer.fresh == BOTH) ready(peer)
                else if (port.encrypted(peer.address)) {
                    port.databaseChanged()
                    peer.canRestore = true
                    ready(peer)
                }
            }
        }
        port.after(peer.discovery, 35_000) {
            if (host === peer && output == null) {
                state.value = if (peer.phy) LinkState.LeUnavailable else LinkState.LeNotDetected
            }
        }
    }

    private fun ready(peer: Peer) {
        if (!peer.started || host !== peer || !peer.phy) return
        if (peer.address in missingCallbacks) {
            state.value = LinkState.LeUnavailable
            return
        }
        val restored = peer.canRestore && !peer.requireFresh && peer.subscriptions == BOTH
        if (peer.fresh != BOTH && !restored) return
        if (!live(peer)) return disconnected(peer.address)
        if (!port.encrypted(peer.address)) return
        if (restored) peer.waitForRefresh = false
        if (peer.fresh == BOTH) {
            peer.requireFresh = false
            port.cancel(peer.discovery)
            announce(peer)
            // A cached Mac can initially subscribe twice. Hold input until it has rebuilt its HID clients.
            if (peer.waitForRefresh) return
        }
        if (output == null) {
            output = Output(peer)
            pump()
        } else if (output?.ready == true && peer.fresh == BOTH) markConnected(peer)
    }

    /** macOS may only react to the first Service Changed after encryption. Keep HID visible for it. */
    private fun announce(peer: Peer, attempt: Int = 1) {
        if (peer.announced) return
        port.cancel(peer.announce)
        port.after(peer.announce, 2000) {
            if (host !== peer || peer.fresh != BOTH || peer.announced) return@after
            port.databaseChanged { changed ->
                if (host !== peer || peer.fresh != BOTH) return@databaseChanged
                peer.announced = changed
                if (!changed) {
                    if (attempt < 3) announce(peer, attempt + 1)
                    else if (peer.waitForRefresh) state.value = LinkState.LeUnavailable
                    return@databaseChanged
                }
                peer.refreshing = true
                port.after(peer, 1600) {
                    peer.refreshing = false
                    if (host === peer && peer.waitForRefresh) {
                        peer.waitForRefresh = false
                        if (peer.fresh == BOTH) ready(peer)
                    }
                }
            }
        }
    }

    // During Service Changed rediscovery macOS may open two HID clients and deliver each key twice.
    // Only suppress a second start of a successfully served map in this connection's refresh window.
    fun duplicateMap(address: String): Boolean {
        val peer = host ?: return false
        return peer.address == address && peer.refreshing && peer.mapServed
    }

    fun mapSent(address: String) {
        val peer = host ?: return
        if (peer.address == address && peer.refreshing) peer.mapServed = true
    }

    private fun markConnected(peer: Peer) {
        port.cancel(peer.discovery)
        if (!state.value.connected) {
            val restored = state.value as? LinkState.LeRestored
            state.value = LinkState.Connected(port.name(peer.address), port.now(), restored)
        }
    }

    fun confirmInput(restored: LinkState.LeRestored) {
        if (state.value !== restored) return
        val peer = output?.peer ?: return
        if (live(peer) && port.encrypted(peer.address)) markConnected(peer) else disconnected(peer.address)
    }

    fun reconnect() {
        if (closed || !published || pairingUntil != 0L || state.value.acceptsInput) return
        val peer = host
        if (peer != null && state.value == LinkState.LeNotDetected) requestPhy(peer)
        else if (peer == null && mac != null && state.value is LinkState.Lost) port.advertise(true)
    }

    fun send(token: Any, report: Report) {
        val out = output ?: return
        if (token !== inputToken || !out.ready || !subscribed(out.peer.address, report.id)) return
        if (report === RELEASE_ALL) {
            // A focus change cancels scheduled retries and reports posted from the typing thread.
            // Wait for the in-flight write before sending the neutral keyboard and any pending button-up.
            stopOutput()
            val reset = Output(out.peer)
            reset.ready = true
            reset.buttonChange = out.buttonChange
            reset.buttonChange?.takeIf { it.bytes[1].toInt() == 0 }?.let { reset.queue.add(it) }
            output = reset
            inputToken = Any()
            return pump()
        }
        if (report.id == MOUSE_ID && report.bytes[1] != (out.buttonChange?.bytes?.get(1) ?: 0.toByte())) {
            out.buttonChange = report
        }
        out.queue.add(report)
        if (out.queue.size > 2) dropStaleMotion(out.queue)
        if (out.queue.size > 256) return failed(out)
        if (out.queue.size == 1) pump()
    }

    private fun stopOutput() {
        inputToken = null
        output?.let {
            port.cancel(it)
            it.queue.clear()
        }
        output = null
        // Keep pending until its callback/timeout. onNotificationSent has no connection or report ID.
    }

    private fun pump() {
        val out = output ?: return
        val report = out.queue.firstOrNull() ?: return
        if (pending != null) return
        if (!port.notify(out.peer.address, report)) return retry(out)
        pending = out
        port.after(this, 2000) {
            if (pending !== out) return@after
            // An unaccounted callback could acknowledge a later key release. Require a new server.
            pending = null
            missingCallbacks.add(out.peer.address)
            if (output?.peer?.address == out.peer.address) {
                stopOutput()
                state.value = LinkState.LeUnavailable
            } else pump()
        }
    }

    fun sent(address: String, success: Boolean) {
        if (missingCallbacks.remove(address)) return
        val out = pending ?: return
        if (out.peer.address != address || closed) return
        port.cancel(this)
        pending = null
        if (out !== output) return pump()
        if (!success) return retry(out)
        val delivered = out.queue.removeAt(0)
        if (delivered === out.buttonChange && delivered.bytes[1].toInt() == 0) out.buttonChange = null
        out.retries = 0
        if (!out.ready) {
            if (!live(out.peer) || !port.encrypted(address)) {
                return disconnected(address)
            }
            out.ready = true
            inputToken = Any()
            port.advertise(false)
            if (out.peer.fresh == BOTH) markConnected(out.peer)
            else state.value = LinkState.LeRestored()
        }
        pump()
    }

    private fun retry(out: Output) {
        if (++out.retries > 3) return failed(out)
        port.after(out, 20L * out.retries) { if (out === output) pump() }
    }

    private fun failed(out: Output) {
        stopOutput()
        out.peer.fresh = 0
        out.peer.requireFresh = true
        port.cancel(out.peer.announce)
        state.value = LinkState.LeUnavailable
        discover(out.peer)
    }

    fun close() {
        closed = true
        forgetHost()
        peers.clear()
        phyRequests.clear()
        pending = null
        port.cancel(this)
        port.cancel(pairingTimer)
        if (state.value.acceptsInput) state.value = LinkState.Lost("Mac disconnected", macReconnects = false)
    }

    private companion object {
        const val BOTH = 3
        fun bit(id: Int) = when (id) {
            KEYBOARD_ID -> 1
            MOUSE_ID -> 2
            else -> 0
        }
    }
}
