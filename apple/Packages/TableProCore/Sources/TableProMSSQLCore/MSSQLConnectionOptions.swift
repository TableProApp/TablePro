import Foundation

public struct MSSQLConnectionOptions: Sendable, Equatable {
    public var host: String
    public var port: Int
    public var user: String
    public var password: String
    public var database: String
    public var schema: String
    public var encryptionLevel: MSSQLEncryptionLevel
    public var applicationName: String
    public var loginTimeoutSeconds: Int
    public var authMethod: MSSQLAuthMethod
    public var kerberosCachePath: String?
    public var kerberosServicePrincipal: String?

    // No default: a caller that forgets it would encrypt without checking who answers.
    public var certificateVerification: MSSQLCertificateVerification
    public var caCertificatePath: String?

    // Sent in place of a user name and password, read only when `authMethod == .entra`.
    public var fedAuthToken: String?

    public static let defaultPort = 1_433
    public static let defaultSchema = "dbo"
    public static let defaultApplicationName = "TablePro"
    public static let defaultEncryptionLevel: MSSQLEncryptionLevel = .request
    public static let defaultLoginTimeoutSeconds = 30

    public init(
        host: String,
        port: Int = MSSQLConnectionOptions.defaultPort,
        user: String,
        password: String,
        database: String,
        schema: String = MSSQLConnectionOptions.defaultSchema,
        encryptionLevel: MSSQLEncryptionLevel = MSSQLConnectionOptions.defaultEncryptionLevel,
        certificateVerification: MSSQLCertificateVerification,
        applicationName: String = MSSQLConnectionOptions.defaultApplicationName,
        loginTimeoutSeconds: Int = MSSQLConnectionOptions.defaultLoginTimeoutSeconds,
        authMethod: MSSQLAuthMethod = .sqlServer,
        kerberosCachePath: String? = nil,
        kerberosServicePrincipal: String? = nil
    ) {
        self.host = host
        self.port = port
        self.authMethod = authMethod
        self.kerberosCachePath = kerberosCachePath
        self.kerberosServicePrincipal = kerberosServicePrincipal
        switch authMethod {
        case .sqlServer:
            self.user = user
            self.password = password
        case .windows, .entra:
            self.user = ""
            self.password = ""
        }
        self.database = database
        self.schema = schema
        // Whoever reads an access token can sign in with it, so it never goes to a server that can't encrypt.
        self.encryptionLevel = authMethod == .entra ? .require : encryptionLevel
        self.certificateVerification = certificateVerification
        self.applicationName = applicationName
        self.loginTimeoutSeconds = loginTimeoutSeconds
    }
}

public extension MSSQLConnectionOptions {
    enum AdditionalFieldKey {
        public static let schema = "mssqlSchema"
        public static let authMethod = "mssqlAuthMethod"
        public static let connectTimeoutMilliseconds = "connectTimeoutMilliseconds"
        public static let connectTimeoutSeconds = "connectTimeoutSeconds"
    }

    static func schema(from additionalFields: [String: String]) -> String {
        let raw = additionalFields[AdditionalFieldKey.schema] ?? ""
        return raw.isEmpty ? defaultSchema : raw
    }

    static func authMethod(from additionalFields: [String: String]) -> MSSQLAuthMethod {
        MSSQLAuthMethod(rawValue: additionalFields[AdditionalFieldKey.authMethod] ?? "") ?? .sqlServer
    }

    static func connectTimeoutMilliseconds(from additionalFields: [String: String]) -> Int {
        if let milliseconds = positiveMilliseconds(
            additionalFields[AdditionalFieldKey.connectTimeoutMilliseconds]
        ) {
            return milliseconds
        }
        if let seconds = Double(additionalFields[AdditionalFieldKey.connectTimeoutSeconds] ?? ""),
           seconds > 0,
           seconds.isFinite {
            return positiveMilliseconds(String(seconds * 1_000)) ?? defaultLoginTimeoutSeconds * 1_000
        }
        return defaultLoginTimeoutSeconds * 1_000
    }

    private static func positiveMilliseconds(_ value: String?) -> Int? {
        let maximum = Double(Int32.max) * 1_000
        guard let value,
              let milliseconds = Double(value),
              milliseconds > 0,
              milliseconds.isFinite else { return nil }
        return max(1, Int(min(milliseconds.rounded(.up), maximum)))
    }
}
