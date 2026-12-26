#if canImport(CLibMongoc)
import Foundation
import TableProPluginKit

/// The export fields of a document, built from the bytes the grid was read with.
///
/// A page keeps these bytes instead of the fields, which take several times the memory. Reading the document from the
/// server again would export what another client changed since, and a projection or a pipeline has no row locator to
/// find it by.
nonisolated struct MongoStoredDocumentFields: PluginExportFieldSource {
    let stored: Data
    let representation: MongoDBUuidRepresentation

    var fieldNames: [String] {
        MongoBsonDocumentReader.fieldNames(of: stored) ?? Self.unreadable.map(\.name)
    }

    func makeFields() -> [PluginExportField] {
        // An export reads documents in one long loop, which would hold what each decode leaves autoreleased.
        autoreleasepool {
            guard let document = MongoBsonDocumentReader().read(stored), let canonical = document.canonical else {
                return Self.unreadable
            }
            let fields = try? MongoExportDocument.fields(
                canonical: canonical, dictionary: document.dictionary, representation: representation
            )
            return fields ?? Self.unreadable
        }
    }

    // These bytes were read once already, so this is never reached. An empty list would export as an empty document,
    // and no exporter can write this value, so the export stops.
    private static let unreadable = [
        PluginExportField(name: "", canonicalJSON: "", typeName: "VARCHAR", cellValue: .null)
    ]
}
#endif
