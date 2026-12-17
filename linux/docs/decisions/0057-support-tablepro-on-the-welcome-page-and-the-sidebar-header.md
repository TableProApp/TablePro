# 0057: Support TablePro on the welcome page and the sidebar header

- **Status**: Accepted; amends 0049
- **Date**: 2026-12-15

## Context

[0049](0049-the-license-ask-stays-until-dismissed.md) put Support TablePro in the primary menu, for everyone, and left the license ask as the only prompt. The maintainer decided that all three apps show someone who has not paid a quiet, standing Support TablePro entry point on the welcome page and in the main window, that it opens what the menu item opens, and that in the main window it is an icon only, in a colour of its own. `AccountHandle::has_paid` is unknown until the account has restored its sign-in, and until then a person who paid reads as signed out. The application's one `on_paid` hook belongs to the license ask, holds one closure, fires only on becoming paid and follows the status alone, so it misses the restore and a sign-out.

## Decision

The picker page ends in a Support TablePro link, and the workspace's sidebar header has a pink heart button just left of the Main Menu. Both show only while `has_paid` is `Some(false)` and open the primary menu's dialog with their own referrer.

## Rationale

- The [GNOME HIG on header bars](https://developer.gnome.org/hig/patterns/containers/header-bars.html) says text-only buttons "should generally be avoided for primary window header bars", and that a label-only button does not get the header bar's flat look. A button with an icon only is drawn flat there automatically.
- The HIG places menus at the end of a header bar and says "Primary window header bar controls should all have tooltips." The heart sits beside the Main Menu, the window's other app-wide control, with Support TablePro as its tooltip and accessible name.
- The sidebar header holds two buttons at its start and the Main Menu at its end, so one more icon fits at every width the sidebar takes, with no breakpoint.
- A fixed colour sets the heart apart from the header's commands without libadwaita's `.suggested-action` or `.destructive-action`, which mean a view's main action and a destructive one.

## Consequences

- Someone who has not paid has two entry points that never interrupt. Someone who paid, or whose account has not restored or could not start, sees neither.
- Below 600sp the sidebar lies over the content and hides until opened, and the heart goes with it. The main menu keeps Support TablePro at every width.
- The heart's colour needs libadwaita's CSS variables, which arrived in 1.6, below the 1.9 floor of [0015](0015-gnome-50-platform-floor.md).
- The site counts `app-welcome` and `app-sidebar` from Linux too.

## Alternatives considered

- **A text button in the content header.** The HIG avoids text-only buttons in a primary window's header bar, and Adwaita does not draw one flat there.
- **The content header's end.** It holds the session's controls, the assistant toggle and the operations button, so a button there needs width breakpoints to hide it as the window narrows.
- **The foot of the sidebar list.** It sits with the tree's own controls in the sidebar's bottom bar, while the macOS and Windows apps put theirs in the window's toolbar and title bar.
- **A second `on_paid` caller.** The hook holds one closure, so it would drop the license ask's.
- **`GtkLinkButton` on the picker.** It is a link to a URI, which it opens itself; this link opens a dialog.

## How it works

- **Widgets.** The picker's is a `GtkButton` with libadwaita's `link` and `caption` style classes, which Adwaita draws as a small link, in a bottom bar of its `AdwToolbarView`. The heart is a `GtkButton` with only the icon `emote-love-symbolic`, Adwaita's filled heart, and its template gives it Support TablePro as tooltip and accessible name. A button keeps the role a screen reader announces for an action that opens a dialog.
- **Placement.** `adw_header_bar_pack_end` prepends to the header's end box, so the shell packs the heart after the Main Menu, which puts it on the menu's left. The heart is a top-level object in `workspace-shell.ui`, outside the template's tree, since a template end child is packed before the menu and lands on its right.
- **Colour.** The `tp-support-heart` class in `style.css` sets `color: oklab(from var(--accent-pink) var(--standalone-color-oklab))`, libadwaita's recipe for an accent used as a standalone colour, and a symbolic icon takes its button's `color`. It stays pink whatever accent the user picked: about #a2326c on the light style and #ffa0d8 on the dark one, 5.5:1 and 7.3:1 against the sidebar's background.
- **Who sees them.** `AppServices` keeps a `watch` of whether they show. `follow_support_prompt` sets it from `has_paid` on every change of the status, the start and the restore, so a restore that lands after the status's first change still shows them, and a sign-out brings them back. Each page follows it through a `WatchForwarder`.
- **Referrer.** `app.support` takes the referrer code of the place it opened from: `app-support` from the menu, `app-welcome` from the picker and `app-sidebar` from the heart. The code names the main window's standing entry point, and a code never changes once shipped ([core 0099](../../../core/docs/decisions/0099-the-license-ask-and-purchase-links-come-from-the-core.md)). Buy a License and Sponsor on GitHub send and open that code.
- **The menu item.** Unchanged and shown to everyone, as 0049 decided: it is how someone who paid reaches the thanks and GitHub Sponsors.
