// Keep the Mac link, capture and input state across activity recreation.
package io.github.bluekvm

import android.annotation.SuppressLint
import android.app.Application
import android.bluetooth.BluetoothAdapter
import android.bluetooth.BluetoothManager
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.os.Build
import android.os.PowerManager
import io.github.bluekvm.audio.MacSound
import io.github.bluekvm.hid.MacKey
import io.github.bluekvm.hid.Report
import io.github.bluekvm.input.InputController
import io.github.bluekvm.link.ClassicLink
import io.github.bluekvm.link.LeLink
import io.github.bluekvm.link.Link
import io.github.bluekvm.link.LinkState
import io.github.bluekvm.link.Transport
import io.github.bluekvm.link.acceptsInput
import io.github.bluekvm.link.inputSession
import io.github.bluekvm.typer.ABC
import io.github.bluekvm.typer.layout
import io.github.bluekvm.video.Capture
import kotlinx.coroutines.CoroutineScope
import kotlinx.coroutines.Dispatchers
import kotlinx.coroutines.Job
import kotlinx.coroutines.SupervisorJob
import kotlinx.coroutines.delay
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.launch

class App : Application() {
    lateinit var kvm: Kvm
        private set

    override fun onCreate() {
        super.onCreate()
        kvm = Kvm(this)
    }
}

val Context.kvm: Kvm get() = (applicationContext as App).kvm

/** Bind the queue to one connection and one test hook. A dry run also works without Bluetooth. */
internal fun InputController.bind(link: Link?, state: LinkState, hook: ((Report) -> Boolean)?) {
    if (link != null && state.acceptsInput) {
        val session = state.inputSession
        setOutput(
            { r -> if (hook?.invoke(r) != false) link.send(r, session) },
            { link.state.value.inputSession === session },
        )
    } else {
        setOutput(if (hook == null) null else { r -> hook(r) })
    }
}

class Kvm(private val context: Context) {
    val settings = Settings(context)
    val capture = Capture(context)
    val sound = MacSound(context)
    private val scope = CoroutineScope(SupervisorJob() + Dispatchers.Main)
    private var link: Link? = null
    private var watching: Job? = null
    private val _linkState = MutableStateFlow<LinkState>(LinkState.Connecting)
    val linkState: StateFlow<LinkState> = _linkState
    private val _transport = MutableStateFlow<Transport?>(null)
    val transport: StateFlow<Transport?> = _transport
    private var started = false
    private var receiverOn = false
    private var stayAwake: Job? = null
    /** Keep the CPU available for scheduled idle input even when this device's screen turns off. */
    private val wakeLock = context.getSystemService(PowerManager::class.java)
        .newWakeLock(PowerManager.PARTIAL_WAKE_LOCK, "bluekvm:stay_awake")
        .apply { setReferenceCounted(false) }

    /** Test builds may inspect and optionally suppress outgoing reports. */
    @Volatile var reportHook: ((Report) -> Boolean)? = null
        set(value) {
            if (field === value) return
            field = value
            input.bind(link, _linkState.value, value)
        }

    val input = InputController(
        sendReport = null,
        layouts = {
            val o = settings.options.value
            val first = layout(o.macLayouts.first) ?: ABC
            val second = o.macLayouts.second?.let { layout(it) }
            if (o.macLayoutNow == 1 && second != null) second to first else first to second
        },
        onLayoutSwitched = {
            settings.update { if (it.macLayouts.second != null) it.copy(macLayoutNow = 1 - it.macLayoutNow) else it }
        },
        keyboardType = { settings.options.value.keyboardType },
    )

    private val adapter: BluetoothAdapter? = context.getSystemService(BluetoothManager::class.java)?.adapter

    private val btReceiver = object : BroadcastReceiver() {
        override fun onReceive(c: Context, intent: Intent) {
            when (intent.getIntExtra(BluetoothAdapter.EXTRA_STATE, -1)) {
                BluetoothAdapter.STATE_ON -> {
                    Log.i("Bluetooth on")
                    restartLink()
                }
                BluetoothAdapter.STATE_OFF -> {
                    closeLink()
                    _linkState.value = LinkState.BluetoothOff
                }
            }
        }
    }

    /** Start the link and capture after permission checks. Repeated calls refresh audio readiness. */
    fun start() {
        startSound()
        if (started) {
            if (_linkState.value == LinkState.NoPermission) restartLink()
            return
        }
        started = true
        if (!receiverOn) {
            val f = IntentFilter(BluetoothAdapter.ACTION_STATE_CHANGED)
            if (Build.VERSION.SDK_INT >= 33) context.registerReceiver(btReceiver, f, Context.RECEIVER_NOT_EXPORTED)
            else context.registerReceiver(btReceiver, f)
            receiverOn = true
        }
        val o = settings.options.value
        capture.setQuality(o.videoWidth, o.videoHeight, o.videoFps)
        capture.start()
        restartLink()
        stayAwake = scope.launch { keepMacAwake() }
    }

