# 0049: The license ask follows the core, stays until dismissed, and Support TablePro is in the main menu

- **Status**: Accepted; where Buy a License opens and the Free account's Upgrade… amended by [core 0124](../../../core/docs/decisions/0124-buy-a-license-opens-the-account-s-checkout-signed-in.md); the welcome page's link and the sidebar header's heart amended by [0057](0057-support-tablepro-on-the-welcome-page-and-the-sidebar-header.md)
- **Date**: 2026-11-29

## Context

[ADR 0038](0038-account-page-and-license-ask.md) built the license ask with rules written in the app: day 30, then every 90 days, never once an entitlement names a license or the account is past its device limit, a five-minute quiet period. Its toast took libadwaita's default timeout, so it went after 5 seconds, and [ADR 0039](0039-usage-data.md) sent only `buy`, since "a toast that goes on its own is no answer". The macOS and Windows apps wrote the same rules again, and the three drifted: macOS and Windows asked a customer past the device limit to buy, and macOS freed a company server's people where Linux did not. [Core ADR 0099](../../../core/docs/decisions/0099-the-license-ask-and-purchase-links-come-from-the-core.md) moves the rules and every purchase link into `tablepro_account::support`, and the maintainer decided on 2026-11-29 that the ask is a request for support to everyone, with no price and no I Use It Personally. On 2026-11-30 he moved the first ask to the first week of real use and tied the moment to a query that just worked.

A 5-second toast spends the 90 days whether or not anyone read it. Thunderbird found that a short, easily missed appeal is not seen: its users answered "what appeal?" ([LWN, GUADEC 2024](https://lwn.net/Articles/982610/)). libadwaita documents the remedy: "If timeout is 0, the toast is displayed indefinitely until manually dismissed" ([AdwToast:timeout](https://gnome.pages.gitlab.gnome.org/libadwaita/doc/1.9/property.Toast.timeout.html)). The HIG still calls a toast "user dismissible", and it still forbids a dialog that pops up unprompted.

## Decision

The app takes the ask's schedule, its day count, its quiet moment, who has paid, its answers and every pricing, sponsor and licensing link from `tablepro_account::support`; the toast says "If TablePro saves you time, please buy a license" with Buy a License and stays until dismissed; and the primary menu's Support TablePro opens an `AdwAlertDialog` with the request.

## How it works

- **Storage.** GSettings keeps `usage-days`, `last-usage-day` and `license-ask-day` as before, so the previous release counts on from the same days, and adds `completed-queries`, `license-ask-days` (the last four asks, oldest first) and `license-ask-usage-days`. `crates/app/src/services/license_ask.rs` reads them as the core's `SupportAskState` and writes back only what changed. `license-ask-day` always holds the latest ask, and a day there later than the list's last, which an older release wrote, counts as an ask.
- **Schedule.** The core's: the 7th day of use once 10 queries finished without an error, then 14 days later after 5 more days of use, then every 90 days, at most 4 in a year.
- **Moment.** Only right after a query finished without an error, which the window hears from its workspace's `work-completed`, the signal its notifications read. The app counts the query and, 2 seconds later, asks the core's `is_quiet_moment` with the time since launch, 2 minutes at least, the time since the last key press or click in that window, and whether any tab is loading. A capture-phase `EventControllerKey` and `GestureClick` on the `SessionWindow` note the input and claim nothing. Not quiet yet, it looks again 2 seconds later, three times in all, then waits for the next query. Then `is_due`, then the window must be the active one with no dialog over it. A window taking the focus only counts the day.
- **Who has paid.** `AccountHandle::has_paid` is `support::has_paid` over the status and the account's server: a license in the entitlement, lapsed or offline included, the device limit, or a company server. A development stack covers nobody, so a build with `-Ddev_account_url` asks as a release does. Until the account has restored its sign-in, which the status's first change marks, and whenever the account could not start, the answer is unknown and nothing asks. A license that arrives while the ask shows, from a sign-in in Preferences or a refresh, takes the ask down from every window with no answer, and it is not said on the next page: the listener that already follows the account for the usage data (`follow_account`) tells the application.
- **Answers.** Buy a License sends `support_ask_answered` with `buy` and `upgrade_clicked` with `app-ask`, as before. Closing the toast sends `not_now`, the core's code. libadwaita dismisses a toast after its button too, and an overlay that goes away dismisses what it holds, so the `dismissed` that follows Buy sends nothing, and a page change, a teardown or the window closing withdraws the toast before its overlay goes.
- **Later toasts first.** An overlay shows a normal toast only once the one shown goes, so a toast with no timeout would hold back every toast of its page. Every toast for a page's overlay goes through `SessionWindow::add_toast_to`: the window's own, and through `crate::ui::add_page_toast` the workspace's, a tab's, an editor's Undo, an export's and the picker's. While the ask is on that overlay, it gives the toast `ToastPriority::High`, which shows it at once and brings the ask back after. A dialog's or a JSON view's own overlay never holds the ask and takes its toasts directly.
- **Support TablePro.** An item in the primary menu runs `app.support`, which presents an `AdwAlertDialog` on the active window: a response to a deliberate click, which the HIG allows. To someone who has not paid it says that licenses are the whole business model and asks, with Close, Sponsor on GitHub and Buy a License; to someone who has, it thanks them, with Close and Sponsor on GitHub. Buy opens the pricing page with `app-support` and sends `upgrade_clicked` with it; Sponsor opens GitHub Sponsors with the same code.
- **Other links.** Preferences > Account and the share dialog's Pro tags build their pricing links from `page_url` with `app-settings` and `app-share`, and the guide from `LICENSING_GUIDE`. A Pro tag now sends `upgrade_clicked` with `app-share`, as every other purchase link does.
- **Metainfo.** `<url type="donation">https://tablepro.app/#pricing</url>`, so software centres show a way to pay for TablePro beside its home page.

## Consequences

- ADR 0038's license ask is superseded: the rules are the core's, the toast's copy and timeout changed, and ADR 0038's "a toast that goes on its own asks less than a sheet that waits for an answer" no longer holds. Its reason for a toast over a sheet, the HIG's rule on dialogs, still does.
- ADR 0039's `support_ask_answered` sends `buy` or `not_now`, and `upgrade_clicked` gains `app-support` and `app-share`.
- A person who never closes the toast sends no answer; it stays on the window it was said on and on the pages that window shows next, until they close it or quit.
- The day count no longer appears in the ask, so the title is one short sentence, as the HIG asks of a toast.

## Alternatives considered

- **Keep the 5-second default.** The ask would keep spending 90 days on toasts nobody saw.
- **A launch timer and a window taking the focus as the moment**, as ADR 0038 had. Neither follows the person's work; the pause after a query that worked is a natural break in it.
- **An `AdwAlertDialog` for the ask.** A dialog nobody asked for, which the HIG forbids; the dialog is kept for the menu item, which someone chooses.
- **An `AdwBanner`.** The HIG keeps banners for a persistent state, and an ask is an event.
- **Show the ask only when the overlay is empty.** It would wait on every short toast, and a toast said after it would still queue behind it.
