import Foundation
import TableProPluginKit

/// One page of documents, kept as the server sent them.
///
/// The script runtime has two consumers for the same documents and they want different shapes: the
/// result grid wants Swift values, and the JavaScript side wants Extended JSON it can revive into
/// `ObjectId`, `Date` and the rest. A document from a cursor stays BSON, which both are read from without
/// losing a type, and becomes text only when JavaScript asks for it. A document a script built is
/// already text.
nonisolated struct MongoScriptDocumentBatch: Sendable {
    enum Document: Sendable {
        case bson(Data)
        case json(String)
    }

    var documents: [Document]
    var isTruncated: Bool

    /// Whether these are whole documents as stored, which is what makes each one's `_id` a locator
    /// the grid can hand back to edit it. A projection or a pipeline builds documents of its own.
    var holdsStoredDocuments = false

    static let empty = MongoScriptDocumentBatch(documents: [], isTruncated: false)

    init(documents: [Document], isTruncated: Bool) {
        self.documents = documents
        self.isTruncated = isTruncated
    }

    init(json: [String], isTruncated: Bool) {
        self.init(documents: json.map(Document.json), isTruncated: isTruncated)
    }

    var count: Int { documents.count }

    var isEmpty: Bool { documents.isEmpty }

    /// Each document as canonical Extended JSON, for the JavaScript side.
    var json: [String] { documents.compactMap(\.json) }

    var jsonArray: String { "[\(json.joined(separator: ","))]" }

    var readDocuments: MongoReadDocuments {
        let interval = MongoReadTrace.signposter.beginInterval("Decode", "\(documents.count) documents")
        defer { MongoReadTrace.signposter.endInterval("Decode", interval) }
        #if canImport(CLibMongoc)
        let reader = MongoBsonDocumentReader()
        #endif
        var read: [MongoReadDocument] = []
        read.reserveCapacity(documents.count)
        for document in documents {
            switch document {
            case .bson(let stored):
                #if canImport(CLibMongoc)
                if var document = reader.read(stored) {
                    document.stored = stored
                    read.append(document)
                }
                #endif
            case .json(let text):
                if let document = MongoReadDocument(canonicalJSON: text) { read.append(document) }
            }
        }
        return MongoReadDocuments(read)
    }
}

nonisolated extension MongoScriptDocumentBatch.Document {
    /// Canonical Extended JSON, made from the stored bytes with libbson. Nil for bytes libbson cannot write as
    /// JSON, which the read before this one left out as well.
    var json: String? {
        switch self {
        case .json(let text):
            return text
        case .bson(let stored):
            #if canImport(CLibMongoc)
            return stored.withUnsafeBytes { raw -> String? in
                guard let base = raw.baseAddress?.assumingMemoryBound(to: UInt8.self),
                      let bson = bson_new_from_data(base, raw.count) else { return nil }
                defer { bson_destroy(bson) }
                var length = 0
                guard let text = bson_as_canonical_extended_json(bson, &length) else { return nil }
                defer { bson_free(text) }
                return String(cString: text)
            }
            #else
            return nil
            #endif
        }
    }
}

#if canImport(CLibMongoc)
import CLibMongoc
import os

