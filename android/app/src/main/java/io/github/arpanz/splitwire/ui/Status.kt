package io.github.arpanz.splitwire.ui

import android.content.res.Resources
import androidx.annotation.ArrayRes
import androidx.annotation.StringRes
import io.github.arpanz.splitwire.Defaults
import io.github.arpanz.splitwire.Phase
import io.github.arpanz.splitwire.R
import io.github.arpanz.splitwire.SiteReason
import io.github.arpanz.splitwire.UiState
import io.github.arpanz.splitwire.Verdict
import io.github.arpanz.splitwire.WarpActivity
import io.github.arpanz.splitwire.WarpIssue
import io.github.arpanz.splitwire.searchMinutesLeft

/** What the status shield shows. */
enum class Look { OFF, BUSY, BRAND, GOOD, WARN, BAD }

val UiState.passCount: Int get() = results.count { it.verdict == Verdict.PASS }
val UiState.warpReady: Boolean get() = warp.termsAccepted && warp.registered

/** On, with a reply from Cloudflare in the last [WarpIssue.NO_REPLY_SEC]. */
val UiState.warpConnected: Boolean
    get() = phase == Phase.On && (warp.handshakeAgeSec ?: Long.MAX_VALUE) < WarpIssue.NO_REPLY_SEC

/** On, but Cloudflare's last reply is [WarpIssue.NO_REPLY_SEC] or older (not: no reply read yet). */
val UiState.warpNoReplies: Boolean
    get() = phase == Phase.On && (warp.handshakeAgeSec ?: return false) >= WarpIssue.NO_REPLY_SEC

/** The one problem the hero card shows: a failed start, or WARP on without replies. */
val UiState.heroIssue: WarpIssue?
    get() = when {
        phase is Phase.Failed -> phase.issue
        warpNoReplies -> WarpIssue.NoReplies
        else -> null
    }

/**
 * The problem the WARP card shows, if any: setup and test problems, and WARP on but unable to
 * reach the internet. Never while the hero shows a failure, so each failure shows once.
 */
val UiState.cardIssue: WarpIssue?
    get() = when {
        // A failed start shows in the hero; a setup problem still shows here before setup.
        phase is Phase.Failed && warp.registered -> null
        warp.activity != null -> null
        warp.issue != null -> warp.issue
        phase == Phase.On && warp.pathError != null -> WarpIssue.NoRoute(warp.pathError)
        else -> null
    }

/**
 * The bare "Try other addresses" link under the endpoint list: nothing answered the last test and
 * no card already offers the search. Never while on (the hero offers it when on without replies,
 * and a tap would tear down a working tunnel) or while the hero shows a failure.
 */
val UiState.offerSearchLink: Boolean
    get() = warp.activity == null && warp.test?.answered == 0 && cardIssue != WarpIssue.NoneAnswered &&
        phase !is Phase.Failed && phase != Phase.On

/** The raw text behind the hero's [issue], for "Technical details": only a failed start's own detail. */
fun UiState.heroDetail(issue: WarpIssue): String? =
    (phase as? Phase.Failed)?.takeIf { it.issue == issue }?.detail?.takeIf { it.isNotBlank() }

/** The raw text behind the WARP card's [issue]: the setup/test detail, or the route error. */
fun UiState.cardDetail(issue: WarpIssue): String? = when (issue) {
    is WarpIssue.NoRoute -> issue.detail
    else -> warp.issueDetail?.takeIf { warp.issue == issue }
}?.takeIf { it.isNotBlank() }

val UiState.look: Look
    get() = when (phase) {
        Phase.Off -> Look.OFF
        Phase.Stopping -> Look.OFF
        Phase.Starting -> Look.BUSY
        Phase.NeedsPermission -> Look.WARN
        is Phase.Failed -> Look.BAD
        Phase.On -> when {
            warpConnected -> Look.GOOD
            warpNoReplies -> Look.WARN
            else -> Look.BRAND
        }
    }

/** What a problem card's buttons do. */
enum class IssueAction { TRY_AGAIN, TRY_OTHER_ADDRESSES, MOBILE_DATA, OPEN_VPN_SETTINGS }

/**
 * A problem's words and buttons: [title], an optional [body] and numbered [steps], the
 * mobile-data [picture], and at most two buttons.
 */
