package io.github.arpanz.splitwire.warp

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

/** When a running tunnel is asked whether it still works. */
class StallTest {
    private val s = Stall()
    private fun at(sec: Int, rx: Long, tx: Long, net: String? = "wlan0") = s.suspect(rx, tx, net, sec * 1000L)

    @Test fun anIdleTunnelIsLeftAlone() {
        // Ten minutes of 32-byte keepalives, with WireGuard's new handshake every two minutes.
        for (t in 0..600 step 5) assertFalse("at $t s", at(t, rx = 92L * (1 + t / 120), tx = 32L * (t / 25) + 148L * (1 + t / 120)))
    }

    @Test fun packetsOutAndNothingBackIsSuspicious() {
        assertFalse(at(0, 5_000, 5_000))
        assertFalse(at(5, 5_000, 7_000))
        assertFalse(at(10, 5_000, 9_000))
        assertTrue(at(15, 5_000, 9_000))
    }

    @Test fun aBusyTunnelIsNot() {
        for (t in 0..300 step 5) assertFalse(at(t, 1_000L * t, 100_000L * t))
    }

    @Test fun asksAtOnceWhenTheNetworkChanges() {
        assertFalse(at(0, 100, 100))
        assertFalse(at(5, 100, 100, net = null)) // between networks: nothing to ask
        assertTrue(at(10, 100, 100, net = "rmnet0"))
        s.answered(10_000)
        assertFalse(at(15, 100, 100, net = "rmnet0"))
        assertTrue(at(20, 100, 100))
    }

    @Test fun waitsLongerAfterEachRoundThatFoundNothing() {
        assertFalse(at(0, 100, 100))
        assertTrue(at(15, 100, 1_000)); s.tried(15_000)
        assertFalse(at(30, 100, 2_000))
        assertTrue(at(35, 100, 3_000)); s.tried(35_000)
        assertFalse(at(90, 100, 4_000))
        assertTrue(at(95, 100, 5_000)); s.tried(95_000)
        assertFalse(at(200, 100, 6_000))
        // Another network: at once, and from the start.
        assertTrue(at(205, 100, 7_000, net = "rmnet0")); s.tried(205_000)
        assertTrue(at(225, 100, 8_000, net = "rmnet0")); s.tried(225_000)
        // It answered: silent again later counts from the start.
        assertFalse(at(230, 200, 9_000, net = "rmnet0"))
        assertTrue(at(245, 200, 10_000, net = "rmnet0"))
    }
}
