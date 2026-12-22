use crate::{DriverError, ErrorCategory, TimeoutPhase};

/// What a login that timed out says about the link of the call that met
/// it. Each driver picks one.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LoginTimeout {
    SuspectsLink,
    SaysNothing,
}

impl DriverError {
    /// A failure that may mean the route is gone rather than one
    /// statement: a lost connection, a transport error, or a timeout the
    /// server never acknowledged.
    ///
    /// A save wraps what stopped it, and the wrapper suspects nothing:
    /// ask [`DriverError::cause`] to read through it.
    pub fn suspects_link(&self, login: LoginTimeout) -> bool {
        match self {
            Self::ConnectionLost { .. } | Self::Transport(_) => true,
            Self::Timeout {
                server_cancelled: false,
                phase,
            } => match phase {
                TimeoutPhase::Statement | TimeoutPhase::Probe => true,
                TimeoutPhase::Login => login == LoginTimeout::SuspectsLink,
                TimeoutPhase::Connect
                | TimeoutPhase::SshHandshake
                | TimeoutPhase::SshChannelOpen
                | TimeoutPhase::LockWait => false,
            },
            _ => false,
        }
    }

    /// Whether a check on a connection of its own found the route gone.
    /// Any answer from the server, a refusal too, means it is there.
    pub fn means_link_lost(&self) -> bool {
        matches!(
            self.category(),
            ErrorCategory::Network | ErrorCategory::ConnectionLost | ErrorCategory::Timeout
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{LossPhase, TransportError};

    const LOGINS: [LoginTimeout; 2] = [LoginTimeout::SuspectsLink, LoginTimeout::SaysNothing];

    fn timeout(phase: TimeoutPhase, server_cancelled: bool) -> DriverError {
        DriverError::Timeout {
            phase,
            server_cancelled,
        }
    }

    fn lost() -> DriverError {
        DriverError::ConnectionLost {
            during: LossPhase::Statement,
        }
    }

    fn unreachable() -> DriverError {
        DriverError::Transport(TransportError::Timeout {
            phase: TimeoutPhase::Connect,
        })
    }

    #[test]
    fn only_route_failures_are_suspected() {
        for login in LOGINS {
            assert!(lost().suspects_link(login));
            assert!(unreachable().suspects_link(login));
            assert!(!DriverError::Cancelled.suspects_link(login));
            assert!(!DriverError::server("syntax error").suspects_link(login));
        }
    }

    #[test]
    fn a_timeout_suspects_the_link_by_its_phase() {
        for login in LOGINS {
            for (phase, suspected) in [
                (TimeoutPhase::Statement, true),
                (TimeoutPhase::Probe, true),
                (TimeoutPhase::Login, login == LoginTimeout::SuspectsLink),
                (TimeoutPhase::Connect, false),
                (TimeoutPhase::SshHandshake, false),
                (TimeoutPhase::SshChannelOpen, false),
                (TimeoutPhase::LockWait, false),
            ] {
                assert_eq!(
                    timeout(phase, false).suspects_link(login),
                    suspected,
                    "{phase} {login:?}"
                );
                assert!(!timeout(phase, true).suspects_link(login), "{phase} {login:?}");
            }
        }
    }

    #[test]
    fn a_save_suspects_the_link_only_through_its_cause() {
        for login in LOGINS {
            let save = DriverError::RolledBack {
                statement_index: 0,
                source: Box::new(lost()),
            };
            assert!(!save.suspects_link(login));
            assert!(save.cause().suspects_link(login));
        }
    }

    #[test]
    fn only_a_check_that_got_no_answer_means_the_link_is_lost() {
        assert!(lost().means_link_lost());
        assert!(unreachable().means_link_lost());
        assert!(timeout(TimeoutPhase::Probe, false).means_link_lost());
        assert!(timeout(TimeoutPhase::Login, false).means_link_lost());
        assert!(!DriverError::server("too many connections").means_link_lost());
        assert!(!DriverError::Cancelled.means_link_lost());
    }
}
