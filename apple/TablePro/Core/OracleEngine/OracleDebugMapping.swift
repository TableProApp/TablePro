import Foundation
import TableProFFI
import TableProPluginKit

nonisolated enum OracleDebugMapping {
    static func target(_ unit: EngineDebugUnit) -> PluginDebugTarget {
        PluginDebugTarget(
            identity: unit.identity,
            name: unit.name,
            schema: unit.schema,
            kindDisplayName: OracleDebugText.kindName(unit.kind)
        )
    }

    // MARK: - Plan

    static func plan(_ plan: EngineDebugPlan, for target: PluginDebugTarget) -> PluginDebugPlan {
        PluginDebugPlan(
            target: target,
            entryPoints: plan.entryPoints.map(entryPoint),
            mayWrite: plan.mayWrite,
            preparation: plan.preparation.map(preparation),
            options: plan.options.map(option),
            note: plan.commitsWhenFinished
                ? String(localized: "Changes the routine makes are committed when it finishes. Stop rolls them back.")
                : nil
        )
    }

    static func entryPoint(_ entryPoint: EngineDebugEntryPoint) -> PluginDebugEntryPoint {
        PluginDebugEntryPoint(
            identity: entryPoint.identity,
            displayName: entryPoint.signature,
            parameters: entryPoint.parameters.map { parameter in
                PluginDebugParameter(
                    name: parameter.name,
                    typeName: parameter.typeName,
                    mode: mode(parameter.mode),
                    hasDefault: parameter.hasDefault
                )
            }
        )
    }

    private static func mode(_ mode: EngineDebugParameterMode) -> PluginDebugParameterMode {
        switch mode {
        case .input: .input
        case .output: .output
        case .inputOutput: .inputOutput
        case .variadic: .variadic
        }
    }

    static func preparation(_ preparation: EngineDebugPreparation) -> PluginDebugPreparation {
        switch preparation.reason {
        case let .compileForDebug(name, resetsPackageState):
            return PluginDebugPreparation(
                message: String(format: String(localized: "%@ isn't compiled for debugging."), name),
                informativeText: compileForDebugText(resetsPackageState: resetsPackageState),
                actionTitle: String(localized: "Compile for Debug"),
                statements: preparation.statements
            )
        }
    }

    private static func compileForDebugText(resetsPackageState: Bool) -> String {
        let compile = String(localized: """
            TablePro compiles it again with debug information (PLSQL_OPTIMIZE_LEVEL=1) and keeps its other settings. \
            Compiling commits.
            """)
        guard resetsPackageState else { return compile }
        return compile + " " + String(localized: """
            Other sessions using the package lose its state, and their next call to it fails once with ORA-04068.
            """)
    }

    static func option(_ option: EngineDebugOption) -> ConnectionField {
        ConnectionField(
            id: option.id,
            label: optionLabel(option.id),
            placeholder: optionPlaceholder(option),
            defaultValue: option.defaultValue,
            fieldType: option.choices.isEmpty ? .text : .dropdown(options: option.choices.map {
                ConnectionField.DropdownOption(value: $0, label: choiceLabel($0))
            }),
            section: .connection,
            visibleWhen: option.shownWhen.map { FieldVisibilityRule(fieldId: $0.option, values: $0.values) }
        ).withNote(optionNote(option.id))
    }

    private static func optionLabel(_ id: String) -> String {
        switch id {
        case OracleDebugOptionField.debugProtocol: String(localized: "Protocol")
        case OracleDebugOptionField.host: String(localized: "Debugger Host")
        case OracleDebugOptionField.ports: String(localized: "Debugger Ports")
        default: id
        }
    }

    private static func optionPlaceholder(_ option: EngineDebugOption) -> String {
        switch option.id {
        case OracleDebugOptionField.host: String(localized: "Address the database server can reach this Mac at")
        case OracleDebugOptionField.ports: option.defaultValue
        default: ""
        }
    }

    private static func optionNote(_ id: String) -> String? {
        guard id == OracleDebugOptionField.host else { return nil }
        return String(localized: "The server's debug connection isn't encrypted, even when the database connection is.")
    }

    private static func choiceLabel(_ value: String) -> String {
        switch value {
        case "automatic": String(localized: "Automatic")
        case "jdwp": "DBMS_DEBUG_JDWP"
        case "dbmsDebug": "DBMS_DEBUG"
        default: value
        }
    }

    // MARK: - Request

    static func request(_ request: PluginDebugRequest, schema: String?, startup: [String]) -> EngineDebugRequest {
        EngineDebugRequest(
            entryPoint: request.entryPoint.identity,
            arguments: request.arguments.map { EngineDebugArgument(parameter: $0.parameterName, value: value($0.value)) },
            breakpoints: request.breakpoints.compactMap(breakpoint),
            optionValues: request.optionValues,
            schema: schema,
            startup: startup
        )
    }

    private static func value(_ value: PluginDebugArgumentValue) -> EngineDebugArgumentValue {
        switch value {
        case .text(let text): .text(text: text)
        case .null: .null
        case .defaultValue: .default
        @unknown default: .null
        }
    }

    static func breakpoint(_ breakpoint: PluginDebugBreakpoint) -> EngineDebugBreakpoint? {
        UInt32(exactly: breakpoint.line).map {
            EngineDebugBreakpoint(unitIdentity: breakpoint.unitIdentity, line: $0)
        }
    }

    // MARK: - Stops

    static func command(_ command: PluginDebugCommand) -> EngineDebugCommand {
        switch command {
        case .continueExecution: .continue
        case .stepOver: .stepOver
        case .stepInto: .stepInto
        case .stepOut: .stepOut
        @unknown default: .continue
        }
    }

    static func command(_ command: EngineDebugCommand) -> PluginDebugCommand {
        switch command {
        case .continue: .continueExecution
        case .stepOver: .stepOver
        case .stepInto: .stepInto
        case .stepOut: .stepOut
        }
    }

    static func stop(_ stop: EngineDebugStop) -> PluginDebugStop {
        switch stop {
        case .paused(let location):
            return .paused(Self.location(location))
        case .finished(let values):
            guard !values.isEmpty else { return .finished(nil) }
            return .finished(PluginQueryResult(
                columns: values.map(\.name),
                columnTypeNames: values.map(\.typeName),
                rows: [values.map { $0.value.map(PluginCellValue.text) ?? .null }],
                rowsAffected: 0,
                timing: PluginQueryTiming(total: 0)
            ))
        case .failed(let failure):
            let text = OracleDebugText.failure(failure)
            return .failed(message: text.message, detail: text.detail)
        }
    }

    static func stopOutcome(_ outcome: EngineDebugStopOutcome) -> PluginDebugStopOutcome {
        switch outcome {
        case .ended:
            return .ended
        case .unconfirmed(let session):
            let text = OracleDebugText.stillRunning(session)
            return .unconfirmed(message: text.message, detail: text.detail)
        }
    }

    static func location(_ location: EngineDebugLocation) -> PluginDebugLocation {
        PluginDebugLocation(unit: unit(location.unit), line: Int(location.line))
    }

    static func unit(_ unit: EngineDebugUnit) -> PluginDebugUnit {
        let name = [unit.schema, unit.name].compactMap(\.self).joined(separator: ".")
        let displayName = unit.kind == .package || unit.kind == .type
            ? String(format: String(localized: "%@ (specification)"), name)
            : name
        return PluginDebugUnit(identity: unit.identity, displayName: displayName)
    }

    static func frame(_ frame: EngineDebugFrame) -> PluginDebugFrame {
        PluginDebugFrame(level: Int(frame.level), location: frame.location.map(location), arguments: frame.subprogram)
    }

    static func variable(_ variable: EngineDebugVariable) -> PluginDebugVariable {
        let kind: PluginDebugVariableKind = switch variable.kind {
        case .argument: .argument
        case .local: .local
        case .package: .package
        }
        return PluginDebugVariable(
            name: variable.name,
            kind: kind,
            typeName: variable.typeName,
            value: OracleDebugText.text(for: variable.value),
            isConstant: variable.isConstant
        )
    }
}
