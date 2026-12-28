// Forward capture audio through AudioRecord and AudioTrack to the selected output.
//
// Read capture audio continuously while active and open playback on demand.
//
// Android classifies USB capture audio as recording and shows the microphone indicator.
//
// When video saturates USB bandwidth, Android can insert runs of zero samples after delayed reads.
//
// Recording keeps the CPU awake. Stop after sustained silence with the display off.
package io.github.bluekvm.audio

import android.Manifest
import android.annotation.SuppressLint
import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import android.content.IntentFilter
import android.content.pm.ApplicationInfo
import android.content.pm.PackageManager
import android.hardware.usb.UsbConstants
import android.hardware.usb.UsbDevice
import android.hardware.usb.UsbManager
import android.media.AudioAttributes
import android.media.AudioDeviceCallback
import android.media.AudioDeviceInfo
import android.media.AudioFormat
import android.media.AudioManager
import android.media.AudioRecord
import android.media.AudioTimestamp
import android.media.AudioTrack
import android.media.MediaRecorder
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.os.PowerManager
import android.os.Process
import android.os.SystemClock
import io.github.bluekvm.Failure
import io.github.bluekvm.Log
import io.github.bluekvm.diagnosticType
import io.github.bluekvm.video.Capture
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import java.util.Locale
import kotlin.math.abs
import kotlin.math.max
import kotlin.math.min

/** Current audio state. */
sealed interface SoundState {
    data object Off : SoundState
    /** Android requires microphone permission to read USB audio. */
    data object NoPermission : SoundState
    /** No audio-capable capture card present. */
    data object NoCard : SoundState
    /** The USB card is present but no recording endpoint is available. */
    data class NoInput(val name: String) : SoundState
    /** Stop reading while the screen is off and the Mac is silent. */
    data object Sleeping : SoundState
    data class Listening(val name: String) : SoundState
    data class Failed(val why: String) : SoundState
}

/** Android converts endpoint rates and channel counts when necessary. */
private const val RATE = 48_000
internal const val CHANNELS = 2

/** Read in five-millisecond blocks. */
private const val PERIOD = RATE / 200

/** Buffer capture while output starts. */
private const val RECORD_BUFFER = RATE / 4

/** Playback queue thresholds in frames. See [pace]. */
internal const val TARGET = RATE * 40 / 1000
internal const val LOW = RATE * 5 / 1000
internal const val QUEUED = RATE * 80 / 1000
internal const val FULL = RATE / 5

/** Extra headroom beyond the longest observed read gap. */
private const val PAUSE_MARGIN_MS = 40

/** Distinguish stalls from normal 20 ms bursts and track recovery time. */
private const val LONG_PAUSE_MS = 30L
private const val CALM_MS = 200L

/** Adjust the queue during quiet passages to conceal padding or trimming. */
internal const val RAISE_BELOW = RATE * 25 / 1000
internal const val RAISE_STEP = RATE * 20 / 1000

/** Use the same −72 dB silence threshold as desktop. */
internal const val QUIET = 8

/** Prefer dropping quiet blocks below −48 dB. */
internal const val FAINT = 128

/** Limit zero removal after a read stall. See [ZeroCut]. */
internal const val MAX_ZERO = RATE / 8

/** Idle time before releasing the speakers. */
private const val HOLD_MS = 5_000L

/** Reopen the track if playback stops advancing for too long. */
private const val STALL_MS = 2_000L

/** Silence timeout while the display is off. */
private const val SCREEN_OFF_HOLD_MS = 60_000L

/** Backoff after an open failure. */
private const val RETRY_MS = 2_000L

/** Periodically revalidate the capture route during silence. */
private const val ROUTE_CHECK = 10

/** Maximum wait for Android to report the input route. */
private const val ROUTE_WAIT_MS = 2_000L

/** Choose padding, playback or trimming based on queued frames. */
internal fun pace(queued: Int, peak: Int, trim: Int = QUEUED, calm: Boolean = true): Int? = when {
    queued < LOW -> RAISE_STEP
    peak > FAINT -> if (queued > FULL) null else 0
    queued > trim -> null
    calm && queued < trim - RAISE_BELOW -> RAISE_STEP
    else -> 0
}

/** Track the longest recent capture gap to size the playback buffer. */
internal class ReadPauses {
    private var last = 0L
    private var current = 0L
    private var previous = 0L
    private var started = 0L
    private var lastLong = 0L

