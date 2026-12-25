#![expect(clippy::expect_used, reason = "a file the crate does not ship fails the test")]

use sha2::{Digest, Sha256};

/// The amalgamation, checked byte for byte against the one `./configure && make sqlite3.c` writes
/// from SQLCipher's release archive, whose SHA-256 is
/// da37fa00352b7f95fbea49edbe564bceb6279ba780fe011caf6c3bf4d9807089. A new version is checked the
/// same way before its hash goes here (core ADR 0150).
const AMALGAMATION: &str = "0f8237c71c862d8d57fbc93cfda5e275d19b5f40730b01290737cd86a133d319";
const HEADER: &str = "7112a45d5602ab2c4e2905b4ca64999fbc27a878a86b46d19251d078ad36eee6";

fn sha256(name: &str) -> String {
    let bytes = std::fs::read(sqlcipher_src::source_dir().join(name)).expect("the crate ships it");
    hex::encode(Sha256::digest(bytes))
}

#[test]
fn the_source_is_the_one_checked_against_the_release() {
    assert_eq!(sha256(sqlcipher_src::SOURCE_FILE), AMALGAMATION);
    assert_eq!(sha256(sqlcipher_src::HEADER_FILE), HEADER);
}
