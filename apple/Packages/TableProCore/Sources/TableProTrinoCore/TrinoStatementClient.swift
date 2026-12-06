import Foundation
import os

// How a reader that holds a page tells the coordinator it is still there. Past `query.client.timeout` (5 minutes by
// default) without contact, the coordinator abandons the query.
public enum TrinoHeartbeat: Sendable, Equatable {
    // Trino 475 and later answer HEAD on the next page's URI, with no body.
    case head
    // Asking again for the page already received returns it from the coordinator's cache and counts as contact.
    case repeatLastPage

    // `version` is what `flavor.versionStatement` returned, such as 475 or 476-e.1.
    public init(flavor: TrinoServerFlavor, version: String?) {
        let release = version.flatMap { Int($0.prefix { $0.isNumber }) } ?? 0
        self = flavor == .trino && release >= 475 ? .head : .repeatLastPage
    }
}

public final class TrinoStatementClient: @unchecked Sendable {
    private let transport: TrinoTransport
    private let config: TrinoClientConfig
    private let session: TrinoSessionState
    private let requestTimeout: @Sendable () -> TimeInterval
    private let lock = NSLock()
    private var running: [ObjectIdentifier: TrinoRunningStatement] = [:]

    private static let maxTransientRetries = 5
    private static let logger = Logger(subsystem: "com.TablePro", category: "TrinoStatementClient")

    public init(transport: TrinoTransport, config: TrinoClientConfig, session: TrinoSessionState) {
        self.transport = transport
        self.config = config
        self.session = session
        self.requestTimeout = { TimeInterval(config.requestTimeoutSeconds) }
    }

    public init(
        transport: TrinoTransport,
        config: TrinoClientConfig,
        session: TrinoSessionState,
        requestTimeout: @escaping @Sendable () -> TimeInterval
    ) {
        self.transport = transport
        self.config = config
        self.session = session
        self.requestTimeout = requestTimeout
    }

    public func execute(_ sql: String) async throws -> TrinoResultSet {
        var columns: [TrinoColumn] = []
        var rows: [[TrinoValue]] = []
        let outcome = try await runStatement(
            sql,
            heartbeat: .repeatLastPage,
            onColumns: { columns = $0 },
            onPage: { page, _ in rows.append(contentsOf: page) }
        )
        return TrinoResultSet(
            columns: descriptors(from: columns),
            rows: rows,
            updateType: outcome.updateType,
            updateCount: outcome.updateCount,
            queryId: outcome.queryId
        )
    }

    // The next page is asked for only once `onPage` returns, so a reader that waits there holds the query where it
    // is. While it waits it calls `keepAlive`. A cancelled caller stops at the next request and sends Trino the DELETE.
    public func executeStreamed(
        _ sql: String,
        heartbeat: TrinoHeartbeat,
        onColumns: ([TrinoColumnDescriptor]) async throws -> Void,
        onPage: (_ page: [[TrinoValue]], _ keepAlive: () async throws -> Void) async throws -> Void
    ) async throws {
        _ = try await runStatement(
            sql,
            heartbeat: heartbeat,
            onColumns: { try await onColumns(self.descriptors(from: $0)) },
            onPage: onPage
        )
    }

    /// Stops every statement running on this client, not only the one that started last: the app
    /// runs sidebar and autocomplete reads on the same client while a query runs. Each statement
    /// is told to stop, its request in flight is cancelled, and Trino gets one DELETE for it.
    public func cancel() {
        let statements = lock.withLock { Array(running.values) }
        statements.forEach { $0.markCancelled() }
        transport.cancelAll()
        statements.compactMap { $0.claimRelease() }.forEach(fireDelete)
    }

    private struct StatementOutcome {
        let updateType: String?
        let updateCount: Int?
        let queryId: String
    }

    private func runStatement(
        _ sql: String,
        heartbeat: TrinoHeartbeat,
        onColumns: ([TrinoColumn]) async throws -> Void,
        onPage: ([[TrinoValue]], () async throws -> Void) async throws -> Void
    ) async throws -> StatementOutcome {
        guard let statementURL = config.statementURL else {
            throw TrinoError.invalidConfiguration("Invalid \(config.flavor.productName) server URL")
        }
        if let credential = config.plaintextCredential {
            throw TrinoError.credentialsRequireTLS(credential)
        }
        let statement = TrinoRunningStatement()
        lock.withLock { running[ObjectIdentifier(statement)] = statement }
        defer { lock.withLock { running[ObjectIdentifier(statement)] = nil } }

        do {
            return try await drive(
                statement,
                url: statementURL,
                sql: sql,
                heartbeat: heartbeat,
                onColumns: onColumns,
                onPage: onPage
            )
        } catch {
            releaseIfCancelled(statement, after: error)
            throw error
        }
    }

