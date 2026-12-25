import Foundation
@testable import TableProMobile
import TableProPluginKit
import Testing

struct MongoScriptWriteCommandTests {
    private static let options = #"{"sort":{"priority":{"$numberInt":"-1"},"createdAt":{"$numberInt":"1"},"zone":{"$numberInt":"1"}}}"#
    private static let sort = #""sort": {"priority":{"$numberInt":"-1"},"createdAt":{"$numberInt":"1"},"zone":{"$numberInt":"1"}}"#

    private func update(multi: Bool) -> String {
        MongoScriptCommandBuilder.update(
            collection: "jobs", filter: "{}", update: #"{"$set":{"a":1}}"#, multi: multi,
            options: Self.options, writeConcern: nil
        )
    }

    @Test("A sort reaches the server with its keys in the order they were written")
    func sortKeepsItsOrder() throws {
        let removed = MongoScriptCommandBuilder.findAndModify(
            collection: "jobs", filter: "{}", update: nil, remove: true, options: Self.options, writeConcern: nil
        )
        #expect(removed.contains(Self.sort))
        #expect(update(multi: false).contains(Self.sort))

        let bulk = #"[{"updateOne":{"filter":{},"update":{"$set":{"a":1}},"# + Self.options.dropFirst() + "}]"
        let statements = try MongoScriptCommandBuilder.bulkStatements(operations: bulk, collection: "jobs", writeConcern: nil)
        #expect(statements.map(\.document).first?.contains(Self.sort) == true)
    }

    @Test("An update of many documents carries no sort, which the server refuses beside multi")
    func manyTakesNoSort() {
        #expect(!update(multi: true).contains("sort"))
    }

    @Test("Options keep their meaning as text")
    func optionsKeepTheirMeaning() {
        let command = MongoScriptCommandBuilder.findAndModify(
            collection: "jobs", filter: "{}", update: #"{"$set":{"a":1}}"#, remove: false,
            options: #"{"upsert":true,"returnDocument":"after","hint":"a_1","collation":null,"projection":{"b":1,"a":1}}"#,
            writeConcern: nil
        )
        #expect(command.contains(#""upsert": true"#))
        #expect(command.contains(#""new": true"#))
        #expect(command.contains(#""hint": "a_1""#))
        #expect(command.contains(#""fields": {"b":1,"a":1}"#))
        #expect(!command.contains("collation"))
    }

    @Test("An update without operators is refused, not sent as a new document", arguments: [
        ("db.users.updateOne({_id: 1}, {name: 'Ann'})", "updateOne"),
        ("db.users.updateOne({_id: 1}, {})", "updateOne"),
        ("db.users.updateMany({}, {name: 'Ann'})", "updateMany"),
        ("db.users.findOneAndUpdate({_id: 1}, {name: 'Ann'})", "findOneAndUpdate")
    ])
    func updateNeedsOperators(statement: String, method: String) async {
        #expect(await failure(of: statement) == MongoScriptText.updateNeedsOperators(method))
    }

    @Test("An update without operators is refused inside bulkWrite too")
    func bulkUpdateNeedsOperators() {
        #expect(throws: MongoScriptError(MongoScriptText.updateNeedsOperators("updateOne"))) {
            try MongoScriptCommandBuilder.bulkStatements(
                operations: #"[{"updateOne":{"filter":{"_id":1},"update":{"name":"Ann"}}}]"#,
                collection: "users",
                writeConcern: nil
            )
        }
    }

    @Test("A replacement with operators is refused", arguments: [
        ("db.users.replaceOne({_id: 1}, {$set: {name: 'Ann'}})", "replaceOne"),
        ("db.users.findOneAndReplace({_id: 1}, {$set: {name: 'Ann'}})", "findOneAndReplace")
    ])
    func replacementTakesNoOperators(statement: String, method: String) async {
        #expect(await failure(of: statement) == MongoScriptText.replacementTakesNoOperators(method))
    }

    @Test("Every valid shape still reaches the server", arguments: [
        "db.users.updateOne({_id: 1}, {$set: {name: 'Ann'}})",
        "db.users.updateOne({_id: 1}, [{$set: {name: 'Ann'}}])",
        "db.users.update({_id: 1}, {name: 'Ann'})",
        "db.users.replaceOne({_id: 1}, {name: 'Ann'})",
        "db.users.replaceOne({_id: 1}, {})",
        "db.users.save({_id: 1, name: 'Ann'})",
        "db.users.findOneAndUpdate({_id: 1}, {$inc: {n: 1}})",
        "db.users.findOneAndReplace({_id: 1}, {name: 'Ann'})",
        "db.users.findOneAndDelete({_id: 1})"
    ])
    func validShapesPass(statement: String) async {
        #expect(await failure(of: statement) == MongoDBError.notConnected.message)
    }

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
}
