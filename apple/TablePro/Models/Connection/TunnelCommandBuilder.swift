//
//  TunnelCommandBuilder.swift
//  TablePro
//

import Foundation
import TableProProcess

enum TunnelCommandField: String, CaseIterable, Sendable {
    case command
    case executablePath
    case kubernetesResource
    case kubernetesNamespace
    case kubernetesContext
    case awsTarget
    case awsTagKey
    case awsTagValue
    case awsProfile
    case awsRegion
}

struct TunnelCommandIssue: Equatable, Sendable {
    let field: TunnelCommandField
    let message: String
}

// Preset flags are `--flag=value`, so a value never becomes a flag; positional arguments are validated instead.
enum TunnelCommandBuilder {
    struct Invocation: Equatable, Sendable {
        let executable: String
        let arguments: [String]
    }

    private static let sessionDocument = "AWS-StartPortForwardingSessionToRemoteHost"
    private static let tagKeyLimit = 128
    private static let tagValueLimit = 256

    // An SSM tag target is resolved before this: the manager passes the instance its lookup found.
    static func invocation(
        for config: TunnelCommandConfiguration,
        localPort: Int,
        remoteHost: String,
        remotePort: Int
    ) throws -> Invocation {
        let built = try invocation(
            for: config,
            localPortToken: String(localPort),
            remoteHost: remoteHost,
            remotePort: remotePort
        )
        try refuseUnsafeLaunchValues(in: config, remoteHost: remoteHost)
        return built
    }

    // The tag travels inside one JSON argument, where a comma or a `file://` prefix means nothing to the CLI.
    static func ssmTagLookup(for config: TunnelCommandConfiguration) -> Invocation? {
        guard config.method == .awsSSM, config.awsTargetKind == .tag,
              let filters = tagFilters(key: trimmed(config.awsTagKey), value: trimmed(config.awsTagValue))
        else { return nil }
        return Invocation(
            executable: executable(for: config),
            arguments: [
                "ssm",
                "describe-instance-information",
                "--filters=\(filters)",
                "--output=json"
            ] + awsAccountArguments(for: config)
        )
    }

    // The local port stays its placeholder, since it is allocated at connect time. A value the launch would
    // refuse is still shown, quoted: an import asks for consent against this text.
    static func previewCommand(
        for config: TunnelCommandConfiguration,
        remoteHost: String,
        remotePort: Int
    ) -> String? {
        var session = config
        var lines: [Invocation] = []
        if config.method == .awsSSM, config.awsTargetKind == .tag {
            guard let lookup = ssmTagLookup(for: config) else { return nil }
            lines.append(lookup)
            session.awsTargetKind = .instance
            session.awsTarget = String(
                format: String(localized: "<instance tagged %1$@ = %2$@>"),
                trimmed(config.awsTagKey),
                trimmed(config.awsTagValue)
            )
        }
        guard let start = try? invocation(
            for: session,
            localPortToken: TunnelCommandLine.localPortPlaceholder,
            remoteHost: remoteHost,
            remotePort: remotePort
        ) else { return nil }
        lines.append(start)
        return lines
            .map { ([$0.executable] + $0.arguments).map(ShellQuoting.displayWord).joined(separator: " ") }
            .joined(separator: "\n")
    }

    // Every member's core refuses a team copy whose target is in no form StartSession documents, and hides the row.
    static func teamValidationIssues(for config: TunnelCommandConfiguration) -> [TunnelCommandIssue] {
        var issues = validationIssues(for: config)
        guard config.method == .awsSSM, config.awsTargetKind == .instance,
              !issues.contains(where: { $0.field == .awsTarget }),
              !isDocumentedSSMTarget(trimmed(config.awsTarget))
        else { return issues }
        issues.append(TunnelCommandIssue(
            field: .awsTarget,
            message: String(
                localized: "A shared SSM target must be an instance ID such as i-0123456789abcdef0, or start with mi-, ecs: or sagemaker-cluster:"
            )
        ))
        return issues
    }

