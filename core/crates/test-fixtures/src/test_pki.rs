use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};

use rcgen::{
    BasicConstraints, CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, IsCa, Issuer, KeyPair,
    KeyUsagePurpose,
};
use tempfile::TempDir;

use crate::{FixtureError, PkiAlgorithm, PkiFile};

// How the server's certificate is signed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ServerSigner {
    Ca,
    // Marked as an authority, as `openssl req -x509` marks what it makes.
    Itself,
    ItselfAsLeaf,
}

pub struct TestPki {
    dir: TempDir,
    algorithm: PkiAlgorithm,
    signer: ServerSigner,
}

impl TestPki {
    pub const SERVER_NAMES: [&'static str; 2] = ["localhost", "db.tablepro.test"];
    pub const CLIENT_COMMON_NAME: &'static str = "tablepro_client";

    pub fn generate() -> Result<Self, FixtureError> {
        Self::generate_with(PkiAlgorithm::default())
    }

    pub fn generate_with(algorithm: PkiAlgorithm) -> Result<Self, FixtureError> {
        Self::build(algorithm, ServerSigner::Ca)
    }

    /// A server certificate signed with its own key and marked as an
    /// authority, as `openssl req -x509` makes one, which nothing vouches
    /// for until a client trusts that certificate itself. The CA still
    /// issues the client certificate. `ca.pem` holds the CA certificate
    /// and then the server's, so a server that checks its peers or itself
    /// against it trusts both.
    pub fn generate_self_signed() -> Result<Self, FixtureError> {
        Self::build(PkiAlgorithm::default(), ServerSigner::Itself)
    }

    /// `generate_self_signed` without the mark, as other tools make one.
    pub fn generate_self_signed_leaf() -> Result<Self, FixtureError> {
        Self::build(PkiAlgorithm::default(), ServerSigner::ItselfAsLeaf)
    }

    fn build(algorithm: PkiAlgorithm, signer: ServerSigner) -> Result<Self, FixtureError> {
        let (ca_pem, ca) = certificate_authority("TablePro Test CA", algorithm)?;
        let (unrelated_ca_pem, _) = certificate_authority("Unrelated Test CA", algorithm)?;

        let server_key = KeyPair::generate_for(algorithm.signature_algorithm())?;
        let mut server = CertificateParams::new(Self::SERVER_NAMES.map(str::to_owned).to_vec())?;
        server.distinguished_name = common_name(Self::SERVER_NAMES[0]);
        server.key_usages = leaf_key_usages(algorithm);
        server.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        if signer == ServerSigner::Itself {
            server.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
            server.key_usages.push(KeyUsagePurpose::KeyCertSign);
        }
        let server_pem = match signer {
            ServerSigner::Itself | ServerSigner::ItselfAsLeaf => server.self_signed(&server_key)?.pem(),
            ServerSigner::Ca => server.signed_by(&server_key, &ca)?.pem(),
        };

        let client_key = KeyPair::generate_for(algorithm.signature_algorithm())?;
        let mut client = CertificateParams::new(Vec::<String>::new())?;
        client.distinguished_name = common_name(Self::CLIENT_COMMON_NAME);
        client.key_usages = leaf_key_usages(algorithm);
        client.extended_key_usages = vec![ExtendedKeyUsagePurpose::ClientAuth];
        let client_certificate = client.signed_by(&client_key, &ca)?;

        let trusted = match signer {
            ServerSigner::Itself | ServerSigner::ItselfAsLeaf => format!("{ca_pem}{server_pem}"),
            ServerSigner::Ca => ca_pem,
        };

        let pki = Self {
            dir: tempfile::tempdir()?,
            algorithm,
            signer,
        };
        pki.write(PkiFile::Ca, trusted.as_bytes())?;
        pki.write(PkiFile::UnrelatedCa, unrelated_ca_pem.as_bytes())?;
        pki.write(PkiFile::ServerCertificate, server_pem.as_bytes())?;
        pki.write(PkiFile::ServerKey, server_key.serialize_pem().as_bytes())?;
        pki.write(PkiFile::ClientCertificate, client_certificate.pem().as_bytes())?;
        pki.write(PkiFile::ClientKey, client_key.serialize_pem().as_bytes())?;
        Ok(pki)
    }

    pub fn dir(&self) -> &Path {
        self.dir.path()
    }

    pub fn algorithm(&self) -> PkiAlgorithm {
        self.algorithm
    }

    pub fn is_self_signed(&self) -> bool {
        self.signer != ServerSigner::Ca
    }

    pub fn path(&self, file: PkiFile) -> PathBuf {
        self.dir.path().join(file.file_name())
    }

    pub fn read(&self, file: PkiFile) -> Result<Vec<u8>, FixtureError> {
        Ok(std::fs::read(self.path(file))?)
    }

    fn write(&self, file: PkiFile, contents: &[u8]) -> Result<(), FixtureError> {
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut options, if file.is_private_key() { 0o600 } else { 0o644 });
        let mut handle = options.open(self.path(file))?;
        handle.write_all(contents)?;
        Ok(())
    }
}

