# 0058: The terminal takes a program's copies and notifications, and jumps between prompts

- **Status**: Accepted; amends 0052
- **Date**: 2026-12-16

## Context

Core ADR [0139](../../../core/docs/decisions/0139-a-terminal-takes-prompt-marks-clipboard-writes-and-notifications.md) gave the apps a shell's prompt marks, a program's clipboard writes and notifications and the working directory it reports, and left the Linux view to adopt them. Until then the view refused every copy and dropped every notification.

GTK keeps a focus widget per window, active or not: `gtk_window_set_focus` on a window behind another still runs the view's focus controller, so the controller alone does not say that the user is typing here. A hidden widget also keeps the window's focus, and a `GtkStack` hands the focus back to the child that last had it on the page it shows.

## Decision

- **Copies.** The view accepts `StandardAndPrimary`: OSC 52's `c` fills the clipboard, `p` and `s` the primary selection. The core takes a write only while the view has the focus; the app checks again when the event arrives, with `has_focus`, which also asks that the window is active, and drops a write that came late. A session attached to a view that already has the focus, as after Reopen, is told so.
- **Prompts.** Ctrl+Shift+Left and Right jump to the previous and the next prompt, and the context menu adds Select Last Command Output, Jump to Previous Prompt and Jump to Next Prompt. All three exist only while the shell marks its prompts; until then both keys reach the program. The core's keymap names the actions `previousTerminalPrompt` and `nextTerminalPrompt`, so a shortcut preset can move them, and Keyboard Shortcuts lists them while the module is on.
- **Notifications.** A program's OSC 9 or OSC 777 becomes a `GNotification` through the application, which is the portal in a Flatpak, only while the tab's window is not active. Its title is the tab's, which leads with `user@host` for a shell on an SSH server (core ADR 0144), so that server's message cannot pass for one of this machine; its body is the message's own title and text. Each tab has one, which a newer message replaces; a click brings the tab forward; the tab coming to the front, closing or the module turning off withdraws it.
- **Folder.** New Terminal Tab from a terminal tab starts the shell in the folder that tab's program last reported, read on a thread of its own for at most a second; no answer, no folder, another machine's folder and a Reopen all start at home. A shell on an SSH server has no folder here, so a tab opened from it starts at home too.
- **Reopen.** The state page lets go of the keyboard before it hides Reopen and then hands it to what it still shows, so a Reopen pressed from the keyboard that finds no host access leaves the keyboard on the page, from where Tab goes on as before, and not on a hidden button.

## Rationale

- The keys are the ones GNOME users already jump between prompts with. A program that binds them keeps them in a shell without marks, where a jump could do nothing.
- GNotification has no subtitle, and a program writes its own title, so the tab's title heads the message: it always says where it came from.
- The primary selection is Linux's own; a program that names it means the middle click.

## Consequences

- In a Flatpak the folder is checked from inside the sandbox, so only a folder the sandbox sees, the home folder and the mounts the manifest grants, is used; the shell starts at home from any other.
- After a program exits, its last screen keeps its marks, so the jumps and the selection still work on it.
- The release of a key that jumped never reaches the program, which saw no press.
