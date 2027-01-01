// core.yml runs these on Windows and macOS too, whose own verifiers check Verify Identity there.

use std::path::Path;
use std::time::Duration;

use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa, KeyPair,
    SerialNumber, date_time_ymd,
};
use rustls::OtherError;
use rustls::crypto::aws_lc_rs;
use tablepro_core::{TlsConfig, TlsFailure, TlsMode};

use super::*;
use crate::tls::classify;
use crate::tls::client_config::verifier;

const SERVER: &str = "db.internal";

const IN_2026: u64 = 1_780_272_000;
const IN_2027: u64 = 1_811_808_000;

struct Issue {
    serial: u64,
    purpose: Option<ExtendedKeyUsagePurpose>,
    valid_to: (i32, u8, u8),
}

const SERVER_CERTIFICATE: Issue = Issue {
    serial: 1,
    purpose: Some(ExtendedKeyUsagePurpose::ServerAuth),
    valid_to: (2027, 1, 1),
};

// What `openssl req -x509 -days 3650` writes: no purpose, and ten years.
const AS_OPENSSL_WRITES_IT: Issue = Issue {
    serial: 1,
    purpose: None,
    valid_to: (2035, 12, 30),
};

// Signed by itself and marked as an authority, from 2026 on.
fn self_signed(key: &KeyPair, issue: &Issue) -> rcgen::Certificate {
    let mut params = CertificateParams::new(vec![SERVER.to_owned()]).unwrap();
    params.distinguished_name = DistinguishedName::new();
    params.distinguished_name.push(DnType::CommonName, SERVER);
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params.serial_number = Some(SerialNumber::from(issue.serial));
    params.extended_key_usages = issue.purpose.iter().cloned().collect();
    params.not_before = date_time_ymd(2026, 1, 1);
    let (year, month, day) = issue.valid_to;
    params.not_after = date_time_ymd(year, month, day);
    params.self_signed(key).unwrap()
}

fn key() -> KeyPair {
    KeyPair::generate().unwrap()
}

fn at(seconds: u64) -> UnixTime {
    UnixTime::since_unix_epoch(Duration::from_secs(seconds))
}

fn chosen_file(dir: &Path, certificate: &rcgen::Certificate) -> TlsConfig {
    let path = dir.join("chosen.pem");
    std::fs::write(&path, certificate.pem()).unwrap();
    TlsConfig {
        ca_file: Some(path),
        ..TlsConfig::verify_full()
    }
}

fn in_mode(tls: &TlsConfig, mode: TlsMode) -> TlsConfig {
    TlsConfig { mode, ..tls.clone() }
}

fn refusal(tls: &TlsConfig, presented: &rcgen::Certificate, name: &'static str, now: u64) -> Option<TlsFailure> {
    verifier(tls, &Arc::new(aws_lc_rs::default_provider()))
        .unwrap()
        .unwrap()
        .verify_server_cert(presented.der(), &[], &ServerName::try_from(name).unwrap(), &[], at(now))
        .err()
        .map(|error| classify(&error).unwrap().0)
}

#[test]
fn a_chosen_certificate_marked_as_an_authority_is_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let certificate = self_signed(&key(), &SERVER_CERTIFICATE);
    let tls = chosen_file(dir.path(), &certificate);

    for mode in [TlsMode::VerifyFull, TlsMode::VerifyCa] {
        assert_eq!(
            refusal(&in_mode(&tls, mode), &certificate, SERVER, IN_2026),
            None,
            "{mode:?}"
        );
    }
}

// Apple takes no server certificate without a purpose, or for more than 825 days, whoever chose it:
// https://support.apple.com/en-us/103769
#[test]
fn a_chosen_certificate_as_openssl_writes_it_is_accepted() {
    let dir = tempfile::tempdir().unwrap();
    let certificate = self_signed(&key(), &AS_OPENSSL_WRITES_IT);
    let tls = chosen_file(dir.path(), &certificate);

    for (mode, expected) in [
        (
            TlsMode::VerifyFull,
            cfg!(target_vendor = "apple").then_some(TlsFailure::Other),
        ),
        (TlsMode::VerifyCa, None),
    ] {
        assert_eq!(
            refusal(&in_mode(&tls, mode), &certificate, SERVER, IN_2026),
            expected,
            "{mode:?}"
        );
    }
}

#[test]
fn without_a_chosen_file_it_is_an_unknown_issuer() {
    let certificate = self_signed(&key(), &SERVER_CERTIFICATE);

    for mode in [TlsMode::VerifyFull, TlsMode::VerifyCa] {
        assert_eq!(
            refusal(&in_mode(&TlsConfig::verify_full(), mode), &certificate, SERVER, IN_2026),
            Some(TlsFailure::UnknownIssuer),
            "{mode:?}"
        );
    }
}

#[test]
fn another_certificate_with_the_same_subject_and_key_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let key = key();
    let tls = chosen_file(dir.path(), &self_signed(&key, &SERVER_CERTIFICATE));
    let other = self_signed(
        &key,
        &Issue {
            serial: 2,
            ..SERVER_CERTIFICATE
        },
    );

    // Security takes the other one as signed by the chosen authority, whose key it was signed with.
    let under_verify_identity = (!cfg!(target_vendor = "apple")).then_some(TlsFailure::UnknownIssuer);
    for (mode, expected) in [
        (TlsMode::VerifyFull, under_verify_identity),
        (TlsMode::VerifyCa, Some(TlsFailure::UnknownIssuer)),
    ] {
        assert_eq!(
            refusal(&in_mode(&tls, mode), &other, SERVER, IN_2026),
            expected,
            "{mode:?}"
        );
    }
}