fn certificate_authority(
    name: &str,
    algorithm: PkiAlgorithm,
) -> Result<(String, Issuer<'static, KeyPair>), FixtureError> {
    let key = KeyPair::generate_for(algorithm.signature_algorithm())?;
    let mut params = CertificateParams::new(Vec::<String>::new())?;
    params.distinguished_name = common_name(name);
    params.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    params.key_usages = vec![
        KeyUsagePurpose::KeyCertSign,
        KeyUsagePurpose::CrlSign,
        KeyUsagePurpose::DigitalSignature,
    ];
    let certificate = params.self_signed(&key)?;
    Ok((certificate.pem(), Issuer::new(params, key)))
}

fn leaf_key_usages(algorithm: PkiAlgorithm) -> Vec<KeyUsagePurpose> {
    if algorithm.enciphers_keys() {
        vec![KeyUsagePurpose::DigitalSignature, KeyUsagePurpose::KeyEncipherment]
    } else {
        vec![KeyUsagePurpose::DigitalSignature]
    }
}

fn common_name(name: &str) -> DistinguishedName {
    let mut distinguished_name = DistinguishedName::new();
    distinguished_name.push(DnType::CommonName, name);
    distinguished_name
}

#[cfg(test)]
#[cfg(unix)]
mod tests {
    use std::os::unix::fs::PermissionsExt;
    use std::sync::Arc;

    use rustls::client::WebPkiServerVerifier;
    use rustls::client::danger::ServerCertVerifier;
    use rustls::crypto::CryptoProvider;
    use rustls::pki_types::pem::PemObject;
    use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
    use rustls::server::WebPkiClientVerifier;
    use rustls::{CertificateError, RootCertStore};

    use super::*;

    fn provider() -> Arc<CryptoProvider> {
        Arc::new(rustls::crypto::aws_lc_rs::default_provider())
    }

