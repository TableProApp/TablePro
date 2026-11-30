import Foundation
import os
import TableProGzip
import TableProHTTP
import TableProNumberFormatting
import TableProPluginKit
import TableProSnowflakeCore

struct SnowflakeQueryResult: Sendable {
    var columns: [SnowflakeColumnMeta]
    var rows: [[PluginCellValueBox]]
    var affectedRows: Int
    var isTruncated: Bool
    var statusMessage: String?
}

final class SnowflakeConnection: @unchecked Sendable {
    struct ResolvedParameters {
        var account: String
        var user: String
        var password: String
        var mfaPasscode: String
        var authMethod: String
        var privateKeyPath: String
        var privateKeyPassphrase: String
        var oauthToken: String
        var warehouse: String
        var database: String
        var schema: String
        var role: String
    }

    let account: SnowflakeAccount?
    let params: ResolvedParameters
    private let connectionIdentifier: String

    private let sessions: SnowflakeURLSessions
    private var session: URLSession { sessions.query }
    private var connectSession: URLSession { sessions.connect }
    private let lock = NSLock()
    private let heartbeat = SnowflakeHeartbeat()
    private var sessionToken: String?
    private var renewalToken: String?
    private var activeRequestIDs: [String: Set<String>] = [:]
    // The requests a Stop can mean, and those it covered. A Stop aborts and holds back only these.
    private var stoppableRequestIDs: Set<String> = []
    private var stoppedRequestIDs: Set<String> = []
    private var sequenceId = 0
    private var connectTask: Task<Void, Error>?
    private var renewalTask: Task<Void, Error>?

    var sessionFingerprint: String {
        Self.sessionFingerprint(params: params, account: account, connectionIdentifier: connectionIdentifier)
    }

    static func sessionFingerprint(
        params: ResolvedParameters,
        account: SnowflakeAccount?,
        connectionIdentifier: String
    ) -> String {
        SnowflakeSessionKey.fingerprint(
            connectionId: connectionIdentifier,
            host: account?.host ?? params.account,
            user: params.user,
            authMethod: params.authMethod,
            role: params.role
        )
    }

    static func connectionIdentifier(of config: DriverConnectionConfig) -> String {
        config.additionalFields["connectionId"] ?? ""
    }

    private var _serverVersion: String?

    // Read once per shared session: every pooled driver reports the same server.
    var serverVersion: String? {
        get { lock.withLock { _serverVersion } }
        set { lock.withLock { _serverVersion = newValue } }
    }

    /// Statements the connection issues for itself, such as the connect-time `USE` calls, belong to
    /// no driver and are never the target of a Stop.
    static let sessionOwner = "session"

    private var _currentDatabase: String?
    private var _currentSchema: String?
    private var _currentWarehouse: String?
    private var _currentRole: String?

    private static let logger = Logger(subsystem: "com.TablePro", category: "SnowflakeConnection")
    private static let appName = "TablePro"
    private static let appVersion = Bundle(for: SnowflakeConnection.self)
        .object(forInfoDictionaryKey: "CFBundleShortVersionString") as? String ?? "0.0.0"
    static let defaultConnectTimeoutMilliseconds = 120_000
    private static let requestTimeout: TimeInterval = 120

    var currentDatabase: String? { lock.withLock { _currentDatabase } }
    var currentSchema: String? { lock.withLock { _currentSchema } }
    var currentWarehouse: String? { lock.withLock { _currentWarehouse } }
    var currentRole: String? { lock.withLock { _currentRole } }

    convenience init(config: DriverConnectionConfig) {
        self.init(config: config, params: Self.resolveParameters(from: config))
    }

    init(config: DriverConnectionConfig, params: ResolvedParameters) {
        self.params = params
        self.account = SnowflakeAccount(params.account)
        self.connectionIdentifier = Self.connectionIdentifier(of: config)

        let configuration = URLSessionConfiguration.ephemeral
        configuration.timeoutIntervalForRequest = Self.requestTimeout
        configuration.timeoutIntervalForResource = 600
        let connectConfiguration = URLSessionConfiguration.ephemeral
        connectConfiguration.timeoutIntervalForRequest = TimeInterval(PluginConnectTimeout.maximumMilliseconds) / 1_000
        connectConfiguration.timeoutIntervalForResource = TimeInterval(PluginConnectTimeout.maximumMilliseconds) / 1_000
        self.sessions = SnowflakeURLSessions(
            query: URLSession(
                configuration: configuration, delegate: PluginRedirectRefusingDelegate(), delegateQueue: nil
            ),
            connect: URLSession(
                configuration: connectConfiguration, delegate: PluginRedirectRefusingDelegate(), delegateQueue: nil
            )
        )

        self._currentDatabase = params.database.isEmpty ? nil : params.database
        self._currentSchema = params.schema.isEmpty ? nil : params.schema
        self._currentWarehouse = params.warehouse.isEmpty ? nil : params.warehouse
        self._currentRole = params.role.isEmpty ? nil : params.role
    }

    // MARK: - Parameter Resolution

