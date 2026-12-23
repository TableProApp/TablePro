# 0144: A terminal opens a shell on the SSH host of a session's tunnel

- **Status**: Accepted
- **Date**: 2026-12-16

## Context

A connection through SSH already has a logged-in SSH session on its server. A user who needs that server's shell opens another terminal and logs in again.

- Linux and macOS run the system ssh, one ControlMaster per connection ([Linux 0013](../../../linux/docs/decisions/0013-openssh-client-transport.md)); Windows runs SSH in this process on russh ([0009](0009-in-process-ssh-on-windows.md)).
- The terminal read, wrote and resized only a pseudo-terminal of this machine ([0132](0132-the-core-s-terminal-runs-on-libghostty-vt-built-from-source.md)).
- Measured on 2026-12-16 with OpenSSH 10.3p1 and a user-mode sshd, a client of a ControlMaster started with `-F none -tt`, `ControlMaster=no`, `BatchMode=yes` and a `ProxyCommand` that fails:
  - it opens a shell with no login and no host key question, and passes the remote shell's exit code through;
  - with the master gone, or ended under it, it exits 255, prints nothing at `LogLevel=ERROR` and dials no connection of its own;
  - with `MaxSessions` reached it prints the server's refusal and exits 255.

## Decision

- **The tunnel's own SSH session.** `Session::open_ssh_shell` opens one more channel on the session the connection's tunnel runs through. The keys, agent, passwords and known_hosts check are the tunnel's, made once when it logged in. Nothing is read from the keyring, no password reaches a command line or an environment, and host key checking has no second path that could be weaker.
- **A source like a pseudo-terminal.** `tablepro_process::PtyChannel` is a reader, a writer and a `PtyDevice` (resize, close, exit), which `pty::spawn`'s child also becomes. `SessionCommand::Remote` hands one to a terminal session, so the views, the search, the paste rules and the frames are the same code. `Session::pid` and `Session::program` are `None` for it, and so is `local_working_directory`, since its folders are the server's.
- **russh.** A task opens the session channel, asks for a terminal (`xterm-256color`, IUTF8 on, VERASE 0x7f), then the shell, and copies both ways. A resize sends the newest size as the channel's window change. A channel the server confirms after the open was dropped or timed out is closed, and the caller's permit goes with the call, not with the channel. Output before the server answers a request is kept up to 256 KiB or 1024 packets; past that the request counts as refused and the channel is closed. A close drops the channel's read half first, so unread output cannot hold up the session loop that must send it.
- **When a russh shell has ended.** An exit status or signal is noted, and the shell ends for the terminal only when the channel closes, the SSH session ends or the terminal closes it. The server's EOF does not end the terminal's output either, since the terminal closes a program a moment after its output ends. A server that reports an exit and keeps the channel open keeps the shell, and its link to the session's shutdown, alive.
- **System ssh.** `ssh -tt` runs on a local pseudo-terminal as a client of the master (`argv::shell_args`), with `-F none`, a `ProxyCommand` that fails, `BatchMode=yes`, `StrictHostKeyChecking=yes`, no agent or X11 forwarding and no escape character, so it can neither ask, dial, forward nor be told to by `~.`. The size reaches the server through ssh's SIGWINCH. Inside the Flatpak it runs in the sandbox, where the master's socket is.
- **Safe Mode as for a client** ([0133](0133-a-session-opens-its-own-client-in-a-terminal.md)). A shell on the server can change its data, so Read-Only refuses it (`terminal.read_only_connection`, `ssh_shell.read_only` from the session) and a level that confirms asks once per open (`terminal.not_confirmed`). The gate, the session and the call are asked again right before the shell starts, after the server gave the terminal, and once more before the terminal takes the shell.
- **Life.** The session's shutdown and the end of its SSH session end the shell; `SshShellEnd::lost` and `TerminalSession::connection_lost` say so, and the tab shows Connection Lost with Reopen. A shell that ended with a signal or a code other than 255 ended by itself, even when its SSH session closes, or the session shuts down, before the terminal lets it go. A database that is offline, failed or reconnecting does not: restarting it is what the shell may be for. The shell holds the SSH session it opened on until it exits, so a reconnect that replaced the connection leaves it running, and Reopen takes the current one.
- **A size the terminal refuses** is refused before the channel opens, since the server runs the login shell's startup files as soon as it is asked.
- **The server cannot name the tab.** A shell's tab shows `user@host` first, and a title the shell sets only after it, so a server cannot make its tab read as a terminal of this machine.
- **Refusals.** `ssh_shell.no_tunnel`, `ssh_shell.terminal_refused`, `ssh_shell.refused` (a refused session channel included), `ssh_shell.not_permitted`, else the transport's own code.
- **The macOS app's own channel.** Its tunnels are Swift's, on libssh2, so the app opens the channel and the core runs the terminal. `TerminalAppShell` makes a socket pair, gives the app one end (`take_descriptor`) for the channel's bytes and keeps the other as a `PtyChannel`; the app's `TerminalAppShellDevice` gets each resize and the close, and the app reports the end once with `exited`. The app keeps the rest of this record: one more channel on the session the tunnel signed in on, the last hop's for jump hosts, the same Safe Mode questions at the same points, and the same size check before the server is asked. It knows itself whether the SSH session was lost, so `connection_lost` is false for such a terminal.
- **libssh2 is one thread's at a time.** Every call on the shell's channel goes through the tunnel's `SSHSessionPump`, which also copies its bytes, so a full terminal holds back its own channel and not the tunnel. Requests that wait for the server's answer go one after another, since libssh2 fails one that meets another channel's answer. The start asks Safe Mode's level and the launch once more when its turn comes, and a closed shell gives its turn up unsent. A request that cannot leave in 30 seconds ends the SSH session, as the keep-alive's does.
- **iOS.** `PtyChannel` builds there, and an OpenSSH tunnel without a shell answers `ssh_shell.unsupported`.

