package io.github.arpanz.splitwire

/*
 * Everything the UI shows: one immutable [UiState] snapshot, published by [SplitwireApi.state].
 *
 * Splitwire on Android is Cloudflare WARP: all traffic (but excluded apps') -> WireGuard
 * (wireguard-android's GoBackend) -> a local relay that adds WARP's reserved header bytes ->
 * Cloudflare, on an endpoint that gets past IP blocks.
 */

sealed interface Phase {
    data object Off : Phase
    data object Starting : Phase
    data object Stopping : Phase
    data object On : Phase
    /**
     * Stopped after an error; the VPN is down, the phone goes direct. [detail] is the raw
     * technical text (log and "Technical details" only, never the main text).
     */
    data class Failed(val issue: WarpIssue, val detail: String? = null) : Phase
    /** Android needs the user's VPN consent first; the UI launches [android.net.VpnService.prepare]'s intent. */
    data object NeedsPermission : Phase
}

/**
 * What went wrong, as a typed value: the UI picks the words (strings.xml), so wording can
 * change without changing behaviour. Raw error text travels separately, as a detail.
 */
sealed interface WarpIssue {
    /** Setup couldn't reach Cloudflare (timed out, reset, no answer): this network blocks it. */
    data object SetupBlocked : WarpIssue
    /** "Set up over mobile data" found no mobile network. */
    data object MobileDataOff : WarpIssue
    /** Setup's DNS lookup failed: probably no internet at all. */
    data object NoInternet : WarpIssue
    /** "Set up over mobile data" got a mobile network, but it couldn't reach Cloudflare either. */
    data object MobileSetupFailed : WarpIssue
    /** Cloudflare answered setup with a non-2xx HTTP [code] (e.g. 429). */
    data class CloudflareRefused(val code: Int) : WarpIssue
    /** No reply on one address, where no search follows. */
    data object AddressBlocked : WarpIssue
    /** The quick address test got no answer at all. */
    data object NoneAnswered : WarpIssue
    /** The search tried every address and none connected. */
    data object AllBlocked : WarpIssue
    /** On, but no reply from Cloudflare for [NO_REPLY_SEC] or more (derived, not stored). */
    data object NoReplies : WarpIssue
    /**
     * WARP's packets can't leave this network right now: while on (derived from the path), or
     * when turning on without any network.
     */
    data class NoRoute(val detail: String) : WarpIssue
    /** Android refused the VPN, the tunnel closed under us, or protect() failed: another VPN app. */
    data object OtherVpn : WarpIssue
    /** Turned on (tile, shortcut) before WARP was set up. */
    data object NotSetUp : WarpIssue
    /** Android stopped WARP's start because Splitwire left the screen. */
    data object KeepOpen : WarpIssue
    /** The address picked from the list didn't connect; [wentBack]: WARP is on again on the previous one. */
    data class PickBlocked(val wentBack: Boolean) : WarpIssue
    /** The address test couldn't run. */
    data object TestFailed : WarpIssue
    /** Anything else (engine load/start errors, unexpected exceptions, setup answers that can't be read). */
    data class Internal(val detail: String) : WarpIssue

    companion object {
        /** WireGuard re-handshakes every 2 min; no reply for longer than this means WARP is stuck. */
        const val NO_REPLY_SEC = 180L
    }
}

/**
 * What the WARP card is busy with, as data: the UI writes the words (and the time left).
 */
sealed interface WarpActivity {
    /** "Agree and turn on" / "Set up over mobile data" is setting WARP up with Cloudflare. */
    data class SettingUp(val overMobileData: Boolean) : WarpActivity
    /** "Try other addresses" was tapped; the search hasn't started yet. */
    data object Looking : WarpActivity
    /** Pinging [count] addresses at once (the quick test, or the search's first phase). */
    data class Testing(val count: Int) : WarpActivity
    /** The search: trying address [i] (1-based) of [n], up to [perTrySec] seconds each. */
    data class Trying(val i: Int, val n: Int, val perTrySec: Int = Defaults.SEARCH_TRY_SEC) : WarpActivity
    /** Connecting through an address picked from the list. */
    data object TryingPicked : WarpActivity
}

/**
 * Time left in a search at try [i] of [n] ([perTrySec] each, the current try included), in
 * whole minutes rounded up; null when it's a minute or less ("Less than a minute left").
 */
fun searchMinutesLeft(i: Int, n: Int, perTrySec: Int): Int? {
    val sec = (n - i + 1).coerceAtLeast(0) * perTrySec
    return if (sec <= 60) null else (sec + 59) / 60
}

enum class Verdict { PASS, BLOCKED, UNREACHABLE }

/** Why a site didn't open, for its row's long-press (the row itself says only Open or Blocked). */
enum class SiteReason { NO_ANSWER, CONNECTION_CUT, NAME_NOT_FOUND, NO_CONNECTION, BAD_REPLY }

/** [detail] is the probe's raw text (log); [reason] is what the UI shows, null for an open site. */
data class SiteResult(val host: String, val verdict: Verdict, val detail: String, val reason: SiteReason? = null)

