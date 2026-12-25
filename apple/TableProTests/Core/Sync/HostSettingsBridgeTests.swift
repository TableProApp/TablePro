import Foundation
@testable import TablePro
import TableProFFI
import Testing

@MainActor
private final class RecordingStores: HostSettingsStores {
    var held: [String: Data] = ["tabs": Data(#"{"tableClickAction":"selectOnly"}"#.utf8)]
    var unreadable: Set<String> = []
    var failure: HostSettingsStoreError?
    private(set) var writesOnMainThread: [Bool] = []

    func documents() throws -> HostSettingsDocuments {
        if let failure {
            throw failure
        }
        return HostSettingsDocuments(readable: held, unreadable: unreadable)
    }

    func document(for category: String) -> Data? {
        held[category]
    }

    func write(_ document: Data, for category: String) -> HostSettingsWrite {
        writesOnMainThread.append(Thread.isMainThread)
        held[category] = document
        return .written
    }

    func remove(_ category: String) {
        held[category] = nil
    }
}

@MainActor
struct HostSettingsBridgeTests {
    private let directory = FileManager.default.temporaryDirectory
        .appendingPathComponent("HostSettingsBridgeTests-\(UUID().uuidString)", isDirectory: true)

    private func bridge(_ stores: RecordingStores) -> HostSettingsBridge {
        HostSettingsBridge(catalog: HostSettingsCatalog(
            stores: stores,
            keptFile: JSONFileStore(url: directory.appendingPathComponent("kept.json")),
            build: "1"
        ))
    }

    @Test("A call from a core thread reads and writes the stores on the main actor and returns once they wrote")
    func callsFromACoreThreadReachTheMainActor() async throws {
        let stores = RecordingStores()
        let bridge = bridge(stores)

        let categories = try await Task.detached { try await bridge.categories() }.value
        try await Task.detached { try await bridge.apply(category: "editor", document: #"{"tabWidth":2}"#) }.value

        #expect(categories == [SettingsCategoryArg(category: "tabs", document: #"{"tableClickAction":"selectOnly"}"#)])
        #expect(stores.writesOnMainThread == [true])
        #expect(stores.held["editor"] == Data(#"{"tabWidth":2}"#.utf8))
    }

    private func failure(of bridge: HostSettingsBridge) async -> HostSecretError? {
        await Task.detached { () -> HostSecretError? in
            do {
                _ = try await bridge.categories()
                return nil
            } catch {
                return error as? HostSecretError
            }
        }.value
    }

    @Test("A store that cannot be read fails the call with a detail that names no category")
    func failuresReachTheCoreAsHostErrors() async {
        let stores = RecordingStores()
        stores.failure = .unreadable("tabs")

        #expect(await failure(of: bridge(stores)) == .Failed(detail: "the settings stores could not read a category"))
    }

    @Test("A store whose documents cannot be told apart fails the call with a detail that names the store")
    func storeFailuresNameTheStore() async {
        let stores = RecordingStores()
        stores.failure = .unreadableStore(.columnLayouts)

        #expect(await failure(of: bridge(stores)) == .Failed(detail: "the settings stores could not read the column layouts"))
    }

    @Test("A category the stores cannot read crosses with no document, and the others with theirs")
    func unreadableCategoryCrossesWithNoDocument() async throws {
        let stores = RecordingStores()
        stores.unreadable = ["general"]
        let bridge = bridge(stores)

        let categories = try await Task.detached { try await bridge.categories() }.value

        #expect(categories == [
            SettingsCategoryArg(category: "general", document: nil),
            SettingsCategoryArg(category: "tabs", document: #"{"tableClickAction":"selectOnly"}"#),
        ])
    }
}
