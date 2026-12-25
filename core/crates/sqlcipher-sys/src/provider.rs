//! The cryptography SQLCipher asks for, each call handed to AWS-LC as it came.
//!
//! SQLCipher owns the format: which bytes are encrypted, under which key, and what the HMAC covers.
//! Nothing here decides any of that.

use std::ffi::{c_char, c_int, c_uchar, c_void};
use std::num::NonZeroU32;
use std::slice;

use aws_lc_rs::cipher::{
    AES_256, AES_256_KEY_LEN, DecryptingKey, DecryptionContext, EncryptingKey, EncryptionContext, UnboundCipherKey,
};
use aws_lc_rs::error::Unspecified;
use aws_lc_rs::iv::{FixedLength, IV_LEN_128_BIT};
use aws_lc_rs::{hmac, pbkdf2, rand};
use libsqlite3_sys::{SQLITE_ERROR, SQLITE_OK};

const DECRYPT: c_int = 0;
const ENCRYPT: c_int = 1;

const SHA1: c_int = 0;
const SHA256: c_int = 1;
const SHA512: c_int = 2;

type Context = *mut c_void;

/// `struct sqlcipher_provider` in SQLCipher's `sqlcipher.h`, field for field.
#[repr(C)]
pub struct Provider {
    init: Option<unsafe extern "C" fn() -> c_int>,
    shutdown: Option<unsafe extern "C" fn()>,
    get_provider_name: unsafe extern "C" fn(Context) -> *const c_char,
    add_random: unsafe extern "C" fn(Context, *const c_void, c_int) -> c_int,
    random: unsafe extern "C" fn(Context, *mut c_void, c_int) -> c_int,
    hmac: Hmac,
    kdf: Kdf,
    cipher: Cipher,
    get_cipher: unsafe extern "C" fn(Context) -> *const c_char,
    get_key_sz: unsafe extern "C" fn(Context) -> c_int,
    get_iv_sz: unsafe extern "C" fn(Context) -> c_int,
    get_block_sz: unsafe extern "C" fn(Context) -> c_int,
    get_hmac_sz: unsafe extern "C" fn(Context, c_int) -> c_int,
    ctx_init: unsafe extern "C" fn(*mut Context) -> c_int,
    ctx_free: unsafe extern "C" fn(*mut Context) -> c_int,
    fips_status: unsafe extern "C" fn(Context) -> c_int,
    get_provider_version: unsafe extern "C" fn(Context) -> *const c_char,
    next: *mut Provider,
}

type Hmac = unsafe extern "C" fn(
    Context,
    c_int,
    *const c_uchar,
    c_int,
    *const c_uchar,
    c_int,
    *const c_uchar,
    c_int,
    *mut c_uchar,
) -> c_int;

type Kdf = unsafe extern "C" fn(
    Context,
    c_int,
    *const c_uchar,
    c_int,
    *const c_uchar,
    c_int,
    c_int,
    c_int,
    *mut c_uchar,
) -> c_int;

type Cipher = unsafe extern "C" fn(
    Context,
    c_int,
    *const c_uchar,
    c_int,
    *const c_uchar,
    *const c_uchar,
    c_int,
    *mut c_uchar,
) -> c_int;

/// The function `SQLCIPHER_CRYPTO_CUSTOM` names. SQLCipher calls it once, under SQLite's own
/// initialization lock.
///
/// # Safety
///
/// `provider` is the memory SQLCipher allocated for its provider, not yet written.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn tablepro_sqlcipher_provider_setup(provider: *mut Provider) -> c_int {
    if provider.is_null() {
        return SQLITE_ERROR;
    }
    // SAFETY: the caller hands over writable memory for one Provider, which holds nothing to drop.
    unsafe {
        provider.write(Provider {
            init: None,
            shutdown: None,
            get_provider_name,
            add_random,
            random,
            hmac: authenticate,
            kdf: derive_key,
            cipher,
            get_cipher,
            get_key_sz,
            get_iv_sz,
            get_block_sz: get_iv_sz,
            get_hmac_sz,
            ctx_init: leave_context,
            ctx_free: leave_context,
            fips_status,
            get_provider_version,
            next: std::ptr::null_mut(),
        });
    }
    SQLITE_OK
}

unsafe extern "C" fn get_provider_name(_: Context) -> *const c_char {
    c"aws-lc".as_ptr()
}

