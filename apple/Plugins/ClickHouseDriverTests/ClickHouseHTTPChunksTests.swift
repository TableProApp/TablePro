import Testing

struct ClickHouseHTTPChunksTests {
    private typealias Backlog = ClickHouseHTTPChunks.Backlog

    // URLSession can lose the end of a transfer paused as its last bytes arrive.
    @Test("A download the reader keeps up with is never paused")
    func keepsGoingForAReaderThatKeepsUp() {
        var backlog = Backlog()
        for _ in 0 ..< 1_000 {
            let pauses = backlog.received(85_000)
            let resumes = backlog.finishedReading(85_000)
            #expect(!pauses)
            #expect(!resumes)
        }
    }

    @Test("A download pauses once for a reader far behind, and goes on when it has caught up")
    func pausesFarBehind() {
        var backlog = Backlog()
        let pauses = [
            backlog.received(Backlog.pauseByteCount - 1),
            backlog.received(1),
            backlog.received(100)
        ]
        #expect(pauses == [false, true, false])

        let resumes = [
            backlog.finishedReading(Backlog.pauseByteCount - Backlog.resumeByteCount),
            backlog.finishedReading(100),
            backlog.finishedReading(Backlog.resumeByteCount)
        ]
        #expect(resumes == [false, true, false])
    }
}
