// The first rows of a result the client sorts, up to the row that crosses a byte limit. Every row still has to be read,
// since the last one can sort first, but no more than about twice the rows it returns are held at once.
public struct LeadingRows<Row> {
    private struct Entry {
        let row: Row
        let bytes: Int
    }

    private let maximumRows: Int
    private let maximumBytes: Int
    private let precedes: (Row, Row) -> Bool
    private let rowBytes: (Row) -> Int

    // Sorted and cut, then the rows added since, which are merged in once there are as many.
    private var leading: [Entry] = []
    private var isFull = false
    private var added: [Entry] = []
    private var addedBytes = 0
    private var isCut = false

    private static var smallestMerge: Int { 256 }

    // Rows neither of which precedes the other keep the order they were added in.
    public init(
        maximumRows: Int,
        maximumBytes: Int,
        precedes: @escaping (Row, Row) -> Bool,
        rowBytes: @escaping (Row) -> Int
    ) {
        self.maximumRows = max(0, maximumRows)
        self.maximumBytes = maximumBytes
        self.precedes = precedes
        self.rowBytes = rowBytes
    }

    public mutating func add(_ row: Row) {
        if isFull, leading.last.map({ !precedes(row, $0.row) }) ?? true {
            isCut = true
            return
        }
        let bytes = max(0, rowBytes(row))
        added.append(Entry(row: row, bytes: bytes))
        addedBytes += bytes
        if added.count >= max(Self.smallestMerge, leading.count) || addedBytes > maximumBytes { merge() }
    }

    // `isCut` when the sorted result holds more than `rows`.
    public mutating func finish() -> (rows: [Row], isCut: Bool) {
        merge()
        return (leading.map(\.row), isCut)
    }

    private mutating func merge() {
        guard !added.isEmpty else { return }
        let sorted = (leading + added).enumerated().sorted { lhs, rhs in
            precedes(lhs.element.row, rhs.element.row)
                || (!precedes(rhs.element.row, lhs.element.row) && lhs.offset < rhs.offset)
        }
        added.removeAll(keepingCapacity: true)
        addedBytes = 0
        leading.removeAll(keepingCapacity: true)
        isFull = maximumRows == 0
        var bytes = 0
        for (_, entry) in sorted {
            if isFull {
                isCut = true
                break
            }
            leading.append(entry)
            bytes += entry.bytes
            isFull = bytes > maximumBytes || leading.count >= maximumRows
        }
    }
}
