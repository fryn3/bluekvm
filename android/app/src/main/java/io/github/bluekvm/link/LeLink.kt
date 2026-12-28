// BLE keyboard and mouse over GATT, matching the Windows HID profile.
//
// Keep the GATT services registered for the app lifetime and support Mac rediscovery after restarts.
package io.github.bluekvm.link

import android.annotation.SuppressLint
import android.bluetooth.BluetoothAdapter
import android.bluetooth.BluetoothDevice
import android.bluetooth.BluetoothGatt
import android.bluetooth.BluetoothGattCharacteristic
import android.bluetooth.BluetoothGattCharacteristic.PERMISSION_READ
import android.bluetooth.BluetoothGattCharacteristic.PERMISSION_READ_ENCRYPTED
import android.bluetooth.BluetoothGattCharacteristic.PERMISSION_WRITE_ENCRYPTED
import android.bluetooth.BluetoothGattCharacteristic.PROPERTY_NOTIFY
import android.bluetooth.BluetoothGattCharacteristic.PROPERTY_READ
import android.bluetooth.BluetoothGattCharacteristic.PROPERTY_WRITE
import android.bluetooth.BluetoothGattCharacteristic.PROPERTY_WRITE_NO_RESPONSE
import android.bluetooth.BluetoothGattDescriptor
import android.bluetooth.BluetoothGattServer
import android.bluetooth.BluetoothGattServerCallback
import android.bluetooth.BluetoothGattService
import android.bluetooth.BluetoothManager
import android.bluetooth.BluetoothProfile
import android.bluetooth.BluetoothStatusCodes
import android.bluetooth.le.AdvertiseCallback
import android.bluetooth.le.AdvertiseData
import android.bluetooth.le.AdvertiseSettings
import android.content.Context
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.ParcelUuid
import android.os.SystemClock
import io.github.bluekvm.Failure
import io.github.bluekvm.Log
import io.github.bluekvm.hid.KEYBOARD_ID
import io.github.bluekvm.hid.KeyboardState
import io.github.bluekvm.hid.MOUSE_ID
import io.github.bluekvm.hid.REPORT_DESCRIPTOR
import io.github.bluekvm.hid.Report
import io.github.bluekvm.hid.featureReport
import io.github.bluekvm.hid.idleReport
import java.util.UUID
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.Semaphore
import java.util.concurrent.TimeUnit

private fun uuid(short: Int): UUID = UUID.fromString("%08x-0000-1000-8000-00805f9b34fb".format(short))

private val HID_SERVICE = uuid(0x1812)
private val HID_INFORMATION = uuid(0x2A4A)
private val REPORT_MAP = uuid(0x2A4B)
private val HID_CONTROL_POINT = uuid(0x2A4C)
private val REPORT = uuid(0x2A4D)
private val PROTOCOL_MODE = uuid(0x2A4E)
private val REPORT_REFERENCE = uuid(0x2908)
private val CCCD = uuid(0x2902)
private val DEVICE_INFO = uuid(0x180A)
private val MANUFACTURER = uuid(0x2A29)
private val PNP_ID = uuid(0x2A50)
private val BATTERY = uuid(0x180F)
private val BATTERY_LEVEL = uuid(0x2A19)

/** Report Reference type. */
private const val INPUT = 1
private const val OUTPUT = 2
private const val FEATURE = 3

/** HID 1.11, unspecified country, normally connectable. */
private val HID_INFO = byteArrayOf(0x11, 0x01, 0x00, 0x02)

/** Generation token for delayed bond completion checks. */
private val BOND_WAIT = Any()

/** Temporary service used to signal a database change. */
private val PROBE_SERVICE = UUID.fromString("5b1f0a7e-3c52-4d0b-9a44-6c1d2e8f7a10")

/** Generation token for a delayed service-change notification. */
private val ANNOUNCE = Any()

/** Wait for the host to finish subscribing before issuing an update. */
private const val ANNOUNCE_AFTER_SUBSCRIBE = 2_000L

