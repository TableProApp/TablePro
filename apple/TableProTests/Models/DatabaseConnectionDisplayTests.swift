//
//  DatabaseConnectionDisplayTests.swift
//  TableProTests
//

import Foundation
import TableProPluginKit
import TableProSSHConfig
import Testing

@testable import TablePro

struct DatabaseConnectionDisplayTests {
    @Test("Relational connection shows database after host")
    func relationalShowsDatabase() {
        let connection = DatabaseConnection(
            name: "Project", host: "localhost", port: 3_306,
            database: "myapp_production", type: .mysql
        )

        #expect(connection.connectionSubtitle == "localhost/myapp_production")
    }

    @Test("Non-default port is shown before the database")
    func nonDefaultPortShown() {
        let connection = DatabaseConnection(
            name: "Project", host: "localhost", port: 3_307,
            database: "myapp_production", type: .mysql
        )

        #expect(connection.connectionSubtitle == "localhost:3307/myapp_production")
    }

    @Test("Empty database leaves no trailing separator")
    func emptyDatabaseHasNoSeparator() {
        let connection = DatabaseConnection(
            name: "Project", host: "localhost", port: 3_306,
            database: "", type: .mysql
        )

        #expect(connection.connectionSubtitle == "localhost")
    }

    @Test("PostgreSQL shows database on its default port")
    func postgresShowsDatabase() {
        let connection = DatabaseConnection(
            name: "Analytics", host: "db.example.com", port: 5_432,
            database: "analytics", type: .postgresql
        )

        #expect(connection.connectionSubtitle == "db.example.com/analytics")
    }

    @Test("Two same-named, same-host connections differ by database")
    func sameNameSameHostDifferByDatabase() {
        let staging = DatabaseConnection(
            name: "Acme", host: "10.0.0.5", port: 5_432, database: "acme_staging", type: .postgresql
        )
        let production = DatabaseConnection(
            name: "Acme", host: "10.0.0.5", port: 5_432, database: "acme_production", type: .postgresql
        )

        #expect(staging.connectionSubtitle != production.connectionSubtitle)
    }

    @Test("File-based connection shows the path without duplicating it")
    func fileBasedShowsPathOnce() {
        let connection = DatabaseConnection(
            name: "Local", host: "", port: 0,
            database: "/var/db/app.sqlite", type: .sqlite
        )

        #expect(connection.connectionSubtitle == "/var/db/app.sqlite")
    }

    @Test("File-based connection abbreviates a home-relative path with a tilde")
    func fileBasedAbbreviatesHomePath() {
        let path = (NSHomeDirectory() as NSString).appendingPathComponent("databases/app.sqlite")
        let connection = DatabaseConnection(
            name: "Local", host: "", port: 0, database: path, type: .sqlite
        )

        #expect(connection.connectionSubtitle == "~/databases/app.sqlite")
    }

    @Test("A file connection the editor saved with Host localhost shows its file")
    func fileBasedIgnoresSavedHost() {
        let path = (NSHomeDirectory() as NSString).appendingPathComponent("databases/app.sqlite")
        let connection = DatabaseConnection(
            name: "Local", host: "localhost", port: 0, database: path, type: .sqlite
        )

        #expect(connection.connectionSubtitle == "~/databases/app.sqlite")
    }

    @Test("A DuckDB Local File row shows its file, not the Host and database it stores")
    func duckdbLocalShowsItsFile() {
        let connection = DatabaseConnection(
            name: "Warehouse", host: "localhost", port: 9_494, database: "analytics", type: .duckdb,
            additionalFields: ["duckdbMode": "local", "duckdbFilePath": "/var/db/warehouse.duckdb"]
        )

        #expect(connection.connectionSubtitle == "/var/db/warehouse.duckdb")
    }

