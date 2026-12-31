//
//  WelcomeListStateTests.swift
//  TableProTests
//

import Foundation
import Testing

@testable import TablePro

struct WelcomeListStateTests {
    private func input(
        libraryUnreadable: Bool = false,
        hasAnyConnection: Bool = true,
        hasVisibleContent: Bool = false,
        searchText: String = "",
        isTagFiltered: Bool = false,
        activeProjectName: String? = nil
    ) -> WelcomeListState.Input {
        WelcomeListState.Input(
            libraryUnreadable: libraryUnreadable,
            hasAnyConnection: hasAnyConnection,
            hasVisibleContent: hasVisibleContent,
            searchText: searchText,
            isTagFiltered: isTagFiltered,
            activeProjectName: activeProjectName
        )
    }

    @Test("A project with nothing in it has its own empty state, never the first run")
    func emptyProject() {
        #expect(WelcomeListState.resolve(input(activeProjectName: "Acme")) == .emptyProject("Acme"))
        #expect(
            WelcomeListState.resolve(input(hasAnyConnection: false, activeProjectName: "Acme")) == .emptyProject("Acme")
        )
    }

    @Test("A search miss inside a project names the project, ahead of a filter miss")
    func projectSearchMiss() {
        #expect(
            WelcomeListState.resolve(input(searchText: "prod", isTagFiltered: true, activeProjectName: "Acme"))
                == .noProjectSearchMatch("prod", project: "Acme")
        )
        #expect(WelcomeListState.resolve(input(isTagFiltered: true, activeProjectName: "Acme")) == .noFilterMatch)
    }

    @Test("A project with something to show is the list")
    func projectContent() {
        #expect(WelcomeListState.resolve(input(hasVisibleContent: true, activeProjectName: "Acme")) == .content)
    }

    @Test("Anything visible is the list, whatever narrows it")
    func contentWins() {
        #expect(
            WelcomeListState.resolve(input(hasVisibleContent: true, searchText: "prod", isTagFiltered: true))
                == .content
        )
    }

    @Test("A library that did not read is never the first run, even with linked or team rows showing")
    func unreadableLibraryWins() {
        #expect(WelcomeListState.resolve(input(libraryUnreadable: true, hasAnyConnection: false)) == .unreadable)
        #expect(WelcomeListState.resolve(input(libraryUnreadable: true, hasVisibleContent: true)) == .unreadable)
        #expect(WelcomeListState.resolve(input(libraryUnreadable: true, activeProjectName: "Acme")) == .unreadable)
    }

    @Test("No connection at all is the first run, whatever the search holds")
    func noConnectionIsTheFirstRun() {
        #expect(WelcomeListState.resolve(input(hasAnyConnection: false)) == .firstRun)
        #expect(WelcomeListState.resolve(input(hasAnyConnection: false, searchText: "prod")) == .firstRun)
    }

    @Test("A search that hides every connection is a search miss")
    func searchMiss() {
        #expect(WelcomeListState.resolve(input(searchText: "prod")) == .noSearchMatch("prod"))
    }

    @Test("A tag filter that hides every connection is a filter miss, not the first run")
    func filterMiss() {
        #expect(WelcomeListState.resolve(input(isTagFiltered: true)) == .noFilterMatch)
    }

    @Test("A search miss is named before a filter miss")
    func searchMissWinsOverFilterMiss() {
        #expect(WelcomeListState.resolve(input(searchText: "prod", isTagFiltered: true)) == .noSearchMatch("prod"))
    }

    @Test("An empty vault has its own state, whatever the project, and a search miss in it names the vault")
    func emptyVault() {
        let vault = TeamLibraryVault(id: "v1", teamID: "t1", name: "Production", title: "Production", canWrite: false)
        func state(searching text: String = "") -> WelcomeListState {
            WelcomeListState.resolve(WelcomeListState.Input(
                hasAnyConnection: true, hasVisibleContent: false, searchText: text, isTagFiltered: false,
                activeProjectName: "Acme", activeVault: vault
            ))
        }
        #expect(state() == .emptyVault("Production", canWrite: false))
        #expect(state(searching: "x") == .noProjectSearchMatch("x", project: "Production"))
    }
}
