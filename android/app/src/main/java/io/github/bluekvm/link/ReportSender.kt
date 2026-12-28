package io.github.bluekvm.link

import io.github.bluekvm.DiagnosticLog
import io.github.bluekvm.Failure
import io.github.bluekvm.Log
import io.github.bluekvm.diagnosticStatus
import io.github.bluekvm.hid.MOUSE_ID
import io.github.bluekvm.hid.Report
import io.github.bluekvm.hid.dropStaleMotion
import io.github.bluekvm.input.RELEASE_ALL
import kotlinx.coroutines.flow.MutableStateFlow
import kotlinx.coroutines.flow.StateFlow
import kotlinx.coroutines.flow.asStateFlow
import java.util.concurrent.Semaphore

private val Report.mouseButtons get() = bytes[1].toInt()

/** Drain Classic reports on a dedicated thread and coalesce redundant absolute movement. */
class ReportSender internal constructor(
    name: String,
    private val log: DiagnosticLog,
    private val deliver: (Report) -> Boolean,
) {
    constructor(name: String, deliver: (Report) -> Boolean) : this(name, Log, deliver)

    private val _state = MutableStateFlow<LinkState>(LinkState.Connecting)
    val state: StateFlow<LinkState> = _state.asStateFlow()
    private val ready = Semaphore(0)
    private val queue = mutableListOf<Report>()
    /** A focus reset may overtake a button-up already queued by the UI. */
    private var buttonChange: Report? = null
    @Volatile private var closed = false
    @Volatile private var generation = 0L
    private val thread = Thread({ run() }, name).apply { isDaemon = true; start() }

    fun set(s: LinkState) = synchronized(state) {
        val previous = _state.value
        if (closed || previous == s) return@synchronized
        if (previous.connected) discard()
        if (previous::class != s::class) log.i("connection: ${s.diagnosticStatus()}")
        _state.value = s
    }

    /** Invalidate the batch already taken by the worker as well as reports still in the queue. */
    private fun discard(keepButtons: Boolean = false) {
        generation++
        queue.clear()
        if (!keepButtons) buttonChange = null
    }

    fun send(report: Report, session: LinkState = state.value) = synchronized(state) {
        if (closed || !session.connected || _state.value !== session) return@synchronized
        if (queue.isEmpty()) ready.release()
        if (report === RELEASE_ALL) {
            discard(keepButtons = true)
            queue.add(report)
            buttonChange?.takeIf { it.mouseButtons == 0 }?.let { queue.add(it) }
        } else {
            if (report.id == MOUSE_ID && report.mouseButtons != (buttonChange?.mouseButtons ?: 0)) buttonChange = report
            queue.add(report)
        }
    }

    private fun run() {
        while (!closed) {
            ready.acquire()
            val (session, batch) = synchronized(state) {
                if (closed) return
                ready.drainPermits()
                val list = queue.toMutableList()
                queue.clear()
                generation to list
            }
            if (batch.size > 2) dropStaleMotion(batch)
            reports@ for (r in batch) {
                try {
                    // A Bluetooth call may block. Recheck before every attempt, including retries.
                    for (attempt in 0..3) {
                        if (attempt > 0) Thread.sleep(4)
                        if (generation != session) break@reports
                        if (deliver(r)) {
                            if (r.id == MOUSE_ID && r.mouseButtons == 0) synchronized(state) {
                                if (generation == session && buttonChange === r) buttonChange = null
                            }
                            continue@reports
                        }
                    }
                    if (generation == session) log.failure(Failure.HidDelivery)
                } catch (_: InterruptedException) {
                    return
                } catch (e: Exception) {
                    log.failure(Failure.HidDelivery, cause = e)
                }
            }
        }
    }

    fun close() {
        synchronized(state) {
            closed = true
            discard()
            ready.release()
        }
        thread.join(500)
    }
}
