# 0139: A terminal takes prompt marks, clipboard writes and notifications, and never reads the clipboard

- **Status**: Accepted; amends 0132
- **Date**: 2026-12-15

## Context

[0132](0132-the-core-s-terminal-runs-on-libghostty-vt-built-from-source.md) left libghostty-vt's clipboard and notification callbacks unset, and gave the apps the raw working-directory URI and nothing of a shell's prompt marks.

A test against the pinned 1.1.0 measured what the library gives:

- **OSC 133.** The screen keeps the marks whether or not the semantic-prompt callback is set: a row is a prompt, a prompt's continuation or neither, and a cell is prompt, input or output. Without a `C` mark the lines after a prompt stay continuation rows. `ghostty_terminal_select_output` selects a command's output from a ref on one of its output cells, and answers no value on a prompt row or with no marks at all. The viewport's prompt jump puts a prompt at its top row. RIS drops every mark.
- **OSC 52.** `c` and an empty target reach the write callback as the clipboard, `p` as primary and `s` as selection, decoded, as `text/plain`. OSC 1337 Copy arrives the same way. `c;` with no data is a write with no contents, a request to clear. `?` reaches only the read callback; unset, the program gets no reply. The data can be invalid UTF-8. The OSC parser drops a sequence past 8 MiB, so a base64 payload of 7 MiB arrives and one of 9 MiB does not. A write with no reply is denied.
- **OSC 9 and OSC 777.** Both reach one notification callback: OSC 9 with an empty title, OSC 777 `notify;title;body` with both. OSC 777 with one field and an OSC 9 past the parser's 2048 bytes are dropped. OSC 9;4 is a progress report and OSC 9;9 a working directory, neither a notification. DEL and the C1 controls pass through.
- **OSC 7** reaches the working-directory callback as the raw URI; OSC 9;9 and OSC 1337 CurrentDir as a bare path.

## Decision

- **Prompt marks.** The semantic-prompt callback records the first prompt and the first command output marked on the primary screen, until a full reset drops the marks. `Session::has_prompt_marks` is the first, while the primary screen shows. `ScrollTarget::Prompt` jumps as before. `Session::select_last_output` walks up from the cursor's row past the prompt it sits at and selects the output of the command above, or the running command's output so far, every kept row when that output has pushed its own prompt out of the scrollback. It is false with no marks or on the alternate screen, and false with nothing left selected when no command has run, so the shell's greeting is never taken for output, or when the last one printed nothing.
- **Clipboard writes, gated in the core.**
  - An app says which clipboards it fills with `Session::accept_clipboard_writes`: `Standard`, or `StandardAndPrimary`. Until then, and for a target it left out, a write is answered as unsupported, as with the callback unset, so no program is told a copy was made that the app dropped.
  - The write callback accepts a write only when all hold: the app takes that target, the view showing the terminal has the keyboard (`Session::focus` records it under the terminal lock), the request carries `text/plain` text that is UTF-8, not empty and free of NUL, which ends a platform's text, and the text is at most `CLIPBOARD_LIMIT`, the 4 MiB paste limit. A clear request and anything else is denied, and nothing reaches the app.
  - `CLIPBOARD_WRITE_MAX_BYTES` is set to the same limit, so an OSC 5522 transaction buffers no more.
  - An accepted write is `SessionEvent::ClipboardWrite { text, primary }`, `primary` for the primary or selection target. The queue keeps only the newest for each target, since a program that writes both must not lose the one the app uses.
- **No clipboard read.** The read callback stays unset in the core, so no program reads the clipboard, by OSC 52, OSC 5522 or any other form, and no app API offers it.
- **Notifications.** OSC 9 and OSC 777 become `SessionEvent::Notification { title, body }` with control characters removed; one with neither is dropped. A terminal passes at most `NOTIFICATION_BURST` (3) in any `NOTIFICATION_WINDOW` (10 s) and drops the rest.
- **Working directory.** `cwd::local_directory(uri)` names a folder only from a `file` URL whose host is empty, `localhost` or this machine's name (a dotted name matches a short one by its first label), percent-decoded, absolute and naming a folder that exists now and that this account may enter. A bare path is refused. On Windows the path must start with a drive, so a URL cannot name a share and make the check itself sign in to another machine. `Session::local_working_directory` reads it from the terminal's last report.
- **Through the FFI.** `TerminalEvent::ClipboardWrite` and `TerminalEvent::Notification`, and `TerminalSession.accept_clipboard_writes`, `has_prompt_marks`, `select_last_output` and `local_working_directory`. The off build answers them `terminal.unavailable` as every other call.
- **Each app decides what the platform does.**
  - A clipboard write goes to the system clipboard as plain text, with nothing in the app's own history or on screen. macOS and Windows accept `Standard`; Linux can map `primary` to the primary selection.
  - A notification shows only while the tab's window is not key, headed by the tab's title, and opening it brings the tab forward. The first one asks for permission the platform's way.
  - A new shell opened from a terminal tab starts in `local_working_directory`, else the home folder. The call touches the file system, and a network volume that stopped answering holds it, so an app makes it off its UI thread and stops waiting after a second.
  - The macOS view adopts it here; the Linux and Windows views ignore the new events until they adopt it.

## Rationale

- OSC 52 is how a program on a remote host, reached over ssh in the shell, copies text for the user. A program also writes it unasked, so the write needs the user's attention on the tab: a background tab or another app's window takes no write. The gate sits in the core, at the callback, so every app gets the same rule and a refused write never crosses the FFI.
- A read hands the clipboard to whatever runs in the shell, a remote host included, with no prompt the user could answer in time. No app needs it, so the core keeps no path to it.
- A notification exists to reach someone looking elsewhere, so a key window showing the tab gets none. A program in a loop could raise one per line; the budget bounds that whatever the app does.
- OSC 7 carries a host, and only a URL naming this machine says the folder is here. A remote shell reports its own folders, and a bare path names no machine at all.

## Consequences

- Shell integration works with a shell or prompt that sends OSC 133 and OSC 7: fish 4, or zsh and bash with an integration script or a prompt framework that sends them. The apps inject no script.
- Focus reaches the core on the view's own calls, so a write the program sent just before focus left is taken if the terminal parsed it first: a window of milliseconds, kept as is. The same holds for a folder removed between the check and the launch.
- The reply to an OSC 5522 write says the core took it. An app whose view lost the focus before it read the event drops the write and does not take the reply back.
- A notification past the budget is lost, not delayed.
- Selecting the last output needs a shell that sends `C`. One that marks its input with `I` and lets the newline start the output gets the prompt jumps only. Once a running command's output has pushed its prompt out of the scrollback, the selection ends at the cursor's row, so rows a program drew below a cursor it moved up are left out.
- Prompt jumps use the library's rule: the jump lands the prompt above the viewport's top row at the top, so prompts already on screen are passed over.
