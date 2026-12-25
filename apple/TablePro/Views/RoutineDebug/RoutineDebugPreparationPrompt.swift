//
//  RoutineDebugPreparationPrompt.swift
//  TablePro
//

import AppKit
import TableProPluginKit

// The plugin's preparation question (Oracle's compile for debug), answerable by the person or withdrawn by the run.
@MainActor
internal enum RoutineDebugPreparationPrompt {
    static func confirm(
        _ preparation: PluginDebugPreparation,
        window: NSWindow?,
        setup: RoutineDebugSetup
    ) async -> Bool {
        guard !setup.isCancelled else { return false }
        let content = content(for: preparation)
        let alert = AlertHelper.makeAlert(content)
        setup.dismissPresentation = { AlertHelper.withdraw(alert) }
        let response = await AlertHelper.response(to: alert, in: window)
        setup.dismissPresentation = nil
        return AlertHelper.result(of: alert, kind: content.kind, response: response).answer == 0 && !setup.isCancelled
    }

    static func content(for preparation: PluginDebugPreparation) -> AlertContent {
        AlertContent(
            title: preparation.message,
            message: preparation.informativeText ?? "",
            kind: .command(preparation.actionTitle),
            style: .informational
        )
    }
}
