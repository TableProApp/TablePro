import Foundation
import TableProWireIO

// An InfluxQL body from 1.x or the 2.x compatibility API, read only until its rows pass a row or byte limit. Each row
// reads as `decodeV1JSON` gives it. Several measurements add a column that names them, so a statement that may read more
// than one is read to the end with the rows past the limit dropped.
public struct InfluxBoundedJSON {
    private var reader: JSONReplyReader

    public init(statement: String, rowLimit: Int, byteLimit: Int) {
        let limit = JSONReplyLimit(
            rowArrays: [[.member("results"), .anyElement, .member("series"), .anyElement, .member("values")]],
            rowCap: rowLimit,
            byteLimit: byteLimit,
            sharedBytes: Self.tagBytes
        ) { values in
            let cells = (try? JSONSerialization.jsonObject(with: values)) as? [Any]
            return cells?.reduce(0) { $0 + (InfluxResponseDecoder.text($1)?.utf8.count ?? 0) } ?? 0
        }
        reader = JSONReplyReader(InfluxQLText.readsOneMeasurement(statement) ? limit : limit.readingToTheEnd())
    }

    // Nothing after this point is needed.
    public var isFinished: Bool { reader.isFinished }
    public var isTruncated: Bool { reader.isCut }

    public mutating func consume(_ chunk: Data) {
        reader.read(chunk)
    }

    // Every row of a series shows its tags. A value column of the same name is shown in the tag's place.
    private static func tagBytes(of series: Data) -> Int {
        guard let series = (try? JSONSerialization.jsonObject(with: series)) as? [String: Any],
              let tags = series["tags"] as? [String: Any] else { return 0 }
        let columns = Set(series["columns"] as? [String] ?? [])
        return tags.reduce(0) { total, tag in
            columns.contains(tag.key) ? total : total + (InfluxResponseDecoder.text(tag.value)?.utf8.count ?? 0)
        }
    }

    public func finish() throws -> InfluxResultTable {
        try InfluxResponseDecoder.decodeV1JSON(reader.reply().body)
    }
}
