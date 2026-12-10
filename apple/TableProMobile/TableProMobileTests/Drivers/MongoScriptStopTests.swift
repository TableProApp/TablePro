import Foundation
@testable import TableProMobile
import Testing

// `beginStatement` clears the latch a Stop sets, so a Stop that lands while a statement waits for the engine has to
// reach it through the statement's ticket, which the engine admits once it takes the statement.
struct MongoScriptStopTests {
    private func runtime() -> MongoScriptRuntime {
        MongoScriptRuntime(connection: MongoDBConnection(
            host: "127.0.0.1", port: 27_017, user: "", password: nil, database: "app", configuredDatabase: "app",
            tunneledServerName: nil
        ))
    }

    private func kind(of name: String, in runtime: MongoScriptRuntime) async throws -> [String]? {
        try await runtime.evaluate(
            statement: "typeof \(name)", database: "app", valueCeiling: 100, access: .readWrite, admit: {}
        ).scalarRows
    }

    private func evaluate(
        _ statement: String,
        in runtime: MongoScriptRuntime,
        tickets: PluginStatementTickets,
        ticket: PluginStatementTickets.Ticket
    ) async throws {
        _ = try await runtime.evaluate(
            statement: statement, database: "app", valueCeiling: 100, access: .readWrite,
            admit: { try tickets.admit(ticket) {} }
        )
    }

    @Test("A statement a Stop covered while it waited for the engine never runs")
    func stoppedStatementNeverRuns() async throws {
        let runtime = runtime()
        let tickets = PluginStatementTickets()
        let ticket = tickets.issue()
        tickets.stop { runtime.cancel() }

        await #expect(throws: CancellationError.self) {
            try await evaluate("var stopped = 1", in: runtime, tickets: tickets, ticket: ticket)
        }
        #expect(try await kind(of: "stopped", in: runtime) == ["undefined"])
    }

    @Test("A statement that takes its ticket after a Stop runs")
    func statementAfterAStopRuns() async throws {
        let runtime = runtime()
        let tickets = PluginStatementTickets()
        tickets.stop { runtime.cancel() }

        try await evaluate("var after = 1", in: runtime, tickets: tickets, ticket: tickets.issue())

        #expect(try await kind(of: "after", in: runtime) == ["number"])
    }
}