    static func resolveParameters(from config: DriverConnectionConfig) -> ResolvedParameters {
        let fields = config.additionalFields
        func field(_ key: String) -> String {
            fields[key]?.trimmingCharacters(in: .whitespaces) ?? ""
        }
        func pick(_ custom: String, _ standard: String) -> String {
            custom.isEmpty ? standard : custom
        }
        var params = ResolvedParameters(
            account: pick(field("snowflakeAccount"), config.host),
            user: pick(field("snowflakeUser"), config.username),
            password: pick(field("snowflakePassword"), config.password),
            mfaPasscode: field("snowflakeMFAPasscode"),
            authMethod: pick(field("snowflakeAuthMethod"), "password"),
            privateKeyPath: field("snowflakePrivateKeyPath"),
            privateKeyPassphrase: field("snowflakePrivateKeyPassphrase"),
            oauthToken: field("snowflakeOAuthToken"),
            warehouse: field("snowflakeWarehouse"),
            database: pick(field("snowflakeDatabase"), config.database),
            schema: field("snowflakeSchema"),
            role: field("snowflakeRole")
        )

        let connectionName = fields["snowflakeConnectionName"]?.trimmingCharacters(in: .whitespaces) ?? ""
        if !connectionName.isEmpty, let toml = SnowflakeConnectionsTOML.parameters(forConnection: connectionName) {
            params.merge(toml: toml)
        }
        return params
    }

    // MARK: - Connection Lifecycle

    func connectIfNeeded(timeoutMilliseconds: Int = SnowflakeConnection.defaultConnectTimeoutMilliseconds) async throws {
        enum Pending {
            case alreadyConnected
            case task(Task<Void, Error>)
        }
        let pending: Pending = lock.withLock {
            if sessionToken != nil { return .alreadyConnected }
            if let connectTask { return .task(connectTask) }
            let task = Task {
                defer { self.lock.withLock { self.connectTask = nil } }
                try await self.connect(timeoutMilliseconds: timeoutMilliseconds)
            }
            connectTask = task
            return .task(task)
        }
        if case .task(let task) = pending {
            try await task.value
        }
    }

    func connect(timeoutMilliseconds: Int) async throws {
        _ = try resolvedAccount()
        let deadline = PluginConnectDeadline(milliseconds: timeoutMilliseconds)
        switch params.authMethod {
        case "keyPair":
            try await loginWithKeyPair(deadline: deadline)
        case "oauth":
            try await login(authenticator: "OAUTH", extra: ["TOKEN": params.oauthToken], deadline: deadline)
        case "externalBrowser":
            try await loginWithExternalBrowser(deadline: deadline)
        default:
            try await loginWithPassword(deadline: deadline)
        }
    }

    func disconnect() {
        let token = lock.withLock { sessionToken }
        guard token != nil else { return }
        lock.withLock {
            sessionToken = nil
            renewalToken = nil
            activeRequestIDs.removeAll()
            stoppableRequestIDs.removeAll()
            stoppedRequestIDs.removeAll()
        }
        Task { [weak self] in
            await self?.heartbeat.stop()
            try? await self?.postLogout(token: token)
        }
    }

    func ping() async throws {
        _ = try await query("SELECT 1")
    }

    // MARK: - Authentication

    private func loginWithPassword(deadline: PluginConnectDeadline) async throws {
        let account = try resolvedAccount()
        if let cachedToken = SnowflakeMFATokenStore.token(for: account, user: params.user) {
            do {
                try await login(
                    authenticator: "USERNAME_PASSWORD_MFA",
                    extra: ["PASSWORD": params.password, "TOKEN": cachedToken],
                    deadline: deadline
                )
                return
            } catch {
                if case .loginFailed? = error as? SnowflakeError {
                    SnowflakeMFATokenStore.clear(for: account, user: params.user)
                }
                Self.logger.info("Login with the cached MFA token failed; retrying with credentials")
            }
        }

        var extra: [String: Any] = ["PASSWORD": params.password]
        let usesPasscode = !params.mfaPasscode.isEmpty
            && !SnowflakeMFATokenStore.isPasscodeRejected(params.mfaPasscode, for: account, user: params.user)
        if usesPasscode {
            extra["PASSCODE"] = params.mfaPasscode
            extra["EXT_AUTHN_DUO_METHOD"] = "passcode"
        }
        do {
            try await login(authenticator: "SNOWFLAKE", extra: extra, deadline: deadline)
        } catch let error as SnowflakeError {
            if usesPasscode, case .loginFailed(let code, _) = error,
               ["394507", "394633"].contains(code) {
                SnowflakeMFATokenStore.markPasscodeRejected(params.mfaPasscode, for: account, user: params.user)
            }
            throw error
        }
    }

    private func loginWithKeyPair(deadline: PluginConnectDeadline) async throws {
        let path = NSString(string: params.privateKeyPath).expandingTildeInPath
        guard let pem = try? String(contentsOfFile: path, encoding: .utf8) else {
            throw SnowflakeError.configuration("Could not read private key file at \(params.privateKeyPath)")
        }
        let auth = SnowflakeKeyPairAuth(
            accountName: try resolvedAccount().name,
            user: params.user,
            privateKeyPEM: pem,
            passphrase: params.privateKeyPassphrase.isEmpty ? nil : params.privateKeyPassphrase
        )
        let jwt = try auth.makeJWT()
        try await login(authenticator: "SNOWFLAKE_JWT", extra: ["TOKEN": jwt], deadline: deadline)
    }

