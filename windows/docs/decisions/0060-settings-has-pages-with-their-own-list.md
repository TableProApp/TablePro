# 0060: Settings has pages with their own list

- **Status**: Accepted; amends 0004 and 0029
- **Date**: 2026-12-24

## Context

Settings was one page ([0004](0004-app-shell.md)). It grew to 15 sections, so reaching the MCP server or the updates took a long scroll with nothing to say where they were.

## Decision

- Settings has ten pages: General, Appearance, Notifications, Editor, Data, AI assistant, MCP server, Sync, Account, and Updates and about. They follow the macOS app's names and order. The MCP server and the updates have a page of their own because they were the hard ones to find.
- The list is a `NavigationView` inside the page, beside the cards. In a narrow window it moves over them, since the window's rail already takes the leading edge.
- There is no search box in Settings (Dat, 2026-12-23). The command palette still finds a setting by its name and opens its page.
- Whatever opens Settings for one thing names its page: the palette, the Help menu, a license notice, the assistant, and `tablepro://settings/<pane>`, which reads the macOS app's ids.
- Settings opens on General, and later on the page it last showed until the app closes.
- The favorites switches of Sync stay, and say that they carry favorites from the Mac app.

## Consequences

- Every page is made with Settings and only one is visible. A card is still found by its name, and a value typed on one page stays when another shows.
- `SettingsPage` names each page once. The list and the pages carry the name in their `Tag`, and `SettingsPagesTests` checks that they agree.
