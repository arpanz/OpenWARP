package io.github.arpanz.splitwire.warp

import java.io.Closeable
import java.util.concurrent.TimeUnit
import java.util.concurrent.locks.ReentrantLock
import kotlin.concurrent.withLock

/**
 * Opens several connections side by side and hands them out as they come up ("Happy Eyeballs"):
 * each of [attempts] starts [gapMs] after the one before it, or at once when none is running
 * (all so far failed). So on a good network only the first is used, and a dead address costs
 * [gapMs] instead of its whole timeout.
 *
 * An attempt passes each thing it opens (its socket) to its argument right away: [close] closes
 * those too, which ends the attempts still running.
 */
internal class Race<T : Closeable>(
    private val gapMs: Long,
    private val attempts: List<(opened: (Closeable) -> Unit) -> T>,
) : Closeable {
    private val lock = ReentrantLock()
    private val changed = lock.newCondition()
    private val ready = ArrayDeque<T>()
    private val opened = ArrayList<Closeable>()
    private var started = 0
    private var running = 0
    private var nextStart = System.nanoTime()
    private var closed = false

    /** The last attempt's error; null if none has failed. */
    @Volatile var lastError: Exception? = null
        private set

    /** The next connection that came up; null when every attempt has failed, or after [waitMs]. */
    fun take(waitMs: Long): T? = lock.withLock {
        val deadline = System.nanoTime() + TimeUnit.MILLISECONDS.toNanos(waitMs)
        while (true) {
            ready.removeFirstOrNull()?.let { return it }
            val now = System.nanoTime()
            if (closed || deadline - now <= 0) return null
            if (started < attempts.size && (running == 0 || nextStart - now <= 0)) {
                start(attempts[started++])
                nextStart = now + TimeUnit.MILLISECONDS.toNanos(gapMs)
                continue
            }
            if (running == 0) return null
            val until = if (started < attempts.size) minOf(deadline - now, nextStart - now) else deadline - now
            changed.awaitNanos(until)
        }
        @Suppress("UNREACHABLE_CODE") null
    }

    private fun start(attempt: (opened: (Closeable) -> Unit) -> T) {
        running++
        Thread({
            var won: T? = null
            var error: Exception? = null
            try { won = attempt(::keep) } catch (e: Exception) { error = e }
            lock.withLock {
                running--
                when {
                    closed -> won?.let(::quietly)
                    won != null -> ready.addLast(won)
                    else -> lastError = error
                }
                changed.signalAll()
            }
        }, "warp-api").apply { isDaemon = true }.start()
    }

    private fun keep(c: Closeable) = lock.withLock { if (closed) quietly(c) else opened.add(c); Unit }

    /** Ends the attempts still running and closes everything they opened, winners included. */
    override fun close() = lock.withLock {
        closed = true
        (opened + ready).forEach(::quietly)
        opened.clear()
        ready.clear()
        changed.signalAll()
    }

    private fun quietly(c: Closeable) { runCatching { c.close() } }
}
