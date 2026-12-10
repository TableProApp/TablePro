import Combine
import Foundation

// Stages plugin builds for the app update Sparkle prepared, so installing it takes one relaunch, not two.
@MainActor
final class AppUpdatePluginStager {
    static let shared = AppUpdatePluginStager()

    private let manager: PluginManager
    private let registryClient: @MainActor () -> RegistryClient
    private var follower: AnyCancellable?
    private var preparedUpdate: PreparedAppUpdate?
    private(set) var work: Task<Void, Never>?

    init(
        manager: PluginManager = .shared,
        registryClient: @escaping @MainActor () -> RegistryClient = { RegistryClient.shared }
    ) {
        self.manager = manager
        self.registryClient = registryClient
    }

    func follow(_ preparedUpdates: AnyPublisher<PreparedAppUpdate?, Never>) {
        follower = preparedUpdates.sink { [weak self] in self?.prepare($0) }
    }

    // One run at a time: a newer update, or Sparkle giving one up, waits for the run before it to stop.
    private func prepare(_ update: PreparedAppUpdate?) {
        guard update != preparedUpdate else { return }
        let previous = preparedUpdate
        preparedUpdate = update
        let running = work
        running?.cancel()
        work = Task { [manager, registryClient] in
            await running?.value
            if let update {
                await manager.stagePluginsForAppUpdate(update, registryClient: registryClient())
            } else if previous != nil {
                manager.dropStagedUpdatesThisAppCannotLoad()
            }
        }
    }
}
