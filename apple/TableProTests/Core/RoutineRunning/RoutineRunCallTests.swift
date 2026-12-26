//
//  RoutineRunCallTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

struct RoutineRunCallTests {
    private func form(
        _ parameters: [PluginRoutineParameter],
        isRepeatable: Bool = false
    ) -> PluginRoutineCallForm {
        PluginRoutineCallForm(parameters: parameters, isRepeatable: isRepeatable) { markers in
            "CALL p(" + markers.map { $0.map { ":" + $0 } ?? "-" }.joined(separator: ", ") + ")"
        }
    }

    private func build(
        _ form: PluginRoutineCallForm,
        type: DatabaseType = .postgresql,
        _ fill: (inout [RoutineArgument]) -> Void = { _ in }
    ) throws -> RoutineRunCall {
        var arguments = RoutineRunCall.arguments(for: form)
        fill(&arguments)
        return try RoutineRunCall.build(form: form, arguments: arguments, databaseType: type)
    }

    @Test("Each value becomes a query parameter typed after the routine's own type")
    func valuesBecomeParameters() throws {
        let call = try build(form([
            PluginRoutineParameter(name: "amount", typeName: "integer"),
            PluginRoutineParameter(name: "rate", typeName: "numeric"),
            PluginRoutineParameter(name: "due", typeName: "date"),
            PluginRoutineParameter(name: "note", typeName: "text"),
            PluginRoutineParameter(name: "tags", typeName: "text[]")
        ])) { arguments in
            arguments[0].text = "7"
            arguments[1].text = "0.2"
            arguments[2].text = "2026-12-26"
            arguments[3].setNull(true)
            arguments[4].text = "{a,b}"
        }
        #expect(call.sql == "CALL p(:amount, :rate, :due, :note, :tags)")
        #expect(call.parameters.map(\.name) == ["amount", "rate", "due", "note", "tags"])
        #expect(call.parameters.map(\.type) == [.integer, .decimal, .date, .string, .string])
        #expect(call.parameters.map(\.value) == ["7", "0.2", "2026-12-26", "", "{a,b}"])
        #expect(call.parameters.map(\.isNull) == [false, false, false, true, false])
    }

    @Test("An output and a parameter left at its default bind nothing")
    func omittedParameters() throws {
        let call = try build(form([
            PluginRoutineParameter(name: "total", typeName: "integer", takesValue: false),
            PluginRoutineParameter(name: "rate", typeName: "numeric", defaultValue: .declared),
            PluginRoutineParameter(name: "note", typeName: "text")
        ])) { $0[2].text = "hello" }
        #expect(call.sql == "CALL p(-, -, :note)")
        #expect(call.parameters.map(\.name) == ["note"])
    }

    @Test("The form starts from what the engine says about each parameter")
    func startingState() {
        let arguments = RoutineRunCall.arguments(for: form([
            PluginRoutineParameter(name: "a", typeName: "int"),
            PluginRoutineParameter(name: "b", typeName: "int", defaultValue: .declared),
            PluginRoutineParameter(name: "c", typeName: "int", defaultValue: .unknown),
            PluginRoutineParameter(name: "d", typeName: "int", startsNull: true),
            PluginRoutineParameter(name: "e", typeName: "int", takesValue: false)
        ]))
        #expect(arguments.map(\.isAwaitingValue) == [true, false, true, false, false])
        #expect(arguments.map(\.mayUseDefault) == [false, true, true, false, false])
    }

    @Test("NULL and Default leave each other out")
    func nullAndDefault() {
        var argument = RoutineArgument(id: 0, name: "a", typeName: "int", takesValue: true, mayUseDefault: true)
        argument.setUsesDefault(true)
        argument.setNull(true)
        #expect(argument.isNull && !argument.usesDefault)
        argument.setUsesDefault(true)
        #expect(!argument.isNull && argument.usesDefault)
    }

    @Test("A marker is a plain name the editor binds, and no two parameters share one", arguments: [
        (["@id", "@Note"], ["id", "Note"]),
        (["$1", "$2"], ["arg1", "arg2"]),
        (["p-a", "naïve", "1st", ""], ["arg1", "arg2", "arg3", "arg4"]),
        (["id", "ID"], ["id", "arg2"]),
        (["$1", "arg1"], ["arg1_", "arg1"])
    ])
    func markerNames(names: [String], expected: [String]) {
        #expect(RoutineRunCall.markerNames(for: names) == expected)
    }

    @Test("Every marker the form writes is one the editor finds")
    func markersAreFound() throws {
        let names = ["@id", "$2", "p-a", "über", "note"]
        let call = try build(form(names.map { PluginRoutineParameter(name: $0, typeName: "text") })) { arguments in
            for index in arguments.indices { arguments[index].text = "v" }
        }
        #expect(SQLParameterExtractor.extractParameters(from: call.sql) == call.parameters.map(\.name))
    }
}

@MainActor
struct RunRoutineModelTests {
    private struct Refusal: LocalizedError {
        var errorDescription: String? { "No such default" }
    }

    @Test("Run waits for every value")
    func runWaitsForValues() async {
        let model = RunRoutineModel(databaseType: .mysql) {
            PluginRoutineCallForm(
                parameters: [PluginRoutineParameter(name: "a", typeName: "int")], isRepeatable: false
            ) { _ in "CALL p(:a)" }
        }
        #expect(!model.canRun)
        await model.load()
        #expect(!model.canRun)
        #expect(model.call() == nil)
        model.update(0) { $0.text = "7" }
        #expect(model.canRun)
        #expect(model.call()?.sql == "CALL p(:a)")
    }

    @Test("A read that fails shows why, and another try can succeed")
    func failedReadIsRetried() async {
        var attempts = 0
        let model = RunRoutineModel(databaseType: .mysql) {
            attempts += 1
            if attempts == 1 { throw PluginRoutineRunError.notFound(routine: "p") }
            return PluginRoutineCallForm(parameters: [], isRepeatable: false) { _ in "CALL p()" }
        }
        await model.load()
        guard case .failed(let message) = model.phase else {
            Issue.record("The failure is not shown")
            return
        }
        #expect(message.contains("p"))
        await model.load()
        #expect(model.canRun)
    }

    @Test("A call the driver can't write keeps the form up with its reason until something changes")
    func buildFailureIsShown() async {
        let model = RunRoutineModel(databaseType: .mysql) {
            PluginRoutineCallForm(
                parameters: [PluginRoutineParameter(name: "a", typeName: "int", defaultValue: .declared)],
                isRepeatable: false
            ) { _ in throw Refusal() }
        }
        await model.load()
        #expect(model.call() == nil)
        #expect(model.callError == "No such default")
        model.update(0) { $0.setNull(true) }
        #expect(model.callError == nil)
    }
}
