//
//  ConnectionEditorStore+Load.swift
//  TablePro
//

import Combine
import Foundation
import TableProConnectionLibrary
import TableProPluginKit
import TableProSSHConfig
import TableProSSHTransport
import TableProUtilities

extension ConnectionEditorStore {
    func load(_ request: Request) {
        // A secret a pull landed is for where the core's file points, which the library may not have read yet; read
        // first, so the profiles the context lists are the ones the record names.
        var reading: DialedSecrets.Reading?
        if case .edit(let id) = request {
            DialedSecrets.readLandingsBack(for: id, storage: storage)
            reading = DialedSecrets.reading(for: id, storage: storage)
        }
        context = makeContext()
        switch request {
        case .new(_, let parsedURL):
            baseline = draft
            dirtyBaseline = dirtyFingerprint()
            if let parsedURL {
                var imported = draft
                imported.apply(parsedURL, traits: traits, policy: .newConnection)
                draft = ConnectionEditorEngine.normalized(imported, traits)
            }
        case .edit(let id):
            isLibraryUnreadable = storage.isLibraryUnreadable
            guard let record = storage.loadConnection(id: id) else {
                isRecordMissing = !isLibraryUnreadable
                baseline = draft
                refreshDerivedState()
                return
            }
            traits = ConnectionTypeTraits.live(for: record.type, pluginManager: services.pluginManager)
            originalTraits = traits
            context.originalType = record.type
            context.savedName = record.name
            context.participatesInSync = record.participatesInSync
            var secrets = DraftSecrets()
            let reads = storage.recordingSecretReads {
                secrets = readSecrets(of: record)
            }
            // One that landed during the read may belong to another destination than the record shows: none is shown.
            if let reading, DialedSecrets.landed(since: reading, storage: storage) {
                secrets = .none
            }
            unreadableSecretKeys = reads.unreadable
            loadedSecrets = reads.loaded
            draft = ConnectionDraft.loaded(from: record, secrets: secrets, traits: traits)
            if let reading {
                let ssh: [SecretWritePlan.Item] = [.sshPassword, .sshKeyPassphrase, .totpSecret]
                // A plain-text copy an unfinished Keychain migration left is part of the record Test dials, and Save
                // moves it to the Keychain: no item was read for it.
                let plaintext = traits.declaredSecureFieldIds.filter { fieldId in
                    let copy = record.additionalFields[fieldId] ?? ""
                    return !copy.isEmpty && secrets.pluginSecureFields[fieldId] == copy
                }.map { SecretWritePlan.Item.pluginField($0) }
                var linked = false
                if case .profile = record.sshTunnelMode { linked = true }
                noteSecretsRead(checkedSecretItems.filter { !ssh.contains($0) && !plaintext.contains($0) }, at: reading)
                noteSecretsRead(ssh, at: reading, fromConnection: !linked)
            }
            baseline = draft
            loadedRecord = record
            baselineEdits = ConnectionEditorEngine.edits(draft, traits, originalTraits: originalTraits, context)
            dirtyBaseline = dirtyFingerprint()
        case .editTeamCopy(let target):
            loadTeamCopy(target)
        }
        refreshDerivedState()
        loadSSHConfigEntries()
    }