    /** Record the current read and return whether it followed a long pause. */
    fun add(now: Long): Boolean {
        val pause = if (last == 0L) 0L else now - last
        val long = pause > LONG_PAUSE_MS
        if (last == 0L) started = now
        current = max(current, pause)
        if (long) lastLong = now
        last = now
        if (now - started > 5000) {
            previous = current
            current = 0
            started = now
        }
        return long
    }

    val longest: Long get() = max(current, previous)

    /** Check whether reads have remained near the normal burst interval. */
    val calm: Boolean get() = last - lastLong > CALM_MS

    /** Increase the queue ceiling temporarily when capture stalls recur. */
    val trim: Int get() = min(FULL, max(QUEUED, ((longest + PAUSE_MARGIN_MS) * RATE / 1000).toInt()))
}

/** Find the loudest sample in the valid prefix. */
internal fun peakOf(samples: ShortArray, count: Int): Int {
    var peak = 0
    for (i in 0 until count) peak = max(peak, abs(samples[i].toInt()))
    return peak
}

/** Trim synthetic zeros that Android inserts on the Tab A9 when video competes for USB bandwidth. */
internal class ZeroCut {
    private var left = 0

    /** A long read stall can precede a zero run. */
    fun afterPause() {
        left = MAX_ZERO
    }

    /** Remove inserted zeros in place and return the remaining frame count. */
    fun filter(s: ShortArray, frames: Int): Int {
        var out = 0
        for (i in 0 until frames) {
            val l = s[i * CHANNELS]
            val r = s[i * CHANNELS + 1]
            if (left > 0 && l.toInt() == 0 && r.toInt() == 0) {
                left--
                continue
            }
            left = 0
            s[out * CHANNELS] = l
            s[out * CHANNELS + 1] = r
            out++
        }
        return out
    }
}

/** Prefer a USB input matching the capture card's reported name. */
internal fun <T> chooseInput(card: String?, inputs: List<T>, name: (T) -> String): T? =
    inputs.firstOrNull { !card.isNullOrEmpty() && name(it).contains(card, ignoreCase = true) } ?: inputs.singleOrNull()

class MacSound(private val context: Context) {
    private val audio = context.getSystemService(AudioManager::class.java)
    private val usb = context.getSystemService(UsbManager::class.java)
    private val power = context.getSystemService(PowerManager::class.java)
    private val main = Handler(Looper.getMainLooper())
    private val verbose = context.applicationInfo.flags and ApplicationInfo.FLAG_DEBUGGABLE != 0
    private val _state = MutableStateFlow<SoundState>(SoundState.Off)
    val state: StateFlow<SoundState> = _state

    private var started = false
    private var enabled = false
    private var pump: Pump? = null
    /** Hold the recording error until the next retry deadline. */
    private var failure: Pair<Long, String>? = null

    private val devices = object : AudioDeviceCallback() {
        override fun onAudioDevicesAdded(added: Array<out AudioDeviceInfo>) = sync()
        override fun onAudioDevicesRemoved(removed: Array<out AudioDeviceInfo>) = sync()
    }

    private val screen = object : BroadcastReceiver() {
        override fun onReceive(c: Context, i: Intent) = sync()
    }

    private val retry = Runnable { sync() }

    /** Monitor card availability and refresh state after permission changes. */
    fun start(on: Boolean) {
        enabled = on
        if (!started) {
            started = true
            audio.registerAudioDeviceCallback(devices, main)
            val f = IntentFilter().apply {
                addAction(Intent.ACTION_SCREEN_ON)
                addAction(Intent.ACTION_SCREEN_OFF)
            }
            // System broadcasts still reach an unexported receiver.
            if (Build.VERSION.SDK_INT >= 33) context.registerReceiver(screen, f, Context.RECEIVER_NOT_EXPORTED)
            else context.registerReceiver(screen, f)
        }
        sync()
    }

    fun stop() {
        if (!started) return
        started = false
        audio.unregisterAudioDeviceCallback(devices)
        runCatching { context.unregisterReceiver(screen) }
        main.removeCallbacks(retry)
        pump?.close()
        pump = null
        _state.value = SoundState.Off
    }

    fun set(on: Boolean) {
        enabled = on
        failure = null
        sync()
    }

