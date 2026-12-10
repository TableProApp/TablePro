//
//  TunnelCommandBuilder.swift
//  TablePro
//

import Foundation
import TableProProcess

/// Turns a tunnel command configuration into the exact argument vector TablePro will run.
///
/// Preset flags are written in `--flag=value` form so a value can never be read as a flag of its
/// own, and the two positional arguments a preset still needs are validated instead. That is why
/// a preset carries parameters rather than code: nothing a preset field holds can add an argument.
enum TunnelCommandBuilder {
    struct Invocation: Equatable, Sendable {
        let executable: String
        let arguments: [String]
    }

    private static let sessionDocument = "AWS-StartPortForwardingSessionToRemoteHost"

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

    // The local port stays its placeholder, since it is allocated at connect time. A value the launch would
    // refuse is still shown, quoted: an import asks for consent against this text.
    static func previewCommand(
        for config: TunnelCommandConfiguration,
        remoteHost: String,
        remotePort: Int
    ) -> String? {
        guard let invocation = try? invocation(
            for: config,
            localPortToken: TunnelCommandLine.localPortPlaceholder,
            remoteHost: remoteHost,
            remotePort: remotePort
        ) else { return nil }
        return ([invocation.executable] + invocation.arguments).map(ShellQuoting.displayWord).joined(separator: " ")
    }

    static func validationIssues(for config: TunnelCommandConfiguration) -> [String] {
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
            /// `ParseError` carries no message of its own, so letting it escape would put
            /// "The operation couldn't be completed" in front of the user instead of the two
            /// `TunnelCommandError` cases written for exactly these failures.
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
        var arguments = [
            "ssm",
            "start-session",
            "--target=\(trimmed(config.awsTarget))",
            "--document-name=\(sessionDocument)",
            "--parameters=host=\(remoteHost),portNumber=\(remotePort),localPortNumber=\(localPortToken)"
        ]
        let profile = trimmed(config.awsProfile)
        let region = trimmed(config.awsRegion)
        if !profile.isEmpty { arguments.append("--profile=\(profile)") }
        if !region.isEmpty { arguments.append("--region=\(region)") }
        return arguments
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
            flagCheckedFields = kubectlFlagCheckedFields(for: config)
        case .awsSSM:
            // A `,` in the host would add keys to the `--parameters` shorthand.
            usesHost = true
            let target = trimmed(config.awsTarget)
            if AWSCLIParameter.isLoadedFromFileOrURL(target) {
                throw TunnelCommandRefusal.loadedTarget(target)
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
    ) -> [(value: String, label: String)] {
        [
            (trimmed(config.kubernetesResource), String(localized: "Resource")),
            (trimmed(config.kubernetesNamespace), String(localized: "Namespace")),
            (trimmed(config.kubernetesContext), String(localized: "Context"))
        ]
    }

    private static func customValidationIssues(for config: TunnelCommandConfiguration) -> [String] {
        var issues: [String] = []
        let command = trimmed(config.command)
        if command.isEmpty {
            issues.append(String(localized: "A command is required"))
            return issues
        }
        do {
            _ = try TunnelCommandLine.tokenize(command)
        } catch {
            issues.append(String(localized: "The command has an unclosed quote"))
        }
        if !TunnelCommandLine.containsLocalPortPlaceholder(command) {
            issues.append(String(
                format: String(localized: "The command must contain %@, where the local port goes"),
                TunnelCommandLine.localPortPlaceholder
            ))
        }
        return issues
    }

    private static func kubectlValidationIssues(for config: TunnelCommandConfiguration) -> [String] {
        var issues: [String] = []
        let resource = trimmed(config.kubernetesResource)
        if resource.isEmpty {
            issues.append(String(localized: "A Kubernetes resource is required, such as service/postgres"))
        }
        for (value, label) in kubectlFlagCheckedFields(for: config) where isFlagLike(value) {
            issues.append(flagLikeIssue(label))
        }
        return issues
    }

    private static func awsValidationIssues(for config: TunnelCommandConfiguration) -> [String] {
        var issues: [String] = []
        let target = trimmed(config.awsTarget)
        if target.isEmpty {
            issues.append(String(localized: "An SSM target is required, such as i-0123456789abcdef0"))
        }
        if AWSCLIParameter.isLoadedFromFileOrURL(target) {
            issues.append(String(
                localized: "A target cannot start with file://, fileb://, http:// or https://, which the AWS CLI reads as a file or URL"
            ))
        }
        for (value, label) in [
            (target, String(localized: "Target")),
            (trimmed(config.awsProfile), String(localized: "Profile")),
            (trimmed(config.awsRegion), String(localized: "Region"))
        ] where isFlagLike(value) {
            issues.append(flagLikeIssue(label))
        }
        return issues
    }

    /// A preset field reaches the command as one argument, so a value opening with a dash would be
    /// read as a flag and a value carrying a space would become two arguments.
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
    case loadedTarget(String)

    var errorDescription: String? {
        switch self {
        case .hostNotAllowed(let host):
            return String(
                format: String(localized: "The tunnel was not started: the host %@ is not a DNS name or an IP address."),
                ShellQuoting.displayWord(host)
            )
        case .flagLikeValue(let label):
            return String(format: String(localized: "%@ cannot start with a dash or contain spaces"), label)
        case .loadedTarget(let target):
            return String(
                format: String(localized: "The tunnel was not started: the AWS CLI would read the SSM target %@ from a file or URL."),
                ShellQuoting.displayWord(target)
            )
        }
    }
}
