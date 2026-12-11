//
//  StructurePrivilegeRowTests.swift
//  TableProTests
//

import Foundation
@testable import TablePro
import TableProPluginKit
import Testing

struct StructurePrivilegeRowTests {
    private let privileges = [
        PluginTablePrivilege(grantee: "alice", grantor: "alice", privilege: "SELECT", isGrantable: true,
                             principal: PluginPrincipalRef(name: "alice")),
        PluginTablePrivilege(grantee: "alice", grantor: "alice", privilege: "INSERT", isGrantable: true,
                             principal: PluginPrincipalRef(name: "alice")),
        PluginTablePrivilege(grantee: nil, grantor: "alice", privilege: "SELECT"),
        PluginTablePrivilege(grantee: "bob", grantor: "carol", privilege: "SELECT", principal: PluginPrincipalRef(name: "bob")),
        PluginTablePrivilege(grantee: "bob", grantor: "alice", privilege: "UPDATE", column: "note",
                             principal: PluginPrincipalRef(name: "bob"))
    ]

    @Test("One row per grantee, grantor and column, in the order the catalog lists them")
    func groupsByGranteeGrantorAndColumn() {
        let rows = StructurePrivilegeRow.rows(from: privileges)
        #expect(rows.map(\.granteeName) == ["alice", "PUBLIC", "bob", "bob"])
        #expect(rows[0].privileges == ["SELECT", "INSERT"])
        #expect(rows[0].grantable == ["SELECT", "INSERT"])
        #expect(rows[1].principal == nil)
        #expect(rows[2].grantor == "carol")
        #expect(rows[3].column == "note")
    }

    @Test("The Column column shows only when a grant names a column")
    func columnShowsOnlyForColumnGrants() {
        let rows = StructurePrivilegeRow.rows(from: privileges)
        #expect(StructurePrivilegeColumns.values(for: rows[0], showsColumn: false) == ["alice", "Select, Insert", "Select, Insert", "alice"])
        #expect(StructurePrivilegeColumns.values(for: rows[3], showsColumn: true) == ["bob", "note", "Update", "", "alice"])
        #expect(StructurePrivilegeColumns.titles(showsColumn: true).count == 5)
    }
}
