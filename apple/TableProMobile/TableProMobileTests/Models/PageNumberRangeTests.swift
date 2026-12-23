@testable import TableProMobile
import Testing

struct PageNumberRangeTests {
    @Test("The last page holds the rest of the rows, and an empty table has one page", arguments: [
        (0, 1), (1, 1), (100, 1), (101, 2), (250, 3)
    ])
    func pageCount(totalRows: Int, expected: Int) {
        #expect(PageNumberRange(totalRows: totalRows, pageSize: 100).pageCount == expected)
    }

    @Test("Only a page the table has can be opened", arguments: [
        ("", nil), ("0", nil), ("-1", nil), ("4", nil), ("two", nil), ("1.5", nil),
        ("99999999999999999999", nil), ("1", 1), ("3", 3), (" 2 ", 2)
    ] as [(String, Int?)])
    func entered(text: String, expected: Int?) {
        #expect(PageNumberRange(totalRows: 250, pageSize: 100).page(from: text) == expected)
    }

    @Test("Before the count arrives any page can be opened, unless its offset would overflow")
    func unknownCount() {
        let range = PageNumberRange(totalRows: nil, pageSize: 100)

        #expect(range.pageCount == nil)
        #expect(range.page(from: "0") == nil)
        #expect(range.page(from: "5000") == 5_000)
        #expect(range.page(from: String(Int.max)) == nil)
    }

    @Test("A page past a count that shrank opens the last page")
    func clamps() {
        let range = PageNumberRange(totalRows: 250, pageSize: 100)

        #expect(range.clamped(9) == 3)
        #expect(range.clamped(2) == 2)
        #expect(range.clamped(0) == 1)
    }
}
