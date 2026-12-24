package io.github.arpanz.splitwire.warp

import android.util.Log
import java.net.DatagramPacket
import java.net.DatagramSocket
import java.net.InetAddress
import java.net.InetSocketAddress
import java.net.SocketTimeoutException
import java.security.SecureRandom
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong

/** One endpoint's result: [rttMs] is the fastest answer, null if it never answered. */
data class ProbeResult(val endpoint: String, val rttMs: Int?, val sent: Int, val answered: Int)

/**
 * "Pings" WARP endpoints with real WireGuard handshake initiations ([WgHandshake]) and times
 * Cloudflare's answers: an endpoint that answers is open on this network, and the time is its
 * round trip. Run it only while Splitwire's tunnel is down, or up but dead: the initiations use
 * the device's key, and a live session on that key could be disturbed by them.
 *
 * Kept gentle on purpose (the network's public address may be shared): one initiation per
 * endpoint every [GAP_MS], a single retry for the silent ones, two extra pings for the fastest.
 */
class EndpointProbe(
    private val privateKey: ByteArray,
    private val peerPublicKey: ByteArray,
    private val reserved: ByteArray?,
    /** Keeps the socket out of the VPN; false if Android refused. */
    private val protect: (DatagramSocket) -> Boolean = WarpRelay::protect,
) {
    private val ownPublicKey = WgHandshake.publicKey(privateKey)
    private val random = SecureRandom()

    private class Sent(val endpoint: Int, val to: InetSocketAddress, val atNanos: Long)
    private class Tally { @Volatile var sent = 0; @Volatile var answered = 0; @Volatile var bestNanos = Long.MAX_VALUE }

    /**
     * Probes [endpoints] ("ip:port"; IPv6 as "[ip]:port") and returns one result per endpoint,
     * in the same order. [stop] is checked between sends. Never throws.
     *
     * [quick]: to connect, not to compare: ends [GRACE_MS] after the first answer (an answer sent
     * for later that comes in meanwhile still counts). [insideVpn]: the VPN is up, so give up
     * (nothing sent) if Android won't let the socket around it.
     */
    fun run(endpoints: List<String>, quick: Boolean = false, insideVpn: Boolean = false, stop: () -> Boolean = { false }): List<ProbeResult> {
        val targets = endpoints.map { parse(it) }
        val tallies = endpoints.map { Tally() }
        val pending = ConcurrentHashMap<Int, Sent>()
        var lastStamp = 0L

        val socket = try {
            DatagramSocket().apply { soTimeout = 100 }
        } catch (e: Exception) {
            Log.w(TAG, "probe: no socket", e)
            return endpoints.map { ProbeResult(it, null, 0, 0) }
        }
        // Outside the VPN if one is up anyway (it shouldn't be); false without a VPN is fine.
        val outside = runCatching { protect(socket) }.getOrDefault(false)
        if (insideVpn && !outside) {
            Log.w(TAG, "probe: can't leave the VPN")
            socket.close()
            return endpoints.map { ProbeResult(it, null, 0, 0) }
        }
        /** System.nanoTime() of the first answer, 0 before it. */
        val firstAnswer = AtomicLong(0)
        fun enough() = quick && firstAnswer.get().let { it != 0L && System.nanoTime() - it >= GRACE_MS * 1_000_000 }

        val receiver = Thread({
            val buf = ByteArray(256)
            val packet = DatagramPacket(buf, buf.size)
            while (!socket.isClosed) {
                try {
                    packet.setLength(buf.size)
                    socket.receive(packet)
                    val now = System.nanoTime()
                    val index = WgHandshake.replyReceiver(buf, packet.length) ?: continue
                    val sent = pending[index] ?: continue
                    if (packet.socketAddress != sent.to) continue
                    if (buf[0] == WgHandshake.TYPE_RESPONSE && !WgHandshake.responseMacValid(buf, packet.length, ownPublicKey)) {
                        Log.w(TAG, "probe: bad MAC in a reply from ${sent.to}")
                        continue
                    }
                    pending.remove(index)
                    val t = tallies[sent.endpoint]
                    t.answered++
                    t.bestNanos = minOf(t.bestNanos, now - sent.atNanos)
                    firstAnswer.compareAndSet(0L, now)
                } catch (_: SocketTimeoutException) {
                } catch (e: Exception) {
                    if (!socket.isClosed) Log.d(TAG, "probe: receive: $e")
                }
            }
        }, "warp-probe").apply { isDaemon = true; start() }

        fun send(i: Int) {
            val to = targets[i] ?: return
            var index: Int
            do { index = random.nextInt() } while (pending.containsKey(index))
            // Strictly increasing, never ahead of the clock: Cloudflare keeps the newest timestamp per key.
            val stamp = maxOf(System.currentTimeMillis(), lastStamp + 1).also { lastStamp = it }
            val msg = WgHandshake.initiation(privateKey, peerPublicKey, index, reserved, timestamp = WgHandshake.tai64n(stamp))
            pending[index] = Sent(i, to, System.nanoTime())
            tallies[i].sent++
            try {
                socket.send(DatagramPacket(msg, msg.size, to))
            } catch (e: Exception) {
                pending.remove(index)
                Log.d(TAG, "probe: send to $to: $e")
            }
        }

        /** Sends to [which], then waits up to [waitMs] for each of them to answer this round. */
        fun round(which: List<Int>, waitMs: Long) {
            val before = which.associateWith { tallies[it].answered }
            for (i in which) {
                if (stop() || enough()) return
                send(i)
                Thread.sleep(GAP_MS)
            }
            val until = System.nanoTime() + waitMs * 1_000_000
            while (System.nanoTime() < until && !stop() && !enough()) {
                if (which.all { tallies[it].answered > before.getValue(it) }) break
                Thread.sleep(20)
            }
        }

        try {
            val all = endpoints.indices.filter { targets[it] != null }
            round(all, WAIT_MS)
            if (quick && firstAnswer.get() != 0L) return results(endpoints, tallies)
            round(all.filter { tallies[it].answered == 0 }, WAIT_MS)
            if (quick) return results(endpoints, tallies)
            // A couple more pings for the fastest, so one lucky or unlucky packet doesn't decide.
            val best = all.filter { tallies[it].answered > 0 }.sortedBy { tallies[it].bestNanos }.take(MAX_REPINGED)
            repeat(2) { if (best.isNotEmpty()) round(best, REPING_WAIT_MS) }
        } catch (e: InterruptedException) {
            Thread.currentThread().interrupt()
        } finally {
            socket.close()
            receiver.interrupt()
        }

        return results(endpoints, tallies)
    }

    private fun results(endpoints: List<String>, tallies: List<Tally>): List<ProbeResult> =
        endpoints.mapIndexed { i, e ->
            val t = tallies[i]
            val rtt = if (t.answered > 0) ((t.bestNanos + 500_000) / 1_000_000).toInt().coerceAtLeast(1) else null
            ProbeResult(e, rtt, t.sent, t.answered)
        }.also { results ->
            Log.i(TAG, "probe: " + results.filter { it.sent > 0 }.joinToString(" ") { "${it.endpoint}=${it.rttMs ?: "-"}" })
        }

    companion object {
        private const val TAG = "Splitwire/WARP"
        private const val GAP_MS = 40L
        /** How long a quick probe goes on after the first answer: a faster endpoint may be just behind it. */
        private const val GRACE_MS = 200L
        private const val WAIT_MS = 1_200L
        private const val REPING_WAIT_MS = 600L
        private const val MAX_REPINGED = 12

        /** "1.2.3.4:854" or "[2606:4700::1]:2408" to an address (IP literals only: no DNS). */
        fun parse(endpoint: String): InetSocketAddress? {
            val colon = endpoint.lastIndexOf(':')
            if (colon <= 0) return null
            val host = endpoint.substring(0, colon).removePrefix("[").removeSuffix("]")
            val port = endpoint.substring(colon + 1).toIntOrNull()?.takeIf { it in 1..65535 } ?: return null
            if (!host.all { it.isDigit() || it == '.' || it == ':' || it in 'a'..'f' || it in 'A'..'F' }) return null
            return try { InetSocketAddress(InetAddress.getByName(host), port) } catch (e: Exception) { null }
        }
    }
}
