use std::ops::RangeInclusive;

use tablepro_core::debug::{ConnectBackFailure, MechanismReason};

// Through EXECUTE IMMEDIATE of a CALL, so that SYS resolves in SQL and a package of that name in the user's schema
// does not capture it.
pub(super) const CONNECT_BLOCK: &str = "BEGIN
  EXECUTE IMMEDIATE 'CALL SYS.DBMS_DEBUG_JDWP.CONNECT_TCP(:1, :2)' USING :1, :2;
END;";

pub(super) const DEFAULT_PORTS: &str = "4000-4999";

// A port, or the range a DBA grants. A list is refused: the ports between its two ends may not be granted.
pub(super) fn ports(text: &str) -> Option<RangeInclusive<u16>> {
    let port = |text: &str| text.trim().parse::<u16>().ok().filter(|port| *port > 0);
    let (low, high) = match text.split_once('-') {
        Some((low, high)) => (port(low)?, port(high)?),
        None => (port(text)?, port(text)?),
    };
    (low <= high).then_some(low..=high)
}

// Every ORA- number of a message in order: the first is the error, the rest its stack.
fn numbers(message: &str) -> Vec<u32> {
    message
        .split("ORA-")
        .skip(1)
        .filter_map(|rest| {
            let end = rest.find(|c: char| !c.is_ascii_digit()).unwrap_or(rest.len());
            rest.get(..end)?.parse().ok()
        })
        .collect()
}

