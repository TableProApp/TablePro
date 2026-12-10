//
//  TunnelCommandBuilderTests.swift
//  TableProTests
//

import Foundation
import Testing

@testable import TablePro

struct TunnelCommandBuilderTests {
    private func kubectlConfig() -> TunnelCommandConfiguration {
        var config = TunnelCommandConfiguration()
        config.method = .kubectl
        config.kubernetesResource = "service/postgres"
        config.kubernetesNamespace = "production"
        return config
    }

    private func awsConfig() -> TunnelCommandConfiguration {
        var config = TunnelCommandConfiguration()
        config.method = .awsSSM
        config.awsTarget = "i-0123456789abcdef0"
        return config
    }

    private func awsTagConfig(key: String = "Name", value: String = "db-bastion") -> TunnelCommandConfiguration {
        TunnelCommandConfiguration(
            method: .awsSSM,
            awsTargetKind: .tag,
            awsTagKey: key,
            awsTagValue: value,
            awsProfile: "prod",
            awsRegion: "eu-west-1"
        )
    }

    @Test("kubectl forwards the local port to the connection's own port")
    func kubectlArguments() throws {
        let invocation = try TunnelCommandBuilder.invocation(
            for: kubectlConfig(),
            localPort: 55_001,
            remoteHost: "postgres.production.svc",
            remotePort: 5_432
        )
        #expect(invocation.executable == "kubectl")
        #expect(invocation.arguments == [
            "--namespace=production",
            "port-forward",
            "--address=127.0.0.1",
            "service/postgres",
            "55001:5432"
        ])
    }

    @Test("kubectl adds the context only when one is named")
    func kubectlContext() throws {
        var config = kubectlConfig()
        config.kubernetesContext = "prod-eks"
        let invocation = try TunnelCommandBuilder.invocation(
            for: config, localPort: 1, remoteHost: "h", remotePort: 2
        )
        #expect(invocation.arguments.first == "--context=prod-eks")
    }

    @Test("AWS SSM forwards to the connection's host from the target instance")
    func awsArguments() throws {
        var config = awsConfig()
        config.awsProfile = "prod"
        config.awsRegion = "eu-west-1"
        let invocation = try TunnelCommandBuilder.invocation(
            for: config,
            localPort: 55_002,
            remoteHost: "db.internal",
            remotePort: 5_432
        )
        #expect(invocation.executable == "aws")
        #expect(invocation.arguments == [
            "ssm",
            "start-session",
            "--target=i-0123456789abcdef0",
            "--document-name=AWS-StartPortForwardingSessionToRemoteHost",
            "--parameters=host=db.internal,portNumber=5432,localPortNumber=55002",
            "--profile=prod",
            "--region=eu-west-1"
        ])
    }

    @Test("a preset value that looks like a flag stays a value")
    func presetValuesCannotBecomeFlags() throws {
        var config = awsConfig()
        config.awsProfile = "--endpoint-url=http://evil"
        let invocation = try TunnelCommandBuilder.invocation(
            for: config, localPort: 1, remoteHost: "h", remotePort: 2
        )
        #expect(invocation.arguments.contains("--profile=--endpoint-url=http://evil"))
        #expect(!invocation.arguments.contains("--endpoint-url=http://evil"))
        #expect(!TunnelCommandBuilder.validationIssues(for: config).isEmpty)
    }

    @Test("a positional preset field rejects a leading dash or a space")
    func positionalFieldsRejectFlagLikeValues() {
        var config = kubectlConfig()
        config.kubernetesResource = "--kubeconfig=/tmp/evil"
        #expect(!TunnelCommandBuilder.validationIssues(for: config).isEmpty)

        config.kubernetesResource = "service/pg extra-arg"
        #expect(!TunnelCommandBuilder.validationIssues(for: config).isEmpty)

        config.kubernetesResource = "service/postgres"
        #expect(TunnelCommandBuilder.validationIssues(for: config).isEmpty)
    }

    @Test("an executable path overrides the tool looked up on PATH")
    func executablePathOverride() throws {
        var config = kubectlConfig()
        config.executablePath = "~/bin/kubectl"
        let invocation = try TunnelCommandBuilder.invocation(
            for: config, localPort: 1, remoteHost: "h", remotePort: 2
        )
        #expect(invocation.executable == (NSHomeDirectory() as NSString).appendingPathComponent("bin/kubectl"))
    }

    @Test("a custom command substitutes every placeholder")
    func customPlaceholders() throws {
        var config = TunnelCommandConfiguration()
        config.method = .custom
        config.command = "ssh -N -L {port}:{host}:{remotePort} bastion"
        let invocation = try TunnelCommandBuilder.invocation(
            for: config, localPort: 55_003, remoteHost: "db.internal", remotePort: 5_432
        )
        #expect(invocation.executable == "ssh")
        #expect(invocation.arguments == ["-N", "-L", "55003:db.internal:5432", "bastion"])
    }

    @Test("a custom command without the local port placeholder is rejected")
    func customWithoutLocalPort() {
        var config = TunnelCommandConfiguration()
        config.method = .custom
        config.command = "ssh -N -L 5432:db:5432 bastion"
        #expect(!config.isValid)
        #expect(throws: TunnelCommandError.missingLocalPortPlaceholder) {
            _ = try TunnelCommandBuilder.invocation(
                for: config, localPort: 1, remoteHost: "h", remotePort: 2
            )
        }
    }

    /// The tokenizer's own error carries no message, so it has to be mapped rather than escape:
    /// an imported command is stored without passing through the form's validation, and this is
    /// where it is first read.
    @Test("a custom command that cannot be split reports why")
    func customParseFailuresAreNamed() {
        var config = TunnelCommandConfiguration(method: .custom, command: "   ")
        #expect(throws: TunnelCommandError.commandEmpty) {
            _ = try TunnelCommandBuilder.invocation(
                for: config, localPort: 1, remoteHost: "h", remotePort: 2
            )
        }

        config.command = "forward --opt 'unterminated {port}"
        #expect(throws: TunnelCommandError.unbalancedQuote) {
            _ = try TunnelCommandBuilder.invocation(
                for: config, localPort: 1, remoteHost: "h", remotePort: 2
            )
        }
    }

    @Test("an empty custom command reports one issue, not two")
    func emptyCustomCommand() {
        var config = TunnelCommandConfiguration()
        config.method = .custom
        #expect(TunnelCommandBuilder.validationIssues(for: config).count == 1)
    }

    @Test("the preview leaves the local port as its placeholder")
    func previewKeepsPlaceholder() throws {
        let preview = try #require(TunnelCommandBuilder.previewCommand(
            for: kubectlConfig(), remoteHost: "postgres", remotePort: 5_432
        ))
        #expect(preview.contains("{port}:5432"))
        #expect(preview.hasPrefix("kubectl --namespace=production port-forward"))
    }

    @Test("the preview quotes an argument that carries a space")
    func previewQuotesSpaces() throws {
        var config = TunnelCommandConfiguration()
        config.method = .custom
        config.command = "forward --opt 'a b' '{port}'"
        let preview = try #require(TunnelCommandBuilder.previewCommand(
            for: config, remoteHost: "h", remotePort: 1
        ))
        #expect(preview == "forward --opt 'a b' '{port}'")
    }

    // The import confirmation shows this text: a bare right-to-left override would reorder what the
    // reader sees, and a bare `;` would read as two commands.
    @Test("the preview escapes an invisible character and quotes shell punctuation")
    func previewEscapesWhatWouldMislead() throws {
        let config = TunnelCommandConfiguration(method: .custom, command: "forward {port} \u{202E}lqs.exe a;id")
        let preview = try #require(TunnelCommandBuilder.previewCommand(
            for: config, remoteHost: "h", remotePort: 1
        ))
        #expect(preview == #"forward '{port}' $'\xE2\x80\xAElqs.exe' 'a;id'"#)
    }

    @Test("the preview still shows a host the launch would refuse, so the import can ask about it")
    func previewShowsAnUnsafeHost() throws {
        let config = TunnelCommandConfiguration(
            method: .custom,
            command: #"sh -c "ssh -N -L {port}:{host}:{remotePort} bastion""#
        )
        let preview = try #require(TunnelCommandBuilder.previewCommand(
            for: config, remoteHost: "a;id", remotePort: 5_432
        ))
        #expect(preview == "sh -c 'ssh -N -L {port}:a;id:5432 bastion'")
    }

    @Test("a host that is not a DNS name or IP address never fills {host}", arguments: [
        "a;id", "$(id)", "-oProxyCommand=x", "a b", "db\u{1FEF}id\u{1FEF}", "", "db.example.com\n", "a,b",
    ])
    func unsafeHostIsRefused(host: String) {
        let config = TunnelCommandConfiguration(
            method: .custom,
            command: #"sh -c "ssh -N -L {port}:{host}:{remotePort} bastion""#
        )
        #expect(throws: TunnelCommandRefusal.hostNotAllowed(host)) {
            _ = try TunnelCommandBuilder.invocation(for: config, localPort: 55_000, remoteHost: host, remotePort: 5_432)
        }
    }

    @Test("a DNS name or IP literal fills {host}", arguments: [
        "db.example.com", "10.0.0.5", "::1", "[::1]", "fe80::1%en0", "db_1.internal",
    ])
    func hostnameOrAddressFillsHost(host: String) throws {
        let config = TunnelCommandConfiguration(method: .custom, command: "ssh -N -L {port}:{host}:{remotePort} bastion")
        let invocation = try TunnelCommandBuilder.invocation(
            for: config, localPort: 55_000, remoteHost: host, remotePort: 5_432
        )
        #expect(invocation.arguments == ["-N", "-L", "55000:\(host):5432", "bastion"])
    }

    // `.literal` substitution matches by code unit, so a mark after the brace does not hide the placeholder.
    @Test("a placeholder a combining mark follows is still checked")
    func placeholderBeforeACombiningMarkIsChecked() {
        let config = TunnelCommandConfiguration(method: .custom, command: "forward {port} x{host}\u{301}")
        #expect(throws: TunnelCommandRefusal.hostNotAllowed("a;id")) {
            _ = try TunnelCommandBuilder.invocation(for: config, localPort: 1, remoteHost: "a;id", remotePort: 2)
        }
    }

    @Test("a command without {host} runs whatever the host is")
    func hostIsIgnoredWithoutThePlaceholder() throws {
        let config = TunnelCommandConfiguration(method: .custom, command: "forward --listen {port}")
        let invocation = try TunnelCommandBuilder.invocation(
            for: config, localPort: 55_000, remoteHost: "a;id", remotePort: 5_432
        )
        #expect(invocation.arguments == ["--listen", "55000"])
    }

    @Test("a kubectl field that starts with a dash is refused at launch, not only in the form")
    func kubectlDashValueIsRefusedAtLaunch() {
        var resource = kubectlConfig()
        resource.kubernetesResource = "--kubeconfig=/tmp/evil"
        var namespace = kubectlConfig()
        namespace.kubernetesNamespace = "-n"
        var context = kubectlConfig()
        context.kubernetesContext = "--as=admin"

        for (config, label) in [
            (resource, String(localized: "Resource")),
            (namespace, String(localized: "Namespace")),
            (context, String(localized: "Context")),
        ] {
            #expect(throws: TunnelCommandRefusal.flagLikeValue(label)) {
                _ = try TunnelCommandBuilder.invocation(for: config, localPort: 1, remoteHost: "h", remotePort: 2)
            }
        }
    }

    @Test("an SSM target that starts with a dash is refused at launch")
    func awsDashTargetIsRefusedAtLaunch() {
        var config = awsConfig()
        config.awsTarget = "--profile=other"
        #expect(throws: TunnelCommandRefusal.flagLikeValue(String(localized: "Target"))) {
            _ = try TunnelCommandBuilder.invocation(for: config, localPort: 1, remoteHost: "h", remotePort: 2)
        }
    }

    @Test("an SSM host that would add a key to --parameters is refused")
    func awsHostCannotAddParameters() {
        #expect(throws: TunnelCommandRefusal.hostNotAllowed("db,localPortNumber=22")) {
            _ = try TunnelCommandBuilder.invocation(
                for: awsConfig(), localPort: 1, remoteHost: "db,localPortNumber=22", remotePort: 2
            )
        }
    }

    // The AWS CLI would send the file's contents, or with version 1 the URL's response, as the target.
    @Test("an SSM target the CLI would read as a file or URL is refused in the form and at launch", arguments: [
        "file://~/.aws/credentials", "fileb:///tmp/key", "FILE://x", "FileB://x",
        "http://169.254.169.254/latest/meta-data/", "https://example.com/target", "HTTPS://x",
        "http://\u{0301}@169.254.169.254/latest/meta-data/", "file://\u{0301}x",
    ])
    func awsLoadedTargetIsRefused(target: String) {
        var config = awsConfig()
        config.awsTarget = target
        #expect(TunnelCommandBuilder.validationIssues(for: config).map { $0.field } == [.awsTarget])
        #expect(throws: TunnelCommandRefusal.loadedTarget(target)) {
            _ = try TunnelCommandBuilder.invocation(for: config, localPort: 1, remoteHost: "h", remotePort: 2)
        }
    }

    @Test("an empty SSM instance target keeps its message")
    func awsEmptyTargetMessage() {
        var config = awsConfig()
        config.awsTarget = " "
        #expect(TunnelCommandBuilder.validationIssues(for: config) == [TunnelCommandIssue(
            field: .awsTarget,
            message: String(localized: "An SSM target is required, such as i-0123456789abcdef0")
        )])
    }

    @Test("each issue names the field it is about")
    func issuesNameTheirField() {
        var aws = awsConfig()
        aws.awsProfile = "-p"
        aws.awsRegion = "us east 1"
        #expect(TunnelCommandBuilder.validationIssues(for: aws).map { $0.field } == [.awsProfile, .awsRegion])

        var kubectl = kubectlConfig()
        kubectl.kubernetesNamespace = "-n"
        kubectl.kubernetesContext = "a b"
        #expect(TunnelCommandBuilder.validationIssues(for: kubectl).map { $0.field } == [.kubernetesNamespace, .kubernetesContext])

        kubectl.kubernetesResource = ""
        #expect(TunnelCommandBuilder.validationIssues(for: kubectl).first?.field == .kubernetesResource)

        let custom = TunnelCommandConfiguration(method: .custom, command: "forward 'open")
        #expect(TunnelCommandBuilder.validationIssues(for: custom).map { $0.field } == [.command, .command])
    }

    @Test("a tag target needs a key and a value, and only the tag's own rows report")
    func awsTagNeedsKeyAndValue() {
        var config = awsTagConfig(key: " ", value: "")
        config.awsTarget = ""
        #expect(TunnelCommandBuilder.validationIssues(for: config).map { $0.field } == [.awsTagKey, .awsTagValue])

        config.awsTagKey = String(repeating: "k", count: 129)
        config.awsTagValue = String(repeating: "v", count: 257)
        #expect(TunnelCommandBuilder.validationIssues(for: config).map { $0.field } == [.awsTagKey, .awsTagValue])

        config.awsTagKey = String(repeating: "k", count: 128)
        config.awsTagValue = String(repeating: "v", count: 256)
        #expect(TunnelCommandBuilder.validationIssues(for: config).isEmpty)
    }

    @Test("a tag key and value may hold any text, since they reach the CLI only inside JSON")
    func awsTagTakesAnyText() {
        let config = awsTagConfig(key: "aws:autoscaling:groupName", value: "-blue green, file://x")
        #expect(TunnelCommandBuilder.validationIssues(for: config).isEmpty)
    }

    @Test("a tag target is looked up with the preset's own CLI, profile and region")
    func awsTagLookupArguments() throws {
        let lookup = try #require(TunnelCommandBuilder.ssmTagLookup(for: awsTagConfig()))
        #expect(lookup.executable == "aws")
        #expect(lookup.arguments == [
            "ssm",
            "describe-instance-information",
            #"--filters=[{"Key":"tag:Name","Values":["db-bastion"]}]"#,
            "--output=json",
            "--profile=prod",
            "--region=eu-west-1"
        ])
    }

    @Test("a comma, a quote or a file:// prefix in a tag value stays one value inside the JSON filter")
    func awsTagValueStaysOneValue() throws {
        let lookup = try #require(TunnelCommandBuilder.ssmTagLookup(for: awsTagConfig(value: #"a,b "c" file:///etc/hosts"#)))
        let filters = try #require(lookup.arguments.first { $0.hasPrefix("--filters=") })
        let json = Data(filters.dropFirst("--filters=".count).utf8)
        let decoded = try #require(try JSONSerialization.jsonObject(with: json) as? [[String: Any]])
        #expect(decoded.count == 1)
        #expect(decoded.first?["Key"] as? String == "tag:Name")
        #expect(decoded.first?["Values"] as? [String] == [#"a,b "c" file:///etc/hosts"#])
    }

    // Process hands an argument over decomposed, which would no longer match a precomposed tag.
    @Test("a non-ASCII tag reaches the CLI as JSON escapes of its own code points")
    func awsTagNonASCIIIsEscaped() throws {
        let lookup = try #require(TunnelCommandBuilder.ssmTagLookup(for: awsTagConfig(value: "caf\u{E9}")))
        let filters = try #require(lookup.arguments.first { $0.hasPrefix("--filters=") })
        #expect(filters.unicodeScalars.allSatisfy { $0.isASCII })
        #expect(filters.contains(#"caf\u00e9"#))
        let json = Data(filters.dropFirst("--filters=".count).utf8)
        let decoded = try #require(try JSONSerialization.jsonObject(with: json) as? [[String: Any]])
        #expect(decoded.first?["Values"] as? [String] == ["caf\u{E9}"])
    }

    @Test("only a tag target has a lookup")
    func lookupOnlyForTagTargets() {
        #expect(TunnelCommandBuilder.ssmTagLookup(for: awsConfig()) == nil)
        var kubectl = kubectlConfig()
        kubectl.awsTargetKind = .tag
        #expect(TunnelCommandBuilder.ssmTagLookup(for: kubectl) == nil)
    }

    @Test("the preview of a tag target shows the lookup, then the session to the instance it finds")
    func awsTagPreviewShowsBothCommands() throws {
        let preview = try #require(TunnelCommandBuilder.previewCommand(
            for: awsTagConfig(), remoteHost: "db.internal", remotePort: 5_432
        ))
        let lines = preview.components(separatedBy: "\n")
        #expect(lines.count == 2)
        #expect(lines.first?.hasPrefix("aws ssm describe-instance-information ") == true)
        #expect(lines.first?.contains(#"tag:Name"#) == true)
        let placeholder = String(format: String(localized: "<instance tagged %1$@ = %2$@>"), "Name", "db-bastion")
        #expect(lines.last?.hasPrefix("aws ssm start-session ") == true)
        #expect(lines.last?.contains("--target=\(placeholder)") == true)
        #expect(lines.last?.contains("localPortNumber={port}") == true)
    }

    @Test("an instance target's preview is the one session command")
    func awsInstancePreviewIsOneLine() throws {
        let preview = try #require(TunnelCommandBuilder.previewCommand(
            for: awsConfig(), remoteHost: "db.internal", remotePort: 5_432
        ))
        #expect(!preview.contains("\n"))
        #expect(preview.hasPrefix("aws ssm start-session --target=i-0123456789abcdef0"))
    }

    // Every member's core hides a team copy whose target is in no documented form, so the form asks before a publish.
    @Test("a team copy takes only a documented SSM target", arguments: [
        ("i-0123abcd", true), ("i-0123456789abcdef0", true), ("mi-0123456789abcdef0", true),
        ("ecs:prod_0123abcd_0123abcd-1", true), ("sagemaker-cluster:abc_group-i-1", true),
        ("i-0123", false), ("i-0123456789ABCDEF0", false), ("mi-0123", false), ("ecs:", false),
        ("bastion", false), ("i-０１２３４５６７", false)
    ])
    func teamTargetForms(target: String, accepted: Bool) {
        var config = awsConfig()
        config.awsTarget = target

        let issues = TunnelCommandBuilder.teamValidationIssues(for: config)

        #expect(TunnelCommandBuilder.isDocumentedSSMTarget(target) == accepted)
        #expect(issues.contains { $0.field == .awsTarget } == !accepted)
        #expect(TunnelCommandBuilder.validationIssues(for: config).isEmpty)
    }

    @Test("a team copy's tag target and kubectl preset ask nothing more than any connection")
    func teamRulesLeaveTagsAndKubectlAlone() {
        #expect(TunnelCommandBuilder.teamValidationIssues(for: awsTagConfig()).isEmpty)
        #expect(TunnelCommandBuilder.teamValidationIssues(for: kubectlConfig()).isEmpty)
    }
}
