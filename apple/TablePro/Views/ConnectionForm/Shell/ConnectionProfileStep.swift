//
//  ConnectionProfileStep.swift
//  TablePro
//

import SwiftUI

// What a profile editor asks for when it is a page of the connection editor's sheet instead of a sheet of its own.
// Saving and deleting reach the page's owner through `onSave` and `onDelete`, which end the page.
struct ProfileEditorPage {
    let goBack: @MainActor () -> Void
    let onChangesUpdate: @MainActor (Bool) -> Void
}

// New Profile, Edit Profile and Save These as a Profile as a page of the editor's sheet. The store is read once, when
// the page opens: what the form holds then is what a saved profile starts from.
struct ConnectionProfileStep: View {
    let page: ConnectionEditorStore.ProfilePage
    let store: ConnectionEditorStore
    let host: ProfileEditorPage

    var body: some View {
        switch page {
        case .newSSH:
            SSHProfileEditorView(existingProfile: nil, onSave: { store.didSaveSSHProfile($0) }, page: host)
        case .editSSH(let profile):
            SSHProfileEditorView(
                existingProfile: profile,
                onSave: { store.didSaveSSHProfile($0) },
                onDelete: { store.didDeleteSSHProfile() },
                page: host
            )
        case .saveSSH(let profile):
            SSHProfileEditorView(
                existingProfile: profile,
                initialPassword: store.draft.ssh.password,
                initialKeyPassphrase: store.draft.ssh.keyPassphrase,
                initialTOTPSecret: store.draft.ssh.totpSecret,
                onSave: { store.didSaveSSHProfile($0) },
                page: host
            )
        case .newCredential:
            CredentialProfileEditorSheet(
                existingProfile: nil,
                initialDatabaseType: store.draft.type,
                onSave: { store.didSaveCredentialProfile($0) },
                page: host
            )
        case .editCredential(let profile):
            CredentialProfileEditorSheet(
                existingProfile: profile,
                initialDatabaseType: store.draft.type,
                onSave: { store.didSaveCredentialProfile($0) },
                onDelete: { store.didDeleteCredentialProfile() },
                page: host
            )
        case .saveCredential(let profile):
            CredentialProfileEditorSheet(
                existingProfile: profile,
                initialPassword: store.draft.credentials.password,
                initialDatabaseType: store.draft.type,
                onSave: { store.didSaveCredentialProfile($0) },
                page: host
            )
        }
    }
}

extension View {
    // A sheet of its own sizes itself; a page fills the connection editor's sheet, however short its window makes it.
    @ViewBuilder
    func profileEditorSize(isPage: Bool) -> some View {
        if isPage {
            frame(maxWidth: .infinity, maxHeight: .infinity)
        } else {
            frame(minWidth: 520, idealWidth: 520, minHeight: 440, idealHeight: 560)
        }
    }
}
