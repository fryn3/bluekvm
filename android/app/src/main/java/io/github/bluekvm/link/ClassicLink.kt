// Android 9+ Classic Bluetooth HID Device transport.
package io.github.bluekvm.link

import android.annotation.SuppressLint
import android.bluetooth.BluetoothAdapter
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothHidDevice
import android.bluetooth.BluetoothHidDeviceAppQosSettings
import android.bluetooth.BluetoothHidDeviceAppSdpSettings
import android.bluetooth.BluetoothProfile
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.SystemClock
import io.github.bluekvm.Failure
import io.github.bluekvm.Log
import io.github.bluekvm.hid.REPORT_DESCRIPTOR
import io.github.bluekvm.hid.Report
import io.github.bluekvm.hid.featureReport
import io.github.bluekvm.hid.idleReport
import java.util.concurrent.Executors

@SuppressLint("MissingPermission") // Bluetooth permission checks happen before constructing the link.
class ClassicLink(
    private val context: Context,
    private val adapter: BluetoothAdapter,
    /** Previously paired Mac address, if any. */
    private var macAddress: String?,
    private var keyboardType: String,
    /** Persist the newly paired host address. */
    private val onPaired: (address: String, name: String) -> Unit,
) : Link {
    override val transport = Transport.Classic
    private val main = Handler(Looper.getMainLooper())
    private val callbacks = Executors.newSingleThreadExecutor { Thread(it, "bt-hid") }
    private val sender = ReportSender("bt-send") { r -> sendNow(r) }
    override val state = sender.state

    private var hid: BluetoothHidDevice? = null
    /** Close the profile proxy even after a service disconnect when Bluetooth turns off. */
    private var proxy: BluetoothHidDevice? = null
    @Volatile private var closed = false
    /** Written on the HID callback thread and read on the main thread. */
    @Volatile private var registered = false
    private var host: BluetoothDevice? = null
    private var pairingUntil = 0L
    /** Connect once after registration on startup. */
    private var connectWhenRegistered = true

    private val listener = object : BluetoothProfile.ServiceListener {
        override fun onServiceConnected(profile: Int, p: BluetoothProfile) {
            if (closed) {
                adapter.closeProfileProxy(BluetoothProfile.HID_DEVICE, p)
                return
            }
            proxy = p as BluetoothHidDevice
            hid = p
            register()
        }

        override fun onServiceDisconnected(profile: Int) {
            hid = null
            registered = false
            if (!closed) {
                Log.failure(Failure.HidService)
                sender.set(LinkState.Error("Bluetooth HID service stopped"))
            }
        }
    }

    private val noProfile = Runnable {
        if (hid == null) sender.set(LinkState.Unsupported("HID Device profile. Classic Bluetooth keyboard mode is unavailable."))
    }

    init {
        sender.set(LinkState.Connecting)
        if (!adapter.getProfileProxy(context, listener, BluetoothProfile.HID_DEVICE)) {
            noProfile.run()
        } else {
            // A disabled vendor profile may never bind.
            main.postDelayed(noProfile, 4000)
        }
    }

    private val callback = object : BluetoothHidDevice.Callback() {
        override fun onAppStatusChanged(pluggedDevice: BluetoothDevice?, registered: Boolean) {
            Log.i("HID: app ${if (registered) "registered" else "unregistered"}")
            this@ClassicLink.registered = registered
            if (!registered) return
            main.removeCallbacks(retryRegister)
            registerTries = 0
            // A successful registration supersedes an earlier refusal. Retry the initial connection.
            val afterError = sender.state.value is LinkState.Error
            if (macAddress == null) {
                sender.set(LinkState.NotPaired)
            } else if (connectWhenRegistered || afterError) {
                connectWhenRegistered = false
                connect()
            }
        }

        override fun onConnectionStateChanged(device: BluetoothDevice, state: Int) {
            Log.i("HID: ${stateName(state)}")
            when (state) {
                BluetoothProfile.STATE_CONNECTED -> {
                    val name = runCatching { device.name }.getOrNull() ?: device.address
                    if (macAddress == null || pairingUntil > SystemClock.elapsedRealtime()) {
                        // During pairing remember the connecting host.
                        macAddress = device.address
                        pairingUntil = 0
                        onPaired(device.address, name)
                    }
                    if (device.address != macAddress) {
                        Log.w("HID: unexpected Mac. Disconnecting.")
                        hid?.disconnect(device)
                        return
                    }
                    host = device
                    sender.set(LinkState.Connected(name, SystemClock.elapsedRealtime()))
                }
                BluetoothProfile.STATE_CONNECTING -> if (device.address == macAddress) sender.set(LinkState.Connecting)
                BluetoothProfile.STATE_DISCONNECTED -> if (device.address == macAddress || host == device) {
                    host = null
                    if (pairingUntil > SystemClock.elapsedRealtime()) return
                    val was = sender.state.value
                    sender.set(
                        LinkState.Lost(
                            if (was is LinkState.Connecting) "Mac unresponsive. It may be asleep, off or out of range" else "Mac disconnected",
                            macReconnects = false,
                        )
                    )
                }
            }
        }

        override fun onGetReport(device: BluetoothDevice, type: Byte, id: Byte, bufferSize: Int) {
            val h = hid ?: return
            when (type) {
                BluetoothHidDevice.REPORT_TYPE_FEATURE -> {
                    val data = featureReport(id.toInt(), keyboardType)
                    Log.i("HID: Mac read keyboard type")
                    if (data != null) h.replyReport(device, type, id, data.copyOfRange(1, data.size))
                    else h.reportError(device, BluetoothHidDevice.ERROR_RSP_INVALID_RPT_ID)
                }
                BluetoothHidDevice.REPORT_TYPE_INPUT -> {
                    val r = idleReport(id.toInt())
                    if (r != null) h.replyReport(device, type, id, r.data)
                    else h.reportError(device, BluetoothHidDevice.ERROR_RSP_INVALID_RPT_ID)
                }
                else -> h.reportError(device, BluetoothHidDevice.ERROR_RSP_UNSUPPORTED_REQ)
            }
        }

        override fun onSetReport(device: BluetoothDevice, type: Byte, id: Byte, data: ByteArray) {
            hid?.reportError(device, BluetoothHidDevice.ERROR_RSP_SUCCESS)
        }

        override fun onSetProtocol(device: BluetoothDevice, protocol: Byte) {
            Log.i("HID: Mac selected protocol $protocol")
        }

        override fun onInterruptData(device: BluetoothDevice, reportId: Byte, data: ByteArray) {
            // Ignore keyboard LED output for now.
        }

        override fun onVirtualCableUnplug(device: BluetoothDevice) {
            Log.w("HID: Mac removed pairing (virtual cable unplug)")
            sender.set(LinkState.NotPaired)
        }
    }

    /** Retry transient HID registration failures caused by stack startup. */
    private fun register() {
        val h = hid ?: return
        main.removeCallbacks(noProfile)
        main.removeCallbacks(retryRegister)
        if (closed || registered) return
        val sdp = BluetoothHidDeviceAppSdpSettings(
            "bluekvm", "Keyboard and mouse", "bluekvm", BluetoothHidDevice.SUBCLASS1_COMBO, REPORT_DESCRIPTOR,
        )
        val qos = BluetoothHidDeviceAppQosSettings(
            BluetoothHidDeviceAppQosSettings.SERVICE_BEST_EFFORT, 800, 9, 0, 11250, BluetoothHidDeviceAppQosSettings.MAX,
        )
        if (h.registerApp(sdp, null, qos, callbacks, callback)) return
        registerTries++
        Log.failure(Failure.HidRegistration)
        main.postDelayed(retryRegister, REGISTER_WAIT_MS)
    }

    private var registerTries = 0

    private val retryRegister = Runnable {
        if (closed || registered) return@Runnable
        if (registerTries >= REGISTER_TRIES) {
            sender.set(
                LinkState.Error(
                    "Android could not register a keyboard. Toggle Bluetooth and try again. If the problem persists, " +
                        "another keyboard or remote app may be using HID"
                )
            )
            return@Runnable
        }
        hid?.unregisterApp()
        register()
    }

    private fun connect() {
        val h = hid ?: return
        val address = macAddress ?: return sender.set(LinkState.NotPaired)
        if (!registered) {
            connectWhenRegistered = true
            return
        }
        // getRemoteDevice includes the supplied address in its exception for malformed preferences.
        if (!BluetoothAdapter.checkBluetoothAddress(address)) {
            Log.w("HID: invalid saved pairing")
            return sender.set(LinkState.NotPaired)
        }
        val device = adapter.getRemoteDevice(address)
        if (device.bondState != BluetoothDevice.BOND_BONDED) {
            Log.w("HID: Mac is no longer paired")
            return sender.set(LinkState.NotPaired)
        }
        sender.set(LinkState.Connecting)
        if (!h.connect(device)) sender.set(LinkState.Lost("Android did not start the connection", macReconnects = false))
    }

    private fun sendNow(report: Report): Boolean {
        val h = hid ?: return false
        val d = host ?: return false
        return h.sendReport(d, report.id, report.data)
    }

    override fun send(report: Report, session: LinkState) = sender.send(report, session)

    override fun reconnect() {
        val s = state.value
        if (s is LinkState.Connected || s is LinkState.Connecting || s is LinkState.Pairing) return
        callbacks.execute { connect() }
    }

    /** Initiate the HID channel if the Mac did not open it after bonding. */
    private val bonds = object : BroadcastReceiver() {
        override fun onReceive(c: Context, intent: Intent) {
            val device: BluetoothDevice = (if (Build.VERSION.SDK_INT >= 33) {
                intent.getParcelableExtra(BluetoothDevice.EXTRA_DEVICE, BluetoothDevice::class.java)
            } else {
                @Suppress("DEPRECATION") intent.getParcelableExtra(BluetoothDevice.EXTRA_DEVICE)
            }) ?: return
            val bond = intent.getIntExtra(BluetoothDevice.EXTRA_BOND_STATE, BluetoothDevice.BOND_NONE)
            Log.i("HID: ${if (bond == BluetoothDevice.BOND_BONDED) "paired" else if (bond == BluetoothDevice.BOND_BONDING) "pairing" else "unpaired"}")
            if (bond != BluetoothDevice.BOND_BONDED || pairingUntil <= SystemClock.elapsedRealtime()) return
            main.postDelayed({
                if (host == null && pairingUntil > SystemClock.elapsedRealtime()) {
                    Log.i("HID: starting connection")
                    hid?.connect(device)
                }
            }, 2500)
        }
    }
    private var bondsOn = false

    override fun startPairing() {
        // Accept a Mac connection during Android's two-minute discoverability window.
        pairingUntil = SystemClock.elapsedRealtime() + 120_000
        host?.let { hid?.disconnect(it) }
        if (!bondsOn) {
            val f = IntentFilter(BluetoothDevice.ACTION_BOND_STATE_CHANGED)
            if (Build.VERSION.SDK_INT >= 33) context.registerReceiver(bonds, f, Context.RECEIVER_EXPORTED)
            else context.registerReceiver(bonds, f)
            bondsOn = true
        }
        sender.set(LinkState.Pairing(120))
        tick()
    }

    private fun tick() {
        val left = ((pairingUntil - SystemClock.elapsedRealtime()) / 1000).toInt()
        if (state.value !is LinkState.Pairing) return
        if (left <= 0) {
            pairingUntil = 0
            sender.set(if (macAddress == null) LinkState.NotPaired else LinkState.Lost("Pairing failed", false))
            return
        }
        sender.set(LinkState.Pairing(left))
        main.postDelayed({ tick() }, 1000)
    }

    override fun setKeyboardType(type: String) {
        keyboardType = type
    }

    override fun close() {
        closed = true
        main.removeCallbacksAndMessages(null)
        if (bondsOn) runCatching { context.unregisterReceiver(bonds) }
        sender.close()
        val h = hid
        if (h != null) {
            host?.let { h.disconnect(it) }
            h.unregisterApp()
        }
        proxy?.let { adapter.closeProfileProxy(BluetoothProfile.HID_DEVICE, it) }
        callbacks.shutdown()
    }

    private fun stateName(state: Int) = when (state) {
        BluetoothProfile.STATE_CONNECTED -> "connected"
        BluetoothProfile.STATE_CONNECTING -> "connecting"
        BluetoothProfile.STATE_DISCONNECTING -> "disconnecting"
        else -> "disconnected"
    }

    private companion object {
        /** Bound registration retries to handle delayed Bluetooth stack callbacks. */
        const val REGISTER_TRIES = 3
        const val REGISTER_WAIT_MS = 1000L
    }
}
