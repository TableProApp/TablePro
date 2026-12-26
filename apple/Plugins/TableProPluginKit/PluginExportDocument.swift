import Foundation

/// A field's stored value and its display cell travel together so masking can replace the former.
public struct PluginExportField: Codable, Equatable, Sendable {
    public let name: String
    public let canonicalJSON: String
    public let typeName: String
    public let cellValue: PluginCellValue

    public init(name: String, canonicalJSON: String, typeName: String, cellValue: PluginCellValue) {
        self.name = name
        self.canonicalJSON = canonicalJSON
        self.typeName = typeName
        self.cellValue = cellValue
    }
}

/// Where a document's fields come from when they are built on demand.
///
/// A driver that can read a stored document again hands one of these over, so a result nobody exports never pays for
/// its export fields. Each call has to give the same fields, since a document may be read more than once or never.
public protocol PluginExportFieldSource: Equatable, Sendable {
    /// The names in stored order, for a check that needs no values.
    var fieldNames: [String] { get }

    func makeFields() -> [PluginExportField]
}

/// Field order and stored nulls are part of a document, even when its grid has sampled columns.
public struct PluginExportDocument: Codable, Equatable, Sendable {
    private enum Content: Sendable {
        case fields([PluginExportField])
        case source(any PluginExportFieldSource)
    }

    private enum CodingKeys: String, CodingKey {
        case fields
        case bsonSizeUpperBound
    }

    private let content: Content

    /// The driver measures stored BSON bytes; masking can grow the value, so exporters need a bound
    /// that callers increase when replacing fields. Nil means batch sizing must treat this document alone.
    public let bsonSizeUpperBound: Int?

    public init(fields: [PluginExportField], bsonSizeUpperBound: Int? = nil) {
        content = .fields(fields)
        self.bsonSizeUpperBound = bsonSizeUpperBound
    }

    /// A document whose fields are built each time they are read, and never kept.
    public init(source: some PluginExportFieldSource, bsonSizeUpperBound: Int?) {
        content = .source(source)
        self.bsonSizeUpperBound = bsonSizeUpperBound
    }

    /// Built on every read for a document with a source, so read it once and keep the array while you need it.
    public var fields: [PluginExportField] {
        switch content {
        case .fields(let fields): fields
        case .source(let source): source.makeFields()
        }
    }

    public var fieldNames: [String] {
        switch content {
        case .fields(let fields): fields.map(\.name)
        case .source(let source): source.fieldNames
        }
    }

    public init(from decoder: any Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        content = .fields(try container.decode([PluginExportField].self, forKey: .fields))
        bsonSizeUpperBound = try container.decodeIfPresent(Int.self, forKey: .bsonSizeUpperBound)
    }

    public func encode(to encoder: any Encoder) throws {
        var container = encoder.container(keyedBy: CodingKeys.self)
        try container.encode(fields, forKey: .fields)
        try container.encodeIfPresent(bsonSizeUpperBound, forKey: .bsonSizeUpperBound)
    }

    public static func == (lhs: PluginExportDocument, rhs: PluginExportDocument) -> Bool {
        guard lhs.bsonSizeUpperBound == rhs.bsonSizeUpperBound else { return false }
        if case .source(let left) = lhs.content, case .source(let right) = rhs.content, left.isSame(as: right) {
            return true
        }
        return lhs.fields == rhs.fields
    }

    public var canonicalJSON: String {
        let members = fields.map { field in
            let key = PluginExportDocument.jsonString(field.name)
            return key + ":" + field.canonicalJSON
        }
        return "{" + members.joined(separator: ",") + "}"
    }

    public static func jsonString(_ value: String) -> String {
        var encoded = "\""
        for scalar in value.unicodeScalars {
            switch scalar.value {
            case 0x22: encoded += "\\\""
            case 0x5C: encoded += "\\\\"
            case 0...0x1F: encoded += String(format: "\\u%04x", scalar.value)
            default: encoded.unicodeScalars.append(scalar)
            }
        }
        return encoded + "\""
    }
}

private extension PluginExportFieldSource {
    func isSame(as other: any PluginExportFieldSource) -> Bool {
        (other as? Self) == self
    }
}

public enum PluginExportStreamElement: Sendable {
    case header(PluginStreamHeader)
    case rows([PluginRow], documents: [PluginExportDocument]?)

    // Both adapters read the inner stream only when their own consumer asks for an element. A task pumping one stream
    // into another kept every row a slow writer had not taken yet.
    public static func wrapping(
        _ stream: AsyncThrowingStream<PluginStreamElement, Error>
    ) -> AsyncThrowingStream<PluginExportStreamElement, Error> {
        let source = PulledStream(stream)
        return AsyncThrowingStream(unfolding: {
            guard let element = try await source.next() else { return nil }
            switch element {
            case .header(let header): return .header(header)
            case .rows(let rows): return .rows(rows, documents: nil)
            }
        })
    }

    public static func cells(
        _ stream: AsyncThrowingStream<PluginExportStreamElement, Error>
    ) -> AsyncThrowingStream<PluginStreamElement, Error> {
        let source = PulledStream(stream)
        let shape = CellStreamShape()
        return AsyncThrowingStream(unfolding: {
            guard let element = try await source.next() else { return nil }
            switch element {
            case .header(let header):
                shape.columns = Set(header.columns.map { Data($0.utf8) })
                shape.columnCount = header.columns.count
                return .header(header)
            case .rows(let rows, let documents):
                if let documents {
                    guard let columns = shape.columns, documents.count == rows.count,
                          rows.allSatisfy({ $0.count == shape.columnCount }) else {
                        throw PluginExportError.exportFailed(String(localized: "Export documents do not match their columns and rows", bundle: .main))
                    }
                    // Fixed columns cannot carry a field the cursor first returned after its sample.
                    guard documents.allSatisfy({ document in
                        document.fieldNames.allSatisfy { columns.contains(Data($0.utf8)) }
                    }) else {
                        throw PluginExportError.exportFailed(String(localized: "The column stream cannot represent every document field", bundle: .main))
                    }
                }
                return .rows(rows)
            }
        })
    }
}

// One consumer reads the adapter, so one call at a time reaches the iterator.
private final class PulledStream<Element: Sendable>: @unchecked Sendable {
    private var iterator: AsyncThrowingStream<Element, Error>.AsyncIterator

    init(_ stream: AsyncThrowingStream<Element, Error>) {
        iterator = stream.makeAsyncIterator()
    }

    func next() async throws -> Element? {
        try await iterator.next()
    }
}

private final class CellStreamShape: @unchecked Sendable {
    var columns: Set<Data>?
    var columnCount = 0
}
