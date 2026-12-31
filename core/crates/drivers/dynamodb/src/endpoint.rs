use tablepro_core::{ConfigError, DriverError};

/// Where requests go and the region they are signed for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedEndpoint {
    pub url: String,
    pub signing_region: String,
    /// A loopback or DynamoDB Local endpoint, where plain HTTP is allowed.
    pub is_local: bool,
}

/// Resolve the endpoint from the region and an optional custom endpoint.
///
/// With no custom endpoint the host follows the region's partition, so
/// `cn-north-1` reaches `amazonaws.com.cn`. A custom endpoint may be
/// plain HTTP only when its host is this machine: it sees the signed
/// request, session token included.
pub fn resolve_endpoint(region: &str, custom_endpoint: Option<&str>) -> Result<ResolvedEndpoint, DriverError> {
    let region = canonical_region(region);
    if !is_valid_region(&region) {
        return Err(ConfigError::InvalidHost.into());
    }
    let custom = custom_endpoint.map(str::trim).filter(|text| !text.is_empty());
    let Some(custom) = custom else {
        return Ok(ResolvedEndpoint {
            url: format!("https://{}/", partition_host(&region)),
            signing_region: region,
            is_local: false,
        });
    };
    let (scheme, host) = split_url(custom).ok_or(DriverError::Config(ConfigError::InvalidHost))?;
    let is_local = is_loopback_host(host);
    if scheme == "http" && !is_local {
        // A signed request, session token included, must not leave this
        // machine in the clear.
        return Err(ConfigError::InvalidHost.into());
    }
    if scheme != "http" && scheme != "https" {
        return Err(ConfigError::InvalidHost.into());
    }
    Ok(ResolvedEndpoint {
        url: custom.to_owned(),
        signing_region: region,
        is_local,
    })
}

/// A region as it is signed: lower-cased, blanks trimmed.
fn canonical_region(region: &str) -> String {
    region.trim().to_ascii_lowercase()
}

/// The region names the endpoint's host and goes into the signature, so
/// it holds only what a region name holds. An imported region could
/// otherwise carry `/`, `#` or `@` and move the signed request.
fn is_valid_region(region: &str) -> bool {
    if region.is_empty() || region.len() > 64 || region.starts_with('-') || region.ends_with('-') {
        return false;
    }
    region
        .bytes()
        .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
}

/// The service host for a region's partition. China is `amazonaws.com.cn`;
/// GovCloud and the commercial partition are `amazonaws.com`.
fn partition_host(region: &str) -> String {
    let suffix = if region.starts_with("cn-") {
        "amazonaws.com.cn"
    } else {
        "amazonaws.com"
    };
    format!("dynamodb.{region}.{suffix}")
}

/// The scheme (lower-cased) and host of a URL, without a URL crate: enough
/// to tell a loopback endpoint from a remote one.
fn split_url(url: &str) -> Option<(String, &str)> {
    let (scheme, rest) = url.split_once("://")?;
    if scheme.is_empty() || rest.is_empty() {
        return None;
    }
    let authority = rest.split(['/', '?', '#']).next().unwrap_or(rest);
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, after)| after);
    let host = match host_port.strip_prefix('[') {
        // IPv6 literal: the host is inside the brackets.
        Some(after) => after.split(']').next().unwrap_or(after),
        None => host_port.split(':').next().unwrap_or(host_port),
    };
    if host.is_empty() {
        return None;
    }
    Some((scheme.to_ascii_lowercase(), host))
}

/// The literal host, with no DNS lookup, so a name cannot resolve its way
/// onto the loopback allowance.
fn is_loopback_host(host: &str) -> bool {
    let lowered = host.trim_matches(['[', ']']).to_ascii_lowercase();
    if lowered == "localhost" || lowered == "::1" {
        return true;
    }
    let octets: Vec<&str> = lowered.split('.').collect();
    octets.len() == 4 && octets.iter().all(|octet| octet.parse::<u8>().is_ok()) && octets[0] == "127"
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_region_resolves_to_its_partition_host() {
        let commercial = resolve_endpoint("us-east-1", None).unwrap();
        assert_eq!(commercial.url, "https://dynamodb.us-east-1.amazonaws.com/");
        assert_eq!(commercial.signing_region, "us-east-1");
        assert!(!commercial.is_local);

        let china = resolve_endpoint(" CN-North-1 ", None).unwrap();
        assert_eq!(china.url, "https://dynamodb.cn-north-1.amazonaws.com.cn/");
        assert_eq!(china.signing_region, "cn-north-1");
    }

    #[test]
    fn a_region_that_is_no_region_is_refused() {
        for bad in ["", "us/east", "us east", "-us-east-1", "us-east-1-", "US_EAST"] {
            assert!(resolve_endpoint(bad, None).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_custom_endpoint_on_this_machine_may_be_plain_http() {
        let local = resolve_endpoint("us-east-1", Some("http://localhost:8000")).unwrap();
        assert_eq!(local.url, "http://localhost:8000");
        assert!(local.is_local);

        let loopback = resolve_endpoint("us-east-1", Some("http://127.0.0.1:8000/")).unwrap();
        assert!(loopback.is_local);
    }

    #[test]
    fn a_remote_custom_endpoint_must_be_https() {
        assert!(resolve_endpoint("us-east-1", Some("http://dynamodb.example.com")).is_err());

        let https = resolve_endpoint("us-east-1", Some("https://dynamodb.example.com")).unwrap();
        assert!(!https.is_local);
        assert_eq!(https.url, "https://dynamodb.example.com");
    }

    #[test]
    fn a_blank_custom_endpoint_falls_back_to_the_region() {
        let resolved = resolve_endpoint("eu-west-2", Some("   ")).unwrap();
        assert_eq!(resolved.url, "https://dynamodb.eu-west-2.amazonaws.com/");
    }

    #[test]
    fn an_ipv6_loopback_host_is_local() {
        assert!(is_loopback_host("[::1]"));
        assert!(is_loopback_host("::1"));
        assert!(!is_loopback_host("::2"));
        assert!(!is_loopback_host("10.0.0.1"));
        assert!(is_loopback_host("127.5.6.7"));
    }

    #[test]
    fn a_url_splits_into_scheme_and_host() {
        assert_eq!(
            split_url("https://user@host:443/path"),
            Some(("https".to_owned(), "host"))
        );
        assert_eq!(split_url("http://[::1]:8000/"), Some(("http".to_owned(), "::1")));
        assert_eq!(split_url("not-a-url"), None);
        assert_eq!(split_url("https://"), None);
    }
}
