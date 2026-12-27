package io.github.bluekvm.link

import io.github.bluekvm.Log
import io.github.bluekvm.hid.Report
import io.github.bluekvm.hid.dropStaleMotion
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.withLock

/** Drain reports on a dedicated thread and coalesce redundant absolute movement when the link falls behind. */
class ReportSender(name: String, private val deliver: (Report) -> Boolean) {
    private val _state = MutableStateFlow<LinkState>(LinkState.Connecting)
    val state: StateFlow<LinkState> = _state
    private val lock = ReentrantLock()
    private val ready = lock.newCondition()
    private val queue = mutableListOf<Report>()
    @Volatile private var closed = false
    private var failures = 0
    private val thread = Thread({ run() }, name).apply { isDaemon = true; start() }

    fun set(s: LinkState) {
        if (_state.value != s) {
            if (_state.value::class != s::class) Log.i("connection: $s")
            _state.value = s
        }
        if (!s.connected) lock.withLock { queue.clear() }
    }

    fun send(report: Report) {
        if (!_state.value.connected) return
        lock.withLock {
            queue.add(report)
            ready.signal()
        }
    }

    private fun run() {
        while (!closed) {
            val batch: List<Report> = lock.withLock {
                while (queue.isEmpty() && !closed) ready.await()
                val list = queue.toMutableList()
                queue.clear()
                if (list.size > 2) dropStaleMotion(list)
                list
            }
            for (r in batch) {
                if (closed) return
                var ok = deliver(r)
                if (!ok) {
                    // Retry a busy channel to protect key releases.
                    repeat(3) {
                        if (ok) return@repeat
                        Thread.sleep(4)
                        ok = deliver(r)
                    }
                }
                if (!ok && ++failures % 50 == 1) Log.w("report failed (${r.hex()}), total failures $failures")
            }
        }
    }

    fun close() {
        closed = true
        lock.withLock { ready.signalAll() }
        thread.join(500)
    }
}
