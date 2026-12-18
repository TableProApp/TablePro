# 0057: A crash writes one report and the next launch offers it

- **Status**: Accepted
- **Date**: 2026-12-17

## Context

The Windows app wrote every exception to one `crash.log` in its data folder: fatal crashes and caught errors alike. A person who filed a bug report had to find that file and pick the crash's lines out of it. The Linux app already writes a timestamped report per crash, keeps the newest 20 and shows a notice on the next launch with Show Report.

## Decision

- **A fatal crash writes one report file.** `CrashLog.WriteCrash` writes `crashes/crash-yyyyMMddTHHmmssZ-<pid>.txt` with the version, build, OS, architecture, time, process, and the exception's type, message and stack trace. Both WinUI's `UnhandledException` and the AppDomain's handler call it; a repeated call for the same exception is ignored. `crash.log` keeps `Note` and caught errors that the app carries on from. `TaskScheduler.UnobservedTaskException` is a caught error and writes no report.
- **Every write and every launch keeps at most the newest 20 reports.** `CrashReports.Write` prunes after it appends, and `CrashReports.TakeUnannounced` prunes through the same helper. Both delete the oldest reports past `Kept`, so a write never leaves more than 20 report files and a launch that finds too many also trims them. Deletion failures for individual reports are ignored so the write or launch succeeds.
- **The next launch offers the newest report once.** `CrashReports.TakeUnannounced` prunes the `crashes` folder, then returns the newest report when its name is later than the `announced` marker, which it writes. The primary window shows `CrashBar`, an InfoBar with Show Report, which reveals the report in File Explorer. The marker keeps the bar from returning on a later launch.
- **What the app cannot catch is no report.** A native crash, a kill from Task Manager or a power cut runs no managed handler, so only managed unhandled exceptions leave a report. The session's recovery covers the rest.

## Rationale

- One file per crash gives a bug report one file to attach, without the person choosing lines from a shared log.
- Naming the report by UTC time makes the newest the last name in ordinal order, as on Linux, so no file metadata decides it.
- The model owns naming, retention and the marker, so `TablePro.App.Model.Tests` runs on any machine without WinUI.

## Consequences

- The `crashes` folder holds at most 20 reports of at most one per crash.
- The `announced` marker holds the newest report name that was offered, and the bar does not show again for it.
- A crash in a release build writes the same report as a debug build, with `Build: release` or `debug`.