nonisolated extension MongoDBConnection {
    func scriptRunCommand(client: OpaquePointer, command: String, database: String?) throws -> String {
        let result = try sendCommand(client: client, command: command, database: database)
        try checkCancelled()
        guard result.ok else { throw makeError(result.error) }
        return result.reply
    }

    /// Runs a write command and keeps its reply whatever the answer.
    ///
    /// Unlike `scriptRunCommand`, this does not check for a cancel once the server has answered: the
    /// write has happened by then, and throwing its reply away would lose the only record of what it
    /// changed. The host's cancel latch refuses the script's next call instead.
    func scriptWriteCommand(client: OpaquePointer, command: String, database: String?) throws -> MongoWriteOutcome {
        let result = try sendCommand(client: client, command: command, database: database)
        let failure = MongoWriteFailure.read(fromReply: result.reply)
        guard !result.ok, failure == nil else {
            return MongoWriteOutcome(replyJson: result.reply, failure: failure)
        }
        return MongoWriteOutcome(replyJson: result.reply, failure: unansweredFailure(result.error))
    }

    /// The write concern the connection's URI sets, as the `writeConcern` document a command takes,
    /// or nil when it sets none and the server's default applies.
    ///
    /// Read from libmongoc rather than from the connection's setting, so `journal` and
    /// `wtimeoutMS` from an imported connection string travel with `w`.
    func writeConcernJson(client: OpaquePointer) -> String? {
        guard let concern = mongoc_client_get_write_concern(client),
              !mongoc_write_concern_is_default(concern),
              let copy = mongoc_write_concern_copy(concern) else { return nil }
        defer { mongoc_write_concern_destroy(copy) }
        let document = bson_new()
        defer { bson_destroy(document) }
        guard mongoc_write_concern_append(copy, document), let json = bsonToJson(document) else { return nil }
        return MongoScriptJson.member(of: json, key: "writeConcern")
    }

    private func sendCommand(
        client: OpaquePointer, command: String, database: String?
    ) throws -> (ok: Bool, reply: String, error: bson_error_t) {
        try checkCancelled()

        guard let bsonCommand = jsonToBson(command) else {
            throw MongoDBError(code: 0, message: MongoScriptText.invalidDocument(command))
        }
        defer { bson_destroy(bsonCommand) }

        let timeoutMS = queryTimeoutMS
        if timeoutMS > 0, !bson_has_field(bsonCommand, "maxTimeMS") {
            bson_append_int32(bsonCommand, "maxTimeMS", -1, timeoutMS)
        }

        let reply = bson_new()
        defer { bson_destroy(reply) }
        var error = bson_error_t()

        let resolved = (database ?? self.database).isEmpty ? "admin" : (database ?? self.database)
        let ok = resolved.withCString {
            mongoc_client_command_simple(client, $0, bsonCommand, nil, reply, &error)
        }
        return (ok, bsonToJson(reply) ?? "{}", error)
    }

    /// A failed call whose reply carries no server answer. A stream or protocol error means the
    /// command may have reached the server before the connection broke; anything else stopped it
    /// on this side.
    private func unansweredFailure(_ error: bson_error_t) -> MongoWriteFailure {
        let reported = makeError(error)
        let reachedServer = error.domain == MONGOC_ERROR_STREAM.rawValue || error.domain == MONGOC_ERROR_PROTOCOL.rawValue
        return MongoWriteFailure(
            code: reported.code, message: reported.message, stage: reachedServer ? .unanswered : .notSent
        )
    }

    func scriptFind(
        client: OpaquePointer,
        database: String,
        collection: String,
        filter: String,
        options: MongoScriptCursorOptions,
        limit: Int,
        byteLimit: Int? = nil
    ) throws -> MongoScriptDocumentBatch {
        try checkCancelled()

        guard let filterBson = jsonToBson(filter) else {
            throw MongoDBError(code: 0, message: MongoScriptText.invalidFilter(filter))
        }
        defer { bson_destroy(filterBson) }

        let optionsJson = options.findOptionsJson(
            limit: limit, timeoutMS: queryTimeoutMS, firstBatch: byteLimit.map { _ in PluginReadBudget.firstPageRows }
        )
        guard let optsBson = jsonToBson(optionsJson) else {
            throw MongoDBError(code: 0, message: MongoScriptText.invalidDocument(optionsJson))
        }
        defer { bson_destroy(optsBson) }

        let session = attachCancellableSession(client: client, opts: optsBson)
        defer {
            if let session {
                releaseSessionLsid()
                mongoc_client_session_destroy(session)
            }
        }

        let handle = try getCollection(client, database: database, collection: collection)
        defer { mongoc_collection_destroy(handle) }

        try checkCancelled()

        guard let cursor = mongoc_collection_find_with_opts(handle, filterBson, optsBson, nil) else {
            throw MongoDBError(code: 0, message: MongoScriptText.cursorFailed)
        }
        defer { mongoc_cursor_destroy(cursor) }

        return try iterateCursorJson(
            cursor, cap: limit, byteLimit: byteLimit, sizesBatches: byteLimit != nil && options.batchSize == nil
        )
    }

    func scriptAggregate(
        client: OpaquePointer,
        database: String,
        collection: String,
        pipeline: String,
        options: MongoScriptCursorOptions,
        limit: Int,
        byteLimit: Int? = nil
    ) throws -> MongoScriptDocumentBatch {
        try checkCancelled()

        guard let pipelineBson = jsonToBson(options.decoratedPipeline(pipeline)) else {
            throw MongoDBError(code: 0, message: MongoScriptText.invalidPipeline(pipeline))
        }
        defer { bson_destroy(pipelineBson) }

        let optionsJson = options.aggregateOptionsJson(
            timeoutMS: queryTimeoutMS, firstBatch: byteLimit.map { _ in PluginReadBudget.firstPageRows }
        )
        let optsBson = optionsJson.map { jsonToBson($0) } ?? nil
        defer { if let optsBson { bson_destroy(optsBson) } }

        let handle = try getCollection(client, database: database, collection: collection)
        defer { mongoc_collection_destroy(handle) }

        try checkCancelled()

        guard let cursor = mongoc_collection_aggregate(
            handle, MONGOC_QUERY_NONE, pipelineBson, optsBson, nil
        ) else {
            throw MongoDBError(code: 0, message: MongoScriptText.cursorFailed)
        }
        defer { mongoc_cursor_destroy(cursor) }

        return try iterateCursorJson(
            cursor, cap: limit, byteLimit: byteLimit, sizesBatches: byteLimit != nil && options.batchSize == nil
        )
    }

    /// Inserts documents, returning each `_id` as Extended JSON.
    ///
    /// A document with no `_id` gets one prepended through libbson rather than through a Swift
    /// dictionary, so the rest of its fields keep the order the script wrote them in and `_id`
    /// lands first, where the server puts it.
    ///
    /// A failed insert still returns: an ordered insert keeps every document before the one that
    /// failed, and the reply's `insertedCount` is the only record of how many.
    func scriptInsert(
        client: OpaquePointer,
        database: String,
        collection: String,
        documents: [String],
        options: String?
    ) throws -> (identifiers: [String], outcome: MongoWriteOutcome) {
        try checkCancelled()
        guard !documents.isEmpty else {
            return ([], MongoWriteOutcome(replyJson: "{}", failure: nil))
        }

        let handle = try getCollection(client, database: database, collection: collection)
        defer { mongoc_collection_destroy(handle) }

        var identifiers: [String] = []
        var prepared: [OpaquePointer] = []
        defer { prepared.forEach { bson_destroy($0) } }

        for document in documents {
            guard let parsed = jsonToBson(document) else {
                throw MongoDBError(code: 0, message: MongoScriptText.invalidDocument(document))
            }
            if bson_has_field(parsed, "_id") {
                prepared.append(parsed)
                identifiers.append(identifierJson(in: parsed))
                continue
            }
            defer { bson_destroy(parsed) }
            let hex = MongoScriptObjectId.generate()
            guard let withId = jsonToBson("{\"_id\": {\"$oid\": \"\(hex)\"}}"),
                  bson_concat(withId, parsed) else {
                throw MongoDBError(code: 0, message: MongoScriptText.invalidDocument(document))
            }
            prepared.append(withId)
            identifiers.append("{\"$oid\": \"\(hex)\"}")
        }

        guard let optsBson = jsonToBson(MongoInsertOptions.json) else {
            throw MongoDBError(code: 0, message: MongoScriptText.invalidDocument(MongoInsertOptions.json))
        }
        defer { bson_destroy(optsBson) }
        if let options {
            guard let statementOptions = jsonToBson(options) else {
                throw MongoDBError(code: 0, message: MongoScriptText.invalidDocument(options))
            }
            defer { bson_destroy(statementOptions) }
            guard bson_concat(optsBson, statementOptions) else {
                throw MongoDBError(code: 0, message: MongoScriptText.invalidDocument(options))
            }
        }

        try checkCancelled()

        var pointers: [OpaquePointer?] = prepared.map { Optional($0) }
        let reply = bson_new()
        defer { bson_destroy(reply) }
        var error = bson_error_t()

        let ok = pointers.withUnsafeMutableBufferPointer { buffer -> Bool in
            guard let base = buffer.baseAddress else { return false }
            return mongoc_collection_insert_many(handle, base, buffer.count, optsBson, reply, &error)
        }
        let replyJson = bsonToJson(reply) ?? "{}"
        guard !ok else {
            return (identifiers, MongoWriteOutcome(replyJson: replyJson, failure: nil))
        }
        let failure = MongoWriteFailure.read(fromReply: replyJson) ?? insertFailure(error)
        return (identifiers, MongoWriteOutcome(replyJson: replyJson, failure: failure))
    }

    /// An insert that failed with no server answer.
    ///
    /// libmongoc 1.28.1 sends a large insert in batches, and clears its error when the last batch
    /// it sent succeeded. An insert that stops at a document over the server's size limit after a
    /// batch already went therefore fails with no error at all, while its reply counts that batch.
    private func insertFailure(_ error: bson_error_t) -> MongoWriteFailure {
        guard error.domain == 0, error.code == 0 else { return unansweredFailure(error) }
        return MongoWriteFailure(
            code: 0, message: MongoScriptText.insertStoppedAtOversizedDocument, stage: .stoppedBetweenBatches
        )
    }

    func listIndexesJsonSync(
        client: OpaquePointer, database: String, collection: String
    ) throws -> [String] {
        try checkCancelled()

        let handle = try getCollection(client, database: database, collection: collection)
        defer { mongoc_collection_destroy(handle) }

        guard let cursor = mongoc_collection_find_indexes_with_opts(handle, nil) else {
            throw MongoDBError(code: 0, message: MongoScriptText.cursorFailed)
        }
        defer { mongoc_cursor_destroy(cursor) }

        return try iterateCursorJson(cursor, cap: 0).json
    }

    /// The whole `listCollections` entry for each namespace, `type` included, which libmongoc's
    /// name listing drops. A named read takes the entry's options too; the full listing asks for
    /// names and types only.
    func listNamespacesSync(client: OpaquePointer, database: String, named name: String?) throws -> [String] {
        try checkCancelled()

        let optionsJson = name.map { "{\"filter\": {\"name\": \(MongoScriptJson.jsonString($0))}}" }
            ?? "{\"nameOnly\": true}"
        guard let options = jsonToBson(optionsJson) else {
            throw MongoDBError(code: 0, message: MongoScriptText.invalidDocument(optionsJson))
        }
        defer { bson_destroy(options) }

        let handle = try getDatabase(client, database: database)
        defer { mongoc_database_destroy(handle) }

        guard let cursor = mongoc_database_find_collections_with_opts(handle, options) else {
            throw MongoDBError(code: 0, message: MongoScriptText.cursorFailed)
        }
        defer { mongoc_cursor_destroy(cursor) }

        return try iterateCursorJson(cursor, cap: 0).json
    }

    private func identifierJson(in document: OpaquePointer) -> String {
        guard let json = bsonToJson(document),
              let identifier = MongoScriptJson.member(of: json, key: "_id") else { return "null" }
        return identifier
    }

    // The document whose grid row passes `byteLimit` is the last one kept. With `sizesBatches` each getMore asks for
    // what the bytes left would hold, so a stop leaves at most that batch unread when the cursor is destroyed.
    private func iterateCursorJson(
        _ cursor: OpaquePointer,
        cap: Int,
        byteLimit: Int? = nil,
        sizesBatches: Bool = false
    ) throws -> MongoScriptDocumentBatch {
        try checkCancelled()

        let interval = MongoReadTrace.signposter.beginInterval("Cursor read")
        defer { MongoReadTrace.signposter.endInterval("Cursor read", interval) }
        let ceiling = cap > 0 ? min(cap, PluginRowLimits.emergencyMax) : PluginRowLimits.emergencyMax
        var documents: [MongoScriptDocumentBatch.Document] = []
        var pointer: OpaquePointer?
        var truncated = false
        var budget = byteLimit.map { PluginReadBudget(byteLimit: $0) }
        let reader = byteLimit.map { _ in MongoBsonDocumentReader() }

        while true {
            if sizesBatches, let budget {
                let rows = budget.nextPageSize(maximum: ceiling - documents.count)
                mongoc_cursor_set_batch_size(cursor, UInt32(clamping: rows))
            }
            guard mongoc_cursor_next(cursor, &pointer) else { break }
            try checkCancelled()
            if let document = pointer {
                if let reader { budget?.keep(gridRow(of: document, reader: reader)) }
                documents.append(.bson(MongoLibbsonCodec.storedBytes(of: document)))
            }
            if documents.count >= ceiling {
                truncated = true
                logger.warning("MongoDB script result truncated at \(ceiling) documents")
                break
            }
            if budget?.isSpent == true {
                truncated = true
                break
            }
        }

        var error = bson_error_t()
        if mongoc_cursor_error(cursor, &error) {
            throw makeError(error)
        }
        return MongoScriptDocumentBatch(documents: documents, isTruncated: truncated)
    }

    // The cells the grid builds of one document, which the host measures. The stored BSON also holds field names, type
    // markers and framing, and a date or a number takes more bytes as text than as BSON. A document the reader refuses
    // never reaches the grid, so it takes none of the budget.
    private func gridRow(of document: OpaquePointer, reader: MongoBsonDocumentReader) -> PluginRow {
        guard let read = reader.read(document) else { return [] }
        let documents = [read.dictionary]
        // The grid decides a column's UUID kind over every document, as text or as its binary bytes. With no kinds a UUID
        // counts as its bytes, the smaller of the two, so the cursor never stops before the grid would.
        return BsonDocumentFlattener.flatten(
            documents: documents, columns: BsonDocumentFlattener.unionColumns(from: documents), kinds: [],
            representation: uuidRepresentation, stored: [read.canonical]
        ).first ?? []
    }
}
#endif
