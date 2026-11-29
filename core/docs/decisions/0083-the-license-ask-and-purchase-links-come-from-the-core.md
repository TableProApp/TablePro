# 0083: The license ask and every purchase link come from the core

- **Status**: Accepted; amends 0016
- **Date**: 2026-11-29

## Context

TablePro is free for everyone, at work too, and the AGPL puts no condition on use, so a license is asked for, never required. The macOS app asks on the 30th day of use (#3922), and the Linux and Windows apps copied its rules by hand (linux 0038, windows 0023). The three copies drifted. macOS and Windows asked a customer to buy when the account was past its device limit, since a fourth device keeps no entitlement; Linux did not. The gate referrer was built from a Swift case name on macOS and from the feature code on Windows. The pricing link was written five times. Several purchase links reported no click.

In October 2026, 35 of 40 surveyed buyers said they bought to support the project, not for a feature. On 2026-11-29 the maintainer decided that the ask speaks to everyone as a request for support, that "I Use It Personally" goes on every platform with no compatibility path, and that the ask shows no price.

## Decision

`tablepro_account::support` holds who is asked, when, how an answer is named, and where every purchase or support link goes. It reads no clock and no file: each app passes today's local date and its stored values, keeps them in its own settings store, and draws the ask with its own control.

- **Who has paid.** `has_paid(status, server)` is true when the entitlement names a license, lapsed or offline included, when the last refresh met the device limit, when a signed-in account has no plan any check has read yet (a fourth device whose next check failed offline keeps no entitlement and no device limit), or on a company server, whose organization's license covers everyone on it. Only an account known to hold no license is asked. A development stack covers nobody, so a build against one asks as a release build does. The FFI carries it as `AccountStatusInfo.has_paid`, read with the rest of the status.
- **When.** `UsageDays::recorded` counts distinct local days. `ask_is_due` opens on day 30 and again 90 days after the last ask, never for someone who has paid. The day an ask shows is kept as it shows, so quitting while it shows still counts. `is_quiet_moment` waits out the first five minutes after launch and any work the person is waiting for.
- **Answers.** `buy`, `not_now` and `sign_in`, as usage data names them. No answer changes the wait.
- **Referrers.** `app-ask`, `app-support`, `app-sidebar`, `app-welcome`, `app-about`, `app-settings`, `app-share` and `app-gate-<feature code>`, the code's underscores as dashes. The site keeps the code with the order (`^app-[a-z0-9-]+$`), so a code never changes once shipped.
- **Links.** `page_url` builds the pricing page with `?ref=` before `#pricing`, where the site reads it, and the sponsors page with `metadata_campaign`, which GitHub Sponsors reports. `LICENSING_GUIDE` is the docs page.
- **FFI.** Free functions `usage_days_recorded`, `support_ask_is_due`, `support_ask_is_quiet`, `support_ask_quiet_period_seconds`, `support_ask_answer_code`, `support_referrer_code`, `support_page_url` and `licensing_guide_url`, with a day as `CalendarDay`, as 0058 serves its presets.

## Rationale

- **One copy, as 0010 and 0016 put shared rules.** The account crate already holds every input the rules read, and a rule here has Rust tests that every app runs.
- **State stays in each app.** The stored values keep their names and formats, so the previous release still reads them, and each app keeps its settings where it keeps the rest.
- **The gate referrer from the feature code.** 0016 gates by codes only, and an app knows no plan. `icloud_sync` now reads `app-gate-icloud-sync` where macOS sent `app-gate-i-cloud-sync`; nothing on the server reads the old one.

## Consequences

- Each app's ADR records its control: an `NSAlert` sheet on macOS, an `AdwToast` on Linux (0049) and a `TeachingTip` on Windows (0032). The iOS app shows no ask and no purchase link, as App Store Review Guidelines 3.1.1(a) and 3.1.3 require outside the US storefront.
- A purchase link in any app takes its URL and referrer from here, so a new surface adds a `Referrer` case and its test.
- A stored "personal" answer from an older build is ignored: the next ask waits 90 days from the last one.
