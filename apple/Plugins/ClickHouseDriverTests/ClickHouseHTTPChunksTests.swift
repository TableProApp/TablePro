import Testing

struct ClickHouseHTTPChunksTests {
    private typealias Backlog = ClickHouseHTTPChunks.Backlog

    // URLSession can lose the end of a transfer paused as its last bytes arrive.
    @Test("A download the reader keeps up with is never paused")
    func keepsGoingForAReaderThatKeepsUp() {
        var backlog = Backlog()
        for _ in 0 ..< 1_000 {
            #expect(!backlog.received(85_000))
            #expect(!backlog.finishedReading(85_000))
        }
    }

    @Test("A download pauses once for a reader far behind, and goes on when it has caught up")
    func pausesFarBehind() {
        var backlog = Backlog()
        #expect(!backlog.received(Backlog.pauseByteCount - 1))
        #expect(backlog.received(1))
        #expect(!backlog.received(100))
        #expect(!backlog.finishedReading(Backlog.pauseByteCount - Backlog.resumeByteCount))
        #expect(backlog.finishedReading(100))
        #expect(!backlog.finishedReading(Backlog.resumeByteCount))
    }
}
