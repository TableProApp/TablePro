//
//  TunnelCommandModelTests.swift
//  TableProTests
//

import Foundation
import TableProImport
import Testing

@testable import TablePro

struct TunnelCommandModelTests {
    private func kubectlConfig() -> TunnelCommandConfiguration {
        TunnelCommandConfiguration(
            method: .kubectl,
            kubernetesNamespace: "production",
            kubernetesResource: "service/postgres",
            kubernetesContext: "prod-eks"
        )
    }

    @Test("an enabled mode round-trips through Codable")
    func modeRoundTrips() throws {
        let mode = TunnelCommandMode.inline(kubectlConfig())
        let data = try JSONEncoder().encode(mode)
        #expect(try JSONDecoder().decode(TunnelCommandMode.self, from: data) == mode)
    }

    @Test("a disabled mode round-trips without a configuration")
    func disabledRoundTrips() throws {
        let data = try JSONEncoder().encode(TunnelCommandMode.disabled)
        #expect(try JSONDecoder().decode(TunnelCommandMode.self, from: data) == .disabled)
    }

    @Test("a configuration written by an older build decodes with defaults")
    func partialConfigurationDecodes() throws {
        let json = Data(#"{"method":"custom","command":"forward {port}"}"#.utf8)
        let config = try JSONDecoder().decode(TunnelCommandConfiguration.self, from: json)
        #expect(config.method == .custom)
        #expect(config.command == "forward {port}")
        #expect(config.awsTarget.isEmpty)
    }

    @Test("a connection carrying an enabled mode reports it")
    func connectionReportsMode() {
        var connection = DatabaseConnection(name: "K8s", type: .postgresql)
        #expect(!connection.isTunnelCommandEnabled)
        #expect(connection.resolvedTunnelCommandConfig == nil)

        connection.tunnelCommandMode = .inline(kubectlConfig())
        #expect(connection.isTunnelCommandEnabled)
        #expect(connection.resolvedTunnelCommandConfig == kubectlConfig())
    }

    @Test("a connection round-trips the mode through its own Codable")
    func connectionCodableRoundTrip() throws {
        var connection = DatabaseConnection(name: "K8s", type: .postgresql)
        connection.tunnelCommandMode = .inline(kubectlConfig())

        let data = try JSONEncoder().encode(connection)
        let decoded = try JSONDecoder().decode(DatabaseConnection.self, from: data)
        #expect(decoded.tunnelCommandMode == connection.tunnelCommandMode)
    }

    @Test("the editor's draft loads and rebuilds the mode, trimming as it goes")
    @MainActor
    func draftRoundTrip() {
        let postgres = ConnectionTypeTraits.live(for: .postgresql, pluginManager: .shared)
        var connection = DatabaseConnection(name: "K8s", type: .postgresql)
        connection.tunnelCommandMode = .inline(kubectlConfig())

        var draft = ConnectionDraft.loaded(from: connection, secrets: .none, traits: postgres)
        #expect(draft.transport == .tunnelCommand)
        #expect(ConnectionEditorEngine.edits(draft, postgres, originalTraits: nil, EditorContext()).tunnelCommandMode
            == connection.tunnelCommandMode)

        draft.tunnelCommand.config.kubernetesResource = "  service/postgres  "
        #expect(draft.tunnelCommand.trimmedConfiguration.kubernetesResource == "service/postgres")
        guard case .inline(let written) = ConnectionEditorEngine.edits(
            draft, postgres, originalTraits: nil, EditorContext()
        ).tunnelCommandMode else {
            Issue.record("Expected an inline mode")
            return
        }
        #expect(written.kubernetesResource == "service/postgres")

        draft.selectTransport(nil)
        #expect(ConnectionEditorEngine.edits(draft, postgres, originalTraits: nil, EditorContext()).tunnelCommandMode == .disabled)
    }

    @Test("the export bridge round-trips every field")
    func exportBridgeRoundTrips() {
        var config = kubectlConfig()
        config.executablePath = "/opt/homebrew/bin/kubectl"
        let exportable = ExportableTunnelCommand(config)
        #expect(TunnelCommandConfiguration(exportable) == config)
    }

    // A file could otherwise turn a method this build does not know into a command it runs.
    @Test("an unknown exported method reads as no tunnel")
    func unknownMethodReadsAsNoTunnel() {
        let exportable = ExportableTunnelCommand(
            method: "somethingNewer",
            command: "forward {port}",
            executablePath: nil,
            kubernetesNamespace: nil,
            kubernetesResource: nil,
            kubernetesContext: nil,
            awsTarget: nil,
            awsProfile: nil,
            awsRegion: nil
        )
        #expect(TunnelCommandConfiguration(exportable) == nil)
    }

    @Test("an SSM target kind this build does not know reads as no tunnel")
    func unknownTargetKindReadsAsNoTunnel() {
        let exportable = ExportableTunnelCommand(
            method: TunnelCommandMethod.awsSSM.rawValue,
            command: nil,
            executablePath: nil,
            kubernetesNamespace: nil,
            kubernetesResource: nil,
            kubernetesContext: nil,
            awsTargetKind: "somethingNewer",
            awsTarget: "i-0123456789abcdef0",
            awsProfile: nil,
            awsRegion: nil
        )
        #expect(TunnelCommandConfiguration(exportable) == nil)
    }

