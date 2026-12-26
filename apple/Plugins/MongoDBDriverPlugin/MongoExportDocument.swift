import Foundation
import TableProPluginKit

nonisolated enum MongoExportDocument {
    /// A document read from the server keeps its stored bytes and builds its fields when an export reads them. One a
    /// script built has no bytes to go back to, so its fields are built here.
    ///
    /// Throws for a document whose text the strict reader would refuse, as a field name repeated in it does, so an
    /// export stops instead of writing part of the document.
    static func read(_ document: MongoReadDocument, representation: MongoDBUuidRepresentation) throws -> PluginExportDocument {
        guard let canonical = document.canonical else {
            throw PluginExportError.exportFailed(String(localized: "The result has no stored documents", bundle: .main))
        }
        #if canImport(CLibMongoc)
        if let stored = document.stored {
            let source = MongoStoredDocumentFields(stored: stored, representation: representation)
            return PluginExportDocument(source: source, bsonSizeUpperBound: document.bsonSize)
        }
        #endif
        return PluginExportDocument(
            fields: try fields(canonical: canonical, dictionary: document.dictionary, representation: representation),
            bsonSizeUpperBound: document.bsonSize
        )
    }

    static func read(_ documents: MongoReadDocuments, representation: MongoDBUuidRepresentation) throws -> [PluginExportDocument] {
        try documents.documents.map { try read($0, representation: representation) }
    }

    static func fields(
        canonical document: MongoDocumentText,
        dictionary: [String: Any],
        representation: MongoDBUuidRepresentation
    ) throws -> [PluginExportField] {
        try document.members.map { member in
            guard let value = dictionary[member.key] else {
                throw PluginExportError.exportFailed(String(localized: "A document field could not be read", bundle: .main))
            }
            let kind = kind(of: member.value, decoded: value, representation: representation)
            let cell: PluginCellValue
            if value is [String: Any] || value is [Any] {
                cell = .text(BsonDocumentFlattener.nestedDisplayText(member.value))
            } else {
                cell = BsonDocumentFlattener.cellValue(for: value, kind: kind, representation: representation)
            }
            return PluginExportField(
                name: member.key, canonicalJSON: member.value.compactText,
                typeName: BsonDocumentFlattener.typeName(for: kind, representation: representation), cellValue: cell
            )
        }
    }

    private static func kind(
        of canonical: MongoDocumentText.Value,
        decoded: Any,
        representation: MongoDBUuidRepresentation
    ) -> BsonValueKind {
        switch MongoExtendedJsonType.name(of: canonical) {
        case "int": return .int32
        case "long": return .int64
        case "double": return .double
        case "decimal": return .decimal128
        case "objectId": return .objectId
        case "date": return .date
        case "bool": return .boolean
        case "null": return .null
        case "string": return .string
        case "array": return .array
        case "object": return .document
        default: return BsonDocumentFlattener.valueKind(for: decoded, representation: representation)
        }
    }
}
