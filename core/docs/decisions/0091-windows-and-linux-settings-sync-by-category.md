# 0091: Windows and Linux settings sync by category

- **Status**: Accepted; amends 0061 (item 6); the approval of an AI provider and server address amended by 0114; highlight rules on the device amended by 0094
- **Date**: 2026-11-29

## Context

[0061](0061-the-records-crate-settles-six-record-rules-the-adrs-left-open.md), item 6, has no `windows_settings` or `linux_settings` category sync until an ADR names it, and leaves their registries empty. The engine already runs a settings kind through `SettingsAdapter` and the host's `HostSettings`, one record per category, merged by option or whole ([0044](0044-sync-through-one-service-run-by-us-or-on-premises.md), Settings and Conflict rules). The Mac's registry (`tablepro-records`, `settings/macos.rs`) names its categories, keeps its appearance mode, typography, MCP and sync settings on the device, and has the options that can send more to an AI provider wait for approval.

## Decision

- **One record kind per platform, as 0044 has it.** A category's options keep the platform's own names, so a Windows record crosses only to another Windows device and a Linux one to another Linux device.
- **What stays on the device.** In no record: the theme, the fonts, the window's size, the MCP server, the update channel and the last version run, the active project, the license ask's counters, the setup guide's seen flag and the sync settings themselves. A category a newer build writes is kept as it came, as 0066 has it.
- **Approval.** An AI provider and a compatible server's address wait for the person on each device (0061, item 2): they decide where the prompts and the key go. Keys stay in each device's own store.
- **Merge.** By option, except Windows' keyboard, which goes whole since a shortcut has to stay unique.

### Windows (`windows_settings`)

Options by `settings.json`'s camelCase names, in `settings/windows.rs`.

| Category | Merge | Options |
| --- | --- | --- |
| `general` | ByOption | `reopenSession`, `queryTimeoutSeconds`, `scriptErrorPolicy` |
| `appearance` | ByOption | `editorLightScheme`, `editorDarkScheme` (colour scheme ids) |
| `editor` | ByOption | `wordWrap`, `highlightCurrentStatement`, `codeFolding`, `vimMode` |
| `dataGrid` | ByOption | `nullDisplay`, `gridWrapText`, `gridRowHeight`, `gridDateFormat`, `gridAlternateRows`, `pageSize`, `rowLimit`, `countRowsIfEstimateLessThan`, `resultSetsKeptPerRun` |
| `history` | ByOption | `historyRetentionDays`, `historyMaxEntries` |
| `export` | ByOption | `csvDelimiter`, `csvQuote`, `csvLineBreak`, `csvDecimal`, `csvNullToEmpty`, `csvLineBreakToSpace`, `csvHeaderRow` |
| `notifications` | ByOption | `notifyLongWork`, `notifyAfterSeconds` |
| `keyboard` | Whole | `shortcutPreset`, `shortcutOverrides` (entries by command) |
| `ai` | ByOption | `aiProvider` and `compatibleAddress` (Approval, Always); `anthropicModel`, `openAIModel`, `compatibleModel` |

On the device: `theme`, `editorFontSize`, `editorFontFamily`, `gridFontFamily`, `gridFontSize`, `mcpServerEnabled`, `mcpServerPort`, `activeProjectId`, `updateChannel`, `lastLaunchedVersion`, `usageDays`, `lastUsageDay`, `licenseAskDay`, `licenseAskDays`, `usageDaysAtLastAsk`, `completedQueries`, `setupGuideSeen`, `sync`, `terminalEnabled`, `csvSanitizeFormulas`, `shareUsageData`, `usageDataNoticeSeen`. A Windows test fails when an option of `settings.json` is in neither list.

### Linux (`linux_settings`)

Options by their GSettings keys, in `settings/linux.rs`, which comes with the Linux adapter.

| Category | Merge | Options |
| --- | --- | --- |
| `general` | ByOption | `restore-session`, `query-timeout-secs`; `share-usage-data` (Approval, WhenOn, as the Mac's `shareAnalytics`) |
| `editor` | ByOption | `show-invisible-characters`, `vim-keybindings`, `style-scheme`, `shortcut-preset` |
| `dataGrid` | ByOption | `default-page-size`, `confirm-bulk-delete`, `show-alternate-rows`, `show-row-numbers`, `grid-row-height`, `row-copy-format`, `auto-show-inspector`, `default-sort`, `default-sort-direction`, `grid-wrap-text`, `date-format`, `null-display` |
| `history` | ByOption | `save-query-history`, `history-retention-days` |
| `export` | ByOption | `csv-delimiter`, `csv-quote`, `csv-line-break`, `csv-decimal`, `csv-null-to-empty`, `csv-line-break-to-space`, `csv-header-row` |
| `ai` | ByOption | `ai-provider` and `ai-compatible-url` (Approval, Always); `ai-inline-suggestions` (Approval, WhenOn: it sends the editor's text); `ai-anthropic-model`, `ai-openai-model`, `ai-compatible-model` |

On the device: `window-width`, `window-height`, `is-maximized`, `sidebar-width`, `use-system-font`, `custom-font`, `grid-use-system-font`, `grid-font`, `mcp-server-enabled`, `mcp-server-port`, `usage-days`, `last-usage-day`, `license-ask-day`, `last-seen-version`, `setup-guide-seen`, `connect-dialog-driver`, `active-project`, `csv-sanitize-formulas`. A Linux test fails when a schema key is in neither list.

## Rationale

- **The Mac's split.** The same kinds of settings stay on the device and wait for approval on every platform, so a person meets one rule.
- **Platform names.** A shared name would need one meaning and one range on every app; 0044 keeps each platform's settings apart until two of them share an option.

## Consequences

- Windows sends its settings as soon as its app registers the host; Linux's registry stays empty until its adapter lands.
- Column layouts and table filters stay on Windows and Linux devices; a category for them comes with its own ADR.
- An option added later adds a row here and in the platform's registry; each app's coverage test fails until it is in a category or on the device.
