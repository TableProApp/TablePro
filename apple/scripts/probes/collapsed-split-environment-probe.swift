// Built and run by check-collapsed-split-environment.sh.

import SwiftUI

@MainActor @Observable
final class Token {}

private let mode = ProcessInfo.processInfo.environment["PROBE_MODE"] ?? "split"

@MainActor
private func report(_ name: String, _ token: Token?) {
    FileHandle.standardError.write(Data("\(name)=\(token == nil ? "missing" : "present")\n".utf8))
}

private struct PushedScreen: View {
    @Environment(Token.self) private var token: Token?

    var body: some View {
        report("pushed", token)
        return Text(verbatim: "pushed")
    }
}

private struct StackRoot: View {
    @Environment(Token.self) private var token: Token?
    @State private var isPushed = false

    var body: some View {
        report("root", token)
        return Text(verbatim: "root")
            .navigationDestination(isPresented: $isPushed) {
                if mode == "injected", let token {
                    PushedScreen().environment(token)
                } else {
                    PushedScreen()
                }
            }
            .task {
                try? await Task.sleep(for: .seconds(2))
                isPushed = true
            }
    }
}

private struct DetailColumn: View {
    let token: Token

    var body: some View {
        NavigationStack { StackRoot() }
            .environment(token)
    }
}

private struct ProbeRoot: View {
    @State private var token = Token()
    @State private var column = NavigationSplitViewColumn.sidebar
    @State private var showsDetail = false

    var body: some View {
        if mode == "stack" {
            DetailColumn(token: token)
        } else {
            NavigationSplitView(preferredCompactColumn: $column) {
                Text(verbatim: "sidebar")
                    .task {
                        try? await Task.sleep(for: .seconds(1))
                        showsDetail = true
                        column = .detail
                    }
            } detail: {
                if showsDetail {
                    DetailColumn(token: token)
                }
            }
        }
    }
}

@main
private struct CollapsedSplitProbe: App {
    var body: some Scene {
        WindowGroup { ProbeRoot() }
    }
}