    /** Reconcile capture with current permissions and hardware on the main thread. */
    fun sync() {
        val wanted = started && enabled && hasPermission()
        val card = if (wanted) usb.deviceList.values.firstOrNull(::hasSound) else null
        val input = card?.let { c -> chooseInput(c.productName, usbInputs()) { it.productName?.toString().orEmpty() } }
        val running = pump
        if (running != null && running.input.id != input?.id) {
            val why = when {
                !wanted -> "audio off or permission missing"
                input == null -> "no input"
                else -> "input changed"
            }
            Log.i("audio: closed recording: $why")
            running.close()
            pump = null
        }
        val name = card?.let(Capture::name) ?: ""
        val failed = failure?.takeIf { SystemClock.uptimeMillis() < it.first }
        _state.value = when {
            !started || !enabled -> SoundState.Off
            !hasPermission() -> SoundState.NoPermission
            card == null -> SoundState.NoCard
            input == null -> SoundState.NoInput(name)
            pump != null -> SoundState.Listening(name)
            failed != null -> SoundState.Failed(failed.second)
            !power.isInteractive -> SoundState.Sleeping
            else -> {
                pump = Pump(input).also { it.start() }
                SoundState.Listening(name)
            }
        }
    }

    private fun hasPermission() = context.checkSelfPermission(Manifest.permission.RECORD_AUDIO) == PackageManager.PERMISSION_GRANTED

    private fun usbInputs() = audio.getDevices(AudioManager.GET_DEVICES_INPUTS).filter(::isUsb)

    private fun isUsb(d: AudioDeviceInfo) = d.type == AudioDeviceInfo.TYPE_USB_DEVICE || d.type == AudioDeviceInfo.TYPE_USB_HEADSET

    /** Identify a capture card by video and audio interfaces on the same USB device. */
    private fun hasSound(d: UsbDevice): Boolean = Capture.isVideo(d) && (0 until d.interfaceCount).any { i ->
        val f = d.getInterface(i)
        f.interfaceClass == UsbConstants.USB_CLASS_AUDIO &&
            (0 until f.endpointCount).any { f.getEndpoint(it).direction == UsbConstants.USB_DIR_IN }
    }

    /** Keep the local explanation (which may name an audio device) out of diagnostics. */
    private class RecordingError(
        val kind: Failure,
        val explanation: String,
        val code: Int? = null,
        val cause: RuntimeException? = null,
    )

    /** Distinguish an idle screen-off shutdown from an error that needs a retry. */
    private fun finished(p: Pump, error: RecordingError?) {
        if (pump !== p) return
        pump = null
        if (error != null) {
            Log.failure(error.kind, error.code, error.cause)
            failure = SystemClock.uptimeMillis() + RETRY_MS to error.explanation
            main.removeCallbacks(retry)
            main.postDelayed(retry, RETRY_MS + 1)
        }
        sync()
    }

