//
//  ResolvedSSHChain.swift
//  TablePro
//

import Foundation

import TableProProcess
import TableProSSHConfig

// An SSH configuration with every hop as `~/.ssh/config` resolved it, read once. A dial signs in to these hops and
// never reads the config again, so a shared row's tunnel dials the chain its approval named.
internal struct ResolvedSSHChain: Sendable {
    let config: SSHConfiguration
    // A chain that did not resolve fails at the dial with the error it gave here.
    let resolution: Result<LibSSH2TunnelFactory.ResolvedChainConfiguration, SSHTunnelError>

    init(config: SSHConfiguration, document: SSHConfigDocument, env: ResolverEnvironment = .withLoginShellPath) {
        self.config = config
        do {
            resolution = .success(
                try LibSSH2TunnelFactory.resolveChainConfiguration(config: config, document: document, env: env)
            )
        } catch {
            resolution = .failure(error)
        }
    }

    // It may run `Match exec` or look a name up, so it runs off the caller's actor, once the login shell's PATH is read.
    @concurrent
    static func resolving(
        _ config: SSHConfiguration,
        document: SSHConfigDocument,
        tools: any ToolEnvironmentProviding = ShellEnvironmentService.shared
    ) async -> ResolvedSSHChain {
        let environment = await tools.environment()
        return ResolvedSSHChain(config: config, document: document, env: .matchExec(in: environment))
    }

    @concurrent
    static func current(
        _ config: SSHConfiguration,
        tools: any ToolEnvironmentProviding = ShellEnvironmentService.shared
    ) async -> ResolvedSSHChain {
        await resolving(config, document: await SSHConfigCache.shared.current(), tools: tools)
    }

    // Every hop as it signs in, nil when the chain did not resolve.
    var hops: [SSHSessionRoute.Hop]? {
        guard case .success(let resolved) = resolution else { return nil }
        return SSHSessionRoute.hops(config: config, resolved: resolved)
    }

    var failure: SSHTunnelError? {
        guard case .failure(let error) = resolution else { return nil }
        return error
    }
}

extension ResolverEnvironment {
    // Match exec runs synchronously inside the resolver, so it takes the last resolved PATH and never waits for one.
    static let withLoginShellPath = ResolverEnvironment.live(matchExecEnvironment: {
        (ShellEnvironmentService.shared.lastKnown ?? .fallback).applying(to: ProcessEnvironment.inherited())
    })

    static func matchExec(in environment: ToolEnvironment) -> ResolverEnvironment {
        .live(matchExecEnvironment: { environment.applying(to: ProcessEnvironment.inherited()) })
    }
}

// Two reads are the same chain when they dial and sign in the same way, whatever ids `~/.ssh/config`'s hops got.
extension ResolvedSSHChain: Equatable {
    static func == (lhs: ResolvedSSHChain, rhs: ResolvedSSHChain) -> Bool {
        lhs.config == rhs.config && lhs.hops == rhs.hops && lhs.failure == rhs.failure
    }
}
