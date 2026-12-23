//
//  PrincipalListPaneTests.swift
//  TableProTests
//

import TableProPluginKit
import Testing

@testable import TablePro

@MainActor
struct PrincipalListPaneTests {
    @Test("Copy Names takes every selected row, one a line, in the order of the list")
    func copiesSelectedNamesInListOrder() {
        let rows = ["carol", "alice", "bob", "dave"].map {
            PrincipalRow(info: PluginPrincipalInfo(ref: PluginPrincipalRef(name: $0)), stage: .unchanged)
        }
        let selected = Set(["dave", "carol", "bob"].map { PluginPrincipalRef(name: $0) })

        #expect(PrincipalListPane.names(of: selected, in: rows) == "carol\nbob\ndave")
    }
}
