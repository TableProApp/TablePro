import TableProConnectionLibrary
import Testing

@Test func aSavedDuckDBConnectionKeepsItsFileAccess() {
    let fields = DuckDBFileAccessGrant.grantingSaved(typeId: "DuckDB", fields: ["duckdbFilePath": "/data/sales.duckdb"])
    #expect(fields["duckdbAllowFileAccess"] == "true")
}

@Test func aChoiceAlreadyMadeAndOtherEnginesAreLeftAlone() {
    let off = ["duckdbAllowFileAccess": "false"]
    #expect(DuckDBFileAccessGrant.grantingSaved(typeId: "DuckDB", fields: off) == off)
    #expect(DuckDBFileAccessGrant.grantingSaved(typeId: "SQLite", fields: [:]).isEmpty)
}

@Test func theFieldIsOneThatNeverArrivesFromAFileOrALink() {
    #expect(ConnectionFieldCatalog.trust(of: DuckDBFileAccessGrant.fieldId) == .ownDevices)
    let imported = ConnectionFieldCatalog.portable(
        ["duckdbAllowFileAccess": "true", "duckdbFilePath": "/data/sales.duckdb"], keepingLocalCredentials: true
    )
    #expect(imported == ["duckdbFilePath": "/data/sales.duckdb"])
    #expect(ConnectionFieldCatalog.syncable(["duckdbAllowFileAccess": "true"]) == ["duckdbAllowFileAccess": "true"])
}
