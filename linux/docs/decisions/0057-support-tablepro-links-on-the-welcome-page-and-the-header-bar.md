# 0057: Support TablePro links on the welcome page and the header bar

- **Status**: Accepted; amends 0049
- **Date**: 2026-12-15

## Context

[0049](0049-the-license-ask-stays-until-dismissed.md) put Support TablePro in the primary menu, for everyone, and left the license ask as the only prompt. The maintainer decided that all three apps show someone who has not paid a quiet, standing Support TablePro link on the welcome page and in the main window's toolbar, which on Linux is the workspace's header bar, and that it opens what the menu item opens. `AccountHandle::has_paid` is unknown until the account has restored its sign-in, and until then a person who paid reads as signed out. The application's one `on_paid` hook belongs to the license ask, holds one closure, fires only on becoming paid and follows the status alone, so it misses the restore and a sign-out.

## Decision

The picker page ends in a Support TablePro link, and the workspace's header bar has a Support TablePro button at its end. Both show only while `has_paid` is `Some(false)` and open the primary menu's dialog with their own referrer.

## How it works

- **Widgets.** The picker's is a `GtkButton` with libadwaita's `link` and `caption` style classes, which Adwaita draws as a small link, in a bottom bar of its `AdwToolbarView`. The workspace's is a plain text `GtkButton` at the end of the content's `AdwHeaderBar`, which draws it flat, as the HIG describes a header bar's text button. A button keeps the role a screen reader announces for an action that opens a dialog.
- **Width.** The header button sits in an `AdwBin` that the breakpoints hide below 1100sp, where the header has no room for it beside an open assistant. The main menu keeps Support TablePro at every width. The slot, not the button, takes the setters, so a breakpoint that ends never brings back a link the account took away.
- **Who sees them.** `AppServices` keeps a `watch` of whether the links show. `follow_support_prompt` sets it from `has_paid` on every change of the status, the start and the restore, so a restore that lands after the status's first change still shows them, and a sign-out brings them back. Each page follows it through a `WatchForwarder`.
- **Referrer.** `app.support` takes the referrer code of the place it opened from: `app-support` from the menu, `app-welcome` from the picker and `app-sidebar` from the header bar. The code names the main window's standing link, and a code never changes once shipped ([core 0099](../../../core/docs/decisions/0099-the-license-ask-and-purchase-links-come-from-the-core.md)). Buy a License and Sponsor on GitHub send and open that code.
- **The menu item.** Unchanged and shown to everyone, as 0049 decided: it is how someone who paid reaches the thanks and GitHub Sponsors.

## Consequences

- Someone who has not paid has two links that never interrupt. Someone who paid, or whose account has not restored or could not start, sees neither.
- A window narrower than 1100sp shows no header button.
- The site counts `app-welcome` and `app-sidebar` from Linux too.

## Alternatives considered

- **The foot of the sidebar.** Tried first; the maintainer found it out of place there.
- **A second `on_paid` caller.** The hook holds one closure, so it would drop the license ask's.
- **`GtkLinkButton`.** It is a link to a URI, which it opens itself; this link opens a dialog.
- **The `link` style in the header bar.** A header bar's controls are buttons, and Adwaita already draws a text button there flat.
