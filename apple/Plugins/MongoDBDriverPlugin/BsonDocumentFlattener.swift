//
//  BsonDocumentFlattener.swift
//  TablePro
//
//  Converts MongoDB documents into flat tabular format for QueryResult.
//  Handles schema-less documents by unioning all field names across documents.
//

import Foundation
import os
import TableProNumberFormatting
import TableProPluginKit

nonisolated enum BsonValueKind: Hashable {
    case double
    case string
    case document
    case array
    case binary(subtype: UInt8)
    case boolean
    case date
    case null
    case int32
    case int64
    case decimal128
    case objectId
    case uuid
    case legacyUuid

    var isUuid: Bool {
        switch self {
        case .uuid, .legacyUuid: return true
        default: return false
        }
    }
}

/// Documents as Swift values beside the canonical Extended JSON tree each was read with. The
/// dictionaries have lost the stored field order and which numeric type each number was; the tree
/// has not.
nonisolated struct MongoReadDocuments {
    let documents: [MongoReadDocument]
    let dictionaries: [[String: Any]]
    let canonical: [MongoDocumentText?]
    /// Each document's compact canonical `_id`, the row locator when the documents are stored ones.
    let identifiers: [String?]
    // The row locators the grid gets, set only when the documents are whole stored ones.
    var locators: [String?]?

    init(_ documents: [MongoReadDocument]) {
        self.documents = documents
        dictionaries = documents.map(\.dictionary)
        canonical = documents.map(\.canonical)
        identifiers = documents.map(\.identifier)
    }
}

