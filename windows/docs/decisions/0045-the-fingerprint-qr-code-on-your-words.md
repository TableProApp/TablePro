# 0045: The fingerprint QR code on Your words

- **Status**: Accepted; supersedes the Words, not codes part of [0031](0031-team-library-and-team-keys.md)
- **Date**: 2026-11-30

## Context

[0031](0031-team-library-and-team-keys.md) showed a member's own words without the QR code the Mac shows beside them, since Windows had no way to draw one and no camera path to read one. The owner or admin who confirms a member may be on a Mac, which reads the member's code through Continuity Camera ([core 0084](../../../core/docs/decisions/0084-the-mac-s-readings-of-providers-settings-and-account-keys-are-settled.md), A member's QR). [Core 0110](../../../core/docs/decisions/0110-the-core-encodes-the-fingerprint-qr-code.md) encodes the code in the core.

## Decision

- **Where.** Your words, from Show my words... on the Team keys page, shows the code beside the six words, as the Mac's Your Words sheet does, and says the person confirming can take a photo of it. The dialogs that compare another account's words show no code, as on the Mac.
- **The code.** `TableProCore.FingerprintQrModules` of `KeyFingerprint.Qr`, the text the Mac encodes.
- **Size.** `FingerprintCodeLayout` takes the largest whole number of effective pixels per module that keeps the square, with its four light modules, within the Mac's 168 points: 4 for every fingerprint, a 148-pixel square.
- **Drawing.** One `Path` whose `PathGeometry` has a rectangle per run of dark modules, black on a white `Grid` with the overlay corner radius, in every theme.
- **Accessibility.** The grid's automation peer is an Image named "QR code of your words", as the Mac labels its image, with the automation id `TeamOwnWordsCode`.
- **Reading a code.** Still the Mac's only. An owner or admin on Windows compares words.

## Rationale

- Windows scales by steps of 25%, so 4 effective pixels a module are 5, 6, 7 or 8 physical pixels, and the edges stay sharp with no bitmap drawn again per display scale.
- One geometry for every run leaves no anti-aliased seam between neighbouring modules, which separate shapes would.
- A Grid and a Path have no automation peer, so the code would not exist for a screen reader without one.

## Consequences

- A member on Windows can be confirmed from a Mac by photo, as a member on a Mac can.
- The UI tests run signed out and never reach the dialog; `FingerprintCodeLayoutTests` cover the size and runs, and the interop tests check the modules against CoreImage's.

## Alternatives considered

- **An `Image` of a bitmap.** It has an automation peer of its own, but stays sharp only when drawn again for each display scale, since WinUI scales an image smoothly.
- **An `Image` of an `SvgImageSource`.** It needs an SVG the core does not write, read from a stream at each show.
- **A `Rectangle` per module.** About 400 elements, and anti-aliased seams where they meet.