/** Retry discovery on a silent connection if the first notification preceded encryption. */
private val SILENCE_CHECKS = longArrayOf(4_000, 10_000, 30_000)

/** USB-IF PnP identifier with pid.codes VID 0x1209 and PID 0x0001. */
private val PNP = byteArrayOf(0x02, 0x09, 0x12, 0x01, 0x00, 0x00, 0x01)

@SuppressLint("MissingPermission")
class LeLink(
    private val context: Context,
    private val adapter: BluetoothAdapter,
    private var macAddress: String?,
    private var keyboardType: String,
    private val onPaired: (address: String, name: String) -> Unit,
) : Link {
    override val transport = Transport.Le
    private val main = Handler(Looper.getMainLooper())
    private val sender = ReportSender("ble-send") { r -> notify(r) }
    override val state = sender.state

    private var server: BluetoothGattServer? = null
    private val inputs = mutableMapOf<Int, BluetoothGattCharacteristic>()
    private val values = ConcurrentHashMap<Pair<UUID, Int>, ByteArray>()
    /** Track characteristic subscriptions by device address, UUID and instance ID. */
    private val subscribed = ConcurrentHashMap<String, MutableSet<Int>>()
    private var host: BluetoothDevice? = null
    private var advertising = false
    private var pairingUntil = 0L
    /** Wait for Android to acknowledge a notification before sending another. */
    private val sent = Semaphore(1)
    private var pendingServices = ArrayDeque<BluetoothGattService>()
    /** Send reports only after all characteristic handles have been assigned. */
    private var published = false
    /** Track service-change notifications per connection. */
    private var announced = false

    private fun open() {
        val manager = context.getSystemService(BluetoothManager::class.java)
        val s = manager.openGattServer(context, callback)
        if (s == null) {
            Log.failure(Failure.BleServer)
            sender.set(LinkState.Error("Android could not open a GATT server"))
            return
        }
        server = s
        values[REPORT_MAP to 0] = REPORT_DESCRIPTOR
        values[HID_INFORMATION to 0] = HID_INFO
        values[PROTOCOL_MODE to 0] = byteArrayOf(1)
        values[HID_CONTROL_POINT to 0] = byteArrayOf(0)
        values[REPORT to (KEYBOARD_ID shl 4 or INPUT)] = idleReport(KEYBOARD_ID)!!.data
        values[REPORT to (MOUSE_ID shl 4 or INPUT)] = idleReport(MOUSE_ID)!!.data
        values[REPORT to (KEYBOARD_ID shl 4 or OUTPUT)] = byteArrayOf(0)
        setKeyboardType(keyboardType)

        val hid = BluetoothGattService(HID_SERVICE, BluetoothGattService.SERVICE_TYPE_PRIMARY)
        hid.addCharacteristic(BluetoothGattCharacteristic(HID_INFORMATION, PROPERTY_READ, PERMISSION_READ))
        hid.addCharacteristic(BluetoothGattCharacteristic(REPORT_MAP, PROPERTY_READ, PERMISSION_READ_ENCRYPTED))
        hid.addCharacteristic(
            BluetoothGattCharacteristic(HID_CONTROL_POINT, PROPERTY_WRITE_NO_RESPONSE, PERMISSION_WRITE_ENCRYPTED)
        )
        hid.addCharacteristic(
            BluetoothGattCharacteristic(
                PROTOCOL_MODE, PROPERTY_READ or PROPERTY_WRITE_NO_RESPONSE,
                PERMISSION_READ_ENCRYPTED or PERMISSION_WRITE_ENCRYPTED,
            )
        )
        for (id in listOf(KEYBOARD_ID, MOUSE_ID)) {
            val c = report(id, INPUT, PROPERTY_READ or PROPERTY_NOTIFY)
            c.addDescriptor(BluetoothGattDescriptor(CCCD, PERMISSION_READ_ENCRYPTED or PERMISSION_WRITE_ENCRYPTED))
            hid.addCharacteristic(c)
            inputs[id] = c
        }
        hid.addCharacteristic(report(KEYBOARD_ID, OUTPUT, PROPERTY_READ or PROPERTY_WRITE or PROPERTY_WRITE_NO_RESPONSE))
        hid.addCharacteristic(report(KEYBOARD_ID, FEATURE, PROPERTY_READ or PROPERTY_WRITE))

        val info = BluetoothGattService(DEVICE_INFO, BluetoothGattService.SERVICE_TYPE_PRIMARY)
        info.addCharacteristic(BluetoothGattCharacteristic(MANUFACTURER, PROPERTY_READ, PERMISSION_READ))
        info.addCharacteristic(BluetoothGattCharacteristic(PNP_ID, PROPERTY_READ, PERMISSION_READ))
        values[MANUFACTURER to 0] = "bluekvm".toByteArray()
        values[PNP_ID to 0] = PNP

        val battery = BluetoothGattService(BATTERY, BluetoothGattService.SERVICE_TYPE_PRIMARY)
        val level = BluetoothGattCharacteristic(BATTERY_LEVEL, PROPERTY_READ or PROPERTY_NOTIFY, PERMISSION_READ)
        level.addDescriptor(BluetoothGattDescriptor(CCCD, PERMISSION_READ or BluetoothGattDescriptor.PERMISSION_WRITE))
        battery.addCharacteristic(level)
        values[BATTERY_LEVEL to 0] = byteArrayOf(100)

        // Register services sequentially from onServiceAdded.
        pendingServices = ArrayDeque(listOf(info, battery, hid))
        addNextService()
    }

    private fun addNextService() {
        val next = pendingServices.removeFirstOrNull()
        if (next == null) {
            Log.i("BLE: HID service published")
            published = true
            val mac = host
            when {
                // Handle connections restored before service registration finishes.
                mac != null -> {
                    markConnected(mac)
                    announceIfSilent(mac)
                }
                macAddress == null -> sender.set(LinkState.NotPaired)
                else -> {
                    sender.set(LinkState.Lost("Waiting for the Mac", macReconnects = true))
                    advertise(true)
                }
            }
            return
        }
        if (server?.addService(next) != true) {
            Log.failure(Failure.BleService)
            sender.set(LinkState.Error("Android could not add service ${next.uuid}"))
        }
    }

    private fun report(id: Int, kind: Int, props: Int): BluetoothGattCharacteristic {
        val c = BluetoothGattCharacteristic(REPORT, props, PERMISSION_READ_ENCRYPTED or PERMISSION_WRITE_ENCRYPTED)
        val ref = BluetoothGattDescriptor(REPORT_REFERENCE, PERMISSION_READ_ENCRYPTED)
        @Suppress("DEPRECATION")
        ref.value = byteArrayOf(id.toByte(), kind.toByte())
        c.addDescriptor(ref)
        return c
    }

    /** Use Report Reference to distinguish report values. */
    private fun key(c: BluetoothGattCharacteristic): Pair<UUID, Int> {
        if (c.uuid != REPORT) return c.uuid to 0
        @Suppress("DEPRECATION")
        val ref = c.getDescriptor(REPORT_REFERENCE)?.value ?: return c.uuid to 0
        return c.uuid to (ref[0].toInt() shl 4 or ref[1].toInt())
    }

    private fun name(k: Pair<UUID, Int>): String = when (k) {
        REPORT to (KEYBOARD_ID shl 4 or INPUT) -> "keyboard report"
        REPORT to (MOUSE_ID shl 4 or INPUT) -> "mouse report"
        REPORT to (KEYBOARD_ID shl 4 or OUTPUT) -> "keyboard LEDs"
        REPORT to (KEYBOARD_ID shl 4 or FEATURE) -> "keyboard type"
        REPORT_MAP to 0 -> "HID descriptor"
        HID_INFORMATION to 0 -> "HID information"
        HID_CONTROL_POINT to 0 -> "HID control point"
        PROTOCOL_MODE to 0 -> "protocol mode"
        MANUFACTURER to 0 -> "manufacturer"
        PNP_ID to 0 -> "PnP ID"
        BATTERY_LEVEL to 0 -> "battery level"
        else -> "unknown characteristic"
    }

    private val callback = object : BluetoothGattServerCallback() {
        override fun onServiceAdded(status: Int, service: BluetoothGattService) {
            if (service.uuid == PROBE_SERVICE) {
                main.post { server?.removeService(service) }
                return
            }
            if (status != BluetoothGatt.GATT_SUCCESS) {
                Log.failure(Failure.BleService, code = status)
                sender.set(LinkState.Error("Android could not add service ${service.uuid}: $status"))
                return
            }
            main.post { addNextService() }
        }

        override fun onConnectionStateChange(device: BluetoothDevice, status: Int, newState: Int) {
            val connected = newState == BluetoothProfile.STATE_CONNECTED
            Log.i("BLE: ${if (connected) "connected" else "disconnected"} (status $status)")
            if (connected) {
                // The Mac can also expose a GATT connection over Classic without subscribing to HID input.
                if (device.address == macAddress && device.bondState == BluetoothDevice.BOND_BONDED && !pairing()) {
                    main.post { server?.readPhy(device) }
                }
                return // Wait for a new host to subscribe before marking it connected.
            }
            subscribed.remove(device.address)
            if (device.address == macAddress) {
                main.post {
                    announced = false
                    main.removeCallbacksAndMessages(ANNOUNCE)
                }
            }
            if (host?.address == device.address) {
                host = null
                sender.set(LinkState.Lost("Mac disconnected", macReconnects = true))
                // Stop advertising when the radio shuts down to avoid connections to missing services.
                main.post { if (adapter.isEnabled) advertise(true) }
            }
        }

        override fun onCharacteristicReadRequest(device: BluetoothDevice, requestId: Int, offset: Int, c: BluetoothGattCharacteristic) {
            val k = key(c)
            var value = values[k] ?: ByteArray(0)
            val trusted = !(c.uuid == REPORT && k.second and 0xF == INPUT) || device.address == macAddress || pairing()
            if (!trusted) value = ByteArray(value.size) // Return a released keyboard to other devices.
            if (offset == 0) Log.i("BLE: read ${name(k)}")
            respond(device, requestId, offset, value)
        }

        override fun onCharacteristicWriteRequest(
            device: BluetoothDevice, requestId: Int, c: BluetoothGattCharacteristic,
            preparedWrite: Boolean, responseNeeded: Boolean, offset: Int, value: ByteArray?,
        ) {
            val k = key(c)
            Log.i("BLE: write ${name(k)}")
            if (value != null && !(c.uuid == REPORT && k.second and 0xF == FEATURE)) values[k] = value
            if (responseNeeded) server?.sendResponse(device, requestId, BluetoothGatt.GATT_SUCCESS, offset, value)
        }

        @Suppress("DEPRECATION")
        override fun onDescriptorReadRequest(device: BluetoothDevice, requestId: Int, offset: Int, d: BluetoothGattDescriptor) {
            val value = when (d.uuid) {
                CCCD -> {
                    val on = subscribed[device.address]?.contains(d.characteristic.hashCode()) == true
                    if (on) byteArrayOf(1, 0) else byteArrayOf(0, 0)
                }
                else -> d.value ?: ByteArray(0)
            }
            if (offset == 0) Log.i("BLE: read descriptor of ${name(key(d.characteristic))}")
            respond(device, requestId, offset, value)
        }

        override fun onDescriptorWriteRequest(
            device: BluetoothDevice, requestId: Int, d: BluetoothGattDescriptor,
            preparedWrite: Boolean, responseNeeded: Boolean, offset: Int, value: ByteArray?,
        ) {
            if (d.uuid == CCCD) {
                val on = value != null && value.isNotEmpty() && value[0].toInt() and 1 != 0
                val set = subscribed.getOrPut(device.address) { mutableSetOf() }
                val c = d.characteristic
                if (on) set.add(c.hashCode()) else set.remove(c.hashCode())
                Log.i("BLE: ${if (on) "subscribed to" else "unsubscribed from"} ${name(key(c))}")
                if (on && c.uuid == REPORT) main.post { subscribedToReports(device) }
            }
            if (responseNeeded) server?.sendResponse(device, requestId, BluetoothGatt.GATT_SUCCESS, offset, value)
        }

        override fun onNotificationSent(device: BluetoothDevice, status: Int) {
            if (status != BluetoothGatt.GATT_SUCCESS) Log.failure(Failure.BleNotification, code = status)
            sent.release()
        }

        override fun onMtuChanged(device: BluetoothDevice, mtu: Int) {
            Log.i("BLE: MTU $mtu")
        }

        override fun onPhyRead(device: BluetoothDevice, txPhy: Int, rxPhy: Int, status: Int) {
            val le = status == BluetoothGatt.GATT_SUCCESS
            Log.i("BLE: ${if (le) "LE link, PHY $txPhy" else "non-LE link (status $status)"}")
            if (!le) return
            // Remember subscriptions for bonded hosts as required by HOGP.
            subscribed[device.address] = inputs.values.map { it.hashCode() }.toMutableSet()
            main.post {
                markConnected(device)
                if (published) announceIfSilent(device)
            }
        }
    }

    private fun respond(device: BluetoothDevice, requestId: Int, offset: Int, value: ByteArray) {
        val part = if (offset >= value.size) ByteArray(0) else value.copyOfRange(offset, value.size)
        server?.sendResponse(device, requestId, BluetoothGatt.GATT_SUCCESS, offset, part)
    }

    private fun pairing() = pairingUntil > SystemClock.elapsedRealtime()

    /** Accept subscriptions from the configured Mac or a host currently pairing. */
    private fun subscribedToReports(device: BluetoothDevice) {
        if (device.bondState == BluetoothDevice.BOND_BONDING) {
            // A subscription can precede passkey confirmation. Retain it while waiting for the bond.
            main.removeCallbacksAndMessages(BOND_WAIT)
            main.postDelayed({ subscribedToReports(device) }, BOND_WAIT, 300)
            return
        }
        if (device.bondState != BluetoothDevice.BOND_BONDED) return
        if (macAddress == null || pairing()) {
            macAddress = device.address
            pairingUntil = 0
            onPaired(device.address, runCatching { device.name }.getOrNull() ?: device.address)
        }
        if (device.address != macAddress) return
        markConnected(device)
        announceAfterSubscribe(device)
    }

    /** If service handles are pending, finish connecting after registration. */
    private fun markConnected(device: BluetoothDevice) {
        host = device
        advertise(false)
        if (published && !state.value.connected) {
            sender.set(LinkState.Connected(runCatching { device.name }.getOrNull() ?: "Mac", SystemClock.elapsedRealtime()))
        }
    }

    /** Defer the discovery update until the Mac's HID client finishes subscribing. */
    private fun announceAfterSubscribe(device: BluetoothDevice) {
        main.removeCallbacksAndMessages(ANNOUNCE)
        if (announced) return
        main.postDelayed({ announce(device, "Mac subscribed") }, ANNOUNCE, ANNOUNCE_AFTER_SUBSCRIBE)
    }

    /** Trigger rediscovery if a connected Mac stays silent. */
    private fun announceIfSilent(device: BluetoothDevice, check: Int = 0) {
        main.removeCallbacksAndMessages(ANNOUNCE)
        val at = SILENCE_CHECKS.getOrNull(check) ?: return
        val before = SILENCE_CHECKS.getOrNull(check - 1) ?: 0
        main.postDelayed({
            announce(device, "no response from Mac for ${at / 1000} s after connection")
            announceIfSilent(device, check + 1)
        }, ANNOUNCE, at - before)
    }

    private fun announce(device: BluetoothDevice, why: String) {
        if (host?.address != device.address) return
        Log.i("BLE: $why. Sending service change notification")
        announced = true
        databaseChanged()
    }

    private val adCallback = object : AdvertiseCallback() {
        override fun onStartSuccess(settingsInEffect: AdvertiseSettings) {
            Log.i("BLE: advertising")
        }

        override fun onStartFailure(errorCode: Int) {
            advertising = false
            Log.failure(Failure.BleAdvertising, code = errorCode)
            if (errorCode != ADVERTISE_FAILED_ALREADY_STARTED) sender.set(LinkState.Error("Bluetooth LE advertising failed (code $errorCode)"))
        }
    }

    private fun advertise(on: Boolean) {
        val advertiser = adapter.bluetoothLeAdvertiser ?: return
        if (on == advertising) return
        advertising = on
        if (!on) {
            advertiser.stopAdvertising(adCallback)
            return
        }
        val settings = AdvertiseSettings.Builder()
            .setAdvertiseMode(AdvertiseSettings.ADVERTISE_MODE_LOW_LATENCY)
            .setTxPowerLevel(AdvertiseSettings.ADVERTISE_TX_POWER_HIGH)
            .setConnectable(true)
            .setTimeout(0)
            .build()
        val data = AdvertiseData.Builder().addServiceUuid(ParcelUuid(HID_SERVICE)).build()
        val response = AdvertiseData.Builder().setIncludeDeviceName(true).build()
        advertiser.startAdvertising(settings, data, response, adCallback)
    }

    private fun notify(report: Report): Boolean {
        val s = server ?: return false
        val d = host ?: return false
        val c = inputs[report.id] ?: return false
        if (!sent.tryAcquire(50, TimeUnit.MILLISECONDS)) sent.drainPermits() // Bound the wait for a missing notification callback.
        values[REPORT to (report.id shl 4 or INPUT)] = report.data
        val ok = if (Build.VERSION.SDK_INT >= 33) {
            s.notifyCharacteristicChanged(d, c, false, report.data) == BluetoothStatusCodes.SUCCESS
        } else {
            @Suppress("DEPRECATION")
            c.value = report.data
            @Suppress("DEPRECATION")
            s.notifyCharacteristicChanged(d, c, false)
        }
        if (!ok) sent.release()
        return ok
    }

    override fun send(report: Report) = sender.send(report)

    /** Add and remove a temporary empty service so Android emits a Service Changed notification. */
    fun databaseChanged() {
        server?.addService(BluetoothGattService(PROBE_SERVICE, BluetoothGattService.SERVICE_TYPE_PRIMARY))
    }

    override fun reconnect() {
        // The Mac initiates connections when it sees the advertisement.
        if (macAddress != null && !state.value.connected) advertise(true)
    }

    override fun startPairing() {
        pairingUntil = SystemClock.elapsedRealtime() + 120_000
        host = null
        announced = false
        main.removeCallbacksAndMessages(ANNOUNCE)
        sender.set(LinkState.Pairing(120))
        advertise(true)
        tick()
    }

    private fun tick() {
        if (state.value !is LinkState.Pairing) return
        val left = ((pairingUntil - SystemClock.elapsedRealtime()) / 1000).toInt()
        if (left <= 0) {
            pairingUntil = 0
            if (macAddress == null) {
                advertise(false)
                sender.set(LinkState.NotPaired)
            } else sender.set(LinkState.Lost("Pairing failed", macReconnects = true))
            return
        }
        sender.set(LinkState.Pairing(left))
        main.postDelayed({ tick() }, 1000)
    }

    override fun setKeyboardType(type: String) {
        keyboardType = type
        val layout = featureReport(KEYBOARD_ID, type) ?: return
        values[REPORT to (KEYBOARD_ID shl 4 or FEATURE)] = layout.copyOfRange(1, layout.size)
    }

    override fun close() {
        main.removeCallbacksAndMessages(null)
        // Release all input before tearing down the live connection.
        if (host != null) notify(KeyboardState().report())
        sender.close()
        advertise(false)
        server?.close()
        server = null
    }

    // Initialize last so both GATT and advertising callbacks exist.
    init {
        val advertiser = adapter.bluetoothLeAdvertiser
        if (advertiser == null || !adapter.isMultipleAdvertisementSupported) {
            sender.set(LinkState.Unsupported("BLE peripheral support. Bluetooth LE keyboard mode is unavailable."))
        } else {
            open()
        }
    }
}
