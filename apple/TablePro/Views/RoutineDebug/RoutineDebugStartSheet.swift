//
//  RoutineDebugStartSheet.swift
//  TablePro
//

import Combine
import SwiftUI
import TableProPluginKit

private extension RoutineArgument {
    var debugValue: PluginDebugArgumentValue {
        if usesDefault { return .defaultValue }
        if isNull { return .null }
        return .text(text)
    }
}

@MainActor
internal final class RoutineDebugStartModel: ObservableObject {
    let plan: PluginDebugPlan
    @Published private(set) var entryPointIndex = 0
    @Published private(set) var arguments: [RoutineArgument] = []
    @Published private(set) var optionValues: [String: String] = [:]

    // `previous` is the choice a run being debugged again was started with.
    init(plan: PluginDebugPlan, previous: RoutineDebugStartChoice? = nil, rememberedOption: (String) -> String?) {
        self.plan = plan
        for field in plan.options {
            let saved = previous?.optionValues[field.id] ?? (field.isSecure ? nil : rememberedOption(field.id))
            optionValues[field.id] = saved ?? field.defaultValue ?? ""
        }
        arguments = Self.arguments(for: plan.entryPoints.first)
        if let previous {
            restore(previous)
        }
    }

    // Only into the same entry point: a routine changed since then may take other parameters.
    private func restore(_ previous: RoutineDebugStartChoice) {
        guard let index = plan.entryPoints.firstIndex(of: previous.entryPoint) else { return }
        entryPointIndex = index
        var values = previous.arguments.makeIterator()
        arguments = Self.arguments(for: plan.entryPoints[index]).map { input in
            guard input.takesValue, let value = values.next()?.value else { return input }
            var restored = input
            restored.usesDefault = value == .defaultValue
            restored.isNull = value == .null
            if case .text(let text) = value {
                restored.text = text
            }
            return restored
        }
    }

    var entryPoint: PluginDebugEntryPoint? {
        plan.entryPoints.indices.contains(entryPointIndex) ? plan.entryPoints[entryPointIndex] : nil
    }

    func selectEntryPoint(_ index: Int) {
        guard plan.entryPoints.indices.contains(index), index != entryPointIndex else { return }
        entryPointIndex = index
        arguments = Self.arguments(for: plan.entryPoints[index])
    }

    func setText(_ text: String, for id: Int) {
        update(id) { $0.text = text }
    }

    func setNull(_ isNull: Bool, for id: Int) {
        update(id) { $0.setNull(isNull) }
    }

    func setUsesDefault(_ usesDefault: Bool, for id: Int) {
        update(id) { $0.setUsesDefault(usesDefault) }
    }

    func setOption(_ value: String, for fieldId: String) {
        optionValues[fieldId] = value
    }

    func isVisible(_ field: ConnectionField) -> Bool {
        guard let rule = field.visibleWhen else { return true }
        return rule.values.contains(optionValues[rule.fieldId] ?? "")
    }

    func choice() -> RoutineDebugStartChoice? {
        guard let entryPoint else { return nil }
        return RoutineDebugStartChoice(
            entryPoint: entryPoint,
            arguments: arguments.filter(\.takesValue).map {
                PluginDebugArgument(parameterName: $0.name, value: $0.debugValue)
            },
            optionValues: optionValues.filter { id, _ in
                plan.options.contains { $0.id == id && isVisible($0) }
            }
        )
    }

    // One whole-value write, so a NULL tick and the text it clears land together.
    func update(_ id: Int, _ change: (inout RoutineArgument) -> Void) {
        guard let index = arguments.firstIndex(where: { $0.id == id }) else { return }
        var argument = arguments[index]
        change(&argument)
        arguments[index] = argument
    }

    private static func arguments(for entryPoint: PluginDebugEntryPoint?) -> [RoutineArgument] {
        (entryPoint?.parameters ?? []).enumerated().map { index, parameter in
            let takesValue = parameter.mode != .output
            return RoutineArgument(
                id: index,
                name: parameter.name,
                typeName: parameter.typeName,
                takesValue: takesValue,
                mayUseDefault: takesValue && parameter.hasDefault,
                usesDefault: parameter.hasDefault
            )
        }
    }
}

