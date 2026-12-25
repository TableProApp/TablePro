import Foundation
import os
import TableProPluginKit

extension UsersRolesViewModel {
    // MARK: - Principals

    func createPrincipal(_ definition: PluginPrincipalDefinition) {
        changeManager.stageCreate(definition)
        selection = definition.ref
        selectedRefs = [definition.ref]
    }

    func setPassword(_ password: String, for ref: PluginPrincipalRef) {
        changeManager.stageSetPassword(password, for: ref)
    }

    func stageAttributes(_ definition: PluginPrincipalDefinition, for ref: PluginPrincipalRef) {
        changeManager.stageAlter(definition, for: ref)
    }

    func copyPrivileges(from source: PluginPrincipalRef, to target: PluginPrincipalRef) {
        changeManager.copyGrants(from: source, to: target)
    }

    // MARK: - Grants

    func setGranted(_ isGranted: Bool, privilege: String) {
        guard let principal = selection, !selectedScopes.isEmpty, !isMixedScopeSelection else { return }

        changeManager.setGranted(
            isGranted,
            privileges: [privilege],
            scopes: Array(selectedScopes),
            for: principal,
            actionName: grantActionName(isGranted: isGranted, privileges: [privilege])
        )
    }

    func setGranted(_ isGranted: Bool, section: PrivilegeSection) {
        setGranted(isGranted, privileges: section.rows.compactMap(\.descriptor).map(\.name))
    }

    // One manager call, so a bulk action is a single undo group.
    func setGranted(_ isGranted: Bool, privileges: [String]) {
        guard let principal = selection,
              !selectedScopes.isEmpty,
              !isMixedScopeSelection,
              !privileges.isEmpty else { return }

        changeManager.setGranted(
            isGranted,
            privileges: privileges,
            scopes: Array(selectedScopes),
            for: principal,
            actionName: grantActionName(isGranted: isGranted, privileges: privileges)
        )
    }

    func grantState(for privilege: String) -> TristateCheckbox.State {
        guard let principal = selection, !selectedScopes.isEmpty else { return .unchecked }

        let granted = selectedScopes.count {
            changeManager.isGranted(privilege, scope: $0, for: principal)
        }
        if granted == 0 { return .unchecked }
        if granted == selectedScopes.count { return .checked }
        return .mixed
    }

    func sectionState(_ section: PrivilegeSection) -> TristateCheckbox.State {
        let states = section.rows.compactMap(\.descriptor).map { grantState(for: $0.name) }
        guard !states.isEmpty else { return .unchecked }
        if states.allSatisfy({ $0 == .checked }) { return .checked }
        if states.allSatisfy({ $0 == .unchecked }) { return .unchecked }
        return .mixed
    }

    func effectiveness(for privilege: String) -> PrivilegeEffectiveness {
        guard let principal = selection, let scope = singleSelectedScope else { return .notEffective }
        return changeManager.effectiveness(privilege: privilege, scope: scope, for: principal)
    }

    func isGrantable(_ privilege: String) -> Bool {
        guard let principal = selection, let scope = singleSelectedScope else { return false }
        return changeManager.isGrantable(privilege, scope: scope, for: principal)
    }

    private func grantActionName(isGranted: Bool, privileges: [String]) -> String {
        let scopeName = singleSelectedScope?.displayPath
            ?? String.localizedStringWithFormat(String(localized: "%lld objects"), selectedScopes.count)
        let privilegeName = privileges.count == 1
            ? privileges[0]
            : String.localizedStringWithFormat(String(localized: "%lld privileges"), privileges.count)

        return isGranted
            ? String(format: String(localized: "Grant %1$@ on %2$@"), privilegeName, scopeName)
            : String(format: String(localized: "Revoke %1$@ on %2$@"), privilegeName, scopeName)
    }

    // MARK: - Scope tree

    func expand(_ node: PrivilegeNode) async {
        do {
            try await privilegeTree.expand(node)
        } catch {
            Self.logger.error("Failed to expand scope: \(error.localizedDescription)")
        }
    }

    func applyScopeMode() {
        switch scopeMode {
        case .all:
            privilegeTree.rebuildHierarchy()
        case .granted:
            guard let principal = selection else {
                privilegeTree.showGrantedOnly(scopes: [])
                return
            }
            privilegeTree.showGrantedOnly(
                scopes: changeManager.grantedScopeClosure(for: principal)
            )
        }
    }

    func searchScopes() {
        scopeSearchTask?.cancel()

        let query = scopeFilter.trimmingCharacters(in: .whitespaces)
        guard !query.isEmpty else {
            applyScopeMode()
            return
        }
        guard capabilities.scopeSearch, let loader else { return }

        scopeSearchTask = Task {
            try? await Task.sleep(for: .milliseconds(250))
            guard !Task.isCancelled else { return }

            do {
                let scopes = try await loader.searchScopes(
                    matching: query,
                    limit: Self.scopeSearchLimit
                )
                guard !Task.isCancelled else { return }
                privilegeTree.showSearchResults(scopes)
            } catch {
                guard !Task.isCancelled else { return }
                report(error, context: "search objects")
            }
        }
    }

