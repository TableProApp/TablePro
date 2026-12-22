//
//  ConnectionDraftFileBoundGrantTests.swift
//  TableProTests
//

import Foundation
import TableProConnectionLibrary
import TableProPluginKit
import TableProSSHConfig
import Testing

@testable import TablePro

@MainActor
struct ConnectionDraftFileBoundGrantTests {
    private static let file = "/data/a.duckdb"
    private static let other = "/data/b.duckdb"
    private static let setting = "duckdbAllowFileAccess"
    private static let path = "duckdbFileAccessPath"

    private func traits(_ type: DatabaseType) -> ConnectionTypeTraits {
        ConnectionTypeTraits.live(for: type, pluginManager: .shared)
    }

    private func duckDB(_ fields: [String: String], database: String = "") -> DatabaseConnection {
        DatabaseConnection(name: "Sales", database: database, type: .duckdb, additionalFields: fields)
    }

    private func allowed(_ file: String) -> [String: String] {
        FileBoundGrant.duckDBFileAccess.setting(true, for: file, in: ["duckdbFilePath": file, "duckdbMode": "local"])
    }

    private func loaded(_ connection: DatabaseConnection) -> ConnectionDraft {
        ConnectionDraft.loaded(from: connection, secrets: .none, traits: traits(connection.type))
    }

    // As the store applies an edit.
    private func edited(_ draft: ConnectionDraft, _ edit: (inout ConnectionDraft) -> Void) -> ConnectionDraft {
        var next = draft
        edit(&next)
        return ConnectionEditorEngine.normalized(next, traits(next.type), EditorContext())
    }

    // As Save writes it: what the form changed, over the record as it is now, held to the record's rules.
    private func saved(
        _ stored: DatabaseConnection,
        over fresh: DatabaseConnection? = nil,
        _ edit: (inout ConnectionDraft) -> Void
    ) -> DatabaseConnection {
        let traits = traits(stored.type)
        let baseline = loaded(stored)
        let since = ConnectionEditorEngine.edits(baseline, traits, originalTraits: traits, EditorContext())
        let record = ConnectionEditorEngine
            .edits(edited(baseline, edit), traits, originalTraits: traits, EditorContext())
            .applied(to: fresh ?? stored, since: since)
        return ConnectionRecordInvariants.enforce(
            record, traits: traits, originalTraits: traits, context: EditorContext()
        ).record
    }

    // MARK: - What the form shows

    @Test("The form opens with the setting as it reads for the file, not as it is stored")
    func loadShowsTheEffectiveValue() {
        #expect(loaded(duckDB(allowed(Self.file))).fieldValues[Self.setting] == "true")
        let moved = allowed(Self.file).merging(["duckdbFilePath": Self.other]) { $1 }
        #expect(loaded(duckDB(moved)).fieldValues[Self.setting] == "false")
        #expect(loaded(duckDB(["duckdbFilePath": Self.file, Self.setting: "true"])).fieldValues[Self.setting] == "false")
    }

    @Test("A file only `database` names holds the setting in the form too")
    func databaseNamesTheFile() {
        let fields = FileBoundGrant.duckDBFileAccess.setting(true, for: Self.file, in: [:])
        #expect(loaded(duckDB(fields, database: Self.file)).fieldValues[Self.setting] == "true")
    }

    @Test("An empty mode opens the file, so the form shows Local with the file and its switch, and a rename writes no mode")
    func emptyModeLoadsAsLocal() throws {
        let duckdb = traits(.duckdb)
        var fields = allowed(Self.file)
        fields["duckdbMode"] = ""
        let stored = duckDB(fields)
        let draft = loaded(stored)
        let filePath = try #require(duckdb.field("duckdbFilePath"))
        let setting = try #require(duckdb.field(Self.setting))

        #expect(draft.fieldValues["duckdbMode"] == "local")
        #expect(draft.fieldValues[Self.setting] == "true")
        #expect(ConnectionEditorEngine.isVisible(filePath, draft, duckdb))
        #expect(ConnectionEditorEngine.isVisible(setting, draft, duckdb))
        #expect(duckdb.fields.isVisible(filePath, forValues: fields))
        #expect(duckdb.fields.isVisible(setting, forValues: fields))
        #expect(saved(stored) { $0.name = "Renamed" }.additionalFields["duckdbMode"] == "")
    }

    @Test("The switch is off limits until there is a file to turn it on for")
    func toggleNeedsAFile() {
        let duckdb = traits(.duckdb)
        let row = EditorRow.plugin(fieldID: Self.setting)
        let empty = ConnectionDraft.new(type: .duckdb, traits: duckdb)
        let chosen = edited(empty) { $0.setFieldValue(Self.file, for: "duckdbFilePath") }

        #expect(ConnectionEditorEngine.layout(empty, duckdb, EditorContext()).disabledRows.contains(row))
        #expect(!ConnectionEditorEngine.layout(chosen, duckdb, EditorContext()).disabledRows.contains(row))
        #expect(edited(empty) { $0.setFieldValue("true", for: Self.setting) }.fieldValues[Self.setting] == "false")
    }