data class IssueCopy(
    @StringRes val title: Int,
    @StringRes val body: Int? = null,
    @ArrayRes val steps: Int? = null,
    val picture: Boolean = false,
    val primary: IssueAction? = null,
    val secondary: IssueAction? = null,
)

/** The words and buttons for [issue]. [setup]: shown in WARP's first-time setup (no device yet). */
fun copyFor(issue: WarpIssue, setup: Boolean = false): IssueCopy = when (issue) {
    WarpIssue.SetupBlocked -> IssueCopy(
        R.string.issue_setup_blocked_title, R.string.issue_setup_blocked_body, R.array.steps_setup_blocked,
        picture = true, primary = IssueAction.MOBILE_DATA,
    )
    WarpIssue.MobileDataOff -> IssueCopy(
        R.string.issue_mobile_data_off_title, R.string.issue_mobile_data_off_body, R.array.steps_mobile_data_off,
        picture = true, primary = IssueAction.MOBILE_DATA, secondary = IssueAction.TRY_AGAIN,
    )
    WarpIssue.NoInternet -> IssueCopy(
        R.string.issue_no_internet_title, R.string.issue_no_internet_body,
        primary = IssueAction.TRY_AGAIN, secondary = IssueAction.MOBILE_DATA,
    )
    is WarpIssue.CloudflareRefused -> IssueCopy(
        R.string.issue_cloudflare_busy_title, R.string.issue_cloudflare_busy_body, primary = IssueAction.TRY_AGAIN,
    )
    // Mobile data failed too: try it again, or another network and Try again.
    WarpIssue.MobileSetupFailed -> IssueCopy(
        R.string.issue_mobile_setup_failed_title, R.string.issue_mobile_setup_failed_body,
        primary = IssueAction.MOBILE_DATA, secondary = IssueAction.TRY_AGAIN,
    )
    WarpIssue.AddressBlocked -> IssueCopy(
        R.string.issue_address_blocked_title, R.string.issue_address_blocked_body,
        primary = IssueAction.TRY_OTHER_ADDRESSES, secondary = IssueAction.TRY_AGAIN,
    )
    WarpIssue.NoneAnswered -> IssueCopy(
        R.string.issue_none_answered_title, R.string.issue_none_answered_body, primary = IssueAction.TRY_OTHER_ADDRESSES,
    )
    // "Try again" here runs the search again.
    WarpIssue.AllBlocked -> IssueCopy(
        R.string.issue_all_blocked_title, R.string.issue_all_blocked_body, primary = IssueAction.TRY_OTHER_ADDRESSES,
    )
    WarpIssue.NoReplies -> IssueCopy(
        R.string.issue_no_replies_title, R.string.issue_no_replies_body, primary = IssueAction.TRY_OTHER_ADDRESSES,
    )
    is WarpIssue.NoRoute -> IssueCopy(R.string.issue_no_route_title, R.string.issue_no_route_body)
    WarpIssue.OtherVpn -> IssueCopy(
        R.string.issue_other_vpn_title, R.string.issue_other_vpn_body, R.array.steps_other_vpn,
        primary = IssueAction.OPEN_VPN_SETTINGS, secondary = IssueAction.TRY_AGAIN,
    )
    WarpIssue.NotSetUp -> IssueCopy(R.string.issue_not_set_up_title, R.string.issue_not_set_up_body)
    WarpIssue.KeepOpen -> IssueCopy(
        R.string.issue_keep_open_title, R.string.issue_keep_open_body,
        primary = IssueAction.TRY_AGAIN, secondary = IssueAction.TRY_OTHER_ADDRESSES,
    )
    is WarpIssue.PickBlocked ->
        if (issue.wentBack) IssueCopy(R.string.issue_pick_blocked_title, R.string.issue_pick_blocked_body)
        else IssueCopy(R.string.issue_pick_blocked_title, R.string.issue_pick_blocked_both_body, primary = IssueAction.TRY_OTHER_ADDRESSES)
    WarpIssue.TestFailed -> IssueCopy(R.string.issue_test_failed_title)
    is WarpIssue.Internal ->
        if (setup) IssueCopy(R.string.issue_setup_other_title, R.string.issue_setup_other_body, primary = IssueAction.TRY_AGAIN)
        else IssueCopy(R.string.issue_internal_title, R.string.issue_internal_body, primary = IssueAction.TRY_AGAIN)
}

