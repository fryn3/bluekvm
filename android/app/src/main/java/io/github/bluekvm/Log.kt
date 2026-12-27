package io.github.bluekvm

import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/** Write to logcat and retain a small report history in memory. */
object Log {
    private const val TAG = "bluekvm"
    private const val KEEP = 400
    private val lines = ArrayDeque<String>()
    private val time = SimpleDateFormat("HH:mm:ss.SSS", Locale.ROOT)

    private fun add(level: Char, message: String) {
        synchronized(lines) {
            lines.addLast("${time.format(Date())} $level $message")
            while (lines.size > KEEP) lines.removeFirst()
        }
    }

    fun i(message: String) {
        add('I', message)
        runCatching { android.util.Log.i(TAG, message) }
    }

    fun w(message: String, e: Throwable? = null) {
        add('W', if (e == null) message else "$message: $e")
        runCatching { android.util.Log.w(TAG, message, e) }
    }

    /** Keep high-frequency messages out of the report buffer. */
    fun d(message: String) {
        runCatching { android.util.Log.d(TAG, message) }
    }

    fun recent(): String = synchronized(lines) { lines.joinToString("\n") }
}
