//
//  TunnelCommandConfiguration.swift
//  TablePro
//

import Foundation

// A preset holds parameters, not a command line; only `.custom` stores a command the user wrote.
enum TunnelCommandMethod: String, CaseIterable, Identifiable, Codable, Sendable {
    case kubectl
    case awsSSM
    case custom

    var id: String { rawValue }

    var displayName: String {
        switch self {
        case .kubectl: return String(localized: "kubectl port-forward")
        case .awsSSM: return String(localized: "AWS SSM Session")
        case .custom: return String(localized: "Custom Command")
        }
    }

    var executableName: String {
        switch self {
        case .kubectl: return "kubectl"
        case .awsSSM: return "aws"
        case .custom: return ""
        }
    }
}

// A tag target is looked up at each tunnel start, so a replaced instance is found without editing the connection.
enum SSMTargetKind: String, CaseIterable, Identifiable, Codable, Sendable {
    case instance
    case tag

    var id: String { rawValue }

    var displayName: String {
        switch self {
        case .instance: return String(localized: "Instance ID")
        case .tag: return String(localized: "Tag")
        }
    }
}

struct TunnelCommandConfiguration: Codable, Hashable, Sendable {
    var method: TunnelCommandMethod = .kubectl
    var command: String = ""
    var executablePath: String = ""
    var kubernetesNamespace: String = ""
    var kubernetesResource: String = ""
    var kubernetesContext: String = ""
    var awsTargetKind: SSMTargetKind = .instance
    var awsTarget: String = ""
    var awsTagKey: String = ""
    var awsTagValue: String = ""
    var awsProfile: String = ""
    var awsRegion: String = ""

    var isValid: Bool {
        TunnelCommandBuilder.validationIssues(for: self).isEmpty
    }

    // What a save or an export keeps: another method's fields would otherwise ride along unseen.
    var normalized: TunnelCommandConfiguration {
        var kept = TunnelCommandConfiguration(method: method, executablePath: executablePath)
        switch method {
        case .custom:
            kept.command = command
        case .kubectl:
            kept.kubernetesNamespace = kubernetesNamespace
            kept.kubernetesResource = kubernetesResource
            kept.kubernetesContext = kubernetesContext
        case .awsSSM:
            kept.awsTargetKind = awsTargetKind
            switch awsTargetKind {
            case .instance:
                kept.awsTarget = awsTarget
            case .tag:
                kept.awsTagKey = awsTagKey
                kept.awsTagValue = awsTagValue
            }
            kept.awsProfile = awsProfile
            kept.awsRegion = awsRegion
        }
        return kept
    }
}

extension TunnelCommandConfiguration {
    private enum CodingKeys: String, CodingKey {
        case method, command, executablePath
        case kubernetesNamespace, kubernetesResource, kubernetesContext
        case awsTargetKind, awsTarget, awsTagKey, awsTagValue, awsProfile, awsRegion
    }

    init(from decoder: Decoder) throws {
        let container = try decoder.container(keyedBy: CodingKeys.self)
        method = try container.decodeIfPresent(TunnelCommandMethod.self, forKey: .method) ?? .kubectl
        command = try container.decodeIfPresent(String.self, forKey: .command) ?? ""
        executablePath = try container.decodeIfPresent(String.self, forKey: .executablePath) ?? ""
        kubernetesNamespace = try container.decodeIfPresent(String.self, forKey: .kubernetesNamespace) ?? ""
        kubernetesResource = try container.decodeIfPresent(String.self, forKey: .kubernetesResource) ?? ""
        kubernetesContext = try container.decodeIfPresent(String.self, forKey: .kubernetesContext) ?? ""
        // A kind a newer build added reads as an instance target, so the rest of the connection still opens.
        awsTargetKind = try container.decodeIfPresent(String.self, forKey: .awsTargetKind)
            .flatMap(SSMTargetKind.init(rawValue:)) ?? .instance
        awsTarget = try container.decodeIfPresent(String.self, forKey: .awsTarget) ?? ""
        awsTagKey = try container.decodeIfPresent(String.self, forKey: .awsTagKey) ?? ""
        awsTagValue = try container.decodeIfPresent(String.self, forKey: .awsTagValue) ?? ""
        awsProfile = try container.decodeIfPresent(String.self, forKey: .awsProfile) ?? ""
        awsRegion = try container.decodeIfPresent(String.self, forKey: .awsRegion) ?? ""
    }
}
