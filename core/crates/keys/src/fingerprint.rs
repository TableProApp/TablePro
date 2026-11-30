use crate::KeysError;
use crate::base32;
use crate::crypto;
use crate::encoding::{AccountId, Frame, Label, Origin};
use crate::keys::Ed25519Public;
use crate::words;

pub const FINGERPRINT_WORDS: usize = 6;
pub const QR_PREFIX: &str = "TPF1:";

// f = HKDF-SHA256(salt = none, IKM = IK pub, info = LP("tablepro/v1/fingerprint") || LP("tp1") || LP(origin) || LP(account)).
pub fn fingerprint(origin: &Origin, account: AccountId, ik: &Ed25519Public) -> Result<[u8; 32], KeysError> {
    let mut info = Frame::new(Label::Fingerprint);
    info.origin(origin).id(account.0);
    crypto::hkdf32(&ik.0, &info.finish()?).map(|okm| *okm)
}

// Words 0 to 5 of f, about 77 bits.
pub fn fingerprint_words(fingerprint: &[u8; 32]) -> Vec<&'static str> {
    words::words(fingerprint, FINGERPRINT_WORDS)
}

// `TPF1:` and the 52 Base32 symbols of f, upper case and ungrouped, its last 4 bits zero.
pub fn qr_text(fingerprint: &[u8; 32]) -> String {
    format!("{QR_PREFIX}{}", base32::encode(fingerprint))
}

// Row by row from the top left with no quiet zone: each app draws the four light modules ISO/IEC 18004 asks for.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct QrModules {
    pub size: usize,
    pub dark: Vec<bool>,
}

// Level M in the smallest version that holds the text, as the Mac's CIQRCodeGenerator draws it, so a phone or a Mac
// reads a code from any app the same.
pub fn qr_modules(text: &str) -> Result<QrModules, KeysError> {
    parse_qr(text)?;
    let code = qrcode::QrCode::with_error_correction_level(text, qrcode::EcLevel::M)
        .map_err(|_| KeysError::encoding("QR text does not fit a QR code"))?;
    Ok(QrModules {
        size: code.width(),
        dark: code
            .into_colors()
            .into_iter()
            .map(|color| color == qrcode::Color::Dark)
            .collect(),
    })
}

pub fn parse_qr(text: &str) -> Result<[u8; 32], KeysError> {
    let symbols = text
        .strip_prefix(QR_PREFIX)
        .ok_or(KeysError::encoding("QR text does not start with TPF1:"))?;
    if symbols.len() != 52 {
        return Err(KeysError::encoding("QR text is not 52 symbols"));
    }
    let bytes = base32::decode(symbols)?;
    <[u8; 32]>::try_from(bytes.as_slice()).map_err(|_| KeysError::encoding("QR text is not 32 bytes"))
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::{parse_qr, qr_modules, qr_text};

    #[test]
    fn qr_text_is_strict() {
        let text = qr_text(&[0xff; 32]);
        assert_eq!(text.len(), 5 + 52);
        assert!(
            text.ends_with('G'),
            "the last symbol carries one bit and four zero bits: {text}"
        );
        assert_eq!(parse_qr(&text).unwrap(), [0xff; 32]);
        assert!(parse_qr(&text.replace("TPF1:", "TPF2:")).is_err());
        assert!(
            parse_qr(&format!("{}H", &text[..text.len() - 1])).is_err(),
            "non-zero final bits"
        );
        assert!(
            parse_qr(&text.to_lowercase().replace("tpf1:", "TPF1:")).is_err(),
            "lower case"
        );
        assert!(parse_qr(&text[..text.len() - 1]).is_err());
    }

    // The code macOS's CIQRCodeGenerator draws for this text at level M, its one-module margin cut off.
    const CORE_IMAGE_CODE: [&str; 29] = [
        "#######..#..#..#.#..#.#######",
        "#.....#.#.#.#..#.####.#.....#",
        "#.###.#...#..####.##..#.###.#",
        "#.###.#..#..####.###..#.###.#",
        "#.###.#.##.#.##.#..##.#.###.#",
        "#.....#..#..#.#.###...#.....#",
        "#######.#.#.#.#.#.#.#.#######",
        "..........#.#.#...###........",
        "#.#.#.#..#..#..#.###....#..#.",
        "###.##..##.#..######.....#..#",
        "#....###..#...##.##.#.#.#.##.",
        "#...#..###.###.#.###...##.#..",
        "...##.###.....#...##...###...",
        ".###.#..#.#.##.##.##.#####.#.",
        "....####..##..##...#...##..##",
        ".###...#.###.#.#.##.#.#..#...",
        "#.#.####.##.#.#...##.###..###",
        "..##.#.##.##...#####.###.####",
        "#.#######.#.##..###.....#.#.#",
        ".####....#.##...#.##.##..##.#",
        "#..#..#.#......##..########.#",
        "........#.####.###..#...#.#..",
        "#######.......##...##.#.####.",
        "#.....#..#.######..##...##.#.",
        "#.###.#.#.....#..#..#####.##.",
        "#.###.#..####.######..####...",
        "#.###.#.####..........#..#..#",
        "#.....#....##....#.######.###",
        "#######.#######..#..#####...#",
    ];

    #[test]
    fn qr_modules_match_the_macs_code() {
        let modules = qr_modules("TPF1:7ZQ3M0V9K2H8T4XWB6N1C5RYD7JA3G9PFE2S8KMV0QHT4WXA9BC0").unwrap();

        let rows: Vec<String> = modules
            .dark
            .chunks(modules.size)
            .map(|row| row.iter().map(|&dark| if dark { '#' } else { '.' }).collect())
            .collect();
        assert_eq!(rows, CORE_IMAGE_CODE);
    }

    #[test]
    fn qr_modules_refuse_text_that_is_not_a_fingerprint_code() {
        let text = qr_text(&[0xff; 32]);

        for wrong in [
            String::new(),
            text.replace("TPF1:", "TPF2:"),
            text.to_lowercase(),
            format!("{text} "),
        ] {
            assert_eq!(qr_modules(&wrong).unwrap_err().code(), "keys.encoding", "{wrong:?}");
        }
    }

    proptest! {
        #[test]
        fn qr_round_trips(bytes in any::<[u8; 32]>()) {
            prop_assert_eq!(parse_qr(&qr_text(&bytes)).unwrap(), bytes);
        }

        // Every fingerprint is the same length in the same alphabet, so every code is version 3.
        #[test]
        fn qr_modules_are_version_3(bytes in any::<[u8; 32]>()) {
            let modules = qr_modules(&qr_text(&bytes)).unwrap();
            prop_assert_eq!(modules.size, 29);
            prop_assert_eq!(modules.dark.len(), 29 * 29);
        }
    }
}
