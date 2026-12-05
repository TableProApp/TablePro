import Foundation

public enum TrinoAuth: Sendable, Equatable {
    case none
    case basic(password: String)
    case jwt(token: String)
}

public struct TrinoTLSOptions: Sendable, Equatable {
    public enum VerificationMode: Sendable, Equatable {
        case full
        case caOnly
        case insecure
    }

    public var mode: VerificationMode
    public var anchorCertificate: Data?
    public var clientCredential: URLCredential?
    // Behind a tunnel the URL names its loopback forward, so `full` checks the certificate against this name.
    public var serverName: String?

    public init(
        mode: VerificationMode = .full,
        anchorCertificate: Data? = nil,
        clientCredential: URLCredential? = nil,
        serverName: String? = nil
    ) {
        self.mode = mode
        self.anchorCertificate = anchorCertificate
        self.clientCredential = clientCredential
        self.serverName = serverName
    }

    public static let systemDefault = TrinoTLSOptions(mode: .full)
    public static let insecure = TrinoTLSOptions(mode: .insecure)
}

public struct TrinoClientConfig: Sendable {
    public var host: String
    public var port: Int
    public var useTLS: Bool
    public var tls: TrinoTLSOptions
    public var user: String
    public var source: String
    public var catalog: String?
    public var schema: String?
    public var timeZone: String?
    public var auth: TrinoAuth
    public var clientTags: [String]
    public var extraCredentials: [String: String]
    public var flavor: TrinoServerFlavor
    public var requestTimeoutSeconds: Int

    public init(
        host: String,
        port: Int = 8_080,
        useTLS: Bool = false,
        tls: TrinoTLSOptions = .systemDefault,
        user: String,
        source: String = "TablePro",
        catalog: String? = nil,
        schema: String? = nil,
        timeZone: String? = nil,
        auth: TrinoAuth = .none,
        clientTags: [String] = [],
        extraCredentials: [String: String] = [:],
        flavor: TrinoServerFlavor = .trino,
        requestTimeoutSeconds: Int = 60
    ) {
        self.host = host
        self.port = port
        self.useTLS = useTLS
        self.tls = tls
        self.user = user
        self.source = source
        self.catalog = catalog
        self.schema = schema
        self.timeZone = timeZone
        self.auth = auth
        self.clientTags = clientTags
        self.extraCredentials = extraCredentials
        self.flavor = flavor
        self.requestTimeoutSeconds = requestTimeoutSeconds
    }

    public var protocolHeaders: TrinoProtocolHeaders { flavor.protocolHeaders }

    // A value may hold `=`, as base64 padding does, so only the first one splits; an entry without one is dropped.
    public static func extraCredentials(fromField text: String) -> [String: String] {
        var credentials: [String: String] = [:]
        for entry in text.split(separator: ",") {
            guard let (name, value) = TrinoSessionState.parsePair(String(entry)) else { continue }
            credentials[name] = value.trimmingCharacters(in: .whitespaces)
        }
        return credentials
    }

    public var scheme: String { useTLS ? "https" : "http" }

    public var statementURL: URL? {
        var components = URLComponents()
        components.scheme = scheme
        components.host = host
        components.port = port
        components.path = "/v1/statement"
        return components.url
    }

    public var plaintextCredential: TrinoCredentialKind? {
        guard !useTLS else { return nil }
        switch auth {
        case .none:
            return nil
        case .basic:
            return .password
        case .jwt:
            return .accessToken
        }
    }

    public var authorizationHeader: String? {
        switch auth {
        case .none:
            return nil
        case .basic(let password):
            let credentials = "\(user):\(password)"
            return "Basic \(Data(credentials.utf8).base64EncodedString())"
        case .jwt(let token):
            return "Bearer \(token)"
        }
    }
}