    func readSecrets(of record: DatabaseConnection) -> DraftSecrets {
        let id = record.id
        var secrets = DraftSecrets()
        secrets.passwordState = storage.passwordState(for: id)
        secrets.password = storage.loadPassword(for: id)
        if case .profile(let profileId, _) = record.sshTunnelMode {
            // Shown so a switch to Inline Configuration carries them; the connection's own namespace stays as it is.
            let profiles = services.sshProfileStorage
            secrets.sshPassword = profiles.loadSSHPassword(for: profileId)
            secrets.sshKeyPassphrase = profiles.loadKeyPassphrase(for: profileId)
            secrets.totpSecret = profiles.loadTOTPSecret(for: profileId)
        } else {
            secrets.sshPasswordState = storage.sshPasswordState(for: id)
            secrets.sshKeyPassphraseState = storage.keyPassphraseState(for: id)
            secrets.sshPassword = storage.loadSSHPassword(for: id)
            secrets.sshKeyPassphrase = storage.loadKeyPassphrase(for: id)
            secrets.totpSecret = storage.loadTOTPSecret(for: id)
        }
        secrets.sslClientKeyPassphrase = storage.loadSSLClientKeyPassphrase(for: id)
        secrets.cloudflareTokenId = storage.loadCloudflareTokenId(for: id)
        secrets.cloudflareTokenSecret = storage.loadCloudflareTokenSecret(for: id)
        secrets.cloudSQLServiceAccountKey = storage.loadCloudSQLProxyServiceAccountKey(for: id)
        secrets.socksPassword = storage.loadSOCKSProxyPassword(for: id)
        for fieldId in traits.declaredSecureFieldIds {
            var value: String?
            let reads = storage.recordingSecretReads {
                value = storage.loadPluginSecureField(fieldId: fieldId, for: id)
            }
            // A stored item wins over a plain-text copy an unfinished Keychain migration left, as the migration rules.
            if (value ?? "").isEmpty, reads.unreadable.isEmpty,
               let plaintext = record.additionalFields[fieldId], !plaintext.isEmpty {
                secrets.pluginSecureFields[fieldId] = plaintext
            } else if let value {
                secrets.pluginSecureFields[fieldId] = value
            }
        }
        return secrets
    }

    // The secrets a connect reads through `DialedSecrets`. The rest have no sealed destination and stay with their
    // record wherever it goes (core ADR 0114).
    var checkedSecretItems: [SecretWritePlan.Item] {
        [.password, .sshPassword, .sshKeyPassphrase, .totpSecret, .sslClientKeyPassphrase]
            + traits.declaredSecureFieldIds.map { .pluginField($0) }
    }

    func noteSecretsRead(
        _ items: [SecretWritePlan.Item],
        at reading: DialedSecrets.Reading,
        fromConnection: Bool = true
    ) {
        for item in items {
            let read = !ConnectionEditorEngine.secretValue(item, in: draft).isEmpty
            secretReadings[item] = read ? SecretReading(reading: reading, fromConnection: fromConnection) : nil
        }
    }

    // A field the person changed holds their own value from then on, even when they type the read one again. A cleared
    // field's mark goes once it holds a value.
    func forgetSecretReadings(changedFrom old: ConnectionDraft, to new: ConnectionDraft) {
        for item in Array(secretReadings.keys)
        where ConnectionEditorEngine.secretValue(item, in: old) != ConnectionEditorEngine.secretValue(item, in: new) {
            secretReadings[item] = nil
        }
        let filled = context.clearedSecrets.filter { !ConnectionEditorEngine.secretValue($0, in: new).isEmpty }
        if !filled.isEmpty {
            context.clearedSecrets.subtract(filled)
        }
    }

    // A read secret that reads as missing leaves its field, which notes why, so a value Test and Save no longer use
    // never looks used. While the field stays empty it is no edit: the window has nothing more to save, and Save
    // deletes its item only when the record no longer uses it.
    func clearSecretsReadingAsMissing() {
        let missing = secretsReadingAsMissing()
        guard !missing.isEmpty else { return }
        var next = draft
        for item in missing {
            ConnectionEditorEngine.setSecretValue(item, to: "", in: &next)
        }
        // A snapshot taken before holds the read values, which no reading would stop once Undo restored them.
        if var pending = pendingPastedURL {
            for item in missing {
                ConnectionEditorEngine.setSecretValue(item, to: "", in: &pending.snapshot)
            }
            pendingPastedURL = pending
        }
        undoManager?.removeAllActions(withTarget: self)
        context.clearedSecrets.formUnion(missing)
        commit(next)
    }