    private func loginWithExternalBrowser(deadline: PluginConnectDeadline) async throws {
        let account = try resolvedAccount()
        if let idToken = SnowflakeIdTokenStore.token(for: account, user: params.user) {
            do {
                try await login(authenticator: "ID_TOKEN", extra: ["TOKEN": idToken], deadline: deadline)
                return
            } catch {
                if case .loginFailed? = error as? SnowflakeError {
                    SnowflakeIdTokenStore.clear(for: account, user: params.user)
                }
                Self.logger.info("Login with the cached SSO id token failed; falling back to browser authentication")
            }
        }

        let server = SnowflakeBrowserAuthServer()
        let port = try await server.start(timeout: deadline.remainingSeconds())

        let authRequest: [String: Any] = [
            "data": [
                "ACCOUNT_NAME": account.name,
                "LOGIN_NAME": params.user,
                "AUTHENTICATOR": "EXTERNALBROWSER",
                "BROWSER_MODE_REDIRECT_PORT": String(port)
            ]
        ]

        let authResponse: [String: Any]
        do {
            authResponse = try await postJSON(
                path: "/session/authenticator-request",
                queryItems: Self.trackingQueryItems(),
                body: authRequest,
                token: nil,
                connectDeadline: deadline
            )
        } catch {
            server.stop()
            throw error
        }

        guard let data = authResponse["data"] as? [String: Any],
              let ssoURLString = data["ssoUrl"] as? String else {
            server.stop()
            throw SnowflakeError.authFailed("Snowflake did not return an SSO URL for browser authentication")
        }
        guard let ssoURL = WebPageOpener.page(ssoURLString, scope: .https) else {
            server.stop()
            throw SnowflakeError.authFailed(
                String(localized: "Snowflake returned a sign-in page that is not an https address, so TablePro did not open it.")
            )
        }
        let proofKey = data["proofKey"] as? String ?? ""

        _ = await MainActor.run {
            WebPageOpener.open(ssoURL, scope: .https)
        }

        let token: String
        do {
            token = try await server.waitForToken(timeout: deadline.remainingSeconds())
        } catch {
            server.stop()
            throw error
        }

        try await login(
            authenticator: "EXTERNALBROWSER",
            extra: ["TOKEN": token, "PROOF_KEY": proofKey],
            deadline: deadline
        )
    }

    private func login(
        authenticator: String,
        extra: [String: Any],
        deadline: PluginConnectDeadline
    ) async throws {
        let account = try resolvedAccount()
        var data: [String: Any] = [
            "ACCOUNT_NAME": account.name,
            "LOGIN_NAME": params.user,
            "CLIENT_APP_ID": Self.appName,
            "CLIENT_APP_VERSION": Self.appVersion,
            "CLIENT_ENVIRONMENT": [
                "APPLICATION": Self.appName,
                "OS": "Mac OS",
                "OCSP_MODE": "FAIL_OPEN"
            ],
            "SESSION_PARAMETERS": sessionParameters(for: authenticator)
        ]
        if authenticator != "SNOWFLAKE" {
            data["AUTHENTICATOR"] = authenticator
        }
        for (key, value) in extra {
            data[key] = value
        }

        var queryItems = Self.trackingQueryItems()
        if !params.warehouse.isEmpty { queryItems.append(URLQueryItem(name: "warehouse", value: params.warehouse)) }
        if !params.database.isEmpty { queryItems.append(URLQueryItem(name: "databaseName", value: params.database)) }
        if !params.schema.isEmpty { queryItems.append(URLQueryItem(name: "schemaName", value: params.schema)) }
        if !params.role.isEmpty { queryItems.append(URLQueryItem(name: "roleName", value: params.role)) }

        let response = try await postJSON(
            path: "/session/v1/login-request",
            queryItems: queryItems,
            body: ["data": data],
            token: nil,
            connectDeadline: deadline
        )

        guard (response["success"] as? Bool) == true,
              let responseData = response["data"] as? [String: Any],
              let token = responseData["token"] as? String else {
            let message = response["message"] as? String ?? "Authentication failed"
            let code = Self.codeString(response["code"])
            if ["394507", "394508", "394633"].contains(code) {
                throw SnowflakeError.loginFailed(
                    code: code,
                    message: "\(message) Open the connection settings and refresh the MFA Passcode (TOTP) with a current code from your authenticator."
                )
            }
            throw SnowflakeError.loginFailed(code: code, message: message)
        }

        lock.withLock {
            sessionToken = token
            renewalToken = responseData["masterToken"] as? String
        }
        if let mfaToken = responseData["mfaToken"] as? String, !mfaToken.isEmpty {
            SnowflakeMFATokenStore.store(mfaToken, for: account, user: params.user)
            Self.logger.info("Login succeeded (\(authenticator, privacy: .public)); MFA token cached for reuse")
        } else if authenticator == "SNOWFLAKE" || authenticator == "USERNAME_PASSWORD_MFA" {
            Self.logger.info("Login succeeded (\(authenticator, privacy: .public)); no mfaToken returned; ALLOW_CLIENT_MFA_CACHING may be disabled on this account")
        }
        if let idToken = responseData["idToken"] as? String, !idToken.isEmpty {
            SnowflakeIdTokenStore.store(idToken, for: account, user: params.user)
            Self.logger.info("SSO id token cached; subsequent connects skip the browser")
        }
        applySessionInfo(responseData["sessionInfo"] as? [String: Any])
        startHeartbeat(tokenValiditySeconds: responseData["masterValidityInSeconds"] as? Double ?? 14_400)
    }

