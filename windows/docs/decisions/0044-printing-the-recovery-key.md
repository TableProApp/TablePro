# 0044: Printing the recovery key

- **Status**: Accepted; supersedes the No print part of [0030](0030-end-to-end-encryption.md)
- **Date**: 2026-11-29

## Context

[Core 0056](../../../core/docs/decisions/0056-end-to-end-keys-per-account-and-device.md) has the person keep the recovery key in a password manager or on paper. The macOS app's recovery key sheet has Print... beside Copy. [0030](0030-end-to-end-encryption.md) left it out, since the app had no print path. The Windows App SDK prints a XAML page through `PrintManagerInterop` and `Microsoft.UI.Xaml.Printing.PrintDocument` for a desktop window.

## Decision

- **Where.** Print... sits beside Copy where a new recovery key first shows, at set-up and on Replace, as on the Mac. It shows only where `PrintManager.IsSupported()` is true.
- **How.** The button registers the window's `PrintTaskRequested` and opens the Windows print dialog with `ShowPrintUIForWindowAsync`. The document is one page built for the printer's page size: the title, the date, the 14 groups numbered as the dialog shows them and the Mac's note on keeping the page safe, black on white whatever the app's theme.
- **One job at a time.** Windows may still send a job's pages after its dialog closed, so Print stays off until `PrintTask.Completed`. The job then unregisters and drops the page, so the groups stay in memory only that long; a dialog that never opened ends the job at once.
- **A failure** to open the dialog says so beside the buttons, as a failed copy does.

## Consequences

- A printer driver or a print-to-file target sees the key, as on the Mac; the dialog's message already says where to keep it.
- The UI tests run signed out and never reach the recovery key, so the print path is checked by hand on a Windows VM.
