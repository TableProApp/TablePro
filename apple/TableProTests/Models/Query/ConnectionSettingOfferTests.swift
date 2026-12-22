//
//  ConnectionSettingOfferTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

private struct RefusedByASetting: PluginDriverError {
    let pluginErrorMessage = "This connection keeps SQL from reaching files outside the database."
    let enablingConnectionFieldId: String? = "duckdbAllowFileAccess"
}

private struct OtherFailure: PluginDriverError {
    let pluginErrorMessage = "Catalog Error: Table with name t does not exist!"
}

@MainActor
struct ConnectionSettingOfferTests {
    @Test("A failure a connection toggle would have let through offers that toggle, and no other does")
    func offerComesFromTheDriver() {
        #expect(ConnectionSettingOffer(RefusedByASetting()) == ConnectionSettingOffer(fieldId: "duckdbAllowFileAccess"))
        #expect(ConnectionSettingOffer(OtherFailure()) == nil)
        #expect(ConnectionSettingOffer(CancellationError()) == nil)
    }

    private static let file = "/data/sales.duckdb"
    private let offer = ConnectionSettingOffer(fieldId: "duckdbAllowFileAccess")

    private func duckDB(_ path: String, type: DatabaseType = .duckdb) -> DatabaseConnection {
        DatabaseConnection(name: "Sales", type: type, additionalFields: ["duckdbFilePath": path])
    }

    @Test("The offer names the file the session has open, and turns the setting on for that one")
    func offerIsForTheOpenFile() {
        var connection = duckDB(Self.file)
        let file = offer.file(openedBy: connection)
        offer.turnOn(in: &connection, for: file)

        #expect(file == Self.file)
        #expect(MainContentCoordinator.turnOnSettingMessage(file: file).contains(Self.file))
        #expect(connection.additionalFields["duckdbAllowFileAccess"] == "true")
        #expect(connection.additionalFields["duckdbFileAccessPath"] == Self.file)
    }

    @Test("A stored connection that names another file by now, or another engine, is left as it is")
    func movedRecordIsLeftAlone() {
        for stored in [duckDB("/data/other.duckdb"), duckDB(Self.file, type: .sqlite)] {
            var connection = stored
            offer.turnOn(in: &connection, for: Self.file)
            #expect(connection == stored)
        }
        let stored = duckDB(Self.file)
        var connection = stored
        offer.turnOn(in: &connection, for: nil)
        #expect(connection == stored)
    }

    @Test("A connection that opens the other spelling of the file is left as it is")
    func otherSpellingIsLeftAlone() {
        var connection = duckDB("/data/caf\u{E9}.duckdb")
        offer.turnOn(in: &connection, for: "/data/cafe\u{301}.duckdb")

        #expect(connection.additionalFields["duckdbAllowFileAccess"] == nil)
        #expect(connection.additionalFields["duckdbFileAccessPath"] == nil)
    }

    @Test("A file named through /private/tmp is the connection's /tmp file, and access is given as the connection spells it")
    func privateAliasNamesTheSameFile() {
        var connection = duckDB("/tmp/x.duckdb")
        offer.turnOn(in: &connection, for: "/private/tmp/x.duckdb")

        #expect(connection.additionalFields["duckdbAllowFileAccess"] == "true")
        #expect(connection.additionalFields["duckdbFileAccessPath"] == "/tmp/x.duckdb")
    }

    @Test("A typed ~/ path the connection still opens gets the access, in that spelling")
    func tildePathIsTheSameFile() {
        var connection = duckDB("~/Data/cube.duckdb")
        offer.turnOn(in: &connection, for: offer.file(openedBy: connection))

        #expect(connection.additionalFields["duckdbAllowFileAccess"] == "true")
        #expect(connection.additionalFields["duckdbFileAccessPath"] == "~/Data/cube.duckdb")
    }

    @Test("A setting that is for no file in particular is turned on as before")
    func plainSettingIsTurnedOn() {
        var connection = duckDB(Self.file)
        let plain = ConnectionSettingOffer(fieldId: "otherSetting")
        plain.turnOn(in: &connection, for: plain.file(openedBy: connection))

        #expect(plain.file(openedBy: connection) == nil)
        #expect(connection.additionalFields["otherSetting"] == "true")
    }
}