    private func startHeartbeat(tokenValiditySeconds: Double) {
        let interval = SnowflakeHeartbeat.interval(masterValiditySeconds: tokenValiditySeconds)
        Task { [weak self] in
            await self?.heartbeat.start(interval: interval) { [weak self] in
                await self?.sendHeartbeat()
            }
        }
    }

    private func sendHeartbeat() async {
        guard let token = lock.withLock({ sessionToken }) else { return }
        do {
            let response = try await postJSON(
                path: "/session/heartbeat",
                queryItems: Self.trackingQueryItems(),
                body: [:],
                token: token
            )
            if Self.codeString(response["code"]) == "390112" {
                try await renewSession()
            }
        } catch {
            Self.logger.warning("Session heartbeat failed: \(error.localizedDescription)")
        }
    }

    private func renewSession() async throws {
        let (oldToken, renewal) = lock.withLock { (sessionToken, renewalToken) }
        guard let renewal else { throw SnowflakeError.notConnected }

        let response = try await postJSON(
            path: "/session/token-request",
            queryItems: Self.trackingQueryItems(),
            body: ["oldSessionToken": oldToken ?? "", "requestType": "RENEW"],
            token: renewal
        )

        guard (response["success"] as? Bool) == true,
              let data = response["data"] as? [String: Any],
              let newToken = data["sessionToken"] as? String else {
            let message = response["message"] as? String ?? "Session renewal failed"
            throw SnowflakeError.loginFailed(code: Self.codeString(response["code"]), message: message)
        }

        lock.withLock {
            sessionToken = newToken
            if let newRenewalToken = data["masterToken"] as? String {
                renewalToken = newRenewalToken
            }
        }
    }

    private func sessionParameters(for authenticator: String) -> [String: Any] {
        var parameters: [String: Any] = [
            "CLIENT_STORE_TEMPORARY_CREDENTIAL": true,
            "CLIENT_SESSION_KEEP_ALIVE": true,
            "QUERY_TAG": Self.appName
        ]
        if authenticator == "SNOWFLAKE" || authenticator == "USERNAME_PASSWORD_MFA" {
            parameters["CLIENT_REQUEST_MFA_TOKEN"] = true
        }
        return parameters
    }

    private func postLogout(token: String?) async throws {
        guard token != nil else { return }
        _ = try? await postJSON(
            path: "/session/logout-request",
            queryItems: Self.trackingQueryItems(),
            body: [:],
            token: token
        )
    }

    // MARK: - Query Execution

    // `singleStatement` has the server refuse a text holding a second statement the host's split missed.
    // `isUserStatement` marks a statement a Stop holds back; host cleanup after a Stop runs in the same cancelled task.
    func query(
        _ sql: String,
        parameters: [PluginCellValue] = [],
        owner: String = SnowflakeConnection.sessionOwner,
        singleStatement: Bool = false,
        isUserStatement: Bool = false
    ) async throws -> SnowflakeQueryResult {
        try await performQuery(
            sql, parameters: parameters, owner: owner, singleStatement: singleStatement, isUserStatement: isUserStatement
        )
    }

    // Renewal is per request. Running a whole query again after one would submit its statement a
    // second time, under a new request id, while the first is still running.
    private func sendWithSession(
        _ request: (_ token: String) async throws -> [String: Any]
    ) async throws -> (response: [String: Any], token: String) {
        let sent = try await SnowflakeSessionRenewal.send(
            currentToken: { lock.withLock { sessionToken } },
            isExpired: { SnowflakeError.isReauthenticationCode(Self.codeString($0["code"])) },
            renew: { try await self.renewOrReconnect(replacing: $0) },
            request: request
        )
        guard let sent else { throw SnowflakeError.notConnected }
        return sent
    }

    // One renewal at a time. A second one would send a token the first already replaced, and the
    // server's refusal of it would log the shared session in again, dropping its state.
    private func renewOrReconnect(replacing expired: String) async throws {
        let pending: Task<Void, Error>? = lock.withLock {
            if let renewalTask { return renewalTask }
            guard sessionToken == expired else { return nil }
            let task = Task {
                defer { self.lock.withLock { self.renewalTask = nil } }
                do {
                    try await self.renewSession()
                } catch {
                    self.lock.withLock { self.sessionToken = nil }
                    try await self.connectIfNeeded()
                }
            }
            renewalTask = task
            return task
        }
        try await pending?.value
    }

    // Checked before every send: a session renewal sends again a request the server refused, which a Stop during the
    // renewal aborted for nothing. A user statement also checks its task, since a request sent from a cancelled task
    // still goes out.
    private func refuseIfStopped(_ requestID: String, isUserStatement: Bool) throws {
        let stopped = lock.withLock { stoppedRequestIDs.contains(requestID) }
        if stopped || (isUserStatement && Task.isCancelled) { throw CancellationError() }
    }

    private func abortRequest(_ requestID: String, token: String) async {
        _ = try? await postJSON(
            path: "/queries/v1/abort-request",
            queryItems: Self.trackingQueryItems(),
            body: ["requestId": requestID],
            token: token
        )
    }

    /// One Snowflake session is shared by the driver the user sees and by every pooled metadata
    /// driver behind it, so an abort has to name whose work it is stopping. Aborting the whole
    /// session made Stop on a query cancel a sidebar refresh running beside it, and cancel a save's
    /// remaining statements.
    func cancelQueries(owner: String) {
        let (requestIDs, token) = lock.withLock {
            let running = (activeRequestIDs[owner] ?? []).intersection(stoppableRequestIDs)
            stoppedRequestIDs.formUnion(running)
            return (running, sessionToken)
        }
        guard !requestIDs.isEmpty, let token else { return }
        Task { [weak self] in
            for requestID in requestIDs {
                await self?.abortRequest(requestID, token: token)
            }
        }
    }

