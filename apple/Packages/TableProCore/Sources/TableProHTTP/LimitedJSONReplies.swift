import Foundation
import TableProWireIO

public extension URLSession {
    // One request whose JSON reply is read only until its rows cross `limit`. Then the transfer is cancelled, so the
    // rest never reaches the client. A status outside 2xx carries a message instead of rows and is read whole.
    // Cancelling ends it with `URLError.cancelled` as `data(for:delegate:startGate:)` does, and `startGate` follows the
    // same rule.
    @concurrent
    func limitedJSONReply(
        for request: URLRequest,
        delegate: any URLSessionTaskDelegate,
        startGate: RequestStartGate,
        limit: JSONReplyLimit
    ) async throws -> (LimitedJSONReply, URLResponse) {
        try await withTaskCancellationHandler {
            let (body, response) = try await bytes(for: request, delegate: delegate)
            // The sequence cancels nothing when its reader leaves early. After the end this does nothing.
            defer { body.task.cancel() }
            let answersRows = (response as? HTTPURLResponse).map { (200 ..< 300).contains($0.statusCode) } ?? false
            var reader = JSONReplyReader(limit)
            var whole = Data()
            // A byte at a time, so a server that pauses after the last row needed is not waited for.
            for try await byte in body {
                guard answersRows else {
                    whole.append(byte)
                    continue
                }
                reader.read(byte)
                if reader.isFinished { break }
            }
            // Cancelled while the last row was measured, with no byte left to wait for.
            if Task.isCancelled { throw URLError(.cancelled) }
            guard answersRows else {
                return (LimitedJSONReply(body: whole, isCut: false, rows: 0, bytes: 0), response)
            }
            return (reader.reply(), response)
        } onCancel: {
            startGate.cancel()
        }
    }
}
