package io.github.arpanz.splitwire.warp

import android.content.Context
import io.github.arpanz.splitwire.Defaults
import io.github.arpanz.splitwire.WarpActivity
import io.github.arpanz.splitwire.WarpIssue

/** What [WarpEngine.register] did: saved a device, or failed with a typed [issue] and the raw [detail] (log only). */
sealed interface RegisterResult {
    data object Ok : RegisterResult
    data class Failed(val issue: WarpIssue, val detail: String) : RegisterResult
}

/**
 * Why [WarpEngine.up] (or a search) failed, as a type; [detail] is the raw text for the log
 * and "Technical details". The Controller turns it into a [WarpIssue] ([issueOf]).
 */
data class UpError(val kind: Kind, val detail: String) {
    enum class Kind {
        /** No reply from Cloudflare on that address in time (blocked by address, most likely). */
        NO_REPLY,
        /** [WarpEngine.down] was called meanwhile. */
        STOPPED,
        /** Android refused the VPN, or the relay couldn't bypass the VPN. */
        OTHER_VPN,
        /** The tunnel closed while connecting (a race with the previous VPN, or another VPN took over). */
        TUNNEL_CLOSED,
        /** Android's VPN consent is missing. */
        NO_PERMISSION,
        /** No saved WARP device. */
        NOT_SET_UP,
        /** Android wouldn't start the VPN service: Splitwire wasn't on screen. */
        BACKGROUND,
        /** Anything else (WireGuard didn't load or start, bad settings). */
        INTERNAL,
    }
}

/**
 * Cloudflare WARP inside Splitwire, called by the Controller.
 * All functions block (call them off the main thread) and never throw (errors as results).
 */
interface WarpEngine {
    /** Saved registration (keys, addresses, peer key) exists. */
    fun isRegistered(): Boolean
    /** Endpoint to use ("ip:port"), saved from the last successful connect or search. */
    fun savedEndpoint(): String?
    /**
     * Registers a new WARP device with Cloudflare's client API and saves the result.
     * [overMobileData]: over the phone's mobile data even while Wi-Fi is connected (for a
     * Wi-Fi that blocks the API).
     */
    fun register(overMobileData: Boolean = false): RegisterResult
    /**
     * Brings the WireGuard tunnel up on [endpoint] (or the saved one, or the first candidate)
     * with [excludedApps] outside the tunnel (this app stays inside, so its checks go through WARP). Waits up to [timeoutSec] for a
     * handshake. Returns null on success, else why not; on failure the tunnel is down.
     */
    fun up(endpoint: String?, excludedApps: Set<String>, timeoutSec: Int = Defaults.SEARCH_TRY_SEC): UpError?
    fun down()
    fun isUp(): Boolean
    /** Seconds since the last handshake, null if none / down. */
    fun handshakeAgeSec(): Long?
    /**
     * Finds an endpoint that works here: pings the saved one and [Defaults.SEARCH_ENDPOINTS]
     * until one answers, connects through the fastest that did, and if none did, tries
     * [Defaults.WARP_ENDPOINTS] one by one. Leaves the winner up and saved.
     * [progress] gets each step as data ([WarpActivity.Testing], then [WarpActivity.Trying]).
     * Returns the endpoint or null.
     */
    fun findEndpoint(excludedApps: Set<String>, progress: (WarpActivity) -> Unit): String?
    /**
     * For a tunnel that is up but dead (no answers through it): pings the endpoints around it, and
     * if one answers, sends WARP's packets there. True if WARP then works again. The tunnel stays
     * up all the time, so nothing leaves the phone outside WARP, and if no endpoint answers it is
     * as it was, with WireGuard still trying.
     */
    fun heal(): Boolean = false
    /** Bytes received and sent by the tunnel, null if it is down. */
    fun traffic(): Pair<Long, Long>? = null
    /** Asks a server through the tunnel: true if anything at all came back. A few seconds at most. */
    fun answers(): Boolean = true
    /** Loads what the first start needs, so the start itself doesn't wait for it. */
    fun warm() {}
    /**
     * Pings [endpoints] with WireGuard handshakes and times the answers ([io.github.arpanz.splitwire.warp.EndpointProbe]).
     * Takes the tunnel down first (the caller brings it back); null if not registered or stopped.
     */
    fun probeEndpoints(endpoints: List<String>): List<ProbeResult>?
    /** The network WARP's packets to [endpoint] leave on now (Wi-Fi, mobile data, none). */
    fun networkPath(endpoint: String): NetPathInfo? = null
    /**
     * Called (on any thread) when a tunnel that [up]/[findEndpoint] reported as up goes down
     * without [down]: the user revoked the VPN or another VPN app took over. Null to clear.
     * Usually runs on the main thread: don't call blocking engine methods from it, post them.
     */
    fun setOnTunnelDown(listener: (() -> Unit)?) {}
    /**
     * Whether the user wants WARP on: [up], [findEndpoint] and [heal] ask it all the way through
     * and give up when it says no, also if that came just before they began.
     */
    fun setWanted(wanted: () -> Boolean) {}
    /** Why the last [findEndpoint] gave up before trying every endpoint (e.g. consent lost); null if it didn't. */
    fun lastSearchError(): UpError? = null

    companion object {
        fun create(context: Context): WarpEngine = WarpEngineImpl.get(context)
    }
}