    fn certificates(pki: &TestPki, file: PkiFile) -> Vec<CertificateDer<'static>> {
        CertificateDer::pem_file_iter(pki.path(file))
            .unwrap()
            .map(Result::unwrap)
            .collect()
    }

    fn roots(certificates: Vec<CertificateDer<'static>>) -> Arc<RootCertStore> {
        let mut roots = RootCertStore::empty();
        for certificate in certificates {
            roots.add(certificate).unwrap();
        }
        Arc::new(roots)
    }

    fn verify(pki: &TestPki, ca: PkiFile, server_name: &str) -> Result<(), rustls::Error> {
        verify_against(pki, certificates(pki, ca), server_name)
    }

    fn verify_against(
        pki: &TestPki,
        trusted: Vec<CertificateDer<'static>>,
        server_name: &str,
    ) -> Result<(), rustls::Error> {
        let verifier = WebPkiServerVerifier::builder_with_provider(roots(trusted), provider())
            .build()
            .unwrap();
        let server_certificate = CertificateDer::from_pem_file(pki.path(PkiFile::ServerCertificate)).unwrap();
        verifier
            .verify_server_cert(
                &server_certificate,
                &[],
                &ServerName::try_from(server_name).unwrap(),
                &[],
                UnixTime::now(),
            )
            .map(|_| ())
    }

    #[test]
    fn server_certificate_verifies_against_the_issuing_ca() {
        for algorithm in PkiAlgorithm::ALL {
            let pki = TestPki::generate_with(algorithm).unwrap();
            for name in TestPki::SERVER_NAMES {
                verify(&pki, PkiFile::Ca, name).unwrap_or_else(|error| panic!("{algorithm:?}: {error}"));
            }
            let error = verify(&pki, PkiFile::UnrelatedCa, "localhost").unwrap_err();
            assert!(
                matches!(
                    error,
                    rustls::Error::InvalidCertificate(CertificateError::UnknownIssuer)
                ),
                "{algorithm:?}: {error}"
            );
        }
    }

    fn is_unknown_issuer(outcome: &Result<(), rustls::Error>) -> bool {
        matches!(
            outcome,
            Err(rustls::Error::InvalidCertificate(CertificateError::UnknownIssuer))
        )
    }

    #[test]
    fn a_self_signed_leaf_verifies_only_against_itself() {
        for algorithm in PkiAlgorithm::ALL {
            let pki = TestPki::build(algorithm, ServerSigner::ItselfAsLeaf).unwrap();
            for name in TestPki::SERVER_NAMES {
                for trusted in [PkiFile::ServerCertificate, PkiFile::Ca] {
                    verify(&pki, trusted, name).unwrap_or_else(|error| panic!("{algorithm:?} {trusted:?}: {error}"));
                }
            }
            let issuing_ca = certificates(&pki, PkiFile::Ca)[..1].to_vec();
            let outcome = verify_against(&pki, issuing_ca, "localhost");
            assert!(is_unknown_issuer(&outcome), "{algorithm:?}: {outcome:?}");
            let outcome = verify(&pki, PkiFile::UnrelatedCa, "localhost");
            assert!(is_unknown_issuer(&outcome), "{algorithm:?}: {outcome:?}");
        }
    }

    // What the drivers' TLS has to get past, so the conformance suite's self-signed case is about it.
    #[test]
    fn webpki_alone_refuses_a_self_signed_certificate_marked_as_an_authority() {
        for algorithm in PkiAlgorithm::ALL {
            let pki = TestPki::build(algorithm, ServerSigner::Itself).unwrap();
            let refused = verify(&pki, PkiFile::ServerCertificate, "localhost").unwrap_err();
            assert!(
                format!("{refused:?}").contains("CaUsedAsEndEntity"),
                "{algorithm:?}: {refused:?}"
            );
        }
    }

    #[test]
    fn a_self_signed_pki_appends_the_server_certificate_to_the_ca_file() {
        let pki = TestPki::generate_self_signed().unwrap();
        let trusted = certificates(&pki, PkiFile::Ca);
        let server = CertificateDer::from_pem_file(pki.path(PkiFile::ServerCertificate)).unwrap();

        assert!(pki.is_self_signed());
        assert_eq!(trusted.len(), 2);
        assert_eq!(trusted[1], server);
    }

    #[test]
    fn a_self_signed_pki_still_issues_the_client_certificate_from_the_ca() {
        let pki = TestPki::generate_self_signed().unwrap();
        let issuing_ca = certificates(&pki, PkiFile::Ca)[..1].to_vec();
        let verifier = WebPkiClientVerifier::builder_with_provider(roots(issuing_ca), provider())
            .build()
            .unwrap();
        let client = CertificateDer::from_pem_file(pki.path(PkiFile::ClientCertificate)).unwrap();

        verifier.verify_client_cert(&client, &[], UnixTime::now()).unwrap();
    }

    #[test]
    fn every_certificate_is_signed_with_the_chosen_algorithm() {
        let signature_oids: [(PkiAlgorithm, &[u8]); 3] = [
            (
                PkiAlgorithm::RsaSha256,
                &[0x06, 0x09, 0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0b],
            ),
            (
                PkiAlgorithm::EcdsaP384Sha384,
                &[0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x04, 0x03, 0x03],
            ),
            (PkiAlgorithm::Ed25519, &[0x06, 0x03, 0x2b, 0x65, 0x70]),
        ];
        for (algorithm, oid) in signature_oids {
            let pki = TestPki::generate_with(algorithm).unwrap();
            assert_eq!(pki.algorithm(), algorithm);
            for file in [PkiFile::Ca, PkiFile::ServerCertificate, PkiFile::ClientCertificate] {
                let certificate = CertificateDer::from_pem_file(pki.path(file)).unwrap();
                assert!(
                    certificate.windows(oid.len()).any(|window| window == oid),
                    "{algorithm:?} {}",
                    file.file_name()
                );
            }
        }
    }

    #[test]
    fn server_certificate_rejects_an_ip_address_name() {
        let pki = TestPki::generate().unwrap();
        let error = verify(&pki, PkiFile::Ca, "127.0.0.1").unwrap_err();
        assert!(matches!(
            error,
            rustls::Error::InvalidCertificate(
                CertificateError::NotValidForName | CertificateError::NotValidForNameContext { .. }
            )
        ));
    }

    #[test]
    fn server_certificate_fails_against_unrelated_ca() {
        let pki = TestPki::generate().unwrap();
        let error = verify(&pki, PkiFile::UnrelatedCa, "localhost").unwrap_err();
        assert!(matches!(
            error,
            rustls::Error::InvalidCertificate(CertificateError::UnknownIssuer)
        ));
    }

    #[test]
    fn client_certificate_common_name_is_tablepro_client() {
        let pki = TestPki::generate().unwrap();
        let certificate = CertificateDer::from_pem_file(pki.path(PkiFile::ClientCertificate)).unwrap();
        let name = TestPki::CLIENT_COMMON_NAME.as_bytes();
        let mut attribute = vec![0x06, 0x03, 0x55, 0x04, 0x03, 0x0c, name.len() as u8];
        attribute.extend_from_slice(name);

        assert!(certificate.windows(attribute.len()).any(|window| window == attribute));
    }

    #[test]
    fn ca_file_holds_exactly_one_certificate() {
        let pki = TestPki::generate().unwrap();
        for file in [PkiFile::Ca, PkiFile::UnrelatedCa] {
            let certificates: Vec<_> = CertificateDer::pem_file_iter(pki.path(file)).unwrap().collect();
            assert_eq!(certificates.len(), 1, "{}", file.file_name());
        }
    }

    #[test]
    fn private_keys_are_written_0600() {
        let pki = TestPki::generate().unwrap();
        for file in PkiFile::ALL {
            let mode = std::fs::metadata(pki.path(file)).unwrap().permissions().mode() & 0o777;
            let expected = if file.is_private_key() { 0o600 } else { 0o644 };
            assert_eq!(mode, expected, "{}", file.file_name());
        }
    }
}
