//
//  ResolvedSSHChain.swift
//  TablePro
//

import Foundation

import TableProSSHConfig

// An SSH configuration with every hop as `~/.ssh/config` resolved it, read once. A dial signs in to these hops and
// never reads the config again, so a shared row's tunnel dials the chain its approval named.
internal struct ResolvedSSHChain: Sendable {
    let config: SSHConfiguration
    // A chain that did not resolve fails at the dial with the error it gave here.
    let resolution: Result<LibSSH2TunnelFactory.ResolvedChainConfiguration, SSHTunnelError>

    init(config: SSHConfiguration, document: SSHConfigDocument, env: ResolverEnvironment = .live) {
        self.config = config
        do {
            resolution = .success(
                try LibSSH2TunnelFactory.resolveChainConfiguration(config: config, document: document, env: env)
            )
        } catch {
            resolution = .failure(error)
        }
    }

    // It may run `Match exec` or look a name up, so it runs off the caller's actor.
    @concurrent
    static func resolving(_ config: SSHConfiguration, document: SSHConfigDocument) async -> ResolvedSSHChain {
        ResolvedSSHChain(config: config, document: document)
    }

    @concurrent
    static func current(_ config: SSHConfiguration) async -> ResolvedSSHChain {
        ResolvedSSHChain(config: config, document: await SSHConfigCache.shared.current())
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

// Two reads are the same chain when they dial and sign in the same way, whatever ids `~/.ssh/config`'s hops got.
extension ResolvedSSHChain: Equatable {
    static func == (lhs: ResolvedSSHChain, rhs: ResolvedSSHChain) -> Bool {
        lhs.config == rhs.config && lhs.hops == rhs.hops && lhs.failure == rhs.failure
    }
}