#[test]
fn an_expired_chosen_certificate_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let certificate = self_signed(&key(), &SERVER_CERTIFICATE);
    let tls = chosen_file(dir.path(), &certificate);

    for mode in [TlsMode::VerifyFull, TlsMode::VerifyCa] {
        assert_eq!(
            refusal(&in_mode(&tls, mode), &certificate, SERVER, IN_2027),
            Some(TlsFailure::Expired),
            "{mode:?}"
        );
    }
}

#[test]
fn a_chosen_certificate_s_name_is_checked_under_verify_identity_alone() {
    let dir = tempfile::tempdir().unwrap();
    let certificate = self_signed(&key(), &SERVER_CERTIFICATE);
    let tls = chosen_file(dir.path(), &certificate);
    let verify_ca = in_mode(&tls, TlsMode::VerifyCa);

    assert_eq!(
        refusal(&tls, &certificate, "other.internal", IN_2026),
        Some(TlsFailure::NameMismatch)
    );
    assert_eq!(refusal(&verify_ca, &certificate, "other.internal", IN_2026), None);
}

#[test]
fn a_chosen_certificate_for_clients_alone_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let certificate = self_signed(
        &key(),
        &Issue {
            purpose: Some(ExtendedKeyUsagePurpose::ClientAuth),
            ..SERVER_CERTIFICATE
        },
    );
    let tls = chosen_file(dir.path(), &certificate);

    for mode in [TlsMode::VerifyFull, TlsMode::VerifyCa] {
        assert!(
            refusal(&in_mode(&tls, mode), &certificate, SERVER, IN_2026).is_some(),
            "{mode:?}"
        );
    }
}

#[derive(Debug)]
struct Refuses(Error);

impl ServerCertVerifier for Refuses {
    fn verify_server_cert(
        &self,
        _end_entity: &CertificateDer<'_>,
        _intermediates: &[CertificateDer<'_>],
        _server_name: &ServerName<'_>,
        _ocsp_response: &[u8],
        _now: UnixTime,
    ) -> Result<ServerCertVerified, Error> {
        Err(self.0.clone())
    }

    fn verify_tls12_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Err(self.0.clone())
    }

    fn verify_tls13_signature(
        &self,
        _message: &[u8],
        _cert: &CertificateDer<'_>,
        _dss: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, Error> {
        Err(self.0.clone())
    }

    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        Vec::new()
    }
}

fn refused_as_authority() -> Error {
    CertificateError::Other(OtherError(Arc::new(webpki::Error::CaUsedAsEndEntity))).into()
}

// A platform's own verifier may take the other certificate as signed by the chosen authority. Here only the bytes count.
#[test]
fn the_wrapper_takes_no_certificate_for_its_subject_and_key() {
    let key = key();
    let other = self_signed(
        &key,
        &Issue {
            serial: 2,
            ..SERVER_CERTIFICATE
        },
    );
    let refused = ChosenCertificateVerifier::new(
        Arc::new(Refuses(refused_as_authority())),
        vec![self_signed(&key, &SERVER_CERTIFICATE).der().clone()],
        NameCheck::Skipped,
    )
    .verify_server_cert(
        other.der(),
        &[],
        &ServerName::try_from(SERVER).unwrap(),
        &[],
        at(IN_2026),
    );

    assert_eq!(
        refused.unwrap_err(),
        Error::InvalidCertificate(CertificateError::UnknownIssuer)
    );
}

// The dates here don't rest on webpki having read them before the mark.
#[test]
fn only_the_authority_refusal_is_replaced_and_the_dates_are_read_again() {
    let certificate = self_signed(&key(), &SERVER_CERTIFICATE);
    let outcome = |refused: Error, now| {
        ChosenCertificateVerifier::new(
            Arc::new(Refuses(refused)),
            vec![certificate.der().clone()],
            NameCheck::Checked,
        )
        .verify_server_cert(
            certificate.der(),
            &[],
            &ServerName::try_from(SERVER).unwrap(),
            &[],
            at(now),
        )
        .map(|_| ())
    };
    assert_eq!(outcome(refused_as_authority(), IN_2026), Ok(()));
    assert!(matches!(
        outcome(refused_as_authority(), IN_2027),
        Err(Error::InvalidCertificate(CertificateError::ExpiredContext { .. }))
    ));
    assert!(matches!(
        outcome(refused_as_authority(), 0),
        Err(Error::InvalidCertificate(CertificateError::NotValidYetContext { .. }))
    ));
    for other in [
        CertificateError::Revoked,
        CertificateError::UnknownIssuer,
        CertificateError::BadSignature,
        CertificateError::Other(OtherError(Arc::new(webpki::Error::EndEntityUsedAsCa))),
    ] {
        let refused = Error::from(other);
        assert_eq!(
            outcome(refused.clone(), IN_2026).unwrap_err().to_string(),
            refused.to_string()
        );
    }
}
