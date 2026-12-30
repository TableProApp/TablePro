//! Catalog reads are written once for every release the driver supports.
//! A column or function a release added is written as a placeholder at
//! the spot it goes, and each read is rendered for the server it runs on.

use tablepro_core::ServerInfo;

use crate::server_product::ServerProduct;

/// The release a catalog read is rendered for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct CatalogRelease {
    major: u32,
    product: ServerProduct,
}

/// One placeholder: the text from the release that added it on, and
/// what a server before that release has in its place.
struct Fragment {
    placeholder: &'static str,
    since: u32,
    current: &'static str,
    before: &'static str,
}

/// One placeholder the two products fill in differently.
struct ProductFragment {
    placeholder: &'static str,
    postgres: &'static str,
    cockroach: &'static str,
}

const PRODUCT_FRAGMENTS: &[ProductFragment] = &[
    ProductFragment {
        placeholder: "{n.is_system}",
        postgres: "(n.nspname = 'information_schema' OR pg_catalog.left(n.nspname::text, 3) = 'pg_')",
        cockroach: "(n.nspname IN ('information_schema', 'crdb_internal') \
                    OR pg_catalog.left(n.nspname::text, 3) = 'pg_')",
    },
    // CockroachDB marks no database as a template and keeps its own
    // tables in `system`.
    ProductFragment {
        placeholder: "{d.is_system}",
        postgres: "(d.datistemplate OR d.datname = 'postgres')",
        cockroach: "(d.datname IN ('postgres', 'system'))",
    },
];

const FRAGMENTS: &[Fragment] = &[
    // 11 split procedures out of functions; before it an aggregate and a
    // window function are flags and every routine is a function.
    Fragment {
        placeholder: "{p.prokind}",
        since: 11,
        current: "p.prokind",
        before: "CASE WHEN p.proisagg THEN 'a' WHEN p.proiswindow THEN 'w' ELSE 'f' END",
    },
    // INCLUDE columns came in 11, so before it every column is a key.
    Fragment {
        placeholder: "{i.indnkeyatts}",
        since: 11,
        current: "i.indnkeyatts",
        before: "i.indnatts",
    },
    // A partition's copy of a key came in 11; before it every key is its
    // table's own.
    Fragment {
        placeholder: "{c.conparentid}",
        since: 11,
        current: "c.conparentid",
        before: "0::pg_catalog.oid",
    },
    Fragment {
        placeholder: "{k.conparentid}",
        since: 11,
        current: "k.conparentid",
        before: "0::pg_catalog.oid",
    },
    Fragment {
        placeholder: "{a.attgenerated}",
        since: 12,
        current: "a.attgenerated",
        before: "''::pg_catalog.text",
    },
    // Before 13 a partition's copy of its parent's trigger is internal,
    // so `NOT tgisinternal` already leaves it out (measured on 11 and 12).
    Fragment {
        placeholder: "{t.tgparentid}",
        since: 13,
        current: "t.tgparentid",
        before: "0::pg_catalog.oid",
    },
    Fragment {
        placeholder: "{a.attcompression}",
        since: 14,
        current: "a.attcompression",
        before: "''",
    },
    // A table never vacuumed or analysed has reltuples -1 from 14 on.
    // Before 14 it has reltuples 0 and relpages 0, which an analysed empty
    // table also has.
    Fragment {
        placeholder: "{c.never_analysed}",
        since: 14,
        current: "c.reltuples < 0::pg_catalog.float4",
        before: "(c.reltuples = 0::pg_catalog.float4 AND c.relpages = 0)",
    },
    // ON DELETE SET NULL (columns) came in 15, NOT ENFORCED and PERIOD in 18.
    Fragment {
        placeholder: "{c.confdelsetcols}",
        since: 15,
        current: "c.confdelsetcols IS NOT NULL",
        before: "false",
    },
    Fragment {
        placeholder: "{c.conenforced}",
        since: 18,
        current: "c.conenforced",
        before: "true",
    },
    Fragment {
        placeholder: "{c.conperiod}",
        since: 18,
        current: "c.conperiod",
        before: "false",
    },
    // A body in standard SQL came in 14 and names the tables it reads.
    Fragment {
        placeholder: "{p.sql_body_reads_a_table}",
        since: 14,
        current: "(p.prosqlbody IS NOT NULL AND EXISTS (SELECT 1 FROM pg_catalog.pg_depend dep
       WHERE dep.classid = 'pg_catalog.pg_proc'::pg_catalog.regclass AND dep.objid = p.oid
         AND dep.refclassid = 'pg_catalog.pg_class'::pg_catalog.regclass))",
        before: "false",
    },
];

