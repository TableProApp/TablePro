use std::sync::Arc;

use rustls::ClientConfig;
use rustls::client::danger::ServerCertVerifier;
use rustls::crypto::{CryptoProvider, aws_lc_rs};
use rustls_pki_types::ServerName;
use tablepro_core::{TlsConfig, TlsMode};

use crate::tls::chosen_certificate::{ChosenCertificateVerifier, NameCheck};
use crate::tls::pem_check::{read_certificates, read_identity};
use crate::tls::{ChainOnlyVerifier, FixedNameVerifier, TlsSetupError, UnverifiedServerCertVerifier, system_trust};

pub fn build_client_config(tls: &TlsConfig) -> Result<Option<Arc<ClientConfig>>, TlsSetupError> {
    build(tls, None)
}

/// The same config with the certificate checked against `name`, for a
/// client library that connects under an address of its own choosing,
/// such as a relay's, and would check the certificate against that.
pub fn build_client_config_checking(
    tls: &TlsConfig,
    name: ServerName<'static>,
) -> Result<Option<Arc<ClientConfig>>, TlsSetupError> {
    build(tls, Some(name))
}

// For a client library that takes a verifier and builds the rest of its TLS itself.
pub fn build_server_verifier(tls: &TlsConfig) -> Result<Option<Arc<dyn ServerCertVerifier>>, TlsSetupError> {
    verifier(tls, &Arc::new(aws_lc_rs::default_provider()))
}

fn build(tls: &TlsConfig, name: Option<ServerName<'static>>) -> Result<Option<Arc<ClientConfig>>, TlsSetupError> {
    let provider = Arc::new(aws_lc_rs::default_provider());
    let Some(verifier) = verifier(tls, &provider)? else {
        return Ok(None);
    };
    let verifier: Arc<dyn ServerCertVerifier> = match name {
        Some(name) => Arc::new(FixedNameVerifier::new(verifier, name)),
        None => verifier,
    };
    let builder = ClientConfig::builder_with_provider(provider)
        .with_protocol_versions(rustls::DEFAULT_VERSIONS)?
        .dangerous()
        .with_custom_certificate_verifier(verifier);
    let config = match &tls.client_identity {
        Some(identity) => {
            let files = read_identity(identity)?;
            builder
                .with_client_auth_cert(files.certificates, files.key)
                .map_err(TlsSetupError::ClientIdentity)?
        }
        None => builder.with_no_client_auth(),
    };
    Ok(Some(Arc::new(config)))
}

pub(super) fn verifier(
    tls: &TlsConfig,
    provider: &Arc<CryptoProvider>,
) -> Result<Option<Arc<dyn ServerCertVerifier>>, TlsSetupError> {
    Ok(Some(match tls.mode {
        TlsMode::Disable => return Ok(None),
        TlsMode::Prefer | TlsMode::Require => Arc::new(UnverifiedServerCertVerifier::new(Arc::clone(provider))),
        TlsMode::VerifyCa if let Some(path) = &tls.ca_file => {
            let chosen = read_certificates(path)?;
            let inner = Arc::new(ChainOnlyVerifier::new(chosen.clone(), Arc::clone(provider))?);
            Arc::new(ChosenCertificateVerifier::new(inner, chosen, NameCheck::Skipped))
        }
        // Verify CA without its authority checks the name too rather than less.
        TlsMode::VerifyCa | TlsMode::VerifyFull | TlsMode::Strict => {
            let chosen = match &tls.ca_file {
                Some(path) => read_certificates(path)?,
                None => Vec::new(),
            };
            let inner = system_trust::verifier(chosen.clone(), Arc::clone(provider))?;
            Arc::new(ChosenCertificateVerifier::new(inner, chosen, NameCheck::Checked))
        }
    }))
}
