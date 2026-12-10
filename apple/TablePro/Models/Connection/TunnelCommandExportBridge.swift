//
//  TunnelCommandExportBridge.swift
//  TablePro
//

import Foundation
import TableProImport
import TableProPluginKit

extension ExportableTunnelCommand {
    // Only the active method's fields: a command or a target left from another method would travel unseen.
    init(_ config: TunnelCommandConfiguration) {
        let kept = config.normalized
        self.init(
            method: kept.method.rawValue,
            command: kept.command.nilIfEmpty,
            executablePath: kept.executablePath.nilIfEmpty,
            kubernetesNamespace: kept.kubernetesNamespace.nilIfEmpty,
            kubernetesResource: kept.kubernetesResource.nilIfEmpty,
            kubernetesContext: kept.kubernetesContext.nilIfEmpty,
            awsTargetKind: kept.method == .awsSSM ? kept.awsTargetKind.rawValue : nil,
            awsTarget: kept.awsTarget.nilIfEmpty,
            awsTagKey: kept.awsTagKey.nilIfEmpty,
            awsTagValue: kept.awsTagValue.nilIfEmpty,
            awsProfile: kept.awsProfile.nilIfEmpty,
            awsRegion: kept.awsRegion.nilIfEmpty
        )
    }
}

extension TunnelCommandConfiguration {
    // A method or SSM target kind this build does not know reads as no tunnel, never as something it would run.
    init?(_ exportable: ExportableTunnelCommand) {
        guard let method = TunnelCommandMethod(rawValue: exportable.method) else { return nil }
        let targetKind: SSMTargetKind
        if let kind = exportable.awsTargetKind, method == .awsSSM {
            guard let known = SSMTargetKind(rawValue: kind) else { return nil }
            targetKind = known
        } else {
            targetKind = .instance
        }
        self = TunnelCommandConfiguration(
            method: method,
            command: exportable.command ?? "",
            executablePath: exportable.executablePath ?? "",
            kubernetesNamespace: exportable.kubernetesNamespace ?? "",
            kubernetesResource: exportable.kubernetesResource ?? "",
            kubernetesContext: exportable.kubernetesContext ?? "",
            awsTargetKind: targetKind,
            awsTarget: exportable.awsTarget ?? "",
            awsTagKey: exportable.awsTagKey ?? "",
            awsTagValue: exportable.awsTagValue ?? "",
            awsProfile: exportable.awsProfile ?? "",
            awsRegion: exportable.awsRegion ?? ""
        ).normalized
    }
}
