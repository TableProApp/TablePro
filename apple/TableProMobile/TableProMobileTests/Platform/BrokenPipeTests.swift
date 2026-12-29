import Darwin
import Testing

struct BrokenPipeTests {
    @Test("Writing to a connection the other side closed fails and leaves the app running")
    func writeToAClosedConnectionFails() throws {
        var current = sigaction()
        try #require(sigaction(SIGPIPE, nil, &current) == 0)
        // Checked first, because with the default action the write below would end the test run.
        let handler = unsafeBitCast(current.__sigaction_u.__sa_handler, to: Int.self)
        try #require(handler == unsafeBitCast(SIG_IGN, to: Int.self))

        var ends: [Int32] = [-1, -1]
        try #require(socketpair(AF_UNIX, SOCK_STREAM, 0, &ends) == 0)
        defer { Darwin.close(ends[0]) }
        Darwin.close(ends[1])

        let written = Darwin.write(ends[0], "x", 1)
        let failure = errno
        #expect(written == -1)
        #expect(failure == EPIPE)
    }
}
