// Common Mac input transport and connection state for Android.
//
// Classic HID and BLE share the desktop keyboard and mouse descriptor.
package io.github.bluekvm.link

import io.github.bluekvm.hid.Report
import kotlinx.coroutines.flow.StateFlow

/** Current Mac link state. */
sealed interface LinkState {
    /** Connecting. */
    data object Connecting : LinkState
    /** Connected since this elapsed realtime timestamp in milliseconds. */
    data class Connected(val name: String, val since: Long, val restoredFrom: LeRestored? = null) : LinkState
    /** A bonded Mac may keep its HID subscriptions without writing them again. Allow a manual check. */
    class LeRestored : LinkState
    /** The Mac opened GATT but Android could not verify an LE transport. */
    data object LeNotDetected : LinkState
    /** Discovery or delivery failed. Retry with a fresh GATT server. */
    data object LeUnavailable : LinkState
    /** Classic requires a reconnect request. A BLE host may reconnect on its own. */
    data class Lost(val why: String, val macReconnects: Boolean) : LinkState
    /** Bluetooth disabled. */
    data object BluetoothOff : LinkState
    /** No Bluetooth adapter. */
    data object NoAdapter : LinkState
    /** Nearby devices permission missing. */
    data object NoPermission : LinkState
    /** The device lacks this Bluetooth role. */
    data class Unsupported(val what: String) : LinkState
    /** The Mac has never been paired. */
    data object NotPaired : LinkState
    /** Discoverable and waiting for pairing. */
    data class Pairing(val secondsLeft: Int) : LinkState
    /** Platform Bluetooth error. */
    data class Error(val message: String) : LinkState
}

val LinkState.connected get() = this is LinkState.Connected
val LinkState.acceptsInput get() = connected || this is LinkState.LeRestored

/** Confirming a restored connection keeps the same input session, including any held keys. */
internal val LinkState.inputSession: LinkState get() = (this as? LinkState.Connected)?.restoredFrom ?: this

/** Selected Bluetooth transport. */
enum class Transport(val title: String) {
    Classic("Classic Bluetooth"),
    Le("Bluetooth LE"),
}

interface Link {
    val transport: Transport
    val state: StateFlow<LinkState>

    /** Reject a report if its original input session has already ended. */
    fun send(report: Report, session: LinkState)

    /** Connect or wake the saved Classic host. */
    fun reconnect()

    /** Advertise the controller for pairing. */
    fun startPairing()

    /** The Mac reads the physical type on connection. Supported types are ANSI, ISO and JIS. */
    fun setKeyboardType(type: String)

    fun close()
}
