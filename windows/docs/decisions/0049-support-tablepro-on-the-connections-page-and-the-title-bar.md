# 0049: Support TablePro on the Connections page and the title bar

- **Status**: Accepted; amends [0032](0032-support-ask-from-the-core.md)
- **Date**: 2026-12-15

## Context

[0032](0032-support-ask-from-the-core.md) put Support TablePro in the Help menu, for everyone, and left the license ask as the only prompt. The maintainer decided that all three apps show someone who has not paid a quiet, standing Support TablePro entry point on the welcome page and in the main window, that it opens what the menu item opens, and that in the main window it is an icon only, in a colour of its own. `Workbench.HasPaid` is null until the account has restored, and until then a person who paid must not see it flash.

## Decision

The Connections page shows a Support TablePro link, and a workspace in front shows a pink heart button at the end of the title bar's right header, after the environment label. Both show only while `SupportPrompt.Shows(HasPaid)` is true and open the Help menu's dialog with their own referrer.

## How it works

- **The heart.** A `Button` on `SubtleButtonStyle`, 40 by 32, holding a `FontIcon` with HeartFill (U+EB52), which Segoe Fluent Icons and Segoe MDL2 Assets both carry. `EngineIcons.Tint` paints it in the app's pink (`ConnectionColor_pink`) in Light and Dark and clears its foreground in a contrast theme, so it inverts with the button.
- **Name.** Support TablePro is its tooltip and its accessible name, from `Resources.resw`.
- **Width.** It shows while the title bar is at least 1000 DIP wide. The subtitle and the right header sit in `Auto` columns with no maximum, so no smaller width leaves room for every connection name and set of tags. The window opens at 1280 DIP.
- **Who sees them.** `MainWindow` follows `AccountChanged`; the Connections page follows it too.
- **Referrer.** `app-welcome` from the Connections page and `app-sidebar` from the heart, the code of the main window's standing link on every platform; a code never changes once shipped.

## Consequences

- Someone who has not paid has two entry points that never interrupt. Someone who paid, or whose account has not restored, sees neither.
- Any right header makes the title bar 48 px, so for someone who has not paid a workspace's title bar is always the taller height.
- The Help menu item is unchanged and shown to everyone.

## Alternatives considered

- **A text button in the title bar.** Fluent asks for icons with tooltips in command areas, and the maintainer wanted an icon in a colour of its own.
- **The bottom of the object tree.** The maintainer found it out of place.
- **A tab's command bar.** It holds that tab's commands only, and not every tab kind has one; [0004](0004-app-shell.md) makes the title bar and the menu bar the band the macOS toolbar is.
