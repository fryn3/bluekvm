// BLE keyboard and mouse over GATT, matching the Windows HID profile.
//
// Keep the GATT services registered for the app lifetime and support Mac rediscovery after restarts.
package io.github.bluekvm.link

import android.Manifest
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
import android.content.pm.PackageManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.ParcelUuid
import android.os.SystemClock
import io.github.bluekvm.Failure
import io.github.bluekvm.Log
import io.github.bluekvm.hid.KEYBOARD_ID
import io.github.bluekvm.hid.MOUSE_ID
import io.github.bluekvm.hid.REPORT_DESCRIPTOR
import io.github.bluekvm.hid.Report
import io.github.bluekvm.hid.featureReport
import io.github.bluekvm.hid.idleReport
import java.util.UUID
import kotlinx.coroutines.flow.StateFlow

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

/** Adding and removing this service asks Android to send Service Changed. */
private val PROBE_SERVICE = UUID.fromString("5b1f0a7e-3c52-4d0b-9a44-6c1d2e8f7a10")

/** USB-IF PnP identifier with pid.codes VID 0x1209 and PID 0x0001. */
private val PNP = byteArrayOf(0x02, 0x09, 0x12, 0x01, 0x00, 0x00, 0x01)

@SuppressLint("MissingPermission")
class LeLink(
    private val context: Context,
    private val adapter: BluetoothAdapter,
    macAddress: String?,
    subscriptions: Int,
    private var keyboardType: String,
    private val onPaired: (address: String, name: String, subscriptions: Int) -> Unit,
) : Link {
    override val transport = Transport.Le
    private val main = Handler(Looper.getMainLooper())
    private val manager = context.getSystemService(BluetoothManager::class.java)
    private var server: BluetoothGattServer? = null
    private var advertising: AdvertiseCallback? = null
    private var closed = false
    private val devices = mutableMapOf<String, BluetoothDevice>()
    private val inputs = mutableMapOf<Int, BluetoothGattCharacteristic>()
    private val values = mutableMapOf<Pair<UUID, Int>, ByteArray>()
    private val lastInput = mutableMapOf<Int, Pair<Any, ByteArray>>()
    private val batterySubscribers = mutableSetOf<String>()
    private var pendingServices = ArrayDeque<BluetoothGattService>()
    private var adding: BluetoothGattService? = null
    private var probeResult: ((Boolean) -> Unit)? = null
    private var published = false

    private fun device(address: String) = devices[address] ?: adapter.getRemoteDevice(address)

    private val hid = LeHid(macAddress, subscriptions, object : LeHid.Port {
        override fun now() = SystemClock.elapsedRealtime()
        override fun after(token: Any, ms: Long, task: () -> Unit) {
            main.postDelayed({ guarded(task) }, token, ms)
        }
        override fun cancel(token: Any) = main.removeCallbacksAndMessages(token)
        override fun bond(address: String): Int {
            val bond = device(address).bondState
            // Some stacks return BOND_NONE while the radio is shutting down or permission is missing.
            if (bond == BluetoothDevice.BOND_NONE) {
                if (!permitted()) throw SecurityException()
                check(adapter.isEnabled)
            }
            return bond
        }
        override fun connected(address: String) =
            manager.getConnectionState(device(address), BluetoothProfile.GATT_SERVER) == BluetoothProfile.STATE_CONNECTED

        // Earlier Android releases have no public encryption query. Input attributes require encryption.
        override fun encrypted(address: String) = Build.VERSION.SDK_INT < 36 ||
            Build.VERSION.SDK_INT_FULL < Build.VERSION_CODES_FULL.BAKLAVA_1 ||
            device(address).getEncryptionStatus(BluetoothDevice.TRANSPORT_LE) != null

        override fun name(address: String) = device(address).name ?: "Mac"
        override fun save(address: String, subscriptions: Int) = onPaired(address, name(address), subscriptions)
        override fun advertise(on: Boolean) = this@LeLink.advertise(on)
        override fun readPhy(address: String) = checkTransport(address)
        override fun databaseChanged(done: (Boolean) -> Unit) = changeDatabase(done)
        override fun notify(address: String, report: Report) = devices[address]?.let { sendNow(it, report) } ?: false
    })
    override val state: StateFlow<LinkState> = hid.state

    /** A GATT connection alone can be BR/EDR. Prefer a direct LE query on API 36.1 and later. */
    private fun checkTransport(address: String) {
        if (Build.VERSION.SDK_INT >= 36 && Build.VERSION.SDK_INT_FULL >= Build.VERSION_CODES_FULL.BAKLAVA_1) {
            val le = device(address).isConnected(BluetoothDevice.TRANSPORT_LE)
            post { hid.phyRead(address, le) }
            return
        }
        try {
            server?.readPhy(device(address))
            return
        } catch (_: UnsupportedOperationException) {
            Log.w("BLE: PHY reporting unavailable")
        } catch (e: SecurityException) {
            if (!permitted()) throw e
            Log.w("BLE: PHY reporting denied")
        }
        post { hid.phyRead(address, false) }
    }

    private fun permitted() = Build.VERSION.SDK_INT < 31 ||
        (context.checkSelfPermission(Manifest.permission.BLUETOOTH_CONNECT) == PackageManager.PERMISSION_GRANTED &&
            context.checkSelfPermission(Manifest.permission.BLUETOOTH_ADVERTISE) == PackageManager.PERMISSION_GRANTED)

    /** Binder callbacks and input producers share one serialized queue with lifecycle changes. */
    private fun post(task: () -> Unit) {
        main.post { guarded(task) }
    }

    private fun guarded(task: () -> Unit) {
        if (closed) return
        try {
            task()
        } catch (_: SecurityException) {
            fail(if (permitted()) LinkState.LeUnavailable else LinkState.NoPermission)
        } catch (_: IllegalStateException) {
            fail(if (adapter.isEnabled) LinkState.LeUnavailable else LinkState.BluetoothOff)
        } catch (_: IllegalArgumentException) {
            fail()
        } catch (_: UnsupportedOperationException) {
            fail()
        }
    }

    private fun fail(error: LinkState = LinkState.LeUnavailable, failure: Failure? = null, code: Int? = null) {
        if (failure != null) Log.failure(failure, code)
        close()
        hid.state.value = error
    }

    private fun open() {
        if (!permitted()) return fail(LinkState.NoPermission)
        if (adapter.bluetoothLeAdvertiser == null || !adapter.isMultipleAdvertisementSupported) return fail()
        server = manager.openGattServer(context, callback) ?: return fail(failure = Failure.BleServer)
        values[REPORT_MAP to 0] = REPORT_DESCRIPTOR
        values[HID_INFORMATION to 0] = HID_INFO
        values[PROTOCOL_MODE to 0] = byteArrayOf(1)
        values[HID_CONTROL_POINT to 0] = byteArrayOf(0)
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
            published = true
            Log.i("BLE: HID service published")
            hid.published()
        } else if (!add(next)) fail(failure = Failure.BleService)
    }

    /** Android has a single pending service slot. Never overlap a probe with publication. */
    private fun add(service: BluetoothGattService): Boolean {
        if (adding != null || server?.addService(service) != true) return false
        adding = service
        main.postDelayed({
            if (!closed && adding === service) {
                // Keep Android's pending slot reserved until its callback. A probe is optional.
                if (service.uuid == PROBE_SERVICE) completeProbe(false) else fail(failure = Failure.BleService)
            }
        }, service, 8000)
        return true
    }

    private fun report(id: Int, kind: Int, props: Int): BluetoothGattCharacteristic {
        val permissions = if (kind == INPUT) PERMISSION_READ_ENCRYPTED else PERMISSION_READ_ENCRYPTED or PERMISSION_WRITE_ENCRYPTED
        val c = BluetoothGattCharacteristic(REPORT, props, permissions)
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
        if (ref.size != 2) return c.uuid to 0
        return c.uuid to (ref[0].toInt() shl 4 or ref[1].toInt())
    }

    private fun inputId(c: BluetoothGattCharacteristic): Int? {
        val (uuid, ref) = key(c)
        if (uuid != REPORT || ref and 0xF != INPUT) return null
        return (ref shr 4).takeIf { it in inputs }
    }

    private val callback = object : BluetoothGattServerCallback() {
        override fun onServiceAdded(status: Int, service: BluetoothGattService) = post {
            val expected = adding ?: return@post
            if (service.uuid != expected.uuid) return@post
            main.removeCallbacksAndMessages(expected)
            adding = null
            if (service.uuid == PROBE_SERVICE) {
                completeProbe(status == BluetoothGatt.GATT_SUCCESS && server?.removeService(service) == true)
            } else if (status == BluetoothGatt.GATT_SUCCESS) addNextService()
            else fail(failure = Failure.BleService, code = status)
        }

        override fun onConnectionStateChange(device: BluetoothDevice, status: Int, newState: Int) = post {
            if (newState == BluetoothProfile.STATE_CONNECTED && status == BluetoothGatt.GATT_SUCCESS) {
                devices[device.address] = device
                hid.connected(device.address)
            } else if (newState != BluetoothProfile.STATE_CONNECTING || status != BluetoothGatt.GATT_SUCCESS) {
                devices.remove(device.address)
                batterySubscribers.remove(device.address)
                hid.disconnected(device.address)
            }
        }

        override fun onPhyRead(device: BluetoothDevice, txPhy: Int, rxPhy: Int, status: Int) = post {
            hid.phyRead(device.address, validLePhy(txPhy, rxPhy, status))
        }

        override fun onCharacteristicReadRequest(
            device: BluetoothDevice, requestId: Int, offset: Int, c: BluetoothGattCharacteristic,
        ) = post {
            if (c.uuid == REPORT_MAP && offset == 0) {
                if (hid.duplicateMap(device.address)) {
                    server?.sendResponse(device, requestId, BluetoothGatt.GATT_REQUEST_NOT_SUPPORTED, offset, null)
                } else if (server?.sendResponse(device, requestId, BluetoothGatt.GATT_SUCCESS, offset, REPORT_DESCRIPTOR) == true) {
                    hid.mapSent(device.address)
                }
                return@post
            }
            val id = inputId(c)
            val value = if (id == null) values[key(c)] ?: ByteArray(0) else {
                val last = lastInput[id]
                if (last != null && last.first === hid.inputToken && hid.subscribed(device.address, id)) last.second
                else idleReport(id)!!.data
            }
            respond(device, requestId, offset, value)
        }

        override fun onCharacteristicWriteRequest(
            device: BluetoothDevice, requestId: Int, c: BluetoothGattCharacteristic,
            preparedWrite: Boolean, responseNeeded: Boolean, offset: Int, value: ByteArray?,
        ) = post {
            val k = key(c)
            val status = when {
                preparedWrite -> BluetoothGatt.GATT_REQUEST_NOT_SUPPORTED
                offset != 0 -> BluetoothGatt.GATT_INVALID_OFFSET
                value == null || value.size != 1 -> BluetoothGatt.GATT_INVALID_ATTRIBUTE_LENGTH
                !hid.accepts(device.address) || inputId(c) != null -> BluetoothGatt.GATT_WRITE_NOT_PERMITTED
                else -> BluetoothGatt.GATT_SUCCESS
            }
            if (status == BluetoothGatt.GATT_SUCCESS && value != null && !(c.uuid == REPORT && k.second and 0xF == FEATURE)) {
                values[k] = value
            }
            if (responseNeeded) server?.sendResponse(device, requestId, status, offset, null)
        }

        @Suppress("DEPRECATION")
        override fun onDescriptorReadRequest(
            device: BluetoothDevice, requestId: Int, offset: Int, d: BluetoothGattDescriptor,
        ) = post {
            val value = if (d.uuid != CCCD) d.value ?: ByteArray(0) else {
                val id = inputId(d.characteristic)
                val on = when {
                    id != null -> hid.subscribed(device.address, id)
                    d.characteristic.uuid == BATTERY_LEVEL -> device.address in batterySubscribers
                    else -> false
                }
                if (on) byteArrayOf(1, 0) else byteArrayOf(0, 0)
            }
            respond(device, requestId, offset, value)
        }

        override fun onDescriptorWriteRequest(
            device: BluetoothDevice, requestId: Int, d: BluetoothGattDescriptor,
            preparedWrite: Boolean, responseNeeded: Boolean, offset: Int, value: ByteArray?,
        ) = post {
            val address = device.address
            val id = inputId(d.characteristic)
            val status = when {
                d.uuid != CCCD -> BluetoothGatt.GATT_WRITE_NOT_PERMITTED
                id != null && !hid.accepts(address) -> BluetoothGatt.GATT_WRITE_NOT_PERMITTED
                id != null && device.bondState == BluetoothDevice.BOND_NONE -> BluetoothGatt.GATT_INSUFFICIENT_AUTHENTICATION
                id == null && d.characteristic.uuid != BATTERY_LEVEL -> BluetoothGatt.GATT_WRITE_NOT_PERMITTED
                else -> cccdStatus(preparedWrite, offset, value)
            }
            val accepted = !responseNeeded || server?.sendResponse(device, requestId, status, offset, null) == true
            if (status != BluetoothGatt.GATT_SUCCESS) return@post
            val on = value!![0].toInt() == 1
            if (on && !accepted) return@post // Honor a disable even if the response could not be sent.
            if (id != null) hid.subscribe(address, id, on)
            else if (on) batterySubscribers.add(address) else batterySubscribers.remove(address)
        }

        override fun onExecuteWrite(device: BluetoothDevice, requestId: Int, execute: Boolean) = post {
            val status = if (execute) BluetoothGatt.GATT_REQUEST_NOT_SUPPORTED else BluetoothGatt.GATT_SUCCESS
            server?.sendResponse(device, requestId, status, 0, null)
        }

        override fun onNotificationSent(device: BluetoothDevice, status: Int) = post {
            if (status != BluetoothGatt.GATT_SUCCESS) Log.failure(Failure.BleNotification, code = status)
            hid.sent(device.address, status == BluetoothGatt.GATT_SUCCESS)
        }
    }

    private fun respond(device: BluetoothDevice, requestId: Int, offset: Int, value: ByteArray) {
        if (offset !in 0..value.size) {
            server?.sendResponse(device, requestId, BluetoothGatt.GATT_INVALID_OFFSET, offset, null)
        } else {
            server?.sendResponse(device, requestId, BluetoothGatt.GATT_SUCCESS, offset, value.copyOfRange(offset, value.size))
        }
    }

    private fun advertise(on: Boolean) {
        if (on == (advertising != null)) return
        if (!on) {
            val callback = advertising ?: return
            advertising = null
            adapter.bluetoothLeAdvertiser?.stopAdvertising(callback)
            return
        }
        if (!adapter.isEnabled) return fail(LinkState.BluetoothOff)
        val advertiser = adapter.bluetoothLeAdvertiser ?: return fail()
        val callback = object : AdvertiseCallback() {
            override fun onStartFailure(errorCode: Int) = post {
                if (advertising !== this || errorCode == ADVERTISE_FAILED_ALREADY_STARTED) return@post
                advertising = null
                fail(failure = Failure.BleAdvertising, code = errorCode)
            }
        }
        advertising = callback
        val settings = AdvertiseSettings.Builder()
            .setAdvertiseMode(AdvertiseSettings.ADVERTISE_MODE_LOW_LATENCY)
            .setTxPowerLevel(AdvertiseSettings.ADVERTISE_TX_POWER_HIGH)
            .setConnectable(true)
            .setTimeout(0)
            .build()
        val data = AdvertiseData.Builder().addServiceUuid(ParcelUuid(HID_SERVICE)).build()
        val response = AdvertiseData.Builder().setIncludeDeviceName(true).build()
        advertiser.startAdvertising(settings, data, response, callback)
    }

    private fun sendNow(device: BluetoothDevice, report: Report): Boolean {
        val s = server ?: return false
        val c = inputs[report.id] ?: return false
        val data = report.data
        val sent = if (Build.VERSION.SDK_INT >= 33) {
            val result = s.notifyCharacteristicChanged(device, c, false, data)
            if (result != BluetoothStatusCodes.SUCCESS) Log.failure(Failure.BleNotification, code = result)
            if (result == BluetoothStatusCodes.ERROR_MISSING_BLUETOOTH_CONNECT_PERMISSION) throw SecurityException()
            result == BluetoothStatusCodes.SUCCESS
        } else {
            @Suppress("DEPRECATION")
            c.value = data
            @Suppress("DEPRECATION")
            s.notifyCharacteristicChanged(device, c, false).also { if (!it) Log.failure(Failure.BleNotification) }
        }
        if (sent) hid.inputToken?.let { lastInput[report.id] = it to data }
        return sent
    }

    override fun send(report: Report, session: LinkState) {
        val token = hid.inputToken ?: return
        if (state.value.inputSession !== session) return
        if (Looper.myLooper() == main.looper) guarded { hid.send(token, report) }
        else post { hid.send(token, report) }
    }

    private fun changeDatabase(done: (Boolean) -> Unit) {
        if (!published || adding != null) return done(false)
        if (add(BluetoothGattService(PROBE_SERVICE, BluetoothGattService.SERVICE_TYPE_PRIMARY))) probeResult = done
        else done(false)
    }

    private fun completeProbe(changed: Boolean) {
        val done = probeResult
        probeResult = null
        done?.invoke(changed)
    }

    fun databaseChanged() = guarded { changeDatabase {} }
    fun confirmInput(restored: LinkState.LeRestored) = guarded { hid.confirmInput(restored) }
    override fun reconnect() = guarded { hid.reconnect() }
    override fun startPairing() = post { hid.pairing() }

    override fun setKeyboardType(type: String) {
        keyboardType = type
        val layout = featureReport(KEYBOARD_ID, type) ?: return
        values[REPORT to (KEYBOARD_ID shl 4 or FEATURE)] = layout.copyOfRange(1, layout.size)
    }

    override fun close() {
        if (closed) return
        closed = true
        hid.close()
        main.removeCallbacksAndMessages(null)
        runCatching { advertise(false) }
        runCatching { server?.close() }
        server = null
        devices.clear()
        lastInput.clear()
    }

    // Initialize last so the GATT callback exists.
    init {
        guarded { open() }
    }
}