    private func drive(
        _ statement: TrinoRunningStatement,
        url statementURL: URL,
        sql: String,
        heartbeat: TrinoHeartbeat,
        onColumns: ([TrinoColumn]) async throws -> Void,
        onPage: ([[TrinoValue]], () async throws -> Void) async throws -> Void
    ) async throws -> StatementOutcome {
        var httpResponse = try await sendWithRetry(
            makeRequest(method: .post, url: statementURL, headers: initialHeaders(), body: Data(sql.utf8)),
            for: statement
        )
        var results = try decode(httpResponse)
        session.apply(responseHeaders: httpResponse.headers, protocolHeaders: config.protocolHeaders)
        if let error = results.error {
            throw TrinoError.query(error)
        }

        var columns = results.columns
        var columnsEmitted = false
        if let columns {
            try await onColumns(columns)
            columnsEmitted = true
        }
        let first = results
        try await emitRows(first, columns: columns) { rows in
            try await onPage(rows) {
                try await self.sendHeartbeat(heartbeat, for: statement, pageURL: nil, nextUri: first.nextUri)
            }
        }
        var updateType = results.updateType
        var updateCount = results.updateCount
        let queryId = results.id
        var nextUri = results.nextUri

        while let uri = nextUri {
            statement.advance(to: uri)
            let nextURL = try followURL(uri)
            httpResponse = try await sendWithRetry(
                makeRequest(method: .get, url: nextURL, headers: followHeaders()),
                for: statement
            )
            results = try decode(httpResponse)
            session.apply(responseHeaders: httpResponse.headers, protocolHeaders: config.protocolHeaders)
            if let error = results.error {
                throw TrinoError.query(error)
            }
            if columns == nil {
                columns = results.columns
            }
            if !columnsEmitted, let columns {
                try await onColumns(columns)
                columnsEmitted = true
            }
            let page = results
            try await emitRows(page, columns: columns) { rows in
                try await onPage(rows) {
                    try await self.sendHeartbeat(heartbeat, for: statement, pageURL: nextURL, nextUri: page.nextUri)
                }
            }
            if let type = results.updateType {
                updateType = type
            }
            if let count = results.updateCount {
                updateCount = count
            }
            nextUri = results.nextUri
        }

        return StatementOutcome(updateType: updateType, updateCount: updateCount, queryId: queryId)
    }

    private func emitRows(
        _ results: TrinoQueryResults,
        columns: [TrinoColumn]?,
        onPage: ([[TrinoValue]]) async throws -> Void
    ) async throws {
        guard let data = results.data, let columns, !data.isEmpty else { return }
        var page: [[TrinoValue]] = []
        page.reserveCapacity(data.count)
        for row in data {
            var decoded: [TrinoValue] = []
            decoded.reserveCapacity(columns.count)
            for (index, value) in row.enumerated() {
                let category = index < columns.count ? columns[index].category : .scalar
                decoded.append(TrinoValueDecoder.decode(value, category: category))
            }
            page.append(decoded)
        }
        try await onPage(page)
    }

    // A heartbeat never asks for the next page: that would hand the reader rows it has no room for.
    private func sendHeartbeat(
        _ heartbeat: TrinoHeartbeat,
        for statement: TrinoRunningStatement,
        pageURL: URL?,
        nextUri: String?
    ) async throws {
        if heartbeat == .head, !statement.refusesHeadHeartbeat, let nextUri {
            do {
                _ = try await sendWithRetry(
                    makeRequest(method: .head, url: try followURL(nextUri), headers: followHeaders()),
                    for: statement
                )
                return
            } catch {
                // A proxy can refuse HEAD where the coordinator would answer it; the page already received works anywhere.
                try abortIfCancelled(statement)
                if case TrinoError.httpStatus(let code, _) = error, [404, 405, 501].contains(code) {
                    statement.refuseHeadHeartbeat()
                }
            }
        }
        guard let pageURL else { return }
        _ = try await sendWithRetry(makeRequest(method: .get, url: pageURL, headers: followHeaders()), for: statement)
    }

