import Foundation

// How much of a JSON reply a read under a row or byte limit keeps. The server answers the request once, as written:
// only the client stops, so nothing the statement means changes.
public struct JSONReplyLimit: Sendable {
    public enum Step: Sendable, Equatable {
        case member(String)
        case anyElement
    }

    // Where the reply holds its rows: each path names an array, from the top of the document. An empty path is a reply
    // that is itself the array.
    public let rowArrays: [[Step]]
    // The row that crosses `maximumBytes` is kept, and none after it.
    public let maximumRows: Int
    public let maximumBytes: Int
    // The bytes of the cells one row shows, or fewer where the row alone does not tell. Nil for an element that shows
    // no row.
    public let rowBytes: @Sendable (Data) -> Int?
    // The bytes each row of an array shows from the object that holds the array, handed over as far as it was read.
    public let sharedBytes: @Sendable (Data) -> Int
    // Whether the shortened reply already holds all its decoder needs. When it does not, the rest is read for its other
    // members and its rows are dropped.
    public let isEnough: @Sendable (Data) -> Bool

    // `rowCap` and `byteLimit` as the host passes them. One row past the cap tells a cut reply from one that ended
    // there.
    public init(
        rowArrays: [[Step]],
        rowCap: Int?,
        byteLimit: Int,
        isEnough: @escaping @Sendable (Data) -> Bool = { _ in true },
        sharedBytes: @escaping @Sendable (Data) -> Int = { _ in 0 },
        rowBytes: @escaping @Sendable (Data) -> Int?
    ) {
        let cap = rowCap.flatMap { $0 > 0 ? $0 : nil } ?? .max
        self.init(
            rowArrays: rowArrays, maximumRows: cap == .max ? cap : cap + 1, maximumBytes: byteLimit,
            isEnough: isEnough, sharedBytes: sharedBytes, rowBytes: rowBytes
        )
    }

    private init(
        rowArrays: [[Step]],
        maximumRows: Int,
        maximumBytes: Int,
        isEnough: @escaping @Sendable (Data) -> Bool,
        sharedBytes: @escaping @Sendable (Data) -> Int,
        rowBytes: @escaping @Sendable (Data) -> Int?
    ) {
        self.rowArrays = rowArrays
        self.maximumRows = maximumRows
        self.maximumBytes = maximumBytes
        self.isEnough = isEnough
        self.sharedBytes = sharedBytes
        self.rowBytes = rowBytes
    }

    // The same limit for a reply whose later members count wherever its rows end, such as one that answers several
    // queries: the rows past the limit are dropped as they arrive, and the rest is read.
    public func readingToTheEnd() -> JSONReplyLimit {
        JSONReplyLimit(
            rowArrays: rowArrays, maximumRows: maximumRows, maximumBytes: maximumBytes,
            isEnough: { _ in false }, sharedBytes: sharedBytes, rowBytes: rowBytes
        )
    }

    // What is left for the next reply of a read that takes several. Only for a read an earlier reply did not cut.
    public func less(rows: Int, bytes: Int) -> JSONReplyLimit {
        JSONReplyLimit(
            rowArrays: rowArrays,
            maximumRows: maximumRows == .max ? .max : max(1, maximumRows - rows),
            maximumBytes: max(0, maximumBytes - bytes),
            isEnough: isEnough,
            sharedBytes: sharedBytes,
            rowBytes: rowBytes
        )
    }
}

// A reply as a limited read kept it: valid JSON when the reply was, with fewer rows where `isCut`.
public struct LimitedJSONReply: Sendable {
    public let body: Data
    public let isCut: Bool
    public let rows: Int
    public let bytes: Int

    public init(body: Data, isCut: Bool, rows: Int, bytes: Int) {
        self.body = body
        self.isCut = isCut
        self.rows = rows
        self.bytes = bytes
    }
}
