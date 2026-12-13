import Foundation
import os

// The host resolves the user's login-shell PATH; a plugin cannot link the app's resolver, so it reads it here.
public enum PluginToolEnvironment {
    private struct State {
        var path: String?
        var resolver: (@Sendable () async -> Void)?
    }

    private static let state = OSAllocatedUnfairLock<State>(initialState: State())

    public static var path: String? {
        state.withLock { $0.path }
    }

    public static func update(path: String?) {
        let value = path?.isEmpty == false ? path : nil
        state.withLock { $0.path = value }
    }

    // The host's reading of the login shell, bounded by the host's own wait.
    public static func install(resolver: (@Sendable () async -> Void)?) {
        state.withLock { $0.resolver = resolver }
    }

    // A plugin about to look up or start a tool awaits this first, so a connect right after launch gets the shell's PATH.
    public static func resolve() async {
        guard let resolver = state.withLock({ $0.resolver }) else { return }
        await resolver()
    }

    public static func applying(to environment: [String: String]) -> [String: String] {
        guard let path else { return environment }
        var result = environment
        result["PATH"] = path
        return result
    }
}
