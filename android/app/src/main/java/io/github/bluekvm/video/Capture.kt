// Discover a USB video device, request camera and USB access, then open the UVC stream.
package io.github.bluekvm.video

import android.app.PendingIntent
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.hardware.usb.UsbConstants
import android.hardware.usb.UsbDevice
import android.hardware.usb.UsbDeviceConnection
import android.hardware.usb.UsbManager
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.view.Surface
import androidx.core.content.ContextCompat
import io.github.bluekvm.Failure
import io.github.bluekvm.Log
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow

/** JNI bridge to the video pipeline. */
object Uvc {
    init {
        System.loadLibrary("bluekvm")
    }

    @JvmStatic external fun open(fd: Int, err: Array<String?>): Long
    @JvmStatic external fun formats(handle: Long): String
    @JvmStatic external fun start(handle: Long, width: Int, height: Int, fps: Int, err: Array<String?>): Int
    @JvmStatic external fun setSurface(handle: Long, surface: Surface?)
    @JvmStatic external fun stats(handle: Long): LongArray
    @JvmStatic external fun snapshot(handle: Long): ByteArray?
    @JvmStatic external fun probe(handle: Long): LongArray
    @JvmStatic external fun close(handle: Long)
}

/** Capture device and stream status. */
sealed interface VideoState {
    data object NoCard : VideoState
    /** Android requires both camera permission and USB device access. */
    data class NeedPermission(val name: String) : VideoState
    data class Opening(val name: String) : VideoState
    /** Current dimensions and capture and presentation rates. */
    data class Streaming(val name: String, val width: Int, val height: Int, val fps: Int, val shown: Int, val decodeMs: Float) :
        VideoState
    /** Open card without frames. */
    data class NoSignal(val name: String) : VideoState
    /** Unchanged dark frames indicate that the Mac display may be asleep. */
    data class MacScreenOff(val name: String) : VideoState
    data class Failed(val name: String, val why: String) : VideoState
}

class Capture(private val context: Context) {
    private val usb = context.getSystemService(UsbManager::class.java)
    private val main = Handler(Looper.getMainLooper())
    private val _state = MutableStateFlow<VideoState>(VideoState.NoCard)
    val state: StateFlow<VideoState> = _state

    private var device: UsbDevice? = null
    private var connection: UsbDeviceConnection? = null
    private var handle = 0L
    private var surface: Surface? = null
    var size = 1920 to 1080
    var fps = 60
    private var lastStats: LongArray? = null
    private var sameStreak = 0
    private val diagnostics = Diagnostics.create(context)

    private val receiver = object : BroadcastReceiver() {
        override fun onReceive(ctx: Context, intent: Intent) {
            val dev: UsbDevice? = if (Build.VERSION.SDK_INT >= 33) {
                intent.getParcelableExtra(UsbManager.EXTRA_DEVICE, UsbDevice::class.java)
            } else {
                @Suppress("DEPRECATION") intent.getParcelableExtra(UsbManager.EXTRA_DEVICE)
            }
            when (intent.action) {
                ACTION_PERMISSION -> {
                    if (intent.getBooleanExtra(UsbManager.EXTRA_PERMISSION_GRANTED, false)) scan()
                    else _state.value = VideoState.NeedPermission(dev?.let(::name) ?: "capture card")
                }
                UsbManager.ACTION_USB_DEVICE_ATTACHED -> scan()
                UsbManager.ACTION_USB_DEVICE_DETACHED -> if (dev != null && dev.deviceName == device?.deviceName) {
                    Log.i("capture card disconnected")
                    closeDevice()
                    _state.value = VideoState.NoCard
                }
            }
        }
    }

    private var started = false
    private var reopening = false

    fun start() {
        if (started) return scan()
        started = true
        val filter = IntentFilter().apply {
            addAction(ACTION_PERMISSION)
            addAction(UsbManager.ACTION_USB_DEVICE_ATTACHED)
            addAction(UsbManager.ACTION_USB_DEVICE_DETACHED)
        }
        ContextCompat.registerReceiver(context, receiver, filter, ContextCompat.RECEIVER_NOT_EXPORTED)
        scan()
        main.postDelayed(watch, 1000)
    }

    fun stop() {
        if (!started) return
        started = false
        reopening = false
        main.removeCallbacksAndMessages(null)
        runCatching { context.unregisterReceiver(receiver) }
        closeDevice()
    }

    /** Open the card if authorized or request access. */
    fun scan() {
        if (handle != 0L || reopening) return
        val dev = usb.deviceList.values.firstOrNull(::isVideo)
        if (dev == null) {
            _state.value = VideoState.NoCard
            return
        }
        device = dev
        if (!usb.hasPermission(dev)) {
            _state.value = VideoState.NeedPermission(name(dev))
            return
        }
        open(dev)
    }

    /** MainActivity handles camera permission before this USB prompt. */
    fun requestPermission() {
        val dev = device ?: usb.deviceList.values.firstOrNull(::isVideo) ?: return
        val intent = Intent(ACTION_PERMISSION).setPackage(context.packageName)
        val flags = if (Build.VERSION.SDK_INT >= 31) PendingIntent.FLAG_MUTABLE else 0
        usb.requestPermission(dev, PendingIntent.getBroadcast(context, 0, intent, flags))
    }