pub(super) fn failure(message: &str) -> ConnectBackFailure {
    let numbers = numbers(message);
    let holds = |wanted: &[u32]| numbers.iter().any(|number| wanted.contains(number));
    if holds(&[24_247]) {
        return ConnectBackFailure::NotAllowedByServer;
    }
    if holds(&[1_031]) {
        return ConnectBackFailure::PrivilegeMissing;
    }
    if holds(&[30_681, 30_682, 30_683, 30_698]) {
        return ConnectBackFailure::Unreachable {
            message: message.to_owned(),
        };
    }
    // Autonomous Database leaves the package out, and the CALL then resolves to nothing.
    let names_package = message.to_uppercase().contains("DBMS_DEBUG_JDWP");
    if holds(&[904, 6_576]) || (names_package && holds(&[942, 4_067, 6_508, 6_550])) {
        return ConnectBackFailure::NotProvided;
    }
    ConnectBackFailure::Other {
        message: message.to_owned(),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Preference {
    Automatic,
    Jdwp,
    DbmsDebug,
}

impl Preference {
    pub(super) const OPTION: &'static str = "oracleDebugProtocol";
    pub(super) const HOST_OPTION: &'static str = "oracleDebuggerHost";
    pub(super) const PORTS_OPTION: &'static str = "oracleDebuggerPorts";

    pub(super) const ALL: [Self; 3] = [Self::Automatic, Self::Jdwp, Self::DbmsDebug];

    pub(super) fn value(self) -> &'static str {
        match self {
            Self::Automatic => "automatic",
            Self::Jdwp => "jdwp",
            Self::DbmsDebug => "dbmsDebug",
        }
    }

    pub(super) fn from_value(value: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|preference| preference.value() == value)
    }

    pub(super) fn first_try(self, host: &str) -> FirstTry {
        match (self, host.trim().is_empty()) {
            (Self::DbmsDebug, _) => FirstTry::DbmsDebug(MechanismReason::Chosen),
            (Self::Automatic, true) => FirstTry::DbmsDebug(MechanismReason::NoDebuggerHost),
            (Self::Jdwp, true) => FirstTry::NoDebuggerHost,
            (Self::Automatic | Self::Jdwp, false) => FirstTry::Jdwp,
        }
    }

    // DBMS_DEBUG needs the same DEBUG CONNECT SESSION, so a missing privilege is final. So is what nobody recognizes.
    pub(super) fn falls_back(self, failure: &ConnectBackFailure) -> bool {
        self == Self::Automatic
            && !matches!(
                failure,
                ConnectBackFailure::PrivilegeMissing
                    | ConnectBackFailure::NoDebuggerHost
                    | ConnectBackFailure::Other { .. }
            )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FirstTry {
    Jdwp,
    DbmsDebug(MechanismReason),
    NoDebuggerHost,
}

#[cfg(test)]
mod tests {
    use super::*;

    // As 23.26 words them.
    #[test]
    fn each_way_the_server_fails_to_connect_back_is_told_apart() {
        let refused = "ORA-30683: failure establishing connection to debugger\nORA-30698: network connection failed";
        for (message, expected) in [
            (
                "ORA-24247: network access denied by access control list (ACL)\n\
                 ORA-06512: at \"SYS.DBMS_DEBUG_JDWP\", line 68",
                ConnectBackFailure::NotAllowedByServer,
            ),
            (
                refused,
                ConnectBackFailure::Unreachable {
                    message: refused.to_owned(),
                },
            ),
            (
                "ORA-01031: insufficient privileges\nORA-06512: at \"SYS.DBMS_DEBUG_JDWP\", line 68",
                ConnectBackFailure::PrivilegeMissing,
            ),
            (
                "ORA-06576: not a valid function or procedure name: DBMS_DEBUG_JDWP",
                ConnectBackFailure::NotProvided,
            ),
            (
                "ORA-00600: internal error",
                ConnectBackFailure::Other {
                    message: "ORA-00600: internal error".to_owned(),
                },
            ),
        ] {
            assert_eq!(failure(message), expected);
        }
        assert_eq!(numbers(refused), [30_683, 30_698]);
    }

    #[test]
    fn ports_are_one_port_or_one_range() {
        assert_eq!(ports("4000-4999"), Some(4000..=4999));
        assert_eq!(ports("4000 - 4999"), Some(4000..=4999));
        assert_eq!(ports(" 15400 "), Some(15_400..=15_400));
        for text in [
            "5000-4000",
            "abc",
            "0",
            "",
            "4000-",
            "4000, 4005",
            "4000 4005",
            "4000-4005-4010",
            "70000",
        ] {
            assert_eq!(ports(text), None, "{text}");
        }
    }

    #[test]
    fn the_first_try_follows_the_choice_and_the_host() {
        let host = "192.168.1.20";
        assert_eq!(Preference::Automatic.first_try(host), FirstTry::Jdwp);
        assert_eq!(
            Preference::Automatic.first_try(" "),
            FirstTry::DbmsDebug(MechanismReason::NoDebuggerHost)
        );
        assert_eq!(
            Preference::DbmsDebug.first_try(host),
            FirstTry::DbmsDebug(MechanismReason::Chosen)
        );
        assert_eq!(Preference::Jdwp.first_try(host), FirstTry::Jdwp);
        assert_eq!(Preference::Jdwp.first_try(" "), FirstTry::NoDebuggerHost);
    }

    #[test]
    fn only_automatic_falls_back_and_only_from_the_network() {
        for failure in [
            ConnectBackFailure::NotAllowedByServer,
            ConnectBackFailure::Unreachable { message: String::new() },
            ConnectBackFailure::NotProvided,
            ConnectBackFailure::TimedOut,
            ConnectBackFailure::NoFreePort,
            ConnectBackFailure::HandshakeFailed,
            ConnectBackFailure::UnexpectedPeer { addresses: Vec::new() },
        ] {
            assert!(Preference::Automatic.falls_back(&failure), "{failure:?}");
            assert!(!Preference::Jdwp.falls_back(&failure), "{failure:?}");
        }
        for failure in [
            ConnectBackFailure::PrivilegeMissing,
            ConnectBackFailure::NoDebuggerHost,
            ConnectBackFailure::Other {
                message: "ORA-00600".to_owned(),
            },
        ] {
            assert!(!Preference::Automatic.falls_back(&failure), "{failure:?}");
        }
    }
}
