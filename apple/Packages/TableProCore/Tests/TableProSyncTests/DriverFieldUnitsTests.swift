import CloudKit
import Foundation
import Testing

@testable import TableProModels
@testable import TableProSync
@testable import TableProSyncTransport

@Suite("Driver fields merge by unit")
struct DriverFieldUnitsTests {
    private let zoneID = CKRecordZone.ID(zoneName: "TestZone", ownerName: CKCurrentUserDefaultName)
    private let file = "/Users/me/sales.duckdb"
    private let id = UUID()

    private func cube(_ fields: [String: String]) -> DatabaseConnection {
        DatabaseConnection(
            id: id,
            name: "Cube",
            type: .duckdb,
            port: 0,
            database: file,
            additionalFields: fields
        )
    }

    private func copy(_ record: CKRecord) throws -> CKRecord {
        try #require(record.copy() as? CKRecord)
    }

    private func driverFields(of record: CKRecord) throws -> [String: String] {
        let data = try #require(record.fields(ConnectionSyncField.self)[.additionalFieldsJson] as? Data)
        return try JSONDecoder().decode([String: String].self, from: data)
    }

    @Test("An edit of another driver field keeps file access another device turned off")
    func accessTurnedOffElsewhereStaysOff() throws {
        let granted = ["duckdbAllowFileAccess": "true", "duckdbFileAccessPath": file, "schema": "main"]
        let base = SyncRecordMapper.toRecord(cube(granted), zoneID: zoneID)
        let server = try copy(base)
        SyncRecordMapper.updateRecord(server, with: cube(["duckdbAllowFileAccess": "false", "schema": "main"]))
        var edited = granted
        edited["schema"] = "reporting"

        let edit = SyncRecordMapper.edit(cube(edited), base: base, zoneID: zoneID)
        let merged = try #require(edit.rebased(onto: server))

        #expect(try driverFields(of: merged) == ["duckdbAllowFileAccess": "false", "schema": "reporting"])
    }

    @Test("A file moved on one device and access given on another both stand, and both sides' own edits win their unit")
    func eachUnitTakesTheSideThatChangedIt() {
        let base = ["duckdbFilePath": file, "schema": "main"]
        let local = ["duckdbFilePath": file, "schema": "main", "duckdbAllowFileAccess": "true", "duckdbFileAccessPath": file]
        let server = ["duckdbFilePath": "/Users/me/moved.duckdb", "schema": "reporting"]

        let merged = DriverFieldUnits.merged(base: encode(base), local: encode(local), server: encode(server))

        #expect(merged == [
            "duckdbFilePath": "/Users/me/moved.duckdb",
            "schema": "reporting",
            "duckdbAllowFileAccess": "true",
            "duckdbFileAccessPath": file
        ])
    }

    @Test("A path this device spelled with the other é is an edit of its unit")
    func respelledPathIsAnEdit() {
        let base = ["duckdbFileAccessPath": "/data/caf\u{E9}.duckdb", "duckdbAllowFileAccess": "true"]
        let local = ["duckdbFileAccessPath": "/data/cafe\u{301}.duckdb", "duckdbAllowFileAccess": "true"]

        let merged = DriverFieldUnits.merged(base: encode(base), local: encode(local), server: encode(base))

        #expect(merged?["duckdbFileAccessPath"].map { Array($0.utf8) } == Array("/data/cafe\u{301}.duckdb".utf8))
    }

    @Test("Driver fields that do not read as text leave this device's whole")
    func unreadableSideMergesWhole() {
        #expect(DriverFieldUnits.merged(base: Data("[1]".utf8), local: encode(["a": "b"]), server: nil) == nil)
    }

    private func encode(_ fields: [String: String]) -> Data? {
        try? JSONEncoder().encode(fields)
    }
}
