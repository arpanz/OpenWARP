package io.github.arpanz.splitwire.warp

/**
 * Tells a tunnel that has gone silent from one that is only idle, by its byte counts: packets go
 * out and nothing at all comes back. A live peer answers within about 10 s even when it has
 * nothing to say (WireGuard's passive keepalive), and an idle tunnel sends only a 32-byte
 * keepalive every 25 s. It is a suspicion, not a verdict: ask through the tunnel before acting.
 */
internal class Stall {
    private var rx = -1L
    private var txThen = 0L
    private var since = 0L
    /** Rounds that changed nothing since the tunnel last answered or the network changed. */
    private var tries = 0
    private var notBefore = Long.MIN_VALUE
    private var network: String? = null

    /**
     * One reading: bytes received and sent, and the [network] (interface) they leave on now, null
     * if there is none. True when the tunnel should be asked now: it looks silent, or the network
     * under it has just changed, and the last round was long enough ago.
     */
    fun suspect(rxBytes: Long, txBytes: Long, network: String?, nowMs: Long): Boolean {
        val moved = network != null && this.network != null && network != this.network
        if (network != null) this.network = network
        // Fewer bytes than before: a new tunnel.
        if (rx < 0 || rxBytes != rx || txBytes < txThen) {
            if (rx in 0 until rxBytes) { tries = 0; notBefore = Long.MIN_VALUE }
            rx = rxBytes; txThen = txBytes; since = nowMs
        }
        if (moved) { tries = 0; notBefore = Long.MIN_VALUE }
        if (network == null || nowMs < notBefore) return false
        return moved || (nowMs - since >= SILENT_MS && txBytes - txThen >= SILENT_BYTES)
    }

    /** The tunnel didn't answer and a search was started: the next one waits longer each time. */
    fun tried(nowMs: Long) {
        notBefore = nowMs + WAITS_MS[tries.coerceAtMost(WAITS_MS.lastIndex)]
        tries++
    }

    /** The tunnel answered after all: start counting again. */
    fun answered(nowMs: Long) { rx = -1L; since = nowMs; tries = 0; notBefore = Long.MIN_VALUE }

    companion object {
        const val SILENT_MS = 12_000L
        /** Two handshake attempts' worth. */
        const val SILENT_BYTES = 2 * 148L
        private val WAITS_MS = longArrayOf(20_000, 60_000, 3 * 60_000, 10 * 60_000)
    }
}
