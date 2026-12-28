package io.github.bluekvm

/** Only these failures, their counts and the last numeric status or exception category can be shared. */
internal enum class Failure(val label: String) {
    HidService("HID service stopped"),
    HidRegistration("HID registration failed"),
    HidDelivery("HID report failed"),
    BleServer("GATT server open failed"),
    BleService("GATT service registration failed"),
    BleAdvertising("BLE advertising failed"),
    BleNotification("BLE notification rejected"),
    UsbOpen("USB open failed"),
    VideoOpen("UVC open failed"),
    VideoStart("UVC stream start failed"),
    AudioService("Background audio denied"),
    AudioRecording("Audio recording failed"),
    AudioRoute("USB audio route lost"),
    AudioRead("Audio read failed"),
    AudioOutput("Audio output open failed"),
    AudioStall("Audio output stalled"),
    AudioWrite("Audio write failed"),
}

/** Exception messages, causes and stack traces can contain input, device details and paths. */
internal fun Throwable.diagnosticType(): String = when (this) {
    is SecurityException -> "SecurityException"
    is IllegalArgumentException -> "IllegalArgumentException"
    is IllegalStateException -> "IllegalStateException"
    is UnsupportedOperationException -> "UnsupportedOperationException"
    is java.io.IOException -> "IOException"
    else -> "other exception"
}

/** Free-form messages go only to logcat. Keep a bounded count and last status per failure for reports. */
internal class DiagnosticLog(private val write: (priority: Int, message: String) -> Unit) {
    private data class Entry(val count: Int, val detail: String)
    private val failures = mutableMapOf<Failure, Entry>()

    @Synchronized
    fun failure(failure: Failure, code: Int? = null, cause: Throwable? = null) {
        val count = (failures[failure]?.count ?: 0) + 1
        val detail = when {
            code != null -> ", last code $code"
            cause != null -> ", last ${cause.diagnosticType()}"
            else -> ""
        }
        failures[failure] = Entry(count, detail)
        // Keep counting busy channels without logging each failed input event.
        if ((failure == Failure.HidDelivery || failure == Failure.BleNotification) && count % 50 != 1) return
        w("${failure.label} (total $count$detail)")
    }

    @Synchronized
    fun failureSummary(): String = failures.entries.joinToString("\n") { (failure, entry) ->
        "${failure.label}: ${entry.count}${entry.detail}"
    }

    fun i(message: String) = write(android.util.Log.INFO, message)
    fun w(message: String) = write(android.util.Log.WARN, message)
    fun d(message: String) {
        if (BuildConfig.DEBUG) write(android.util.Log.DEBUG, message)
    }
}

internal val Log = DiagnosticLog { priority, message ->
    runCatching { android.util.Log.println(priority, "bluekvm", message) }
}
