import Foundation
import Testing

@testable import TableProDamengCore

struct DamengPrincipalQueriesTests {
    // MARK: - Queries

    @Test func dbaAccessReadsTheOwnerQualifiedDBAViews() {
        #expect(DamengPrincipalQueries.dbaProbe.sql.contains("FROM SYS.DBA_USERS"))
        #expect(DamengPrincipalQueries.users(access: .dba).sql.contains("ACCOUNT_STATUS FROM SYS.DBA_USERS"))
        #expect(DamengPrincipalQueries.roles(access: .dba).sql.contains("FROM SYS.DBA_ROLES"))
        #expect(DamengPrincipalQueries.roleGrants(access: .dba).sql.contains("FROM SYS.DBA_ROLE_PRIVS"))
        #expect(DamengPrincipalQueries.systemPrivilegeCatalog(access: .dba).sql.contains("FROM SYS.DBA_SYS_PRIVS"))
        #expect(DamengPrincipalQueries.systemPrivileges(grantee: "X", access: .dba).sql.contains("FROM SYS.DBA_SYS_PRIVS"))

        let objects = DamengPrincipalQueries.objectPrivileges(grantee: "X", access: .dba).sql
        #expect(objects.contains("FROM SYS.DBA_TAB_PRIVS p"))
        #expect(objects.contains("SELECT 1 FROM SYS.DBA_OBJECTS o"))
        #expect(DamengPrincipalQueries.columnPrivileges(grantee: "X", access: .dba).sql.contains("SELECT OWNER,"))
    }

    // DM 8.1 has no ROLE_ROLE_PRIVS or ROLE_SYS_PRIVS, which Oracle's session reads rely on.
    @Test func sessionAccessReadsOnlyViewsEveryAccountCanRead() {
        let queries = [
            DamengPrincipalQueries.users(access: .session),
            DamengPrincipalQueries.roles(access: .session),
            DamengPrincipalQueries.roleGrants(access: .session),
            DamengPrincipalQueries.systemPrivilegeCatalog(access: .session),
            DamengPrincipalQueries.systemPrivileges(grantee: "X", access: .session),
            DamengPrincipalQueries.objectPrivileges(grantee: "X", access: .session),
            DamengPrincipalQueries.columnPrivileges(grantee: "X", access: .session)
        ]

        let dbaReads = queries.filter { $0.sql.contains("DBA_") || $0.sql.contains("ROLE_ROLE_PRIVS") }

        #expect(dbaReads.isEmpty)
        #expect(queries[0].sql.contains("FROM SYS.ALL_USERS"))
        #expect(queries[4].sql.contains("FROM SYS.USER_SYS_PRIVS WHERE USERNAME = ?"))
        #expect(queries[5].sql.contains("FROM SYS.ALL_TAB_PRIVS p"))
        #expect(queries[6].sql.contains("SELECT TABLE_SCHEMA,"))
    }

    // DBA_TAB_PRIVS lists a column grant once per column, so collapsing rows would lose the count the parser needs.
    @Test func objectPrivilegeRowsAreNotCollapsed() {
        #expect(!DamengPrincipalQueries.objectPrivileges(grantee: "X", access: .dba).sql.contains("DISTINCT"))
        #expect(!DamengPrincipalQueries.columnPrivileges(grantee: "X", access: .dba).sql.contains("DISTINCT"))
    }

    @Test func namesGoAsBindsNeverIntoTheText() {
        let grantee = DamengPrincipalQueries.systemPrivileges(grantee: "O'BRIEN\\X", access: .dba)
        #expect(grantee.parameters == ["O'BRIEN\\X"])
        #expect(!grantee.sql.contains("BRIEN"))

        #expect(DamengPrincipalQueries.objects(owner: "HR").parameters == ["HR", "HR"])
        #expect(DamengPrincipalQueries.columns(owner: "HR", table: "IT'S").parameters == ["HR", "IT'S"])
        #expect(DamengPrincipalQueries.objectPrivileges(grantee: "U", access: .session).parameters == ["U"])
        #expect(DamengPrincipalQueries.currentUser.parameters.isEmpty)
    }

