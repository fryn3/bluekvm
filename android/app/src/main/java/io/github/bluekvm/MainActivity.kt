package io.github.bluekvm

import android.Manifest
import android.annotation.SuppressLint
import android.bluetooth.BluetoothAdapter
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.PackageManager
import android.hardware.usb.UsbManager
import android.media.AudioManager
import android.net.Uri
import android.os.Build
import android.os.Bundle
import android.view.InputDevice
import android.view.KeyEvent
import android.widget.Toast
import androidx.activity.ComponentActivity
import androidx.activity.OnBackPressedCallback
import androidx.activity.compose.setContent
import androidx.activity.enableEdgeToEdge
import androidx.activity.result.contract.ActivityResultContracts
import androidx.core.content.ContextCompat
import androidx.core.view.WindowCompat
import androidx.core.view.WindowInsetsCompat
import androidx.core.view.WindowInsetsControllerCompat
import io.github.bluekvm.input.Keymap
import io.github.bluekvm.ui.Main
import io.github.bluekvm.ui.VideoSurface

class MainActivity : ComponentActivity() {
    private lateinit var video: VideoSurface
    private var lastBack = 0L

    /** Required permissions exclude audio. Video and input can work without it. */
    private val permissions: Array<String>
        get() = buildList {
            if (Build.VERSION.SDK_INT >= 31) {
                add(Manifest.permission.BLUETOOTH_CONNECT)
                add(Manifest.permission.BLUETOOTH_ADVERTISE)
            }
            add(Manifest.permission.CAMERA)
            if (Build.VERSION.SDK_INT >= 33) add(Manifest.permission.POST_NOTIFICATIONS)
        }.toTypedArray()

    private val ask = registerForActivityResult(ActivityResultContracts.RequestMultiplePermissions()) { granted ->
        Log.i("permissions: ${granted.values.count { it }} of ${granted.size} granted")
        startKvm()
    }

    private val askSound = registerForActivityResult(ActivityResultContracts.RequestPermission()) { granted ->
        Log.i("Microphone permission: $granted")
        if (granted) {
            startKvm()
        } else if (!shouldShowRequestPermissionRationale(Manifest.permission.RECORD_AUDIO)) {
            // Direct the user to app settings if Android suppresses future prompts.
            Toast.makeText(this, "Allow Microphone under Permissions for capture card audio", Toast.LENGTH_LONG).show()
            startActivity(Intent(android.provider.Settings.ACTION_APPLICATION_DETAILS_SETTINGS, Uri.fromParts("package", packageName, null)))
        }
    }

    private val closed = object : BroadcastReceiver() {
        override fun onReceive(c: Context, i: Intent) = finishAndRemoveTask()
    }

    override fun onCreate(savedInstanceState: Bundle?) {
        super.onCreate(savedInstanceState)
        enableEdgeToEdge()
        hideSystemBars()
        // Use the media volume keys even during silence.
        volumeControlStream = AudioManager.STREAM_MUSIC
        video = VideoSurface(this, kvm)
        val f = IntentFilter(KvmService.ACTION_CLOSED)
        ContextCompat.registerReceiver(this, closed, f, ContextCompat.RECEIVER_NOT_EXPORTED)
        onBackPressedDispatcher.addCallback(this, object : OnBackPressedCallback(true) {
            override fun handleOnBackPressed() {
                val now = System.currentTimeMillis()
                if (now - lastBack < 2000) {
                    startService(Intent(this@MainActivity, KvmService::class.java).setAction(KvmService.ACTION_STOP))
                    finishAndRemoveTask()
                } else {
                    lastBack = now
                    Toast.makeText(this@MainActivity, "Press Back again to quit bluekvm", Toast.LENGTH_SHORT).show()
                }
            }
        })
        setContent {
            Main(
                kvm = kvm,
                video = video,
                onPair = ::pair,
                onBluetoothOn = { startActivity(Intent(BluetoothAdapter.ACTION_REQUEST_ENABLE)) },
                onAskPermissions = { ask.launch(permissions) },
                onUsbPermission = { kvm.capture.requestPermission() },
                onSoundPermission = { askSound.launch(Manifest.permission.RECORD_AUDIO) },
            )
        }
        // Only request audio access when sound is enabled and Android can still prompt.
        val all = if (kvm.settings.options.value.sound) permissions + Manifest.permission.RECORD_AUDIO else permissions
        if (all.all { checkSelfPermission(it) == PackageManager.PERMISSION_GRANTED }) startKvm() else ask.launch(all)
        runTestGestures(intent)
    }

