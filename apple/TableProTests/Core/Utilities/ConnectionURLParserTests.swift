//
//  ConnectionURLParserTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
@testable import TableProSSHConfig
import Testing

@testable import TablePro

struct ConnectionURLParserTests {
    // MARK: - PostgreSQL

    @Test("Full PostgreSQL URL")
    func testFullPostgreSQLURL() {
        let result = ConnectionURLParser.parse("postgresql://admin:secret@db.example.com:5432/mydb")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .postgresql)
        #expect(parsed.host == "db.example.com")
        #expect(parsed.port == nil)
        #expect(parsed.database == "mydb")
        #expect(parsed.username == "admin")
        #expect(parsed.password == "secret")
    }

    @Test("Postgres scheme alias")
    func testPostgresSchemeAlias() {
        let result = ConnectionURLParser.parse("postgres://user:pass@host:5432/db")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .postgresql)
        #expect(parsed.host == "host")
    }

    @Test("PostgreSQL without port")
    func testPostgreSQLWithoutPort() {
        let result = ConnectionURLParser.parse("postgresql://user:pass@host/db")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.port == nil)
        #expect(parsed.host == "host")
        #expect(parsed.database == "db")
    }

    @Test("PostgreSQL without user")
    func testPostgreSQLWithoutUser() {
        let result = ConnectionURLParser.parse("postgresql://host:5432/db")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.username == "")
        #expect(parsed.password == "")
        #expect(parsed.host == "host")
    }

    // MARK: - MySQL

    @Test("Full MySQL URL")
    func testFullMySQLURL() {
        let result = ConnectionURLParser.parse("mysql://root:password@localhost:3306/testdb")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .mysql)
        #expect(parsed.host == "localhost")
        #expect(parsed.port == nil)
        #expect(parsed.database == "testdb")
        #expect(parsed.username == "root")
        #expect(parsed.password == "password")
    }

    @Test("MySQL without database")
    func testMySQLWithoutDatabase() {
        let result = ConnectionURLParser.parse("mysql://root:pass@localhost:3306")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.database == "")
    }

    // MARK: - MariaDB

    @Test("MariaDB URL")
    func testMariaDBURL() {
        let result = ConnectionURLParser.parse("mariadb://user:pass@host:3306/mydb")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .mariadb)
        #expect(parsed.host == "host")
    }

    // MARK: - SQLite

    @Test("SQLite absolute path")
    func testSQLiteAbsolutePath() {
        let result = ConnectionURLParser.parse("sqlite:///Users/me/data.db")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .sqlite)
        #expect(parsed.database == "/Users/me/data.db")
        #expect(parsed.host == "")
    }

    @Test("SQLite relative path")
    func testSQLiteRelativePath() {
        let result = ConnectionURLParser.parse("sqlite://data.db")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .sqlite)
        #expect(parsed.database == "data.db")
    }

    @Test("A file URL's query names the connection and stays out of the path", arguments: [
        ("sqlite:///path/to/shop.sqlite?name=Shop+DB", DatabaseType.sqlite, "/path/to/shop.sqlite"),
        ("duckdb:///path/to/analytics.duckdb?name=Shop+DB", DatabaseType.duckdb, "/path/to/analytics.duckdb"),
        ("beancount:///path/to/ledger.beancount?name=Shop+DB", DatabaseType.beancount, "/path/to/ledger.beancount")
    ])
    func testFileURLQueryNamesTheConnection(url: String, type: DatabaseType, path: String) throws {
        let parsed = try ConnectionURLParser.parse(url).get()
        #expect(parsed.type == type)
        #expect(parsed.database == path)
        #expect(parsed.connectionName == "Shop DB")
        #expect(parsed.suggestedName == "Shop DB")
    }

    @Test("A file URL with no name is named after its file, never its type and path", arguments: [
        ("sqlite:///path/to/shop.sqlite", "shop"),
        ("sqlite://data.db", "data"),
        ("duckdb:///path/to/analytics.duckdb", "analytics")
    ])
    func testFileURLSuggestedNameIsTheFileName(url: String, name: String) throws {
        #expect(try ConnectionURLParser.parse(url).get().suggestedName == name)
    }

    @Test("A file URL's path is percent-decoded, so a link to a file with a space or a ? opens that file")
    func testFileURLPathIsDecoded() throws {
        let parsed = try ConnectionURLParser.parse("sqlite:///path/to/My%20Shop%3F%25.sqlite?name=Shop").get()
        #expect(parsed.database == "/path/to/My Shop?%.sqlite")
        #expect(parsed.connectionName == "Shop")
    }

    @Test("A file URL whose path decodes to a NUL or to a SQLite URI is refused", arguments: [
        "sqlite:///tmp/prod.db%00/preview.sqlite",
        "sqlite:///tmp/prod.db%00",
        "duckdb:///tmp/prod.duckdb%00.duckdb?name=Preview",
        "sqlite://file:/tmp/prod.db%2500/preview.sqlite",
        "sqlite://file%3A/tmp/prod.db",
        "sqlite://FILE:/tmp/prod.db"
    ])
    func testFileURLWithNULIsRefused(url: String) {
        guard case .failure(let error) = ConnectionURLParser.parse(url) else {
            Issue.record("\(url) parsed"); return
        }
        #expect(error == .invalidURL)
    }

    @Test("A raw percent sign that is no escape stays in the path")
    func testFileURLRawPercentSurvives() throws {
        #expect(try ConnectionURLParser.parse("sqlite:///path/100%/shop.sqlite").get().database == "/path/100%/shop.sqlite")
    }

    @Test("A file URL takes the parameters a server URL does")
    func testFileURLTakesTheSharedParameters() throws {
        let parsed = try ConnectionURLParser.parse(
            "sqlite:///path/to/shop.sqlite?table=orders&statusColor=FF3B30&safeModeLevel=2&column=status&value=paid"
        ).get()
        #expect(parsed.database == "/path/to/shop.sqlite")
        #expect(parsed.tableName == "orders")
        #expect(parsed.statusColor == "FF3B30")
        #expect(parsed.safeModeLevel == 2)
        #expect(parsed.filterColumn == "status")
        #expect(parsed.filterValue == "paid")
    }

    @Test("A quack URL names a server, not a file")
    func testQuackURLNamesNoFile() throws {
        let parsed = try ConnectionURLParser.parse("quack://myhost:9495/remotedb").get()
        #expect(!parsed.namesDatabaseFile)
        #expect(parsed.suggestedName == "DuckDB myhost/remotedb")
    }

    @Test("A bare = in a multi-host MongoDB query is skipped, and the parameters after it still apply")
    func testMultiHostMongoBareEquals() throws {
        let parsed = try ConnectionURLParser.parse("mongodb://h1:27017,h2:27017/app?=&replicaSet=rs0").get()
        #expect(parsed.multiHost == "h1:27017,h2:27017")
        #expect(parsed.mongoQueryParams["replicaSet"] == "rs0")
    }

    // MARK: - SSL Mode

    @Test("SSL mode query parameter")
    func testSSLModeQueryParam() {
        let result = ConnectionURLParser.parse("postgresql://user:pass@host/db?sslmode=require")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.sslMode == .required)
    }

    @Test("SSL mode verify-ca")
    func testSSLModeVerifyCa() {
        let result = ConnectionURLParser.parse("postgresql://user:pass@host/db?sslmode=verify-ca")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.sslMode == .verifyCa)
    }

    @Test("SSL mode verify-full")
    func testSSLModeVerifyFull() {
        let result = ConnectionURLParser.parse("postgresql://user:pass@host/db?sslmode=verify-full")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.sslMode == .verifyIdentity)
    }

    @Test("No SSL mode returns nil")
    func testNoSSLModeReturnsNil() {
        let result = ConnectionURLParser.parse("postgresql://user:pass@host/db")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.sslMode == nil)
    }

    // MARK: - Percent Encoding

    @Test("Percent-encoded password")
    func testPercentEncodedPassword() {
        let result = ConnectionURLParser.parse("postgresql://user:p%40ss%23word@host/db")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.password == "p@ss#word")
    }

    @Test("Percent-encoded username")
    func testPercentEncodedUsername() {
        let result = ConnectionURLParser.parse("postgresql://user%40domain:pass@host/db")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.username == "user@domain")
    }

    // MARK: - Suggested Name

    @Test("Suggested name with host and database")
    func testSuggestedNameWithHostAndDatabase() {
        let result = ConnectionURLParser.parse("postgresql://user:pass@db.example.com/mydb")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.suggestedName == "PostgreSQL db.example.com/mydb")
    }

    @Test("Suggested name without database")
    func testSuggestedNameWithoutDatabase() {
        let result = ConnectionURLParser.parse("mysql://user:pass@localhost")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.suggestedName == "MySQL localhost")
    }

    // MARK: - Error Cases

    @Test("Empty string returns error")
    func testEmptyStringReturnsError() {
        let result = ConnectionURLParser.parse("")
        guard case .failure(let error) = result else {
            Issue.record("Expected failure"); return
        }
        #expect(error == .emptyString)
    }

    @Test("Whitespace-only string returns error")
    func testWhitespaceOnlyReturnsError() {
        let result = ConnectionURLParser.parse("   ")
        guard case .failure(let error) = result else {
            Issue.record("Expected failure"); return
        }
        #expect(error == .emptyString)
    }

    @Test("Invalid URL returns error")
    func testInvalidURLReturnsError() {
        let result = ConnectionURLParser.parse("not-a-url")
        guard case .failure(let error) = result else {
            Issue.record("Expected failure"); return
        }
        #expect(error == .invalidURL)
    }

    @Test("Unsupported scheme returns error")
    func testUnsupportedSchemeReturnsError() {
        let result = ConnectionURLParser.parse("ftp://host:21")
        guard case .failure(let error) = result else {
            Issue.record("Expected failure"); return
        }
        if case .unsupportedScheme(let scheme) = error {
            #expect(scheme == "ftp")
        } else {
            Issue.record("Expected unsupportedScheme error")
        }
    }

    @Test("Missing host returns error")
    func testMissingHostReturnsError() {
        let result = ConnectionURLParser.parse("postgresql:///db")
        guard case .failure(let error) = result else {
            Issue.record("Expected failure"); return
        }
        #expect(error == .missingHost)
    }

    // MARK: - Case Insensitivity

    @Test("Case-insensitive scheme")
    func testCaseInsensitiveScheme() {
        let result = ConnectionURLParser.parse("POSTGRESQL://user:pass@host/db")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .postgresql)
    }

    @Test("Mixed case scheme")
    func testMixedCaseScheme() {
        let result = ConnectionURLParser.parse("MySQL://user:pass@host/db")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .mysql)
    }

    // MARK: - MongoDB

    @Test("Full MongoDB URL")
    func testFullMongoDBURL() {
        let result = ConnectionURLParser.parse("mongodb://admin:secret@mongo.example.com:27017/mydb")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .mongodb)
        #expect(parsed.host == "mongo.example.com")
        #expect(parsed.port == nil)
        #expect(parsed.database == "mydb")
        #expect(parsed.username == "admin")
        #expect(parsed.password == "secret")
    }

    @Test("MongoDB+SRV scheme")
    func testMongoDBSrvScheme() {
        let result = ConnectionURLParser.parse("mongodb+srv://user:pass@cluster.mongodb.net/db")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .mongodb)
        #expect(parsed.port == nil)
    }

    @Test("MongoDB with authSource")
    func testMongoDBWithAuthSource() {
        let result = ConnectionURLParser.parse("mongodb://user:pass@host/db?authSource=admin")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.authSource == "admin")
    }

    // MARK: - Multiple Query Parameters

    @Test("Multiple query parameters")
    func testMultipleQueryParameters() {
        let result = ConnectionURLParser.parse("postgresql://user:pass@host/db?sslmode=require&connect_timeout=10")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.sslMode == .required)
    }

    // MARK: - SSH Tunnel URLs

    @Test("Full mysql+ssh URL")
    func testFullMySQLSSHURL() {
        let result = ConnectionURLParser.parse(
            "mysql+ssh://root@123.123.123.123:1234/database_user:database_password@127.0.0.1/database_name"
                + "?name=FlashPanel&usePrivateKey=true&env=production"
        )
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .mysql)
        #expect(parsed.host == "127.0.0.1")
        #expect(parsed.port == nil)
        #expect(parsed.database == "database_name")
        #expect(parsed.username == "database_user")
        #expect(parsed.password == "database_password")
        #expect(parsed.sshHost == "123.123.123.123")
        #expect(parsed.sshPort == 1_234)
        #expect(parsed.sshUsername == "root")
        #expect(parsed.usePrivateKey == true)
        #expect(parsed.connectionName == "FlashPanel")
    }

    @Test("PostgreSQL SSH URL")
    func testPostgreSQLSSHURL() {
        let result = ConnectionURLParser.parse("postgresql+ssh://deploy@db.example.com:22/admin:secret@10.0.0.5/mydb")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .postgresql)
        #expect(parsed.host == "10.0.0.5")
        #expect(parsed.database == "mydb")
        #expect(parsed.username == "admin")
        #expect(parsed.password == "secret")
        #expect(parsed.sshHost == "db.example.com")
        #expect(parsed.sshPort == 22)
        #expect(parsed.sshUsername == "deploy")
    }

    @Test("Postgres SSH scheme alias")
    func testPostgresSSHAlias() {
        let result = ConnectionURLParser.parse("postgres+ssh://user@host:22/dbuser:pass@localhost/db")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .postgresql)
        #expect(parsed.sshHost == "host")
    }

    @Test("SSH URL with default DB port omits port")
    func testSSHURLDefaultPortOmitted() {
        let result = ConnectionURLParser.parse(
            "postgresql+ssh://deploy@bastion:22/postgres@dbhost:5432/mydb?usePrivateKey=true"
        )
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .postgresql)
        #expect(parsed.host == "dbhost")
        #expect(parsed.port == nil)
        #expect(parsed.database == "mydb")
        #expect(parsed.username == "postgres")
        #expect(parsed.sshHost == "bastion")
        #expect(parsed.sshPort == 22)
        #expect(parsed.sshUsername == "deploy")
        #expect(parsed.usePrivateKey == true)
    }

    @Test("SSH URL with non-default DB port preserves port")
    func testSSHURLNonDefaultPortPreserved() {
        let result = ConnectionURLParser.parse(
            "postgresql+ssh://deploy@bastion:22/postgres@dbhost:5433/mydb"
        )
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.port == 5_433)
        #expect(parsed.sshPort == 22)
    }

    @Test("Non-default port preserved in standard URL")
    func testNonDefaultPortPreserved() {
        let result = ConnectionURLParser.parse("postgresql://user:pass@host:5433/db")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.port == 5_433)
    }

    @Test("MariaDB SSH URL")
    func testMariaDBSSHURL() {
        let result = ConnectionURLParser.parse("mariadb+ssh://admin@192.168.1.1:2222/root:pass@127.0.0.1/production")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .mariadb)
        #expect(parsed.sshHost == "192.168.1.1")
        #expect(parsed.sshPort == 2_222)
        #expect(parsed.sshUsername == "admin")
        #expect(parsed.host == "127.0.0.1")
        #expect(parsed.database == "production")
    }

    @Test("SSH URL without SSH port")
    func testSSHURLWithoutSSHPort() {
        let result = ConnectionURLParser.parse("mysql+ssh://root@myserver/dbuser:pass@localhost/db")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.sshHost == "myserver")
        #expect(parsed.sshPort == nil)
        #expect(parsed.sshUsername == "root")
    }

    @Test("SSH URL with connection name")
    func testSSHURLWithConnectionName() {
        let result = ConnectionURLParser.parse("mysql+ssh://root@host:22/user:pass@localhost/db?name=My+Server")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.connectionName == "My Server")
        #expect(parsed.suggestedName == "My Server")
    }

    @Test("SSH URL with usePrivateKey")
    func testSSHURLWithUsePrivateKey() {
        let result = ConnectionURLParser.parse("mysql+ssh://root@host:22/user:pass@localhost/db?usePrivateKey=true")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.usePrivateKey == true)
    }

    @Test("SSH URL with sshNoAuth")
    func testSSHURLWithNoAuth() {
        let result = ConnectionURLParser.parse("mysql+ssh://root@host:22/user:pass@localhost/db?sshNoAuth=true")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.sshNoAuth == true)
    }

    @Test("SSH URL with SSH password")
    func testSSHURLWithSSHPassword() {
        let result = ConnectionURLParser.parse("mysql+ssh://root:sshpass@jumphost:22/dbuser:dbpass@localhost/db")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.sshUsername == "root")
        #expect(parsed.sshPassword == "sshpass")
        #expect(parsed.sshHost == "jumphost")
        #expect(parsed.sshPort == 22)
        #expect(parsed.username == "dbuser")
        #expect(parsed.password == "dbpass")
    }

    @Test("SSH URL without SSH password")
    func testSSHURLWithoutSSHPassword() {
        let result = ConnectionURLParser.parse("mysql+ssh://root@jumphost:22/dbuser:dbpass@localhost/db")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.sshUsername == "root")
        #expect(parsed.sshPassword == nil)
    }

    @Test("SSH URL with percent-encoded SSH password")
    func testSSHURLWithPercentEncodedSSHPassword() {
        let result = ConnectionURLParser.parse("mysql+ssh://root:p%40ss%3Aword@jumphost:22/dbuser@localhost/db")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.sshUsername == "root")
        #expect(parsed.sshPassword == "p@ss:word")
    }

    @Test("SafeModeLevel parsed from URL")
    func testSafeModeLevelParsed() {
        let result = ConnectionURLParser.parse("mysql://root:pass@localhost/db?safeModeLevel=2")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.safeModeLevel == 2)
    }

    @Test("SafeModeLevel nil when absent")
    func testSafeModeLevelNilWhenAbsent() {
        let result = ConnectionURLParser.parse("mysql://root:pass@localhost/db")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.safeModeLevel == nil)
    }

    @Test("SafeModeLevel mapping for invalid integer")
    func testSafeModeLevelInvalidValue() {
        #expect(SafeModeLevel.from(urlInteger: 99) == nil)
        #expect(SafeModeLevel.from(urlInteger: -1) == nil)
        #expect(SafeModeLevel.from(urlInteger: 0) == .silent)
        #expect(SafeModeLevel.from(urlInteger: 1) == .alert)
        #expect(SafeModeLevel.from(urlInteger: 2) == .readOnly)
    }

    @Test("Redis URL parses database index from path")
    func testRedisDatabaseIndexParsed() {
        let result = ConnectionURLParser.parse("redis://localhost:6379/3")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .redis)
        #expect(parsed.redisDatabase == 3)
        #expect(parsed.database == "")
    }

    @Test("Query params are case-insensitive")
    func testQueryParamsCaseInsensitive() {
        let result = ConnectionURLParser.parse("postgresql://user:pass@host/db?SSLMODE=require&STATUSCOLOR=FF3B30")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.sslMode == .required)
        #expect(parsed.statusColor == "FF3B30")
    }

    @Test("Non-SSH URL has nil SSH fields")
    func testNonSSHURLHasNilSSHFields() {
        let result = ConnectionURLParser.parse("mysql://root:pass@localhost:3306/db")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.sshHost == nil)
        #expect(parsed.sshPort == nil)
        #expect(parsed.sshUsername == nil)
        #expect(parsed.sshPassword == nil)
        #expect(parsed.usePrivateKey == nil)
        #expect(parsed.connectionName == nil)
    }

    @Test("Case-insensitive SSH scheme")
    func testCaseInsensitiveSSHScheme() {
        let result = ConnectionURLParser.parse("MYSQL+SSH://root@host:22/user:pass@localhost/db")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .mysql)
        #expect(parsed.sshHost == "host")
    }

    @Test("SSH URL with percent-encoded password")
    func testSSHURLPercentEncodedPassword() {
        let result = ConnectionURLParser.parse("mysql+ssh://root@host:22/dbuser:p%40ss%23word@localhost/db")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.username == "dbuser")
        #expect(parsed.password == "p@ss#word")
        #expect(parsed.sshUsername == "root")
    }

    @Test("SSH URL with percent-encoded SSH username")
    func testSSHURLPercentEncodedSSHUsername() {
        let result = ConnectionURLParser.parse("mysql+ssh://user%40domain@host:22/dbuser:pass@localhost/db")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.sshUsername == "user@domain")
    }

    @Test("SSH URL with IPv6 host in brackets")
    func testSSHURLIPv6Host() {
        let result = ConnectionURLParser.parse("mysql+ssh://root@[::1]:22/dbuser:pass@[fe80::1]:3306/db")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.sshHost == "::1")
        #expect(parsed.sshPort == 22)
        #expect(parsed.host == "fe80::1")
        #expect(parsed.port == nil)
    }

    // MARK: - Redshift

    @Test("Full Redshift URL")
    func testFullRedshiftURL() {
        let result = ConnectionURLParser.parse("redshift://admin:secret@cluster.us-east-1.redshift.amazonaws.com:5439/mydb")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .redshift)
        #expect(parsed.host == "cluster.us-east-1.redshift.amazonaws.com")
        #expect(parsed.port == nil)
        #expect(parsed.database == "mydb")
        #expect(parsed.username == "admin")
        #expect(parsed.password == "secret")
    }

    @Test("Redshift without port")
    func testRedshiftWithoutPort() {
        let result = ConnectionURLParser.parse("redshift://user:pass@host/db")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .redshift)
        #expect(parsed.port == nil)
        #expect(parsed.host == "host")
        #expect(parsed.database == "db")
    }

    @Test("Redshift with SSL mode")
    func testRedshiftWithSSL() {
        let result = ConnectionURLParser.parse("redshift://user:pass@host:5439/db?sslmode=require")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .redshift)
        #expect(parsed.sslMode == .required)
        #expect(parsed.port == nil)
    }

    @Test("Redshift suggested name includes host and database")
    func testRedshiftSuggestedName() {
        let result = ConnectionURLParser.parse("redshift://user:pass@cluster.example.com/analytics")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.suggestedName == "Redshift cluster.example.com/analytics")
    }

    @Test("Redshift without user")
    func testRedshiftWithoutUser() {
        let result = ConnectionURLParser.parse("redshift://host:5439/db")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.username == "")
        #expect(parsed.password == "")
        #expect(parsed.host == "host")
    }

    @Test("Case-insensitive Redshift scheme")
    func testCaseInsensitiveRedshiftScheme() {
        let result = ConnectionURLParser.parse("REDSHIFT://user:pass@host/db")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .redshift)
    }

    // MARK: - Redis

    @Test("Redis URL parses host and port")
    func testRedisBasicURL() {
        let result = ConnectionURLParser.parse("redis://localhost:6379")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .redis)
        #expect(parsed.host == "localhost")
        #expect(parsed.port == nil)
        #expect(parsed.redisDatabase == nil)
    }

    @Test("Redis URL without port")
    func testRedisURLWithoutPort() {
        let result = ConnectionURLParser.parse("redis://localhost")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .redis)
        #expect(parsed.host == "localhost")
        #expect(parsed.port == nil)
    }

    @Test("Rediss scheme enables SSL")
    func testRedissSchemeEnablesSSL() {
        let result = ConnectionURLParser.parse("rediss://host:6379")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .redis)
        #expect(parsed.sslMode == .required)
    }

    @Test("Redis URL with password only")
    func testRedisURLWithPasswordOnly() {
        let result = ConnectionURLParser.parse("redis://:password@localhost:6379")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .redis)
        #expect(parsed.password == "password")
        #expect(parsed.host == "localhost")
    }

    @Test("Redis URL with user, password, and database index")
    func testRedisURLWithUserPasswordAndDatabase() {
        let result = ConnectionURLParser.parse("redis://user:pass@localhost:6379/2")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .redis)
        #expect(parsed.username == "user")
        #expect(parsed.password == "pass")
        #expect(parsed.host == "localhost")
        #expect(parsed.port == nil)
        #expect(parsed.redisDatabase == 2)
        #expect(parsed.database == "")
    }

    @Test("Redis URL with database index zero")
    func testRedisURLWithDatabaseIndexZero() {
        let result = ConnectionURLParser.parse("redis://localhost:6379/0")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .redis)
        #expect(parsed.redisDatabase == 0)
        #expect(parsed.database == "")
    }

    @Test("Redis URL with a negative database index is refused")
    func redisURLWithNegativeIndexIsRefused() {
        let result = ConnectionURLParser.parse("redis://localhost:6379/-1")
        guard case .failure(let error) = result else {
            Issue.record("Expected failure"); return
        }
        #expect(error == .invalidRedisDatabaseIndex("-1"))
        #expect(
            error.localizedDescription
                == String(format: String(localized: "%@ is not a Redis database index."), "-1")
        )
    }

    @Test(
        "Redis URL whose path is not a database index is refused",
        arguments: ["1.5", "abc", "2147483647", "3/"]
    )
    func redisURLWithInvalidIndexIsRefused(path: String) {
        guard case .failure(let error) = ConnectionURLParser.parse("redis://localhost/\(path)") else {
            Issue.record("Expected failure"); return
        }
        #expect(error == .invalidRedisDatabaseIndex(path))
    }

    @Test("Redis URL accepts the highest selectable database index")
    func redisURLAcceptsHighestIndex() {
        let result = ConnectionURLParser.parse("redis://localhost/2147483646")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.redisDatabase == 2_147_483_646)
    }

    @Test("Redis URL reads a db-prefixed path as the database index")
    func redisURLReadsDbPrefixedPath() {
        let result = ConnectionURLParser.parse("redis://localhost/db4")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.redisDatabase == 4)
        #expect(parsed.database == "")
    }

    @Test("Redis URL with an empty path names no database index")
    func redisURLWithEmptyPath() {
        let result = ConnectionURLParser.parse("redis://localhost/")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.redisDatabase == nil)
        #expect(parsed.database == "")
    }

    @Test("Redis over SSH reads the database index from the path")
    func redisOverSSHReadsDatabaseIndex() {
        let result = ConnectionURLParser.parse("redis+ssh://user@bastion:22/localhost:6379/3")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.redisDatabase == 3)
        #expect(parsed.database == "")
        #expect(parsed.sshHost == "bastion")
    }

    @Test("Redis over SSH refuses a negative database index")
    func redisOverSSHRefusesNegativeIndex() {
        let result = ConnectionURLParser.parse("redis+ssh://user@bastion:22/localhost:6379/-1")
        guard case .failure(let error) = result else {
            Issue.record("Expected failure"); return
        }
        #expect(error == .invalidRedisDatabaseIndex("-1"))
    }

    // MARK: - TablePlus Query Parameters

    @Test("Parse statusColor parameter")
    func testStatusColorParameter() {
        let result = ConnectionURLParser.parse("postgresql://user@host/db?statusColor=FF0000")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.statusColor == "FF0000")
    }

    @Test("Parse env parameter")
    func testEnvParameter() {
        let result = ConnectionURLParser.parse("postgresql://user@host/db?env=production")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.envTag == "production")
    }

    @Test("Parse the Enviroment parameter that TablePlus and DDEV emit")
    func testEnviromentParameterAlias() {
        let result = ConnectionURLParser.parse("mysql://db:db@127.0.0.1:32770/db?Enviroment=local&Name=ddev-shop")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.envTag == "local")
        #expect(parsed.connectionName == "ddev-shop")
    }

    @Test("Parse the correctly spelled environment parameter")
    func testEnvironmentParameterAlias() {
        let result = ConnectionURLParser.parse("postgresql://user@host/db?environment=staging")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.envTag == "staging")
    }

    @Test("Parse schema parameter")
    func testSchemaParameter() {
        let result = ConnectionURLParser.parse("postgresql://user@host/db?schema=public")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.schema == "public")
    }

    @Test("Parse table parameter")
    func testTableParameter() {
        let result = ConnectionURLParser.parse("postgresql://user@host/db?table=users")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.tableName == "users")
        #expect(parsed.isView == false)
    }

    @Test("Parse view parameter sets isView flag")
    func testViewParameterSetsIsView() {
        let result = ConnectionURLParser.parse("postgresql://user@host/db?view=active_users")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.tableName == "active_users")
        #expect(parsed.isView == true)
    }

    @Test("Parse filter column, operation, and value")
    func testFilterParameters() {
        let result = ConnectionURLParser.parse(
            "postgresql://user@host/db?table=comments&column=content&operation=contains&value=test"
        )
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.tableName == "comments")
        #expect(parsed.filterColumn == "content")
        #expect(parsed.filterOperation == "contains")
        #expect(parsed.filterValue == "test")
    }

    @Test("Parse raw SQL condition parameter")
    func testConditionParameter() {
        let result = ConnectionURLParser.parse("postgresql://user@host/db?condition=age+%3E+18")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.filterCondition == "age > 18")
    }

    @Test("tLSMode integer maps to SSLMode")
    func testTlsModeMapping() {
        let cases: [(String, SSLMode)] = [
            ("0", .disabled), ("1", .preferred), ("2", .required),
            ("3", .verifyCa), ("4", .verifyIdentity)
        ]
        for (value, expected) in cases {
            let result = ConnectionURLParser.parse("postgresql://user@host/db?tLSMode=\(value)")
            guard case .success(let parsed) = result else {
                Issue.record("Expected success for tLSMode=\(value)"); continue
            }
            #expect(parsed.sslMode == expected)
        }
    }

    @Test("sslmode parameter takes priority over tLSMode")
    func testSslModePriorityOverTlsMode() {
        let result = ConnectionURLParser.parse("postgresql://user@host/db?sslmode=require&tLSMode=0")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.sslMode == .required)
    }

    @Test("Full TablePlus canonical URL")
    func testFullTablePlusCanonicalURL() {
        let result = ConnectionURLParser.parse(
            "postgresql://postgres@127.0.0.1/tools?schema=public&table=comments&column=content&operation=contains&value=test"
        )
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .postgresql)
        #expect(parsed.host == "127.0.0.1")
        #expect(parsed.database == "tools")
        #expect(parsed.username == "postgres")
        #expect(parsed.schema == "public")
        #expect(parsed.tableName == "comments")
        #expect(parsed.filterColumn == "content")
        #expect(parsed.filterOperation == "contains")
        #expect(parsed.filterValue == "test")
        #expect(parsed.isView == false)
    }

    @Test("A query value is decoded once, and an encoded plus stays a plus, in a standard or an SSH URL", arguments: [
        "postgresql://user@host/db",
        "postgresql+ssh://me@bastion/user@10.0.0.5/db"
    ])
    func queryValuesDecodeOnce(base: String) throws {
        let url = base + "?name=C%2B%2B+DB&value=a%2Bb&condition=n+%2B+1+%3D+2&schema=s%2525"
        guard case .success(let parsed) = ConnectionURLParser.parse(url) else {
            Issue.record("\(url) did not parse")
            return
        }
        #expect(parsed.connectionName == "C++ DB")
        #expect(parsed.filterValue == "a+b")
        #expect(parsed.filterCondition == "n + 1 = 2")
        #expect(parsed.schema == "s%25")
    }

    @Test("Connection name from name parameter in standard URL")
    func testConnectionNameFromStandardURL() {
        let result = ConnectionURLParser.parse("mysql://root@localhost/db?name=My+Database")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.connectionName == "My Database")
    }

    @Test("Default isView is false when no view/table param")
    func testDefaultIsViewFalse() {
        let result = ConnectionURLParser.parse("postgresql://user@host/db")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.isView == false)
        #expect(parsed.tableName == nil)
    }

    @Test("SSH URL parses TablePlus parameters")
    func testSSHURLTablePlusParameters() {
        let result = ConnectionURLParser.parse(
            "postgresql+ssh://sshuser@sshhost:22/dbuser@dbhost/mydb?table=users&schema=public&env=staging"
        )
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.tableName == "users")
        #expect(parsed.schema == "public")
        #expect(parsed.envTag == "staging")
        #expect(parsed.sshHost == "sshhost")
    }

    // MARK: - Color Hex Helper

    @Test("connectionColor(fromHex:) maps red hex")
    func testColorFromHexRed() {
        let color = ConnectionURLParser.connectionColor(fromHex: "FF0000")
        #expect(color == .red)
    }

    @Test("connectionColor(fromHex:) maps green hex")
    func testColorFromHexGreen() {
        let color = ConnectionURLParser.connectionColor(fromHex: "007F3D")
        #expect(color == .green)
    }

    @Test("connectionColor(fromHex:) maps blue hex")
    func testColorFromHexBlue() {
        let color = ConnectionURLParser.connectionColor(fromHex: "0000FF")
        #expect(color == .blue)
    }

    @Test("connectionColor(fromHex:) handles hash prefix")
    func testColorFromHexWithHash() {
        let color = ConnectionURLParser.connectionColor(fromHex: "#FF3B30")
        #expect(color == .red)
    }

    @Test("connectionColor(fromHex:) returns none for invalid hex")
    func testColorFromHexInvalid() {
        let color = ConnectionURLParser.connectionColor(fromHex: "invalid")
        #expect(color == .none)
    }

    @Test("SSH URL with useSSHAgent=true")
    func testSSHURLWithUseSSHAgent() {
        let result = ConnectionURLParser.parse(
            "mysql+ssh://admin@jump.example.com/root:pass@127.0.0.1/mydb?useSSHAgent=true"
        )
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.useSSHAgent == true)
        #expect(parsed.agentSocket == nil)
        #expect(parsed.sshHost == "jump.example.com")
        #expect(parsed.sshUsername == "admin")
    }

    @Test("SSH URL with useSSHAgent and custom agentSocket")
    func testSSHURLWithAgentSocket() {
        let result = ConnectionURLParser.parse(
            "postgresql+ssh://deploy@bastion:2222/admin:secret@db.internal/prod?useSSHAgent=true&agentSocket=~/Library/Group%20Containers/2BUA8C4S2C.com.1password/t/agent.sock"
        )
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.useSSHAgent == true)
        #expect(parsed.agentSocket == SSHAgentSocketOption.onePasswordSocketPath)
        #expect(parsed.sshHost == "bastion")
        #expect(parsed.sshPort == 2_222)
    }

    // MARK: - DuckDB

    @Test("DuckDB absolute file path")
    func testDuckDBAbsolutePath() {
        let result = ConnectionURLParser.parse("duckdb:///Users/me/analytics.duckdb")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .duckdb)
        #expect(parsed.database == "/Users/me/analytics.duckdb")
        #expect(parsed.host == "")
    }

    @Test("DuckDB relative file path")
    func testDuckDBRelativePath() {
        let result = ConnectionURLParser.parse("duckdb://data.duckdb")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .duckdb)
        #expect(parsed.database == "data.duckdb")
    }

    @Test("Quack scheme parses as a remote DuckDB connection")
    func testQuackRemoteURL() {
        let result = ConnectionURLParser.parse("quack://myhost:9495/remotedb")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .duckdb)
        #expect(parsed.host == "myhost")
        #expect(parsed.port == 9_495)
        #expect(parsed.database == "remotedb")
    }

    @Test("Quack default port is normalized away")
    func testQuackDefaultPort() {
        let result = ConnectionURLParser.parse("quack://myhost:9494/remotedb")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.host == "myhost")
        #expect(parsed.port == nil)
    }

    @Test("A quack sslmode sets the DuckDB SSL Mode field, never the built-in SSL Mode its driver ignores", arguments: [
        ("quack://myhost/remotedb?sslmode=disable", "disabled"),
        ("quack://myhost/remotedb?sslmode=require", "required"),
        ("quack://myhost/remotedb?sslmode=prefer", "required"),
        ("quack://myhost/remotedb?sslmode=verify-ca", "verifyIdentity"),
        ("quack://myhost/remotedb?sslmode=verify-full", "verifyIdentity"),
        ("quack://myhost/remotedb?ssl=false", "disabled"),
        // Asking for TLS with no mode is a checked connection, never Required's unchecked one.
        ("quack://myhost/remotedb?ssl=true", "verifyIdentity"),
        ("quack://myhost/remotedb?tls=require", "verifyIdentity"),
        ("quack://myhost/remotedb?ssl_fingerprint=AA:BB", "verifyFingerprint"),
        ("quack://myhost/remotedb", "automatic")
    ])
    func testQuackSSLModeMapsToTheDriverField(url: String, field: String) {
        guard case .success(let parsed) = ConnectionURLParser.parse(url) else {
            Issue.record("\(url) did not parse"); return
        }
        #expect(parsed.additionalFields["duckdbSSLMode"] == field)
        #expect(parsed.sslMode == nil)
        #expect(!parsed.disablesTLS)
    }

    @Test("A quack+ssh URL names the DuckDB server behind the SSH server")
    func testQuackSSHURL() {
        let result = ConnectionURLParser.parse("quack+ssh://deploy@bastion.example.com/quack.internal:9500/remotedb?sslmode=verify-full")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .duckdb)
        #expect(parsed.host == "quack.internal")
        #expect(parsed.port == 9_500)
        #expect(parsed.sshHost == "bastion.example.com")
        #expect(parsed.additionalFields["duckdbSSLMode"] == "verifyIdentity")
    }

    @Test("A duckdb file URL carries no SSL Mode")
    func testDuckDBFileURLHasNoSSLMode() {
        guard case .success(let parsed) = ConnectionURLParser.parse("duckdb:///Users/me/analytics.duckdb") else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.additionalFields["duckdbSSLMode"] == nil)
    }

    // MARK: - etcds TLS

    @Test("etcds scheme turns on the etcd TLS Mode, not the generic SSL Mode the driver ignores")
    func testEtcdsSchemeEnablesTLSMode() {
        let result = ConnectionURLParser.parse("etcds://host:2379")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.additionalFields["etcdTlsMode"] == "Required")
        #expect(parsed.sslMode == nil)
    }

    @Test("etcd scheme leaves the etcd TLS Mode disabled")
    func testEtcdSchemeNoTLS() {
        let result = ConnectionURLParser.parse("etcd://host:2379")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.additionalFields["etcdTlsMode"] == "Disabled")
        #expect(parsed.sslMode == nil)
    }

    // MARK: - Oracle service name

    @Test("Oracle URL extracts service name")
    func testOracleServiceName() {
        let result = ConnectionURLParser.parse("oracle://user:pass@host:1521/ORCL")
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.type == .oracle)
        #expect(parsed.oracleServiceName == "ORCL")
        #expect(parsed.database == "")
    }

    @Test("SSH URL with both usePrivateKey and useSSHAgent prefers last")
    func testSSHURLWithBothPrivateKeyAndAgent() {
        let result = ConnectionURLParser.parse(
            "mysql+ssh://admin@jump.example.com/root:pass@127.0.0.1/mydb?usePrivateKey=true&useSSHAgent=true"
        )
        guard case .success(let parsed) = result else {
            Issue.record("Expected success"); return
        }
        #expect(parsed.usePrivateKey == true)
        #expect(parsed.useSSHAgent == true)
    }

    // MARK: - libSQL and Cloudflare D1

    // Decoded, each of these names one server to the person reading it and another one inside an address.
    @Test("A libSQL URL is refused when its host would open another server", arguments: [
        "libsql://:tok@one.example%2F.shop.example.com",
        "libsql://:tok@shop.example.com%40one.example",
        "libsql://:tok@one.example%23.shop.example.com",
        "libsql://:tok@one.example%3F.shop.example.com"
    ])
    func libSQLRefusesAHostThatSplits(url: String) {
        guard case .failure(let error) = ConnectionURLParser.parse(url) else {
            Issue.record("Expected a refusal"); return
        }
        #expect(error == .invalidURL)
    }

    @Test("libSQL and Cloudflare D1 dial no SSH tunnel, so an SSH URL for them is refused", arguments: ["libsql", "turso", "d1"])
    func ownServerFieldRefusesSSH(scheme: String) {
        guard case .failure(let error) = ConnectionURLParser.parse("\(scheme)+ssh://ops@bastion.example.com/:tok@shop.example.com") else {
            Issue.record("Expected a refusal"); return
        }
        #expect(error == .unsupportedScheme("\(scheme)+ssh"))
    }
}