## Rationale

- One more channel costs one round trip. A second login would ask for a one-time code again and would need the host key rules and the stored secrets in a second place.
- The system ssh already speaks to its master, so Linux and macOS get `~/.ssh/config`, jump hosts and FIDO keys with no code here.

## Consequences

- A shell and the tunnel share one SSH session. On russh, output the terminal has not drawn holds back the session, the tunnel's queries included, once 64 packets wait. It lasts while the terminal catches up, and a test floods a shell beside a working tunnel. That is the contract.
- A shell left open after a reconnect keeps the old SSH session up until it exits.
- The system ssh says how it ended only by its exit code: 255 with its session closed within a second reads as a lost connection, any other 255 as the shell's own exit. A russh shell that reported no status is read the same way.
- A server that allows one session per connection (`MaxSessions 1`) refuses the shell; on Linux the tab shows ssh's message and code 255.
- A server whose account has a forced command or no shell shows what that server answers.
- On macOS a shell is usable while the app retries the database. Once it gives up, the window shows the connection as unavailable in place of its tabs until Retry, and the shell runs on behind it. That window and the menu open a shell of their own there, on the route's SSH session when one is up, else signed in as the tunnel signs in, with the same approvals and host key check but no pre-connect script. It ends with neither a failed retry nor the lost database, and moves to a tab once the database connects.
- On macOS a shell keeps its SSH session up after the last tunnel lets it go, and that session opens no other shell.
- libssh2 reports code 0 for a shell that sent no status. On macOS that counts as an exit only once the server closed the channel.

## Alternatives considered

- **Spawn ssh and log in again.** It would put a password in an askpass helper per tab, prompt twice, and check the host key under other rules than the tunnel's.
- **End the shell with the database's health, as a client.** It would close the server's shell at the moment the user needs it.
- **A trait for the terminal's whole byte stream in `terminal`.** The session crate would need `terminal` and libghostty-vt to hand out a channel.
