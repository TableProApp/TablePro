@testable import TableProUIModels
import Testing

struct FilterOperatorTitleTests {
    @Test("Every operator has words of its own, not a symbol")
    func titlesAreWords() {
        let titles = FilterOperatorTitle.allCases.map(\.text)
        #expect(Set(titles).count == titles.count)
        for title in titles {
            #expect(title.first?.isLetter == true, "\(title)")
        }
    }

    @Test("A pattern says which kind it is")
    func patternsNameTheirKind() {
        #expect(FilterOperatorTitle.regex.text == "matches pattern (regex)")
        #expect(FilterOperatorTitle.like.text == "matches pattern (LIKE)")
        #expect(FilterOperatorTitle.notLike.text == "does not match pattern (LIKE)")
    }
}
