import Foundation
import TableProConnectionLibrary
@testable import TableProMobile
import TableProModels
import TableProPluginKit
import Testing

nonisolated private struct Refusal: PluginDriverError {
    let pluginErrorMessage = "Permission Error: file system operations are disabled by configuration"
    let enablingConnectionFieldId: String?
}

struct FileAccessOfferTests {
    private let refusal = Refusal(enablingConnectionFieldId: "duckdbAllowFileAccess")

    private func duckDB(_ path: String, type: DatabaseType = .duckdb, fields: [String: String] = [:]) -> DatabaseConnection {
        DatabaseConnection(name: "Cube", type: type, database: path, additionalFields: fields)
    }

    @Test("Turning it on lets the next open reach other files, for the file the offer names")
    func turnsOnForTheNamedFile() throws {
        var connection = duckDB("/data/cube.duckdb", fields: ["duckdbFilePath": "/Users/me/cube.duckdb"])
        let offer = try #require(FileAccessOffer(refusal, openedBy: connection))
        offer.turnOn(in: &connection)

        #expect(offer.fileName == "cube.duckdb")
        #expect(connection.allowsDuckDBFileAccess)
        #expect(connection.additionalFields["duckdbFileAccessPath"] == "/data/cube.duckdb")
    }

    @Test("A connection that names another file by now, or another engine, is left as it is")
    func movedConnectionIsLeftAlone() throws {
        let offer = try #require(FileAccessOffer(refusal, openedBy: duckDB("/data/cube.duckdb")))
        for stored in [duckDB("/data/other.duckdb"), duckDB("/data/cube.duckdb", type: .sqlite)] {
            var connection = stored
            offer.turnOn(in: &connection)
            #expect(connection == stored)
        }
    }

    @Test("A connection that names the other spelling of é by now is left as it is, and /private is the same file")
    func fileIsMatchedByBytes() throws {
        let offer = try #require(FileAccessOffer(refusal, openedBy: duckDB("/private/tmp/caf\u{E9}.duckdb")))
        let respelled = duckDB("/private/tmp/cafe\u{301}.duckdb")
        var unchanged = respelled
        offer.turnOn(in: &unchanged)
        var aliased = duckDB("/tmp/caf\u{E9}.duckdb")
        offer.turnOn(in: &aliased)

        #expect(!offer.isForFile(of: respelled))
        #expect(unchanged.additionalFields.isEmpty)
        #expect(offer.isForFile(of: aliased))
        #expect(aliased.allowsDuckDBFileAccess)
        #expect(aliased.additionalFields["duckdbFileAccessPath"] == "/tmp/caf\u{E9}.duckdb")
    }

    @Test("No other failure, and no connection without a file, gets an offer")
    func onlyARefusalOnAFileOffers() {
        let cube = duckDB("/data/cube.duckdb")
        #expect(FileAccessOffer(Refusal(enablingConnectionFieldId: nil), openedBy: cube) == nil)
        #expect(FileAccessOffer(Refusal(enablingConnectionFieldId: "otherSetting"), openedBy: cube) == nil)
        #expect(FileAccessOffer(CancellationError(), openedBy: cube) == nil)
        #expect(FileAccessOffer(nil, openedBy: cube) == nil)
        #expect(FileAccessOffer(refusal, openedBy: duckDB("")) == nil)
        #expect(FileAccessOffer(refusal, openedBy: duckDB("/data/cube.duckdb", fields: ["duckdbMode": "remote"])) == nil)
    }
}
