//
//  TypesenseConnection.swift
//  TypesenseDriverPlugin
//
//  HTTP client for the Typesense REST API.
//

import Foundation
import os
import TableProHTTP
import TableProPluginKit
import TableProWireIO

internal enum TypesenseError: Error, LocalizedError {
    case notConnected
    case connectionFailed(String)
    case serverError(String)
    case authFailed(String)
    case requestCancelled
    case invalidResponse(String)
    case unsupported(String)

    var errorDescription: String? {
        switch self {
        case .notConnected:
            return String(localized: "Not connected to Typesense")
        case .connectionFailed(let detail):
            return String(format: String(localized: "Connection failed: %@"), detail)
        case .serverError(let detail):
            return String(format: String(localized: "Typesense error: %@"), detail)
        case .authFailed(let detail):
            return String(format: String(localized: "Authentication failed: %@"), detail)
        case .requestCancelled:
            return String(localized: "Request was cancelled")
        case .invalidResponse(let detail):
            return String(format: String(localized: "Invalid response: %@"), detail)
        case .unsupported(let detail):
            return detail
        }
    }
}

internal struct TypesenseResponse {
    let statusCode: Int
    let json: Any?
    let rawText: String
    // Set for a read under a limit, whose reply ends after the last hit kept when it was cut.
    var limited: LimitedJSONReply?

    var isSuccess: Bool { (200 ..< 300).contains(statusCode) }
}

internal final class TypesenseConnection: @unchecked Sendable {
    private let lock = NSLock()
    private var _session: URLSession?
    // An export holds one response for as long as its consumer takes, and a paused read still counts toward the
    // resource limit, so it runs on a session that keeps the system default.
    private var _streamSession: URLSession?
    private let inFlight = PluginURLSessionTaskRegistry()
    private var _serverVersion: String?
    private let queryTimeout = HttpQueryTimeoutBox()

    private let baseURL: URL
    private let apiKey: String
    private let tlsDelegate: PluginServerTrustDelegate
    private let connectTimeoutMilliseconds: Int

    private static let logger = Logger(subsystem: "com.TablePro", category: "TypesenseConnection")
    private static let apiKeyHeader = "X-TYPESENSE-API-KEY"

    var serverVersion: String? { lock.withLock { _serverVersion } }

    init(config: DriverConnectionConfig) throws {
        let scheme = config.ssl.isEnabled ? "https" : "http"
        let host = config.host.isEmpty ? "localhost" : config.host
        let port = config.port > 0 ? config.port : TypesensePlugin.defaultPort
        guard let url = URL(string: "\(scheme)://\(host):\(port)") else {
            throw TypesenseError.connectionFailed("Invalid host: \(host):\(port)")
        }
        self.baseURL = url
        self.apiKey = config.additionalFields[TypesensePlugin.apiKeyFieldId] ?? config.password
        self.tlsDelegate = try PluginServerTrustDelegate(
            ssl: config.ssl,
            skipsVerification: config.additionalFields[TypesensePlugin.skipTLSVerifyFieldId] == "true",
            serverName: config.tunneledServerName
        )
        self.connectTimeoutMilliseconds = PluginConnectTimeout.milliseconds(
            in: config.additionalFields,
            default: Int(HttpQueryTimeout.sessionBootstrapRequestTimeout * 1_000)
        )
    }

    func setQueryTimeout(_ seconds: Int) {
        queryTimeout.set(serverTimeoutSeconds: seconds)
    }

    // MARK: - Lifecycle

