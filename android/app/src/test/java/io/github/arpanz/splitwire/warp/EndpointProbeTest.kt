package io.github.arpanz.splitwire.warp

import io.github.arpanz.splitwire.Defaults
import org.junit.After
import org.junit.Assert.assertEquals
import org.junit.Assert.assertFalse
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertNull
import org.junit.Assert.assertTrue
import org.junit.Test
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetAddress
import java.util.concurrent.atomic.AtomicInteger
import kotlin.concurrent.thread

/** The ping, against stand-ins for WARP's servers on this machine. */
class EndpointProbeTest {
    private val sockets = ArrayList<DatagramSocket>()
    private val pings = AtomicInteger()

    /** A server that answers each handshake after [delayMs] (WireGuard's "under load" reply), or never. */
    private fun server(delayMs: Long?): String {
        val sock = DatagramSocket(0, InetAddress.getByName("127.0.0.1")).also { sockets += it }
        thread(isDaemon = true) {
            val packet = DatagramPacket(ByteArray(256), 256)
            while (true) {
                try { packet.length = 256; sock.receive(packet) } catch (_: Exception) { return@thread }
                pings.incrementAndGet()
                val reply = ByteArray(64).also { it[0] = 3; packet.data.copyInto(it, 4, 4, 8) }
                val back = packet.socketAddress
                if (delayMs != null) thread(isDaemon = true) {
                    Thread.sleep(delayMs)
                    runCatching { sock.send(DatagramPacket(reply, 64, back)) }
                }
            }
        }
        return "127.0.0.1:${sock.localPort}"
    }

    @After fun close() = sockets.forEach { it.close() }

    private fun probe(protect: Boolean = true): EndpointProbe {
        val key = WgHandshake.newPrivateKey()
        return EndpointProbe(key, WgHandshake.publicKey(WgHandshake.newPrivateKey()), byteArrayOf(1, 2, 3)) { protect }
    }

    @Test fun aQuickProbeEndsSoonAfterTheFirstAnswer() {
        val silent = List(3) { server(null) }
        val good = server(20)
        val later = List(40) { server(20) }
        val t = System.nanoTime()
        val r = probe().run(silent + good + later, quick = true)
        val took = (System.nanoTime() - t) / 1_000_000
        assertTrue("took $took ms", took < 1_200)
        assertNotNull(r[3].rttMs)
        assertTrue(r.take(3).all { it.rttMs == null })
        // The rest of the list was never bothered.
        assertEquals(0, r.last().sent)
        assertTrue("${pings.get()} pings", pings.get() < 20)
    }

    @Test fun aSlowLinksAnswerStillCounts() {
        // Later than the wait for one round (1.2 s): it comes in during the second one.
        val slow = server(1_400)
        val r = probe().run(listOf(slow), quick = true)
        assertTrue("${r[0].rttMs}", r[0].rttMs!! in 1_300..2_600)
    }

    @Test fun theFullTestPingsEverythingAndKeepsTheOrder() {
        val list = listOf(server(60), server(null), server(5))
        val r = probe().run(list)
        assertEquals(list, r.map { it.endpoint })
        assertTrue(r[2].rttMs!! < r[0].rttMs!!)
        assertNull(r[1].rttMs)
        assertEquals(2, r[1].sent)
        assertEquals(3, r[0].sent)
    }

    @Test fun aroundARunningVpnItNeedsAndroidsPermission() {
        val good = server(5)
        assertNull(probe(protect = false).run(listOf(good), quick = true, insideVpn = true)[0].rttMs)
        assertEquals(0, pings.get())
        assertNotNull(probe().run(listOf(good), quick = true, insideVpn = true)[0].rttMs)
    }

    @Test fun stops() {
        val t = System.nanoTime()
        probe().run(List(30) { server(null) }, quick = true) { System.nanoTime() - t > 150_000_000 }
        assertTrue((System.nanoTime() - t) / 1_000_000 < 700)
    }

    @Test fun theSearchCoversEveryPortOnce() {
        val all = Defaults.SEARCH_ENDPOINTS
        assertEquals(all.size, all.toSet().size)
        assertTrue(all.all { EndpointProbe.parse(it) != null })
        // Every port WARP's WireGuard servers listen on; the ones most often open come first.
        assertEquals(18, all.map { it.substringAfterLast(':') }.toSet().size)
        assertEquals(Defaults.PROBE_ENDPOINTS, all.take(Defaults.PROBE_ENDPOINTS.size))
        // The one-by-one tries don't repeat an address or a port.
        val last = Defaults.WARP_ENDPOINTS
        assertEquals(last.size, last.map { it.substringBefore(':') }.toSet().size)
        assertEquals(last.size, last.map { it.substringAfter(':') }.toSet().size)
        assertFalse(last.any { it !in all })
    }
}