internal struct RoutineDebugStartSheet: View {
    @StateObject private var model: RoutineDebugStartModel
    let onFinish: @MainActor (RoutineDebugStartChoice?) -> Void

    init(model: RoutineDebugStartModel, onFinish: @escaping @MainActor (RoutineDebugStartChoice?) -> Void) {
        _model = StateObject(wrappedValue: model)
        self.onFinish = onFinish
    }

    static func present(
        plan: PluginDebugPlan,
        previous: RoutineDebugStartChoice? = nil,
        rememberedOption: (String) -> String?,
        on coordinator: MainContentCoordinator,
        setup: RoutineDebugSetup
    ) async -> RoutineDebugStartChoice? {
        let model = RoutineDebugStartModel(plan: plan, previous: previous, rememberedOption: rememberedOption)
        return await RoutineDebugSheet.present(on: coordinator, setup: setup) { finish in
            RoutineDebugStartSheet(model: model, onFinish: finish)
        }
    }

    // Secrets stay out of defaults; the plan supplies them again next time.
    static func rememberedValues(of choice: RoutineDebugStartChoice, in plan: PluginDebugPlan) -> [String: String] {
        let secure = Set(plan.options.filter(\.isSecure).map(\.id))
        return choice.optionValues.filter { !secure.contains($0.key) }
    }

    var body: some View {
        DialogScaffold(
            String(format: String(localized: "Debug \u{201C}%@\u{201D}"), RoutineDebugController.shortName(of: model.plan.target.name)),
            lead: model.plan.target.name,
            primary: DialogAction(
                String(localized: "Start Debugging"),
                isEnabled: model.entryPoint != nil,
                identifier: "routine-debug-start"
            ) { onFinish(model.choice()) },
            cancel: DialogAction(String(localized: "Cancel")) { onFinish(nil) }
        ) {
            fields
        }
        .fittedSheet(minWidth: 560, idealWidth: 640, minHeight: 280, idealHeight: 380)
    }

    private var fields: some View {
        VStack(alignment: .leading, spacing: 16) {
            if model.plan.entryPoints.count > 1 {
                Picker(String(localized: "Entry Point"), selection: entryPointBinding) {
                    ForEach(Array(model.plan.entryPoints.enumerated()), id: \.offset) { index, entryPoint in
                        Text(entryPoint.displayName).tag(index)
                    }
                }
            }

            if model.arguments.isEmpty {
                Text(String(localized: "This routine takes no arguments."))
                    .foregroundStyle(.secondary)
            } else {
                RoutineArgumentTable(arguments: model.arguments, update: model.update)
            }

            if !model.plan.options.isEmpty {
                Form {
                    ForEach(model.plan.options.filter { model.isVisible($0) }, id: \.id) { field in
                        optionRow(field)
                        if let note = field.note {
                            Text(note)
                                .font(.footnote)
                                .foregroundStyle(.secondary)
                                .fixedSize(horizontal: false, vertical: true)
                        }
                    }
                }
            }

            if let note = model.plan.note, !note.isEmpty {
                Text(note)
                    .font(.footnote)
                    .foregroundStyle(.secondary)
                    .fixedSize(horizontal: false, vertical: true)
            }
        }
    }

    private var entryPointBinding: Binding<Int> {
        Binding(get: { model.entryPointIndex }, set: { model.selectEntryPoint($0) })
    }

    @ViewBuilder
    private func optionRow(_ field: ConnectionField) -> some View {
        let binding = Binding(
            get: { model.optionValues[field.id] ?? "" },
            set: { model.setOption($0, for: field.id) }
        )
        switch field.fieldType {
        case .dropdown(let options):
            Picker(field.label, selection: binding) {
                ForEach(options, id: \.value) { option in
                    Text(option.label).tag(option.value)
                }
            }
        case .toggle:
            Toggle(
                field.label,
                isOn: Binding(
                    get: { binding.wrappedValue == "true" },
                    set: { binding.wrappedValue = $0 ? "true" : "false" }
                )
            )
        case .secure:
            SecureField(field.label, text: binding, prompt: Text(field.placeholder))
        default:
            TextField(field.label, text: binding, prompt: Text(field.placeholder))
        }
    }
}