    fun startSound() = sound.start(settings.options.value.sound)

    fun setSound(on: Boolean) {
        settings.update { it.copy(sound = on) }
        sound.set(on)
    }

    /** Check every five seconds while the card and Mac are connected and idle prevention is enabled. */
    private suspend fun keepMacAwake() {
        while (true) {
            val on = settings.options.value.stayAwake && _linkState.value is LinkState.Connected &&
                capture.state.value !is io.github.bluekvm.video.VideoState.NoCard
            holdWakeLock(on)
            if (on) input.keepAwake()
            delay(5000)
        }
    }

    @SuppressLint("WakelockTimeout") // Hold the wake lock only while required.
    private fun holdWakeLock(on: Boolean) {
        if (on && !wakeLock.isHeld) wakeLock.acquire() else if (!on && wakeLock.isHeld) wakeLock.release()
    }

    fun restartLink() {
        closeLink()
        val a = adapter
        when {
            a == null -> _linkState.value = LinkState.NoAdapter
            !a.isEnabled -> _linkState.value = LinkState.BluetoothOff
            else -> openLink(settings.options.value.transport ?: Transport.Classic, auto = settings.options.value.transport == null)
        }
    }

    @SuppressLint("MissingPermission")
    private fun openLink(t: Transport, auto: Boolean) {
        val a = adapter ?: return
        val o = settings.options.value
        val l: Link = when (t) {
            Transport.Classic -> ClassicLink(context, a, o.classicMac, o.keyboardType) { address, name ->
                settings.update { it.copy(classicMac = address, macName = name) }
            }
            Transport.Le -> LeLink(context, a, o.leMac, o.leSubscriptions, o.keyboardType) { address, name, subscriptions ->
                settings.update { it.copy(leMac = address, macName = name, leSubscriptions = subscriptions) }
            }
        }
        link = l
        if (t == Transport.Le) _linkState.value = l.state.value
        _transport.value = t
        Log.i("Mac connection: ${t.title}${if (auto) " (automatic)" else ""}")
        watching = scope.launch {
            l.state.collect { s ->
                if (link !== l || l.state.value !== s) return@collect
                if (auto && t == Transport.Classic && s is LinkState.Unsupported) {
                    // Use BLE when the manufacturer disables the Classic HID device profile.
                    Log.i("Classic HID unavailable. Switching to Bluetooth LE.")
                    closeLink()
                    openLink(Transport.Le, auto = true)
                    return@collect
                }
                val previous = _linkState.value
                if ((previous.acceptsInput || s.acceptsInput) && previous.inputSession !== s.inputSession) {
                    input.bind(l, s, reportHook)
                }
                _linkState.value = s
            }
        }
    }

    private fun closeLink() {
        watching?.cancel()
        watching = null
        input.bind(null, LinkState.Connecting, reportHook)
        _linkState.value = LinkState.Connecting
        val previous = link
        link = null
        previous?.close()
    }

    /** Wait for Nearby devices permission. */
    fun noPermission() {
        closeLink()
        _linkState.value = LinkState.NoPermission
    }

    fun reconnect() {
        link?.reconnect()
    }

    fun confirmLeInput(restored: LinkState.LeRestored) {
        (link as? LeLink)?.confirmInput(restored)
    }

    /** Switch the Mac input source with Control + Space and update the floating keyboard. */
    fun switchMacLayout() {
        input.chord(MacKey.InputSource)
    }

    fun pair() {
        input.releaseAll()
        link?.startPairing()
    }

    /** Test hook for GATT database changes. */
    fun leDatabaseChanged() {
        (link as? LeLink)?.databaseChanged()
    }

    /** Test hook for removing a stale local bond. */
    @SuppressLint("MissingPermission")
    fun forgetMacHere() {
        val o = settings.options.value
        val address = o.leMac ?: o.classicMac ?: return
        runCatching {
            val device = adapter?.getRemoteDevice(address) ?: return
            device.javaClass.getMethod("removeBond").invoke(device) == true
        }.onSuccess { Log.i("test: forget Mac accepted: $it") }
            .onFailure { Log.w("test: forget Mac failed (${it.diagnosticType()})") }
    }

    fun setTransport(t: Transport?) {
        settings.update { it.copy(transport = t) }
        if (started) restartLink()
    }

    fun setQuality(width: Int, height: Int, fps: Int) {
        settings.update { it.copy(videoWidth = width, videoHeight = height, videoFps = fps) }
        capture.setQuality(width, height, fps)
    }

    fun setKeyboardType(type: String) {
        settings.update { it.copy(keyboardType = type) }
        link?.setKeyboardType(type)
    }

    /** Release resources on explicit quit from the notification or application. */
    fun stop() {
        sound.stop()
        reportHook = null
        if (!started) return
        started = false
        stayAwake?.cancel()
        holdWakeLock(false)
        closeLink()
        capture.stop()
        if (receiverOn) {
            runCatching { context.unregisterReceiver(btReceiver) }
            receiverOn = false
        }
    }
}
