use rskafka::client::error::{Error as KafkaError, ProtocolError};
use tablepro_core::{DriverError, LossPhase, TimeoutPhase};

/// A failure rskafka reported, from the phase the connection was in.
///
/// rskafka folds its wire and transport failures into one `Error`, so the
/// mapping leans on the protocol error when there is one and treats a bare
/// connection failure as a lost route.
pub(crate) fn map_error(error: &KafkaError, phase: LossPhase) -> DriverError {
    match error {
        KafkaError::Connection(_) => DriverError::ConnectionLost { during: phase },
        KafkaError::ServerError { protocol_error, .. } => from_protocol(*protocol_error, &error.to_string(), phase),
        other => DriverError::Protocol(other.to_string()),
    }
}

/// A Kafka protocol error, mapped by what it means to the person. SASL and
/// authorization failures are the login being refused; a request sent to
/// the wrong broker or against a topic that moved is the route needing a
/// fresh metadata read, which the caller retries.
fn from_protocol(code: ProtocolError, detail: &str, phase: LossPhase) -> DriverError {
    match code {
        ProtocolError::SaslAuthenticationFailed
        | ProtocolError::IllegalSaslState
        | ProtocolError::UnsupportedSaslMechanism
        | ProtocolError::ClusterAuthorizationFailed
        | ProtocolError::TopicAuthorizationFailed
        | ProtocolError::GroupAuthorizationFailed => DriverError::auth(None),
        ProtocolError::RequestTimedOut => DriverError::Timeout {
            phase: timeout_phase(phase),
            server_cancelled: false,
        },
        ProtocolError::UnknownTopicOrPartition | ProtocolError::UnknownTopicId => {
            DriverError::server("the topic is gone")
        }
        _ => DriverError::server(detail),
    }
}

fn timeout_phase(phase: LossPhase) -> TimeoutPhase {
    match phase {
        LossPhase::Connect => TimeoutPhase::Login,
        _ => TimeoutPhase::Statement,
    }
}

/// A topic that metadata no longer lists, told apart from one that is
/// empty so a read returns `None` rather than an error.
pub(crate) fn topic_gone(error: &KafkaError) -> bool {
    matches!(
        error,
        KafkaError::ServerError {
            protocol_error: ProtocolError::UnknownTopicOrPartition | ProtocolError::UnknownTopicId,
            ..
        }
    )
}

#[cfg(test)]
mod tests {
    use tablepro_core::ErrorCategory;

    use super::*;

    #[test]
    fn a_refused_sasl_login_is_an_authentication_failure() {
        let error = from_protocol(ProtocolError::SaslAuthenticationFailed, "bad login", LossPhase::Connect);

        assert_eq!(error.category(), ErrorCategory::Authentication);
    }

    #[test]
    fn a_request_timeout_keeps_the_phase() {
        let login = from_protocol(ProtocolError::RequestTimedOut, "", LossPhase::Connect);
        let statement = from_protocol(ProtocolError::RequestTimedOut, "", LossPhase::Statement);

        assert!(matches!(
            login,
            DriverError::Timeout {
                phase: TimeoutPhase::Login,
                ..
            }
        ));
        assert!(matches!(
            statement,
            DriverError::Timeout {
                phase: TimeoutPhase::Statement,
                ..
            }
        ));
    }
}