data class WarpState(
    /** A WARP device is registered (keys + config saved). */
    val registered: Boolean = false,
    /** The user accepted Cloudflare's terms in this app (required before registering). */
    val termsAccepted: Boolean = false,
    /** e.g. "188.114.97.1:854" — the endpoint in use or saved. */
    val endpoint: String? = null,
    /** What the WARP card is busy with (setup, test, search), null if nothing. */
    val activity: WarpActivity? = null,
    /** Shown in the WARP card after a setup or test failure (a failed start is [Phase.Failed] instead). */
    val issue: WarpIssue? = null,
    /** Raw technical text for [issue] ("Technical details" and the log only). */
    val issueDetail: String? = null,
    /** Last handshake age in seconds while WARP is on, null if none yet. */
    val handshakeAgeSec: Long? = null,
    /** The last "Test addresses" result; null before the first test. */
    val test: EndpointTest? = null,
    /** While on: the network WARP's packets leave on (null if not known yet). */
    val via: Via? = null,
    /** While on: why WARP's packets can't get out right now (no route on this network), else null. Raw text: technical details only. */
    val pathError: String? = null,
)

enum class Via { WIFI, MOBILE, ETHERNET, OTHER }

/** One row of the endpoint list: [rttMs] null = didn't answer. */
data class EndpointPing(val endpoint: String, val rttMs: Int?)

data class EndpointTest(
    /** Fastest first, one per address, at most [EndpointTest.ROWS]; the endpoint in use is always listed. */
    val rows: List<EndpointPing>,
    val answered: Int,
    val tried: Int,
    /** System.currentTimeMillis() of the test. */
    val at: Long,
) {
    companion object {
        const val ROWS = 6

        /**
         * The rows to show for ping [results] (endpoint to round trip in ms, null = silent):
         * the fastest port of each address (addresses can route to different data centres;
         * ports of one address only tell open from blocked), fastest first, and [current]
         * always among them, as the last row if it didn't make the cut.
         */
        fun rows(results: List<Pair<String, Int?>>, current: String?, max: Int = ROWS): List<EndpointPing> {
            val byAddress = results.filter { it.second != null }
                .sortedBy { it.second }
                .distinctBy { it.first.substringBeforeLast(':') }
                .map { EndpointPing(it.first, it.second) }
            val rows = byAddress.take(max).toMutableList()
            if (current != null && rows.none { it.endpoint == current }) {
                val mine = EndpointPing(current, results.firstOrNull { it.first == current }?.second)
                if (rows.size >= max) rows[rows.lastIndex] = mine else rows += mine
            }
            return rows
        }
    }
}

data class UiState(
    val phase: Phase = Phase.Off,
    /** A start/stop is in flight: the switch shows a spinner and is disabled. */
    val busy: Boolean = false,
    val results: List<SiteResult> = emptyList(),
    /** System.currentTimeMillis() of the last finished check. */
    val lastCheck: Long? = null,
    val checking: Boolean = false,
    val warp: WarpState = WarpState(),
    val sites: List<String> = Defaults.SITES,
    /** Package names that bypass the VPN entirely (e.g. banking apps). */
    val excludedApps: Set<String> = emptySet(),
    /** A newer release on GitHub that the user hasn't dismissed; null if none (or not checked). */
    val update: AppUpdate? = null,
    /** Check GitHub for a newer release (once a day, when the app opens). */
    val updateChecks: Boolean = true,
)

/** A newer Splitwire on GitHub: its version and the APK's download link. */
data class AppUpdate(val version: String, val url: String)

object Defaults {
    /**
     * A normal start waits this long for Cloudflare's first reply on the saved address (one round
     * trip on an open network), then looks for another address by itself.
     */
    const val START_WAIT_SEC = 4
    /** Each address the search connects through gets this long, and one picked from the list. */
    const val SEARCH_TRY_SEC = 8
    val SITES = listOf("store.steampowered.com", "steamcommunity.com", "epicgames.com", "gog.com", "discord.com", "www.reddit.com")
    /**
     * Connected through one by one when no address answers the ping (a network that drops a burst
     * of pings may still pass one connection). Known-good first (worked on the network Splitwire
     * was built on), then another address and another port each time.
     */
    val WARP_ENDPOINTS: List<String> = listOf("188.114.97.1:854", "188.114.98.1:500", "188.114.99.1:2408", "188.114.96.1:4500")

    /**
     * What "Test addresses" pings: every WARP address range Cloudflare serves (they can route to
     * different data centres, so their round trips differ), on the ports most often open.
     * Port by port, so pings sent one after another go to different addresses.
     */
    val PROBE_ENDPOINTS: List<String> = run {
        val ips = listOf(
            "188.114.97.1", "188.114.98.1", "188.114.96.1", "188.114.99.1",
            "162.159.192.1", "162.159.193.1", "162.159.195.1", "162.159.204.1",
        )
        val ports = listOf(854, 500, 2408, 1701)
        ports.flatMap { port -> ips.map { "$it:$port" } }
    }

    /**
     * What the search pings: [PROBE_ENDPOINTS], then WARP's own range on every other port its
     * WireGuard servers listen on. It stops soon after the first answer, so the later ones are
     * only pinged on a network that blocks the usual ports.
     */
    val SEARCH_ENDPOINTS: List<String> = run {
        val ips = listOf("188.114.97.1", "188.114.98.1", "188.114.99.1", "188.114.96.1")
        val ports = listOf(4500, 880, 894, 908, 939, 987, 1018, 1074, 2371, 3138, 4177, 5279, 7103, 8742)
        PROBE_ENDPOINTS + ports.flatMap { port -> ips.map { "$it:$port" } }
    }
}
