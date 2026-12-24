@testable import TablePro
import Testing

// The editor and Welcome ask with the same words.
struct ConnectionDeleteConfirmationTests {
    @Test("One connection is named; the consequence says its history goes, and whether saved queries go too")
    func one() {
        let plain = ConnectionDeleteConfirmation(connectionNames: ["Billing"], deletesLinkedSavedQueries: false)
        #expect(plain.title == "Delete “Billing”?")
        #expect(plain.message == "Its query history on this Mac is deleted too. This can’t be undone.")
        let linked = ConnectionDeleteConfirmation(connectionNames: ["Billing"], deletesLinkedSavedQueries: true)
        #expect(
            linked.message
                == "Its query history on this Mac and the saved queries linked to it are deleted too. This can’t be undone."
        )
    }

    @Test("Several are counted")
    func several() {
        let several = ConnectionDeleteConfirmation(connectionNames: ["A", "B", "C"], deletesLinkedSavedQueries: false)
        #expect(several.title == "Delete 3 Connections?")
        #expect(several.message == "Their query history on this Mac is deleted too. This can’t be undone.")
    }
}
