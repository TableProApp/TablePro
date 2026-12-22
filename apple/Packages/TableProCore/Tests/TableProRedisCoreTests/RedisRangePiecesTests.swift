import Foundation
import Testing

@testable import TableProRedisCore

struct RedisRangePiecesTests {
    @Test("A range from a start of 0 or more to -1, or to a stop past its start, has leading runs")
    func rangesWithLeadingRuns() {
        #expect(RedisRangePieces.hasLeadingRuns(start: 0, stop: -1))
        #expect(RedisRangePieces.hasLeadingRuns(start: 3, stop: 3))
        #expect(RedisRangePieces.hasLeadingRuns(start: 3, stop: 100))
    }

    @Test("A negative start, a negative stop other than -1, or a stop before the start has no leading run")
    func rangesWithoutLeadingRuns() {
        #expect(!RedisRangePieces.hasLeadingRuns(start: -3, stop: -1))
        #expect(!RedisRangePieces.hasLeadingRuns(start: 0, stop: -2))
        #expect(!RedisRangePieces.hasLeadingRuns(start: 5, stop: 2))
        #expect(!RedisRangePieces.hasLeadingRuns(start: Int.min, stop: Int.min))
    }

    @Test("A leading run stops its count of elements after the start")
    func leadingStop() {
        #expect(RedisRangePieces.leadingStop(start: 0, stop: -1, count: 16) == 15)
        #expect(RedisRangePieces.leadingStop(start: 2, stop: -1, count: 16) == 17)
        #expect(RedisRangePieces.leadingStop(start: 0, stop: 16, count: 16) == 15)
    }

    @Test("A run that reaches the range's stop, or the largest index, is the range itself")
    func runCoversTheRange() {
        #expect(RedisRangePieces.leadingStop(start: 0, stop: 15, count: 16) == nil)
        #expect(RedisRangePieces.leadingStop(start: 2, stop: 10, count: 16) == nil)
        #expect(RedisRangePieces.leadingStop(start: Int.max - 1, stop: -1, count: 16) == nil)
    }

    @Test("The ID after an entry's raises its sequence")
    func nextSequence() {
        #expect(RedisRangePieces.streamID(after: "1526985054069-0") == "1526985054069-1")
    }

    @Test("The ID after the last sequence of a millisecond starts the next millisecond")
    func nextMillisecond() {
        #expect(RedisRangePieces.streamID(after: "7-\(UInt64.max)") == "8-0")
    }

    @Test("Nothing follows the last ID, and text that is no whole ID has no successor")
    func noSuccessor() {
        #expect(RedisRangePieces.streamID(after: "\(UInt64.max)-\(UInt64.max)") == nil)
        #expect(RedisRangePieces.streamID(after: "1526985054069") == nil)
        #expect(RedisRangePieces.streamID(after: "-") == nil)
        #expect(RedisRangePieces.streamID(after: "1-2-3") == nil)
    }
}