    // MARK: - Another file

    @Test("Turning it on writes both fields, and off takes the file out")
    func settingWritesBothFields() {
        let draft = loaded(duckDB(["duckdbFilePath": Self.file]))
        let on = edited(draft) { $0.setFieldValue("true", for: Self.setting) }
        let off = edited(on) { $0.setFieldValue("false", for: Self.setting) }

        #expect(on.fieldValues[Self.setting] == "true")
        #expect(on.fieldValues[Self.path] == Self.file)
        #expect(off.fieldValues[Self.setting] == "false")
        #expect(off.fieldValues[Self.path] == nil)
    }

    @Test("Picking or typing another file turns it off, and typing the first one again does not bring it back")
    func anotherFileTurnsItOff() {
        let draft = loaded(duckDB(allowed(Self.file)))
        let moved = edited(draft) { $0.setFieldValue(Self.other, for: "duckdbFilePath") }
        let back = edited(moved) { $0.setFieldValue(Self.file, for: "duckdbFilePath") }

        #expect(moved.fieldValues[Self.setting] == "false")
        #expect(moved.fieldValues[Self.path] == nil)
        #expect(back.fieldValues[Self.setting] == "false")
    }

    @Test("Moving the connection to a server turns it off")
    func serverModeTurnsItOff() {
        let moved = edited(loaded(duckDB(allowed(Self.file)))) { $0.setFieldValue("remote", for: "duckdbMode") }
        #expect(moved.fieldValues[Self.setting] == "false")
        #expect(moved.fieldValues[Self.path] == nil)
    }

    @Test("A URL for another file turns it off and the notice says so by its label; one for the same file leaves it on")
    func pastedURLTurnsItOff() throws {
        let duckdb = traits(.duckdb)
        let draft = loaded(duckDB(allowed(Self.file), database: "/data/ios.duckdb"))
        var moved = draft
        moved.apply(
            try ConnectionURLParser.parse("duckdb://\(Self.other)").get(), traits: duckdb, policy: .existingConnection
        )
        var same = draft
        same.apply(
            try ConnectionURLParser.parse("duckdb://\(Self.file)").get(), traits: duckdb, policy: .existingConnection
        )
        let label = try #require(duckdb.field(Self.setting)?.label)
        let changes = ConnectionDraft.changedValues(from: draft, to: moved, traits: duckdb)

        #expect(moved.fieldValues["duckdbFilePath"] == Self.other)
        #expect(moved.database == "/data/ios.duckdb")
        #expect(moved.fieldValues[Self.setting] == "false")
        #expect(same.fieldValues[Self.setting] == "true")
        #expect(changes.contains(label))
        #expect(!changes.contains(Self.path))
    }

    @Test("A URL cannot turn it on")
    func urlCannotTurnItOn() throws {
        let duckdb = traits(.duckdb)
        let parsed = try ConnectionURLParser.parse(
            "duckdb://\(Self.file)?\(Self.setting)=true&\(Self.path)=\(Self.file)"
        ).get()
        for policy in [URLApplyPolicy.newConnection, .existingConnection] {
            var draft = ConnectionDraft.new(type: .duckdb, traits: duckdb)
            draft.apply(parsed, traits: duckdb, policy: policy)
            #expect(draft.fieldValues[Self.setting] == "false", "\(policy)")
            #expect(draft.fieldValues[Self.path] == nil, "\(policy)")
        }
    }

    @Test("Another ledger starts with its plugins off")
    func anotherLedgerTurnsItOff() {
        let fields = FileBoundGrant.beancountLedgerPlugins.setting(true, for: "/books/a.beancount", in: [:])
        let draft = loaded(DatabaseConnection(
            name: "Books", database: "/books/a.beancount", type: .beancount, additionalFields: fields
        ))
        let moved = edited(draft) { $0.database = "/books/b.beancount" }

        #expect(draft.fieldValues["beancountRunLedgerPlugins"] == "true")
        #expect(moved.fieldValues["beancountRunLedgerPlugins"] == "false")
        #expect(moved.fieldValues["beancountLedgerPluginsPath"] == nil)
    }

    // MARK: - Save

    @Test("Saving another file stores the setting off with no file, and leaves the file the other platforms open")
    func savingAnotherFile() {
        let record = saved(duckDB(allowed(Self.file), database: "/data/ios.duckdb")) { $0.setFieldValue(Self.other, for: "duckdbFilePath") }
        #expect(record.additionalFields["duckdbFilePath"] == Self.other)
        #expect(record.additionalFields[Self.setting] == "false")
        #expect(record.additionalFields[Self.path] == nil)
        #expect(record.database == "/data/ios.duckdb")
    }

