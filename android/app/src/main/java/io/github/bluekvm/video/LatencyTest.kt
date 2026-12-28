// Measure input-to-display latency by sending a keystroke and observing a test page brightness change in
// captured video.
package io.github.bluekvm.video

import io.github.bluekvm.Kvm
import io.github.bluekvm.Log
import io.github.bluekvm.input.Action
import java.util.Locale
import kotlin.concurrent.thread
import kotlin.math.abs
import kotlin.random.Random

class LatencyTest(private val kvm: Kvm) {
    fun run(kind: String, count: Int) {
        val action = when (kind) {
            "key", "click" -> kind
            else -> "move"
        }
        thread(name = "latency", isDaemon = true) { measure(action, count) }
    }

    private fun measure(kind: String, count: Int) {
        Log.i("latency: starting $kind, $count samples")
        val arrived = ArrayList<Long>()
        val posted = ArrayList<Long>()
        var missed = 0
        for (i in 0 until count) {
            // Randomize intervals to sample different Bluetooth and video phases.
            Thread.sleep(800 + Random.nextLong(400))
            val before = kvm.capture.probe() ?: return Log.w("latency: capture card closed")
            val t0 = System.nanoTime() / 1000
            fire(kind, i)
            var hit = false
            while (!hit && System.nanoTime() / 1000 - t0 < TIMEOUT_US) {
                val p = kvm.capture.probe() ?: break
                if (p[1] >= t0 && abs(p[0] - before[0]) >= LUMA_STEP) {
                    arrived += p[1] - t0
                    posted += p[2] - t0
                    hit = true
                } else {
                    Thread.sleep(1)
                }
            }
            if (!hit) missed++
        }
        Log.i("latency: $kind, frame arrived ${summary(arrived)}, presented ${summary(posted)}, missed $missed of $count")
        Log.i("latency: $kind, all samples in ms: " + posted.joinToString(" ") { (it / 1000).toString() })
    }

    private fun fire(kind: String, i: Int) {
        when (kind) {
            "key" -> {
                kvm.input.key(F13, true)
                Thread.sleep(HOLD_MS)
                kvm.input.key(F13, false)
            }
            "click" -> {
                kvm.input.apply(Action.Buttons(1))
                Thread.sleep(HOLD_MS)
                kvm.input.apply(Action.Buttons(0))
            }
            else -> kvm.input.apply(Action.Move(0.5 + 0.02 * (i % 2), 0.5))
        }
    }

    private fun summary(us: List<Long>): String {
        if (us.isEmpty()) return "—"
        val s = us.sorted()
        return String.format(
            Locale.ROOT, "%d ms (%d…%d, p90 %d)",
            s[s.size / 2] / 1000, s.first() / 1000, s.last() / 1000, s[(s.size - 1) * 9 / 10] / 1000,
        )
    }

    private companion object {
        const val F13 = 0x68
        const val HOLD_MS = 30L
        const val TIMEOUT_US = 1_000_000L
        /** The dark and light test states differ by over 100 luma units. */
        const val LUMA_STEP = 40L
    }
}
