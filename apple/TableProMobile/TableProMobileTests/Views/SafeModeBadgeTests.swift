@testable import TableProMobile
import TableProModels
import TableProUIModels
import Testing

struct SafeModeBadgeTests {
    private let faceID = DeviceOwnerProof(biometry: .faceID, secret: .passcode)

    @Test("Safe Mode off shows no badge")
    func offHasNoBadge() {
        #expect(SafeModeBadge(level: .off, proof: faceID) == nil)
    }

    @Test("Read-only reads as blocked")
    func readOnlyIsBlocked() throws {
        let badge = try #require(SafeModeBadge(level: .readOnly, proof: faceID))

        #expect(badge.tint == .blocked)
        #expect(badge.symbolName == "lock.fill")
        #expect(!badge.title.isEmpty)
    }

    @Test(
        "Every asking level reads as cautioned",
        arguments: [SafeModeLevel.confirmWrites, .confirmAll, .confirmWritesWithProof, .confirmAllWithProof]
    )
    func askingLevelsAreCautioned(_ level: SafeModeLevel) throws {
        let badge = try #require(SafeModeBadge(level: level, proof: faceID))

        #expect(badge.tint == .cautioned)
        #expect(badge.symbolName == "shield.fill")
        #expect(!badge.title.isEmpty)
    }

    @Test("The badge names the level as the picker's choice does")
    func titleFollowsThePicker() throws {
        let proofLevel = try #require(SafeModeBadge(level: .confirmAllWithProof, proof: faceID))
        let askFirst = try #require(SafeModeBadge(level: .confirmAll, proof: faceID))

        #expect(proofLevel.title == SafeModeTile.askWithProof.title(proof: faceID))
        #expect(askFirst.title == SafeModeTile.askFirst.title(proof: faceID))
        #expect(proofLevel.title != askFirst.title)
    }
}
