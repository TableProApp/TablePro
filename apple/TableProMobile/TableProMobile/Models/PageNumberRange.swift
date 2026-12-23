import Foundation

// The pages Go to Page can open.
nonisolated struct PageNumberRange: Equatable, Sendable {
    // Nil until the rows are counted, or when the count failed.
    let pageCount: Int?
    private let lastPage: Int

    init(totalRows: Int?, pageSize: Int) {
        pageCount = totalRows.map { max(1, ($0 + pageSize - 1) / pageSize) }
        // Without a count any page may exist, up to the last one whose offset still fits in an Int.
        lastPage = pageCount ?? Int.max / pageSize
    }

    func page(from text: String) -> Int? {
        guard let page = Int(text.trimmingCharacters(in: .whitespaces)), page >= 1, page <= lastPage else { return nil }
        return page
    }

    // The count can shrink after the person entered a page.
    func clamped(_ page: Int) -> Int {
        min(max(page, 1), lastPage)
    }
}
