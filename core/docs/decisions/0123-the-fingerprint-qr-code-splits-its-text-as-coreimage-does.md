# 0123: The fingerprint QR code splits its text as CoreImage does

- **Status**: Accepted; amends 0110
- **Date**: 2026-12-08

## Context

[0110](0110-the-core-encodes-the-fingerprint-qr-code.md) has `qr_modules` encode at level M in the smallest version, with the segment modes that keep the text smallest, as CoreImage picks them, so that every fingerprint is version 3. It called `QrCode::with_error_correction_level`, whose optimizer merges segments greedily from the left. A text with short digit runs kept segments whose headers cost more than they saved: `TPF1:0004A1200312A000493G000000050A1010110000A00000000C00` took 365 bits, past the 352 of version 3 at M, and became version 4. A property test found it on 2026-12-08. The Mac's `CIQRCodeGenerator` draws that text as version 3, in one alphanumeric segment.

## Decision

- `qr_modules` splits the text into numeric and alphanumeric segments itself: the fewest bits, and on a tie the split with the most characters in numeric segments.
- The `qrcode` crate writes those segments in the smallest version from 1 that holds them, with its error correction and its mask.

## Rationale

`CIQRCodeGenerator` at level M on macOS 27.0.1, read back module by module for 3,044 fingerprints, about half from random bytes and half from mostly zero bytes:

- Every code is version 3.
- Every split is a fewest-bits split. In each of the 130 ties it is the one with the most characters in numeric segments, and that one was never tied itself.
- The crate's optimizer split 906 of them otherwise and gave 22 version 4.

With the split the same, the core's code is CoreImage's module for module whenever both pick the same mask: 1,623 of 3,044, against 1,041 before. CoreImage's mask choice follows none of the penalty rules tried: ISO/IEC 18004's picks its mask for 74% of them, ZXing's, libqrencode's and the crate's for about 53%. 0110 already lets the mask differ, since a reader compares the text.

## Consequences

- Every fingerprint code is version 3, 29 modules to a side, on Windows as on the Mac.
- The crate's segment optimizer is no longer used, so a `qrcode` upgrade cannot change the split.
- The tests pin CoreImage's code for the text that became version 4 and for a tie.