    // A secret read here reads as missing once the library points its connection elsewhere than it did at the read,
    // or one of its secrets landed since, as at connect: the person sees the old settings, and Test dials them over
    // the profiles as they stand now. A value the person typed is theirs and goes where the editor points.
    func secretsReadingAsMissing() -> Set<SecretWritePlan.Item> {
        Set(secretReadings.compactMap { item, read in
            DialedSecrets.holds(read.reading, storage: storage) ? nil : item
        })
    }

    // A profile the person edited or deleted in this window moved the connection on their word, so what the form
    // shows goes where they pointed it, unless a secret landed in the meantime.
    func renewSecretReadings() {
        guard !isNew, teamCopy == nil else { return }
        let reading = DialedSecrets.reading(for: connectionId, storage: storage)
        for (item, read) in secretReadings where !DialedSecrets.landed(since: read.reading, storage: storage) {
            secretReadings[item]?.reading = reading
        }
    }

    func makeContext() -> EditorContext {
        var context = EditorContext()
        context.isNew = isNew
        context.originalType = self.context.originalType
        context.savedName = self.context.savedName
        context.participatesInSync = self.context.participatesInSync
        context.aiEnabled = services.appSettings.ai.enabled
        context.syncProvider = services.appSettings.sync.provider
        context.managedSafeModeMinimum = ManagedPolicyResolver.minimumSafeModeLevel(policy: managedPolicy)
        let credentialStorage = services.credentialProfileStorage
        context.credentialProfiles = credentialStorage.loadProfiles()
        context.credentialProfilesLoadFailed = credentialStorage.lastLoadFailed
        let sshStorage = services.sshProfileStorage
        context.sshProfiles = sshStorage.loadProfiles()
        context.sshProfilesLoadFailed = sshStorage.lastLoadFailed
        context.sshConfigEntries = self.context.sshConfigEntries
        context.clearedSecrets = self.context.clearedSecrets
        return context
    }

    // Every change to the library or its profiles comes through here. The profile sheet's own save moves the
    // connection on the person's word, so its readings are renewed before the check, once the sheet is done.
    func refreshContext() {
        context = makeContext()
        refreshDerivedState()
        if sshProfileSheet == nil {
            clearSecretsReadingAsMissing()
        }
    }

    // The config parse runs off the main thread; the matching host is picked once the entries arrive.
    func loadSSHConfigEntries() {
        Task { [weak self] in
            let entries = await Task.detached { SSHConfigParser.parse() }.value
            guard let self, !self.isClosing else { return }
            self.context.sshConfigEntries = entries
            if self.draft.ssh.selectedConfigHost.isEmpty, let match = entries.first(where: { $0.host == self.draft.ssh.host }) {
                var next = self.draft
                next.ssh.selectedConfigHost = match.host
                self.baseline.ssh.selectedConfigHost = match.host
                self.commit(next)
            } else {
                self.refreshDerivedState()
            }
        }
    }

    // MARK: - Listeners

    // Owned here, not by a view: a facet that is not on screen still needs every one of these.
    func subscribe() {
        NotificationCenter.default.publisher(for: .credentialProfilesDidChange)
            .sink { [weak self] _ in
                MainActor.assumeIsolated { self?.credentialProfilesDidChange() }
            }
            .store(in: &cancellables)
        NotificationCenter.default.publisher(for: .sshProfilesDidChange)
            .sink { [weak self] _ in
                MainActor.assumeIsolated { self?.sshProfilesDidChange() }
            }
            .store(in: &cancellables)
        services.appEvents.connectionUpdated
            .sink { [weak self] id in
                MainActor.assumeIsolated { self?.connectionDidUpdate(id) }
            }
            .store(in: &cancellables)
        cloudSQLProxyDownload.$phase
            .sink { [weak self] phase in
                MainActor.assumeIsolated { self?.cloudSQLProxyDownloadDidChange(phase) }
            }
            .store(in: &cancellables)
        services.appSettings.aiSlice.publisher.map(\.enabled).removeDuplicates()
            .combineLatest(services.appSettings.syncSlice.publisher.map(\.provider).removeDuplicates())
            .dropFirst()
            .sink { [weak self] aiEnabled, syncProvider in
                MainActor.assumeIsolated {
                    guard let self else { return }
                    self.context.aiEnabled = aiEnabled
                    self.context.syncProvider = syncProvider
                    self.refreshDerivedState()
                }
            }
            .store(in: &cancellables)
    }

