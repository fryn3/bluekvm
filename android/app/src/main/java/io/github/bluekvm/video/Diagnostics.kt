// Optional debug capture for a USB port occupied by the card. Enable with -PsaveFrames=true on a test device.
package io.github.bluekvm.video

import android.content.Context
import io.github.bluekvm.BuildConfig
import io.github.bluekvm.Log
import java.io.File
import java.util.Locale
import java.util.concurrent.Executors

class Diagnostics private constructor(private val dir: File) {
    private val disk = Executors.newSingleThreadExecutor()
    private var prev: LongArray? = null
    private var maxUs = 0L
    private var seconds = 0

    /** Sample UVC counters and the original JPEG once per second. */
    fun tick(s: LongArray, snapshot: () -> ByteArray?) {
        maxUs = maxOf(maxUs, s[8])
        if (++seconds % INTERVAL != 0) return
        val p = prev ?: LongArray(s.size)
        prev = s
        val got = s[0] - p[0]
        val shown = s[1] - p[1]
        val same = s[2] - p[2]
        val perFrame = shown.coerceAtLeast(1) * 1000f
        Log.d(
            String.format(
                Locale.ROOT,
                "metrics: capture %d fps, shown %d, repeated %d, decode %.1f ms (max %.1f), window %.1f ms, brightness %d",
                got / INTERVAL, shown / INTERVAL, same / INTERVAL, (s[3] - p[3]) / perFrame, maxUs / 1000f, (s[9] - p[9]) / perFrame, s[6],
            ),
        )
        maxUs = 0
        if (shown > 0) snapshot()?.let { jpeg -> disk.execute { save(jpeg) } }
    }

    /** Each card starts its counters at zero. */
    fun reset() {
        prev = null
        maxUs = 0
    }

    private fun save(jpeg: ByteArray) {
        val tmp = File(dir, "mac.tmp")
        val saved = runCatching {
            tmp.writeBytes(jpeg)
            tmp.renameTo(File(dir, "mac.jpg"))
        }.getOrDefault(false)
        if (!saved) Log.w("could not save test frame")
    }

    companion object {
        private const val INTERVAL = 2

        /** Require an explicit build-time opt-in for frame storage. */
        fun create(context: Context): Diagnostics? {
            if (!BuildConfig.SAVE_FRAMES || !BuildConfig.DEBUG) return null
            return context.getExternalFilesDir(null)?.let(::Diagnostics)
        }
    }
}
