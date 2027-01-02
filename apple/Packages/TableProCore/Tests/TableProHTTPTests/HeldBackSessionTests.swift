import Foundation
@testable import TableProHTTP
import TableProTestSupport
import TableProTLSClientIdentity
import TableProTLSTestFixtures
import Testing

@Suite(.timeLimit(.minutes(2)))
struct HeldBackSessionTests {
    // A reader that keeps its chunks in a stream, as the drivers' do, and knows the most that ever waited there.
    private final class Reader: NSObject, URLSessionDataDelegate, @unchecked Sendable {
        private let held: HeldBackSession
        private let request: URLRequest
        private let lock = NSLock()
        private var waiting = 0
        private var mostWaiting = 0
        private let chunks: AsyncThrowingStream<Data, any Error>
        private let continuation: AsyncThrowingStream<Data, any Error>.Continuation
        let task: URLSessionDataTask

        var peak: Int { lock.withLock { mostWaiting } }
        var isHeld: Bool { held.urlSession.delegateQueue.isSuspended }

        init(_ held: HeldBackSession, _ request: URLRequest) {
            self.held = held
            self.request = request
            (chunks, continuation) = AsyncThrowingStream<Data, any Error>.makeStream()
            task = held.urlSession.dataTask(with: request)
            super.init()
            task.delegate = self
        }

        // `pause` runs once, with the first chunk in hand.
        func read(pause: () async throws -> Void = {}) async throws -> Int {
            defer {
                task.cancel()
                held.finish()
            }
            task.resume()
            var total = 0
            for try await chunk in chunks {
                if total == 0 { try await pause() }
                total += chunk.count
                lock.withLock { waiting -= chunk.count }
                held.finishedReading(chunk.count)
            }
            return total
        }

        func urlSession(_ session: URLSession, dataTask: URLSessionDataTask, didReceive data: Data) {
            lock.withLock {
                waiting += data.count
                mostWaiting = max(mostWaiting, waiting)
            }
            held.received(data.count)
            continuation.yield(data)
        }

        func urlSession(_ session: URLSession, task: URLSessionTask, didCompleteWithError error: (any Error)?) {
            continuation.finish(throwing: error.map { held.explained($0, requestTimeout: request.timeoutInterval) })
        }
    }

    private final class TrustingDelegate: NSObject, URLSessionDelegate, @unchecked Sendable {
        private let lock = NSLock()
        private var answered = 0
        var challenges: Int { lock.withLock { answered } }

        func urlSession(
            _ session: URLSession,
            didReceive challenge: URLAuthenticationChallenge,
            completionHandler: @escaping (URLSession.AuthChallengeDisposition, URLCredential?) -> Void
        ) {
            lock.withLock { answered += 1 }
            completionHandler(.useCredential, challenge.protectionSpace.serverTrust.map(URLCredential.init(trust:)))
        }
    }

    // Time the session reads, which moves only when a case moves it.
    private final class SteppedTime: @unchecked Sendable {
        private let lock = NSLock()
        private var current = ContinuousClock.now

        var now: ContinuousClock.Instant { lock.withLock { current } }

        func advance(by duration: Duration) {
            lock.withLock { current += duration }
        }
    }

    // One chunk comes on top of the limit, and the system hands over up to a few megabytes at once.
    private static let mostThatMayWait = HeldBackSession.waitingByteLimit + 8_388_608

