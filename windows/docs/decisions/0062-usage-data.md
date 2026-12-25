# 0062: Usage data through PostHog, on by default

- **Status**: Accepted; amends [0023](0023-license-ask-and-paid-feature-gate.md), [0032](0032-support-ask-from-the-core.md) and [0035](0035-managed-policy.md)
- **Date**: 2026-12-25

## Context

The macOS and Linux apps share usage data by default and have a switch to turn it off ([Linux 0039](../../../linux/docs/decisions/0039-usage-data.md)). Windows sent nothing, so nobody could tell how many people open the app or how many reach a first query. On 2026-12-25 the maintainer decided that Windows does as the other two do. People who installed 0.1.x were told it sends no usage data.

## Decision

`UsageData` in `TablePro.App.Model` sends the events of the macOS app, under the same names, to the same PostHog project. It's on by default. **Settings > General > Privacy > Share usage data** turns it off.

- **The key.** The release workflow passes `-p:PostHogProjectKey`, which the project file keeps as assembly metadata. A build without it, which is every local and CI build, makes no `UsageData`, sends nothing and shows no Privacy section.
- **A bar says so.** The first launch of a build with a key shows a bar that says the app shares usage data, with a button to the switch. It comes back at each launch until the person closes it or uses the switch.
- **Managed policy.** `UsageDataAllowed=false`, or a policy the app can't read, turns it off and locks the switch.
- **The switch stays on this computer.** Settings sync doesn't carry it (core 0091).

## What is sent

| Event | When | Properties |
| --- | --- | --- |
| `app_opened` | Once a local day, 10 seconds after launch, then looked at each hour | `database_types`, `connection_count` of the open connections |
| `connection_attempted`, `connection_succeeded`, `first_query_executed` | Once per install | `database_type` |
| `feature_gate_shown` | A paid command's dialog, once per feature and launch | `feature`, `reason` |
| `upgrade_clicked` | Any purchase button or link | `source`, the core's referrer code |
| `support_ask_shown` | The license ask shows | None |
| `support_ask_answered` | One of its buttons | `answer`: `buy`, `not_now` or `sign_in` |
| `signed_in` | A sign-in in the browser finished | `method`: `interactive` |
| `signed_out` | The person's own sign-out | None |

- **Every event** also carries an ID, the time, the app version and the Windows version. PostHog sees the network address it comes from, which it uses for a rough location.
- **Who it's from.** `telemetry.json` keeps a random ID made at the first launch. Signed in to tablepro.app, events carry the account's ID instead. `$identify` ties the two together once a run, with the app version, the Windows version, the processor type and the display language. Once the account is gone, a new random ID starts. An account on a company server is never sent.
- **Never** a host name, a database name, a user name, a password, a query or a row.
- **Database types** have the macOS app's names. MariaDB runs on the MySQL driver and ScyllaDB on Cassandra's, so they go as `MySQL` and `Cassandra`.

## How it works

- **Sent once.** Each event is one request, sent as it's captured, with 5 seconds to finish. One that fails is lost. Quitting waits up to 2 seconds for what's still going out.
- **Off means off.** Turning the switch off drops everything that waits. Only a request already on its way can still arrive. What was dropped stays dropped when the switch is on again.
- **Firsts.** As on macOS, a first connection or query made while the switch is off still counts as the first, and is never sent.
- **Release checks.** The workflow starts the packages it built on runners, so it turns usage data off there by policy.

## Alternatives considered

- **In the shared core.** One implementation for every app is the better end state, but macOS and Linux each have their own and both work. Moving them is a change of its own.
- **PostHog's .NET package.** It's made for servers: it batches, and it asks for feature flags. We need one small request per event, and Native AOT with no reflection.
- **Asking first.** The maintainer chose the same default as the other apps. The bar is there because 0.1.x sent nothing.