    func connect() async throws {
        let deadline = PluginConnectDeadline(milliseconds: connectTimeoutMilliseconds)
        let connectTimeout = TimeInterval(connectTimeoutMilliseconds) / 1_000
        let sessionConfig = URLSessionConfiguration.default
        sessionConfig.timeoutIntervalForRequest = connectTimeout
        sessionConfig.timeoutIntervalForResource = HttpQueryTimeout.sessionResourceTimeout
        let session = URLSession(configuration: sessionConfig, delegate: tlsDelegate, delegateQueue: nil)
        // The session made its own copy of the configuration above.
        sessionConfig.timeoutIntervalForResource = URLSessionConfiguration.default.timeoutIntervalForResource
        let streamSession = URLSession(configuration: sessionConfig, delegate: tlsDelegate, delegateQueue: nil)
        lock.withLock {
            _session = session
            _streamSession = streamSession
        }

        let response = try await request(
            method: "GET",
            path: "/debug",
            timeoutInterval: deadline.remainingSeconds(),
            cancelsWithTask: true
        )
        guard response.isSuccess else { throw mapError(response, fallback: "Connection check failed") }
        if let json = response.json as? [String: Any], let version = json["version"] as? String {
            lock.withLock { _serverVersion = version }
        }
    }

    func disconnect() {
        inFlight.cancelAll()
        lock.withLock {
            _session?.finishTasksAndInvalidate()
            _session = nil
            _streamSession?.finishTasksAndInvalidate()
            _streamSession = nil
        }
    }

    /// `/health` needs no key, so a ping that used it would keep reporting a healthy connection
    /// after the key was revoked. `/collections` is the cheapest call that proves both.
    func ping() async throws {
        let response = try await request(method: "GET", path: "/collections")
        guard response.isSuccess else { throw mapError(response, fallback: "Ping failed") }
    }

    func cancelCurrentRequest() {
        inFlight.cancelAll()
    }

    // MARK: - API Operations

    func collections() async throws -> [TypesenseCollection] {
        let response = try await request(method: "GET", path: "/collections")
        guard response.isSuccess else { throw mapError(response, fallback: "Failed to list collections") }
        return TypesenseSchema.collections(from: response.json)
    }

    func collection(_ name: String) async throws -> TypesenseCollection {
        let response = try await request(method: "GET", path: "/collections/\(TypesensePathEncoding.segment(name))")
        guard response.isSuccess, let json = response.json as? [String: Any],
              let collection = TypesenseSchema.collection(from: json)
        else { throw mapError(response, fallback: "Failed to fetch the collection schema") }
        return collection
    }

    func collectionJSON(_ name: String) async throws -> String {
        let response = try await request(method: "GET", path: "/collections/\(TypesensePathEncoding.segment(name))")
        guard response.isSuccess else { throw mapError(response, fallback: "Failed to fetch the collection schema") }
        return response.rawText
    }

    /// Every search goes through `multi_search`, which takes its searches in a body and so has no
    /// URL length ceiling. Results come back in request order, one per search.
    // Under a limit, `limited` says how much of the reply was read.
    func multiSearch(
        _ searches: [[String: Any]],
        limit: JSONReplyLimit? = nil
    ) async throws -> (results: [[String: Any]], limited: LimitedJSONReply?) {
        guard !searches.isEmpty else { return ([], nil) }
        let body = try serialize(TypesenseQueryBuilder.multiSearchBody(searches))
        // A search that fails says so in its own result, so with several the reply is read to the last one.
        let response = try await request(
            method: "POST", path: "/multi_search", body: body,
            limit: searches.count > 1 ? limit?.readingToTheEnd() : limit
        )
        guard response.isSuccess, let json = response.json as? [String: Any],
              let results = json["results"] as? [[String: Any]]
        else { throw mapError(response, fallback: "Search failed") }

        if let failure = results.first(where: { $0["error"] is String }) {
            throw searchError(failure)
        }
        return (results, response.limited)
    }

    // The export answers JSONL for the whole collection, past the 250-hit search ceiling, and each line is handed over
    // as it arrives, so a large collection is never held in memory.
    func streamExport(
        collection: String,
        onDocument: ([String: Any]) async -> Bool
    ) async throws {
        try await streamLines(path: TypesenseOperations.exportPath(collection: collection)) { document in
            guard let document else { return true }
            return await onDocument(document)
        }
    }