    private static func request(_ server: LargeAnswerServer, scheme: String = "http", timeout: TimeInterval = 60) throws -> URLRequest {
        var request = URLRequest(url: try #require(URL(string: "\(scheme)://127.0.0.1:\(server.port)/")))
        request.timeoutInterval = timeout
        return request
    }

    private static func waitUntilHeld(_ reader: Reader) async throws {
        try await waitUntil { reader.isHeld }
    }

    @Test("A download waits for its reader instead of piling up, and the answer still arrives whole")
    func waitsForTheReader() async throws {
        let server = try LargeAnswerServer(chunkCount: 400)
        try await server.start()
        defer { server.stop() }
        let reader = Reader(HeldBackSession(like: URLSession(configuration: .ephemeral)), try Self.request(server))

        let total = try await reader.read {
            try await Self.waitUntilHeld(reader)
            // Long enough for the rest of the answer, were it still on its way.
            try await Task.sleep(for: .seconds(1))
        }
        #expect(total == server.byteCount)
        #expect(reader.peak <= Self.mostThatMayWait)
    }

    @Test("The delegate it borrows answers the server's certificate, and the download waits over TLS too")
    func answersTheCertificateChallenge() async throws {
        let identity = try TLSClientIdentity.credential(
            certificate: Data(TLSTestFixtures.serverCertificate.utf8),
            privateKey: Data(TLSTestFixtures.serverKey.utf8)
        ).identity
        let server = try LargeAnswerServer(chunkCount: 200, identity: try #require(identity))
        try await server.start()
        defer { server.stop() }
        let delegate = TrustingDelegate()
        let session = URLSession(configuration: .ephemeral, delegate: delegate, delegateQueue: nil)
        defer { session.invalidateAndCancel() }
        let reader = Reader(HeldBackSession(like: session), try Self.request(server, scheme: "https"))

        let total = try await reader.read { try await Self.waitUntilHeld(reader) }
        #expect(total == server.byteCount)
        #expect(delegate.challenges == 1)
        #expect(reader.peak <= Self.mostThatMayWait)
    }

    @Test("A read cancelled while its download waits ends, and lets go of the delegate it borrowed")
    func cancelWhileHeld() async throws {
        let server = try LargeAnswerServer(chunkCount: 400)
        try await server.start()
        defer { server.stop() }
        // Not the session itself: the system keeps any that carried data a few seconds longer.
        weak var borrowed: TrustingDelegate?
        do {
            let delegate = TrustingDelegate()
            borrowed = delegate
            let session = URLSession(configuration: .ephemeral, delegate: delegate, delegateQueue: nil)
            let reader = Reader(HeldBackSession(like: session), try Self.request(server))
            session.invalidateAndCancel()
            let read = Task { try await reader.read { try await Task.sleep(for: .seconds(60)) } }
            try await Self.waitUntilHeld(reader)
            read.cancel()
            await #expect(throws: CancellationError.self) { try await read.value }
            try await waitUntil { reader.task.state == .completed }
        }
        try await waitUntil { borrowed == nil }
    }

    @Test("A connection the server closed on a slow reader says so, with the time its rows waited")
    func namesTheReasonTheServerClosed() async throws {
        let server = try LargeAnswerServer(chunkCount: 400, givesUpAfter: .milliseconds(500))
        try await server.start()
        defer { server.stop() }
        let time = SteppedTime()
        let held = HeldBackSession(
            like: URLSession(configuration: .ephemeral), reportedWait: .seconds(1), now: { time.now }
        )
        let reader = Reader(held, try Self.request(server))

        let error = await #expect(throws: HeldBackReadError.self) {
            try await reader.read {
                try await Self.waitUntilHeld(reader)
                try await waitUntil { server.gaveUp }
                time.advance(by: .seconds(2))
            }
        }
        #expect(error == .serverClosed(waitedSeconds: 2))
    }

    @Test("A read that timed out on its own reader says so, with the time its rows waited")
    func namesTheReasonTheReadTimedOut() async throws {
        let server = try LargeAnswerServer(chunkCount: 400)
        try await server.start()
        defer { server.stop() }
        let time = SteppedTime()
        let held = HeldBackSession(like: URLSession(configuration: .ephemeral), now: { time.now })
        let reader = Reader(held, try Self.request(server, timeout: 1))

        let error = await #expect(throws: HeldBackReadError.self) {
            try await reader.read {
                try await Self.waitUntilHeld(reader)
                try await waitUntil { reader.task.state == .completed }
                time.advance(by: .seconds(3))
            }
        }
        #expect(error == .timedOut(waitedSeconds: 3))
    }

    @Test("A server that falls silent is still reported as a timeout")
    func silentServerStaysATimeout() async throws {
        let server = try LargeAnswerServer(chunkCount: 400, stallsAfterChunks: 2)
        try await server.start()
        defer { server.stop() }
        let reader = Reader(
            HeldBackSession(like: URLSession(configuration: .ephemeral)), try Self.request(server, timeout: 1)
        )
        let error = await #expect(throws: URLError.self) { try await reader.read() }
        #expect(error?.code == .timedOut)
    }

    @Test("Time a reader takes is not held against the limit on a whole answer")
    func longAnswersKeepTheSystemsResourceLimit() {
        let configuration = URLSessionConfiguration.ephemeral
        configuration.timeoutIntervalForResource = 3_600
        let held = HeldBackSession(like: URLSession(configuration: configuration))
        defer { held.finish() }
        #expect(held.urlSession.configuration.timeoutIntervalForResource == URLSessionConfiguration.default.timeoutIntervalForResource)
    }
}