    // Storage has already handed a dead profile's credentials to the connection inline, so keeping the id would undo that.
    func credentialProfilesDidChange() {
        refreshContext()
        guard !context.credentialProfilesLoadFailed,
              let profileId = draft.credentials.mode.profileId,
              context.credentialProfile(profileId) == nil
        else { return }
        var next = draft
        next.credentials.mode = .inline
        var reading: DialedSecrets.Reading?
        if !isNew, let refreshed = storage.loadConnection(id: connectionId) {
            reading = DialedSecrets.reading(for: connectionId, storage: storage)
            let reads = storage.recordingSecretReads {
                next.credentials.username = refreshed.username
                next.credentials.promptsForPassword = refreshed.promptForPassword
                next.credentials.passwordSource = refreshed.passwordSource
                next.credentials.storedPasswordState = storage.passwordState(for: refreshed.id)
                next.credentials.password = storage.loadPassword(for: refreshed.id) ?? ""
            }
            if traits.field(ConnectionEditorEngine.pgpassFieldId) != nil {
                next.fieldValues[ConnectionEditorEngine.pgpassFieldId] = refreshed.usePgpass ? "true" : "false"
            }
            unreadableSecretKeys.formUnion(reads.unreadable)
            loadedSecrets.merge(reads.loaded) { _, fresh in fresh }
            // Test builds on the loaded record, and the edits never carry the source, so it takes the same hand-over.
            loadedRecord?.takeSignIn(from: refreshed)
        }
        commit(next)
        if let reading {
            noteSecretsRead([.password], at: reading)
        }
    }

    // Storage turns a deleted profile's links inline with its secrets: adopt that. A profile never on this Mac stays linked.
    func sshProfilesDidChange() {
        refreshContext()
        guard !context.sshProfilesLoadFailed,
              let profileId = draft.ssh.profileId,
              context.sshProfile(profileId) == nil,
              !isNew,
              let refreshed = storage.loadConnection(id: connectionId),
              !refreshed.isLinked(toSSHProfile: profileId),
              case .inline(let config) = refreshed.sshTunnelMode
        else { return }
        var next = draft
        next.ssh.profileId = nil
        next.ssh.profileSnapshot = nil
        next.ssh.populateFields(from: config, configEntries: context.sshConfigEntries)
        let reading = DialedSecrets.reading(for: connectionId, storage: storage)
        let reads = storage.recordingSecretReads {
            next.ssh.storedPasswordState = storage.sshPasswordState(for: connectionId)
            next.ssh.storedKeyPassphraseState = storage.keyPassphraseState(for: connectionId)
            next.ssh.adoptKeychainSecrets(
                password: storage.loadSSHPassword(for: connectionId),
                keyPassphrase: storage.loadKeyPassphrase(for: connectionId),
                totpSecret: storage.loadTOTPSecret(for: connectionId)
            )
        }
        unreadableSecretKeys.formUnion(reads.unreadable)
        loadedSecrets.merge(reads.loaded) { _, fresh in fresh }
        commit(next)
        noteSecretsRead([.sshPassword, .sshKeyPassphrase, .totpSecret], at: reading)
    }

    // The baseline stays where load put it: moving it would make every untouched field look edited and revert the change.
    func connectionDidUpdate(_ id: UUID?) {
        // A team's copy is never in the library, so the library's changes say nothing about it.
        guard !isClosing, !isNew, teamCopy == nil, id == nil || id == connectionId else { return }
        if !storage.isLibraryUnreadable, storage.loadConnection(id: connectionId) == nil {
            isRecordMissing = true
            cancelTest()
        }
        refreshContext()
    }

