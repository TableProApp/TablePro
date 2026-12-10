import Foundation
@testable import TablePro
import Testing

struct RoutineDebugTitleTests {
    @Test("An alert or sheet titles a routine by its name; its parameters stay in the message")
    func shortName() {
        #expect(RoutineDebugController.shortName(of: "order_discount(p_order_id integer, p_percent numeric)") == "order_discount")
        #expect(RoutineDebugController.shortName(of: "refresh_stats") == "refresh_stats")
        #expect(RoutineDebugController.shortName(of: "(odd)") == "(odd)")
    }
}
