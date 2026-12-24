package io.github.arpanz.splitwire.warp

/**
 * Whether the running engine operation should give up. Two things say so: [raise] (WARP is being
 * taken down now), and the user's switch, which [follow]ing operations ask all the way through. A
 * "Stop" can come between two operations of one job (a start, then the search), when there is
 * nothing to raise it for, and the next one starts afresh: the switch still says off.
 */
class StopSign {
    @Volatile private var raised = false
    @Volatile private var following = false
    /** The user wants WARP on. */
    @Volatile var wanted: () -> Boolean = { true }

    /** A new operation. [follow]: it is for a WARP that is wanted on (not the address test, which also runs with WARP off). */
    fun start(follow: Boolean) {
        following = follow
        raised = false
    }

    fun raise() { raised = true }

    val up: Boolean get() = raised || (following && !wanted())
}
