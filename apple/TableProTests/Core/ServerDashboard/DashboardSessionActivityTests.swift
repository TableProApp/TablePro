//
//  DashboardSessionActivityTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProUIModels
import Testing

struct DashboardSessionActivityTests {
    @Test("PostgreSQL reads pg_stat_activity.state, an aborted transaction included")
    func postgreSQL() {
        #expect(PostgreSQLDashboardProvider.activity(ofState: "active") == .running)
        #expect(PostgreSQLDashboardProvider.activity(ofState: "idle") == .idle)
        #expect(PostgreSQLDashboardProvider.activity(ofState: "idle in transaction") == .idleInTransaction)
        #expect(PostgreSQLDashboardProvider.activity(ofState: "idle in transaction (aborted)") == .idleInTransaction)
        #expect(PostgreSQLDashboardProvider.activity(ofState: "fastpath function call") == .other)
        #expect(PostgreSQLDashboardProvider.activity(ofState: "") == .other)
    }

    @Test("MySQL waits on any Waiting for state, whatever the command, and Sleep is idle")
    func mySQL() {
        #expect(MySQLDashboardProvider.activity(command: "Query", state: "Sending data") == .running)
        #expect(MySQLDashboardProvider.activity(command: "Query", state: "Waiting for table metadata lock") == .waiting)
        #expect(MySQLDashboardProvider.activity(command: "Query", state: "Locked") == .waiting)
        #expect(MySQLDashboardProvider.activity(command: "Sleep", state: "") == .idle)
        #expect(MySQLDashboardProvider.activity(command: "Binlog Dump", state: "Source has sent all binlog") == .other)
    }

    @Test("SQL Server's suspended request is waiting")
    func sqlServer() {
        #expect(MSSQLDashboardProvider.activity(ofStatus: "running") == .running)
        #expect(MSSQLDashboardProvider.activity(ofStatus: "runnable") == .running)
        #expect(MSSQLDashboardProvider.activity(ofStatus: "sleeping") == .idle)
        #expect(MSSQLDashboardProvider.activity(ofStatus: "suspended") == .waiting)
        #expect(MSSQLDashboardProvider.activity(ofStatus: "background") == .other)
    }

    @Test("Oracle reads V$SESSION.STATUS")
    func oracle() {
        #expect(OracleDashboardProvider.activity(ofStatus: "ACTIVE") == .running)
        #expect(OracleDashboardProvider.activity(ofStatus: "INACTIVE") == .idle)
        #expect(OracleDashboardProvider.activity(ofStatus: "KILLED") == .other)
    }

    @Test("A blocked Redis client is waiting")
    func redis() {
        #expect(RedisDashboardProvider.activity(flags: "b", idleSeconds: 0) == .waiting)
        #expect(RedisDashboardProvider.activity(flags: "N", idleSeconds: 12) == .idle)
        #expect(RedisDashboardProvider.activity(flags: "N", idleSeconds: 0) == .running)
        #expect(RedisDashboardProvider.activity(flags: "P", idleSeconds: 0) == .other)
    }

    @Test("A panel reads as loading until its first read lands, then empty or loaded")
    func boardPanelStates() {
        var board = DashboardBoard()
        #expect(board.state(of: .activeSessions) == .loading)
        board.loadedPanels.insert(.activeSessions)
        #expect(board.state(of: .activeSessions) == .empty)
        board.sessions = [DashboardSession(
            id: "1", user: "app", database: "shop", state: "active", durationSeconds: 1, duration: "1s", query: ""
        )]
        board.panelErrors[.activeSessions] = "timeout"
        #expect(board.state(of: .activeSessions) == .loaded(staleFailure: "timeout"))
        #expect(board.state(of: .slowQueries) == .loading)
    }
}
