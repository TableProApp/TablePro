import Foundation

nonisolated struct FileBookmarkStore: Sendable {
    // A bookmark with the path the connection named when its file was chosen.
    nonisolated struct Choice: Equatable, Sendable {
        let bookmark: Data
        let chosenPath: String?

        // By bytes: two spellings of é can be two files.
        static func == (lhs: Choice, rhs: Choice) -> Bool {
            guard lhs.bookmark == rhs.bookmark else { return false }
            guard let lhsPath = lhs.chosenPath, let rhsPath = rhs.chosenPath else {
                return lhs.chosenPath == nil && rhs.chosenPath == nil
            }
            return lhsPath.utf8.elementsEqual(rhsPath.utf8)
        }

        // A refreshed bookmark records where its file is now, so that path answers only for one an earlier build saved alone.
        func isForAnotherFile(than storedPath: String) -> Bool {
            let path = chosenPath ?? URL.resourceValues(forKeys: [.pathKey], fromBookmarkData: bookmark)?.path
            guard let path else { return false }
            return !AppContainerPaths.namesSameFile(path, storedPath)
        }
    }

    private let suiteName: String?
    // The previous stable reads the bookmark alone here.
    private static let keyPrefix = "com.TablePro.fileBookmark."
    // The path with the bookmark it was chosen with, in one value, so neither is ever read with the other's file.
    private static let pathKeyPrefix = "com.TablePro.fileBookmarkPath."
    private static let bookmarkEntry = "bookmark"
    private static let pathEntry = "path"
    // One for every store: the factory, the form and a shortcut each make their own.
    private static let lock = NSLock()

    init(suiteName: String? = nil) {
        self.suiteName = suiteName
    }

    private var defaults: UserDefaults {
        suiteName.flatMap(UserDefaults.init(suiteName:)) ?? .standard
    }

    // `path` is the one the connection was given with the file, which a later rename of the file does not change.
    func save(_ bookmark: Data, for id: UUID, chosenAs path: String? = nil) {
        Self.lock.withLock { write(bookmark, for: id, chosenAs: path) }
    }

    func copy(from sourceId: UUID, to targetId: UUID) {
        Self.lock.withLock {
            guard let choice = read(sourceId) else { return }
            write(choice.bookmark, for: targetId, chosenAs: choice.chosenPath)
        }
    }

    func choice(for id: UUID) -> Choice? {
        Self.lock.withLock { read(id) }
    }

    func bookmark(for id: UUID) -> Data? {
        defaults.data(forKey: Self.keyPrefix + id.uuidString)
    }

    func isForAnotherFile(than storedPath: String, for id: UUID) -> Bool {
        choice(for: id)?.isForAnotherFile(than: storedPath) ?? false
    }

    // Only while `current` is still the choice saved, so a file chosen since is never replaced by the one opened before.
    @discardableResult
    func refresh(_ current: Choice, with bookmark: Data, chosenAs path: String, for id: UUID) -> Bool {
        Self.lock.withLock {
            guard read(id) == current else { return false }
            write(bookmark, for: id, chosenAs: path)
            return true
        }
    }

    func delete(for id: UUID) {
        Self.lock.withLock {
            defaults.removeObject(forKey: Self.keyPrefix + id.uuidString)
            defaults.removeObject(forKey: Self.pathKeyPrefix + id.uuidString)
        }
    }

    private func write(_ bookmark: Data, for id: UUID, chosenAs path: String?) {
        if let path {
            defaults.set([Self.bookmarkEntry: bookmark, Self.pathEntry: path], forKey: Self.pathKeyPrefix + id.uuidString)
        } else {
            defaults.removeObject(forKey: Self.pathKeyPrefix + id.uuidString)
        }
        defaults.set(bookmark, forKey: Self.keyPrefix + id.uuidString)
    }

    // A path saved with another bookmark, which the previous stable can have written since, is not this one's.
    private func read(_ id: UUID) -> Choice? {
        guard let bookmark = bookmark(for: id) else { return nil }
        let saved = defaults.dictionary(forKey: Self.pathKeyPrefix + id.uuidString)
        let isSavedWithIt = saved?[Self.bookmarkEntry] as? Data == bookmark
        return Choice(bookmark: bookmark, chosenPath: isSavedWithIt ? saved?[Self.pathEntry] as? String : nil)
    }
}