    @Test func searchEscapesWildcardsWithoutABackslash() {
        let query = DamengPrincipalQueries.searchObjects(matching: "emp_%!", limit: 0, excludingOwners: ["SYS", "CTISYS"])

        #expect(query.sql.contains("UPPER(OBJECT_NAME) LIKE ? ESCAPE '!'"))
        #expect(query.sql.contains("AND OWNER NOT IN (?, ?)"))
        #expect(query.sql.contains("LIMIT 1"))
        #expect(!query.sql.contains("\\"))
        #expect(query.parameters == ["%EMP!_!%!!%", "SYS", "CTISYS"])
    }

    @Test func searchWithoutExcludedOwnersHasNoOwnerFilter() {
        let query = DamengPrincipalQueries.searchObjects(matching: "t", limit: 50, excludingOwners: [])

        #expect(!query.sql.contains("NOT IN"))
        #expect(query.sql.contains("LIMIT 50"))
        #expect(query.parameters == ["%T%"])
    }

    @Test func noSelectPrivilegeAndMissingViewFallBackToSessionViews() {
        #expect(DamengPrincipalQueries.isDictionaryAccessDenied(serverCode: -5_504))
        #expect(DamengPrincipalQueries.isDictionaryAccessDenied(serverCode: -2_106))
        #expect(!DamengPrincipalQueries.isDictionaryAccessDenied(serverCode: -2_007))
        #expect(!DamengPrincipalQueries.isDictionaryAccessDenied(serverCode: 0))
    }

    // MARK: - Rows

    @Test func parseUsersReadsEveryLockedStatus() {
        let users = DamengPrincipalQueries.parseUsers([
            ["APP", "OPEN"],
            ["OLD", "EXRIRYED & LOCKED"],
            ["GRACE", "EXRIRYED(GRACE) & LOCKED"],
            ["HELD", "LOCKED"],
            ["DUE", "EXPIRED(GRACE)"],
            ["SEEN", nil],
            [nil, "OPEN"]
        ])

        #expect(users.map(\.name) == ["APP", "OLD", "GRACE", "HELD", "DUE", "SEEN"])
        #expect(users.map(\.isLocked) == [false, true, true, true, false, false])
    }

    @Test func parseNamesDropsNullsAndRepeats() {
        #expect(DamengPrincipalQueries.parseNames([["PUBLIC"], [nil], ["R1"], ["PUBLIC"], []]) == ["PUBLIC", "R1"])
    }

