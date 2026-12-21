import Foundation
import TableProMSSQLCore
import Testing

struct MSSQLReadBudgetTests {
    private func row(_ bytes: Int) -> [MSSQLRawCell] {
        [.string(String(repeating: "x", count: bytes))]
    }

    @Test("The budget is spent by the row that crosses the limit, not by the one that reaches it")
    func crossingRowSpendsIt() {
        var budget = MSSQLReadBudget(byteLimit: 100)
        budget.keep(row(60))
        budget.keep(row(40))
        #expect(!budget.isSpent)
        budget.keep(row(1))
        #expect(budget.isSpent)
    }

    @Test("Text counts its UTF-8 bytes, binary its length and NULL nothing")
    func cellsCountTheirPayload() {
        var budget = MSSQLReadBudget(byteLimit: 5)
        budget.keep([.string("é€"), .null, .null])
        #expect(!budget.isSpent)
        budget.keep([.null, .bytes(Data([0x01]))])
        #expect(budget.isSpent)
    }

    @Test("A limit of zero is spent by the first row with a value")
    func zeroLimit() {
        var budget = MSSQLReadBudget(byteLimit: 0)
        #expect(!budget.isSpent)
        budget.keep([.null, .string("")])
        #expect(!budget.isSpent)
        budget.keep([.string("a")])
        #expect(budget.isSpent)
    }

    @Test("A read without a limit is never spent")
    func noLimit() {
        var budget = MSSQLReadBudget(byteLimit: nil)
        budget.keep(row(8 << 20))
        #expect(!budget.isSpent)
    }
}

struct MSSQLStreamBatchSizeTests {
    @Test("A batch of small rows is full at the row count")
    func fullByRows() {
        var batch = MSSQLStreamBatchSize()
        for _ in 1..<MSSQLRowLimits.streamBatchSize { batch.add([.string("1")]) }
        #expect(!batch.isFull)
        batch.add([.string("1")])
        #expect(batch.isFull)
    }

    @Test("A batch of large values is full at 1 MiB, and empty again once sent")
    func fullByBytes() {
        var batch = MSSQLStreamBatchSize()
        let half = [MSSQLRawCell.bytes(Data(count: 1 << 19))]
        batch.add(half)
        #expect(!batch.isFull)
        batch.add(half)
        #expect(batch.isFull)
        batch.reset()
        #expect(!batch.isFull)
    }

    @Test("Rows of NULLs take room too")
    func nullsCount() {
        var batch = MSSQLStreamBatchSize()
        let wide = [MSSQLRawCell](repeating: .null, count: 1_024)
        for _ in 0..<50 { batch.add(wide) }
        #expect(batch.isFull)
    }
}