    // MARK: - Drop

    // A drop staged while a review is read would be left out of it, and a Save that succeeds clears what is staged.
    var canStartDrop: Bool {
        !isResolvingDrop && !isPreparingReview && !isReviewOpen
    }

    func requestDrop(_ refs: Set<PluginPrincipalRef>) async {
        guard canStartDrop else { return }
        let targets = principalRows
            .filter { refs.contains($0.ref) && $0.stage != .created }
            .map(\.info)

        for row in principalRows where refs.contains(row.ref) && row.stage == .created {
            changeManager.unstageCreate(row.ref)
        }
        guard !targets.isEmpty else { return }

        guard capabilities.ownedObjectReassignment, let loader else {
            targets.forEach { changeManager.stageDrop($0.ref, options: PluginPrincipalDropOptions()) }
            return
        }

        isResolvingDrop = true
        defer { isResolvingDrop = false }

        var owning: [PluginPrincipalInfo] = []
        for target in targets {
            do {
                let owns = try await loader.ownsObjects(target.ref)
                // A list read in another place came in during the read, and its accounts are not these.
                guard self.loader?.scope == loader.scope else { return }
                if owns {
                    owning.append(target)
                } else {
                    changeManager.stageDrop(target.ref, options: PluginPrincipalDropOptions())
                }
            } catch {
                report(error, context: "check owned objects")
                return
            }
        }
        guard !owning.isEmpty else { return }

        let owningRefs = Set(owning.map(\.ref))
        let candidates = changeManager.principals
            .map(\.ref)
            .filter { !owningRefs.contains($0) }
            .sorted { $0.name < $1.name }

        activeSheet = .drop(
            PrincipalDropPrompt(principals: owning, reassignCandidates: candidates)
        )
    }

    func confirmDrop(_ prompt: PrincipalDropPrompt, disposition: PrincipalDropPrompt.Disposition) {
        let options = PrincipalDropPrompt.dropOptions(for: disposition)
        prompt.principals.forEach { changeManager.stageDrop($0.ref, options: options) }
        activeSheet = nil
    }

    func undoStagedDrop(_ ref: PluginPrincipalRef) {
        changeManager.unstageDrop(ref)
    }

    // MARK: - Undo

    func undo() {
        changeManager.undoManager.undo()
    }

    func redo() {
        changeManager.undoManager.redo()
    }

    var canUndo: Bool { changeManager.undoManager.canUndo }
    var canRedo: Bool { changeManager.undoManager.canRedo }
    var undoMenuTitle: String { changeManager.undoManager.undoMenuItemTitle }
    var redoMenuTitle: String { changeManager.undoManager.redoMenuItemTitle }

    // MARK: - Apply

    var isReviewOpen: Bool {
        if case .review = activeSheet { return true }
        return false
    }

    // The one copy of a secret the server never gives out again, so nothing else closes the sheet that shows it.
    var showsIssuedSecrets: Bool {
        if case .issuedSecrets = activeSheet { return true }
        return false
    }

    func requestApply() async {
        guard hasChanges, !isPreparingReview, !isResolvingDrop else { return }
        guard databaseManager.principalDriver(for: connectionId) != nil else {
            actionError = String(
                localized: "This connection does not support user and role management."
            )
            return
        }

        isPreparingReview = true
        defer { isPreparingReview = false }
        let failure: String?
        do {
            try await prepareReview()
            failure = nil
        } catch let error as PrincipalReviewOutdatedError {
            review = .empty
            failure = error.localizedDescription
        } catch {
            report(error, context: "generate SQL")
            return
        }
        // Reading the server takes a moment, and the changes can be discarded or another sheet opened in it.
        guard hasChanges else {
            if reviewNotice != nil {
                actionError = String(
                    localized: """
                        Users and roles changed on the server since the list was read. The list was read again, and \
                        none of the staged changes are left to apply.
                        """
                )
            }
            return
        }
        guard activeSheet == nil else { return }

        applyFailure = failure
        activeSheet = .review
    }

