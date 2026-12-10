# 0113: A gate names the plan the server's catalog says unlocks its feature

- **Status**: Accepted; amends 0016 and 0099; the action a gate offers amended by [0124](0124-buy-a-license-opens-the-account-s-checkout-signed-in.md)
- **Date**: 2026-12-01

## Context

[0016](0016-tablepro-accounts.md) gates features by their codes, and the apps know no plan: tablepro-cloud's product.md sets which plan has which code in Polar's metadata, not in an app. So every gate said "<feature> needs a paid plan", and an account without the feature was offered Upgrade Plan.

In the 0.89.0-beta.4 E2E a Pro account read "Team Library needs a paid plan". Pro is a paid plan. Team Library and Team Catalog are in Team alone, and nothing told the person so.

GET /v2/pricing, public and unsigned, lists each plan on sale with the codes it unlocks (`plans[].features`); a renewal (`kind` renewal) unlocks none. On 2026-12-01 Pro had every code but `team_catalog` and `team_library`, and Team had all twelve.

## Decision

- While a sign-in with a current entitlement holds, the running account reads GET /v2/pricing, unsigned, on every server but a company's, once a run; a read that failed is tried again at the status's next change. Signed out, the app makes no call, as before. `PlanCatalog` keeps each license plan's codes.
- `Account::plan_for(code)` is the plan code of the plan that unlocks the code with the fewest codes, so a feature Pro has is never sold as Team. It is None on a company server, before the catalog is read, and for a code no plan unlocks. The FFI gives it as `AccountService::plan_for`, and the status listener fires once the catalog is read.
- A gate names that plan by the app's name for it: "<feature> needs a <plan> plan", and an account without the feature is offered Upgrade to <plan>. A plan the app has no name for is not named.
- With no plan to name, an account that has paid (`has_paid`, [0099](0099-the-license-ask-and-purchase-links-come-from-the-core.md)) reads "<feature> isn't included in your plan", never that it needs a paid plan; anyone else, signed out included, reads "<feature> needs a paid plan". A company server's gate is as it was.

## Rationale

- The catalog is where Polar's metadata reaches the apps. A table of plans in each app would go stale the day a feature moves between plans.
- The fewest codes picks the smaller plan without reading prices, which differ by cycle, seat count and region.

## Consequences

- One unsigned GET per launch, or per sign-in, to the server a signed-in account uses.
- Offline at launch, a paid account's gate says the feature is not in its plan until a refresh reads the catalog.
- Windows [0023](../../../windows/docs/decisions/0023-license-ask-and-paid-feature-gate.md)'s gate wording is amended. Linux shows Included or Not included, which names no plan.
