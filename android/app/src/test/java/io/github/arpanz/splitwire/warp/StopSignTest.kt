package io.github.arpanz.splitwire.warp

import org.junit.Assert.assertFalse
import org.junit.Assert.assertTrue
import org.junit.Test

class StopSignTest {
    private var on = true
    private val sign = StopSign().apply { wanted = { on } }

    @Test
    fun aStopBetweenTwoOperationsIsNotLost() {
        sign.start(follow = true) // the start
        assertFalse(sign.up)
        on = false // "Stop", with the start just over ...
        sign.raise()
        sign.start(follow = true) // ... and the search beginning
        assertTrue(sign.up)
    }

    @Test
    fun raisedStopsWhatRunsNotWhatComesNext() {
        sign.start(follow = true)
        sign.raise()
        assertTrue(sign.up)
        sign.start(follow = true)
        assertFalse(sign.up)
    }

    @Test
    fun theAddressTestRunsWithWarpOff() {
        on = false
        sign.start(follow = false)
        assertFalse(sign.up)
        sign.raise()
        assertTrue(sign.up)
    }
}
