import Foundation
import Testing

@testable import TableProDamengCore

struct DamengServerReleaseTests {
    @Test("The release is the number after V, without the build", arguments: [
        ("DM Database Server x64 V8.1.3.62-Build(2024.07.03-234060-20108)ENT", "8.1.3.62"),
        ("DM Database Server 64 V8", "8"),
        ("DM Database Server x64 V8.1.1.126-Build(2020.03.27-120190-ENT )", "8.1.1.126")
    ])
    func release(text: String, expected: String) {
        #expect(DamengServerRelease.version(fromServerVersion: text) == expected)
    }

    @Test("A text with no V and number names no release")
    func noRelease() {
        #expect(DamengServerRelease.version(fromServerVersion: "DM Database Server x64") == nil)
        #expect(DamengServerRelease.version(fromServerVersion: "") == nil)
    }
}
