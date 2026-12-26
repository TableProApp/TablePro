# Decisions for the Linux app

Each page here records one decision about the Linux app and why it was made. It describes the day it was written, so the code and the other docs say how the app works now. A decision for every app goes in [`core/docs/decisions/`](../../../core/docs/decisions/README.md).

## Write a decision

1. Copy this into a new file, `NNNN-short-title.md`, with the number after the highest one. Never use a number twice.

   ```markdown
   # NNNN: Title

   - **Status**: Accepted
   - **Date**: YYYY-MM-DD

   ## Context

   What makes a decision necessary?

   ## Decision

   What did we choose?

   ## Consequences

   What does it cost, and what does it give us?

   ## Alternatives considered

   What else did we look at, and why not?
   ```

2. Leave out the alternatives if there were none. Aim for a page.
3. Point to a fact that lives elsewhere, such as a default or a branch name. Don't copy it.
4. Add the page to the list below.

## Change a decision

Write a new one that says what it replaces and why. In the old one, change only the Status line, such as `Superseded by 0031` or `Accepted; the key table amended by 0025`. Name a core decision as `core 0058`.

A decision marked `Proposed` has no code yet, so you can edit it.

## List

The Status line of each page says what later decisions changed.

| # | Decision |
|---|---|
| [0001](0001-no-plugin-system.md) | No plugin system; drivers are statically linked |
| [0002](0002-rust-gtk4-libadwaita.md) | Rust + GTK4 + libadwaita |
| [0003](0003-relm4-architecture.md) | Relm4 for app architecture (replaced by 0012) |
| [0004](0004-libsecret-secret-storage.md) | Secret storage through oo7 |
| [0005](0005-supply-chain-policy.md) | Supply-chain policy |
| [0006](0006-meson-cargo-build.md) | Meson drives Cargo |
| [0007](0007-gsettings-preferences.md) | Preferences and window geometry in GSettings |
| [0008](0008-flatpak-sandbox-permissions.md) | Flatpak sandbox permissions |
| [0009](0009-crypto-provider-and-sources.md) | One crypto provider, upstream sources and dependency bans |
| [0010](0010-ddl-plans-and-table-definitions.md) | DDL plans against table definitions |
| [0012](0012-window-per-session.md) | One window per connection session, built from gtk-rs subclasses |
| [0013](0013-openssh-client-transport.md) | SSH through the system OpenSSH client |
| [0014](0014-lossless-values-and-dialects.md) | Lossless values and engine dialects |
| [0015](0015-gnome-50-platform-floor.md) | GNOME 50 platform floor |
| [0016](0016-driver-contract-v2.md) | Driver contract v2 |
| [0017](0017-distribution-channels.md) | Distribution channels (replaced by 0018) |
| [0018](0018-ppa-copr-and-flathub-later.md) | A PPA and COPR first, Flathub later |
| [0019](0019-ssh-key-file-identities-only.md) | A chosen SSH key file limits the keys ssh offers (replaced by 0020) |
| [0020](0020-pin-only-a-key-file-the-agent-lacks.md) | Pin only a key file the agent does not hold |
| [0021](0021-engines-without-sql.md) | Engines without SQL keep the driver contract and say what they hold |
| [0022](0022-ai-assistant-and-mcp-server.md) | An AI assistant and a local MCP server |
| [0023](0023-loopback-relay-for-cql.md) | A loopback relay for the CQL client |
| [0024](0024-multi-cursor-on-text-marks.md) | Multiple cursors on text marks, in the app |
| [0025](0025-bundled-duckdb.md) | DuckDB built from the duckdb crate's bundled sources |
| [0026](0026-documents-in-the-table-tab.md) | Document collections open in the table tab, and their statements are shell calls |
| [0027](0027-one-data-grid.md) | One data grid on GtkColumnView, with rows and a focused cell |
| [0028](0028-sessions-share-a-window.md) | A window holds several sessions in one tab view |
| [0029](0029-images-decode-in-glycin.md) | Images from the database decode in glycin's sandbox |
| [0030](0030-a-database-is-a-session-of-its-own.md) | A query tab's database, and another database as a session of its own |
| [0031](0031-duckdb-2.md) | DuckDB 2.0, writing files DuckDB 1.x reads |
| [0032](0032-connection-list-tree.md) | The connection list is the library's tree in a list view |
| [0033](0033-no-compatibility-with-pre-release-states.md) | No compatibility with pre-release states |
| [0034](0034-dropping-a-database-the-window-holds.md) | Dropping a database the window holds open |
| [0035](0035-flatpak-local-database-sockets.md) | Flatpak access to local database sockets |
| [0036](0036-editing-query-results.md) | A query tab edits the one result of its run, through the table tab's save |
| [0037](0037-mysql-ca-bundle-removal-condition.md) | When the MySQL CA bundle goes |
| [0038](0038-account-page-and-license-ask.md) | Preferences > Account, the device limit dialog, offline files and the license ask |
| [0039](0039-usage-data.md) | Usage data through posthog-rs, on by default as on macOS |
| [0040](0040-copyright-file-from-the-source-tarballs.md) | The copyright file describes the source tarballs |
| [0041](0041-beta-repositories-and-release-packages.md) | Beta repositories, a Flatpak repository of our own, and packages on every GitHub release |
| [0042](0042-account-page-lists-this-platforms-features.md) | Preferences > Account lists only the features TablePro for Linux has |
| [0043](0043-a-tag-publishes-its-dry-run.md) | A tag publishes what its commit's dry run built |
| [0044](0044-pinned-row-numbers.md) | Row numbers share the grid’s scrolling and input |
| [0045](0045-command-line-and-connection-urls.md) | The tablepro command line and connection URLs |
| [0046](0046-share-links-and-the-tablepro-scheme.md) | Share links from the editor, its results and favorites, and the tablepro scheme |
| [0047](0047-wrapped-text-in-the-data-grid.md) | Wrapped text in the data grid, with the height owned by the cell |
| [0048](0048-flatpak-reads-other-apps-folders.md) | The Flatpak build reads the folders of the Flatpak apps it imports from |
| [0049](0049-the-license-ask-stays-until-dismissed.md) | The license ask follows the core, stays until dismissed, and Support TablePro is in the main menu |
| [0050](0050-snippets-move-into-keyword-saved-queries.md) | The SQL editor's snippets move into keyword saved queries |
| [0051](0051-company-server-sign-in-and-the-policy-file.md) | The Linux app signs in to a company server and reads the organization's policy file |
| [0052](0052-the-terminal-is-a-widget-of-our-own-on-libghostty-vt.md) | The terminal is a widget of our own on libghostty-vt |
| [0053](0053-the-flatpak-may-start-the-terminal-s-programs-on-the-host.md) | The Flatpak may start the terminal's programs on the host |
| [0054](0054-the-terminal-sends-committed-text-as-text-and-a-click-selects-nothing.md) | The terminal sends committed text as text, and a click selects nothing |
| [0055](0055-the-terminal-opens-links-and-draws-right-to-left-rows-and-box-glyphs-itself.md) | The terminal opens links, and draws right-to-left rows and box glyphs itself |
| [0056](0056-the-deb-and-rpm-take-zig-from-a-zig0-17-package-of-our-own.md) | The .deb and .rpm take Zig from a zig0.17 package of our own |
| [0057](0057-support-tablepro-on-the-welcome-page-and-the-sidebar-header.md) | Support TablePro on the welcome page and the sidebar header |
| [0058](0058-the-terminal-takes-a-program-s-copies-and-notifications-and-jumps-between-prompts.md) | The terminal takes a program's copies and notifications, and jumps between prompts |
| [0059](0059-drops-and-truncates-wait-for-save.md) | Drops and truncates wait for Save |
| [0060](0060-a-servers-databases-are-listed-under-its-connection.md) | A server's databases are listed under its connection |

0011 was never used.