/** The button label for [action] ([IssueAction.TRY_OTHER_ADDRESSES] reads "Try again" after a full search). */
@StringRes
fun labelFor(action: IssueAction, issue: WarpIssue): Int = when (action) {
    IssueAction.TRY_AGAIN -> R.string.try_again
    IssueAction.TRY_OTHER_ADDRESSES -> if (issue == WarpIssue.AllBlocked) R.string.try_again else R.string.try_other_addresses
    IssueAction.MOBILE_DATA -> R.string.mobile_data_button
    IssueAction.OPEN_VPN_SETTINGS -> R.string.open_vpn_settings
}

/** Headline ("WARP is on"), or the hero problem's title. */
fun UiState.headline(res: Resources): String {
    heroIssue?.let { return res.getString(copyFor(it).title) }
    return res.getString(
        when (phase) {
            Phase.Off, is Phase.Failed -> R.string.headline_warp_off
            Phase.On -> R.string.headline_warp_on
            Phase.Starting -> R.string.headline_starting
            Phase.Stopping -> R.string.headline_stopping
            Phase.NeedsPermission -> R.string.headline_permission
        },
    )
}

fun UiState.subline(res: Resources): String {
    heroIssue?.let { issue -> copyFor(issue).body?.let { return res.getString(it) } }
    return when (phase) {
        Phase.Off, is Phase.Failed -> if (!warpReady) res.getString(R.string.sub_warp_setup) else res.getString(R.string.sub_off)
        Phase.Starting -> startingText(res)
        Phase.Stopping -> res.getString(R.string.sub_stopping)
        Phase.NeedsPermission -> res.getString(R.string.sub_permission)
        Phase.On -> if (warpConnected) res.getString(R.string.sub_warp_on) else res.getString(R.string.sub_warp_no_reply_yet)
    }
}

/** While turning on: the search's progress and time left, or the normal start's wait. */
fun UiState.startingText(res: Resources): String = when (val a = warp.activity) {
    is WarpActivity.Trying -> res.getString(R.string.search_trying, a.i, a.n, timeLeftText(res, a))
    is WarpActivity.Testing -> res.getString(R.string.warp_testing, a.count)
    WarpActivity.Looking -> res.getString(R.string.search_looking)
    WarpActivity.TryingPicked -> res.getString(R.string.sub_start_picked, Defaults.SEARCH_TRY_SEC)
    else -> res.getString(if (warp.endpoint != null) R.string.sub_start_saved else R.string.search_looking)
}

fun timeLeftText(res: Resources, t: WarpActivity.Trying): String {
    val minutes = searchMinutesLeft(t.i, t.n, t.perTrySec) ?: return res.getString(R.string.search_under_a_minute)
    return res.getQuantityString(R.plurals.search_minutes_left, minutes, minutes)
}

/** The search's share done, for a determinate bar; null while it isn't counting tries. */
val UiState.searchProgress: Float?
    get() = (warp.activity as? WarpActivity.Trying)?.let { (it.i.toFloat() / it.n).coerceIn(0f, 1f) }

/** Why a site didn't open, for its row's long-press. */
@StringRes
fun reasonText(reason: SiteReason): Int = when (reason) {
    SiteReason.NO_ANSWER -> R.string.reason_no_answer
    SiteReason.CONNECTION_CUT -> R.string.reason_connection_cut
    SiteReason.NAME_NOT_FOUND -> R.string.reason_name_not_found
    SiteReason.NO_CONNECTION -> R.string.reason_no_connection
    SiteReason.BAD_REPLY -> R.string.reason_bad_reply
}

fun agoText(res: Resources, then: Long, now: Long): String {
    val s = ((now - then) / 1000).coerceAtLeast(0)
    return when {
        s < 20 -> res.getString(R.string.just_now)
        s < 60 -> (s / 10 * 10).toInt().let { res.getQuantityString(R.plurals.seconds_ago, it, it) }
        s < 3600 -> res.getString(R.string.minutes_ago, (s / 60).toInt())
        else -> res.getString(R.string.hours_ago, (s / 3600).toInt())
    }
}

fun secondsText(res: Resources, sec: Long): String = when {
    sec < 60 -> res.getQuantityString(R.plurals.seconds_ago, sec.toInt(), sec.toInt())
    sec < 3600 -> res.getString(R.string.minutes_ago, (sec / 60).toInt())
    else -> res.getString(R.string.hours_ago, (sec / 3600).toInt())
}
