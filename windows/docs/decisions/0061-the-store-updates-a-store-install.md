# 0061: The Microsoft Store updates a Store install

- **Status**: Accepted; amends 0005 and 0020
- **Date**: 2026-12-24

## Context

The app ships on the Microsoft Store ([0005](0005-distribution.md), amendment). Its own check ([0020](0020-app-installer-updates.md)) reads an App Installer file on updates.tablepro.app, which names the package of GitHub Releases. A Store install has another identity, so that file can never update it. With no such release published, the address answers 404. Every launch of a Store install ended in "Couldn't check for updates", and "What's new" opened a GitHub release that doesn't exist.

## Decision

- `Package.SignatureKind` tells a Store install apart. A bundle built for the Store and installed by hand is signed by someone else, so it behaves as before.
- A Store install never checks. Settings says that the Microsoft Store updates the app, with **Open Microsoft Store** beside it, and shows no update channel.
- "What's new" opens the app's page in the Store, which holds the notes of the version.

## Alternatives considered

- **`StoreContext` from `Windows.Services.Store`**, to find and install the update from the app: the Store already updates apps by itself, and this can come when someone needs it sooner.
- **Hiding "Check for updates..."**: the menu item still answers the question, since it opens the page with the button.