    // Repeats for a change staged, or a list or baseline reloaded, while the server was read. A missing baseline is
    // loaded only once the rest matched, since loading one rebases the work staged on it. A list that changed on the
    // server is read again and the staged work rebased on it, as Refresh does, a few times before giving up.
    private func prepareReview() async throws {
        reviewNotice = nil
        var rebases = 0
        while true {
            let expected = changeManager.loadedBaseline
            let unloaded = changeManager.unloadedGrantees
            let read: (driver: any PluginDatabaseDriver & PluginPrincipalManagement, grants: [PluginPrincipalRef: [PluginGrantInfo]])
            do {
                read = try await databaseManager.checkPrincipalState(
                    expected,
                    readingGrantsOf: unloaded,
                    connectionId: connectionId
                )
            } catch let error as PrincipalReviewOutdatedError {
                guard rebases < Self.reviewRebaseLimit else { throw error }
                rebases += 1
                try await rebaseOnServer()
                continue
            }
            guard changeManager.loadedBaseline == expected, changeManager.unloadedGrantees == unloaded else { continue }

            for (ref, grants) in read.grants {
                changeManager.loadGrants(grants, for: ref)
            }
            let changes = changeManager.pendingChanges()
            review = try PrincipalStatementGenerator(driver: read.driver)
                .review(changes: changes, baseline: changeManager.baseline(for: changes))
            reviewedRevision = changeManager.revision
            if rebases > 0 {
                reviewNotice = String(
                    localized: """
                        Users and roles changed on the server since the list was read. The list was read again, and \
                        these statements apply the staged changes to it.
                        """
                )
            }
            return
        }
    }

    // Refresh, kept in the place the review was asked in: a list from another place would clear the work instead.
    private func rebaseOnServer() async throws {
        guard let loader else { throw PrincipalReviewOutdatedError() }
        let snapshot = try await PrincipalListLoader.load(connectionId: connectionId, databaseManager: databaseManager)
        guard snapshot.scope == loader.scope else {
            throw PrincipalDatabaseMovedError(listed: loader.scope.database, found: snapshot.scope.database)
        }
        await commit(snapshot, loader: loader, databases: databases, connectedPrincipal: connectedPrincipal)
    }

    var lockoutWarning: String? {
        changeManager.selfImpact(connected: connectedPrincipal)
    }

    var reviewWarning: String? {
        let lines = [reviewNotice, lockoutWarning].compactMap { $0 }
        return lines.isEmpty ? nil : lines.joined(separator: "\n")
    }

    var editorScript: PrincipalStatementGenerator.EditorScript {
        review.editorScript
    }

    var openInEditorPasswordNotice: String? {
        guard editorScript.hidesPasswords else { return nil }
        return String(
            format: String(
                localized: """
                    Passwords are shown as %@. Save Changes sends the ones you typed. \
                    Fill them in if you copy the SQL or open it in the editor.
                    """
            ),
            PrincipalStatementGenerator.passwordPlaceholder
        )
    }

    var previewSQL: [String] {
        review.statements.map(\.sql)
    }

    var hasDestructiveStatements: Bool {
        review.statements.contains(where: \.isDestructive)
    }

    func executePendingChanges(gate: any ExecutionGate = ExecutionGateProvider.shared) async {
        guard !review.steps.isEmpty else { return }

        applyFailure = nil
        guard reviewedRevision == changeManager.revision else {
            review = .empty
            applyFailure = String(
                localized: "The staged changes changed after this review was made. Nothing was applied. Review them again."
            )
            return
        }
        do {
            let issued = try await databaseManager.executePrincipalChanges(
                review,
                databaseType: databaseType,
                connectionId: connectionId,
                gate: gate
            )
            activeSheet = issued.isEmpty ? nil : .issuedSecrets(issued, failure: nil)
            review.steps = []
            changeManager.discardChanges()
            // The reload is driven by AppCommands.refreshPrincipals, which executePrincipalChanges
            // posts on success. Reloading here as well would run the whole fetch twice.
        } catch let error where error is PrincipalReviewOutdatedError || error is PrincipalReviewUncheckedError
            || error is PrincipalDatabaseMovedError {
            // The staged work stays; a new review reads the server again.
            review = .empty
            applyFailure = error.localizedDescription
        } catch let error as PrincipalApplyError {
            guard error.mayHaveChangedServer else {
                applyFailure = error.report(listReadAgain: false)
                return
            }
            // What ran is on the server, and staging it again would run it twice: a password change among it.
            review = .empty
            changeManager.discardChanges()
            // On screen before the list is read again, which can take a while.
            if !error.issuedSecrets.isEmpty {
                activeSheet = .issuedSecrets(error.issuedSecrets, failure: error.reason)
            }
            let report: String
            if error.readsListAgain {
                await load(forceReload: true)
                report = error.report(listReadAgain: loadError == nil)
            } else {
                report = error.report(listReadAgain: false)
            }
            // A list read in another place, or the user, can close the review sheet, and the report must still be read.
            if showsIssuedSecrets {
                activeSheet = .issuedSecrets(error.issuedSecrets, failure: report)
            } else if isReviewOpen {
                applyFailure = report
            } else {
                actionError = report
            }
        } catch {
            applyFailure = GatedOperationFailure(error).message
        }
    }

    func discardChanges() {
        changeManager.discardChanges()
        review = .empty
        reviewNotice = nil
        applyFailure = nil
    }
}
