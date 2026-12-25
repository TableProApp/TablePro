import Foundation
@testable import TableProMobile
import TableProModels
import TableProQuery
import Testing

struct ConfirmationTextTests {
    private func writeLine(_ sql: String, _ type: DatabaseType = .postgresql, batches: Bool = false) -> String {
        ConfirmationText.writeQueryLine(
            of: QueryScript.plan(sql, databaseType: type, sendsBatchesWhole: batches), databaseType: type
        )
    }

    @Test("Every title names what it acts on, in curly quotes")
    func titlesNameTheObject() {
        #expect(ConfirmationText.deleteTitle("Staging") == "Delete “Staging”?")
        #expect(ConfirmationText.truncateTitle("orders") == "Delete All Rows from “orders”?")
        #expect(ConfirmationText.dropTitle("orders") == "Drop “orders”?")
        #expect(ConfirmationText.disconnectTitle("Billing") == "Disconnect from “Billing”?")
        #expect(ConfirmationText.clearHistoryTitle("Billing") == "Clear History for “Billing”?")
        #expect(ConfirmationText.deleteRowTitle(table: "orders") == "Delete Row from “orders”?")
        #expect(ConfirmationText.writeQueryTitle("Billing") == "Run Write Query on “Billing”?")
    }

    @Test("One connection is named, several are counted")
    func connectionDeletionTitle() {
        #expect(ConfirmationText.deleteConnectionsTitle(["Billing"]) == "Delete “Billing”?")
        #expect(ConfirmationText.deleteConnectionsTitle(["Billing", "Shop", "Logs"]) == "Delete 3 Connections?")
    }

    @Test("Several rows are counted, and one row reads as one")
    func rowDeletionTitle() {
        #expect(ConfirmationText.deleteRowsTitle(count: 3, table: "orders") == "Delete 3 Rows from “orders”?")
        #expect(ConfirmationText.deleteRowsTitle(count: 1, table: "orders") == "Delete Row from “orders”?")
    }

    @Test("A group says where its connections go, and that its subgroups go too")
    func groupDeletionMessage() {
        #expect(ConfirmationText.deleteGroupMessage(deletesSubgroups: false) == "Its connections move to Ungrouped.")
        #expect(
            ConfirmationText.deleteGroupMessage(deletesSubgroups: true)
                == "Its subgroups are deleted too. Their connections move to Ungrouped."
        )
    }

    @Test("Clearing history says when the damaged file from every connection goes too")
    func clearHistoryMessage() {
        #expect(ConfirmationText.clearHistoryMessage(deletesDamagedCopy: false) == "This can't be undone.")
        let both = ConfirmationText.clearHistoryMessage(deletesDamagedCopy: true)
        #expect(both.contains("from every connection"))
        #expect(both.hasSuffix("This can't be undone."))
    }

    @Test("A row is named by its whole key, and a table without a key names none")
    func rowDeletionMessage() {
        #expect(
            ConfirmationText.deleteRowMessage(key: [(column: "order_id", value: "7"), (column: "line", value: "2")])
                == "The key of this row is order_id = 7, line = 2. This can't be undone."
        )
        #expect(ConfirmationText.deleteRowMessage(key: nil) == "This can't be undone.")
        #expect(ConfirmationText.deleteRowMessage(key: []) == "This can't be undone.")
    }

    @Test("A long key value is cut, and says so")
    func longKeyValue() {
        let whole = String(repeating: "k", count: 60)
        #expect(ConfirmationText.deleteRowMessage(key: [(column: "id", value: whole)]).contains("id = \(whole). "))
        #expect(ConfirmationText.deleteRowMessage(key: [(column: "id", value: whole + "kk")]).contains("id = \(whole)…. "))
    }

    @Test("A write query shows its first line, with an ellipsis when more runs")
    func writeQueryLine() {
        #expect(writeLine("DELETE FROM orders WHERE id = 1") == "DELETE FROM orders WHERE id = 1")
        #expect(writeLine("DELETE FROM orders\nWHERE id = 1") == "DELETE FROM orders…")
        #expect(writeLine("DELETE FROM orders; DELETE FROM lines").hasSuffix("…"))
        let long = "DELETE FROM orders WHERE note = '\(String(repeating: "x", count: 500))'"
        #expect(writeLine(long) == "\(long.prefix(120))…")
    }

    @Test("The line shown is the statement that writes, not a comment or a SELECT before it")
    func writeQueryLineSkipsWhatDoesNotWrite() {
        #expect(writeLine("SELECT 1; DELETE FROM orders").hasPrefix("DELETE FROM orders"))
        #expect(writeLine("-- cleanup\n/* old rows */\nDELETE FROM orders") == "DELETE FROM orders")
        #expect(writeLine("SELECT 1\nGO\nDELETE FROM orders\nGO", .mssql, batches: true) == "DELETE FROM orders…")
    }

    @Test("A Redis command is shown as typed")
    func writeQueryLineOutsideSQL() {
        #expect(writeLine("DEL session:1", .redis) == "DEL session:1")
    }
}
