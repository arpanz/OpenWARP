package io.github.arpanz.splitwire.warp

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.io.Closeable
import java.io.IOException
import java.util.concurrent.CountDownLatch
import java.util.concurrent.TimeUnit
import java.util.concurrent.atomic.AtomicInteger

/** The side-by-side connects of WARP's setup. */
class RaceTest {
    private class Conn(val name: String) : Closeable {
        val closed = CountDownLatch(1)
        override fun close() = closed.countDown()
    }

    private fun ms(from: Long) = (System.nanoTime() - from) / 1_000_000

    /** Blocks like a socket that gets no answer, until it is closed. */
    private fun hang(opened: (Closeable) -> Unit, sock: Conn): Conn {
        opened(sock)
        sock.closed.await(10, TimeUnit.SECONDS)
        throw IOException("closed")
    }

    @Test fun aWorkingFirstAddressIsTheOnlyOneUsed() {
        val started = AtomicInteger()
        val race = Race<Conn>(500, List(3) { i -> { _ -> started.incrementAndGet(); Conn("$i") } })
        race.use { assertEquals("0", it.take(2_000)!!.name) }
        assertEquals(1, started.get())
    }

    @Test fun aSilentAddressCostsOnlyTheGap() {
        val dead = Conn("dead")
        val t = System.nanoTime()
        val race = Race<Conn>(100, listOf({ o -> hang(o, dead) }, { _ -> Conn("good") }))
        race.use { assertEquals("good", it.take(5_000)!!.name) }
        assertTrue("took ${ms(t)} ms", ms(t) in 90..1_500)
        // The attempt still running is ended.
        assertTrue(dead.closed.await(1, TimeUnit.SECONDS))
    }

    @Test fun aRefusedAddressDoesNotCostTheGap() {
        val t = System.nanoTime()
        Race<Conn>(5_000, listOf({ _ -> throw IOException("refused") }, { _ -> Conn("good") })).use {
            assertEquals("good", it.take(3_000)!!.name)
        }
        assertTrue("took ${ms(t)} ms", ms(t) < 2_000)
    }

    @Test fun handsOutTheNextOneWhenAskedAgain() {
        Race<Conn>(20, listOf({ _ -> Conn("a") }, { _ -> Conn("b") }, { _ -> throw IOException("last") })).use {
            assertEquals("a", it.take(1_000)!!.name)
            assertEquals("b", it.take(1_000)!!.name)
            assertNull(it.take(1_000))
            assertEquals("last", it.lastError!!.message)
        }
    }

    @Test fun endsAtTheDeadlineAndClosesLateWinners() {
        val slow = Conn("slow")
        val go = CountDownLatch(1)
        val race = Race<Conn>(10, listOf({ _ -> go.await(); slow }))
        val t = System.nanoTime()
        assertNull(race.take(100))
        assertTrue(ms(t) in 90..1_500)
        race.close()
        go.countDown()
        assertTrue(slow.closed.await(1, TimeUnit.SECONDS))
        assertNull(Race<Conn>(10, emptyList()).take(1_000))
    }
}
