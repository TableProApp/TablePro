import Foundation
@testable import TablePro
import TableProPluginKit
import TableProSSHConfig
import Testing

// A DuckDB driver from before Remote mode had an SSL Mode: it declares the Remote fields it read then.
private final class DuckDBDriverBeforeSSLMode: NSObject, TableProPlugin, DriverPlugin {
    static let pluginName = "DuckDB Driver"
    static let pluginVersion = "1.1.0"
    static let pluginDescription = "DuckDB as it shipped before the SSL Mode field"
    static let capabilities: [PluginCapability] = [.databaseDriver]

    static let databaseTypeId = "DuckDB"
    static let databaseDisplayName = "DuckDB"
    static let iconName = "duckdb-icon"
    static let defaultPort = 9_494
    static let connectionMode: ConnectionMode = .apiOnly
    static let additionalConnectionFields: [ConnectionField] = ["duckdbMode", "duckdbHost", "duckdbPort", "duckdbToken"]
        .map { ConnectionField(id: $0, label: $0) }

    func createDriver(config: DriverConnectionConfig) -> any PluginDatabaseDriver {
        fatalError("Not used in tests")
    }
}

// The current driver, which declares every field the curated entry lists.
private final class DuckDBDriverWithSSLMode: NSObject, TableProPlugin, DriverPlugin {
    static let pluginName = "DuckDB Driver"
    static let pluginVersion = "1.2.0"
    static let pluginDescription = "DuckDB with the SSL Mode field"
    static let capabilities: [PluginCapability] = [.databaseDriver]

    static let databaseTypeId = "DuckDB"
    static let databaseDisplayName = "DuckDB"
    static let iconName = "duckdb-icon"
    static let defaultPort = 9_494
    static let connectionMode: ConnectionMode = .apiOnly
    static let additionalConnectionFields: [ConnectionField] = PluginMetadataRegistry.shared
        .curatedSnapshot(for: .duckdb)?.connection.additionalConnectionFields ?? []

    func createDriver(config: DriverConnectionConfig) -> any PluginDatabaseDriver {
        fatalError("Not used in tests")
    }
}

// A DuckDB driver from before MotherDuck: it declares Connection Type with Local File and Remote only.
private final class DuckDBDriverBeforeMotherDuck: NSObject, TableProPlugin, DriverPlugin {
    static let pluginName = "DuckDB Driver"
    static let pluginVersion = "1.2.0"
    static let pluginDescription = "DuckDB as it shipped before MotherDuck"
    static let capabilities: [PluginCapability] = [.databaseDriver]

    static let databaseTypeId = "DuckDB"
    static let databaseDisplayName = "DuckDB"
    static let iconName = "duckdb-icon"
    static let defaultPort = 9_494
    static let connectionMode: ConnectionMode = .apiOnly
    static let additionalConnectionFields: [ConnectionField] = [
        ConnectionField(
            id: "duckdbMode",
            label: "Connection Type",
            defaultValue: "local",
            fieldType: .dropdown(options: [
                ConnectionField.DropdownOption(value: "local", label: "Local File"),
                ConnectionField.DropdownOption(value: "remote", label: "Remote (Quack, experimental)")
            ]),
            section: .authentication
        )
    ] + ["duckdbFilePath", "duckdbHost", "duckdbPort", "duckdbToken", "duckdbAlias", "duckdbSSLMode"]
        .map { ConnectionField(id: $0, label: $0) }

    func createDriver(config: DriverConnectionConfig) -> any PluginDatabaseDriver {
        fatalError("Not used in tests")
    }
}

// A Beancount driver from before Run Ledger Plugins, which ran every ledger's plugins.
private final class BeancountDriverBeforeLedgerPlugins: NSObject, TableProPlugin, DriverPlugin {
    static let pluginName = "Beancount Driver"
    static let pluginVersion = "1.0.0"
    static let pluginDescription = "Beancount as it shipped before Run Ledger Plugins"
    static let capabilities: [PluginCapability] = [.databaseDriver]

    static let databaseTypeId = "Beancount"
    static let databaseDisplayName = "Beancount"
    static let iconName = "beancount-icon"
    static let defaultPort = 0
    static let connectionMode: ConnectionMode = .fileBased
    static let additionalConnectionFields: [ConnectionField] = []