    @Test("Turned on for another file, it is saved for that one though another device turned it off meanwhile")
    func pairIsMergedWhole() {
        let stored = duckDB(allowed(Self.file))
        var fresh = stored
        fresh.additionalFields[Self.setting] = "false"
        fresh.additionalFields[Self.path] = nil

        let record = saved(stored, over: fresh) {
            $0.setFieldValue(Self.other, for: "duckdbFilePath")
            $0.setFieldValue("true", for: Self.setting)
        }

        #expect(record.additionalFields[Self.setting] == "true")
        #expect(record.additionalFields[Self.path] == Self.other)
    }

    @Test("Turned on here while another device moved the connection and gave the new file access, that choice stays")
    func movedElsewhereMeanwhile() {
        let stored = duckDB(["duckdbFilePath": Self.file, "duckdbMode": "local"])
        let fresh = duckDB(allowed(Self.other))

        let turnedOn = saved(stored, over: fresh) { $0.setFieldValue("true", for: Self.setting) }
        let turnedOff = saved(duckDB(allowed(Self.file)), over: fresh) { $0.setFieldValue("false", for: Self.setting) }

        for record in [turnedOn, turnedOff] {
            #expect(record.additionalFields["duckdbFilePath"] == Self.other)
            #expect(record.additionalFields[Self.setting] == "true")
            #expect(record.additionalFields[Self.path] == Self.other)
        }
    }

    @Test("Switched to Local here on a hidden path while another device moved it to a file it gave access, that choice stays")
    func revealedPathLeavesTheOtherDevicesFile() {
        let stored = duckDB(["duckdbFilePath": Self.file, "duckdbMode": "remote"])
        let record = saved(stored, over: duckDB(allowed(Self.other))) { $0.setFieldValue("local", for: "duckdbMode") }

        #expect(record.additionalFields["duckdbMode"] == "local")
        #expect(record.additionalFields["duckdbFilePath"] == Self.other)
        #expect(record.additionalFields[Self.setting] == "true")
        #expect(record.additionalFields[Self.path] == Self.other)
    }

    @Test("Another file picked here is saved with the switch as the form shows it, though the stored access is for that file")
    func pickedFileTakesTheFormsPair() {
        let fields = FileBoundGrant.duckDBFileAccess.setting(
            true, for: Self.other, in: ["duckdbFilePath": Self.file, "duckdbMode": "local"]
        )
        let stored = duckDB(fields, database: Self.other)

        let record = saved(stored) {
            $0.setFieldValue(Self.other, for: "duckdbFilePath")
            $0.setFieldValue("true", for: Self.setting)
            $0.setFieldValue("false", for: Self.setting)
        }
        let given = DatabaseDriverFactory.driverFields(
            prepared: record.additionalFields, source: record.additionalFields, for: record
        )

        #expect(record.additionalFields["duckdbFilePath"] == Self.other)
        #expect(record.additionalFields[Self.setting] == "false")
        #expect(record.additionalFields[Self.path] == nil)
        #expect(given[Self.setting] == "false")
    }

    @Test("A file spelled with other characters is another file through the save", arguments: [false, true])
    func otherSpellingIsSaved(isDuckDB: Bool) {
        let composed = "/books/caf\u{E9}.ledger"
        let decomposed = "/books/cafe\u{301}.ledger"
        let record: DatabaseConnection
        if isDuckDB {
            record = saved(duckDB(allowed(composed))) { $0.setFieldValue(decomposed, for: "duckdbFilePath") }
            #expect(record.additionalFields["duckdbFilePath"].map { Array($0.utf8) } == Array(decomposed.utf8))
            #expect(record.additionalFields["duckdbAllowFileAccess"] == "false")
        } else {
            let fields = FileBoundGrant.beancountLedgerPlugins.setting(true, for: composed, in: [:])
            let stored = DatabaseConnection(name: "Books", database: composed, type: .beancount, additionalFields: fields)
            record = saved(stored) { $0.database = decomposed }
            #expect(Array(record.database.utf8) == Array(decomposed.utf8))
            #expect(record.additionalFields["beancountRunLedgerPlugins"] == "false")
        }
        #expect(record.additionalFields[Self.path] == nil)
        #expect(record.additionalFields["beancountLedgerPluginsPath"] == nil)
    }

    @Test("A choice another device made for the same file stays when the form changed something else")
    func choiceMadeElsewhereStays() {
        let stored = duckDB(["duckdbFilePath": Self.file, "duckdbMode": "local"])
        let record = saved(stored, over: duckDB(allowed(Self.file))) { $0.name = "Renamed" }
        #expect(record.additionalFields[Self.setting] == "true")
        #expect(record.additionalFields[Self.path] == Self.file)
    }