    // As the core's `documented_ssm_target`: i-, mi-, an ECS task and a SageMaker HyperPod node.
    static func isDocumentedSSMTarget(_ target: String) -> Bool {
        let hex = { (value: Substring) in value.allSatisfy { $0.isASCII && $0.isHexDigit && !$0.isUppercase } }
        let named = { (value: Substring) in
            !value.isEmpty && value.allSatisfy { $0.isASCII && ($0.isLetter || $0.isNumber || $0 == "_" || $0 == "-") }
        }
        if target.hasPrefix("mi-") {
            let rest = target.dropFirst(3)
            return rest.count == 17 && hex(rest)
        }
        if target.hasPrefix("i-") {
            let rest = target.dropFirst(2)
            return (rest.count == 8 || rest.count == 17) && hex(rest)
        }
        for prefix in ["ecs:", "sagemaker-cluster:"] where target.hasPrefix(prefix) {
            return named(target.dropFirst(prefix.count))
        }
        return false
    }

    static func validationIssues(for config: TunnelCommandConfiguration) -> [TunnelCommandIssue] {
        switch config.method {
        case .custom:
            return customValidationIssues(for: config)
        case .kubectl:
            return kubectlValidationIssues(for: config)
        case .awsSSM:
            return awsValidationIssues(for: config)
        }
    }

    // MARK: - Private: invocation

    private static func invocation(
        for config: TunnelCommandConfiguration,
        localPortToken: String,
        remoteHost: String,
        remotePort: Int
    ) throws -> Invocation {
        switch config.method {
        case .custom:
            // `ParseError` has no message of its own, and an imported command first meets the tokenizer here.
            let tokens: [String]
            do {
                tokens = try TunnelCommandLine.tokenize(config.command)
            } catch TunnelCommandLine.ParseError.empty {
                throw TunnelCommandError.commandEmpty
            } catch {
                throw TunnelCommandError.unbalancedQuote
            }
            guard TunnelCommandLine.containsLocalPortPlaceholder(config.command) else {
                throw TunnelCommandError.missingLocalPortPlaceholder
            }
            let substituted = TunnelCommandLine.substitutePlaceholders(
                in: tokens,
                localPort: localPortToken,
                remoteHost: remoteHost,
                remotePort: remotePort
            )
            return Invocation(executable: substituted[0], arguments: Array(substituted.dropFirst()))
        case .kubectl:
            return Invocation(
                executable: executable(for: config),
                arguments: kubectlArguments(for: config, localPortToken: localPortToken, remotePort: remotePort)
            )
        case .awsSSM:
            return Invocation(
                executable: executable(for: config),
                arguments: awsArguments(
                    for: config,
                    localPortToken: localPortToken,
                    remoteHost: remoteHost,
                    remotePort: remotePort
                )
            )
        }
    }

    private static func executable(for config: TunnelCommandConfiguration) -> String {
        let path = config.executablePath.trimmingCharacters(in: .whitespacesAndNewlines)
        return path.isEmpty ? config.method.executableName : (path as NSString).expandingTildeInPath
    }

    private static func kubectlArguments(
        for config: TunnelCommandConfiguration,
        localPortToken: String,
        remotePort: Int
    ) -> [String] {
        var arguments: [String] = []
        let context = trimmed(config.kubernetesContext)
        let namespace = trimmed(config.kubernetesNamespace)
        if !context.isEmpty { arguments.append("--context=\(context)") }
        if !namespace.isEmpty { arguments.append("--namespace=\(namespace)") }
        arguments.append("port-forward")
        arguments.append("--address=127.0.0.1")
        arguments.append(trimmed(config.kubernetesResource))
        arguments.append("\(localPortToken):\(remotePort)")
        return arguments
    }

    private static func awsArguments(
        for config: TunnelCommandConfiguration,
        localPortToken: String,
        remoteHost: String,
        remotePort: Int
    ) -> [String] {
        [
            "ssm",
            "start-session",
            "--target=\(trimmed(config.awsTarget))",
            "--document-name=\(sessionDocument)",
            "--parameters=host=\(remoteHost),portNumber=\(remotePort),localPortNumber=\(localPortToken)"
        ] + awsAccountArguments(for: config)
    }

    private static func awsAccountArguments(for config: TunnelCommandConfiguration) -> [String] {
        var arguments: [String] = []
        let profile = trimmed(config.awsProfile)
        let region = trimmed(config.awsRegion)
        if !profile.isEmpty { arguments.append("--profile=\(profile)") }
        if !region.isEmpty { arguments.append("--region=\(region)") }
        return arguments
    }

