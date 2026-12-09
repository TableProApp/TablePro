# 0125: A setup guide numbers the path taken and offers the sample first

- **Status**: Accepted; amends 0057
- **Date**: 2026-12-09

## Context

[0057](0057-a-setup-guide-shows-on-an-empty-library.md) gave every app one step order and fixed numbers: "Steps keep fixed numbers, and the total is the last page the run can reach." On macOS a person who picks the sample on the first page goes from "Step 1 of 6" to "Step 4 of 6", past two pages they never see. 0057 also left the choice the first page selects, when the launch probe finds no other app, to each app; the macOS app selected a new connection and listed the sample last of three.

A walk through the macOS app as a beginner on 2026-12-09 found the sample the fastest way to see data: one click, against seven steps for a new SQLite file and ten for a server. The maintainer decided the same day that the sample is offered first when there is nothing to import, and that step numbers follow the path taken.

## Decision

The guide numbers each page by its place in the path the current choice leads through, and lists the sample first on `origin`, selected while nothing is found to import.

- The path is `origin`, then `import` and `firstConnection` only after the other-app choice, then `options`, then the optional pages an app has. A page's number is its place in that path and the total is the path's length, so the sample runs "Step 1 of 2", "Step 2 of 2" on a Mac with no optional page.
- On `origin` the path follows the choice selected, so the total changes as the selection moves.
- An optional page counts while the run can reach it, as 0057 says (macOS: `signIn` while signed out, `usageData` while policy allows usage data). A page the run is on, or has passed and can go back to, keeps its place, so signing in on `signIn` renumbers nothing until Back goes past that page.
- `origin` lists the sample first, then a new connection, then the other-app choice. With no other app found, `origin` selects the sample; a probe that finds one in time selects the other-app choice, as 0057 says. Selecting records nothing: the choice is recorded by the primary, Skip on `origin` still opens nothing, and the sample stays optional.
- This replaces 0057's sentence on fixed numbers. The rest of 0057's Steps stands.

## Rationale

- **A number that skips reads as a page missed.** A count is there to say how far the person has to go; on the sample path the fixed count said six pages for a run of two.
- **The sample needs no server, no file and no account.** A beginner who has nothing to import has nothing else to start from, and it is the one choice that shows data at once. HIG Onboarding asks for onboarding that is "fast, fun, and optional", so it is selected, never forced: nothing runs until the person continues.
- **An app found still comes first in what is selected.** Someone with connections in another app wants those, and 0057's probe rule already handles them.

## Consequences

- The macOS app follows this in #PRNUM: `SetupGuideModel.path`, `position(of:)` and `stepCount`, and its origin tiles in this order.
- The Linux app (`linux/crates/app/src/ui/setup_guide/hero.rs`, a fixed `STEPS`) and the Windows app (`SetupView.xaml.cs`, `StepCount`) keep fixed numbers until each follows this rule in its own change, as do their origin choices and default.
- The iOS app shows no step numbers and selects nothing on its origin page; it lists the sample first when it next changes that page.

## Alternatives considered

- **Keep fixed numbers.** Each page keeps one number across runs, but the sample path still jumps from 1 to 4.
- **No numbers.** The guide has optional pages that a count announces, and VoiceOver reads the count with each title.
- **Order the tiles by what the probe found.** The probe answers after the window shows, up to its time limit, so the tiles would move under the pointer.
