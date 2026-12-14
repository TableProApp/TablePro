# 0032: The support ask from the core, a teaching tip and Support TablePro

- **Status**: Accepted; supersedes the license ask and Referrers parts of [0023](0023-license-ask-and-paid-feature-gate.md); Upgrade... for a signed-in Free account and where a purchase link opens superseded by [core 0124](../../../core/docs/decisions/0124-buy-a-license-opens-the-account-s-checkout-signed-in.md)
- **Date**: 2026-11-29

## Context

[0023](0023-license-ask-and-paid-feature-gate.md) copied the macOS ask by hand: its schedule in `LicenseAsk`, a license test that read only the entitlement's licenses, the pricing link in `AccountSetup` and the gate referrer in `PlanFeatures`. The copies drifted. A customer signed in on a fourth device keeps no entitlement, so the app asked someone who had paid to buy. [Core 0099](../../../core/docs/decisions/0099-the-license-ask-and-purchase-links-come-from-the-core.md) puts the rules and the links in the core once. On 2026-11-29 the maintainer decided the ask is a request for support to everyone, drops "I use it personally" with no compatibility path, and shows no price. He then set the schedule and the moment that core 0099 records: the first ask on the 7th day of use once 10 queries have finished without an error, the second 14 days later after 5 more days of use, then every 90 days and at most 4 a year, each only right after a query finished without an error.

0023's Consequences say "No call site is gated yet". That was stale before this ADR: [0029](0029-tablepro-sync.md) gates `service_sync` through `RequirePlanAsync` and the Sync pane's notice.

## Decision

- **The rules are the core's.** `Support` in the interop wraps the core's free functions over one `SupportAskState`: `RecordedUse`, `RecordedQuery`, `RecordedAsk`, `AskIsDue`, `IsQuietMoment` and `Timing`; `Page` writes the pricing and sponsors links for a `SupportReferrer`, a gate's from its feature code; `LicensingGuide` is the guide's address. `LicenseAsk` in `TablePro.App.Model` only reads and writes `settings.json` through them. `AccountSetup.Pricing`, `AccountSetup.LicensingGuide` and `PlanFeatures.GateReferrer` are gone.
- **Has paid is the core's answer.** `AccountStatus.HasPaid` comes from the status the core builds: a license named by the entitlement, even lapsed, an account past its device limit, a signed-in account whose plan no refresh has read yet, or a company server. `Workbench.HasPaid` replaces `HasLicense` and is null until the account has read its file.
- **Storage.** `usageDays`, `lastUsageDay` and `licenseAskDay` keep their names and shapes, so the previous release reads them; `licenseAskDay` is the latest ask. `completedQueries`, `licenseAskDays` (oldest first, the last 4) and `usageDaysAtLastAsk` are new. A file with `licenseAskDay` and no `licenseAskDays` reads as one ask on that day. `licenseAskAnswer` and its enum are removed; an old file's answer is an unknown member that System.Text.Json skips. No value is ever added to an enum `settings.json` stores: the previous release's reader throws on an unknown name, and `JsonFile.Read` then starts it from every default.
- **A teaching tip, not an InfoBar.** The ask is a non-targeted `TeachingTip` with `IsLightDismissEnabled` off, placed bottom right, titled "You've used TablePro on {0:N0} different days" with one sentence under it, Buy a license as its action and Not now as its close button. Signed out, its content is "Already bought one? Sign in", which runs Settings' sign-in. It is recorded as it shows, a license found closes it, and Help > Support TablePro closes it. Not now keeps nothing, since the recorded day already holds off the next ask.
- **When it asks.** A query tab's run that finished without an error, not cancelled, failed or timed out, is counted where the workspace already learns a run ended (`RunEnded`), and tells the primary window. Two seconds later on the dispatcher, the core's quiet rule gets the time since launch, the time since the last input anywhere in the session (`GetLastInputInfo`) and whether any view is busy; then the core's schedule gets `HasPaid`, which must be known; then the window in use must be visible with no dialog open. A moment that is not quiet yet is looked at again up to three times, two seconds apart, and then waits for the next finished query. Nothing else asks: no timer, no activation. A day of use is still recorded at launch, on activation and when the day turns while a window is in use.
- **Upgrade... for a signed-in Free account.** Settings > Account shows Upgrade... beside Buy a license when the account is signed in, its plan is read and it has not paid, and opens the account portal's `/billing`, as the macOS and Linux apps do.
- **Support TablePro in the Help menu.** A ContentDialog with the macOS Support window's words. To someone who has not paid: Buy a license, Sponsor on GitHub and Close. To someone who has: the thanks, Sponsor on GitHub and Close. Both links carry the `app-support` referrer.
- **Support TablePro links (2026-12-14).** To someone `Workbench.HasPaid` says has not paid, never while it is null, the Connections page shows a Support TablePro link, and a workspace in front shows a Support TablePro button at the end of the title bar's right header, after the environment label, while the title bar is at least 1000 DIP wide. Each opens the same dialog, its links carrying `app-welcome` and `app-sidebar`, the code of the main window's standing link on every platform. The maintainer asked for standing places where a person without a license sees it, on every platform.

## Rationale

- **The core's rules**, as core 0099 gives: one copy has Rust tests, and every app asks the same people on the same days. The tests in `TablePro.App.Model.Tests` call the core, as `KeymapTests` already does.
- **The InfoBar page excludes this ask.** [InfoBar](https://learn.microsoft.com/windows/apps/develop/ui/controls/infobar): "Do not use an InfoBar control ... for non-essential messages", and "For scenarios where a notification is a transient teaching moment, a TeachingTip is a better option." [Teaching tip](https://learn.microsoft.com/windows/apps/develop/ui/controls/dialogs-and-flyouts/teaching-tip): use it to "remind a user of nonessential options that would improve their experience". A tip has an action and a close button, which the ask now needs, and "Keep tips succinct" keeps its text to one sentence.
- **Light dismiss off**, since "No close button will appear on light-dismiss enabled tips", and Not now must be there to press.
- **A dialog for Support TablePro**, since it answers the user's own click, which 0023 already reasoned for a gated command.
- **Right after a query.** A finished query is a natural break in the work it was asked for, and the pause after it keeps the tip from landing under someone's typing. Session-wide input is what Windows itself reads for idle, so a person typing in another app also holds it off.
- **The workspace's link in the title bar.** [0004](0004-app-shell.md) makes the title bar and the menu bar the band the macOS toolbar is, and a tab's command bar holds that tab's commands only.
- **The device limit counts as paid**: only an account with a license meets the limit, so asking it to buy asks a customer twice.
- **The portal for Upgrade...**: the checkout there knows the signed-in account, which the pricing page does not.

## Consequences

- The app still sends no usage data: no answer, no click and no count leaves the computer.
- A tip that cannot fit the window is closed by WinUI, and the ask still counts toward the schedule and the yearly cap. TeachingTip raises no event when it opens, so the app cannot record the ask any later than it shows.
- Someone the previous release asked, whatever they answered, is asked again as a second ask, 14 days after that one.
- Someone who only browses tables and never runs a query is never asked.
- `TABLEPRO_LICENSE_ASK_QUIET_SECONDS` shortens only the wait after launch, for the UI tests; once it has passed, the core still weighs the input and the busy views. The UI test runs a query on the sample database to see the tip.

## Alternatives considered

- **Keep the InfoBar.** Its own page rules it out for this message.
- **Keep the answer and add Sign in to its enum.** The previous release would lose every setting reading the new name.
- **Upgrade... to the pricing page with the Settings referrer.** It counts the click on the site but sends a signed-in account to a checkout that does not know it.