    @Test("a tag target round-trips through Codable")
    func tagTargetRoundTrips() throws {
        let config = TunnelCommandConfiguration(
            method: .awsSSM,
            awsTargetKind: .tag,
            awsTagKey: "aws:autoscaling:groupName",
            awsTagValue: "db bastion",
            awsProfile: "prod",
            awsRegion: "eu-west-1"
        )
        let data = try JSONEncoder().encode(config)
        #expect(try JSONDecoder().decode(TunnelCommandConfiguration.self, from: data) == config)

        let object = try #require(try JSONSerialization.jsonObject(with: data) as? [String: Any])
        #expect(object["awsTargetKind"] as? String == "tag")
        #expect(object["awsTagKey"] as? String == "aws:autoscaling:groupName")
        #expect(object["awsTagValue"] as? String == "db bastion")
    }

    @Test("an SSM preset written before tag targets decodes as an instance target")
    func olderSSMPresetDecodesAsInstance() throws {
        let json = Data(#"{"method":"awsSSM","awsTarget":"i-0123456789abcdef0"}"#.utf8)
        let config = try JSONDecoder().decode(TunnelCommandConfiguration.self, from: json)
        #expect(config.awsTargetKind == .instance)
        #expect(config.awsTarget == "i-0123456789abcdef0")
        #expect(config.awsTagKey.isEmpty)
        #expect(config.awsTagValue.isEmpty)
    }

    @Test("a target kind a newer build wrote decodes as an instance target, keeping the connection")
    func newerTargetKindDecodesAsInstance() throws {
        let json = Data(#"{"method":"awsSSM","awsTargetKind":"somethingNewer"}"#.utf8)
        #expect(try JSONDecoder().decode(TunnelCommandConfiguration.self, from: json).awsTargetKind == .instance)
    }

    @Test("normalized keeps only the active method's fields, and the active SSM kind's")
    func normalizedKeepsTheActiveFields() {
        let everything = TunnelCommandConfiguration(
            method: .awsSSM,
            command: "forward {port}",
            executablePath: "/opt/homebrew/bin/aws",
            kubernetesNamespace: "data",
            kubernetesResource: "svc/postgres",
            kubernetesContext: "prod",
            awsTargetKind: .tag,
            awsTarget: "i-0123456789abcdef0",
            awsTagKey: "Name",
            awsTagValue: "db-bastion",
            awsProfile: "prod",
            awsRegion: "eu-west-1"
        )

        #expect(everything.normalized == TunnelCommandConfiguration(
            method: .awsSSM,
            executablePath: "/opt/homebrew/bin/aws",
            awsTargetKind: .tag,
            awsTagKey: "Name",
            awsTagValue: "db-bastion",
            awsProfile: "prod",
            awsRegion: "eu-west-1"
        ))

        var instance = everything
        instance.awsTargetKind = .instance
        #expect(instance.normalized == TunnelCommandConfiguration(
            method: .awsSSM,
            executablePath: "/opt/homebrew/bin/aws",
            awsTarget: "i-0123456789abcdef0",
            awsProfile: "prod",
            awsRegion: "eu-west-1"
        ))

        var kubectl = everything
        kubectl.method = .kubectl
        #expect(kubectl.normalized == TunnelCommandConfiguration(
            method: .kubectl,
            executablePath: "/opt/homebrew/bin/aws",
            kubernetesNamespace: "data",
            kubernetesResource: "svc/postgres",
            kubernetesContext: "prod"
        ))

        var custom = everything
        custom.method = .custom
        #expect(custom.normalized == TunnelCommandConfiguration(
            method: .custom,
            command: "forward {port}",
            executablePath: "/opt/homebrew/bin/aws"
        ))
    }

    @Test("an export carries only the active method's fields")
    func exportCarriesOnlyTheActiveFields() {
        let config = TunnelCommandConfiguration(
            method: .awsSSM,
            command: "forward --token=secret {port}",
            kubernetesResource: "svc/postgres",
            awsTargetKind: .tag,
            awsTarget: "i-0123456789abcdef0",
            awsTagKey: "Name",
            awsTagValue: "db-bastion"
        )

        let exported = ExportableTunnelCommand(config)

        #expect(exported.command == nil)
        #expect(exported.kubernetesResource == nil)
        #expect(exported.awsTarget == nil)
        #expect(exported.awsTargetKind == "tag")
        #expect(exported.awsTagKey == "Name")
        #expect(exported.awsTagValue == "db-bastion")
        #expect(TunnelCommandConfiguration(exported) == config.normalized)
        #expect(ExportableTunnelCommand(TunnelCommandConfiguration(method: .kubectl, kubernetesResource: "svc/pg")).awsTargetKind == nil)
    }
}
