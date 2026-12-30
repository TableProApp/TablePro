@testable import TableProMSSQLCore
import Testing

@Suite("MSSQL auth method")
struct MSSQLConnectionOptionsAuthMethodTests {
    @Test("SQL Server auth passes username and password through")
    func sqlServerKeepsCredentials() {
        let options = MSSQLConnectionOptions(
            host: "db.example.com",
            user: "sa",
            password: "hunter2",
            database: "app",
            certificateVerification: .none,
            authMethod: .sqlServer
        )
        #expect(options.user == "sa")
        #expect(options.password == "hunter2")
        #expect(options.authMethod == .sqlServer)
    }

    @Test("Windows auth blanks username and password so FreeTDS takes the GSS path")
    func windowsBlanksCredentials() {
        let options = MSSQLConnectionOptions(
            host: "db.example.com",
            user: "sa",
            password: "hunter2",
            database: "app",
            certificateVerification: .none,
            authMethod: .windows
        )
        #expect(options.user == "")
        #expect(options.password == "")
        #expect(options.authMethod == .windows)
    }

    @Test("Entra ID blanks username and password so the token carries the login")
    func entraBlanksCredentials() {
        var options = MSSQLConnectionOptions(
            host: "db.example.com",
            user: "sa",
            password: "hunter2",
            database: "app",
            certificateVerification: .none,
            authMethod: .entra
        )
        #expect(options.user == "")
        #expect(options.password == "")
        #expect(options.authMethod == .entra)
        #expect(options.fedAuthToken == nil)

        options.fedAuthToken = "eyJhbGciOiJSUzI1NiJ9.payload.signature"
        #expect(options.fedAuthToken == "eyJhbGciOiJSUzI1NiJ9.payload.signature")
    }

    @Test("Default auth method is SQL Server")
    func defaultsToSqlServer() {
        let options = MSSQLConnectionOptions(
            host: "h", user: "u", password: "p", database: "d", certificateVerification: .none
        )
        #expect(options.authMethod == .sqlServer)
    }

    @Test("authMethod(from:) resolves the additional field, defaulting to SQL Server")
    func resolvesFromAdditionalFields() {
        #expect(MSSQLConnectionOptions.authMethod(from: ["mssqlAuthMethod": "windows"]) == .windows)
        #expect(MSSQLConnectionOptions.authMethod(from: ["mssqlAuthMethod": "sql"]) == .sqlServer)
        #expect(MSSQLConnectionOptions.authMethod(from: ["mssqlAuthMethod": "entra"]) == .entra)
        #expect(MSSQLConnectionOptions.authMethod(from: [:]) == .sqlServer)
        #expect(MSSQLConnectionOptions.authMethod(from: ["mssqlAuthMethod": "nonsense"]) == .sqlServer)
    }

    @Test("remaining millisecond budget takes precedence over configured seconds")
    func resolvesConnectTimeoutBudget() {
        #expect(MSSQLConnectionOptions.connectTimeoutMilliseconds(from: [
            "connectTimeoutMilliseconds": "1250",
            "connectTimeoutSeconds": "30"
        ]) == 1_250)
        #expect(MSSQLConnectionOptions.connectTimeoutMilliseconds(from: [
            "connectTimeoutSeconds": "2.5"
        ]) == 2_500)
    }

    @Test("connect timeout keeps the driver default for old hosts")
    func defaultsConnectTimeoutForOldHosts() {
        #expect(
            MSSQLConnectionOptions.connectTimeoutMilliseconds(from: [:])
                == MSSQLConnectionOptions.defaultLoginTimeoutSeconds * 1_000
        )
        #expect(
            MSSQLConnectionOptions.connectTimeoutMilliseconds(from: ["connectTimeoutMilliseconds": "invalid"])
                == MSSQLConnectionOptions.defaultLoginTimeoutSeconds * 1_000
        )
    }

    @Test("connect deadline reports one shrinking budget across phases")
    func deadlineKeepsOneBudget() async throws {
        let deadline = MSSQLConnectDeadline(timeoutMilliseconds: 500)
        let first = deadline.remainingMilliseconds
        try await Task.sleep(for: .milliseconds(20))
        let second = deadline.remainingMilliseconds

        #expect((1...500).contains(first))
        #expect(second < first)
    }
}

@Suite("MSSQL access token")
struct MSSQLAccessTokenTests {
    @Test("A token is taken without the line break a command prints after it")
    func trimsTheToken() throws {
        #expect(try MSSQLAccessToken.validated("  eyJ0.eyJh.c2ln\n") == "eyJ0.eyJh.c2ln")
    }

    @Test("Anything that isn't one bare token is refused", arguments: [
        "",
        " \n",
        "eyJ0.eyJh c2ln",
        "\"eyJ0.eyJh.c2ln\"",
        "{\"accessToken\":\"eyJ0.eyJh.c2ln\"}",
        "eyJ0.eyJh.\u{00E9}"
    ])
    func refusesWhatIsNotAToken(raw: String) {
        #expect(throws: MSSQLCoreError.self) { try MSSQLAccessToken.validated(raw) }
    }

    @Test("A refusal never repeats what was typed")
    func refusalHidesTheValue() {
        do {
            _ = try MSSQLAccessToken.validated("{\"accessToken\":\"sentinel-secret\"}")
            Issue.record("The value isn't a token")
        } catch {
            #expect(!error.localizedDescription.contains("sentinel-secret"))
        }
    }

    @Test("A token is only sent over an encrypted connection, whatever the SSL mode asks for")
    func tokenRequiresEncryption() {
        func level(_ method: MSSQLAuthMethod) -> MSSQLEncryptionLevel {
            MSSQLConnectionOptions(
                host: "h", user: "", password: "", database: "d",
                encryptionLevel: .request, certificateVerification: .none, authMethod: method
            ).encryptionLevel
        }
        #expect(level(.entra) == .require)
        #expect(level(.sqlServer) == .request)
    }
}