unsafe extern "C" fn get_provider_version(_: Context) -> *const c_char {
    // The version of AWS-LC itself is not something aws-lc-rs tells.
    c"aws-lc-rs 1".as_ptr()
}

unsafe extern "C" fn get_cipher(_: Context) -> *const c_char {
    c"aes-256-cbc".as_ptr()
}

unsafe extern "C" fn get_key_sz(_: Context) -> c_int {
    size(AES_256_KEY_LEN)
}

unsafe extern "C" fn get_iv_sz(_: Context) -> c_int {
    size(IV_LEN_128_BIT)
}

unsafe extern "C" fn get_hmac_sz(_: Context, algorithm: c_int) -> c_int {
    hmac_algorithm(algorithm).map_or(0, |algorithm| size(algorithm.digest_algorithm().output_len))
}

unsafe extern "C" fn fips_status(_: Context) -> c_int {
    0
}

/// Every call carries all it needs, so there is no context to make or free.
unsafe extern "C" fn leave_context(_: *mut Context) -> c_int {
    SQLITE_OK
}

/// AWS-LC seeds itself from the system and takes no other seed.
unsafe extern "C" fn add_random(_: Context, _: *const c_void, _: c_int) -> c_int {
    SQLITE_OK
}

unsafe extern "C" fn random(_: Context, buffer: *mut c_void, length: c_int) -> c_int {
    // SAFETY: SQLCipher asks for `length` bytes of a buffer it owns.
    let Some(buffer) = (unsafe { output(buffer.cast(), length) }) else {
        return SQLITE_ERROR;
    };
    status(rand::fill(buffer))
}

unsafe extern "C" fn authenticate(
    _: Context,
    algorithm: c_int,
    key: *const c_uchar,
    key_size: c_int,
    first: *const c_uchar,
    first_size: c_int,
    second: *const c_uchar,
    second_size: c_int,
    out: *mut c_uchar,
) -> c_int {
    let Some(algorithm) = hmac_algorithm(algorithm) else {
        return SQLITE_ERROR;
    };
    // SAFETY: each pointer comes with the length SQLCipher read or allocated it for. The second
    // part is optional and is null when there is none.
    let (Some(key), Some(first)) = (unsafe { (input(key, key_size), input(first, first_size)) }) else {
        return SQLITE_ERROR;
    };
    let mut context = hmac::Context::with_key(&hmac::Key::new(algorithm, key));
    context.update(first);
    if !second.is_null() {
        // SAFETY: as above.
        let Some(second) = (unsafe { input(second, second_size) }) else {
            return SQLITE_ERROR;
        };
        context.update(second);
    }
    let tag = context.sign();
    let tag = tag.as_ref();
    // SAFETY: `out` holds `get_hmac_sz(algorithm)` bytes, which is the length of this tag.
    let Some(out) = (unsafe { output(out, size(tag.len())) }) else {
        return SQLITE_ERROR;
    };
    out.copy_from_slice(tag);
    SQLITE_OK
}

unsafe extern "C" fn derive_key(
    _: Context,
    algorithm: c_int,
    passphrase: *const c_uchar,
    passphrase_size: c_int,
    salt: *const c_uchar,
    salt_size: c_int,
    iterations: c_int,
    key_size: c_int,
    key: *mut c_uchar,
) -> c_int {
    let algorithm = match algorithm {
        SHA1 => pbkdf2::PBKDF2_HMAC_SHA1,
        SHA256 => pbkdf2::PBKDF2_HMAC_SHA256,
        SHA512 => pbkdf2::PBKDF2_HMAC_SHA512,
        _ => return SQLITE_ERROR,
    };
    let Some(iterations) = u32::try_from(iterations).ok().and_then(NonZeroU32::new) else {
        return SQLITE_ERROR;
    };
    // SAFETY: each pointer comes with its length, and the key is written to a buffer of its own.
    let (Some(passphrase), Some(salt), Some(key)) = (unsafe {
        (
            input(passphrase, passphrase_size),
            input(salt, salt_size),
            output(key, key_size),
        )
    }) else {
        return SQLITE_ERROR;
    };
    pbkdf2::derive(algorithm, iterations, salt, passphrase, key);
    SQLITE_OK
}

