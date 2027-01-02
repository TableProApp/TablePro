# Decisions for the Windows app

Each page here records one decision about the Windows app and why it was made. A decision for every app goes in [`core/docs/decisions/`](../../../core/docs/decisions/README.md). [The Linux README](../../../linux/docs/decisions/README.md) says how to write one.

## List

The Status line of each page says what later decisions changed.

| # | Decision |
|---|---|
| [0001](0001-toolchain-baseline.md) | Windows toolchain and build baseline |
| [0002](0002-sql-editor-control.md) | TablePro's own SQL editor control |
| [0003](0003-data-grid-control.md) | TablePro's own data grid control |
| [0004](0004-app-shell.md) | The app shell |
| [0005](0005-distribution.md) | Shipping the app |
| [0006](0006-editing-table-rows.md) | Editing a table's rows |
| [0007](0007-browsing-a-connection.md) | Filtering, structure, definitions, export and query history |
| [0008](0008-tablepro-account.md) | Signing in to the TablePro account |
| [0009](0009-share-links.md) | Share links |
| [0010](0010-data-masking.md) | Masking a shared result |
| [0011](0011-saved-queries-csv-import-and-connection-copies.md) | Saved queries, history pins, CSV import and connection copies |
| [0012](0012-catalog-operations-table-filters-and-export-progress.md) | Catalog operations, filters kept per table, filter by a cell and export progress |
| [0013](0013-row-details-column-layout-and-selection-summary.md) | Row details, table info, column layout, selection summary and connection URLs |
| [0014](0014-ai-assistant.md) | The AI assistant |
| [0015](0015-foreign-import-and-query-result-editing.md) | Importing from other apps and editing a query result |
| [0016](0016-live-server-tests.md) | Live-server tests on the Windows runner |
| [0017](0017-vim-mode.md) | Vim mode in the SQL editor |
| [0018](0018-links-files-notifications-type-editors-and-json.md) | Links, file types, notifications, type editors and JSON results |
| [0019](0019-mcp-server-and-command-line.md) | The MCP server, External clients and the tablepro command |
| [0020](0020-app-installer-updates.md) | Updates through App Installer files, a beta channel, and the app's own check |
| [0021](0021-localization.md) | Localizing the app |
| [0022](0022-the-mcp-server-starts-from-a-link.md) | The MCP server starts from a link |
| [0023](0023-license-ask-and-paid-feature-gate.md) | The license ask, the plan's features and the paid-feature gate |
| [0024](0024-wrapped-cells-and-uneven-rows.md) | Wrapped cells and rows of uneven height |
| [0025](0025-setup-guide-and-shortcut-presets.md) | The setup guide and shortcut presets |
| [0026](0026-setup-guide-hero-and-selectable-cards.md) | The setup guide's hero and selectable cards |
| [0027](0027-connection-projects.md) | Connection projects on the Connections page |
| [0028](0028-per-shortcut-rebinding.md) | Per-shortcut rebinding |
| [0029](0029-tablepro-sync.md) | TablePro Sync in Settings |
| [0030](0030-end-to-end-encryption.md) | End-to-end encryption in Settings |
| [0031](0031-team-library-and-team-keys.md) | Team Library saved queries and team keys |
| [0032](0032-support-ask-from-the-core.md) | The support ask from the core, a teaching tip and Support TablePro |
| [0033](0033-team-library-connections-and-local-credentials.md) | Team Library connections, team passwords and local credentials |
| [0034](0034-table-designer.md) | The table designer |
| [0035](0035-managed-policy.md) | Managed policy from the registry, and the policy and grace notices |
| [0036](0036-signing-in-to-a-company-server.md) | Signing in to a company server |
| [0037](0037-script-runs.md) | Run All as a script with an error policy |
| [0038](0038-export-database-and-import-sql-file.md) | Export database and Import SQL file |
| [0039](0039-copy-as-and-pasting-rows-in-the-grid.md) | Copy As and pasting rows in the grid |
| [0040](0040-truncate-and-drop-wait-for-save-the-structure-under-a-table-and-the-connect-timeout.md) | Truncate and Drop wait for Save, the structure under a table, and the connect timeout |
| [0041](0041-grid-find-and-highlight-rules.md) | Find in the grid and highlight rules |
| [0042](0042-past-queries-in-the-palette-and-sql-server-plans.md) | Past queries in the palette, and SQL Server's plans |
| [0043](0043-settings-sync.md) | Settings sync by category |
| [0044](0044-printing-the-recovery-key.md) | Printing the recovery key |
| [0045](0045-the-fingerprint-qr-code-on-your-words.md) | The fingerprint QR code on Your words |
| [0046](0046-reviewing-changes-that-wait-for-approval.md) | Reviewing changes that wait for approval |
| [0047](0047-grid-display-settings.md) | Grid display settings |
| [0048](0048-terminal-tabs.md) | Terminal tabs |
| [0049](0049-support-tablepro-on-the-connections-page-and-the-title-bar.md) | Support TablePro on the Connections page and the title bar |
| [0050](0050-maintenance-runs-at-once-its-statements-reviewed.md) | Maintenance runs at once, its statements reviewed |
| [0051](0051-server-processes-are-listed-and-acted-on-from-the-database-menu.md) | Server processes are listed and acted on from the Database menu |
| [0052](0052-server-variables-and-status-are-read-from-the-database-menu.md) | Server variables and status are read from the Database menu |
| [0053](0053-export-results-offers-json-lines.md) | Export results offers JSON Lines |
| [0054](0054-export-results-offers-csv-options.md) | Export results offers CSV options |
| [0055](0055-terminal-shell-integration.md) | Terminal shell integration |
| [0056](0056-snippets-with-tab-stops.md) | Snippets with tab stops |
| [0057](0057-a-crash-writes-one-report-and-the-next-launch-offers-it.md) | A crash writes one report and the next launch offers it |
| [0058](0058-the-million-row-cases-bounds-on-windows.md) | The million-row case's bounds on Windows |
| [0059](0059-dropping-a-schema-or-database-waits-for-save.md) | Dropping a schema or database waits for Save |
| [0060](0060-settings-has-pages-with-their-own-list.md) | Settings has pages with their own list |
| [0061](0061-the-store-updates-a-store-install.md) | The Microsoft Store updates a Store install |
| [0062](0062-usage-data.md) | Usage data through PostHog, on by default |
| [0063](0063-team-library-encryption-screens.md) | Team Library encryption screens |
| [0064](0064-moving-saved-queries.md) | Moving saved queries between My Queries and a team |
| [0065](0065-team-vaults-in-the-lists.md) | Team vaults in the lists |
| [0066](0066-a-page-for-each-vault.md) | A page for each vault |
| [0067](0067-a-vault-items-version-history.md) | A vault item's version history |
| [0068](0068-filter-presets-and-a-default-filter.md) | Filter presets and a default filter per table |
| [0069](0069-compare-schemas-writes-a-script.md) | Compare schemas writes a script and runs nothing |
| [0070](0070-editing-a-query-together.md) | Editing a query together |