    private func performQuery(
        _ sql: String,
        parameters: [PluginCellValue] = [],
        owner: String,
        singleStatement: Bool,
        isUserStatement: Bool
    ) async throws -> SnowflakeQueryResult {
        let (data, token) = try await submitQuery(
            sql, parameters: parameters, owner: owner, singleStatement: singleStatement, isUserStatement: isUserStatement
        )
        if let resultIds = data["resultIds"] as? String, !resultIds.isEmpty {
            return try await collectMultiStatementResults(ids: resultIds)
        }
        applyFinalSessionInfo(data)
        return try await buildResult(from: data, token: token)
    }

    private func submitQuery(
        _ sql: String,
        parameters: [PluginCellValue],
        owner: String,
        singleStatement: Bool = false,
        isUserStatement: Bool
    ) async throws -> (data: [String: Any], token: String) {
        guard lock.withLock({ sessionToken }) != nil else {
            throw SnowflakeError.notConnected
        }

        let requestID = UUID().uuidString.lowercased()
        let sequence = lock.withLock { () -> Int in
            sequenceId += 1
            activeRequestIDs[owner, default: []].insert(requestID)
            // Not the host's cleanup, sent from a task a Stop already cancelled, such as its ROLLBACK after the Stop.
            if isUserStatement || !Task.isCancelled { stoppableRequestIDs.insert(requestID) }
            return sequenceId
        }
        defer {
            lock.withLock {
                activeRequestIDs[owner]?.remove(requestID)
                if activeRequestIDs[owner]?.isEmpty == true { activeRequestIDs[owner] = nil }
                stoppableRequestIDs.remove(requestID)
                stoppedRequestIDs.remove(requestID)
            }
        }

        var body: [String: Any] = [
            "sqlText": sql,
            "asyncExec": false,
            "sequenceId": sequence,
            "querySubmissionTime": Int(Date().timeIntervalSince1970 * 1_000)
        ]
        if !parameters.isEmpty {
            body["bindings"] = SnowflakeBindingEncoder.encode(parameters)
        } else if singleStatement {
            // Explicit, so an account or user default of 0 cannot let a second statement run.
            body["parameters"] = ["MULTI_STATEMENT_COUNT": 1]
        } else if SnowflakeSchemaQueries.isLikelyMultiStatement(sql) {
            body["parameters"] = ["MULTI_STATEMENT_COUNT": 0]
        }

        let requestBody = body
        let submitted = try await sendWithSession { token in
            try self.refuseIfStopped(requestID, isUserStatement: isUserStatement)
            return try await self.postJSON(
                path: "/queries/v1/query-request",
                queryItems: Self.trackingQueryItems(requestID: requestID),
                body: requestBody,
                token: token
            )
        }
        let (response, token) = try await pollIfInProgress(
            submitted.response, token: submitted.token, requestID: requestID
        )

        guard (response["success"] as? Bool) == true else {
            let message = response["message"] as? String ?? "Query failed"
            let code = Self.codeString(response["code"])
            throw SnowflakeError.queryFailed(code: code, message: message)
        }

        guard let data = response["data"] as? [String: Any] else {
            throw SnowflakeError.invalidResponse("Query response had no data")
        }
        return (data, token)
    }

    private func collectMultiStatementResults(ids: String) async throws -> SnowflakeQueryResult {
        var combinedAffected = 0
        var last: SnowflakeQueryResult?
        for id in ids.components(separatedBy: ",") where !id.isEmpty {
            let fetched = try await sendWithSession { token in
                try await self.getJSON(path: "/queries/\(id)/result", token: token)
            }
            let (response, token) = try await pollIfInProgress(fetched.response, token: fetched.token, requestID: nil)
            guard (response["success"] as? Bool) == true,
                  let data = response["data"] as? [String: Any] else {
                let message = response["message"] as? String ?? "Statement failed"
                throw SnowflakeError.queryFailed(code: Self.codeString(response["code"]), message: message)
            }
            applyFinalSessionInfo(data)
            let result = try await buildResult(from: data, token: token)
            combinedAffected += result.affectedRows
            last = result
        }
        guard var result = last else {
            throw SnowflakeError.invalidResponse("Multi-statement response had no results")
        }
        result.affectedRows = combinedAffected
        return result
    }

    private static func trackingQueryItems(requestID: String = UUID().uuidString.lowercased()) -> [URLQueryItem] {
        [
            URLQueryItem(name: "requestId", value: requestID),
            URLQueryItem(name: "request_guid", value: UUID().uuidString.lowercased())
        ]
    }

    private static let queryPollTimeout: TimeInterval = 2_700

    private func pollIfInProgress(
        _ initial: [String: Any],
        token initialToken: String,
        requestID: String?
    ) async throws -> (response: [String: Any], token: String) {
        var response = initial
        var token = initialToken
        let deadline = Date().addingTimeInterval(Self.queryPollTimeout)
        while Self.isInProgress(response) {
            guard let data = response["data"] as? [String: Any],
                  let resultPath = data["getResultUrl"] as? String else {
                break
            }
            guard Date() < deadline else {
                // The statement would keep running after the caller is told it failed.
                if let requestID {
                    await abortRequest(requestID, token: token)
                }
                throw SnowflakeError.timeout("Query did not finish within 45 minutes")
            }
            (response, token) = try await sendWithSession { token in
                try await self.getJSON(path: resultPath, token: token)
            }
        }
        if Self.isInProgress(response) {
            throw SnowflakeError.invalidResponse("Query is still running but Snowflake returned no result URL")
        }
        return (response, token)
    }