    private fun open(dev: UsbDevice) {
        val n = name(dev)
        _state.value = VideoState.Opening(n)
        val conn = try {
            usb.openDevice(dev)
        } catch (e: RuntimeException) {
            Log.failure(Failure.UsbOpen, cause = e)
            _state.value = VideoState.Failed(n, "Android could not open the USB device")
            return
        }
        if (conn == null) {
            Log.failure(Failure.UsbOpen)
            _state.value = VideoState.Failed(n, "Android could not open the USB device")
            return
        }
        // Claim only the video interfaces from the kernel driver. Leave USB audio with Android.
        for (i in 0 until dev.interfaceCount) {
            val intf = dev.getInterface(i)
            if (intf.interfaceClass == UsbConstants.USB_CLASS_VIDEO) conn.claimInterface(intf, true)
        }
        val err = arrayOfNulls<String>(1)
        val h = Uvc.open(conn.fileDescriptor, err)
        if (h == 0L) {
            conn.close()
            Log.failure(Failure.VideoOpen)
            _state.value = VideoState.Failed(n, err[0] ?: "could not open capture card")
            return
        }
        connection = conn
        handle = h
        // Reset counters for a newly opened card.
        lastStats = null
        diagnostics?.reset()
        // The JNI formatter lists only mode labels, dimensions and frame rates.
        Log.i("capture modes: ${Uvc.formats(h)}")
        Uvc.setSurface(h, surface)
        startStream()
    }

    private fun startStream() {
        val h = handle
        if (h == 0L) return
        val n = device?.let(::name) ?: "capture card"
        val tries = listOf(Triple(size.first, size.second, fps), Triple(size.first, size.second, 30), Triple(1280, 720, 60), Triple(1280, 720, 30))
        val err = arrayOfNulls<String>(1)
        for ((w, hgt, f) in tries.distinct()) {
            val status = Uvc.start(h, w, hgt, f, err)
            if (status == 0) {
                _state.value = VideoState.NoSignal(n)
                return
            }
            Log.failure(Failure.VideoStart, code = status)
        }
        _state.value = VideoState.Failed(n, err[0] ?: "no MJPEG mode available")
    }

    /** Apply resolution and frame rate immediately by reopening the card and stream together. */
    fun setQuality(width: Int, height: Int, fps: Int) {
        size = width to height
        this.fps = fps
        val dev = device
        if (handle != 0L && dev != null) {
            closeDevice()
            device = dev
            reopening = true
            main.postDelayed(reopen, REOPEN_DELAY_MS)
        }
    }

    private val reopen = Runnable {
        reopening = false
        device?.let { if (handle == 0L) open(it) }
    }

    fun setSurface(s: Surface?) {
        surface = s
        if (handle != 0L) Uvc.setSurface(handle, s)
    }

    fun snapshot(): ByteArray? = if (handle != 0L) Uvc.snapshot(handle) else null

    /** Most recently displayed frame, as reported by the native probe. */
    fun probe(): LongArray? = if (handle != 0L) Uvc.probe(handle) else null

    private fun closeDevice() {
        if (handle != 0L) {
            Uvc.close(handle)
            handle = 0
        }
        connection?.close()
        connection = null
        device = null
    }

    /** Refresh capture and display rates and sleep detection once per second. */
    private val watch = object : Runnable {
        override fun run() {
            main.postDelayed(this, 1000)
            val h = handle
            if (h == 0L) return
            val s = Uvc.stats(h)
            val p = lastStats ?: LongArray(s.size)
            lastStats = s
            val got = (s[0] - p[0]).toInt()
            val shown = (s[1] - p[1]).toInt()
            val same = (s[2] - p[2]).toInt()
            val decodeMs = if (shown > 0) (s[3] - p[3]) / shown / 1000f else 0f
            diagnostics?.tick(s) { Uvc.snapshot(h) }
            val n = device?.let(::name) ?: "capture card"
            sameStreak = if (got > 0 && same >= got - 1) sameStreak + 1 else 0
            _state.value = when {
                got == 0 -> VideoState.NoSignal(n)
                // Treat two seconds of identical dark frames as the card's no-signal image.
                sameStreak >= 2 && s[6] in 0L..20L -> VideoState.MacScreenOff(n)
                else -> VideoState.Streaming(n, s[4].toInt(), s[5].toInt(), got, shown, decodeMs)
            }
        }
    }

    companion object {
        private const val ACTION_PERMISSION = "io.github.bluekvm.USB_PERMISSION"

        /** Space out stream restarts on MUSB to avoid device crashes. See uvc_stop.c. */
        private const val REOPEN_DELAY_MS = 200L

        fun isVideo(d: UsbDevice): Boolean =
            (0 until d.interfaceCount).any { d.getInterface(it).interfaceClass == UsbConstants.USB_CLASS_VIDEO }

        fun name(d: UsbDevice): String = d.productName?.trim()?.takeIf { it.isNotEmpty() }
            ?: "USB %04x:%04x".format(d.vendorId, d.productId)
    }
}
