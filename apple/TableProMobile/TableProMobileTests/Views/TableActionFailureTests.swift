@testable import TableProMobile
import Testing

struct TableActionFailureTests {
    @Test("A failed Drop Table or Delete All Rows names the table")
    func titlesNameTheTable() {
        #expect(TableActionFailure.dropTitle("orders").contains("“orders”"))
        #expect(TableActionFailure.truncateTitle("orders").contains("“orders”"))
        #expect(TableActionFailure.dropTitle("orders") != TableActionFailure.truncateTitle("orders"))
    }
}