    private static func chunkRequestHeaders(from data: [String: Any]) -> [String: String] {
        var headers = data["chunkHeaders"] as? [String: String] ?? [:]
        if headers.isEmpty, let qrmk = data["qrmk"] as? String {
            headers["x-amz-server-side-encryption-customer-algorithm"] = "AES256"
            headers["x-amz-server-side-encryption-customer-key"] = qrmk
        }
        return headers
    }

    private func buildResult(from data: [String: Any], token: String) async throws -> SnowflakeQueryResult {
        let columns = Self.parseColumns(data["rowtype"] as? [[String: Any]] ?? [])

        var rows: [[PluginCellValueBox]] = []
        if let inlineRowset = data["rowset"] as? [[Any]] {
            rows = Self.rows(from: inlineRowset, columns: columns)
        }

        let affectedRows = SnowflakeStatementType.affectedRows(
            statementTypeId: (data["statementTypeId"] as? NSNumber)?.intValue ?? 0,
            row: rows.first
        )

        if let chunks = data["chunks"] as? [[String: Any]], !chunks.isEmpty {
            rows.append(contentsOf: try await downloadChunks(
                chunks,
                headers: Self.chunkRequestHeaders(from: data),
                columns: columns
            ))
        }

        return SnowflakeQueryResult(
            columns: columns,
            rows: rows,
            affectedRows: affectedRows,
            isTruncated: false,
            statusMessage: nil
        )
    }

    struct StreamedResult {
        let columns: [SnowflakeColumnMeta]
        let inlineRows: [[PluginCellValueBox]]
        let estimatedRowCount: Int
        let chunkURLs: [URL]
        let chunkHeaders: [String: String]
    }

    func queryStreamed(
        _ sql: String,
        owner: String = SnowflakeConnection.sessionOwner
    ) async throws -> StreamedResult {
        // A streamed read is the user's capped read or an export, and neither has anything to clean up after a Stop.
        let (data, _) = try await submitQuery(sql, parameters: [], owner: owner, isUserStatement: true)
        applyFinalSessionInfo(data)

        let columns = Self.parseColumns(data["rowtype"] as? [[String: Any]] ?? [])
        let inlineRows = Self.rows(from: data["rowset"] as? [[Any]] ?? [], columns: columns)
        let chunks = data["chunks"] as? [[String: Any]] ?? []
        let chunkRowCount = chunks.reduce(0) { $0 + (($1["rowCount"] as? Int) ?? 0) }
        let headers = Self.chunkRequestHeaders(from: data)
        let urls = try Self.chunkURLs(chunks)

        return StreamedResult(
            columns: columns,
            inlineRows: inlineRows,
            estimatedRowCount: inlineRows.count + chunkRowCount,
            chunkURLs: urls,
            chunkHeaders: headers
        )
    }

    // Chunks reach `body` in order. A download starts only as a chunk is handed on, so the chunks downloading or
    // waiting for one that lags never number more than `chunkDownloadWorkers`.
    func forEachChunk(
        of result: StreamedResult,
        _ body: ([[PluginCellValueBox]]) async throws -> Void
    ) async throws {
        let urls = result.chunkURLs
        guard !urls.isEmpty else { return }
        let headers = result.chunkHeaders
        let columns = result.columns
        let session = self.session
        try await withThrowingTaskGroup(of: (Int, [[PluginCellValueBox]]).self) { group in
            var nextIndex = 0
            while nextIndex < min(Self.chunkDownloadWorkers, urls.count) {
                let index = nextIndex
                group.addTask {
                    (index, try await Self.downloadChunk(
                        urls[index], headers: headers, session: session, columns: columns
                    ))
                }
                nextIndex += 1
            }
            var held: [Int: [[PluginCellValueBox]]] = [:]
            var nextToHandOn = 0
            while let (index, rows) = try await group.next() {
                held[index] = rows
                while let ready = held.removeValue(forKey: nextToHandOn) {
                    try await body(ready)
                    nextToHandOn += 1
                    if nextIndex < urls.count {
                        let next = nextIndex
                        group.addTask {
                            (next, try await Self.downloadChunk(
                                urls[next], headers: headers, session: session, columns: columns
                            ))
                        }
                        nextIndex += 1
                    }
                }
            }
        }
    }

    private static let chunkDownloadWorkers = 4

    private func downloadChunks(
        _ chunks: [[String: Any]],
        headers: [String: String],
        columns: [SnowflakeColumnMeta]
    ) async throws -> [[PluginCellValueBox]] {
        let urls = try Self.chunkURLs(chunks)
        guard !urls.isEmpty else { return [] }

        var rowsByChunk = [[[PluginCellValueBox]]](repeating: [], count: urls.count)
        try await withThrowingTaskGroup(of: (Int, [[PluginCellValueBox]]).self) { group in
            var nextIndex = 0
            while nextIndex < min(Self.chunkDownloadWorkers, urls.count) {
                let index = nextIndex
                group.addTask { [sessions] in
                    (index, try await Self.downloadChunk(
                        urls[index], headers: headers, session: sessions.query, columns: columns
                    ))
                }
                nextIndex += 1
            }
            while let (index, rows) = try await group.next() {
                rowsByChunk[index] = rows
                if nextIndex < urls.count {
                    let next = nextIndex
                    group.addTask { [sessions] in
                        (next, try await Self.downloadChunk(
                            urls[next], headers: headers, session: sessions.query, columns: columns
                        ))
                    }
                    nextIndex += 1
                }
            }
        }
        return rowsByChunk.flatMap { $0 }
    }