    // MARK: - Detection

    // Runs when the transport is picked, for a new connection as much as a stored one.
    func startBinaryDetectionIfNeeded() {
        if draft.transport == .cloudflare, cloudflaredDetection == .notChecked {
            detectCloudflared()
        }
        if draft.transport == .cloudSQLProxy, cloudSQLProxyDetection == .notChecked {
            detectCloudSQLProxy()
        }
    }

    func detectCloudflared() {
        cloudflaredDetection = .checking
        Task { [weak self] in
            let path = await Task.detached { CLIExecutableFinder.findExecutable("cloudflared") }.value
            self?.cloudflaredDetection = path.map(BinaryDetection.found) ?? .notFound
        }
    }

    func detectCloudSQLProxy() {
        cloudSQLProxyDetection = .checking
        let binaryManager = cloudSQLProxyDownload.binaryManager
        Task { [weak self] in
            let found = await Task.detached { CLIExecutableFinder.findExecutable("cloud-sql-proxy") }.value
            var path = found
            if path == nil, await binaryManager.installedBinaryIsCurrent() {
                path = binaryManager.binaryExecutablePath
            }
            self?.cloudSQLProxyDetection = path.map(BinaryDetection.found) ?? .notFound
        }
    }

    // A connect or a Test can download the binary too, so this follows the shared download.
    func cloudSQLProxyDownloadDidChange(_ phase: CloudSQLProxyDownload.Phase) {
        cloudSQLProxyDownloadPhase = phase
        if phase == .idle, wasDownloadingCloudSQLProxy {
            detectCloudSQLProxy()
        }
        wasDownloadingCloudSQLProxy = phase.isDownloading
    }

    func downloadCloudSQLProxy() {
        cloudSQLProxyDownload.start()
    }

    func cancelCloudSQLProxyDownload() {
        cloudSQLProxyDownload.cancel()
    }

    // MARK: - pgpass

    func refreshPgpassStatus() {
        guard ConnectionEditorEngine.usesPgpass(draft, traits) else {
            pgpassLookup = nil
            if pgpassStatus != .notChecked {
                pgpassStatus = .notChecked
            }
            return
        }
        let lookup = currentPgpassLookup()
        guard lookup != pgpassLookup else { return }
        pgpassLookup = lookup
        pgpassStatus = PgpassStatus.check(
            host: lookup.host,
            port: lookup.port,
            database: lookup.database,
            username: lookup.username
        )
    }

    private func currentPgpassLookup() -> PgpassLookup {
        let host: String
        let port: Int
        if traits.localSocketIsDirectory, let socket = ConnectionEditorEngine.localSocketEndpoint(draft, traits) {
            host = PostgreSQLLocalSocket.pgpassHost(forHost: socket.path)
            port = socket.port
        } else {
            host = PostgreSQLLocalSocket.pgpassHost(forHost: ConnectionEditorEngine.resolvedHost(draft, traits))
            port = ConnectionEditorEngine.resolvedPort(draft, traits)
        }
        return PgpassLookup(
            host: host,
            port: port,
            database: draft.database,
            username: PgpassReader.effectiveUsername(draft.credentials.username.trimmingCharacters(in: .whitespaces))
        )
    }
}

private extension DatabaseConnection {
    // What CredentialProfileStorage.unlinkConnections writes onto a connection whose profile is deleted.
    mutating func takeSignIn(from other: DatabaseConnection) {
        credentialMode = other.credentialMode
        username = other.username
        passwordSource = other.passwordSource
        for key in ["promptForPassword", ConnectionEditorEngine.pgpassFieldId] {
            additionalFields[key] = other.additionalFields[key]
        }
    }
}

// A secret a read put in the draft, until the person changes the field.
struct SecretReading {
    var reading: DialedSecrets.Reading
    // False for an SSH secret read from the linked profile's item, which a switch to Inline carries to the connection's.
    let fromConnection: Bool
}