impl CatalogRelease {
    /// CockroachDB 25.4 says it is PostgreSQL 13 and 26.4 that it is 18.
    /// Both have the catalog columns of 13, and 25.4 has none added since.
    pub(crate) const COCKROACH: Self = Self {
        major: 13,
        product: ServerProduct::CockroachDb,
    };

    pub(crate) const fn new(major: u32) -> Self {
        Self {
            major,
            product: ServerProduct::PostgreSql,
        }
    }

    pub(crate) fn of(server: &ServerInfo) -> Self {
        match ServerProduct::of(server) {
            ServerProduct::PostgreSql | ServerProduct::KingbaseEs => Self::new(server.major),
            ServerProduct::CockroachDb => Self::COCKROACH,
        }
    }

    pub(crate) fn is_cockroach(self) -> bool {
        self.product.is_cockroach()
    }

    pub(crate) fn render(self, sql: &str) -> String {
        let sql = PRODUCT_FRAGMENTS.iter().fold(sql.to_owned(), |sql, fragment| {
            let text = match self.product {
                ServerProduct::PostgreSql | ServerProduct::KingbaseEs => fragment.postgres,
                ServerProduct::CockroachDb => fragment.cockroach,
            };
            sql.replace(fragment.placeholder, text)
        });
        FRAGMENTS.iter().fold(sql, |sql, fragment| {
            let text = match self.major >= fragment.since {
                true => fragment.current,
                false => fragment.before,
            };
            sql.replace(fragment.placeholder, text)
        })
    }
}

#[cfg(test)]
pub(crate) const SUPPORTED: [CatalogRelease; 10] = [
    CatalogRelease::new(10),
    CatalogRelease::new(11),
    CatalogRelease::new(12),
    CatalogRelease::new(13),
    CatalogRelease::new(14),
    CatalogRelease::new(15),
    CatalogRelease::new(16),
    CatalogRelease::new(17),
    CatalogRelease::new(18),
    CatalogRelease::COCKROACH,
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_placeholder_takes_the_release_that_added_its_column() {
        let sql = "SELECT {p.prokind}, {i.indnkeyatts}, {t.tgparentid}";
        assert_eq!(
            CatalogRelease::new(10).render(sql),
            "SELECT CASE WHEN p.proisagg THEN 'a' WHEN p.proiswindow THEN 'w' ELSE 'f' END, i.indnatts, \
             0::pg_catalog.oid"
        );
        assert_eq!(
            CatalogRelease::new(12).render(sql),
            "SELECT p.prokind, i.indnkeyatts, 0::pg_catalog.oid"
        );
        assert_eq!(
            CatalogRelease::new(13).render(sql),
            "SELECT p.prokind, i.indnkeyatts, t.tgparentid"
        );
    }

    #[test]
    fn cockroachdb_reads_the_catalog_of_13_whatever_it_says_it_is() {
        let server = ServerInfo::new("CockroachDB", "CockroachDB CCL v26.4.3 (x86_64)", 26, 4, 3);
        let release = CatalogRelease::of(&server);

        assert_eq!(release, CatalogRelease::COCKROACH);
        assert_eq!(release.render("{t.tgparentid}, {a.attcompression}"), "t.tgparentid, ''");
        assert!(release.render("{n.is_system}").contains("crdb_internal"));
        assert!(
            !CatalogRelease::new(18)
                .render("{n.is_system}")
                .contains("crdb_internal")
        );
        assert!(release.render("{d.is_system}").contains("'system'"));
        assert!(!CatalogRelease::new(18).render("{d.is_system}").contains("'system'"));
    }

    #[test]
    fn every_fragment_is_a_distinct_placeholder() {
        let placeholders: Vec<&str> = FRAGMENTS
            .iter()
            .map(|fragment| fragment.placeholder)
            .chain(PRODUCT_FRAGMENTS.iter().map(|fragment| fragment.placeholder))
            .collect();
        for (index, placeholder) in placeholders.iter().enumerate() {
            assert!(placeholder.starts_with('{') && placeholder.ends_with('}'));
            assert!(!placeholders[index + 1..].contains(placeholder), "{placeholder}");
        }
    }
}