    override fun onNewIntent(intent: Intent) {
        super.onNewIntent(intent)
        // USB attach launches can arrive with access already granted.
        if (intent.action == UsbManager.ACTION_USB_DEVICE_ATTACHED && missing().isEmpty()) kvm.capture.start()
        runTestGestures(intent)
    }

    /** Only dedicated debug builds accept adb gesture scripts. */
    private fun runTestGestures(intent: Intent?) {
        if (!BuildConfig.TEST_INPUT || !BuildConfig.DEBUG) return
        if (intent?.getBooleanExtra("forget_mac", false) == true) kvm.forgetMacHere()
        intent?.getStringExtra("transport")?.let { t ->
            val transport = io.github.bluekvm.link.Transport.entries.firstOrNull { it.name.equals(t, ignoreCase = true) }
            Log.i("test: transport ${transport?.title ?: "automatic"}")
            kvm.setTransport(transport)
        }
        if (intent?.getBooleanExtra("pair", false) == true) {
            Log.i("test: pair")
            pair()
        }
        if (intent?.getBooleanExtra("le_db_changed", false) == true) kvm.leDatabaseChanged()
        intent?.getStringExtra("test")?.let { script -> video.post { io.github.bluekvm.ui.TestGestures(video, kvm).run(script) } }
        intent?.getStringExtra("quality")?.split(',')?.mapNotNull { it.toIntOrNull() }?.takeIf { it.size == 3 }?.let { (w, h, f) ->
            Log.i("test: quality $w×$h @ $f")
            kvm.setQuality(w, h, f)
        }
        intent?.getStringExtra("latency")?.split(',')?.takeIf { it.size == 2 }?.let { (kind, count) ->
            io.github.bluekvm.video.LatencyTest(kvm).run(kind, count.toIntOrNull() ?: 30)
        }
    }

    private fun missing() = permissions.filter { checkSelfPermission(it) != PackageManager.PERMISSION_GRANTED }

    private fun startKvm() {
        if (Build.VERSION.SDK_INT >= 31 && checkSelfPermission(Manifest.permission.BLUETOOTH_CONNECT) != PackageManager.PERMISSION_GRANTED) {
            kvm.noPermission()
            kvm.capture.start()
            kvm.startSound()
            return
        }
        kvm.start()
        KvmService.start(this)
    }

    /** Request temporary Android discoverability for Classic pairing. BLE advertises its own service. */
    private fun pair() {
        if (kvm.transport.value == io.github.bluekvm.link.Transport.Classic) {
            startActivity(Intent(BluetoothAdapter.ACTION_REQUEST_DISCOVERABLE).putExtra(BluetoothAdapter.EXTRA_DISCOVERABLE_DURATION, 120))
        }
        kvm.pair()
    }

    private fun hideSystemBars() {
        WindowCompat.setDecorFitsSystemWindows(window, false)
        val c = WindowInsetsControllerCompat(window, window.decorView)
        c.systemBarsBehavior = WindowInsetsControllerCompat.BEHAVIOR_SHOW_TRANSIENT_BARS_BY_SWIPE
        c.hide(WindowInsetsCompat.Type.systemBars())
    }

    override fun onWindowFocusChanged(hasFocus: Boolean) {
        super.onWindowFocusChanged(hasFocus)
        if (hasFocus) hideSystemBars() else kvm.input.releaseAll()
    }

    override fun onStart() {
        super.onStart()
        if (missing().isEmpty()) startKvm()
    }

    /** Forward physical keyboard events except Back and volume controls. */
    // Use the public Activity entry point despite the intermediate AndroidX class annotation.
    @SuppressLint("RestrictedApi")
    override fun dispatchKeyEvent(event: KeyEvent): Boolean {
        val physical = event.device?.let { !it.isVirtual && it.supportsSource(InputDevice.SOURCE_KEYBOARD) } == true
        val system = event.keyCode in setOf(
            KeyEvent.KEYCODE_BACK, KeyEvent.KEYCODE_VOLUME_UP, KeyEvent.KEYCODE_VOLUME_DOWN,
            KeyEvent.KEYCODE_VOLUME_MUTE, KeyEvent.KEYCODE_POWER, KeyEvent.KEYCODE_HOME,
        )
        if (physical && !system) {
            val usage = Keymap.usage(event.keyCode, kvm.settings.options.value.swapAltCmd)
            if (usage != null) {
                if (event.repeatCount == 0) kvm.input.key(usage, event.action == KeyEvent.ACTION_DOWN)
                if (!kvm.linkState.value.let { it is io.github.bluekvm.link.LinkState.Connected }) kvm.reconnect()
                return true
            }
        }
        return super.dispatchKeyEvent(event)
    }

    override fun onDestroy() {
        runCatching { unregisterReceiver(closed) }
        super.onDestroy()
    }
}
