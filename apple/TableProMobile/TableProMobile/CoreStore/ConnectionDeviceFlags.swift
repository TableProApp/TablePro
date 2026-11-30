import Foundation

// The two iOS sync flags an earlier build kept by id in UserDefaults: a profile link this device dropped and has not
// seen the server drop yet, and an SSL require an older iOS build stored, which is either the Mac's Preferred or Required
// until a pull says which. The core's record now holds both as device members (`DeviceSettingsRecord`); these keys are
// read to move them there, and keep only the ids of records this build cannot read, for a build that can.
nonisolated struct ConnectionDeviceFlags: Equatable, Sendable {
    static let profileLinksToClearKey = "com.TablePro.connections.sshProfileLinksToClear"
    static let legacySSLRequireKey = "com.TablePro.connections.legacySSLRequire"

    var profileLinksToClear: Set<UUID> = []
    var legacySSLRequire: Set<UUID> = []

    init(profileLinksToClear: Set<UUID> = [], legacySSLRequire: Set<UUID> = []) {
        self.profileLinksToClear = profileLinksToClear
        self.legacySSLRequire = legacySSLRequire
    }

    init(defaults: UserDefaults) {
        profileLinksToClear = Self.ids(defaults.stringArray(forKey: Self.profileLinksToClearKey))
        legacySSLRequire = Self.ids(defaults.stringArray(forKey: Self.legacySSLRequireKey))
    }

    func names(anyOf ids: Set<UUID>) -> Bool {
        !profileLinksToClear.isDisjoint(with: ids) || !legacySSLRequire.isDisjoint(with: ids)
    }

    func keeping(_ ids: Set<UUID>) -> ConnectionDeviceFlags {
        ConnectionDeviceFlags(
            profileLinksToClear: profileLinksToClear.intersection(ids),
            legacySSLRequire: legacySSLRequire.intersection(ids)
        )
    }

    func save(to defaults: UserDefaults) {
        Self.store(profileLinksToClear, forKey: Self.profileLinksToClearKey, in: defaults)
        Self.store(legacySSLRequire, forKey: Self.legacySSLRequireKey, in: defaults)
    }

    private static func store(_ ids: Set<UUID>, forKey key: String, in defaults: UserDefaults) {
        if ids.isEmpty {
            defaults.removeObject(forKey: key)
        } else {
            defaults.set(ids.map(\.uuidString).sorted(), forKey: key)
        }
    }

    private static func ids(_ strings: [String]?) -> Set<UUID> {
        Set((strings ?? []).compactMap(UUID.init(uuidString:)))
    }
}