    private static func tagFilters(key: String, value: String) -> String? {
        let filters: [[String: Any]] = [["Key": "tag:\(key)", "Values": [value]]]
        guard let data = try? JSONSerialization.data(
            withJSONObject: filters,
            options: [.sortedKeys, .withoutEscapingSlashes]
        ), let json = String(data: data, encoding: .utf8) else { return nil }
        return escapingNonASCII(json)
    }

    // Process hands arguments over decomposed, so a precomposed tag would stop matching; an escape keeps its code points.
    private static func escapingNonASCII(_ json: String) -> String {
        var escaped = ""
        for scalar in json.unicodeScalars {
            guard !scalar.isASCII else {
                escaped.unicodeScalars.append(scalar)
                continue
            }
            for unit in String(scalar).utf16 {
                let hex = String(unit, radix: 16)
                escaped += "\\u" + String(repeating: "0", count: max(0, 4 - hex.count)) + hex
            }
        }
        return escaped
    }

    // MARK: - Private: validation

    // Form validation is not the only way in: an import or a hand-edited connections file skips it.
    private static func refuseUnsafeLaunchValues(in config: TunnelCommandConfiguration, remoteHost: String) throws {
        let usesHost: Bool
        let flagCheckedFields: [(value: String, label: String)]
        switch config.method {
        case .custom:
            usesHost = (try? TunnelCommandLine.tokenize(config.command)).map(TunnelCommandLine.usesHost) ?? false
            flagCheckedFields = []
        case .kubectl:
            usesHost = false
            flagCheckedFields = kubectlFlagCheckedFields(for: config).map { ($0.value, $0.label) }
        case .awsSSM:
            // A `,` in the host would add keys to the `--parameters` shorthand.
            usesHost = true
            let target = trimmed(config.awsTarget)
            if readsAsFile(target) {
                throw TunnelCommandRefusal.fileTarget(target)
            }
            flagCheckedFields = [(target, String(localized: "Target"))]
        }
        if usesHost, !TunnelCommandLine.isSubstitutableHost(remoteHost) {
            throw TunnelCommandRefusal.hostNotAllowed(remoteHost)
        }
        if let field = flagCheckedFields.first(where: { isFlagLike($0.value) }) {
            throw TunnelCommandRefusal.flagLikeValue(field.label)
        }
    }

    private static func kubectlFlagCheckedFields(
        for config: TunnelCommandConfiguration
    ) -> [(value: String, label: String, field: TunnelCommandField)] {
        [
            (trimmed(config.kubernetesResource), String(localized: "Resource"), .kubernetesResource),
            (trimmed(config.kubernetesNamespace), String(localized: "Namespace"), .kubernetesNamespace),
            (trimmed(config.kubernetesContext), String(localized: "Context"), .kubernetesContext)
        ]
    }

    private static func customValidationIssues(for config: TunnelCommandConfiguration) -> [TunnelCommandIssue] {
        let command = trimmed(config.command)
        guard !command.isEmpty else {
            return [TunnelCommandIssue(field: .command, message: String(localized: "A command is required"))]
        }
        var issues: [TunnelCommandIssue] = []
        do {
            _ = try TunnelCommandLine.tokenize(command)
        } catch {
            issues.append(TunnelCommandIssue(field: .command, message: String(localized: "The command has an unclosed quote")))
        }
        if !TunnelCommandLine.containsLocalPortPlaceholder(command) {
            issues.append(TunnelCommandIssue(field: .command, message: String(
                format: String(localized: "The command must contain %@, where the local port goes"),
                TunnelCommandLine.localPortPlaceholder
            )))
        }
        return issues
    }

    private static func kubectlValidationIssues(for config: TunnelCommandConfiguration) -> [TunnelCommandIssue] {
        var issues: [TunnelCommandIssue] = []
        if trimmed(config.kubernetesResource).isEmpty {
            issues.append(TunnelCommandIssue(
                field: .kubernetesResource,
                message: String(localized: "A Kubernetes resource is required, such as service/postgres")
            ))
        }
        for (value, label, field) in kubectlFlagCheckedFields(for: config) where isFlagLike(value) {
            issues.append(TunnelCommandIssue(field: field, message: flagLikeIssue(label)))
        }
        return issues
    }

