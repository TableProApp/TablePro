//
//  RunRoutineSheet.swift
//  TablePro
//

import Combine
import os
import SwiftUI
import TableProPluginKit

@MainActor
final class RunRoutineModel: ObservableObject {
    enum Phase {
        case loading
        case editing(PluginRoutineCallForm)
        case failed(String)
    }

    private static let logger = Logger(subsystem: "com.TablePro", category: "RunRoutine")

    let databaseType: DatabaseType
    @Published private(set) var phase: Phase = .loading
    @Published private(set) var arguments: [RoutineArgument] = []
    @Published private(set) var callError: String?
    private let readForm: () async throws -> PluginRoutineCallForm

    init(databaseType: DatabaseType, readForm: @escaping () async throws -> PluginRoutineCallForm) {
        self.databaseType = databaseType
        self.readForm = readForm
    }

    var canRun: Bool {
        guard case .editing = phase else { return false }
        return !arguments.contains(where: \.isAwaitingValue)
    }

    func load() async {
        phase = .loading
        do {
            let form = try await readForm()
            arguments = RoutineRunCall.arguments(for: form)
            phase = .editing(form)
        } catch is CancellationError {
            return
        } catch {
            Self.logger.error("Failed to read a routine's parameters: \(error.publicLogShape, privacy: .public)")
            phase = .failed(error.localizedDescription)
        }
    }

    // One whole-value write, so a NULL tick and the default it clears land together.
    func update(_ id: Int, _ change: (inout RoutineArgument) -> Void) {
        guard let index = arguments.firstIndex(where: { $0.id == id }) else { return }
        var argument = arguments[index]
        change(&argument)
        arguments[index] = argument
        callError = nil
    }

    func call() -> RoutineRunCall? {
        guard case .editing(let form) = phase, canRun else { return nil }
        do {
            return try RoutineRunCall.build(form: form, arguments: arguments, databaseType: databaseType)
        } catch {
            callError = error.localizedDescription
            return nil
        }
    }
}

struct RunRoutineSheet: View {
    @Environment(\.dismiss) private var dismiss
    @StateObject private var model: RunRoutineModel
    private let routine: RoutineInfo
    private let onRun: (RoutineRunCall) -> Void

    init(model: @autoclosure @escaping () -> RunRoutineModel, routine: RoutineInfo, onRun: @escaping (RoutineRunCall) -> Void) {
        _model = StateObject(wrappedValue: model())
        self.routine = routine
        self.onRun = onRun
    }

    var body: some View {
        DialogScaffold(
            String(format: String(localized: "Run “%@”"), routine.name),
            lead: RoutineDisplayLabel.copyableSignature(for: routine),
            primary: DialogAction(
                String(localized: "Run"),
                isEnabled: model.canRun,
                identifier: "run-routine-run"
            ) {
                if let call = model.call() { onRun(call) }
            },
            cancel: DialogAction(String(localized: "Cancel")) { dismiss() }
        ) {
            content
        }
        .fittedSheet(minWidth: 560, idealWidth: 640, minHeight: 280, idealHeight: 380)
        .task { await model.load() }
    }

    @ViewBuilder
    private var content: some View {
        switch model.phase {
        case .loading:
            StatePane(.loading(PaneState.Loading(title: String(localized: "Reading the Parameters…"))))
                .frame(minHeight: 160)
        case .failed(let message):
            StatePane(.failed(PaneState.Failure(
                title: String(localized: "Couldn't Read the Parameters"),
                message: message,
                primary: PaneAction(String(localized: "Try Again")) { Task { await model.load() } }
            )))
            .frame(minHeight: 160)
        case .editing:
            form
        }
    }

    private var form: some View {
        VStack(alignment: .leading, spacing: 16) {
            if model.arguments.isEmpty {
                Text(String(localized: "This routine takes no arguments."))
                    .foregroundStyle(.secondary)
            } else {
                RoutineArgumentTable(arguments: model.arguments, update: model.update)
            }
            if let callError = model.callError {
                NoticeLabel(callError, severity: .error)
                    .textSelection(.enabled)
            }
            Text(String(localized: "The call opens in a new query tab and runs there."))
                .font(.footnote)
                .foregroundStyle(.secondary)
        }
    }
}
