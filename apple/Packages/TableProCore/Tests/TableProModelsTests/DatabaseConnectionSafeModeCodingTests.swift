import Foundation
import Testing

@testable import TableProModels

struct DatabaseConnectionSafeModeCodingTests {
    // The previous stable's model: a synthesized decode of its three levels, which throws on any other value.
    private enum PreviousStableLevel: String, Decodable {
        case off
        case confirmWrites
        case readOnly
    }

    private struct PreviousStableConnection: Decodable {
        let safeModeLevel: PreviousStableLevel?
    }

    private func deviceFile(_ connection: DatabaseConnection) throws -> Data {
        let encoder = JSONEncoder()
        encoder.userInfo[.deviceLibraryFile] = true
        return try encoder.encode(connection)
    }

    @Test("Every level survives the device's library file", arguments: SafeModeLevel.allCases)
    func deviceFileRoundTrip(_ level: SafeModeLevel) throws {
        let connection = DatabaseConnection(name: "Orders", isReadOnly: level.blocksWrites, safeModeLevel: level)
        let decoded = try JSONDecoder().decode(DatabaseConnection.self, from: deviceFile(connection))
        #expect(decoded.safeModeLevel == level)
    }

    @Test("Every level survives a plain encoding", arguments: SafeModeLevel.allCases)
    func plainRoundTrip(_ level: SafeModeLevel) throws {
        let connection = DatabaseConnection(name: "Orders", safeModeLevel: level)
        let decoded = try JSONDecoder().decode(DatabaseConnection.self, from: JSONEncoder().encode(connection))
        #expect(decoded.safeModeLevel == level)
    }

    @Test("The previous stable reads the device file at the closest level it has", arguments: SafeModeLevel.allCases)
    func previousStableReadsTheDeviceFile(_ level: SafeModeLevel) throws {
        let connection = DatabaseConnection(name: "Orders", safeModeLevel: level)
        let read = try JSONDecoder().decode(PreviousStableConnection.self, from: deviceFile(connection))
        #expect(read.safeModeLevel?.rawValue == level.previousStableValue)
    }

    @Test("A level the previous stable has a case for writes no second key")
    func knownLevelsWriteOneKey() throws {
        for level in [SafeModeLevel.off, .confirmWrites, .readOnly] {
            let object = try JSONSerialization.jsonObject(with: deviceFile(DatabaseConnection(safeModeLevel: level))) as? [String: Any]
            #expect(object?["exactSafeModeLevel"] == nil)
        }
    }

    @Test("The previous stable's copy, which drops the second key, reads as Confirm Writes")
    func previousStableCopyReadsAsConfirmWrites() throws {
        let written = try deviceFile(DatabaseConnection(name: "Orders", safeModeLevel: .confirmAllWithProof))
        var object = try #require(try JSONSerialization.jsonObject(with: written) as? [String: Any])
        object.removeValue(forKey: "exactSafeModeLevel")
        let rewritten = try JSONSerialization.data(withJSONObject: object)
        #expect(try JSONDecoder().decode(DatabaseConnection.self, from: rewritten).safeModeLevel == .confirmWrites)
    }

    @Test("A stored level no build here knows reads as Read-Only instead of making the record unreadable")
    func unknownStoredLevelReadsAsReadOnly() throws {
        let written = try JSONEncoder().encode(DatabaseConnection(name: "Orders"))
        var object = try #require(try JSONSerialization.jsonObject(with: written) as? [String: Any])
        object["safeModeLevel"] = "someFutureLevel"
        let changed = try JSONSerialization.data(withJSONObject: object)
        #expect(try JSONDecoder().decode(DatabaseConnection.self, from: changed).safeModeLevel == .readOnly)
    }
}
