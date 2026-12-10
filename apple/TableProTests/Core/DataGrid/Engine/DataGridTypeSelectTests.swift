import Foundation
@testable import TablePro
import Testing

struct DataGridTypeSelectTests {
    @Test("A prefix match is case- and diacritic-insensitive and anchored at the start")
    func matchesLikeAppKit() {
        #expect(DataGridTypeSelect.matches("Alice", prefix: "al"))
        #expect(DataGridTypeSelect.matches("ÁLVARO", prefix: "alv"))
        #expect(!DataGridTypeSelect.matches("Alice", prefix: "lic"))
        #expect(DataGridTypeSelect.matches("anything", prefix: ""))
    }

    @Test("firstMatch returns the first forward row whose text starts with the prefix")
    func findsForward() {
        let text = ["apple", "banana", "apricot", "cherry"]

        let row = DataGridTypeSelect.firstMatch(count: text.count, startRow: 0, endRow: 3, prefix: "ap") { text[$0] }

        #expect(row == 0)
    }

    @Test("firstMatch wraps from the start row past the end to find an earlier row")
    func wrapsAround() {
        let text = ["apple", "banana", "apricot", "cherry"]

        // Start after the only "cherry", stop just before it: the match is found only by wrapping.
        let row = DataGridTypeSelect.firstMatch(count: text.count, startRow: 3, endRow: 2, prefix: "ba") { text[$0] }

        #expect(row == 1)
    }

    @Test("firstMatch returns -1 when nothing matches and skips rows it cannot read")
    func noMatchOrUnreadable() {
        let text = ["apple", "banana", "apricot"]
        #expect(DataGridTypeSelect.firstMatch(count: text.count, startRow: 0, endRow: 2, prefix: "zz") { text[$0] } == -1)
        #expect(DataGridTypeSelect.firstMatch(count: 3, startRow: 0, endRow: 2, prefix: "a") { _ in nil } == -1)
        #expect(DataGridTypeSelect.firstMatch(count: 0, startRow: 0, endRow: 0, prefix: "a") { _ in "a" } == -1)
    }
}