    private func descriptors(from columns: [TrinoColumn]) -> [TrinoColumnDescriptor] {
        columns.map {
            TrinoColumnDescriptor(name: $0.name, typeName: $0.type, category: $0.category)
        }
    }

    private func abortIfCancelled(_ statement: TrinoRunningStatement) throws {
        guard statement.isCancelled || Task.isCancelled else { return }
        throw TrinoError.cancelled
    }

    // A reader that stops taking pages throws CancellationError from its callback, before its task is cancelled.
    private func releaseIfCancelled(_ statement: TrinoRunningStatement, after error: Error) {
        guard statement.isCancelled || Task.isCancelled || error is CancellationError,
              let uri = statement.claimRelease() else { return }
        fireDelete(uri)
    }

    private func sendWithRetry(
        _ request: TrinoHTTPRequest,
        for statement: TrinoRunningStatement
    ) async throws -> TrinoHTTPResponse {
        var attempt = 0
        while true {
            try abortIfCancelled(statement)
            let response = try await transport.send(request.withTimeoutInterval(requestTimeout()))
            switch response.statusCode {
            case 200...299:
                return response
            case 502, 503, 504:
                attempt += 1
                guard attempt <= Self.maxTransientRetries else {
                    throw TrinoError.httpStatus(code: response.statusCode, body: readableBody(response))
                }
                Self.logger.debug("Trino transient \(response.statusCode, privacy: .public), retry \(attempt)")
                try await sleepBackoff(
                    attempt: attempt,
                    retryAfter: nil,
                    maximumDelay: requestTimeout()
                )
            case 429:
                attempt += 1
                guard attempt <= Self.maxTransientRetries else {
                    throw TrinoError.httpStatus(code: 429, body: readableBody(response))
                }
                try await sleepBackoff(
                    attempt: attempt,
                    retryAfter: response.retryAfterSeconds(),
                    maximumDelay: requestTimeout()
                )
            case 300...399:
                throw TrinoRedirectPolicy.refusal(for: response, requestURL: request.url, useTLS: config.useTLS)
            case 401, 403:
                throw authenticationFailure(response)
            default:
                throw failure(for: response)
            }
        }
    }

    private func sleepBackoff(attempt: Int, retryAfter: Double?, maximumDelay: TimeInterval) async throws {
        let seconds: Double
        if let retryAfter, retryAfter > 0 {
            seconds = min(retryAfter, 10)
        } else {
            seconds = min(0.05 * Double(attempt) + 0.05, 1.0)
        }
        try await Task.sleep(for: .seconds(min(seconds, maximumDelay)))
    }

    private func decode(_ response: TrinoHTTPResponse) throws -> TrinoQueryResults {
        do {
            return try JSONDecoder().decode(TrinoQueryResults.self, from: response.body)
        } catch {
            throw TrinoError.invalidResponse("Could not decode the \(config.flavor.productName) response")
        }
    }

    private func fireDelete(_ uri: String) {
        guard let url = try? followURL(uri) else { return }
        let request = makeRequest(method: .delete, url: url, headers: followHeaders())
            .withTimeoutInterval(requestTimeout())
        let transport = self.transport
        Task.detached { _ = try? await transport.send(request) }
    }

    private func makeRequest(
        method: TrinoHTTPRequest.Method,
        url: URL,
        headers: [String: String],
        body: Data? = nil
    ) -> TrinoHTTPRequest {
        TrinoHTTPRequest(
            method: method,
            url: url,
            headers: headers,
            body: body,
            timeoutSeconds: config.requestTimeoutSeconds
        )
    }