    /** Forward capture samples to the current audio output. */
    private inner class Pump(val input: AudioDeviceInfo) : Thread("sound") {
        @Volatile private var closing = false
        @Volatile private var recording: AudioRecord? = null

        fun close() {
            closing = true
            // Interrupt a blocked read after device removal.
            runCatching { recording?.stop() }
        }

        override fun run() {
            Process.setThreadPriority(Process.THREAD_PRIORITY_URGENT_AUDIO)
            val error = try {
                pump()
            } catch (e: RuntimeException) {
                RecordingError(Failure.AudioRecording, "recording failed (${e.diagnosticType()})", cause = e)
            }
            main.post { finished(this, error) }
        }

        @SuppressLint("MissingPermission") // Permission was checked before starting the worker.
        private fun pump(): RecordingError? {
            val record = AudioRecord.Builder()
                .setAudioSource(MediaRecorder.AudioSource.MIC)
                .setAudioFormat(
                    AudioFormat.Builder().setSampleRate(RATE).setChannelMask(AudioFormat.CHANNEL_IN_STEREO)
                        .setEncoding(AudioFormat.ENCODING_PCM_16BIT).build(),
                )
                .setBufferSizeInBytes(
                    max(
                        AudioRecord.getMinBufferSize(RATE, AudioFormat.CHANNEL_IN_STEREO, AudioFormat.ENCODING_PCM_16BIT),
                        RECORD_BUFFER * CHANNELS * 2,
                    ),
                )
                .build()
            try {
                if (record.state != AudioRecord.STATE_INITIALIZED) {
                    return RecordingError(Failure.AudioRecording, "could not initialize recording")
                }
                record.preferredDevice = input
                record.startRecording()
                if (record.recordingState != AudioRecord.RECORDSTATE_RECORDING) {
                    return RecordingError(Failure.AudioRecording, "could not start recording")
                }
                recording = record
                Log.i("audio: USB recording started")
                return transfer(record)
            } finally {
                recording = null
                record.release()
            }
        }

        private fun transfer(record: AudioRecord): RecordingError? {
            val chunk = ShortArray(PERIOD * CHANNELS)
            val cut = ZeroCut()
            val pauses = ReadPauses()
            val stats = Stats()
            var speakers: Speakers? = null
            var heard = 0L // Last audible sample.
            var awake = SystemClock.uptimeMillis() // Last time the display was on.
            var retryAt = 0L // Earliest playback retry time.
            var reported = "" // Last reported playback error.
            var chunks = 0
            var fromCard = false // Android confirmed the capture card as the active source.
            var confirmed = SystemClock.uptimeMillis() // Last route confirmation.
            try {
                while (!closing) {
                    val n = record.read(chunk, 0, chunk.size, AudioRecord.READ_BLOCKING)
                    if (n < 0) return RecordingError(Failure.AudioRead, "capture card read error $n", code = n)
                    if (n == 0) continue
                    val now = SystemClock.uptimeMillis()
                    // Discard audio until the USB route is confirmed and as soon as the route changes.
                    chunks++
                    val audible = speakers != null || peakOf(chunk, n) > QUIET
                    if (audible || chunks % ROUTE_CHECK == 0 || !fromCard) {
                        val routed = record.routedDevice
                        if (routed != null && !isUsb(routed)) {
                            return RecordingError(Failure.AudioRoute, "Android rerouted capture to “${routed.productName}”")
                        }
                        fromCard = routed != null
                        if (fromCard) {
                            confirmed = now
                        } else {
                            if (now - confirmed > ROUTE_WAIT_MS) {
                                return RecordingError(Failure.AudioRoute, "Android did not report an input route")
                            }
                            continue
                        }
                    }
                    if (pauses.add(now)) cut.afterPause()
                    val frames = cut.filter(chunk, n / CHANNELS)
                    val peak = peakOf(chunk, frames * CHANNELS)
                    if (peak > QUIET) {
                        heard = now
                        if (speakers == null && now >= retryAt) {
                            try {
                                speakers = Speakers()
                                reported = ""
                                Log.d("audio: Mac playing, speakers open")
                            } catch (e: RuntimeException) {
                                val type = e.diagnosticType()
                                if (type != reported) {
                                    Log.failure(Failure.AudioOutput, cause = e)
                                    reported = type
                                }
                                retryAt = now + RETRY_MS
                            }
                        }
                    }
                    if (frames > 0) speakers?.let { s ->
                        s.play(chunk, frames, peak, pauses)?.let { failure ->
                            Log.failure(failure)
                            s.close()
                            speakers = null
                        }
                    }
                    if (speakers != null && now - heard > HOLD_MS) {
                        Log.d("audio: Mac silent, speakers closed: ${speakers.stats()}")
                        speakers.close()
                        speakers = null
                    }
                    if (verbose) stats.add(record, speakers, n / CHANNELS, frames, pauses.longest, now)
                    if (chunks % 200 == 0) {
                        if (power.isInteractive) {
                            awake = now
                        } else if (now - max(heard, awake) > SCREEN_OFF_HOLD_MS) {
                            Log.i("audio: display off and Mac silent. Waiting for display wake.")
                            return null
                        }
                    }
                }
                return null
            } finally {
                speakers?.close()
            }
        }
    }

    /** Maintain the target playback depth on the output selected by Android. */
    private class Speakers {
        private val track = AudioTrack.Builder()
            .setAudioAttributes(
                AudioAttributes.Builder().setUsage(AudioAttributes.USAGE_MEDIA).setContentType(AudioAttributes.CONTENT_TYPE_MUSIC).build(),
            )
            .setAudioFormat(
                AudioFormat.Builder().setSampleRate(RATE).setChannelMask(AudioFormat.CHANNEL_OUT_STEREO)
                    .setEncoding(AudioFormat.ENCODING_PCM_16BIT).build(),
            )
            .setTransferMode(AudioTrack.MODE_STREAM)
            .setPerformanceMode(AudioTrack.PERFORMANCE_MODE_LOW_LATENCY)
            .setBufferSizeInBytes(max(AudioTrack.getMinBufferSize(RATE, AudioFormat.CHANNEL_OUT_STEREO, AudioFormat.ENCODING_PCM_16BIT), FULL * 2 * CHANNELS * 2))
            .build()
        private val zeros = ShortArray(TARGET * CHANNELS)
        private var written = 0 // Use the same wrapping counter as AudioTrack so differences stay valid.
        private val opened = SystemClock.uptimeMillis()
        private var padded = 0
        private var dropped = 0
        private var peak = 0
        private val stamp = AudioTimestamp()
        private var head = 0 // Previous playback head position.
        private var movedAt = opened // Time of the last observed progress.
        private var widened = Build.VERSION.SDK_INT >= 31

