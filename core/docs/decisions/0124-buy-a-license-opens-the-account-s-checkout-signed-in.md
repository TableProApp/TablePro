# 0124: Buy a License opens the account's checkout when signed in, and the core picks the page

- **Status**: Accepted; amends 0099 and 0113
- **Date**: 2026-12-09

## Context

[0099](0099-the-license-ask-and-purchase-links-come-from-the-core.md) put every purchase link in the core, and each one opened the pricing page. That page checks out a guest (`POST /v2/checkouts` without credentials), and the server gives a guest's order to the account of the email that paid, so a signed-in person who paid with another email got the plan on another account. The portal's `/buy` opens its checkout over Billing for the account signed in there, the link the server itself builds for a checkout that needs a sign-in.

The macOS app moved first (#4921, #4923): one label, Buy a License, everywhere it asks someone to buy; signed in to tablepro.app it opens the portal's `/buy` with the place in `utm_source` and, for a gate, the plan [0113](0113-a-gate-names-the-plan-the-server-s-catalog-says-unlocks-its-feature.md) names; signed out or on a company server, the pricing page; a hint says which. Linux and Windows still opened the pricing page from every link, and offered a signed-in Free account Upgrade… to `/billing`. Windows gates said Upgrade to <plan>. On 2026-12-09 the maintainer decided that Linux and Windows match the Mac, and that the checkout says which account it buys for and offers a switch when the browser is signed in to another one.

## Decision

- **The rule.** `support::purchase(status, server, referrer, plan)` gives a `Purchase`: its `PurchasePage` and its URL. Signed in (`AccountStatus::SignedIn`, not an offline file) to a server that is not a company's and whose portal is known, it is the portal's checkout, `<account origin>/buy?plan=<plan>&utm_source=<referrer code>&account=<account ID>`; otherwise the pricing page from `page_url`. A development stack sells through its own portal, as tablepro.app does.
- **The parameters.** `plan` only for a gate whose plan the catalog names (0113); with none the checkout opens Pro. `utm_source` is the referrer code the pricing page's `ref` carries. `account` is the entitlement's `sub`, the account the app is signed in as, left out while no entitlement names it. The portal compares it in the browser with its own account, says which account the checkout buys for, and offers Switch Account when they differ; it sends the value to no API and shows nothing about the account it names.
- **The account's answer.** `Account::purchase(referrer)` reads its status, server and catalog; `Purchase::signed_out(referrer)` serves an app whose account has not opened.
- **FFI.** `AccountService::purchase(SupportReferrerArg)` and `support_purchase_signed_out` return `PurchaseInfo { page: PurchasePageTag, url }`.
- **Each app words it.** The label is Buy a License in every place that asks someone to buy, gates included, with no plan in it and no ellipsis; the gate's title still names the plan. The hint is "Opens checkout for your account in your browser." for `Checkout` and "Opens the pricing page in your browser." for `Pricing`. Billing… stays for a plan someone pays for.

## Rationale

- **The portal for a signed-in account**: its checkout knows the account, which the pricing page does not.
- **`/buy`, not `/billing`**: it opens the checkout without a second click and keeps the place code, which Billing drops.
- **The rule in the core**, as 0099 put the links there: Linux and Windows read the same page and URL, and the core's tests pin them.
- **The account ID and nothing else**: the portal needs only to tell whether the browser's account is the app's; an email in a URL would land in browser history and server logs.

## Consequences

- Linux: the license ask's toast, Support TablePro, Preferences > Account and the share dialog's Pro tags open `AccountHandle::purchase`. A signed-in Free account's Upgrade… is Buy a License, and its tooltip, as the signed-out row's, is the hint. Amends [linux 0049](../../../linux/docs/decisions/0049-the-license-ask-stays-until-dismissed.md)'s links.
- Windows: the ask's teaching tip, Support TablePro, every gate, Settings > Account and the share sheet's Pro tags open `Workbench.Purchase`. Settings shows one Buy a license link, signed out or on Free, with the hint as its tooltip and help text; Upgrade... and `/billing` from Free are gone, and `LicenseAction.Upgrade` is folded into `Purchase`, so a gate no longer says Upgrade plan or Upgrade to <plan>. Windows keeps sentence case, "Buy a license", as its strings do. Supersedes [windows 0032](../../../windows/docs/decisions/0032-support-ask-from-the-core.md)'s Upgrade... and amends [windows 0023](../../../windows/docs/decisions/0023-license-ask-and-paid-feature-gate.md)'s gate action.
- macOS keeps the same rule in Swift, `LicensePurchase` in `SupportLinks.swift`, and adds `account` there, from the entitlement as the core reads it. Its views and their tests build the link from `AccountState`, a value with no account service behind it, so reading the core's rule means passing the service to every surface and test that builds one; it moves when they read the account service.
- 0113's "Upgrade to <plan>" is now Buy a License on every app.
- The portal checks out the browser's portal session; `account` only lets it warn when that is not the app's account, and the person can still buy for the browser's account.
