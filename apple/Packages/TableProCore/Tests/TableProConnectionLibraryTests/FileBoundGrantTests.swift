import Foundation
import TableProConnectionLibrary
import Testing

private let duckDB = FileBoundGrant.duckDBFileAccess
private let beancount = FileBoundGrant.beancountLedgerPlugins
private let file = "/home/me/sales.duckdb"
private let other = "/home/me/other.duckdb"

struct FileBoundGrantTests {
    // MARK: - The file a record opens

    @Test("A DuckDB record opens its own field, and `database` when that is empty", arguments: [nil, "", "local"] as [String?])
    func openedFile(mode: String?) {
        let own = ["duckdbFilePath": file].merging(mode.map { ["duckdbMode": $0] } ?? [:]) { $1 }
        let emptied = ["duckdbFilePath": ""].merging(mode.map { ["duckdbMode": $0] } ?? [:]) { $1 }

        #expect(duckDB.openedFile(database: other, fields: own) == file)
        #expect(duckDB.openedFile(database: other, fields: emptied) == other)
        #expect(duckDB.openedFile(database: "", fields: emptied) == nil)
        #expect(duckDB.databaseFile(other, fields: own) == other)
        #expect(duckDB.databaseFile("", fields: own) == nil)
    }

    @Test("A server, MotherDuck and a mode this build does not know open no file", arguments: ["remote", "motherduck", "a mode to come", "local ", "Local"])
    func serverModesOpenNoFile(mode: String) {
        let fields = ["duckdbFilePath": file, "duckdbMode": mode]
        #expect(duckDB.openedFile(database: other, fields: fields) == nil)
        #expect(duckDB.databaseFile(other, fields: fields) == nil)
    }

    @Test("A mode the plugin does not know is named as stored, untrimmed", arguments: ["local ", " local", "Local", "lakehouse"])
    func unknownModeIsNamed(mode: String) {
        #expect(duckDB.unknownMode(in: ["duckdbMode": mode]) == mode)
    }

    @Test("A mode the plugin knows, or none, is not unknown", arguments: [nil, "", "local", "remote", "motherduck"] as [String?])
    func knownModeIsNotUnknown(mode: String?) {
        #expect(duckDB.unknownMode(in: mode.map { ["duckdbMode": $0] } ?? [:]) == nil)
        #expect(beancount.unknownMode(in: ["duckdbMode": "lakehouse"]) == nil)
    }

    @Test("An empty DuckDB mode reads as Local, as the plugin opens it, and nothing else is read differently")
    func emptyModeReadsAsLocal() {
        #expect(FileBoundGrant.modeAsRead("", of: "duckdbMode") == "local")
        #expect(FileBoundGrant.modeAsRead(nil, of: "duckdbMode") == nil)
        #expect(FileBoundGrant.modeAsRead("remote", of: "duckdbMode") == "remote")
        #expect(FileBoundGrant.modeAsRead("local ", of: "duckdbMode") == "local ")
        #expect(FileBoundGrant.modeAsRead("", of: "libsqlMode") == "")
    }