nonisolated struct BsonDocumentFlattener {
    // MARK: - Public API

    /// Union of all field names across all documents.
    /// `_id` is always first, then other fields in first-seen order.
    static func unionColumns(from documents: [[String: Any]]) -> [String] {
        var seen = Set<String>()
        var ordered: [String] = []

        // Ensure _id is always first if present
        for doc in documents {
            if doc["_id"] != nil && !seen.contains("_id") {
                seen.insert("_id")
                ordered.append("_id")
                break
            }
        }

        // Collect all other fields in first-seen order
        for doc in documents {
            for key in doc.keys.sorted() {
                if !seen.contains(key) {
                    seen.insert(key)
                    ordered.append(key)
                }
            }
        }

        return ordered
    }

    /// Flatten documents into a grid. Missing fields become nil cells.
    /// Nested objects/arrays are serialized as compact JSON strings, taken from each document's
    /// stored text when there is one, so they keep their field order and their BSON types.
    static func flatten(
        documents: [[String: Any]],
        columns: [String],
        kinds: [BsonValueKind],
        representation: MongoDBUuidRepresentation,
        stored canonical: [MongoDocumentText?] = []
    ) -> [[PluginCellValue]] {
        // `indices`, not `enumerated()`: before the OS 26 standard library the enumerated map cannot reserve its count.
        documents.indices.map { offset in
            let doc = documents[offset]
            var stored: [String: MongoDocumentText.Value]?
            return columns.indices.map { index in
                let column = columns[index]
                guard let value = doc[column] else { return PluginCellValue.null }
                if isNestedValue(value), offset < canonical.count, let document = canonical[offset] {
                    if stored == nil { stored = storedMembers(of: document) }
                    if let member = stored?[column] { return .text(nestedDisplayText(member)) }
                }
                let kind = index < kinds.count ? kinds[index] : .string
                return cellValue(for: value, kind: kind, representation: representation)
            }
        }
    }

    /// The columns each document has no field for, by row. A field holding null is there, and only
    /// rows missing something appear.
    static func absentCells(of documents: [[String: Any]], columns: [String]) -> [Int: Set<Int>] {
        var absent: [Int: Set<Int>] = [:]
        for (row, document) in documents.enumerated() {
            let missing = Set(columns.indices.filter { document[columns[$0]] == nil })
            if !missing.isEmpty { absent[row] = missing }
        }
        return absent
    }

    // Code scopes and references can contain typed values too, so their stored text takes the same path.
    private static func isNestedValue(_ value: Any) -> Bool {
        value is [Any] || value is [String: Any]
    }

    private static func storedMembers(of document: MongoDocumentText) -> [String: MongoDocumentText.Value] {
        Dictionary(document.members.map { ($0.key, $0.value) }, uniquingKeysWith: { first, _ in first })
    }

    static func nestedDisplayText(_ canonical: MongoDocumentText.Value) -> String {
        MongoExtendedJsonForm.display(canonical).compactText
    }

    /// Infer the dominant value kind for each column by majority-vote over document values.
    static func columnKinds(
        for columns: [String],
        documents: [[String: Any]],
        representation: MongoDBUuidRepresentation
    ) -> [BsonValueKind] {
        columns.map { column in
            inferValueKind(for: column, in: documents, representation: representation)
        }
    }

    static func cellValue(
        for value: Any,
        kind: BsonValueKind,
        representation: MongoDBUuidRepresentation
    ) -> PluginCellValue {
        if let binary = value as? MongoDBBinaryValue {
            guard kind.isUuid,
                  let text = MongoDBUuidCodec.decodedText(for: binary, representation: representation) else {
                return .bytes(binary.data)
            }
            return .text(text)
        }
        if let data = value as? Data {
            return .bytes(data)
        }
        return PluginCellValue.fromOptional(stringValue(for: value, representation: representation))
    }

    static func typeName(for kind: BsonValueKind, representation: MongoDBUuidRepresentation) -> String {
        switch kind {
        case .double: return "FLOAT"
        case .decimal128: return MongoDBDecimal128.columnTypeName
        case .string, .null: return "VARCHAR"
        case .document, .array: return "JSON"
        case .binary(let subtype): return MongoDBUuidCodec.columnTypeName(forSubtype: subtype)
        case .boolean: return "BOOLEAN"
        case .date: return "TIMESTAMP"
        case .int32: return "INTEGER"
        case .int64: return "BIGINT"
        case .objectId: return "ObjectId"
        case .uuid:
            return MongoDBUuidCodec.wrapperTag(
                forSubtype: MongoDBUuidCodec.standardUuidSubtype, representation: representation
            ) ?? "BLOB"
        case .legacyUuid:
            return MongoDBUuidCodec.wrapperTag(
                forSubtype: MongoDBUuidCodec.legacyUuidSubtype, representation: representation
            ) ?? "BLOB"
        }
    }

    // MARK: - Value Serialization

    /// Serialize a single value to its display string representation
    static func stringValue(for value: Any?, representation: MongoDBUuidRepresentation) -> String? {
        guard let value = value else { return nil }

        if value is NSNull { return nil }

        switch value {
        case let str as String:
            return str
        case let num as NSNumber:
            return displayString(for: num)
        case let date as Date:
            return iso8601Text(for: date)
        case let objectId as MongoDBObjectId:
            return objectId.hex
        case let decimal as MongoDBDecimal128:
            return decimal.digits
        case let binary as MongoDBBinaryValue:
            return binaryString(for: binary, representation: representation)
        case let data as Data:
            return MongoDBUuidCodec.binaryText(for: MongoDBBinaryValue(data: data, subtype: 0))
        case let dict as [String: Any]:
            // Code type: {"$code": "function() {...}"}
            if let code = dict["$code"] as? String {
                if let scope = dict["$scope"] as? [String: Any] {
                    return "Code(\"\(code)\", \(serializeToJson(scope, representation: representation)))"
                }
                return "Code(\"\(code)\")"
            }
            // DBRef convention: {"$ref": "collection", "$id": "..."}
            if let ref = dict["$ref"] as? String, let id = dict["$id"] {
                let idStr = stringValue(for: id, representation: representation) ?? String(describing: id)
                if let db = dict["$db"] as? String {
                    return "DBRef(\"\(ref)\", \(idStr), \"\(db)\")"
                }
                return "DBRef(\"\(ref)\", \(idStr))"
            }
            return serializeToJson(dict, representation: representation)
        case let array as [Any]:
            return serializeToJson(array, representation: representation)
        default:
            return String(describing: value)
        }
    }

    private static func binaryString(
        for binary: MongoDBBinaryValue,
        representation: MongoDBUuidRepresentation
    ) -> String {
        MongoDBUuidCodec.decodedText(for: binary, representation: representation)
            ?? MongoDBUuidCodec.binaryText(for: binary)
    }

    // MARK: - JSON Serialization

    /// Serialize a dictionary or array to compact JSON string
    static func serializeToJson(_ value: Any, representation: MongoDBUuidRepresentation) -> String {
        let sanitized = sanitizeForJson(value, representation: representation)
        guard let json = NumberText.json(from: sanitized, preservesFloatingPointForm: true) else {
            return String(describing: value)
        }
        return json
    }

    static let maxNestedJsonLength = 10_000

    /// Recursively convert every value into a JSON-safe representation
    static func sanitizeForJson(_ value: Any, representation: MongoDBUuidRepresentation) -> Any {
        switch value {
        case let dict as [String: Any]:
            return dict.mapValues { sanitizeForJson($0, representation: representation) }
        case let array as [Any]:
            return array.map { sanitizeForJson($0, representation: representation) }
        case let objectId as MongoDBObjectId:
            return objectId.hex
        case let decimal as MongoDBDecimal128:
            return NumberText.RawNumber(decimal.digits) ?? decimal.digits
        case let binary as MongoDBBinaryValue:
            return binaryString(for: binary, representation: representation)
        case let data as Data:
            return MongoDBUuidCodec.binaryText(for: MongoDBBinaryValue(data: data, subtype: 0))
        case let date as Date:
            return iso8601Text(for: date)
        case is NSNull:
            return value
        case let str as String:
            return str
        case let num as NSNumber:
            return sanitizeNumber(num)
        default:
            return String(describing: value)
        }
    }

    private static let iso8601Formatter = OSAllocatedUnfairLock(uncheckedState: ISO8601DateFormatter())

    // A BSON date holds milliseconds. Text without them names another instant, which an `_id` filter or a
    // value written back would then match or store.
    private static func iso8601Text(for date: Date) -> String {
        // A BSON date can hold any Int64, and one near either end reads back from `Date` past what Int64 holds.
        guard let milliseconds = Int64(exactly: (date.timeIntervalSince1970 * 1_000).rounded()),
              milliseconds.magnitude < 1 << 62 else {
            return iso8601Formatter.withLockUnchecked { $0.string(from: date) }
        }
        let fraction = ((milliseconds % 1_000) + 1_000) % 1_000
        let whole = Date(timeIntervalSince1970: TimeInterval(milliseconds - fraction) / 1_000)
        let text = iso8601Formatter.withLockUnchecked { $0.string(from: whole) }
        guard fraction != 0, text.hasSuffix("Z") else { return text }
        return String(text.dropLast()) + String(format: ".%03lldZ", fraction)
    }

    private static func displayString(for num: NSNumber) -> String {
        if isBoolean(num) {
            return num.boolValue ? "true" : "false"
        }
        if isFloatingPoint(num), !num.doubleValue.isFinite {
            return nonFiniteToken(num.doubleValue)
        }
        return NumberText.text(for: num)
    }

    private static func sanitizeNumber(_ num: NSNumber) -> Any {
        guard !isBoolean(num) else { return num }
        guard isFloatingPoint(num), !num.doubleValue.isFinite else { return num }
        return nonFiniteToken(num.doubleValue)
    }

    private static func isBoolean(_ num: NSNumber) -> Bool {
        CFBooleanGetTypeID() == CFGetTypeID(num)
    }

    private static func isFloatingPoint(_ num: NSNumber) -> Bool {
        let objCType = String(cString: num.objCType)
        return objCType == "d" || objCType == "f"
    }

    private static func nonFiniteToken(_ value: Double) -> String {
        if value.isNaN { return "NaN" }
        return value > 0 ? "Infinity" : "-Infinity"
    }

    // MARK: - Nested Field Paths

    /// Dotted paths across the sampled documents, including paths inside nested objects and
    /// inside the objects an array holds. This is deliberately separate from `unionColumns`,
    /// which stays flat because the grid renders a nested object as one JSON column.
    ///
    /// A key that holds a literal `.` or opens with `$` is skipped along with everything beneath
    /// it: the server reads the dot as a path separator, so a query naming such a key addresses
    /// a different field, and no prefix built through it can be trusted either.
    static func fieldPaths(
        from documents: [[String: Any]],
        representation: MongoDBUuidRepresentation,
        maxDepth: Int = 4
    ) -> [PluginFieldPath] {
        sampledPaths(from: documents, representation: representation, maxDepth: maxDepth)
            .map { sampled in
                PluginFieldPath(
                    path: sampled.path,
                    typeName: typeName(for: sampled.kind, representation: representation),
                    depth: sampled.depth,
                    arrayPrefixes: sampled.arrayPrefixes
                )
            }
    }

    /// Dominant BSON kind per dotted path, for the value coercion a filter on that path needs.
    /// Derived from the same walk `fieldPaths` uses, so the kind a path reports and the type name
    /// it displays can never disagree. Call one or the other; calling both walks twice.
    static func fieldPathKinds(
        from documents: [[String: Any]],
        representation: MongoDBUuidRepresentation,
        maxDepth: Int = 4
    ) -> [String: BsonValueKind] {
        sampledPaths(from: documents, representation: representation, maxDepth: maxDepth)
            .reduce(into: [:]) { result, sampled in result[sampled.path] = sampled.kind }
    }

    /// MongoDB reads a `.` as a path separator and reserves a leading `$`, so a key spelled with
    /// either cannot be addressed by an ordinary query document.
    static func isAddressableSegment(_ key: String) -> Bool {
        !key.contains(".") && !key.hasPrefix("$") && !key.isEmpty
    }

    struct SampledPath {
        let path: String
        let kind: BsonValueKind
        let depth: Int
        let arrayPrefixes: [String]
    }

    private static func sampledPaths(
        from documents: [[String: Any]],
        representation: MongoDBUuidRepresentation,
        maxDepth: Int
    ) -> [SampledPath] {
        var kinds: [String: KindTally] = [:]
        var depths: [String: Int] = [:]
        var arrayPrefixes: [String: [String]] = [:]
        var order: [String] = []

        func visit(_ document: [String: Any], prefix: String, depth: Int, arrays: [String]) {
            guard depth <= maxDepth else { return }

            for key in document.keys.sorted() {
                guard isAddressableSegment(key) else { continue }
                guard let value = document[key], !(value is NSNull) else { continue }
                let path = prefix.isEmpty ? key : "\(prefix).\(key)"

                if depths[path] == nil {
                    depths[path] = depth
                    arrayPrefixes[path] = arrays
                    order.append(path)
                }
                kinds[path, default: KindTally()].add(valueKind(for: value, representation: representation))

                if let nested = value as? [String: Any] {
                    visit(nested, prefix: path, depth: depth + 1, arrays: arrays)
                } else if let array = value as? [Any] {
                    for element in array.prefix(20) {
                        guard let nested = element as? [String: Any] else { continue }
                        visit(nested, prefix: path, depth: depth + 1, arrays: arrays + [path])
                    }
                }
            }
        }

        for document in documents {
            visit(document, prefix: "", depth: 1, arrays: [])
        }

        return order.compactMap { path in
            guard let winner = kinds[path]?.dominant,
                  let depth = depths[path] else { return nil }
            return SampledPath(
                path: path,
                kind: winner,
                depth: depth,
                arrayPrefixes: arrayPrefixes[path] ?? []
            )
        }
    }

    // MARK: - Type Inference

    /// How often a field held each kind. On a tie the kind read first wins: a dictionary's own order
    /// would retype the field on the next refresh.
    private struct KindTally {
        private var held: [BsonValueKind: (count: Int, firstSeen: Int)] = [:]

        mutating func add(_ kind: BsonValueKind) {
            let next = held.count
            held[kind, default: (0, next)].count += 1
        }

        var dominant: BsonValueKind? {
            held.max { ($0.value.count, $1.value.firstSeen) < ($1.value.count, $0.value.firstSeen) }?.key
        }
    }

    /// Every kind each top-level field holds in the documents, nulls aside.
    static func heldKinds(
        in documents: [[String: Any]],
        representation: MongoDBUuidRepresentation
    ) -> [String: Set<BsonValueKind>] {
        var held: [String: Set<BsonValueKind>] = [:]
        for doc in documents {
            for (field, value) in doc where !(value is NSNull) {
                held[field, default: []].insert(valueKind(for: value, representation: representation))
            }
        }
        return held
    }

    private static func inferValueKind(
        for field: String,
        in documents: [[String: Any]],
        representation: MongoDBUuidRepresentation
    ) -> BsonValueKind {
        var tally = KindTally()
        for doc in documents {
            guard let value = doc[field], !(value is NSNull) else { continue }
            tally.add(valueKind(for: value, representation: representation))
        }
        return tally.dominant ?? .string
    }

    static func valueKind(for value: Any, representation: MongoDBUuidRepresentation) -> BsonValueKind {
        if value is NSNull { return .null }

        switch value {
        case let num as NSNumber:
            if isBoolean(num) {
                return .boolean
            }
            if isFloatingPoint(num) {
                return .double
            }
            let objCType = String(cString: num.objCType)
            return objCType == "q" || objCType == "l" ? .int64 : .int32
        case is String:
            return .string
        case is MongoDBObjectId:
            return .objectId
        case is MongoDBDecimal128:
            return .decimal128
        case is Date:
            return .date
        case let binary as MongoDBBinaryValue:
            guard MongoDBUuidCodec.isDecodableUuid(binary, representation: representation) else {
                return .binary(subtype: binary.subtype)
            }
            return binary.subtype == MongoDBUuidCodec.standardUuidSubtype ? .uuid : .legacyUuid
        case is Data:
            return .binary(subtype: 0)
        case is [String: Any]:
            return .document
        case is [Any]:
            return .array
        default:
            return .string
        }
    }
}