    func createDriver(config: DriverConnectionConfig) -> any PluginDatabaseDriver {
        fatalError("Not used in tests")
    }
}

private final class BeancountDriverWithLedgerPlugins: NSObject, TableProPlugin, DriverPlugin {
    static let pluginName = "Beancount Driver"
    static let pluginVersion = "1.1.0"
    static let pluginDescription = "Beancount with Run Ledger Plugins"
    static let capabilities: [PluginCapability] = [.databaseDriver]

    static let databaseTypeId = "Beancount"
    static let databaseDisplayName = "Beancount"
    static let iconName = "beancount-icon"
    static let defaultPort = 0
    static let connectionMode: ConnectionMode = .fileBased
    static let additionalConnectionFields: [ConnectionField] = PluginMetadataRegistry.shared
        .curatedSnapshot(for: .beancount)?.connection.additionalConnectionFields ?? []

    func createDriver(config: DriverConnectionConfig) -> any PluginDatabaseDriver {
        fatalError("Not used in tests")
    }
}

// A SQL Server driver from before Sign In With, which signs in with the browser's token whatever the row says.
private final class MSSQLDriverBeforeAccessTokens: NSObject, TableProPlugin, DriverPlugin {
    static let pluginName = "SQL Server Driver"
    static let pluginVersion = "1.0.0"
    static let pluginDescription = "SQL Server as it shipped before access tokens"
    static let capabilities: [PluginCapability] = [.databaseDriver]

    static let databaseTypeId = "SQL Server"
    static let databaseDisplayName = "SQL Server"
    static let iconName = "mssql-icon"
    static let defaultPort = 1_433
    static let additionalConnectionFields: [ConnectionField] = [ConnectionField(id: "mssqlAuthMethod", label: "Method")]
        + EntraAuthFields.standard(gatedBy: "mssqlAuthMethod", value: "entra")

    func createDriver(config: DriverConnectionConfig) -> any PluginDatabaseDriver {
        fatalError("Not used in tests")
    }
}

