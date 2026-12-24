import Foundation

// Explicit singular and plural keys: `String(localized:)` does not inflect.
internal enum ItemCountPhrase {
    static func rows(_ count: Int) -> String {
        count == 1 ? String(localized: "1 row") : String.localizedStringWithFormat(String(localized: "%d rows"), count)
    }

    static func shownRows(_ shown: Int, of total: Int, markedForDeletion: Int = 0) -> String {
        guard markedForDeletion == 0 else {
            return total == 1
                ? String(format: String(localized: "%1$d of 1 row, %2$d marked for deletion"), shown, markedForDeletion)
                : String.localizedStringWithFormat(
                    String(localized: "%1$d of %2$d rows, %3$d marked for deletion"),
                    shown,
                    total,
                    markedForDeletion
                )
        }
        guard shown != total else { return rows(total) }
        return total == 1
            ? String.localizedStringWithFormat(String(localized: "%d of 1 row"), shown)
            : String.localizedStringWithFormat(String(localized: "%d of %d rows"), shown, total)
    }

    static func selectedRows(_ count: Int) -> String {
        count == 1
            ? String(localized: "1 row selected.")
            : String.localizedStringWithFormat(String(localized: "%d rows selected."), count)
    }

    static func rowsToRestore(_ count: Int) -> String {
        count == 1
            ? String(localized: "1 row will be restored")
            : String.localizedStringWithFormat(String(localized: "%d rows will be restored"), count)
    }

    static func elements(_ count: Int) -> String {
        count == 1 ? String(localized: "1 element") : String.localizedStringWithFormat(String(localized: "%d elements"), count)
    }

    static func shapes(_ count: Int) -> String {
        count == 1 ? String(localized: "1 shape") : String.localizedStringWithFormat(String(localized: "%d shapes"), count)
    }

    static func messages(_ count: Int) -> String {
        count == 1 ? String(localized: "1 message") : String.localizedStringWithFormat(String(localized: "%d messages"), count)
    }

    static func sources(_ count: Int) -> String {
        count == 1
            ? String(localized: "1 source", comment: "Count of selected query history sources")
            : String(
                format: String(localized: "%lld sources", comment: "Count of selected query history sources"),
                Int64(count)
            )
    }

    static func moreLines(_ count: Int) -> String {
        count == 1
            ? String(localized: "…and 1 more line")
            : String.localizedStringWithFormat(String(localized: "…and %d more lines"), count)
    }

    static func pausedAfterToolCalls(_ count: Int) -> String {
        count == 1
            ? String(localized: "Paused after 1 tool call.")
            : String(format: String(localized: "Paused after %d tool calls."), count)
    }
}
