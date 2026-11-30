# 0036: Signing in to a company server

- **Status**: Accepted; amends [0008](0008-tablepro-account.md); the managed values amended by 0035
- **Date**: 2026-11-29

## Context

An organization can run its own TablePro server and have its people sign in there ([core 0044](../../../core/docs/decisions/0044-sync-through-one-service-run-by-us-or-on-premises.md), App configuration). The core already resolves the server from the managed values and the person's choice, runs RFC 9728 and OpenID Connect discovery, checks the server's license and keeps the choice beside the account file. [0008](0008-tablepro-account.md) had a Release build sign in to tablepro.app only: a company server was reachable from a Debug build's development stack alone. The macOS app's Use a Company Server and its Server section are the reference.

## Decision

- **Interop.** `TableProAccount.Server` is the core's `ServerInfo`: the API origin, the account origin once discovery ran, the host, and whether it is tablepro.app, managed by the organization and open to others. `ChooseServerAsync(apiOrigin)` hands an origin to the core's `choose_server`; `License` is the company server's license as this app verified it. Each is read again after a status change, since a choice changes the status.
- **The address.** `CompanyServerAddress` in `TablePro.App.Model` ports the macOS app's parse: a host alone gets https, plain http only for this computer (localhost, `*.localhost`, 127.0.0.0/8 and ::1), and no user, path, query or fragment. It only enables Continue; the core checks the address again, and a Release core refuses plain http everywhere.
- **What shows.** `AccountServerPanel` turns the server, the stage and the license into the page: a company server named by its host on the account card and in a Server card, with Managed by your organization where the organization named it, and its license with seats and end date. A development stack reads as TablePro's own, as on the Mac. Another server is offered only while signed out and only where the core says others are allowed: Use a company server... on tablepro.app, Use TablePro's server instead on a company server, which names tablepro.app's origin rather than null, since null takes the organization's server.
- **The dialog.** Use a company server... opens a ContentDialog with the address field and Continue, which runs the core's check and discovery and stays open with the error on a refusal. Once the core took the server, the browser sign-in starts there.
- **The portal.** `Workbench.Portal` follows the server's account origin, its API origin until discovery ran, so Manage account, Manage shared links and a team's page open the company's account service.
- **Words.** The company-server codes say what to do, in the macOS app's words: enter an https address, check the address with the administrator, ask the administrator about the license.

## Rationale

- **The core decides the server.** The managed values, the choice file and discovery are the core's; the app reads `ServerInfo` and never computes whether another server is allowed. Once the Windows policy reaches the core, the page follows with no change here.
- **Signed out only.** Leaving the server signed in to signs out of it, which skips Sign Out's questions about Team Library edits and the key erase; so a choice waits for Sign out.
- **A ContentDialog.** One field and one action the person must finish before signing in, as the Windows guidance keeps dialogs for.

## Consequences

- A company server's people see no plan and no Buy link; their features come from the server's license.
- The pricing links in license notices elsewhere still name tablepro.app.
- Windows passes no managed values yet, so every Release build may choose; the organization's policy arrives through the core's `ManagedPolicyArg` without a change to this page.
- The UI tests run signed out on tablepro.app: they open Use a company server..., check when Continue is enabled and that a server that does not answer keeps the dialog open with its error and no choice kept. Choosing a server and keeping it for the next launch is covered by the interop tests against a stub server's discovery; a real sign-in against a company server is checked by hand on a Windows VM.
