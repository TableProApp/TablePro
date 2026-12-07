import Foundation
@testable import TableProMobile
import Testing

@MainActor
struct RowFormPendingBarTests {
    @Test("The pending bar names how many fields Save writes, as the Mac's pending bar does")
    func saveTitleCounts() {
        #expect(RowDetailView.saveTitle(count: 0) == String(localized: "Save"))
        #expect(RowDetailView.saveTitle(count: 1) == String(localized: "Save 1 Change"))
        #expect(RowDetailView.saveTitle(count: 3) == String(format: String(localized: "Save %lld Changes"), Int64(3)))
    }
}