/// AES-256-CBC with no padding: a page is whole blocks already.
unsafe extern "C" fn cipher(
    _: Context,
    mode: c_int,
    key: *const c_uchar,
    key_size: c_int,
    iv: *const c_uchar,
    page: *const c_uchar,
    page_size: c_int,
    out: *mut c_uchar,
) -> c_int {
    // SAFETY: each pointer comes with its length, and an IV is `get_iv_sz` bytes.
    let (Some(key), Some(iv)) = (unsafe { (input(key, key_size), input(iv, size(IV_LEN_128_BIT))) }) else {
        return SQLITE_ERROR;
    };
    let Ok(iv) = <[u8; IV_LEN_128_BIT]>::try_from(iv) else {
        return SQLITE_ERROR;
    };
    let Ok(length) = usize::try_from(page_size) else {
        return SQLITE_ERROR;
    };
    if page.is_null() || out.is_null() {
        return SQLITE_ERROR;
    }
    // AWS-LC works in place, and SQLCipher may pass one buffer as both.
    // SAFETY: both hold `page_size` bytes, and `copy` allows them to overlap.
    unsafe { std::ptr::copy(page, out, length) };
    // SAFETY: as above, and `page` is not read again.
    let Some(out) = (unsafe { output(out, page_size) }) else {
        return SQLITE_ERROR;
    };
    status(match mode {
        ENCRYPT => encrypt(key, iv, out),
        DECRYPT => decrypt(key, iv, out),
        _ => Err(Unspecified),
    })
}

fn encrypt(key: &[u8], iv: [u8; IV_LEN_128_BIT], page: &mut [u8]) -> Result<(), Unspecified> {
    let key = EncryptingKey::cbc(UnboundCipherKey::new(&AES_256, key)?)?;
    // The IV is SQLCipher's: random for each page it writes, and stored beside it.
    key.less_safe_encrypt(page, EncryptionContext::Iv128(FixedLength::from(iv)))?;
    Ok(())
}

fn decrypt(key: &[u8], iv: [u8; IV_LEN_128_BIT], page: &mut [u8]) -> Result<(), Unspecified> {
    let key = DecryptingKey::cbc(UnboundCipherKey::new(&AES_256, key)?)?;
    key.decrypt(page, DecryptionContext::Iv128(FixedLength::from(iv)))?;
    Ok(())
}

fn hmac_algorithm(algorithm: c_int) -> Option<hmac::Algorithm> {
    match algorithm {
        SHA1 => Some(hmac::HMAC_SHA1_FOR_LEGACY_USE_ONLY),
        SHA256 => Some(hmac::HMAC_SHA256),
        SHA512 => Some(hmac::HMAC_SHA512),
        _ => None,
    }
}

fn status(outcome: Result<(), Unspecified>) -> c_int {
    match outcome {
        Ok(()) => SQLITE_OK,
        Err(Unspecified) => SQLITE_ERROR,
    }
}

/// A length the C side reads as an int. All of them are far below `c_int::MAX`.
fn size(length: usize) -> c_int {
    c_int::try_from(length).unwrap_or(0)
}

/// The bytes a C pointer and length name, or `None` for a null pointer or a negative length.
///
/// # Safety
///
/// A pointer that is not null has `length` readable bytes nobody writes while the slice lives.
unsafe fn input<'a>(pointer: *const c_uchar, length: c_int) -> Option<&'a [u8]> {
    let length = usize::try_from(length).ok()?;
    if pointer.is_null() {
        return None;
    }
    // SAFETY: the caller's.
    Some(unsafe { slice::from_raw_parts(pointer, length) })
}

