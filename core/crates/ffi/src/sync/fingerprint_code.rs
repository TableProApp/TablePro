// The QR code of an account's fingerprint (core ADR 0110), for an app that draws it with its own toolkit.

use tablepro_keys::fingerprint;

use crate::error::CoreError;

// Row by row from the top left with no quiet zone, so each app draws the light margin at its own scale.
#[derive(Debug, Clone, PartialEq, Eq, uniffi::Record)]
pub struct QrModulesInfo {
    pub size: u32,
    pub dark: Vec<bool>,
}

// Fails with keys.encoding for text that is not a `FingerprintInfo.qr`, so no other payload shows as a fingerprint.
#[uniffi::export]
pub fn fingerprint_qr_modules(text: String) -> Result<QrModulesInfo, CoreError> {
    let modules = fingerprint::qr_modules(&text).map_err(|error| CoreError::failed(error.code(), error.to_string()))?;
    let size = u32::try_from(modules.size).map_err(|_| CoreError::failed("keys.encoding", "QR code too large"))?;
    Ok(QrModulesInfo {
        size,
        dark: modules.dark,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_fingerprint_code_crosses_as_its_modules() {
        let modules =
            fingerprint_qr_modules("TPF1:7ZQ3M0V9K2H8T4XWB6N1C5RYD7JA3G9PFE2S8KMV0QHT4WXA9BC0".to_owned()).unwrap();

        assert_eq!(modules.size, 29);
        assert_eq!(modules.dark.len(), 29 * 29);
        assert_eq!(&modules.dark[..8], [true, true, true, true, true, true, true, false]);
    }

    #[test]
    fn other_text_fails_with_the_keys_code() {
        let error = fingerprint_qr_modules("https://tablepro.app".to_owned()).unwrap_err();

        assert_eq!(error.code(), "keys.encoding");
    }
}
