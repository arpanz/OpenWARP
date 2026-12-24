package io.github.arpanz.splitwire.warp

import org.junit.Assert.assertArrayEquals
import org.junit.Assert.assertEquals
import org.junit.Test
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.SocketTimeoutException

/** The relay between WireGuard and WARP, with both ends on this machine. */
class WarpRelayTest {
    private val local = InetAddress.getByName("127.0.0.1")
    private fun socket() = DatagramSocket(0, local).apply { soTimeout = 2_000 }
    private fun DatagramSocket.send(bytes: ByteArray, to: InetSocketAddress) = send(DatagramPacket(bytes, bytes.size, to))
    private fun DatagramSocket.get(): Pair<ByteArray, InetSocketAddress> {
        val p = DatagramPacket(ByteArray(256), 256)
        receive(p)
        return p.data.copyOf(p.length) to p.socketAddress as InetSocketAddress
    }

    @Test fun movesToAnotherAddressWhileWireGuardStaysConnected() {
        socket().use { wg -> socket().use { first -> socket().use { second ->
            val relay = WarpRelay(byteArrayOf(7, 8, 9), InetSocketAddress(local, first.localPort)) { true }
            relay.use {
                assertEquals(true, relay.start(wg.localPort))
                val port = InetSocketAddress(local, relay.port)
                // Out with the client id, back without it.
                wg.send(byteArrayOf(1, 0, 0, 0, 42), port)
                val (out, from) = first.get()
                assertArrayEquals(byteArrayOf(1, 7, 8, 9, 42), out)
                first.send(byteArrayOf(2, 7, 8, 9, 43), from)
                assertArrayEquals(byteArrayOf(2, 0, 0, 0, 43), wg.get().first)

                relay.target = InetSocketAddress(local, second.localPort)
                wg.send(byteArrayOf(1, 0, 0, 0, 44), port)
                val (moved, again) = second.get()
                assertArrayEquals(byteArrayOf(1, 7, 8, 9, 44), moved)
                second.send(byteArrayOf(2, 7, 8, 9, 45), again)
                assertArrayEquals(byteArrayOf(2, 0, 0, 0, 45), wg.get().first)

                // The address it left is no longer listened to.
                first.send(byteArrayOf(2, 7, 8, 9, 46), from)
                wg.soTimeout = 200
                assertEquals(null, try { wg.get() } catch (e: SocketTimeoutException) { null })
            }
        } } }
    }
}