/// [`input`] for a buffer to write.
///
/// # Safety
///
/// A pointer that is not null has `length` writable bytes nothing else reads or writes while the
/// slice lives.
unsafe fn output<'a>(pointer: *mut c_uchar, length: c_int) -> Option<&'a mut [u8]> {
    let length = usize::try_from(length).ok()?;
    if pointer.is_null() {
        return None;
    }
    // SAFETY: the caller's.
    Some(unsafe { slice::from_raw_parts_mut(pointer, length) })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(hex: &str) -> Vec<u8> {
        hex::decode(hex).expect("hex")
    }

    fn length(bytes: &[u8]) -> c_int {
        size(bytes.len())
    }

    fn derived(algorithm: c_int, iterations: c_int, key_size: usize) -> Vec<u8> {
        let mut key = vec![0; key_size];
        let status = unsafe {
            derive_key(
                std::ptr::null_mut(),
                algorithm,
                b"password".as_ptr(),
                8,
                b"salt".as_ptr(),
                4,
                iterations,
                length(&key),
                key.as_mut_ptr(),
            )
        };
        assert_eq!(status, SQLITE_OK);
        key
    }

    // RFC 6070 for SHA-1; the SHA-2 values are the ones hashlib.pbkdf2_hmac gives.
    #[test]
    fn a_passphrase_becomes_the_key_the_published_vectors_name() {
        assert_eq!(
            derived(SHA1, 4096, 20),
            bytes("4b007901b765489abead49d926f721d065a429c1")
        );
        assert_eq!(
            derived(SHA256, 4096, 32),
            bytes("c5e478d59288c841aa530db6845c4c8d962893a001ce4e11a4963873aa98134a")
        );
        assert_eq!(
            derived(SHA512, 4096, 32),
            bytes("d197b1b33db0143e018b12f3d1d1479e6cdebdcc97c5c0f87f6902e072f457b5")
        );
    }

    // RFC 2202 and RFC 4231, test case 2, with the message in the two parts SQLCipher sends.
    #[test]
    fn a_page_is_authenticated_as_the_published_vectors_say() {
        let vectors = [
            (SHA1, "effcdf6ae5eb2fa2d27416d5f184df9c259a7c79"),
            (
                SHA256,
                "5bdcc146bf60754e6a042426089575c75a003f089d2739839dec58b964ec3843",
            ),
            (
                SHA512,
                "164b7a7bfcf819e2e395fbe73b56e0a387bd64222e831fd610270cd7ea2505549758bf75c05a994a6d034f65f8f0e6fdcaeab1a34d4a6b4b636e070a38bce737",
            ),
        ];
        for (algorithm, expected) in vectors {
            let expected = bytes(expected);
            assert_eq!(
                unsafe { get_hmac_sz(std::ptr::null_mut(), algorithm) },
                length(&expected)
            );
            let mut tag = vec![0; expected.len()];
            let first = b"what do ya want ";
            let second = b"for nothing?";
            let status = unsafe {
                authenticate(
                    std::ptr::null_mut(),
                    algorithm,
                    b"Jefe".as_ptr(),
                    4,
                    first.as_ptr(),
                    length(first),
                    second.as_ptr(),
                    length(second),
                    tag.as_mut_ptr(),
                )
            };
            assert_eq!(status, SQLITE_OK);
            assert_eq!(tag, expected);
        }
    }

    // NIST SP 800-38A, F.2.5 and F.2.6, the first two blocks.
    #[test]
    fn a_page_is_encrypted_as_the_published_vectors_say() {
        let key = bytes("603deb1015ca71be2b73aef0857d77811f352c073b6108d72d9810a30914dff4");
        let iv = bytes("000102030405060708090a0b0c0d0e0f");
        let plain = bytes("6bc1bee22e409f96e93d7e117393172aae2d8a571e03ac9c9eb76fac45af8e51");
        let encrypted = bytes("f58c4c04d6e5f1ba779eabfb5f7bfbd69cfc4e967edb808d679f777bc6702c7d");

        for (mode, from, to) in [(ENCRYPT, &plain, &encrypted), (DECRYPT, &encrypted, &plain)] {
            let mut out = vec![0; from.len()];
            let status = unsafe {
                cipher(
                    std::ptr::null_mut(),
                    mode,
                    key.as_ptr(),
                    length(&key),
                    iv.as_ptr(),
                    from.as_ptr(),
                    length(from),
                    out.as_mut_ptr(),
                )
            };
            assert_eq!(status, SQLITE_OK);
            assert_eq!(&out, to);
        }
    }

    #[test]
    fn what_sqlcipher_does_not_name_is_refused() {
        let mut out = [0; 64];
        let status = unsafe {
            derive_key(
                std::ptr::null_mut(),
                9,
                b"k".as_ptr(),
                1,
                b"s".as_ptr(),
                1,
                1,
                32,
                out.as_mut_ptr(),
            )
        };
        assert_eq!(status, SQLITE_ERROR);
        assert_eq!(unsafe { get_hmac_sz(std::ptr::null_mut(), 9) }, 0);
        assert_eq!(
            unsafe { random(std::ptr::null_mut(), std::ptr::null_mut(), 8) },
            SQLITE_ERROR
        );
    }
}
