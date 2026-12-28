package io.github.bluekvm.link

import io.github.bluekvm.DiagnosticLog
import io.github.bluekvm.Failure
import io.github.bluekvm.Log
import io.github.bluekvm.diagnosticStatus
import io.github.bluekvm.hid.Report
import io.github.bluekvm.hid.dropStaleMotion
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.withLock

/** Drain reports on a dedicated thread and coalesce redundant absolute movement when the link falls behind. */
class ReportSender internal constructor(
    name: String,
    private val log: DiagnosticLog,
    private val deliver: (Report) -> Boolean,
) {
    constructor(name: String, deliver: (Report) -> Boolean) : this(name, Log, deliver)

    private val _state = MutableStateFlow<LinkState>(LinkState.Connecting)
    val state: StateFlow<LinkState> = _state
    private val lock = ReentrantLock()
    private val ready = lock.newCondition()
    private val queue = mutableListOf<Report>()
    @Volatile private var closed = false
    private val thread = Thread({ run() }, name).apply { isDaemon = true; start() }

    fun set(s: LinkState) {
        if (_state.value != s) {
            if (_state.value::class != s::class) log.i("connection: ${s.diagnosticStatus()}")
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
                try {
                    var ok = deliver(r)
                    // Retry a busy channel to protect key releases.
                    for (retry in 1..3) {
                        if (ok) break
                        Thread.sleep(4)
                        ok = deliver(r)
                    }
                    if (!ok) log.failure(Failure.HidDelivery)
                } catch (_: InterruptedException) {
                    return
                } catch (e: Exception) {
                    // Avoid an uncaught platform exception with the device address or report in its message.
                    log.failure(Failure.HidDelivery, cause = e)
                }
            }
        }
    }

    fun close() {
        closed = true
        lock.withLock { ready.signalAll() }
        thread.join(500)
    }
}
