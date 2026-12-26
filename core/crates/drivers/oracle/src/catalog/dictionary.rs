const FIRST_WITH_ALL: u32 = 12;

// Oracle's own accounts on 11.2, which marks none of them. Its application builder makes one for each of its versions.
const USERS_BEFORE_12: &str = "(SELECT username, CASE WHEN username IN ('ANONYMOUS', 'APEX_PUBLIC_USER', 'APPQOSSYS', \
        'ASMSNMP', 'CTXSYS', 'DBSNMP', 'DIP', 'DVF', 'DVSYS', 'EXFSYS', 'FLOWS_FILES', 'LBACSYS', 'MDDATA', 'MDSYS', \
        'MGMT_VIEW', 'OLAPSYS', 'ORACLE_OCM', 'ORDDATA', 'ORDPLUGINS', 'ORDSYS', 'OUTLN', 'OWBSYS', 'OWBSYS_AUDIT', \
        'SI_INFORMTN_SCHEMA', 'SPATIAL_CSW_ADMIN_USR', 'SPATIAL_WFS_ADMIN_USR', 'SYS', 'SYSMAN', 'SYSTEM', 'WKPROXY', \
        'WKSYS', 'WK_TEST', 'WMSYS', 'XDB', 'XS$NULL') OR REGEXP_LIKE(username, '^(APEX|FLOWS)_\\d\\d\\d\\d\\d\\d$') \
        THEN 'Y' ELSE 'N' END AS oracle_maintained FROM sys.all_users)";

const NO_IDENTITIES: &str = "(SELECT NULL AS owner, NULL AS table_name, NULL AS column_name, NULL AS sequence_name, \
        NULL AS generation_type, NULL AS identity_options FROM sys.dual WHERE 1 = 0)";

// What 12.1 added to the dictionary, as the queries name it, with what says the same on 11.2.
const ADDED: [(&str, &str, &str); 6] = [
    ("{users}", "sys.all_users", USERS_BEFORE_12),
    ("{identities}", "sys.all_tab_identity_cols", NO_IDENTITIES),
    ("{own_column}", "c.user_generated = 'YES'", "c.hidden_column = 'NO'"),
    ("{default_on_null}", "c.default_on_null", "'NO'"),
    ("{bequeath}", "v.bequeath", "NULL"),
    ("{container}", "SYS_CONTEXT('USERENV', 'CON_NAME')", "NULL"),
];

pub(crate) fn dictionary_sql(sql: &str, major_version: u32) -> String {
    ADDED.iter().fold(sql.to_owned(), |sql, (name, current, older)| {
        let spelling = if major_version >= FIRST_WITH_ALL {
            current
        } else {
            older
        };
        sql.replace(name, spelling)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_query_names_only_what_its_server_has() {
        let sql = "SELECT {default_on_null} FROM sys.all_tab_cols c JOIN {users} u ON u.username = c.owner WHERE {own_column}";

        assert_eq!(
            dictionary_sql(sql, 12),
            "SELECT c.default_on_null FROM sys.all_tab_cols c JOIN sys.all_users u ON u.username = c.owner \
             WHERE c.user_generated = 'YES'"
        );
        let older = dictionary_sql(sql, 11);
        assert!(
            older.contains("WHERE c.hidden_column = 'NO'") && older.contains("'NO' FROM"),
            "{older}"
        );
        assert!(!older.contains("JOIN sys.all_users") && !older.contains('{'), "{older}");
    }
}