    @Test("Unix socket host is abbreviated and keeps the database segment")
    func unixSocketHostAbbreviatesAndKeepsDatabase() {
        let socket = (NSHomeDirectory() as NSString).appendingPathComponent("run/mysql.sock")
        let connection = DatabaseConnection(
            name: "Project", host: socket, port: 3_306,
            database: "appdb", type: .mysql
        )

        #expect(connection.connectionSubtitle == "appdb on ~/run/mysql.sock")
    }

    @Test("A socket connection shows its socket in place of the host")
    func localSocketReplacesHost() {
        let socket = (NSHomeDirectory() as NSString)
            .appendingPathComponent("Library/Application Support/Local/run/abc/mysql/mysqld.sock")
        var connection = DatabaseConnection(
            name: "Site", host: "localhost", port: 3_306, database: "local", type: .mysql
        )
        connection.localSocketPath = socket

        #expect(connection.connectionSubtitle == "local on ~/Library/Application Support/Local/run/abc/mysql/mysqld.sock")

        connection.database = ""
        connection.host = ""
        #expect(connection.connectionSubtitle == "~/Library/Application Support/Local/run/abc/mysql/mysqld.sock")
    }

    @Test("A socket left under an SSH tunnel shows the host the tunnel reaches")
    func tunnelHidesLocalSocket() {
        var sshConfig = SSHConfiguration()
        sshConfig.enabled = true
        sshConfig.host = "bastion.example.com"
        var connection = DatabaseConnection(
            name: "Project", host: "localhost", port: 3_306,
            database: "myapp", type: .mysql, sshConfig: sshConfig
        )
        connection.additionalFields[MySQLLocalSocket.fieldKey] = "/tmp/mysql.sock"

        #expect(connection.connectionSubtitle == "localhost/myapp via bastion.example.com")
    }

    @Test("File-based connection with no path falls back to the type name")
    func fileBasedEmptyFallsBackToType() {
        let connection = DatabaseConnection(
            name: "In-memory", host: "", port: 0, database: "", type: .duckdb
        )

        #expect(connection.connectionSubtitle == "DuckDB")
    }

    @Test("Redis shows the database index when set")
    func redisShowsIndex() {
        let connection = DatabaseConnection(
            name: "Cache", host: "localhost", port: 6_379,
            database: "", type: .redis, redisDatabase: 3
        )

        #expect(connection.connectionSubtitle == "localhost/3")
    }

    @Test("Redis without an index shows only the host")
    func redisWithoutIndexShowsHost() {
        let connection = DatabaseConnection(
            name: "Cache", host: "localhost", port: 6_379,
            database: "", type: .redis, redisDatabase: nil
        )

        #expect(connection.connectionSubtitle == "localhost")
    }

    @Test("Oracle shows the service name after the host")
    func oracleShowsServiceName() {
        let connection = DatabaseConnection(
            name: "ERP", host: "ora.example.com", port: 1_521,
            database: "ORCLPDB1", type: .oracle
        )

        #expect(connection.connectionSubtitle == "ora.example.com/ORCLPDB1")
    }

    @Test("MongoDB replica set shows host count and database")
    func mongoReplicaSetShowsCountAndDatabase() {
        let connection = DatabaseConnection(
            name: "Docs", host: "node1.example.com", port: 27_017,
            database: "appdb", type: .mongodb,
            additionalFields: ["mongoHosts": "node1.example.com,node2.example.com,node3.example.com"]
        )

        #expect(connection.connectionSubtitle == "node1.example.com (+2 more)/appdb")
    }

    /// A Sentinel or Cluster connection leaves Host blank, so before the host list was described
    /// the connection list showed nothing but the word "Redis".
    @Test("Redis Sentinel shows its Sentinel nodes")
    func redisSentinelShowsItsNodes() {
        let connection = DatabaseConnection(
            name: "Cache", host: "", port: 6_379,
            database: "", type: .redis,
            additionalFields: [
                "redisMode": "sentinel",
                "redisSentinelHosts": "10.0.0.1:26379,10.0.0.2:26379,10.0.0.3:26379",
            ]
        )

        #expect(connection.connectionSubtitle.hasPrefix("10.0.0.1:26379 (+2 more)"))
    }

