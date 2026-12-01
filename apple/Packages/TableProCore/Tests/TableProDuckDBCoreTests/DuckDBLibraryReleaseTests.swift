import Foundation
import Testing

@testable import TableProDuckDBCore

struct DuckDBLibraryReleaseTests {
    @Test("The library version reads without its v and any development postfix", arguments: [
        ("v2.0.1", "2.0.1"),
        ("v1.2.1-dev123", "1.2.1"),
        ("1.5.6", "1.5.6")
    ])
    func libraryVersion(text: String, expected: String) {
        #expect(DuckDBLibraryRelease.version(fromLibraryVersion: text) == expected)
    }

    @Test("A version with no number names no release")
    func noNumber() {
        #expect(DuckDBLibraryRelease.version(fromLibraryVersion: "") == nil)
        #expect(DuckDBLibraryRelease.version(fromLibraryVersion: "vdev") == nil)
    }
}