struct DriverSettingNotSupportedErrorTests {
    @Test("A SQL Server driver from before access tokens is refused for a token and still signs in with the browser")
    func olderSQLServerDriverRefusesAToken() {
        func refusal(_ fields: [String: String]) -> DriverSettingNotSupportedError? {
            DriverSettingNotSupportedError.refusal(
                for: DatabaseConnection(name: "Azure", host: "azure.example.com", type: .mssql, additionalFields: fields),
                pluginType: MSSQLDriverBeforeAccessTokens.self
            )
        }

        #expect(refusal(["mssqlAuthMethod": "entra", "entraSignIn": "token"])?.setting
            == .field(label: String(localized: "Sign In With")))
        #expect(refusal(["mssqlAuthMethod": "entra", "entraSignIn": "browser"]) == nil)
        #expect(refusal(["mssqlAuthMethod": "entra"]) == nil)
        #expect(refusal(["mssqlAuthMethod": "sql", "entraSignIn": "token"]) == nil)
    }

    private func remote(sslMode: String?, mode: String = "remote", ssh: SSHConfiguration = SSHConfiguration()) -> DatabaseConnection {
        var fields = ["duckdbMode": mode, "duckdbHost": "quack.internal", "duckdbPort": "9494"]
        fields["duckdbSSLMode"] = sslMode
        return DatabaseConnection(
            name: "quack", host: "localhost", port: 9_494, type: .duckdb, sshConfig: ssh, additionalFields: fields
        )
    }

    @Test("A driver from before SSL Mode is refused for every mode that is not Automatic, naming the setting")
    func olderDriverRefusesAChosenMode() throws {
        for mode in ["disabled", "required", "verifyIdentity", "verifyFingerprint"] {
            let refusal = try #require(
                DriverSettingNotSupportedError.refusal(for: remote(sslMode: mode), pluginType: DuckDBDriverBeforeSSLMode.self),
                "\(mode) would connect as Automatic"
            )
            #expect(refusal.setting == .field(label: String(localized: "SSL Mode")))
            #expect(refusal.errorDescription?.contains("DuckDB") == true)
        }
    }

    @Test("Automatic, or no stored mode, is what the older driver does anyway, so it connects")
    func olderDriverKeepsAutomatic() {
        for mode in [nil, "", "automatic"] {
            #expect(
                DriverSettingNotSupportedError.refusal(for: remote(sslMode: mode), pluginType: DuckDBDriverBeforeSSLMode.self)
                    == nil,
                "\(mode ?? "nil")"
            )
        }
    }

    @Test("A Local File row keeps whatever its hidden Remote SSL Mode holds, since it dials nothing")
    func hiddenFieldIsNotChecked() {
        let local = remote(sslMode: "required", mode: "local")
        #expect(DriverSettingNotSupportedError.refusal(for: local, pluginType: DuckDBDriverBeforeSSLMode.self) == nil)
    }

    @Test("A driver from before SSL Mode is refused any tunnel, Automatic included, since it would send the token in plain HTTP")
    func olderDriverRefusesATunnel() throws {
        var ssh = SSHConfiguration()
        ssh.enabled = true
        ssh.host = "bastion.example.com"
        ssh.username = "deploy"
        for mode in [nil, "automatic"] {
            let connection = remote(sslMode: mode, ssh: ssh)
            let refusal = try #require(
                DriverSettingNotSupportedError.refusal(for: connection, pluginType: DuckDBDriverBeforeSSLMode.self)
            )
            #expect(refusal.setting == .tunnel)
        }
        let current = remote(sslMode: "automatic", ssh: ssh)
        #expect(DriverSettingNotSupportedError.refusal(for: current, pluginType: DuckDBDriverWithSSLMode.self) == nil)
    }

    @Test("A driver that declares the field is never refused")
    func currentDriverConnects() {
        for mode in ["disabled", "required", "verifyIdentity", "verifyFingerprint"] {
            #expect(
                DriverSettingNotSupportedError.refusal(for: remote(sslMode: mode), pluginType: DuckDBDriverWithSSLMode.self)
                    == nil,
                "\(mode)"
            )
        }
    }

    private func duckdb(mode: String?) -> DatabaseConnection {
        var fields = ["duckdbFilePath": "/path/to/analytics.duckdb", "duckdbMotherDuckDatabase": "my_db"]
        fields["duckdbMode"] = mode
        return DatabaseConnection(name: "duck", database: "", type: .duckdb, additionalFields: fields)
    }

    @Test("A driver from before MotherDuck is refused a MotherDuck row it would open as a local file, naming the option")
    func olderDriverRefusesMotherDuck() throws {
        let refusal = try #require(
            DriverSettingNotSupportedError.refusal(for: duckdb(mode: "motherduck"), pluginType: DuckDBDriverBeforeMotherDuck.self)
        )
        #expect(refusal.setting == .option(label: String(localized: "Connection Type"), option: "MotherDuck"))
        #expect(refusal.errorDescription?.contains("MotherDuck") == true)
        #expect(refusal.errorDescription?.contains("DuckDB") == true)
    }

    @Test("A driver that offers MotherDuck connects a MotherDuck row")
    func currentDriverConnectsMotherDuck() {
        #expect(DriverSettingNotSupportedError.refusal(for: duckdb(mode: "motherduck"), pluginType: DuckDBDriverWithSSLMode.self) == nil)
    }

    @Test("A driver from before MotherDuck still connects the modes it offers")
    func olderDriverKeepsItsModes() {
        for mode in [nil, "", "local", "remote"] {
            #expect(
                DriverSettingNotSupportedError.refusal(for: duckdb(mode: mode), pluginType: DuckDBDriverBeforeMotherDuck.self) == nil,
                "\(mode ?? "nil")"
            )
        }
    }

    private func confining(
        _ connection: DatabaseConnection,
        fields: [String: String],
        pluginType: any DriverPlugin.Type
    ) -> DriverSettingNotSupportedError? {
        DriverSettingNotSupportedError.refusal(
            for: connection,
            driverFields: connection.additionalFields.merging(fields) { $1 },
            pluginType: pluginType
        )
    }

    @Test("A driver from before Allow File Access is refused a file it would open with access, whatever is stored")
    func olderDriverRefusesAConfinedFile() throws {
        for fields in [[:], ["duckdbAllowFileAccess": "false"], ["duckdbAllowFileAccess": ""]] {
            for mode in [nil, "", "local"] {
                let refusal = try #require(
                    confining(duckdb(mode: mode), fields: fields, pluginType: DuckDBDriverBeforeMotherDuck.self),
                    "\(fields) \(mode ?? "nil")"
                )
                #expect(refusal.setting == .option(label: String(localized: "Allow File Access"), option: String(localized: "Off")))
                #expect(refusal.errorDescription?.contains("DuckDB") == true)
            }
        }
    }

    @Test("A driver from before Allow File Access still opens a file with access, a server, MotherDuck and memory")
    func olderDriverOpensWhatIsNotConfined() {
        let memory = DatabaseConnection(name: "scratch", database: ":memory:", type: .duckdb)
        let off = ["duckdbAllowFileAccess": "false"]
        let old = DuckDBDriverBeforeMotherDuck.self

        #expect(confining(duckdb(mode: "local"), fields: ["duckdbAllowFileAccess": "true"], pluginType: old) == nil)
        #expect(confining(duckdb(mode: "remote"), fields: off, pluginType: old) == nil)
        #expect(confining(duckdb(mode: "motherduck"), fields: off, pluginType: old) == nil)
        #expect(confining(memory, fields: off, pluginType: old) == nil)
    }

    @Test("A driver that declares Allow File Access opens a file with it off")
    func currentDriverConfinesTheFile() {
        let fields = ["duckdbAllowFileAccess": "false"]
        #expect(confining(duckdb(mode: "local"), fields: fields, pluginType: DuckDBDriverWithSSLMode.self) == nil)
    }

    @Test("A mode the plugin does not know is refused as stored, before any driver reads it as a file", arguments: ["local ", "Local", "lakehouse"])
    func unknownModeIsRefused(mode: String) throws {
        for pluginType in [DuckDBDriverBeforeMotherDuck.self, DuckDBDriverWithSSLMode.self] as [any DriverPlugin.Type] {
            let refusal = try #require(
                confining(duckdb(mode: mode), fields: [:], pluginType: pluginType), "\(pluginType)"
            )
            #expect(refusal.setting == .option(label: String(localized: "Connection Type"), option: mode))
        }
    }

    private func ledger(_ fields: [String: String]) -> DatabaseConnection {
        DatabaseConnection(name: "Books", database: "/books/b.beancount", type: .beancount, additionalFields: fields)
    }

    @Test("A Beancount driver from before Run Ledger Plugins is refused a ledger whose plugins are off, whatever is stored")
    func olderBeancountDriverIsRefused() throws {
        let label = String(localized: "Run Ledger Plugins")
        for fields in [[:], ["beancountRunLedgerPlugins": "false"]] {
            let refusal = try #require(
                confining(ledger([:]), fields: fields, pluginType: BeancountDriverBeforeLedgerPlugins.self), "\(fields)"
            )
            #expect(refusal.setting == .option(label: label, option: String(localized: "Off")))
        }
        let on = ["beancountRunLedgerPlugins": "true"]
        #expect(confining(ledger([:]), fields: on, pluginType: BeancountDriverBeforeLedgerPlugins.self) == nil)
    }

    @Test("A Beancount driver that declares Run Ledger Plugins opens a ledger with them off")
    func currentBeancountDriverOpensTheLedger() {
        let off = ["beancountRunLedgerPlugins": "false"]
        #expect(confining(ledger([:]), fields: off, pluginType: BeancountDriverWithLedgerPlugins.self) == nil)
    }

    @Test("A type whose curated entry names no such field is never refused")
    func otherTypesAreUntouched() {
        let connection = DatabaseConnection(
            name: "pg", host: "db.internal", port: 5_432, type: .postgresql,
            additionalFields: ["duckdbSSLMode": "required"]
        )
        #expect(DriverSettingNotSupportedError.refusal(for: connection, pluginType: DuckDBDriverBeforeSSLMode.self) == nil)
    }
}