    // Any JSONL endpoint, such as an export a console request filters with its own parameters. `onDocument` gets nil
    // for a line that is not a JSON object.
    func streamLines(
        path: String,
        onDocument: ([String: Any]?) async -> Bool
    ) async throws {
        guard let url = TypesensePathEncoding.resolve(path, against: baseURL) else {
            throw TypesenseError.invalidResponse(
                String(format: String(localized: "Not a path on this server: %@"), path)
            )
        }

        var request = URLRequest(url: url)
        request.httpMethod = "GET"
        request.setValue("application/json", forHTTPHeaderField: "Accept")
        request.setValue(apiKey, forHTTPHeaderField: Self.apiKeyHeader)
        request.timeoutInterval = queryTimeout.requestTimeoutInterval

        // Made under the lock `disconnect` invalidates with: an invalidated session has no delegate left to lend.
        let body = try lock.withLock { () throws -> HeldBackBody in
            guard let session = _streamSession else { throw TypesenseError.notConnected }
            return HeldBackBody(request, like: session)
        }
        var lines = ByteLines()
        var failure = Data()
        func hand(_ line: Data) async throws {
            try Task.checkCancellation()
            guard !line.isEmpty else { return }
            let document = try? JSONSerialization.jsonObject(with: line) as? [String: Any]
            if await !onDocument(document) { throw LinesNoLongerWanted() }
        }
        do {
            let response = try await body.read { response, chunk in
                guard (200 ..< 300).contains(response.statusCode) else {
                    failure.append(chunk.prefix(Self.errorBodyByteCap - failure.count))
                    return
                }
                for line in lines.take(chunk) { try await hand(line) }
            }
            guard (200 ..< 300).contains(response.statusCode) else {
                throw mapError(
                    TypesenseResponse(
                        statusCode: response.statusCode,
                        json: try? JSONSerialization.jsonObject(with: failure),
                        rawText: String(bytes: failure, encoding: .utf8) ?? ""
                    ),
                    fallback: "Export failed"
                )
            }
            if let rest = lines.rest() { try await hand(rest) }
        } catch is LinesNoLongerWanted {}
    }

    // An error body is a message for the user.
    private static let errorBodyByteCap = 65_536

    private struct LinesNoLongerWanted: Error {}

    // MARK: - Raw Request

    @discardableResult
    func request(
        method: String,
        path: String,
        body: String? = nil,
        timeoutInterval: TimeInterval? = nil,
        cancelsWithTask: Bool = false,
        limit: JSONReplyLimit? = nil
    ) async throws -> TypesenseResponse {
        let session: URLSession = try lock.withLock {
            guard let session = _session else { throw TypesenseError.notConnected }
            return session
        }

        guard let url = TypesensePathEncoding.resolve(path, against: baseURL) else {
            throw TypesenseError.invalidResponse(
                String(format: String(localized: "Not a path on this server: %@"), path)
            )
        }

        var urlRequest = URLRequest(url: url)
        urlRequest.httpMethod = method.uppercased()
        urlRequest.setValue("application/json", forHTTPHeaderField: "Content-Type")
        urlRequest.setValue("application/json", forHTTPHeaderField: "Accept")
        urlRequest.setValue(apiKey, forHTTPHeaderField: Self.apiKeyHeader)
        if let body {
            urlRequest.httpBody = Data(body.utf8)
        }
        urlRequest.timeoutInterval = timeoutInterval ?? queryTimeout.requestTimeoutInterval

        let taskBox = cancelsWithTask ? PluginURLSessionTaskBox() : nil
        let dataAndResponse: (Data, URLResponse)
        var limited: LimitedJSONReply?
        if let limit {
            let (reply, response) = try await sendLimited(urlRequest, through: session, limit: limit)
            dataAndResponse = (reply.body, response)
            limited = reply
        } else if let taskBox {
            dataAndResponse = try await withTaskCancellationHandler {
                try await send(urlRequest, through: session, taskBox: taskBox)
            } onCancel: {
                taskBox.cancel()
            }
        } else {
            dataAndResponse = try await send(urlRequest, through: session, taskBox: nil)
        }
        let (data, response) = dataAndResponse

        guard let httpResponse = response as? HTTPURLResponse else {
            throw TypesenseError.invalidResponse("Not an HTTP response")
        }

        return TypesenseResponse(
            statusCode: httpResponse.statusCode,
            json: try? JSONSerialization.jsonObject(with: data, options: [.fragmentsAllowed]),
            rawText: String(data: data, encoding: .utf8) ?? "",
            limited: limited
        )
    }

