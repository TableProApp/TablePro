# 0055: Terminal shell integration

- **Status**: Accepted; amends 0048
- **Date**: 2026-12-16

## Context

Core ADR [0139](../../../core/docs/decisions/0139-a-terminal-takes-prompt-marks-clipboard-writes-and-notifications.md) gave the apps a shell's prompt marks, a program's clipboard writes and notifications and the working directory it reports, and left the Windows view to adopt them. Until then the view refused every copy and dropped every notification.

Windows refuses an app notification whose XML passes 5 KB or that holds more than three lines of text, and throws `ArgumentException` for it.

## Decision

- **Copies.** `TerminalControl` accepts the clipboard target only, since Windows has no primary selection. The core takes a write only while the control has the focus in the window in front; the control checks both again when the event arrives and drops a write that came late. The text goes through `ClipboardText` as one the user did not ask for: out of Win+V and off other devices.
- **Prompts.** Ctrl+Shift+Left and Right jump to the previous and the next prompt, and the context menu adds Select last command output, Jump to previous prompt and Jump to next prompt. The items show and the keys jump only while the shell marks its prompts. The keys sit with the terminal's others in `AppKeys` (0048, Keys), not in the keymap, which holds no terminal key.
- **Notifications.** A program's OSC 9 or OSC 777 posts an app notification through `FinishNotifications`, only while the tab's window is not in front and Show notifications is on. Its first line is the tab's title, which leads with `user@host` for a shell on an SSH server (core 0144), so that server's message cannot pass for one of this PC, then the message's own title and text, cut at 100, 100 and 400 characters. Each tab has one, which a newer message replaces; a click brings the tab forward; the tab taking the keyboard, a Reopen, closing and the module turning off remove it. Where Windows shows none, the taskbar button flashes, as for a finished query.
- **Folder.** New terminal tab from a terminal tab starts the shell in the folder that tab's program last reported, read on a thread of its own for at most a second; no answer, no folder, another machine's folder and a Reopen all start at home. A shell on an SSH server has no folder here, so a tab opened from it starts at home too.

## Rationale

- A clipboard history entry the user never made would push out one they did, and a synced one would leave the PC.
- The app kept the other Ctrl+Shift chords from the program already, so the jumps take no key a program had.
- One notification service registers once, for the packaged and the unpackaged app alike, and already routes a click to its tab.

## Consequences

- A message longer than the cuts is shown with an ellipsis; the program is not told.
- A shell's notification is lost while its connection reconnects, when its tab is off the strip.
