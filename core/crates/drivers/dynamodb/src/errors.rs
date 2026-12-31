use tablepro_core::{DriverError, ServerDiagnostics};

// DynamoDB reports a failure as a JSON body whose `__type` names the
// error, such as `...#ResourceNotFoundException`. These are the ones the
// driver tells apart.
const UNRECOGNIZED_CLIENT: &str = "UnrecognizedClientException";
const INVALID_SIGNATURE: &str = "InvalidSignatureException";
const INCOMPLETE_SIGNATURE: &str = "IncompleteSignatureException";
const MISSING_AUTHENTICATION: &str = "MissingAuthenticationTokenException";
const EXPIRED_TOKEN: &str = "ExpiredTokenException";
const ACCESS_DENIED: &str = "AccessDeniedException";
const THROTTLING: &str = "ThrottlingException";
const PROVISIONED_THROUGHPUT_EXCEEDED: &str = "ProvisionedThroughputExceededException";
const REQUEST_LIMIT_EXCEEDED: &str = "RequestLimitExceeded";
const CONDITIONAL_CHECK_FAILED: &str = "ConditionalCheckFailedException";

/// The error name from a `__type` value, dropping the `service#` prefix
/// and any `:` suffix the service sometimes appends.
pub(crate) fn short_type(raw: &str) -> &str {
    let after_hash = raw.rsplit(['#', '/']).next().unwrap_or(raw);
    after_hash.split(':').next().unwrap_or(after_hash).trim()
}

/// What a DynamoDB service error means. A wrong key or a bad signature is
/// the login being refused; everything else keeps the service's message.
///
/// Without a `ServerCode::DynamoDb` variant in core the code is not kept
/// in a stable, typed form; the category is what a caller reads.
pub(crate) fn classify_service_error(error_type: &str, message: &str) -> DriverError {
    let name = short_type(error_type);
    let text = match message.trim() {
        "" => name.to_owned(),
        message => message.to_owned(),
    };
    match name {
        UNRECOGNIZED_CLIENT | INVALID_SIGNATURE | INCOMPLETE_SIGNATURE | MISSING_AUTHENTICATION | EXPIRED_TOKEN => {
            DriverError::auth(Some(ServerDiagnostics::new(None, text)))
        }
        _ => DriverError::reported(ServerDiagnostics::new(None, text)),
    }
}

/// Whether the service asked the caller to back off and retry, which a
/// batch does between its unprocessed parts.
pub(crate) fn is_throttling(error_type: &str) -> bool {
    matches!(
        short_type(error_type),
        THROTTLING | PROVISIONED_THROUGHPUT_EXCEEDED | REQUEST_LIMIT_EXCEEDED
    )
}

/// Whether a write failed its condition, which is how a save learns the
/// item is not the one the person saw.
pub(crate) fn is_conditional_check_failed(error_type: &str) -> bool {
    short_type(error_type) == CONDITIONAL_CHECK_FAILED
}

/// Whether the failure is the login being refused.
pub(crate) fn is_access_denied(error_type: &str) -> bool {
    short_type(error_type) == ACCESS_DENIED
}

#[cfg(test)]
mod tests {
    use tablepro_core::ErrorCategory;

    use super::*;

    #[test]
    fn a_type_drops_its_service_prefix() {
        assert_eq!(
            short_type("com.amazonaws.dynamodb.v20120810#ResourceNotFoundException"),
            "ResourceNotFoundException"
        );
        assert_eq!(short_type("ThrottlingException:"), "ThrottlingException");
        assert_eq!(short_type("ValidationException"), "ValidationException");
    }

    #[test]
    fn a_bad_key_or_signature_is_an_authentication_failure() {
        for name in [UNRECOGNIZED_CLIENT, INVALID_SIGNATURE, EXPIRED_TOKEN] {
            assert_eq!(
                classify_service_error(name, "the key is not recognised").category(),
                ErrorCategory::Authentication,
                "{name}"
            );
        }
    }

    #[test]
    fn a_missing_table_keeps_the_services_message() {
        let error = classify_service_error("ResourceNotFoundException", "Requested resource not found");
        assert!(matches!(error, DriverError::Server(diagnostics) if diagnostics.message.contains("not found")));
    }

    #[test]
    fn an_error_with_no_message_shows_its_type() {
        let error = classify_service_error("ValidationException", "   ");
        assert!(matches!(error, DriverError::Server(diagnostics) if diagnostics.message == "ValidationException"));
    }

    #[test]
    fn throttling_and_conditional_checks_are_recognised() {
        assert!(is_throttling("ProvisionedThroughputExceededException"));
        assert!(is_throttling("com.amazonaws#ThrottlingException"));
        assert!(!is_throttling("ValidationException"));
        assert!(is_conditional_check_failed("ConditionalCheckFailedException"));
        assert!(is_access_denied("AccessDeniedException"));
    }
}
