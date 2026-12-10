import Foundation
import Testing

@testable import TableProModels

struct SafeModeLevelTests {
    @Test("off proceeds without confirmation")
    func offProceeds() {
        #expect(SafeModeLevel.off.writePermission == .proceed)
        #expect(SafeModeLevel.off.permission(writes: false) == .proceed)
    }

    @Test(
        "Every asking level asks before a write",
        arguments: [SafeModeLevel.confirmWrites, .confirmAll, .confirmWritesWithProof, .confirmAllWithProof]
    )
    func askingLevelsConfirmWrites(_ level: SafeModeLevel) {
        #expect(level.writePermission == .requiresConfirmation)
        #expect(level.requiresConfirmation)
    }

    @Test("Only the every-statement levels ask before a read")
    func everyStatementLevelsConfirmReads() {
        let confirmingReads = SafeModeLevel.allCases.filter { $0.permission(writes: false) == .requiresConfirmation }
        #expect(confirmingReads == [.confirmAll, .confirmAllWithProof])
        #expect(SafeModeLevel.readOnly.permission(writes: false) == .proceed)
    }

    @Test("Only the proof levels ask for proof")
    func proofLevels() {
        #expect(SafeModeLevel.allCases.filter { $0.asksForProof } == [.confirmWritesWithProof, .confirmAllWithProof])
    }

    @Test("readOnly blocks writes")
    func readOnlyBlocks() {
        #expect(SafeModeLevel.readOnly.writePermission == .blocked)
    }

    @Test("An iOS stored value decodes to its own level", arguments: SafeModeLevel.allCases)
    func decodesOwnRawValues(_ level: SafeModeLevel) {
        #expect(SafeModeLevel(wireValue: level.rawValue, isReadOnly: false) == level)
    }

    @Test("Each of the Mac's six levels decodes to its own level and back", arguments: SafeModeLevel.allCases)
    func macLevelsRoundTrip(_ level: SafeModeLevel) {
        #expect(SafeModeLevel(wireValue: level.wireValue, isReadOnly: false) == level)
    }

    @Test("The wire carries the Mac's six spellings")
    func wireSpellings() {
        let spelled = SafeModeLevel.allCases.map(\.wireValue)
        #expect(spelled == ["silent", "alert", "alertFull", "safeMode", "safeModeFull", "readOnly"])
    }

    @Test("An unrecognized wire value reads as Read-Only instead of failing open")
    func unknownWireValueFailsClosed() {
        #expect(SafeModeLevel(wireValue: "someFutureLevel", isReadOnly: false) == .readOnly)
        #expect(SafeModeLevel(wireValue: "someFutureLevel", isReadOnly: true) == .readOnly)
    }

    @Test("A missing wire value honors the read-only flag")
    func missingWireValueHonorsReadOnly() {
        #expect(SafeModeLevel(wireValue: nil, isReadOnly: true) == .readOnly)
        #expect(SafeModeLevel(wireValue: nil, isReadOnly: false) == .off)
    }

    @Test("The previous stable reads every asking level as Confirm Writes")
    func previousStableSpelling() {
        let spelled = SafeModeLevel.allCases.map(\.previousStableValue)
        #expect(spelled == ["off", "confirmWrites", "confirmWrites", "confirmWrites", "confirmWrites", "readOnly"])
    }

    @Test("Decoding a stored value no level knows gives Read-Only rather than throwing")
    func decodingUnknownFallsBackToReadOnly() throws {
        let decoded = try JSONDecoder().decode([SafeModeLevel].self, from: Data(#"["someFutureLevel","silent","alert"]"#.utf8))
        #expect(decoded == [.readOnly, .off, .confirmWrites])
    }
}
