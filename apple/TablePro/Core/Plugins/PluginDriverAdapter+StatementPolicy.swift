//
//  PluginDriverAdapter+StatementPolicy.swift
//  TablePro
//

import Foundation
import TableProPluginKit

extension PluginDriverAdapter {
    // A driver built before `.statementPolicy` would run an external write the approval did not cover.
    func refuseUnenforcedPolicy(_ context: PluginStatementContext) throws {
        guard context.origin == .external, !context.readOnly,
              !context.allowsDestructive || !context.allowsServerCode,
              PluginMetadataRegistry.shared.snapshot(for: connection.type)?.capabilities.statementPolicyInDriver == true,
              !pluginDriver.capabilities.contains(.statementPolicy)
        else { return }
        throw ExternalStatementGateError.denied(
            String(
                format: String(localized: "Update the %@ driver in Settings > Plugins to run this from an external client."),
                connection.type.rawValue
            )
        )
    }
}