    @Test("Access another device has for the file that one opens stays through a rename here, and is off on this Mac")
    func anotherDevicesAccessStays() {
        let fields = FileBoundGrant.duckDBFileAccess.setting(
            true, for: "/data/ios.duckdb", in: ["duckdbFilePath": Self.file, "duckdbMode": "local"]
        )
        let stored = duckDB(fields, database: "/data/ios.duckdb")

        let renamed = saved(stored) { $0.name = "Renamed" }
        let given = DatabaseDriverFactory.driverFields(
            prepared: renamed.additionalFields, source: renamed.additionalFields, for: renamed
        )
        let moved = saved(stored) { $0.setFieldValue(Self.other, for: "duckdbFilePath") }
        let allowedHere = saved(stored) { $0.setFieldValue("true", for: Self.setting) }

        #expect(renamed.name == "Renamed")
        #expect(renamed.additionalFields[Self.setting] == "true")
        #expect(renamed.additionalFields[Self.path] == "/data/ios.duckdb")
        #expect(loaded(renamed).fieldValues[Self.setting] == "false")
        #expect(given[Self.setting] == "false")
        #expect(moved.additionalFields[Self.setting] == "false")
        #expect(moved.additionalFields[Self.path] == nil)
        #expect(allowedHere.additionalFields[Self.path] == Self.file)
    }

    @Test("A connection of another type keeps no file from the type it left")
    func retypedConnectionDropsTheFile() {
        let sqlite = traits(.sqlite)
        var record = duckDB(allowed(Self.file))
        record.type = .sqlite
        let outcome = ConnectionRecordInvariants.enforce(
            record, traits: sqlite, originalTraits: traits(.duckdb), context: EditorContext()
        )
        #expect(outcome.record.additionalFields[Self.setting] == nil)
        #expect(outcome.record.additionalFields[Self.path] == nil)
    }

    // MARK: - Spelling

    private func respelledDrafts() -> (draft: ConnectionDraft, respelled: [ConnectionDraft]) {
        var draft = loaded(duckDB(["duckdbFilePath": "/data/caf\u{E9}.duckdb", "duckdbMode": "local"]))
        draft.database = "/data/caf\u{E9}.duckdb"
        var otherFile = draft
        otherFile.fieldValues["duckdbFilePath"] = "/data/cafe\u{301}.duckdb"
        var otherDatabase = draft
        otherDatabase.database = "/data/cafe\u{301}.duckdb"
        return (draft, [otherFile, otherDatabase])
    }

    @Test("Drafts that differ only in how a file is spelled are not the same draft")
    func otherSpellingIsAnotherDraft() {
        let (draft, respelled) = respelledDrafts()
        #expect(draft.isSameDraft(as: draft))
        for other in respelled {
            #expect(other == draft)
            #expect(!other.isSameDraft(as: draft))
        }
    }

    @Test("Drafts that differ only in how a key, a certificate or a binary is spelled are not the same draft")
    func otherSpellingOfATunnelOrTLSFileIsAnotherDraft() {
        var draft = loaded(DatabaseConnection(name: "Prod", host: "db", type: .postgresql))
        draft.transport = .ssh
        draft.ssh.host = "bastion"
        draft.ssh.authMethod = .privateKey
        draft.ssh.privateKeyPath = "/keys/caf\u{E9}"
        draft.ssl.mode = .verifyCa
        draft.ssl.caCertPath = "/certs/caf\u{E9}.pem"
        draft.cloudflare.binaryPath = "/bin/caf\u{E9}"
        var key = draft
        key.ssh.privateKeyPath = "/keys/cafe\u{301}"
        var certificate = draft
        certificate.ssl.caCertPath = "/certs/cafe\u{301}.pem"
        var binary = draft
        binary.cloudflare.binaryPath = "/bin/cafe\u{301}"
        let postgres = traits(.postgresql)
        let tested = ConnectionEditorEngine.testFingerprint(draft, postgres, originalTraits: nil, EditorContext())
        #expect(draft.isSameDraft(as: draft))
        for other in [key, certificate] {
            #expect(ConnectionEditorEngine.testFingerprint(other, postgres, originalTraits: nil, EditorContext()) != tested)
        }
        for other in [key, certificate, binary] {
            #expect(other == draft)
            #expect(!other.isSameDraft(as: draft))
        }
    }

    @Test("A test of one spelling of a file is no test of the other")
    func otherSpellingIsAnotherTest() {
        let duckdb = traits(.duckdb)
        let (draft, respelled) = respelledDrafts()
        let tested = ConnectionEditorEngine.testFingerprint(draft, duckdb, originalTraits: nil, EditorContext())
        for other in respelled {
            #expect(ConnectionEditorEngine.testFingerprint(other, duckdb, originalTraits: nil, EditorContext()) != tested)
        }
    }
}
