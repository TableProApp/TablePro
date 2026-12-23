import Foundation
@testable import TableProMobile
import TableProPluginKit
import Testing

struct MongoScriptDropIndexTests {
    // Throws the index the shell would send, so the test reads it without a server.
    private static let captureIndex = "DBCollection.prototype.__reply = function (op, payload) { throw new Error(op + ' ' + payload.index) }; "

    private func failure(of statement: String) async -> String? {
        let runtime = MongoScriptRuntime(connection: MongoDBConnection(
            host: "127.0.0.1", port: 27_017, user: "", password: nil, database: "app", configuredDatabase: "app",
            tunneledServerName: nil
        ))
        do {
            _ = try await runtime.evaluate(
                statement: statement, database: "app", valueCeiling: 100, access: .readWrite, admit: {}
            )
            return nil
        } catch let failure as MongoScriptStatementFailure {
            return (failure.underlying as? MongoDBError)?.message ?? failure.localizedDescription
        } catch {
            return error.localizedDescription
        }
    }

    @Test("Dropping indexes sends the ones the call names", arguments: [
        ("dropIndexes('email_1')", #"dropIndex "email_1""#),
        ("dropIndexes(['email_1', 'age_1'])", #"dropIndex ["email_1","age_1"]"#),
        ("dropIndexes({email: 1})", #"dropIndex {"email":{"$numberInt":"1"}}"#),
        ("dropIndexes([])", "dropIndex []"),
        ("dropIndexes()", #"dropIndex "*""#),
        ("dropIndex('email_1')", #"dropIndex "email_1""#),
        ("dropIndex({email: 1})", #"dropIndex {"email":{"$numberInt":"1"}}"#)
    ])
    func sendsTheNamedIndexes(call: String, sent: String) async throws {
        let message = try #require(await failure(of: Self.captureIndex + "db.users.\(call)"))
        #expect(message.contains(sent))
    }

    @Test("An undefined name is refused, not read as every index", arguments: ["dropIndex", "dropIndexes"])
    func undefinedNameIsRefused(method: String) async throws {
        let message = try #require(await failure(of: "var index = {}; db.users.\(method)(index.nmae)"))
        #expect(message.contains("Missing required argument at position 0 (Collection.\(method))"))
    }

    @Test("dropIndex takes one index", arguments: ["'*'", "['email_1', 'age_1']"])
    func dropIndexTakesOne(argument: String) async throws {
        let message = try #require(await failure(of: "db.users.dropIndex(\(argument))"))
        #expect(message.contains("dropIndexes()"))
    }

    @Test("The host drops nothing when no index reaches it")
    func hostNeedsAnIndex() async {
        #expect(await failure(of: "db.users.__reply('dropIndex', {})") == MongoScriptText.missingArgument("index"))
    }
}
