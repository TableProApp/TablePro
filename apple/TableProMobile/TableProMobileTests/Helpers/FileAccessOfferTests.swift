import Foundation
import TableProConnectionLibrary
@testable import TableProMobile
import TableProModels
import TableProPluginKit
import Testing

nonisolated private struct Refusal: PluginDriverError {
    let pluginErrorMessage = "This connection keeps SQL from reaching files outside the database."
    let pluginErrorDetail: String?
}

struct FileAccessOfferTests {
    private let refusal = Refusal(pluginErrorDetail: "Permission Error: file system operations are disabled by configuration")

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

    @Test("No other failure, and no connection without a file, gets an offer")
    func onlyARefusalOnAFileOffers() {
        let cube = duckDB("/data/cube.duckdb")
        #expect(FileAccessOffer(Refusal(pluginErrorDetail: nil), openedBy: cube) == nil)
        #expect(FileAccessOffer(Refusal(pluginErrorDetail: "Catalog Error: Table with name t does not exist!"), openedBy: cube) == nil)
        #expect(FileAccessOffer(CancellationError(), openedBy: cube) == nil)
        #expect(FileAccessOffer(nil, openedBy: cube) == nil)
        #expect(FileAccessOffer(refusal, openedBy: duckDB("")) == nil)
        #expect(FileAccessOffer(refusal, openedBy: duckDB("/data/cube.duckdb", fields: ["duckdbMode": "remote"])) == nil)
    }
}
