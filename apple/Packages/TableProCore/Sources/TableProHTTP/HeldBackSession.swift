import Foundation

public enum HeldBackReadError: LocalizedError, Equatable, Sendable {
    case serverClosed(waitedSeconds: Int)
    case timedOut(waitedSeconds: Int)

    public var errorDescription: String? {
        switch self {
        case .serverClosed(let seconds):
            return String(
                format: String(localized: "The server closed the connection after its rows waited %lld seconds to be written. Try a faster destination, or fewer rows at a time."),
                Int64(seconds)
            )
        case .timedOut(let seconds):
            return String(
                format: String(localized: "The read timed out after its rows waited %lld seconds to be written. Try a faster destination, or fewer rows at a time."),
                Int64(seconds)
            )
        }
    }
}

// The session of one streamed answer, which stops downloading while its reader is behind. It holds the delegate queue,
// so nothing else may run on the session. `URLSessionTask.suspend()` does not do this: on macOS 27.0 80 of 80 answers
// of 60 MB went on arriving after it, up to the whole answer in memory, where this kept 5.4 MB at most. A stream task
// (`becomeStream`) reports an answer cut off halfway as a complete one.
public final class HeldBackSession: @unchecked Sendable {
    // What may wait in memory before the download stops. The chunk that reaches it comes on top.
    public static let waitingByteLimit = 4_194_304

    public let urlSession: URLSession
    private let queue = OperationQueue()
    private let waitingByteLimit: Int
    private let reportedWait: Duration
    private let now: @Sendable () -> ContinuousClock.Instant
    private let lock = NSLock()
    private var waitingBytes = 0
    private var heldSince: ContinuousClock.Instant?
    private var releasedAt: ContinuousClock.Instant?
    private var longestWait = Duration.zero
    // Of the holds that followed each other closely. A chunk that arrived before a hold may be handed over after it,
    // so a chunk doesn't end the count.
    private var recentWait = Duration.zero
    private var isFinished = false

    // `session` lends its configuration and its delegate, so the server's certificate is checked the same way. The time
    // a reader holds the download counts against the resource timeout, so that goes back to the system's seven days.
    // A connection lost after a wait shorter than `reportedWait` was lost for another reason.
    public convenience init(
        like session: URLSession,
        waitingByteLimit: Int = HeldBackSession.waitingByteLimit,
        reportedWait: Duration = .seconds(5)
    ) {
        self.init(
            like: session, waitingByteLimit: waitingByteLimit, reportedWait: reportedWait, now: { ContinuousClock.now }
        )
    }

    init(
        like session: URLSession,
        waitingByteLimit: Int = HeldBackSession.waitingByteLimit,
        reportedWait: Duration = .seconds(5),
        now: @escaping @Sendable () -> ContinuousClock.Instant
    ) {
        self.waitingByteLimit = waitingByteLimit
        self.reportedWait = reportedWait
        self.now = now
        queue.maxConcurrentOperationCount = 1
        let configuration = session.configuration
        configuration.timeoutIntervalForResource = URLSessionConfiguration.default.timeoutIntervalForResource
        urlSession = URLSession(configuration: configuration, delegate: session.delegate, delegateQueue: queue)
    }

    // For an owner that never got to `finish`: the system keeps a session, and the delegate it borrowed, until then.
    deinit {
        queue.isSuspended = false
        urlSession.finishTasksAndInvalidate()
    }

    // Call it before the reader can see the chunk.
    public func received(_ byteCount: Int) {
        lock.withLock {
            waitingBytes += byteCount
            holdOrRelease()
        }
    }

    public func finishedReading(_ byteCount: Int) {
        lock.withLock {
            waitingBytes -= byteCount
            holdOrRelease()
        }
    }

    // Always call it: a held queue never reports the task's end, and a session lives until it is invalidated.
    public func finish() {
        lock.withLock {
            isFinished = true
            holdOrRelease()
        }
        urlSession.finishTasksAndInvalidate()
    }

    // The task's error, or what the person has to know when the reader's own pace ended the transfer.
    public func explained(_ error: any Error, requestTimeout: TimeInterval) -> any Error {
        let (longest, recent, sinceRelease) = lock.withLock {
            (longestWait, recentWait, releasedAt.map { now() - $0 } ?? .zero)
        }
        switch (error as? URLError)?.code {
        case .networkConnectionLost, .cannotParseResponse:
            guard longest >= reportedWait else { return error }
            return HeldBackReadError.serverClosed(waitedSeconds: Int(longest.components.seconds))
        case .timedOut:
            // A timeout that ran out during a hold is handed over right after it. A silent server's comes a whole
            // timeout later.
            let half = Duration.seconds(requestTimeout / 2)
            guard recent >= half, sinceRelease < half else { return error }
            return HeldBackReadError.timedOut(waitedSeconds: max(Int(longest.components.seconds), Int(requestTimeout)))
        default:
            return error
        }
    }

    // Under the lock.
    private func holdOrRelease() {
        let holds = !isFinished && waitingBytes >= waitingByteLimit
        let now = now()
        if holds, heldSince == nil {
            if let releasedAt, now - releasedAt > .seconds(1) { recentWait = .zero }
            heldSince = now
            queue.isSuspended = true
        } else if !holds, let since = heldSince {
            let wait = now - since
            heldSince = nil
            releasedAt = now
            longestWait = max(longestWait, wait)
            recentWait += wait
            queue.isSuspended = false
        }
    }
}