    // The task delegate leaves the certificate to the session's own, as a task without one does.
    private func sendLimited(
        _ request: URLRequest,
        through session: URLSession,
        limit: JSONReplyLimit
    ) async throws -> (LimitedJSONReply, URLResponse) {
        let delegate = PluginTrackedTaskDelegate(registry: inFlight)
        defer { delegate.finish() }
        do {
            return try await session.limitedJSONReply(
                for: request, delegate: delegate, startGate: delegate.startGate, limit: limit
            )
        } catch let error as URLError {
            guard error.code == .cancelled else {
                throw TypesenseError.connectionFailed(error.localizedDescription)
            }
            let refusal: Error? = tlsDelegate.takeRefusal()
            throw refusal ?? TypesenseError.requestCancelled
        }
    }

    private func send(
        _ request: URLRequest,
        through session: URLSession,
        taskBox: PluginURLSessionTaskBox?
    ) async throws -> (Data, URLResponse) {
        let taskBox = taskBox ?? PluginURLSessionTaskBox()
        inFlight.add(taskBox)
        defer { inFlight.remove(taskBox) }
        return try await withCheckedThrowingContinuation { continuation in
            let task = session.dataTask(with: request) { [tlsDelegate] data, response, error in
                taskBox.finish()
                if let error {
                    if (error as? URLError)?.code == .cancelled {
                        let refusal: Error? = tlsDelegate.takeRefusal()
                        continuation.resume(throwing: refusal ?? TypesenseError.requestCancelled)
                    } else {
                        continuation.resume(throwing: TypesenseError.connectionFailed(error.localizedDescription))
                    }
                    return
                }
                guard let data, let response else {
                    continuation.resume(throwing: TypesenseError.invalidResponse("Empty response"))
                    return
                }
                continuation.resume(returning: (data, response))
            }
            taskBox.set(task)
            task.resume()
        }
    }

    // MARK: - Helpers

    func serialize(_ object: [String: Any]) throws -> String {
        guard JSONSerialization.isValidJSONObject(object) else {
            throw TypesenseError.invalidResponse("Invalid request body")
        }
        let data = try JSONSerialization.data(withJSONObject: object, options: [.sortedKeys])
        return String(data: data, encoding: .utf8) ?? "{}"
    }


    /// A `multi_search` answers 200 and reports a per-search failure in the result, so the
    /// transport status never carries it.
    private func searchError(_ result: [String: Any]) -> TypesenseError {
        let message = (result["error"] as? String) ?? "Search failed"
        let code = (result["code"] as? Int) ?? 0
        return code == 401 || code == 403 ? .authFailed(message) : .serverError(message)
    }

    func mapError(_ response: TypesenseResponse, fallback: String) -> TypesenseError {
        let reason = self.reason(from: response)
        if response.statusCode == 401 || response.statusCode == 403 {
            return .authFailed(reason ?? fallback)
        }
        return .serverError(reason ?? "HTTP \(response.statusCode): \(fallback)")
    }

    private func reason(from response: TypesenseResponse) -> String? {
        guard let json = response.json as? [String: Any] else {
            return response.rawText.isEmpty ? nil : response.rawText
        }
        return json["message"] as? String
    }
}