        init {
            if (track.state != AudioTrack.STATE_INITIALIZED) {
                track.release()
                throw IllegalStateException("could not create AudioTrack")
            }
            // Allow for larger start thresholds on routes without FastMixer, including Bluetooth headphones.
            if (Build.VERSION.SDK_INT >= 31) track.setStartThresholdInFrames(TARGET) else track.setBufferSizeInFrames(TARGET)
            write(zeros, TARGET)
            track.play()
        }

        val queued: Int get() = written - track.playbackHeadPosition

        /** Queue a capture block or return the reason to reopen playback. */
        fun play(sound: ShortArray, frames: Int, level: Int, pauses: ReadPauses): Failure? {
            val position = track.playbackHeadPosition
            val now = SystemClock.uptimeMillis()
            if (position != head) {
                head = position
                movedAt = now
                if (!widened) {
                    widened = true
                    track.setBufferSizeInFrames(track.bufferCapacityInFrames)
                }
            } else if (now - movedAt > STALL_MS) {
                // A disabled or permanently stalled track needs replacement.
                Log.d("audio: stalled for ${now - movedAt} ms, ${(written - position) * 1000L / RATE} ms queued")
                return Failure.AudioStall
            }
            val q = written - position
            peak = max(peak, q)
            val pad = pace(q, level, pauses.trim, pauses.calm)
            if (pad == null) {
                dropped++
                return null
            }
            if (pad > 0) {
                padded++
                if (!write(zeros, pad)) return Failure.AudioWrite
            }
            return if (write(sound, frames)) null else Failure.AudioWrite
        }

        /** Estimate write-to-speaker latency from Android timestamps when available. */
        fun outputMs(): Float? {
            if (!track.getTimestamp(stamp)) return null
            val late = (written - stamp.framePosition.toInt()).toFloat() / RATE
            return (late - (System.nanoTime() - stamp.nanoTime) / 1e9f) * 1000f
        }

        val underruns: Int get() = track.underrunCount

        /** Drop samples that do not fit. */
        private fun write(sound: ShortArray, frames: Int): Boolean {
            val r = track.write(sound, 0, frames * CHANNELS, AudioTrack.WRITE_NON_BLOCKING)
            if (r < 0) return false
            written += r / CHANNELS
            return true
        }

        fun close() {
            track.release()
        }

        fun stats(): String = String.format(
            Locale.ROOT,
            "played %.1f s, silence inserted %d times, dropped %d blocks, peak queue %d ms, %d underruns",
            (SystemClock.uptimeMillis() - opened) / 1000f, padded, dropped, peak * 1000 / RATE, track.underrunCount,
        )
    }

    /** Log debug audio metrics every two seconds. */
    private class Stats {
        private var frames = 0L
        private var cut = 0L
        private var total = 0L
        private var low = Int.MAX_VALUE
        private var high = 0
        private var last = SystemClock.uptimeMillis()
        private val stamp = AudioTimestamp()

        fun add(record: AudioRecord, speakers: Speakers?, read: Int, kept: Int, pause: Long, now: Long) {
            frames += read
            total += read
            cut += read - kept
            speakers?.queued?.let {
                low = min(low, it)
                high = max(high, it)
            }
            if (now - last < 2000) return
            val rate = frames * 1000 / (now - last)
            val age = if (record.getTimestamp(stamp, AudioTimestamp.TIMEBASE_MONOTONIC) == AudioRecord.SUCCESS) {
                (System.nanoTime() - stamp.nanoTime) / 1e6f - (total - stamp.framePosition) * 1000f / RATE
            } else {
                Float.NaN
            }
            val output = speakers?.let {
                String.format(
                    Locale.ROOT, ", queue %d–%d ms, output %.0f ms, %d underruns",
                    low * 1000 / RATE, high * 1000 / RATE, it.outputMs() ?: Float.NaN, it.underruns,
                )
            }.orEmpty()
            Log.d(String.format(Locale.ROOT, "audio: capture %d fps, trimmed %d, maximum pause %d ms, recording %.0f ms%s", rate, cut, pause, age, output))
            frames = 0
            cut = 0
            low = Int.MAX_VALUE
            high = 0
            last = now
        }
    }
}
