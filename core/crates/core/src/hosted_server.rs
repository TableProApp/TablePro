//! What a database service documents about its hosts, read from the host's name.

/// Services that suspend an idle database and resume it on the next connection or query, so a check sent on a timer
/// keeps the database running and billed. Listed only where the service's documentation says a query resets the timer:
/// <https://neon.com/guides/why-cron-job-keeps-neon-awake>,
/// <https://clickhouse.com/docs/products/cloud/features/autoscaling/idling>.
const SUSPENDING_DOMAINS: [&str; 2] = ["neon.tech", "clickhouse.cloud"];

/// Whether an unused database at `host` is suspended until someone uses it.
pub fn host_suspends_when_idle(host: &str) -> bool {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    SUSPENDING_DOMAINS
        .iter()
        .any(|domain| host.strip_suffix(domain).is_some_and(|name| name.ends_with('.')))
}

/// Whether `host` is a Supabase project's direct host, `db.<project>.supabase.co`. It has an IPv6 address only, unless
/// the project has the IPv4 add-on: <https://supabase.com/docs/guides/database/connecting-to-postgres>.
pub fn is_supabase_direct_host(host: &str) -> bool {
    let host = host.trim().trim_end_matches('.').to_ascii_lowercase();
    host.strip_prefix("db.")
        .and_then(|rest| rest.strip_suffix(".supabase.co"))
        .is_some_and(|project| !project.is_empty() && project.bytes().all(|byte| byte.is_ascii_alphanumeric()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_hosts_of_a_service_that_suspends_are_told_apart() {
        for host in [
            "ep-cool-darkness-123456.us-east-2.aws.neon.tech",
            "ep-cool-darkness-123456-pooler.us-east-2.aws.neon.tech",
            "EP-COOL.eastus2.azure.NEON.TECH.",
            "abc123.us-east-1.aws.clickhouse.cloud",
        ] {
            assert!(host_suspends_when_idle(host), "{host}");
        }
        for host in [
            "neon.tech",
            "db.notneon.tech",
            "ep-cool.neon.tech.example.com",
            "localhost",
            "/run/postgresql",
            "db.abcdefghijklmnopqrst.supabase.co",
            "",
        ] {
            assert!(!host_suspends_when_idle(host), "{host}");
        }
    }

    #[test]
    fn a_supabase_direct_host_is_told_from_its_pooler_and_its_api() {
        for host in [
            "db.abcdefghijklmnopqrst.supabase.co",
            " DB.abcdefghijklmnopqrst.Supabase.co. ",
        ] {
            assert!(is_supabase_direct_host(host), "{host}");
        }
        for host in [
            "aws-0-eu-central-1.pooler.supabase.com",
            "abcdefghijklmnopqrst.supabase.co",
            "db.supabase.co",
            "db..supabase.co",
            "db.a.b.supabase.co",
            "db.abcdefghijklmnopqrst.supabase.co.example.com",
            "",
        ] {
            assert!(!is_supabase_direct_host(host), "{host}");
        }
    }
}
