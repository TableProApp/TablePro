//
//  ConnectionEditorStore+TeamCopy.swift
//  TablePro
//

import Foundation
import TableProConnectionLibrary

// An owner's, admin's or editor's edit of a Team Library connection. The form shows the team's copy with what the
// team's envelopes opened to, and Save publishes the edit back to the team, never to this Mac's library.
internal struct TeamCopyTarget {
    let original: TeamLibraryConnection
    // Nil when the team's secrets could not be read.
    let secrets: [ConnectionSecretItem: String]?
    // The sign-in shown when the person chose Edit: Save publishes only under it.
    let destination: TeamLibraryDestination
}

// The copy and its secrets, read before the window opens, since the form loads in one pass.
@MainActor
internal final class TeamCopyEditStage {
    static let shared = TeamCopyEditStage()

    private var staged: [String: TeamCopyTarget] = [:]

    func stage(_ target: TeamCopyTarget) {
        staged[Self.key(target.original.teamID, target.original.id)] = target
    }

    func consume(teamID: String, itemID: String) -> TeamCopyTarget? {
        staged.removeValue(forKey: Self.key(teamID, itemID))
    }

    private static func key(_ teamID: String, _ itemID: String) -> String {
        "\(teamID)/\(itemID)"
    }
}

extension ConnectionEditorStore {
    func loadTeamCopy(_ target: TeamCopyTarget?) {
        guard let target else {
            isRecordMissing = true
            baseline = draft
            refreshDerivedState()
            return
        }
        let record = target.original.connection
        traits = ConnectionTypeTraits.live(for: record.type, pluginManager: services.pluginManager)
        originalTraits = traits
        context.originalType = record.type
        context.savedName = record.name
        var secrets = DraftSecrets()
        secrets.password = target.secrets?[.password]
        secrets.sshPassword = target.secrets?[.sshPassword]
        secrets.totpSecret = target.secrets?[.totpSecret]
        draft = ConnectionDraft.loaded(from: record, secrets: secrets, traits: traits)
        baseline = draft
        loadedRecord = record
        baselineEdits = ConnectionEditorEngine.edits(draft, traits, originalTraits: originalTraits, context)
        dirtyBaseline = dirtyFingerprint()
    }

    // The publish answers later, so the window stays until the team took the edit or said why not.
    func saveTeamCopy(_ target: TeamCopyTarget) -> Result<DatabaseConnection, ConnectionEditorSaveError> {
        if let issue = firstBlockingIssue {
            saveError = .invalid(issue)
            focus(on: issue)
            return .failure(.invalid(issue))
        }
        guard !isPublishingTeamCopy else { return .failure(.teamPublishInFlight) }
        let saving = ConnectionEditorEngine.normalized(draft, traits)
        let edits = ConnectionEditorEngine.edits(saving, traits, originalTraits: originalTraits, context)
        let since = baselineEdits
        let changed = changedTeamSecrets(of: saving)
        saveError = nil
        isPublishingTeamCopy = true
        let library = teamLibrary
        Task { [weak self] in
            guard let self else { return }
            // Onto the team's copy as it is now, so a field a teammate changed since the form opened stays theirs.
            let current = library.content.connection(rowID: target.original.connection.id) ?? target.original
            let record = enforcingInvariants(edits.applied(to: current.connection, since: since)).record
            let outcome: TeamLibraryPublishOutcome
            do throws(TeamLibraryPublishError) {
                outcome = .finished(try await library.publishConnectionEdit(
                    record,
                    of: target.original,
                    secretChanges: teamSecretChanges(for: record, current: current, changed: changed),
                    to: target.destination
                ))
            } catch {
                outcome = .failed(error)
            }
            finishTeamPublish(outcome, published: saving)
        }
        return .failure(.teamPublishInFlight)
    }

    // What the person changed of the secrets a team envelope carries; an emptied field clears that secret. A field left
    // alone is not here, whether the form could fill it or not.
    func changedTeamSecrets(of saving: ConnectionDraft) -> [ConnectionSecretItem: String] {
        var changed: [ConnectionSecretItem: String] = [:]
        if saving.credentials.password != baseline.credentials.password {
            changed[.password] = saving.credentials.password
        }
        if saving.ssh.password != baseline.ssh.password {
            changed[.sshPassword] = saving.ssh.password
        }
        if saving.ssh.totpSecret != baseline.ssh.totpSecret {
            changed[.totpSecret] = saving.ssh.totpSecret
        }
        return changed
    }

    // The secrets the edit names, an empty value clearing one. The core keeps the team's envelope of every other secret
    // and seals it again for a moved copy when it opens on this Mac, so a field the form could not fill never removes
    // the team's secret. A linked profile's secrets stand in for the form's, since the copy goes out with that
    // profile's values; one the profile does not hold is left as the team has it. A key file's passphrase stays on this
    // Mac.
    func teamSecretChanges(
        for record: DatabaseConnection,
        current: TeamLibraryConnection,
        changed: [ConnectionSecretItem: String]
    ) -> [ConnectionSecretItem: String] {
        let was = current.connection
        let moved = record.destination != was.destination
            || record.username != was.username
            || record.sshProfileId != was.sshProfileId
            || record.credentialMode != was.credentialMode
        guard moved || !changed.isEmpty else { return [:] }
        var changes = changed
        let stored = { (value: String?) in value.flatMap { $0.isEmpty ? nil : $0 } }
        if case .profile(let profileId, _) = record.sshTunnelMode {
            changes[.sshPassword] = stored(services.sshProfileStorage.loadSSHPassword(for: profileId))
            changes[.totpSecret] = stored(services.sshProfileStorage.loadTOTPSecret(for: profileId))
        }
        if let profileId = record.credentialMode.profileId {
            changes[.password] = stored(services.credentialProfileStorage.loadPassword(for: profileId))
        }
        return changes
    }

    // Edits typed while the publish ran were not in it, so the window stays with them unsaved.
    private func finishTeamPublish(_ outcome: TeamLibraryPublishOutcome, published: ConnectionDraft) {
        isPublishingTeamCopy = false
        switch outcome {
        case .failed(let error):
            saveError = .teamPublish(TeamLibraryPublishing.message(for: error).text)
        case .declined:
            return
        case .finished:
            if ConnectionEditorEngine.normalized(draft, traits) == published {
                hasUnsavedChanges = false
                isClosing = true
                dismissAction?()
            }
            TeamLibraryPublishing.present(outcome) {
                WelcomeRouter.shared.route(.resolveTeamLibraryConflicts)
            }
        }
    }
}
