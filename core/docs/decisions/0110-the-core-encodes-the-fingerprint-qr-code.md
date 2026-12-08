# 0110: The core encodes the fingerprint QR code

- **Status**: Accepted; amends 0056; how the text is split into segments amended by 0123
- **Date**: 2026-11-30

## Context

[0056](0056-end-to-end-keys-per-account-and-device.md), Pins, has one device show `TPF1:` and the 52 Base32 symbols of an account's fingerprint as a QR code, and another read it. The Mac draws the code with CoreImage's `CIQRCodeGenerator` at error correction level M inside a four-module light margin, and reads one through Continuity Camera with Vision ([0084](0084-the-mac-s-readings-of-providers-settings-and-account-keys-are-settled.md), A member's QR). WinUI and GTK have no QR encoder, so the Windows app showed words only (windows 0031) and the Linux app shows no code.

## Decision

- **Where.** `tablepro_keys::fingerprint::qr_modules` encodes a `TPF1:` text and refuses any other with `keys.encoding`. The FFI gives it as `fingerprint_qr_modules(text) -> QrModulesInfo`, which an app calls with `FingerprintInfo.qr`.
- **The code.** Level M, in the smallest version that holds the text, with the segment modes that keep it smallest, as CoreImage picks them. A fingerprint's text is always 57 characters of the alphanumeric set, so every code is version 3, 29 modules to a side.
- **What crosses.** The modules only: `size` and `dark`, row by row from the top left, with no quiet zone. Each app draws them with its own toolkit, dark on light in either theme, inside at least four light modules, as ISO/IEC 18004 asks.
- **The encoder.** The `qrcode` crate with no default features, so no image, SVG or file renderer comes in.

## Rationale

- A reader compares the text, so any valid code of `TPF1:...` reads the same in Vision or a phone's camera. Encoders may pick another mask for the same text and still be read alike: on 30 random fingerprints `qrcode` matched CoreImage's modules on 15 and `qrcodegen` on 21. The tests pin one text whose code is CoreImage's module for module.
- Modules leave each app to size the code, snap it to its pixels and label it for accessibility in its own toolkit, and keep any renderer out of the core.

## Consequences

- Windows shows the code on Your words ([windows 0045](../../../windows/docs/decisions/0045-the-fingerprint-qr-code-on-your-words.md)). Linux can show it the same way once it shows the words.
- The Mac keeps CoreImage. Moving it to the core changes nothing a reader sees.
- `qrcode` joins the crates every app that links `tablepro-keys` lists in its notices.
- Reading a code stays the Mac's: no app reads one through the core.

## Alternatives considered

- **An SVG or a bitmap from the core.** `qrcode` can write either, but the size, the pixel snapping and the accessible name are the app's, and a bitmap blurs when a toolkit scales it.
- **`qrcodegen`.** No dependencies either, and closer to CoreImage's masks on the sample, but MIT only and less used; `qrcode` is MIT or Apache-2.0, as most of the tree, and released more recently.
- **An encoder in each app.** WinUI and GTK have none, so each would add its own library and its own reading of level and version.