    @Test func parseRoleGrantsKeepsRoleToRoleRows() {
        let grants = DamengPrincipalQueries.parseRoleGrants([["DBA", "VTI"], ["SYSDBA", "DBA"], ["X", nil]])

        #expect(grants == [
            DamengRoleGrantRow(grantee: "DBA", role: "VTI"),
            DamengRoleGrantRow(grantee: "SYSDBA", role: "DBA")
        ])
    }

    @Test func parseSystemPrivilegesReadsTheAdminOption() {
        let grants = DamengPrincipalQueries.parseSystemPrivileges([
            ["CREATE SESSION", "NO"],
            ["CREATE VIEW", "YES"],
            ["CREATE VIEW", "NO"]
        ])

        #expect(grants == [
            DamengGrant(privilege: "CREATE SESSION", securable: .system),
            DamengGrant(privilege: "CREATE VIEW", securable: .system, isGrantable: true)
        ])
    }

    // Measured: GRANT SELECT, UPDATE ("C1") gives two DBA_TAB_PRIVS rows and one DBA_COL_PRIVS row.
    @Test func columnGrantTwinsAreTakenOutOfTheTableRows() {
        let table = DamengSecurable.object(owner: "SYSDBA", name: "T")
        let grants = DamengPrincipalQueries.objectGrants(
            tableRows: [["SYSDBA", "T", "SELECT", "NO"], ["SYSDBA", "T", "UPDATE", "NO"]],
            columnRows: [["SYSDBA", "T", "C1", "UPDATE", "NO"]]
        )

        #expect(grants == [
            DamengGrant(privilege: "SELECT", securable: table),
            DamengGrant(privilege: "UPDATE", securable: table, column: "C1")
        ])
    }

    // Measured: UPDATE ("C1", "C2") WITH GRANT OPTION gives a table row per column, and ALL_COL_PRIVS writes Y.
    @Test func everyColumnRowCancelsOneTableRow() {
        let table = DamengSecurable.object(owner: "S", name: "T")
        let grants = DamengPrincipalQueries.objectGrants(
            tableRows: [["S", "T", "UPDATE", "YES"], ["S", "T", "UPDATE", "YES"]],
            columnRows: [["S", "T", "C1", "UPDATE", "Y"], ["S", "T", "C2", "UPDATE", "Y"]]
        )

        #expect(grants == [
            DamengGrant(privilege: "UPDATE", securable: table, column: "C1", isGrantable: true),
            DamengGrant(privilege: "UPDATE", securable: table, column: "C2", isGrantable: true)
        ])
    }

    @Test func aTableGrantBesideAColumnGrantOfTheSamePrivilegeStays() {
        let table = DamengSecurable.object(owner: "S", name: "T")
        let grants = DamengPrincipalQueries.objectGrants(
            tableRows: [["S", "T", "SELECT", "NO"], ["S", "T", "SELECT", "NO"]],
            columnRows: [["S", "T", "C1", "SELECT", "NO"]]
        )

        #expect(grants == [
            DamengGrant(privilege: "SELECT", securable: table),
            DamengGrant(privilege: "SELECT", securable: table, column: "C1")
        ])
    }

    @Test func twinsMatchOnTheGrantOption() {
        let table = DamengSecurable.object(owner: "S", name: "T")
        let grants = DamengPrincipalQueries.objectGrants(
            tableRows: [["S", "T", "INSERT", "YES"], ["S", "T", "INSERT", "NO"]],
            columnRows: [["S", "T", "C2", "INSERT", "N"]]
        )

        #expect(grants == [
            DamengGrant(privilege: "INSERT", securable: table, isGrantable: true),
            DamengGrant(privilege: "INSERT", securable: table, column: "C2")
        ])
    }

    @Test func twoGrantorsGiveOneGrantThatIsGrantableIfEitherIs() {
        let grants = DamengPrincipalQueries.objectGrants(
            tableRows: [["S", "V", "SELECT", "NO"], ["S", "V", "SELECT", "YES"]],
            columnRows: []
        )

        #expect(grants == [DamengGrant(privilege: "SELECT", securable: .object(owner: "S", name: "V"), isGrantable: true)])
    }

    @Test func incompleteRowsAreSkipped() {
        let grants = DamengPrincipalQueries.objectGrants(
            tableRows: [["S", nil, "SELECT", "NO"], ["S", "T"]],
            columnRows: [["S", "T", nil, "UPDATE", "NO"]]
        )

        #expect(grants.isEmpty)
    }

    // MARK: - Catalog

    @Test func systemPrivilegeCategories() {
        #expect(DamengPrivilegeCategory.of(systemPrivilege: "CREATE SESSION") == .administration)
        #expect(DamengPrivilegeCategory.of(systemPrivilege: "CREATE TABLE") == .structure)
        #expect(DamengPrivilegeCategory.of(systemPrivilege: "DROP ANY VIEW") == .structure)
        #expect(DamengPrivilegeCategory.of(systemPrivilege: "COMMENT ANY TABLE") == .structure)
        #expect(DamengPrivilegeCategory.of(systemPrivilege: "CREATE USER") == .administration)
        #expect(DamengPrivilegeCategory.of(systemPrivilege: "ALTER DATABASE") == .administration)
        #expect(DamengPrivilegeCategory.of(systemPrivilege: "DROP ROLE") == .administration)
        #expect(DamengPrivilegeCategory.of(systemPrivilege: "SELECT ANY TABLE") == .data)
        #expect(DamengPrivilegeCategory.of(systemPrivilege: "SELECT TABLE") == .data)
        #expect(DamengPrivilegeCategory.of(systemPrivilege: "DUMP TABLE") == .data)
        #expect(DamengPrivilegeCategory.of(systemPrivilege: "USAGE DOMAIN") == .data)
        #expect(DamengPrivilegeCategory.of(systemPrivilege: "GRANT TABLE") == .administration)
        #expect(DamengPrivilegeCategory.of(systemPrivilege: "ADMIN ANY DATABASE PRIVILEGE") == .administration)
        #expect(DamengPrivilegeCategory.of(systemPrivilege: "BACKUP DATABASE") == .administration)
    }

    @Test func objectPrivilegeCategories() {
        let categories = DamengPrincipalQueries.tablePrivileges.map { DamengPrivilegeCategory.of(objectPrivilege: $0) }

        #expect(categories == [.data, .data, .data, .data, .data, .structure, .structure, .structure])
        #expect(DamengPrincipalQueries.columnPrivileges == ["SELECT", "INSERT", "UPDATE", "REFERENCES"])
    }

    @Test func privilegeNamesAreLettersSpacesAndUnderscores() {
        #expect(DamengPrivilegeName.sanitized("select for dump") == "SELECT FOR DUMP")
        #expect(DamengPrivilegeName.sanitized("ADMIN ANY DATABASE PRIVILEGE") == "ADMIN ANY DATABASE PRIVILEGE")
        #expect(DamengPrivilegeName.sanitized("SELECT; DROP USER X") == nil)
        #expect(DamengPrivilegeName.sanitized("") == nil)
    }

    @Test func builtInPrincipals() {
        let presetUsers = ["SYS", "SYSDBA", "SYSAUDITOR", "SYSSSO"].filter { DamengBuiltInPrincipals.contains($0) }

        #expect(presetUsers.count == 4)
        #expect(DamengBuiltInPrincipals.roles.count == 19)
        #expect(DamengBuiltInPrincipals.contains("PUBLIC"))
        #expect(DamengBuiltInPrincipals.contains("DB_POLICY_VTI"))
        #expect(!DamengBuiltInPrincipals.contains("sysdba"))
        #expect(!DamengBuiltInPrincipals.contains("APP_READ"))
    }
}

