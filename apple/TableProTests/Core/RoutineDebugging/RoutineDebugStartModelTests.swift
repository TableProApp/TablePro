//
//  RoutineDebugStartModelTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

@MainActor
struct RoutineDebugStartModelTests {
    private func plan(options: [ConnectionField]) -> PluginDebugPlan {
        PluginDebugPlan(
            target: PluginDebugTarget(identity: "1", name: "f", schema: nil, kindDisplayName: "Function"),
            entryPoints: [PluginDebugEntryPoint(identity: "1", displayName: "f()", parameters: [])],
            mayWrite: false,
            options: options
        )
    }

    private var protocolField: ConnectionField {
        ConnectionField(
            id: "protocol",
            label: "Protocol",
            defaultValue: "jdwp",
            fieldType: .dropdown(options: [
                .init(value: "jdwp", label: "JDWP"),
                .init(value: "dbms", label: "DBMS_DEBUG"),
            ])
        )
    }

    private var hostField: ConnectionField {
        ConnectionField(
            id: "host",
            label: "Debugger Host",
            defaultValue: "10.0.0.5",
            visibleWhen: FieldVisibilityRule(fieldId: "protocol", values: ["jdwp"])
        )
    }

    @Test("A start option shows only while the option it depends on has a matching value")
    func optionFollowsItsVisibilityRule() {
        let model = RoutineDebugStartModel(plan: plan(options: [protocolField, hostField]), rememberedOption: { _ in nil })

        #expect(model.isVisible(hostField))
        model.setOption("dbms", for: "protocol")
        #expect(!model.isVisible(hostField))
    }

    @Test("Debugging again starts from the entry point, arguments and options of the run before")
    func previousChoiceIsRestored() throws {
        let parameters = [
            PluginDebugParameter(name: "id", typeName: "integer", mode: .input, hasDefault: false),
            PluginDebugParameter(name: "total", typeName: "numeric", mode: .output, hasDefault: false),
            PluginDebugParameter(name: "note", typeName: "text", mode: .input, hasDefault: false),
            PluginDebugParameter(name: "rate", typeName: "numeric", mode: .input, hasDefault: true),
        ]
        let entryPoints = [
            PluginDebugEntryPoint(identity: "1", displayName: "f()", parameters: []),
            PluginDebugEntryPoint(identity: "2", displayName: "f(integer)", parameters: parameters),
        ]
        let plan = PluginDebugPlan(
            target: PluginDebugTarget(identity: "1", name: "f", schema: nil, kindDisplayName: "Function"),
            entryPoints: entryPoints,
            mayWrite: false,
            options: [protocolField]
        )
        let first = RoutineDebugStartModel(plan: plan, rememberedOption: { _ in nil })
        first.selectEntryPoint(1)
        first.setText("7", for: 0)
        first.setNull(true, for: 2)
        first.setUsesDefault(false, for: 3)
        first.setText("0.2", for: 3)
        first.setOption("dbms", for: "protocol")
        let choice = try #require(first.choice())

        let again = RoutineDebugStartModel(plan: plan, previous: choice, rememberedOption: { _ in "jdwp" })

        #expect(again.entryPointIndex == 1)
        #expect(again.arguments == first.arguments)
        #expect(again.optionValues == ["protocol": "dbms"])
    }

    @Test("A routine whose parameters changed since starts from its own defaults")
    func changedEntryPointIsNotRestored() {
        let choice = RoutineDebugStartChoice(
            entryPoint: PluginDebugEntryPoint(identity: "9", displayName: "f(text)", parameters: []),
            arguments: [],
            optionValues: [:]
        )

        let model = RoutineDebugStartModel(plan: plan(options: []), previous: choice, rememberedOption: { _ in nil })

        #expect(model.entryPointIndex == 0)
        #expect(model.arguments.isEmpty)
    }

    @Test("A hidden start option is not sent with the request")
    func hiddenOptionIsNotSent() {
        let model = RoutineDebugStartModel(plan: plan(options: [protocolField, hostField]), rememberedOption: { _ in nil })

        model.setOption("dbms", for: "protocol")

        #expect(model.choice()?.optionValues == ["protocol": "dbms"])
    }
}
