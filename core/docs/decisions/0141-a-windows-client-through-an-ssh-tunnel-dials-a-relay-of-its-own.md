# 0141: A Windows client through an SSH tunnel dials a relay of its own

- **Status**: Accepted; amends 0136
- **Date**: 2026-12-16

## Context

[0136](0136-a-client-behind-a-tunnel-dials-the-app-s-relay.md) lets a client dial the app's relay on 127.0.0.1, but a core session held none, so `open_cli_terminal` refused an SSH route with `cli.route_unsupported`.

- On Windows the session's SSH runs in this process ([0009](0009-in-process-ssh-on-windows.md)). A forward is a channel with no address. The drivers that need a socket relay it through `PrivateListener` or `LoopbackListener`, which admit only this process, by the owner `GetExtendedTcpTable` names, on purpose: no other process may use the tunnel.
- A terminal starts its program suspended, assigns it to a job object with `JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE`, then resumes it ([0132](0132-the-core-s-terminal-runs-on-libghostty-vt-built-from-source.md)). Every process it starts joins that job unless it breaks away, which the job does not allow.

## Decision

- **One relay per client.** `open_cli` binds `tablepro_net::ClientRelay` on 127.0.0.1:0 after the keyring is read, with `SO_EXCLUSIVEADDRUSE` on Windows so no socket that asks to reuse the address can bind the port beside it, and its port is the target's `relay_port`, so psql keeps the server's name with `hostaddr` as 0136 has it. The checks before the keyring ask with port 0, since they read only whether there is a relay. A failed bind is `relay.bind_failed`. The launch owns the bound relay from then on, so a call dropped while the client starts cannot free the port the client was given.
- **Only the client's processes get through.** An accepted connection is relayed only when the process that owns its other end runs in the client's job (`tablepro_net::loopback_peer_in_job`): the owner `GetExtendedTcpTable` names, opened, named again by the table while open, started no later than the table says the socket was bound, and `IsProcessInJob`. Any other closes before anything is dialled. The relay starts accepting once the program has started, so the job exists before the first check; a dial that comes earlier waits in the listen backlog.
- **The checks are bounded.** Any process on the machine can connect, so at most 8 owner checks run at once on a relay, across the serves a reconnect starts, and a connection past them closes unread.
- **Each connection goes through the session's tunnel of the moment.** `Session::ssh_tunnel()` gives the SSH session of the current connection while the session is online, and each admitted connection opens a forward to the server through it, within the connection's saved connect timeout as the session's own connect is, and copies both ways. While the session is not online there is none, even when the old SSH session still opens channels, so the connection closes as one to a server that went away does.
- **A reconnect ends what the old connection carried.** When the session's connection is replaced, the relay closes every connection it relays and keeps its port, so no idle client keeps the old SSH session up. The client's next dial reaches the new one on the same port.
- **The relay lives as long as the client's job.** It stops once the program has exited and no process of its job is left, since one the client started can outlive it. When the session shuts down, the relay ends the job, keeps its port until the job is empty and then lets it go, so no other program can take the port while the client may still dial it. The tab then shows that the program ended, with Reopen.
- **Only where the session's SSH runs in this process.** `TerminalCliOffer.relayed` says the client dials a relay in place of its route. The FFI relays an SSH route on Windows alone; on macOS the app holds its own relays (0136), and the Linux app builds its offer from the core crates itself.

## Rationale

- The job is the one thing that names exactly the client and what it starts: a pid check would refuse a client that hands its connection to a child, and an owner check of the user would admit every program of this account.
- Reading the table again with the process open closes the window in which a pid freed by an exit is handed to another process before the job check. The bind time closes the one where the row outlives the process that bound the socket, as a socket shared with another process does, and its pid was handed on before the first read.
- Dialling the tunnel of the moment keeps a client through a reconnect without a new port, which 0136 could not do on macOS, where a rebuilt tunnel listens on another port.
- Ending the client when the session shuts down follows 0136: a client whose relay is gone would redial a port any program could then bind.

## Consequences

- A process the client starts, such as a pager or a `\!` shell, is in its job and can dial the relay. That is the contract: it runs as the user the client runs as, on the client's terminal.
- The relay looks whether the job is empty once a second, so it holds the port up to a second past the job's last process.
- A dial while the session is not online is closed. psql reports the lost connection and reconnects on its next command. The session goes online a moment after the new connection is in place, and a dial in that moment closes too.
- A connection the relay accepts in the moment between the session going online again and the relay seeing the replacement is dropped with the old ones. The relay looks at a replacement before it accepts, which keeps that moment to a dial already under way; the client's next dial gets through.
- A launch that fails after its program started, when the system refuses the terminal a thread, frees the port while the program's close runs its 2 second grace.
- A row with no bind time, which the table gives as 0, leaves the second read of the pid to stand alone.
- A relayed client's connections drop when a reconnect replaces the session's connection. psql resets on its next command and reaches the new tunnel through the same port.
- Safe Mode cannot become Read-Only in place: that takes a new session, whose old one's shutdown ends the relayed client. A level that confirms asks once, at the open.
- The owner and job checks block, so each runs off the runtime's workers, once per connection.

## Alternatives considered

- **The session crate's relay of [0142](0142-a-linux-client-through-an-ssh-tunnel-dials-a-relay-of-its-own.md).** Written beside this one for Linux: it admits a pid and the processes `/proc` shows it started, which Windows has no table for, and its peer takes no job. A job peer of its own would let both apps share one relay; until then the core keeps two.
- **Admit `LoopbackListener`'s owner, this process.** The client is another process, so it would never get through.
- **Admit the client's pid alone.** A client that runs its connection in a child, or a wrapper script, would be refused, and a pid can be reused after an exit.
- **Admit any process of this user.** Any program of the account could use the tunnel, which 0009's listeners refuse on purpose.
- **Keep carried connections across a reconnect.** The old SSH session would stay up as long as an idle client does.
- **Let the client run on after the session shuts down.** Its next dial would reach a closed relay, or a port another program took.