struct DamengPrincipalStatementsTests {
    private let statements = DamengPrincipalStatements(roles: ["APP_READ", "RESOURCE", "PUBLIC"])

    // MARK: - Principals

    @Test func createUserWithPasswordAndRoles() {
        let sql = statements.create(name: "APP", password: "Abcdef1234", canLogin: true, memberOf: ["RESOURCE", "APP_READ"])

        #expect(sql == [
            "CREATE USER \"APP\" IDENTIFIED BY \"Abcdef1234\"",
            "GRANT \"APP_READ\" TO \"APP\"",
            "GRANT \"RESOURCE\" TO \"APP\""
        ])
    }

    // Measured: each of these logs in with exactly the password typed.
    @Test func passwordQuotesAreDoubledAndEverythingElseIsLiteral() {
        #expect(statements.create(name: "U", password: "Pa'ss\\word12", canLogin: true, memberOf: [])
            == ["CREATE USER \"U\" IDENTIFIED BY \"Pa'ss\\word12\""])
        #expect(statements.create(name: "U", password: "Pa\"ss12345", canLogin: true, memberOf: [])
            == ["CREATE USER \"U\" IDENTIFIED BY \"Pa\"\"ss12345\""])
        #expect(statements.create(name: "U", password: "Abc;--def123", canLogin: true, memberOf: [])
            == ["CREATE USER \"U\" IDENTIFIED BY \"Abc;--def123\""])
        #expect(statements.setPassword(name: "U", password: "New'Pass\\9\"x")
            == ["ALTER USER \"U\" IDENTIFIED BY \"New'Pass\\9\"\"x\""])
    }

    @Test func aQuoteBeforeACombiningMarkIsStillDoubled() {
        #expect(statements.setPassword(name: "U", password: "a\"\u{301}b")
            == ["ALTER USER \"U\" IDENTIFIED BY \"a\"\"\u{301}b\""])
        #expect(DamengPrincipalStatements.quoted("x\"\u{301}") == "\"x\"\"\u{301}\"")
    }

    @Test func aUserNeedsAPasswordWithoutANull() {
        #expect(statements.create(name: "U", password: nil, canLogin: true, memberOf: []) == nil)
        #expect(statements.create(name: "U", password: "", canLogin: true, memberOf: []) == nil)
        #expect(statements.create(name: "U", password: "ab\0cdefghi", canLogin: true, memberOf: []) == nil)
        #expect(statements.setPassword(name: "U", password: "") == nil)
        #expect(statements.create(name: "", password: "Abcdef1234", canLogin: true, memberOf: []) == nil)
    }

    @Test func createRole() {
        #expect(statements.create(name: "APP_WRITE", password: nil, canLogin: false, memberOf: ["APP_READ"]) == [
            "CREATE ROLE \"APP_WRITE\"",
            "GRANT \"APP_READ\" TO \"APP_WRITE\""
        ])
    }

    @Test func identifiersDoubleTheirQuotes() {
        #expect(statements.drop(name: "A\"Q") == ["DROP USER \"A\"\"Q\""])
    }

    @Test func canLogInLocksAndUnlocksTheAccount() {
        #expect(statements.alter(name: "APP", oldCanLogin: true, newCanLogin: false, oldMemberOf: [], newMemberOf: [])
            == ["ALTER USER \"APP\" ACCOUNT LOCK"])
        #expect(statements.alter(name: "APP", oldCanLogin: false, newCanLogin: true, oldMemberOf: [], newMemberOf: [])
            == ["ALTER USER \"APP\" ACCOUNT UNLOCK"])
        #expect(statements.alter(
            name: "APP_READ", oldCanLogin: false, newCanLogin: true, oldMemberOf: [], newMemberOf: []
        ) == nil)
    }

    @Test func membershipChanges() {
        let sql = statements.alter(
            name: "APP", oldCanLogin: true, newCanLogin: true,
            oldMemberOf: ["PUBLIC", "RESOURCE"], newMemberOf: ["PUBLIC", "APP_READ"]
        )

        #expect(sql == ["REVOKE \"RESOURCE\" FROM \"APP\"", "GRANT \"APP_READ\" TO \"APP\""])
    }

    @Test func passwordAndDropFollowTheKind() {
        #expect(statements.setPassword(name: "APP_READ", password: "Abcdef1234") == nil)
        #expect(statements.drop(name: "APP") == ["DROP USER \"APP\""])
        #expect(statements.drop(name: "APP_READ") == ["DROP ROLE \"APP_READ\""])
    }

    @Test func builtInPrincipalsAreNeverDroppedOrAltered() {
        for name in ["SYS", "SYSDBA", "SYSAUDITOR", "SYSSSO", "DBA", "PUBLIC", "RESOURCE", "DB_AUDIT_ADMIN"] {
            #expect(statements.drop(name: name) == nil)
            #expect(statements.alter(
                name: name, oldCanLogin: true, newCanLogin: false, oldMemberOf: [], newMemberOf: []
            ) == nil)
            #expect(statements.alter(
                name: name, oldCanLogin: true, newCanLogin: true, oldMemberOf: ["DBA"], newMemberOf: []
            ) == nil)
        }
    }

    @Test func presetAdministratorsCanChangeTheirPasswordButSysAndBuiltInRolesCannot() {
        #expect(statements.setPassword(name: "SYSDBA", password: "Abcdef1234")
            == ["ALTER USER \"SYSDBA\" IDENTIFIED BY \"Abcdef1234\""])
        #expect(statements.setPassword(name: "SYS", password: "Abcdef1234") == nil)
        #expect(DamengPrincipalStatements(roles: []).setPassword(name: "DBA", password: "Abcdef1234") == nil)
    }

    // MARK: - Privileges

    @Test func systemPrivilegesUseAdminOption() {
        let sql = statements.grantStatements(
            [
                DamengGrant(privilege: "CREATE TABLE", securable: .system),
                DamengGrant(privilege: "create view", securable: .system),
                DamengGrant(privilege: "SELECT ANY TABLE", securable: .system, isGrantable: true)
            ],
            to: "APP"
        )

        #expect(sql == [
            "GRANT CREATE TABLE, CREATE VIEW TO \"APP\"",
            "GRANT SELECT ANY TABLE TO \"APP\" WITH ADMIN OPTION"
        ])
    }

    @Test func tableAndColumnPrivilegesShareOneStatement() {
        let table = DamengSecurable.object(owner: "SYSDBA", name: "T")
        let sql = statements.grantStatements(
            [
                DamengGrant(privilege: "SELECT", securable: table),
                DamengGrant(privilege: "SELECT FOR DUMP", securable: table),
                DamengGrant(privilege: "UPDATE", securable: table, column: "C1"),
                DamengGrant(privilege: "UPDATE", securable: table, column: "C2"),
                DamengGrant(privilege: "INSERT", securable: table, column: "C2"),
                DamengGrant(privilege: "SELECT", securable: .object(owner: "SYSDBA", name: "V"), isGrantable: true)
            ],
            to: "PUBLIC"
        )

        #expect(sql == [
            "GRANT SELECT, SELECT FOR DUMP, INSERT (\"C2\"), UPDATE (\"C1\", \"C2\") ON \"SYSDBA\".\"T\" TO \"PUBLIC\"",
            "GRANT SELECT ON \"SYSDBA\".\"V\" TO \"PUBLIC\" WITH GRANT OPTION"
        ])
    }

    @Test func aPrivilegeThatIsNotAWordListIsDropped() {
        let sql = statements.grantStatements(
            [DamengGrant(privilege: "SELECT; DROP USER X", securable: .system)],
            to: "APP"
        )

        #expect(sql?.isEmpty == true)
    }

    @Test func objectRevokesCascadeAndSystemRevokesDoNot() {
        let sql = statements.revokeStatements(
            [
                DamengGrant(privilege: "SELECT", securable: .object(owner: "S", name: "T"), isGrantable: true),
                DamengGrant(privilege: "INSERT", securable: .object(owner: "S", name: "T")),
                DamengGrant(privilege: "CREATE VIEW", securable: .system, isGrantable: true)
            ],
            from: "APP",
            held: []
        )

        #expect(sql == [
            "REVOKE SELECT, INSERT ON \"S\".\"T\" FROM \"APP\" CASCADE",
            "REVOKE CREATE VIEW FROM \"APP\""
        ])
    }

    @Test func aColumnRevokeIsRefused() {
        let sql = statements.revokeStatements(
            [DamengGrant(privilege: "UPDATE", securable: .object(owner: "S", name: "T"), column: "C1")],
            from: "APP",
            held: []
        )

        #expect(sql == nil)
    }

    @Test func aColumnGrantTheTableRevokeTakesAlongIsGrantedBack() {
        let table = DamengSecurable.object(owner: "S", name: "T")
        let sql = statements.revokeStatements(
            [DamengGrant(privilege: "SELECT", securable: table)],
            from: "APP",
            held: [
                DamengGrant(privilege: "SELECT", securable: table),
                DamengGrant(privilege: "SELECT", securable: table, column: "C1", isGrantable: true),
                DamengGrant(privilege: "UPDATE", securable: table, column: "C2")
            ]
        )

        #expect(sql == [
            "REVOKE SELECT ON \"S\".\"T\" FROM \"APP\" CASCADE",
            "GRANT SELECT (\"C1\") ON \"S\".\"T\" TO \"APP\" WITH GRANT OPTION"
        ])
    }

    @Test func aTableRevokeWithoutTheHeldGrantsIsRefused() {
        let sql = statements.revokeStatements(
            [DamengGrant(privilege: "SELECT", securable: .object(owner: "S", name: "T"))],
            from: "APP",
            held: nil
        )

        #expect(sql == nil)
    }
}
