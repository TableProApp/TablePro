# Decisions for the shared core

Each page here records one decision about the shared core and why it was made. They hold for every app. A decision that only one app makes goes in that app's folder, such as [`linux/docs/decisions/`](../../../linux/docs/decisions/README.md), whose README says how to write one.

## List

The Status line of each page says what later decisions changed.

| # | Decision |
|---|---|
| [0001](0001-shared-core.md) | One shared Rust core, a native UI per platform |
| [0002](0002-uniffi-bindings.md) | One UniFFI API for Swift and C#, with a C ABI beside it |
| [0003](0003-result-windows-for-native-grids.md) | The core owns the result set, and a native grid pulls windows of text |
| [0004](0004-driver-plugin-abi.md) | Downloadable drivers over a small C ABI of our own |
| [0005](0005-sql-server-transport.md) | SQL Server on tiberius everywhere, with Kerberos added and ODBC as a Windows option |
| [0006](0006-connection-library.md) | The connection library holds a group tree, manual order and favourites |
| [0007](0007-sorting-a-result.md) | A sort names its column by name or position, else the core sorts the rows held |
| [0008](0008-importers-from-other-apps.md) | Importers from other apps live in the core |
| [0009](0009-in-process-ssh-on-windows.md) | SSH on Windows runs in process on russh |
| [0010](0010-macos-on-the-core.md) | The macOS app moves to the core in slices, starting with the connection library |
| [0011](0011-sql-dump-and-import-in-process.md) | SQL dumps and SQL file imports run in process |
| [0012](0012-copies-before-a-format-upgrade.md) | A file in an older format is copied beside itself before its first write in the newer one |
| [0013](0013-catalog-operations.md) | Truncating a table and creating or dropping a schema or database |
| [0014](0014-tls-mode-of-a-new-connection.md) | A new connection starts on the TLS mode the engine's own client starts on |
| [0015](0015-editing-a-query-result.md) | A query result edits when its statement reads one table and its driver traces the columns |
| [0016](0016-tablepro-accounts.md) | TablePro accounts live in the core, with features gated by the entitlement |
| [0017](0017-favourites.md) | Favourites keep folders and keywords on saved queries, and the tables and databases a user marks |
| [0018](0018-command-line.md) | One command line for the apps on the core |
| [0019](0019-row-edits-through-the-ffi.md) | A table tab's row edits cross the FFI as typed text, and the core plans and runs the save (partly replaced by 0068) |
| [0020](0020-a-run-keeps-a-byte-limit-of-rows.md) | A run keeps a byte limit of rows |
| [0021](0021-an-int32-keeps-its-width.md) | An int32 keeps its width, and an edited value keeps its type |
| [0022](0022-browsing-through-the-ffi.md) | A table page is read on the session with its filter bound, and structure, definitions, export and history cross the FFI |
| [0023](0023-mcp-client-setup-from-one-catalog.md) | Both apps set up MCP clients from one catalog |
| [0024](0024-copy-rows-through-copy-in.md) | An imported COPY block loads through PostgreSQL's copy-in |
| [0025](0025-linux-and-windows-link-their-drivers.md) | Linux and Windows link their drivers at compile time for good |
| [0026](0026-the-windows-app-signs-in-through-the-ffi.md) | The Windows app signs in to its TablePro account through the FFI |
| [0027](0027-share-links.md) | Share links go through the account, with the snapshot and the secret scan in the core |
| [0028](0028-data-masking.md) | A shared result masks its columns before it leaves the machine, with the macOS app's output |
| [0029](0029-a-catalog-read-keeps-a-byte-budget.md) | A catalog read keeps a byte budget |
| [0030](0030-storage-import-and-library-through-the-ffi.md) | Saved queries, favourites, history pins, CSV import and connection copies cross the FFI |
| [0031](0031-duckdb-expression-depth.md) | DuckDB's expression depth fits the stacks it runs on |
| [0032](0032-ai-through-the-ffi.md) | The AI assistant crosses the FFI |
| [0033](0033-foreign-import-and-result-editing-through-the-ffi.md) | Importing from other apps and editing a query result cross the FFI |
| [0036](0036-mcp-and-the-command-line-through-the-ffi.md) | The MCP server and the command line cross the FFI |
| [0037](0037-swift-apps-own-duckdb-task-threads.md) | The Swift apps run DuckDB's tasks on threads of their own |
| [0038](0038-redis-numbered-databases.md) | Redis's numbered databases are databases, each a session of its own |
| [0039](0039-dbx-passwords-from-its-key.md) | DBX's passwords are read with the key it keeps in the platform's store |
| [0040](0040-duckdb-prepares-inside-a-transaction-it-runs-in.md) | DuckDB prepares a statement only inside a transaction it runs in |
| [0041](0041-a-result-window-can-keep-its-line-breaks.md) | A result window can keep its line breaks |
| [0042](0042-a-mysql-result-can-be-wider-than-4096-columns.md) | A MySQL result can be wider than 4,096 columns |
| [0043](0043-macos-later-slices-importers-mcp-ssh.md) | Importers, the MCP server and SSH move with the macOS app's later slices |
| [0044](0044-sync-through-one-service-run-by-us-or-on-premises.md) | Sync goes through one TablePro service, run by us or entirely on a customer's servers |
| [0045](0045-perpetual-monthly-and-multi-year-licenses.md) | A self-hosted license can be perpetual, monthly or prepaid for several years |
| [0046](0046-a-monthly-license-has-7-days-grace.md) | A monthly self-hosted license has 7 days' grace |
| [0047](0047-the-apple-apps-sign-in-through-the-core.md) | The Apple apps sign in through the core |
| [0048](0048-a-self-hosted-install-signs-in-through-oidc-or-saml.md) | A self-hosted install signs in through an OIDC or a SAML 2.0 IdP |
| [0049](0049-ai-model-catalog.md) | A provider's model list merges with one model catalog |
| [0050](0050-license-renewals-requested-by-tablepro-app-signed-by-the-operator.md) | A self-hosted license renewal is requested by tablepro.app and signed by the operator |
| [0051](0051-sync-protocol-and-record-rules.md) | Sync protocol and record rules |
| [0052](0052-synced-records-have-canonical-ids.md) | Synced records have canonical ids; saved queries and folders have UUIDs and may have no connection |
| [0053](0053-end-to-end-keys-under-the-recovery-key.md) | End-to-end keys: the identity under the recovery key, signed logs, envelopes, removal and recovery (replaced by 0056) |
| [0054](0054-one-sync-engine-in-the-core-for-tablepro-sync-and-icloud.md) | One sync engine in the core for TablePro Sync and iCloud |
| [0055](0055-managed-policies-for-the-sync-provider-and-tablepro-app-traffic.md) | Managed policies for the sync provider and tablepro.app traffic |
| [0056](0056-end-to-end-keys-per-account-and-device.md) | End-to-end keys: an account key pair, device key pairs, scope keys wrapped per member, the recovery key and pinned keys |
| [0057](0057-a-setup-guide-shows-on-an-empty-library.md) | A setup guide shows on an empty library |
| [0058](0058-shortcut-presets-from-one-file.md) | Shortcut presets come from one file |
| [0059](0059-key-errors-name-the-expected-signer-and-two-library-limits-are-written-down.md) | Key errors name the expected signer, and two library limits are written down |
| [0060](0060-the-change-journal-names-the-records-each-write-changed-and-a-store-is-one-file.md) | The change journal names the records each write changed, and a store is one file |
| [0061](0061-the-records-crate-settles-six-record-rules-the-adrs-left-open.md) | The records crate settles six record rules the ADRs left open |
| [0062](0062-a-stopped-scope-records-why-it-stopped.md) | A stopped scope records why it stopped |
| [0063](0063-the-macos-app-holds-its-results-in-the-core-before-its-engines-move.md) | The macOS app holds its results in the core's store before its engines move |
| [0064](0064-a-team-restart-waits-for-a-word-comparison-and-the-sync-lanes-readings-are-settled.md) | A team restart waits for a word comparison, and the sync lanes' readings are settled |
| [0065](0065-the-restore-check-reads-the-wal-timeline-and-the-server-and-key-rulings-are-settled.md) | The restore check reads the WAL's timeline, and the server and key rulings are settled |
| [0066](0066-the-state-file-keeps-refused-changes-and-per-kind-refills-and-the-engine-rulings-are-settled.md) | The state file keeps refused changes and per-kind refills, and the engine rulings are settled |
| [0067](0067-connection-projects.md) | Connection projects scope the library, stored as optional keys of version 1 |
| [0068](0068-the-pending-edit-tracker-and-undo-move-to-the-core.md) | The pending-edit tracker and undo move to the core, keyed by primary key |
| [0069](0069-the-query-history-is-a-store-of-its-own-and-saved-queries-move-to-their-own-file.md) | The query history is a store of its own, and saved queries move to `saved_queries.db` |
| [0070](0070-a-library-write-lists-the-secrets-it-takes-out-and-deletes-them-once-it-lands.md) | A library write lists the secrets it takes out, and deletes them once it lands |
| [0071](0071-connection-projects-sync-and-keep-their-stored-order.md) | Connection projects sync over TablePro Sync and keep their stored order |
| [0072](0072-the-restore-check-r1s-epoch-and-the-install-audit-page-are-settled.md) | The restore check's functions, R1's epoch and the install audit page are settled on the server |
| [0073](0073-moves-the-account-choice-and-the-policy-gate-are-settled.md) | Moves between providers, the account choice and the policy gate are settled |
| [0074](0074-the-state-file-refills-the-device-store-and-the-key-readings-are-settled.md) | The state file, refills, the device store and the key readings are settled |
| [0075](0075-the-downgrade-mirror-record-rules-and-team-library-readings-are-settled.md) | The downgrade mirror, record rules and Team Library readings are settled |
| [0076](0076-personal-envelopes-go-up-from-the-device-secret-store-and-land-on-the-record-they-were-sealed-for.md) | Personal envelopes go up from the device's secret store and land on the record they were sealed for |
| [0077](0077-the-app-lands-every-synced-secret-it-names.md) | The app lands every synced secret it names |
| [0078](0078-ssh-profile-names-settle-by-lowest-id.md) | SSH profile names settle by lowest id, as credential profile names do |
| [0079](0079-team-connection-secrets-go-up-sealed-with-a-publish-and-open-at-use.md) | Team connection secrets go up sealed with a publish and open at use |
| [0080](0080-team-secrets-follow-their-connection-s-conflict-and-an-edit-names-what-it-changes.md) | Team secrets follow their connection's conflict, and an edit names only the secrets it changes |
| [0081](0081-a-sign-in-on-a-new-device-row-takes-over-the-state-file-its-last-row-left.md) | A sign-in on a new device row takes over the state file its last row left |
| [0082](0082-a-team-conflict-decides-the-members-it-contests.md) | A team conflict decides the members it contests |
| [0083](0083-a-profile-name-collision-numbers-the-name-s-whole-group-by-id.md) | A profile name collision numbers the name's whole group by id |
| [0084](0084-the-mac-s-readings-of-providers-settings-and-account-keys-are-settled.md) | The Mac's readings of providers, settings and account keys are settled |
| [0085](0085-the-device-s-own-value-outlives-a-review-a-deletion-it-keeps-and-a-group-a-pull-deletes.md) | The device's own value outlives a review, a deletion it keeps and a group a pull deletes |
| [0086](0086-a-move-reads-the-zone-s-deletions-another-provider-ends-a-move-and-the-app-closes-sync.md) | A move reads the zone's deletions, another provider ends a move, and the app closes sync |
| [0087](0087-released-key-devices-stay-out-of-push-back-a-removal-names-its-key-device-and-the-device-store-lists-an-account-s-keys.md) | Released key devices stay out of push-back, a removal names its key device, and the device store lists an account's keys |
| [0088](0088-windows-keeps-profile-secrets-in-credential-manager.md) | Windows keeps its SSH and credential profiles' secrets in Credential Manager |
| [0091](0091-windows-and-linux-settings-sync-by-category.md) | Windows and Linux settings sync by category |
| [0092](0092-object-drops-changes-run-together-and-a-connections-connect-timeout.md) | Dropping other objects, changes held until Save run as one write, and a connection's connect timeout |
| [0093](0093-copy-as-and-pasted-rows-cross-the-ffi-through-the-table-editor.md) | Copy As and pasted rows cross the FFI through the table editor |
| [0094](0094-find-in-the-grid-and-highlight-rules-live-in-the-core.md) | Find in the grid and highlight rules live in the core |
| [0095](0095-open-quickly-ranks-in-the-core-and-sql-server-plans-come-from-the-driver.md) | Open Quickly ranks in the core, and SQL Server's plans come from the driver |
| [0096](0096-results-travel-and-are-kept-as-typed-columns-and-the-byte-limit-charges-what-the-store-keeps.md) | Results travel and are kept as typed columns, and the byte limit charges what the store keeps |
| [0097](0097-each-os-user-on-one-machine-gets-a-device-row-of-its-own.md) | Each OS user on one machine gets a device row of its own |
| [0098](0098-a-saved-query-or-folder-name-collision-numbers-the-name-s-whole-group-in-creation-order.md) | A saved query or folder name collision numbers the name's whole group in creation order |
| [0099](0099-the-license-ask-and-purchase-links-come-from-the-core.md) | The license ask and every purchase link come from the core |
| [0100](0100-an-account-rotation-owes-its-teams-until-each-is-rotated-without-the-members-it-marked.md) | An account rotation owes its teams until each is rotated without the members it marked |
| [0101](0101-a-team-secret-carries-the-version-its-value-was-first-sealed-under-and-only-a-clear-removes-it.md) | A team secret carries the version its value was first sealed under, and only the person's clear removes it |
| [0102](0102-a-removal-reads-the-server-s-rows-and-an-unanswered-key-change-is-queued.md) | A removal reads the server's rows, and an unanswered key change is queued |
| [0103](0103-the-sync-host-moves-out-of-ffi-into-its-own-crate.md) | The sync host moves out of ffi into its own crate |
| [0104](0104-a-move-with-no-zone-listing-meets-this-device-s-own-copy-and-a-stopped-move-back-can-be-kept.md) | A move with no zone listing meets this device's own copy, and a stopped move back can be kept |
| [0105](0105-the-state-file-names-its-oldest-reader-and-a-slow-or-limited-link-still-syncs.md) | The state file names its oldest reader, and a slow or limited link still syncs |
| [0106](0106-a-reset-starts-only-where-it-can-and-a-kind-2-proposal-names-its-own-key-device.md) | A reset starts only where it can, and a kind 2 proposal names its own key device |
| [0107](0107-the-approval-queue-meets-the-store-s-copy-and-four-adapter-rules-are-settled.md) | The approval queue meets the store's copy, and four other adapter rules are settled |
| [0108](0108-a-device-new-to-a-team-joins-at-the-version-its-account-holds-now.md) | A device new to a team joins at the version its account holds now |
| [0109](0109-an-approved-device-hears-of-an-approval-request-and-tells-the-person-once.md) | An approved device hears of an approval request and tells the person once |
| [0110](0110-the-core-encodes-the-fingerprint-qr-code.md) | The core encodes the fingerprint QR code |
| [0111](0111-a-pulled-profile-deletion-reaches-linked-connections-where-the-core-keeps-profile-secrets.md) | A pulled profile deletion reaches the linked connections where the Core keeps profile secrets |
| [0112](0112-a-license-key-s-sign-in-says-so-and-the-account-sign-in-replaces-it.md) | A license key's sign-in says so, and the account sign-in replaces it |
| [0113](0113-a-gate-names-the-plan-the-server-s-catalog-says-unlocks-its-feature.md) | A gate names the plan the server's catalog says unlocks its feature |
| [0114](0114-personal-records-go-up-sealed-under-the-personal-key-and-only-a-team-s-changes-wait-for-approval.md) | Personal records go up sealed whole under the personal key, and only a team's changes wait for approval |
| [0115](0115-the-self-hosted-image-is-signed-keyless-and-a-license-is-signed-as-licensesigner.md) | The self-hosted image is signed keyless in GitHub Actions, and a license is signed as LicenseSigner |
| [0116](0116-the-mac-checks-an-editor-s-read-secrets-as-a-connect-s-and-leaves-out-the-published-ssh-route.md) | The Mac checks an editor's read secrets as it checks a connect's, and leaves out the published SSH route |
| [0117](0117-a-secret-a-landing-took-out-stays-marked-until-it-goes-back-where-it-belongs.md) | A secret a landing took out stays marked until it goes back where it belongs |
| [0118](0118-an-approved-device-reads-who-holds-a-team-key-from-what-it-already-pulled.md) | An approved device reads who holds a team key from what it already pulled, and starts no key over before it has |
| [0119](0119-a-team-pull-that-could-not-place-its-version-in-force-reads-the-team-again-once-it-can.md) | A team pull that could not place its version in force reads the team again once it can |
| [0120](0120-a-device-reads-a-team-before-it-acts-on-the-team-s-key.md) | A device reads a team before it acts on the team's key, and says so while it has not |
| [0121](0121-a-landing-s-mark-ends-at-the-write-it-waited-for-and-never-outlives-its-envelope-s-copy.md) | A landing's mark ends at the write it waited for, and never outlives its envelope's copy |
| [0122](0122-a-screen-s-states-counts-and-codes-live-in-the-core-and-each-app-words-them.md) | A screen's states, counts and codes live in the core, and each app words them |
| [0123](0123-the-fingerprint-qr-code-splits-its-text-as-coreimage-does.md) | The fingerprint QR code splits its text as CoreImage does |
| [0124](0124-buy-a-license-opens-the-account-s-checkout-signed-in.md) | Buy a License opens the account's checkout when signed in, and the core picks the page |
| [0125](0125-a-setup-guide-numbers-the-path-taken-and-offers-the-sample-first.md) | A setup guide numbers the path taken and offers the sample first |
| [0126](0126-a-team-connection-carries-its-kubectl-or-aws-ssm-tunnel-preset-each-member-approved.md) | A team connection carries its kubectl or AWS SSM tunnel preset, each member approved |
| [0127](0127-the-designer-says-what-a-draft-may-change.md) | The designer says what a draft may change |
| [0128](0128-a-result-window-lays-out-dates-in-the-format-the-grid-picks.md) | A result window lays out dates in the format the grid picks |
| [0129](0129-snippets-are-written-in-one-syntax-every-app-reads.md) | Snippets are written in one syntax every app reads |
| [0130](0130-the-er-diagram-s-model-layout-and-scene-live-in-the-core.md) | The ER diagram's model, layout and scene live in the core |
| [0131](0131-tools-are-found-through-the-login-shell-environment.md) | Tools are found through the login shell's environment |
| [0132](0132-the-core-s-terminal-runs-on-libghostty-vt-built-from-source.md) | The core's terminal runs on libghostty-vt, built from source |
| [0133](0133-a-session-opens-its-own-client-in-a-terminal.md) | A session opens its own client in a terminal |
| [0134](0134-a-flatpak-terminal-starts-its-program-on-the-host.md) | A Flatpak terminal starts its program on the host |
| [0135](0135-maintenance-runs-as-planned-statements-on-an-editor-of-its-own.md) | Maintenance runs as planned statements on an editor of its own |
| [0136](0136-a-client-behind-a-tunnel-dials-the-app-s-relay.md) | A client behind a tunnel or proxy dials the app's relay |
| [0137](0137-server-processes-are-listed-and-ended-through-the-ffi.md) | Server processes are listed and ended through the FFI |
| [0138](0138-mongodb-clickhouse-sql-server-and-oracle-open-their-own-clients.md) | MongoDB, ClickHouse, SQL Server and Oracle open their own clients |
| [0139](0139-a-terminal-takes-prompt-marks-clipboard-writes-and-notifications.md) | A terminal takes prompt marks, clipboard writes and notifications, and never reads the clipboard |
| [0140](0140-mongosh-opens-the-database-and-hosts-the-app-s-driver-opened.md) | mongosh opens the database and hosts the app's driver opened |
| [0141](0141-server-variables-and-status-are-read-through-the-ffi.md) | Server variables and status are read through the FFI |
| [0142](0142-a-linux-client-through-an-ssh-tunnel-dials-a-relay-of-its-own.md) | A Linux client through an SSH tunnel dials a relay of its own |
| [0143](0143-a-windows-client-through-an-ssh-tunnel-dials-a-relay-of-its-own.md) | A Windows client through an SSH tunnel dials a relay of its own |
| [0144](0144-a-terminal-opens-a-shell-on-the-ssh-host-of-a-session-s-tunnel.md) | A terminal opens a shell on the SSH host of a session's tunnel |
| [0145](0145-a-connection-s-client-runs-a-file-and-exits.md) | A connection's client runs a file and exits |
| [0146](0146-a-duckdb-connection-opens-one-file-on-every-device.md) | A DuckDB connection opens one file on every device, and its file access is for that file |
| [0147](0147-a-move-marker-holds-a-connection-s-driver-fields-by-unit.md) | A move marker holds a connection's driver fields by unit |
| [0148](0148-never-hides-a-connection-from-every-tool.md) | An AI policy of Never hides a connection from every tool |
| [0149](0149-schema-and-database-drops-join-the-changes-held-until-save.md) | Schema and database drops join the changes held until Save |
| [0150](0150-linux-and-windows-link-sqlcipher.md) | Linux and Windows link SQLCipher as their SQLite |
| [0151](0151-libsql-shares-sqlite-s-sql-and-clickhouse-s-http.md) | libSQL shares SQLite's SQL and ClickHouse's HTTP client |
| [0152](0152-team-library-items-go-up-sealed-under-the-team-key.md) | Team Library items go up sealed under the team key, and turning it on is one way |
| [0153](0153-oracle-11-2-through-a-fork-we-keep.md) | Oracle 11.2 works through a fork of the client that we keep |
| [0154](0154-the-apple-apps-run-oracle-on-the-core.md) | The Apple apps run Oracle on the core, through one engine session |
| [0155](0155-a-libsql-connection-opens-the-mac-s-database-url.md) | A libSQL connection opens the Mac's Database URL, and its record keeps what the Mac wrote |
| [0156](0156-android-checks-certificates-against-authorities-the-app-hands-over.md) | Android checks certificates against authorities the app hands over, without revocation |
| [0157](0157-a-vault-is-a-team-scope-and-queries-move-into-it.md) | A vault is a team scope, and a query moves into it as one copy |
| [0158](0158-a-plain-file-with-reserved-bytes-attaches-without-a-key.md) | A plain file with reserved bytes attaches without a key, through one changed line of SQLCipher |
| [0159](0159-the-server-tells-the-apps-when-to-pull.md) | The server tells the apps when to pull |
| [0160](0160-a-vault-has-its-own-people-and-anyone-with-a-seat-can-make-one.md) | A vault has its own people, and anyone with a seat can make one |
| [0161](0161-the-server-keeps-the-sealed-copies-a-write-replaces.md) | The server keeps the sealed copies a write replaces, as an item's history |
| [0162](0162-csv-import-keeps-missing-fields-apart-from-empty-ones.md) | CSV import keeps missing fields apart from empty ones |
| [0163](0163-the-first-key-of-a-vault-comes-from-its-creator.md) | The first key of a vault comes from its creator, and a device pins the newest certificate it meets |
| [0164](0164-people-edit-a-vault-s-query-together-and-the-server-orders-the-edits.md) | People edit a vault's query together, and the server puts the edits in order |
| [0165](0165-the-apps-ship-only-the-engines-we-can-validate.md) | The apps ship only the engines we can validate, and `engines-unvalidated` keeps the rest from rotting |
| [0166](0166-two-windows-installs-of-one-user-are-two-devices.md) | Two Windows installs of one user are two devices |
| [0167](0167-a-lost-team-leaves-only-what-it-never-took.md) | A lost team leaves only what it never took |
| [0168](0168-a-connection-opens-by-the-fields-the-mac-reads.md) | A connection opens by the driver fields the Mac reads, and never with less TLS than the Mac uses |
| [0169](0169-every-driver-checks-a-server-with-the-core-s-verifier.md) | Every driver checks a server with the core's verifier |
| [0170](0170-a-deletion-elsewhere-is-named-before-it-cleans-up.md) | A deletion on another device is named before anything cleans up for it |
| [0171](0171-signing-keys-leave-aws-kms-for-encrypted-files.md) | The signing keys leave AWS KMS for encrypted files |