    private func initialHeaders() -> [String: String] {
        let protocolHeaders = config.protocolHeaders
        var headers: [String: String] = [:]
        if !config.user.isEmpty {
            headers[protocolHeaders.user] = config.user
        }
        if !config.source.isEmpty {
            headers[protocolHeaders.source] = config.source
        }
        if let catalog = session.catalog, !catalog.isEmpty {
            headers[protocolHeaders.catalog] = catalog
        }
        if let schema = session.schema, !schema.isEmpty {
            headers[protocolHeaders.schema] = schema
        }
        if let timeZone = config.timeZone, !timeZone.isEmpty {
            headers[protocolHeaders.timeZone] = timeZone
        }
        let sessionProperties = session.sessionPropertyHeaderValue()
        if !sessionProperties.isEmpty {
            headers[protocolHeaders.session] = sessionProperties
        }
        let prepared = session.preparedStatementHeaderValue()
        if !prepared.isEmpty {
            headers[protocolHeaders.preparedStatement] = prepared
        }
        if let transactionId = session.transactionId, !transactionId.isEmpty {
            headers[protocolHeaders.transactionId] = transactionId
        }
        if !config.clientTags.isEmpty {
            headers[protocolHeaders.clientTags] = config.clientTags.joined(separator: ",")
        }
        if !config.extraCredentials.isEmpty {
            // The server URL-decodes each value, as the Java client encodes it.
            headers[protocolHeaders.extraCredential] = config.extraCredentials
                .sorted { $0.key < $1.key }
                .map { "\($0.key)=\(TrinoSessionState.encode($0.value))" }
                .joined(separator: ",")
        }
        if let capabilities = config.flavor.clientCapabilities {
            headers[protocolHeaders.clientCapabilities] = capabilities
        }
        headers["Content-Type"] = "text/plain; charset=utf-8"
        if let authorization = config.authorizationHeader {
            headers["Authorization"] = authorization
        }
        return headers
    }

    private func followHeaders() -> [String: String] {
        var headers: [String: String] = [:]
        if let authorization = config.authorizationHeader {
            headers["Authorization"] = authorization
        }
        return headers
    }

    private func followURL(_ uri: String) throws -> URL {
        guard let url = URL(string: uri) else {
            throw TrinoError.invalidResponse("\(config.flavor.productName) returned an invalid nextUri")
        }
        if config.useTLS, url.scheme?.lowercased() != "https" {
            throw TrinoError.invalidResponse(
                "\(config.flavor.productName) answered an HTTPS request with a plain http:// address, so it was not followed. "
                    + "A coordinator behind a TLS proxy needs http-server.process-forwarded=true."
            )
        }
        // The request carries the connection's credential, so nextUri is a redirect in the body and stays on the server.
        guard let statementURL = config.statementURL, TrinoRedirectPolicy.isSameServer(url, as: statementURL) else {
            throw TrinoError.invalidResponse(
                "\(config.flavor.productName) continued the statement on another host or port, so it was not followed. "
                    + "A coordinator behind a proxy needs http-server.process-forwarded=true."
            )
        }
        return url
    }

    private func failure(for response: TrinoHTTPResponse) -> TrinoError {
        let body = bodyText(response)
        let readable = TrinoResponseText.readable(body)
        guard !config.useTLS, TrinoResponseText.isPlaintextRejection(statusCode: response.statusCode, body: body) else {
            return .httpStatus(code: response.statusCode, body: readable)
        }
        return .tlsHandshakeFailed(kind: .serverRejectedPlaintext, serverMessage: readable)
    }

    private func authenticationFailure(_ response: TrinoHTTPResponse) -> TrinoError {
        let message = authMessage(response)
        guard response.clientCertificateRequest == .unanswered, config.auth == .none else {
            return .authenticationFailed(message)
        }
        return .tlsHandshakeFailed(kind: .clientCertificateRequired, serverMessage: message)
    }

    private func authMessage(_ response: TrinoHTTPResponse) -> String {
        let body = readableBody(response)
        return body.isEmpty ? "Authentication failed" : body
    }

    private func readableBody(_ response: TrinoHTTPResponse) -> String {
        TrinoResponseText.readable(bodyText(response))
    }

    private func bodyText(_ response: TrinoHTTPResponse) -> String {
        String(data: response.body, encoding: .utf8)?.trimmingCharacters(in: .whitespacesAndNewlines) ?? ""
    }
}

private final class TrinoRunningStatement: @unchecked Sendable {
    private let lock = NSLock()
    private var cancelled = false
    private var released = false
    private var nextUri: String?
    private var headRefused = false

    var refusesHeadHeartbeat: Bool {
        lock.withLock { headRefused }
    }

    func refuseHeadHeartbeat() {
        lock.withLock { headRefused = true }
    }

    var isCancelled: Bool {
        lock.withLock { cancelled }
    }

    func markCancelled() {
        lock.withLock { cancelled = true }
    }

    func advance(to uri: String) {
        lock.withLock { nextUri = uri }
    }

    func claimRelease() -> String? {
        lock.withLock {
            guard !released, let nextUri else { return nil }
            released = true
            return nextUri
        }
    }
}
