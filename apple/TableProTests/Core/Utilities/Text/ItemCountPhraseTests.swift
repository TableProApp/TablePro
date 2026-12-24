import Foundation
@testable import TablePro
import Testing

struct ItemCountPhraseTests {
    @Test("One of something reads in the singular, and more in the plural")
    func oneAndMany() {
        let phrases: [((Int) -> String, String, String)] = [
            (ItemCountPhrase.rows, "1 row", "2 rows"),
            (ItemCountPhrase.selectedRows, "1 row selected.", "2 rows selected."),
            (ItemCountPhrase.rowsToRestore, "1 row will be restored", "2 rows will be restored"),
            (ItemCountPhrase.elements, "1 element", "2 elements"),
            (ItemCountPhrase.shapes, "1 shape", "2 shapes"),
            (ItemCountPhrase.messages, "1 message", "2 messages"),
            (ItemCountPhrase.sources, "1 source", "2 sources"),
            (ItemCountPhrase.moreLines, "…and 1 more line", "…and 2 more lines"),
            (ItemCountPhrase.pausedAfterToolCalls, "Paused after 1 tool call.", "Paused after 2 tool calls."),
        ]

        for (phrase, one, many) in phrases {
            #expect(phrase(1) == one)
            #expect(phrase(2) == many)
        }
    }

    @Test("Shown rows name the total only when some are left out")
    func shownRows() {
        #expect(ItemCountPhrase.shownRows(1, of: 1) == "1 row")
        #expect(ItemCountPhrase.shownRows(3, of: 3) == "3 rows")
        #expect(ItemCountPhrase.shownRows(0, of: 1) == "0 of 1 row")
        #expect(ItemCountPhrase.shownRows(1, of: 3) == "1 of 3 rows")
        #expect(ItemCountPhrase.shownRows(0, of: 1, markedForDeletion: 1) == "0 of 1 row, 1 marked for deletion")
        #expect(ItemCountPhrase.shownRows(2, of: 3, markedForDeletion: 1) == "2 of 3 rows, 1 marked for deletion")
    }
}