    // Chunks come from cloud storage with no Snowflake credential, so any https host is fine and nothing else is.
    private static func chunkURLs(_ chunks: [[String: Any]]) throws -> [URL] {
        try chunks.compactMap { $0["url"] as? String }.map { value in
            guard let url = URL(string: value), HTTPOrigin(url)?.scheme == "https" else {
                throw SnowflakeError.invalidResponse(String(localized: "Snowflake returned a result chunk address that is not https."))
            }
            return url
        }
    }

    private static func downloadChunk(
        _ url: URL,
        headers: [String: String],
        session: URLSession,
        columns: [SnowflakeColumnMeta]
    ) async throws -> [[PluginCellValueBox]] {
        var request = URLRequest(url: url)
        request.timeoutInterval = Self.requestTimeout
        for (key, value) in headers {
            request.setValue(value, forHTTPHeaderField: key)
        }
        let (rawData, http) = try await SnowflakeHTTPClient.send(request, session: session)
        guard http.statusCode == 200 else {
            throw SnowflakeError.invalidResponse("Failed to download result chunk")
        }
        return try parseChunkRows(gunzipIfNeeded(rawData), columns: columns)
    }

    // MARK: - USE / Session

    func switchDatabase(to database: String) async throws {
        _ = try await query("USE DATABASE \(quoteIdentifier(database))")
        lock.withLock { _currentDatabase = database }
    }

    func switchSchema(to schema: String) async throws {
        _ = try await query("USE SCHEMA \(quoteIdentifier(schema))")
        lock.withLock { _currentSchema = schema }
    }

    func quoteIdentifier(_ name: String) -> String {
        SnowflakeSQL.quoteIdentifier(name)
    }

    // MARK: - HTTP Helpers

    private func postJSON(
        path: String,
        queryItems: [URLQueryItem],
        body: [String: Any],
        token: String?,
        accept: String = "application/json",
        connectDeadline: PluginConnectDeadline? = nil
    ) async throws -> [String: Any] {
        var components = URLComponents(
            url: try resolvedAccount().origin.followServerURL(path),
            resolvingAgainstBaseURL: false
        )
        components?.queryItems = queryItems
        guard let url = components?.url else {
            throw SnowflakeError.configuration("Could not build request URL")
        }

        var request = URLRequest(url: url)
        request.httpMethod = "POST"
        request.httpBody = try JSONSerialization.data(withJSONObject: body)
        request.timeoutInterval = connectDeadline?.remainingSeconds() ?? Self.requestTimeout
        applyCommonHeaders(&request, token: token, accept: accept)

        return try await send(request, connectDeadline: connectDeadline)
    }

    // The server names the result path, and the session token goes with it, so it stays on the account's origin.
    private func getJSON(path: String, token: String?) async throws -> [String: Any] {
        var request = URLRequest(url: try resolvedAccount().origin.followServerURL(path))
        request.httpMethod = "GET"
        request.timeoutInterval = Self.requestTimeout
        applyCommonHeaders(&request, token: token)
        return try await send(request)
    }

    private func resolvedAccount() throws -> SnowflakeAccount {
        guard let account else {
            throw SnowflakeError.configuration(String(
                format: String(localized: "\"%@\" is not a Snowflake account. Enter an identifier such as myorg-myaccount or xy12345.us-east-2.aws."),
                params.account
            ))
        }
        return account
    }

    private func applyCommonHeaders(_ request: inout URLRequest, token: String?, accept: String = "application/json") {
        request.setValue("application/json", forHTTPHeaderField: "Content-Type")
        request.setValue(accept, forHTTPHeaderField: "Accept")
        request.setValue("\(Self.appName)/\(Self.appVersion)", forHTTPHeaderField: "User-Agent")
        if let token {
            request.setValue("Snowflake Token=\"\(token)\"", forHTTPHeaderField: "Authorization")
        }
    }

    private func send(
        _ request: URLRequest,
        connectDeadline: PluginConnectDeadline? = nil
    ) async throws -> [String: Any] {
        let requestSession = connectDeadline == nil ? session : connectSession
        let (data, http) = try await SnowflakeHTTPClient.send(
            request,
            session: requestSession,
            connectDeadline: connectDeadline
        )
        guard (200..<300).contains(http.statusCode) else {
            let bodyText = String(data: data, encoding: .utf8) ?? ""
            Self.logger.error(
                "HTTP \(http.statusCode, privacy: .public) from \(request.url?.path ?? "?", privacy: .private(mask: .hash)): \(String(bodyText.prefix(160)), privacy: .private)"
            )
            throw SnowflakeError.invalidResponse("Snowflake returned HTTP \(http.statusCode) for \(request.url?.path ?? "request"): \(bodyText.prefix(300))")
        }
        guard let json = try JSONSerialization.jsonObject(with: data) as? [String: Any] else {
            throw SnowflakeError.invalidResponse("Snowflake returned a non-JSON response")
        }
        return json
    }

