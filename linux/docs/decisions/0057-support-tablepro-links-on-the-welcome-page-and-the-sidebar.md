# 0057: Support TablePro links on the welcome page and the sidebar

- **Status**: Accepted; amends 0049
- **Date**: 2026-12-15

## Context

[0049](0049-the-license-ask-stays-until-dismissed.md) put Support TablePro in the primary menu, for everyone, and left the license ask as the only prompt. On 2026-12-14 the maintainer decided that all three apps show someone who has not paid a quiet, standing Support TablePro link on the welcome page and at the foot of the main window's sidebar, which opens what the menu item opens. `AccountHandle::has_paid` is unknown until the account has restored its sign-in, and until then a person who paid reads as signed out. The application's one `on_paid` hook belongs to the license ask, holds one closure, fires only on becoming paid and follows the status alone, so it misses the restore and a sign-out.

## Decision

The picker page and the sidebar each end in a Support TablePro link, shown only while `has_paid` is `Some(false)`, which opens the primary menu's dialog with its own referrer.

## How it works

- **Widget.** A `GtkButton` with libadwaita's `link` and `caption` style classes, which Adwaita draws as a small link. A button keeps the role a screen reader announces for an action that opens a dialog. The picker's is a bottom bar of its `AdwToolbarView`; the sidebar's is a second bottom bar of `sidebar_root`, under the tree's action bar, whose reveal rule is unchanged.
- **Who sees them.** `AppServices` keeps a `watch` of whether the links show. `follow_support_prompt` sets it from `has_paid` on every change of the status, the start and the restore, so a restore that lands after the status's first change still shows them, and a sign-out brings them back. Each page follows it through a `WatchForwarder`.
- **Referrer.** `app.support` takes the referrer code of the place it opened from: `app-support` from the menu, `app-welcome` from the picker and `app-sidebar` from the sidebar. Buy a License and Sponsor on GitHub send and open that code.
- **The menu item.** Unchanged and shown to everyone, as 0049 decided: it is how someone who paid reaches the thanks and GitHub Sponsors.

## Consequences

- Someone who has not paid has two links that never interrupt. Someone who paid, or whose account has not restored or could not start, sees neither.
- The site counts `app-welcome` and `app-sidebar` from Linux too.

## Alternatives considered

- **A second `on_paid` caller.** The hook holds one closure, so it would drop the license ask's.
- **`GtkLinkButton`.** It is a link to a URI, which it opens itself; this link opens a dialog.
- **The link inside the tree's action bar.** The bar shows only in the Tables scope while one of its buttons does, and the link would go with it.
