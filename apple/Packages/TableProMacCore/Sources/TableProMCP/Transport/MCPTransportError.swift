import Foundation

public enum MCPTransportError: Error, Sendable, Equatable {
    case closed
    case malformedFrame(detail: String)
    case writeFailed(detail: String)
    case readFailed(detail: String)
    case invalidEndpoint
    case authentication(httpStatus: Int, message: String)
    case sessionExpired
    case unreachable(detail: String)
    case timeout
}