    @Test("A Beancount ledger is always `database`")
    func beancountOpensDatabase() {
        #expect(beancount.openedFile(database: "/books/a.beancount", fields: ["duckdbMode": "remote", "duckdbFilePath": file])
            == "/books/a.beancount")
        #expect(beancount.openedFile(database: "", fields: [:]) == nil)
    }

    // MARK: - On for one file

    @Test("Only true for the file it opens turns the setting on", arguments: FileBoundGrant.all)
    func onlyTrueForTheFile(grant: FileBoundGrant) {
        #expect(grant.isGranted(in: [grant.fieldId: "true", grant.pathFieldId: file], for: file))
        for value in ["false", "TRUE", "1", ""] {
            #expect(!grant.isGranted(in: [grant.fieldId: value, grant.pathFieldId: file], for: file), "\(value)")
        }
        #expect(!grant.isGranted(in: [:], for: file))
        #expect(!grant.isGranted(in: [grant.fieldId: "true"], for: file))
        #expect(!grant.isGranted(in: [grant.pathFieldId: file], for: file))
        #expect(!grant.isGranted(in: [grant.fieldId: "true", grant.pathFieldId: other], for: file))
        #expect(!grant.isGranted(in: [grant.fieldId: "true", grant.pathFieldId: ""], for: ""))
        #expect(!grant.isGranted(in: [grant.fieldId: "true", grant.pathFieldId: file], for: nil))
    }

    @Test("A path spelled with other characters is another file", arguments: FileBoundGrant.all)
    func comparesTheStoredText(grant: FileBoundGrant) {
        let composed = "/home/me/caf\u{E9}.duckdb"
        let decomposed = "/home/me/cafe\u{301}.duckdb"
        #expect(!grant.isGranted(in: grant.setting(true, for: composed, in: [:]), for: decomposed))
        #expect(grant.isGranted(in: grant.setting(true, for: decomposed, in: [:]), for: decomposed))
    }

    @Test("Turning it on writes both fields, turning it off takes the file out", arguments: FileBoundGrant.all)
    func bothFieldsAreWrittenTogether(grant: FileBoundGrant) {
        let on = grant.setting(true, for: file, in: ["kept": "1"])
        #expect(on == ["kept": "1", grant.fieldId: "true", grant.pathFieldId: file])
        #expect(grant.setting(false, for: file, in: on) == ["kept": "1", grant.fieldId: "false"])
    }

    @Test("Without a file there is nothing to turn it on for", arguments: [nil, ""] as [String?])
    func noFileStaysOff(noFile: String?) {
        #expect(duckDB.setting(true, for: noFile, in: [:]) == ["duckdbAllowFileAccess": "false"])
    }

    @Test("Another file starts without it, and the same one keeps it", arguments: FileBoundGrant.all)
    func settledForTheFile(grant: FileBoundGrant) {
        let on = grant.setting(true, for: file, in: [:])
        #expect(grant.settled(on, for: file) == on)
        #expect(grant.settled(on, for: other) == [grant.fieldId: "false"])
        #expect(grant.settled(on, for: nil) == [grant.fieldId: "false"])
        #expect(grant.settled([grant.fieldId: "true"], for: file) == [grant.fieldId: "false"])
        #expect(grant.settled([:], for: file).isEmpty)
    }

    @Test("A driver is given the setting for its file, and never the file field", arguments: FileBoundGrant.all)
    func driverFields(grant: FileBoundGrant) {
        let on = grant.setting(true, for: file, in: ["kept": "1"])
        #expect(grant.driverFields(on, for: file) == ["kept": "1", grant.fieldId: "true"])
        #expect(grant.driverFields(on, for: other) == ["kept": "1", grant.fieldId: "false"])
        #expect(grant.driverFields([:], for: file) == [grant.fieldId: "false"])
    }

    @Test("A driver from before the setting is held back where a file opens with it off, and nowhere else")
    func restrictsDriver() {
        let off = ["duckdbAllowFileAccess": "false"]
        #expect(duckDB.restrictsDriver(database: file, fields: off))
        #expect(duckDB.restrictsDriver(database: file, fields: [:]))
        #expect(!duckDB.restrictsDriver(database: file, fields: ["duckdbAllowFileAccess": "true"]))
        #expect(!duckDB.restrictsDriver(database: ":memory:", fields: off))
        #expect(!duckDB.restrictsDriver(database: "", fields: off))
        #expect(!duckDB.restrictsDriver(database: file, fields: off.merging(["duckdbMode": "remote"]) { $1 }))
    }

    @Test("A Beancount driver from before the setting runs every ledger's plugins, so it is held back wherever they are off")
    func beancountRestrictsDriver() {
        let ledger = "/books/a.beancount"
        #expect(beancount.restrictsDriver(database: ledger, fields: ["beancountRunLedgerPlugins": "false"]))
        #expect(beancount.restrictsDriver(database: ledger, fields: [:]))
        #expect(!beancount.restrictsDriver(database: ledger, fields: ["beancountRunLedgerPlugins": "true"]))
        #expect(!beancount.restrictsDriver(database: "", fields: ["beancountRunLedgerPlugins": "false"]))
    }

    // MARK: - Where it travels

    @Test("Both fields move between the person's own devices and never arrive from a file or a link", arguments: FileBoundGrant.all)
    func trust(grant: FileBoundGrant) {
        let on = grant.setting(true, for: file, in: [:])
        #expect(ConnectionFieldCatalog.trust(of: grant.fieldId) == .ownDevices)
        #expect(ConnectionFieldCatalog.trust(of: grant.pathFieldId) == .ownDevices)
        #expect(ConnectionFieldCatalog.syncable(on) == on)
        let imported = on.merging(["duckdbFilePath": file]) { $1 }
        #expect(ConnectionFieldCatalog.portable(imported, keepingLocalCredentials: true) == ["duckdbFilePath": file])
    }

    @Test("Only DuckDB and Beancount have one")
    func engines() {
        #expect(FileBoundGrant.of(typeId: "DuckDB") == duckDB)
        #expect(FileBoundGrant.of(typeId: "Beancount") == beancount)
        #expect(FileBoundGrant.of(typeId: "SQLite") == nil)
    }

    @Test("Only DuckDB's refusal of a file outside the database offers DuckDB's file access")
    func offerComesFromTheRefusal() {
        let refusal = #"Permission Error: Cannot access file "/data/orders.csv" - file system operations are disabled by configuration"#
        #expect(FileBoundGrant.offered(byFailureDetail: refusal) == .duckDBFileAccess)
        #expect(FileBoundGrant.offered(byFailureDetail: "Catalog Error: Table with name t does not exist!") == nil)
        #expect(FileBoundGrant.offered(byFailureDetail: nil) == nil)
    }

    @Test("A backup's picked paths go out under the session context DuckDB reads them from")
    func hostChosenPathsContext() throws {
        let context = FileBoundGrant.hostChosenPathsContext(["/tmp/backup.duckdb"])
        #expect(context.id == "tablepro.duckdb.hostChosenPaths")
        #expect(try JSONDecoder().decode([String].self, from: Data(context.value.utf8)) == ["/tmp/backup.duckdb"])
    }
}
