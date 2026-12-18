# SAP HANA Driver Plugin

This plugin connects TablePro to SAP HANA Cloud and SAP HANA 2.0 through [SAP/go-hdb](https://github.com/SAP/go-hdb), a native implementation of the HANA SQL wire protocol. It needs no SAP HANA Client, ODBC, SQLDBC or local SAP install.

The Go bridge in `Native/HanaBridge` is built by `scripts/build-hana.sh` into `tablepro-hana-helper`, an executable with no cgo. The plugin carries it in `Contents/MacOS`, starts one helper for each session, stops it when the session closes, and talks to it over stdin and stdout in length-prefixed JSON frames. The metadata connection pool opens drivers of its own, so one connection can run several helpers. A crash in go-hdb ends that driver's session, not TablePro. The helper owns the HANA session and returns JSON, and the Swift side writes every message the user reads.

Xcode copies the helper into the bundle and does not build it. Run `scripts/build-hana.sh` with no argument, which builds a universal arm64 and x86_64 helper, before building `HanaDriver` or `AllPlugins`. A thin build, `scripts/build-hana.sh arm64` or `x86_64`, only works in a build of that one architecture. The copy phase signs the helper with the plugin's identity, so a release build gives it Developer ID, the hardened runtime and a timestamp.

The same protocol helper can be cross-compiled for the Windows app while its shared-core driver is developed. From the repository root, run `windows/scripts/build-hana.ps1 -Architecture x64` or `-Architecture arm64`. The executable is written under `windows/_build/hana/<runtime>` by default. It remains out of process and uses no SAP HANA Client, ODBC or local SAP install.

What the plugin does:

- User name and password login, with TLS in every TablePro mode. Preferred and Required encrypt without checking the certificate, Verify CA checks the chain only, against the CA file it requires, and Verify Identity checks the chain and the host name, against the system roots unless a CA file is set. A client certificate and key can be added for mutual TLS. The TLS Server Name field overrides the name checked by Verify Identity when the certificate names another host.
- Schema browsing, columns with full types, primary keys, identity and generated columns, indexes, foreign keys, row counts, table DDL and view definitions.
- SQL execution with bound parameters, so grid edits, inserts and deletes work.
- Exports and capped editor reads stream. The helper keeps the statement's result open as a cursor and sends it in batches of up to 1,000 rows or 4 MiB, so the row count has no limit. The query timeout covers running the statement and stops once its result is ready. A stream that ends early, or Stop after the result is ready, ends the fetch at its next row and closes the result without `ALTER SYSTEM CANCEL SESSION`.
- Stop and the query timeout. Both send `ALTER SYSTEM CANCEL SESSION` for the connection's own session, which keeps the session open. The bridge closes the session instead, and TablePro reconnects, when the server refuses the cancel or does not answer it within 10 seconds, or when the statement is still running `hana.ForcedSeverGrace` (30 seconds) later. After Stop, and not after a timeout, the plugin also stops the helper when the operation is still pending 10 seconds past that grace, which the helper announces as `forcedSeverGraceSeconds` in its first frame.
- `EXPLAIN PLAN FOR` runs as one step that saves the plan, reads it and deletes it again. Reading plans needs the `OPTIMIZER ADMIN` privilege on recent HANA versions.

Not supported: structure editing, transactions, LDAP, JWT and SSO logins. Large object values longer than 64 MiB are cut short. A query result says so; an export only logs it, since a stream has no field for the warning. A reply frame holds at most 2 GiB - 1 bytes, so a statement that is not streamed and returns more comes back as an internal error, "the result is larger than 2 GiB".
