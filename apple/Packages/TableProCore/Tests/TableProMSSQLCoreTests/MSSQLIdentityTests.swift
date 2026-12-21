import Foundation
import TableProMSSQLCore
import Testing

struct MSSQLIdentityTests {
    @Test("An identity is written with its own seed and increment", arguments: [
        ("1000", "5", "IDENTITY(1000,5)"),
        ("-10", "-3", "IDENTITY(-10,-3)"),
        ("99999999999999999999999999999999999999", "1", "IDENTITY(99999999999999999999999999999999999999,1)"),
    ])
    func clause(seed: String, increment: String, expected: String) {
        #expect(MSSQLIdentity(seed: seed, increment: increment).clause == expected)
    }

    @Test("An identity nobody gave a seed starts at 1 and counts by 1")
    func serverDefault() {
        #expect(MSSQLIdentity.serverDefault.clause == "IDENTITY(1,1)")
    }

    @Test("A seed or increment that is not a whole number has no clause", arguments: [
        ("", ""), ("1", ""), ("1.5", "1"), ("1,1) NOT NULL, [x] int --", "1"), ("1", "1); DROP TABLE t; --"),
    ])
    func unwritable(seed: String, increment: String) {
        #expect(MSSQLIdentity(seed: seed, increment: increment).clause == nil)
    }

    @Test("Turning identity on or off on an existing column is refused")
    func addedOrRemoved() throws {
        let added = try #require(MSSQLIdentity.changeRefusal(from: nil, to: .serverDefault))
        let removed = try #require(MSSQLIdentity.changeRefusal(from: .serverDefault, to: nil))
        #expect(added == removed)
        #expect(added.reason == "SQL Server cannot add IDENTITY to an existing column or remove it from one.")
    }

    @Test("A new seed or a new increment on an existing identity column is refused")
    func seedOrIncrement() throws {
        let old = MSSQLIdentity(seed: "1", increment: "1")
        let reseeded = try #require(MSSQLIdentity.changeRefusal(from: old, to: MSSQLIdentity(seed: "1000", increment: "1")))
        let restepped = try #require(MSSQLIdentity.changeRefusal(from: old, to: MSSQLIdentity(seed: "1", increment: "5")))
        #expect(reseeded == restepped)
        #expect(reseeded.reason == "SQL Server cannot change the seed or increment of an existing IDENTITY column.")
    }

    @Test("A modify that leaves identity as it was is not refused")
    func unchanged() {
        let identity = MSSQLIdentity(seed: "1000", increment: "5")
        #expect(MSSQLIdentity.changeRefusal(from: identity, to: identity) == nil)
        #expect(MSSQLIdentity.changeRefusal(from: nil, to: nil) == nil)
    }
}
