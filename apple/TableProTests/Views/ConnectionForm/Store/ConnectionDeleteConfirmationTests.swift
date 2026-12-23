@testable import TablePro
import Testing

// The editor and Welcome ask with the same words.
struct ConnectionDeleteConfirmationTests {
    @Test("One connection is named; the consequence says whether saved queries go too")
    func one() {
        let plain = ConnectionDeleteConfirmation(connectionNames: ["Billing"], deletesLinkedSavedQueries: false)
        #expect(plain.title == "Delete “Billing”?")
        #expect(plain.message == "This can’t be undone.")
        let linked = ConnectionDeleteConfirmation(connectionNames: ["Billing"], deletesLinkedSavedQueries: true)
        #expect(linked.message == "Saved queries linked to this connection are deleted too. This can’t be undone.")
    }

    @Test("Several are counted")
    func several() {
        let several = ConnectionDeleteConfirmation(connectionNames: ["A", "B", "C"], deletesLinkedSavedQueries: false)
        #expect(several.title == "Delete 3 Connections?")
    }
}