    @Test("Redis Cluster shows its seed nodes, not the Sentinel list it no longer uses")
    func redisClusterShowsSeedNodes() {
        let connection = DatabaseConnection(
            name: "Shards", host: "", port: 6_379,
            database: "", type: .redis,
            additionalFields: [
                "redisMode": "cluster",
                "redisSentinelHosts": "10.0.0.1:26379",
                "redisClusterHosts": "10.9.9.1:6379,10.9.9.2:6379",
            ]
        )

        #expect(connection.connectionSubtitle.hasPrefix("10.9.9.1:6379 (+1 more)"))
    }

    @Test("A single-entry host list drops the count")
    func singleHostListEntryHasNoCount() {
        let connection = DatabaseConnection(
            name: "Cache", host: "", port: 6_379,
            database: "", type: .redis,
            additionalFields: [
                "redisMode": "sentinel",
                "redisSentinelHosts": "10.0.0.1:26379",
            ]
        )

        #expect(connection.connectionSubtitle.hasPrefix("10.0.0.1:26379"))
        #expect(!connection.connectionSubtitle.contains("more"))
    }

    @Test("Standalone Redis still shows its own host")
    func standaloneRedisShowsHost() {
        let connection = DatabaseConnection(
            name: "Cache", host: "localhost", port: 6_379,
            database: "", type: .redis,
            additionalFields: ["redisMode": "standalone", "redisSentinelHosts": "10.0.0.1:26379"]
        )

        #expect(connection.connectionSubtitle.hasPrefix("localhost"))
    }

    @Test("SSH via segment comes last")
    func sshViaComesLast() {
        var sshConfig = SSHConfiguration()
        sshConfig.enabled = true
        sshConfig.host = "bastion.example.com"
        let connection = DatabaseConnection(
            name: "Project", host: "localhost", port: 3_306,
            database: "myapp", type: .mysql, sshConfig: sshConfig
        )

        #expect(connection.connectionSubtitle == "localhost/myapp via bastion.example.com")
    }

    @Test("A DuckDB Remote row shows the server its fields name, through its tunnel")
    func duckdbRemoteShowsItsServer() {
        var sshConfig = SSHConfiguration()
        sshConfig.enabled = true
        sshConfig.host = "bastion.example.com"
        let connection = DatabaseConnection(
            name: "Quack", host: "localhost", port: 9_494, database: "remotedb", type: .duckdb, sshConfig: sshConfig,
            additionalFields: ["duckdbMode": "remote", "duckdbHost": "quack.internal", "duckdbPort": "9500"]
        )

        #expect(connection.connectionSubtitle == "quack.internal:9500 via bastion.example.com")
    }

    @Test("A DuckDB Local File row never names the SSH server it still stores")
    func duckdbLocalHidesStoredTunnel() {
        var sshConfig = SSHConfiguration()
        sshConfig.enabled = true
        sshConfig.host = "bastion.example.com"
        let connection = DatabaseConnection(
            name: "File", host: "localhost", port: 9_494, type: .duckdb, sshConfig: sshConfig,
            additionalFields: ["duckdbMode": "local", "duckdbFilePath": "/tmp/a.duckdb", "duckdbHost": "quack.internal"]
        )

        #expect(!connection.connectionSubtitle.contains("bastion"))
        #expect(!connection.connectionSubtitle.contains("quack.internal"))
    }

    @Test("Unknown future type is treated like a database role")
    func unknownTypeUsesDatabaseRole() {
        let connection = DatabaseConnection(
            name: "Future", host: "future.example.com", port: 0,
            database: "mydb", type: DatabaseType(rawValue: "FutureDB")
        )

        #expect(connection.connectionSubtitle == "future.example.com/mydb")
    }
}