    private static func awsValidationIssues(for config: TunnelCommandConfiguration) -> [TunnelCommandIssue] {
        var issues: [TunnelCommandIssue]
        switch config.awsTargetKind {
        case .instance:
            issues = awsInstanceTargetIssues(trimmed(config.awsTarget))
        case .tag:
            issues = awsTagIssues(key: trimmed(config.awsTagKey), value: trimmed(config.awsTagValue))
        }
        for (value, label, field) in [
            (trimmed(config.awsProfile), String(localized: "Profile"), TunnelCommandField.awsProfile),
            (trimmed(config.awsRegion), String(localized: "Region"), TunnelCommandField.awsRegion)
        ] where isFlagLike(value) {
            issues.append(TunnelCommandIssue(field: field, message: flagLikeIssue(label)))
        }
        return issues
    }

    private static func awsInstanceTargetIssues(_ target: String) -> [TunnelCommandIssue] {
        if target.isEmpty {
            return [TunnelCommandIssue(
                field: .awsTarget,
                message: String(localized: "An SSM target is required, such as i-0123456789abcdef0")
            )]
        }
        if readsAsFile(target) {
            return [TunnelCommandIssue(
                field: .awsTarget,
                message: String(localized: "A target cannot start with file:// or fileb://, which the AWS CLI reads as a file")
            )]
        }
        if isFlagLike(target) {
            return [TunnelCommandIssue(field: .awsTarget, message: flagLikeIssue(String(localized: "Target")))]
        }
        return []
    }

    // A tag key or value is any text, spaces and a leading dash included: it reaches the CLI only inside JSON.
    private static func awsTagIssues(key: String, value: String) -> [TunnelCommandIssue] {
        var issues: [TunnelCommandIssue] = []
        if key.isEmpty {
            issues.append(TunnelCommandIssue(field: .awsTagKey, message: String(localized: "A tag key is required, such as Name")))
        } else if key.unicodeScalars.count > tagKeyLimit {
            issues.append(TunnelCommandIssue(
                field: .awsTagKey,
                message: String(localized: "A tag key can be at most 128 characters")
            ))
        }
        if value.isEmpty {
            issues.append(TunnelCommandIssue(field: .awsTagValue, message: String(localized: "A tag value is required")))
        } else if value.unicodeScalars.count > tagValueLimit {
            issues.append(TunnelCommandIssue(
                field: .awsTagValue,
                message: String(localized: "A tag value can be at most 256 characters")
            ))
        }
        return issues
    }

    // The AWS CLI loads a parameter starting with one of these from that file; any case is refused.
    private static func readsAsFile(_ value: String) -> Bool {
        let lowered = value.lowercased()
        return lowered.hasPrefix("file://") || lowered.hasPrefix("fileb://")
    }

    // One argument per field: a leading dash would read as a flag and a space would split it in two.
    private static func isFlagLike(_ value: String) -> Bool {
        guard !value.isEmpty else { return false }
        if value.hasPrefix("-") { return true }
        return value.rangeOfCharacter(from: .whitespacesAndNewlines) != nil
    }

    private static func flagLikeIssue(_ label: String) -> String {
        String(
            format: String(localized: "%@ cannot start with a dash or contain spaces"),
            label
        )
    }

    private static func trimmed(_ value: String) -> String {
        value.trimmingCharacters(in: .whitespacesAndNewlines)
    }
}

enum TunnelCommandRefusal: Error, LocalizedError, Equatable {
    case hostNotAllowed(String)
    case flagLikeValue(String)
    case fileTarget(String)

    var errorDescription: String? {
        switch self {
        case .hostNotAllowed(let host):
            return String(
                format: String(localized: "The tunnel was not started: the host %@ is not a DNS name or an IP address."),
                ShellQuoting.displayWord(host)
            )
        case .flagLikeValue(let label):
            return String(format: String(localized: "%@ cannot start with a dash or contain spaces"), label)
        case .fileTarget(let target):
            return String(
                format: String(localized: "The tunnel was not started: the AWS CLI would read the SSM target %@ from a file."),
                ShellQuoting.displayWord(target)
            )
        }
    }
}
