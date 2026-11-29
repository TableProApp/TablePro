# 0032: The support ask from the core, a teaching tip and Support TablePro

- **Status**: Accepted; supersedes the license ask and Referrers parts of [0023](0023-license-ask-and-paid-feature-gate.md)
- **Date**: 2026-11-29

## Context

[0023](0023-license-ask-and-paid-feature-gate.md) copied the macOS ask by hand: its schedule in `LicenseAsk`, a license test that read only the entitlement's licenses, the pricing link in `AccountSetup` and the gate referrer in `PlanFeatures`. The copies drifted. A customer signed in on a fourth device keeps no entitlement, so the app asked someone who had paid to buy. [Core 0083](../../../core/docs/decisions/0083-the-license-ask-and-purchase-links-come-from-the-core.md) puts the rules and the links in the core once. On 2026-11-29 the maintainer decided the ask is a request for support to everyone, drops "I use it personally" with no compatibility path, and shows no price.

0023's Consequences say "No call site is gated yet". That was stale before this ADR: [0029](0029-tablepro-sync.md) gates `service_sync` through `RequirePlanAsync` and the Sync pane's notice.

## Decision

- **The rules are the core's.** `Support` in the interop wraps the core's free functions: `RecordUse`, `AskIsDue`, `IsQuietMoment` and `QuietPeriod`; `Page` writes the pricing and sponsors links for a `SupportReferrer`, a gate's from its feature code; `LicensingGuide` is the guide's address. `LicenseAsk` in `TablePro.App.Model` only reads and writes `settings.json` through them. `AccountSetup.Pricing`, `AccountSetup.LicensingGuide` and `PlanFeatures.GateReferrer` are gone.
- **Has paid is the core's answer.** `AccountStatus.HasPaid` comes from the status the core builds: a license named by the entitlement, even lapsed, an account past its device limit, or a company server. `Workbench.HasPaid` replaces `HasLicense` and is null until the account has read its file.
- **Storage.** `usageDays`, `lastUsageDay` and `licenseAskDay` keep their names and shapes, so the previous release reads them. `licenseAskAnswer` and its enum are removed; an old file's answer is an unknown member that System.Text.Json skips. No value is ever added to an enum `settings.json` stores: the previous release's reader throws on an unknown name, and `JsonFile.Read` then starts it from every default.
- **A teaching tip, not an InfoBar.** The ask is a non-targeted `TeachingTip` with `IsLightDismissEnabled` off, placed bottom right, titled "You've used TablePro on {0:N0} different days" with one sentence under it, Buy a license as its action and Not now as its close button. Signed out, its content is "Already bought one? Sign in", which runs Settings' sign-in. It shows when 0023 said: the window in use, nothing busy, no dialog, the account restored. It is recorded as it shows, a license found closes it, and Help > Support TablePro closes it. Not now keeps nothing, since the recorded day already holds off the next ask.
- **Upgrade... for a signed-in Free account.** Settings > Account shows Upgrade... beside Buy a license when the account is signed in, its plan is read and it has not paid, and opens the account portal's `/billing`, as the macOS and Linux apps do.
- **Support TablePro in the Help menu.** A ContentDialog with the macOS Support window's words. To someone who has not paid: Buy a license, Sponsor on GitHub and Close. To someone who has: the thanks, Sponsor on GitHub and Close. Both links carry the `app-support` referrer.

## Rationale

- **The core's rules**, as core 0083 gives: one copy has Rust tests, and every app asks the same people on the same days. The tests in `TablePro.App.Model.Tests` call the core, as `KeymapTests` already does.
- **The InfoBar page excludes this ask.** [InfoBar](https://learn.microsoft.com/windows/apps/develop/ui/controls/infobar): "Do not use an InfoBar control ... for non-essential messages", and "For scenarios where a notification is a transient teaching moment, a TeachingTip is a better option." [Teaching tip](https://learn.microsoft.com/windows/apps/develop/ui/controls/dialogs-and-flyouts/teaching-tip): use it to "remind a user of nonessential options that would improve their experience". A tip has an action and a close button, which the ask now needs, and "Keep tips succinct" keeps its text to one sentence.
- **Light dismiss off**, since "No close button will appear on light-dismiss enabled tips", and Not now must be there to press.
- **A dialog for Support TablePro**, since it answers the user's own click, which 0023 already reasoned for a gated command.
- **The device limit counts as paid**: only an account with a license meets the limit, so asking it to buy asks a customer twice.
- **The portal for Upgrade...**: the checkout there knows the signed-in account, which the pricing page does not.

## Consequences

- The app still sends no usage data: no answer, no click and no count leaves the computer.
- A tip that cannot fit the window is closed by WinUI, and the ask is then spent for 90 days. TeachingTip raises no event when it opens, so the app cannot record the ask any later than it shows.
- Someone who answered I use it personally on the previous release is asked again 90 days after that ask.
- `TABLEPRO_LICENSE_ASK_QUIET_SECONDS` still shortens the wait for the UI tests; the shorter wait moves the launch back so the core's quiet rule still decides.

## Alternatives considered

- **Keep the InfoBar.** Its own page rules it out for this message.
- **Keep the answer and add Sign in to its enum.** The previous release would lose every setting reading the new name.
- **Upgrade... to the pricing page with the Settings referrer.** It counts the click on the site but sends a signed-in account to a checkout that does not know it.