    // MARK: - Parsing Helpers

    private func applySessionInfo(_ info: [String: Any]?) {
        guard let info else { return }
        lock.withLock {
            _currentDatabase = Self.nonEmptyString(info["databaseName"])
            _currentSchema = Self.nonEmptyString(info["schemaName"])
            _currentWarehouse = Self.nonEmptyString(info["warehouseName"])
            _currentRole = Self.nonEmptyString(info["roleName"])
        }
    }

    private static func nonEmptyString(_ value: Any?) -> String? {
        guard let string = value as? String, !string.isEmpty else { return nil }
        return string
    }

    private func applyFinalSessionInfo(_ data: [String: Any]) {
        lock.withLock {
            if let value = data["finalDatabaseName"] as? String, !value.isEmpty { _currentDatabase = value }
            if let value = data["finalSchemaName"] as? String, !value.isEmpty { _currentSchema = value }
            if let value = data["finalWarehouseName"] as? String, !value.isEmpty { _currentWarehouse = value }
            if let value = data["finalRoleName"] as? String, !value.isEmpty { _currentRole = value }
        }
    }

    private static func parseColumns(_ rowtype: [[String: Any]]) -> [SnowflakeColumnMeta] {
        rowtype.map { entry in
            SnowflakeColumnMeta(
                name: entry["name"] as? String ?? "",
                internalType: entry["type"] as? String ?? "text",
                nullable: entry["nullable"] as? Bool ?? true,
                precision: entry["precision"] as? Int,
                scale: entry["scale"] as? Int,
                length: entry["length"] as? Int
            )
        }
    }

    /// The endpoint writes a cell's value in Snowflake's own encoding, so a row can only be read
    /// against the `rowtype` that describes it. Every result path funnels through here for that
    /// reason: a row decoded without its columns is a row of raw wire text.
    static func rows(from rowset: [[Any]], columns: [SnowflakeColumnMeta]) -> [[PluginCellValueBox]] {
        rowset.map { row in
            row.indices.map { index in
                box(row[index], as: index < columns.count ? columns[index] : nil)
            }
        }
    }

    private static func box(_ value: Any, as column: SnowflakeColumnMeta?) -> PluginCellValueBox {
        if value is NSNull { return .null }
        let text: String
        if let string = value as? String {
            text = string
        } else if let number = value as? NSNumber {
            text = NumberText.text(for: number)
        } else {
            text = String(describing: value)
        }
        guard let column else { return .text(text) }
        return SnowflakeValueDecoder.decode(text, as: column)
    }

    private static func parseChunkRows(
        _ data: Data,
        columns: [SnowflakeColumnMeta]
    ) throws -> [[PluginCellValueBox]] {
        let candidates: [Data] = [data, Data("[".utf8) + data + Data("]".utf8)]
        for candidate in candidates {
            if let parsed = try? JSONSerialization.jsonObject(with: candidate) as? [[Any]] {
                return rows(from: parsed, columns: columns)
            }
        }
        throw SnowflakeError.invalidResponse("Could not parse result chunk JSON")
    }

    private static func codeString(_ value: Any?) -> String {
        if let string = value as? String { return string }
        if let number = value as? NSNumber { return number.stringValue }
        return ""
    }

    private static func isInProgress(_ response: [String: Any]) -> Bool {
        let code = codeString(response["code"])
        return code == "333333" || code == "333334"
    }

    // MARK: - Gzip

    private static func gunzipIfNeeded(_ data: Data) throws -> Data {
        guard data.starts(with: [0x1F, 0x8B]) else { return data }
        do {
            return try GzipInflater.decompress(data)
        } catch {
            throw SnowflakeError.invalidResponse(error.localizedDescription)
        }
    }
}

private extension SnowflakeConnection.ResolvedParameters {
    mutating func merge(toml: [String: String]) {
        func fill(_ keyPath: WritableKeyPath<Self, String>, _ tomlKey: String) {
            if self[keyPath: keyPath].isEmpty, let value = toml[tomlKey], !value.isEmpty {
                self[keyPath: keyPath] = value
            }
        }
        fill(\.account, "account")
        fill(\.user, "user")
        fill(\.password, "password")
        fill(\.privateKeyPath, "private_key_path")
        fill(\.privateKeyPath, "private_key_file")
        fill(\.oauthToken, "token")
        fill(\.warehouse, "warehouse")
        fill(\.database, "database")
        fill(\.schema, "schema")
        fill(\.role, "role")
        if let authenticator = toml["authenticator"], authMethod == "password" {
            switch authenticator.lowercased() {
            case "snowflake_jwt": authMethod = "keyPair"
            case "oauth": authMethod = "oauth"
            case "externalbrowser": authMethod = "externalBrowser"
            default: break
            }
        }
    }
}

// A URLSession keeps its delegate until it is invalidated, so each connection's two sessions are
// invalidated when the last request path holding them lets go. Invalidating any earlier would make a
// late request raise instead of fail.
final class SnowflakeURLSessions: Sendable {
    let query: URLSession
    let connect: URLSession

    init(query: URLSession, connect: URLSession) {
        self.query = query
        self.connect = connect
    }

    deinit {
        query.finishTasksAndInvalidate()
        connect.finishTasksAndInvalidate()
    }
}
