# 0142: A Linux client through an SSH tunnel dials a relay of its own

- **Status**: Accepted; amends 0136
- **Date**: 2026-12-16

## Context

[0136](0136-a-client-behind-a-tunnel-dials-the-app-s-relay.md) lets a client dial the app's relay on 127.0.0.1, but the core's sessions held none, so the Linux app refused a connection's client on an SSH route.

- The Linux SSH forward is a Unix socket in the master's folder (`SshSession::forward`). libpq ignores `sslmode` on a Unix socket ([0011](0011-sql-dump-and-import-in-process.md)), so psql dialling it would lose TLS.
- Linux names a TCP peer: `/proc/net/tcp` lists each socket's uid and inode, and `/proc/<pid>/fd` names the sockets a process holds.
- Inside the Flatpak the client runs on the host through `HostCommand` ([0134](0134-a-flatpak-terminal-starts-its-program-on-the-host.md)). Measured on 2026-12-16 with the TablePro Flatpak on org.gnome.Platform 51, a host process dialling a listener on the sandbox's 127.0.0.1:
  - With `shared=network` in `/.flatpak-info`, the sandbox is in the host's network namespace and the dial connects.
  - The sandbox's `/proc/net/tcp` lists the host peer's socket under the user's uid, another user's under 65534.
  - No process the sandbox's `/proc` lists holds the host peer's socket: host pids are not in it.
  - With its own network namespace (`--unshare=network`) the dial is refused.

## Decision

- **One relay per client.** `Session::open_client_relay(peer)` binds 127.0.0.1:0 and returns a `ClientRelay`; its port is the target's `relay_port`, so psql keeps the server's name with `hostaddr` as 0136 has it. It refuses a shut session with `relay.session_closed`, a Read-Only one with `relay.read_only`, one with no tunnel with `relay.no_tunnel`, and a failed bind with `relay.bind_failed`. A session never moves to or from Read-Only in place: the app reopens it, which stops its relays.
- **Each connection goes through the current tunnel.** An accepted connection opens a stream on the forward the session's connection dialled (`EstablishedConnection.ssh_transport`), the one it holds at that moment, and copies both ways. No new forward is made. A reconnect that replaces the link ends the connections the old one carried, so a client's idle connection never keeps an old SSH master alive; the client redials the same port and reaches the new one.
- **Only the client gets through.** The app admits the client's pid as soon as its spawn returns. A connection waits up to 10 s for that, then is closed. `RelayPeer::Process` takes a peer only when its socket is this user's and held by the admitted process or one it started (`tablepro_net::loopback_peer_is_process`). Other platforms answer that check with `Unsupported`, which refuses.
- **Local connections are bounded.** At most 16 connections wait for their check and at most 32 are carried; one past either is closed at once. A refusal logs at debug, since any local user can open one after another.
- **In the Flatpak the check is the user.** The client runs on the host, whose processes the sandbox cannot see, so `RelayPeer::User` takes any process of this user (`loopback_peer_is_this_user`). A sandbox that does not share the network gets no client: the offer leaves it out and an open is refused with `terminal.relay_unreachable` before the keyring is read (`tablepro_process::flatpak::shares_network`).
- **The relay carries while the client runs.** It stops carrying, ending what it carries and closing what comes, when its owner drops it, when the session shuts down, or when the client exits: the terminal holds a `RelayHold` until the program exits, even while a job it left keeps the terminal open (`SessionConfig::hold_until_exit`). `ClientRelay::lost()` is true when the session shut down while it carried, and false otherwise. A lost relay ends its client, and the tab says the connection was lost and offers Reopen.
- **The port stays bound until the client exited.** A stopped relay keeps its listener until both the `ClientRelay` and the client's hold are gone, so no other program can bind the port while the client could still dial it. A host launch given up on after 10 s can still start the client for a moment, so it keeps the port and the credential folder until that program is killed or the request failed (`PtyCommand::held`).
- **An open reads only the database secret.** The client goes through the tunnel that is up, so `Session::client_request` leaves the SSH password and passphrase unread, and a keyring that lost them does not stop it.
- **Health keeps its rule.** Offline or failed ends a client tab as before; a reconnect in progress leaves it, since its next dial reaches the new tunnel through the same port.

## Rationale

- A TCP port of the client's own keeps TLS where the Unix socket loses it, and every client on the list can dial one.
- Reusing the driver's forward keeps one `ssh -O forward` per connection, whose socket the master already holds and removes.
- A peer check by uid and process tree keeps other local users and this user's other programs off the tunnel, which 0136 could not do on macOS.
- Ending a carried connection on a reconnect trades one dropped idle connection for a master that would otherwise stay up under a connection the session no longer uses.

## Consequences

- A relayed client's connections drop on a reconnect. psql resets on its next command and reaches the new tunnel through the same port.
- Between a relay's stop and its client's hangup, a few milliseconds on the GTK thread, a dial from the client is accepted and closed. That window is the contract.
- The port's reservation lives in the relay's task. When the app quits, or the terminal fails to start its threads after the spawn, the port goes before the client has exited; the client gets the hangup in the same moment. That window is the contract.
- A client that exits before the tab learns its relay was lost shows that it exited, not that the connection was lost.
- A double or triple click selects a word or a line and a drag after it extends nothing, as on macOS; a single press begins the drag.
- A connection the client opens before its pid is admitted waits, up to 10 s. A spawn slower than that loses the connection, and the client reports it.
- In the Flatpak any process of this user on the host, another sandboxed app that shares the network included, can dial the relay while the client runs, and must still log in to the server. A server that admits the bastion with no login is open to them while the client runs. This is narrower than 0136's relays on macOS, which any local account can dial, and it is the contract until the sandbox can tell the client's host process apart.
- The checks read `/proc`, so they run off the runtime's workers, once per connection.
- The FFI and the Windows app are unchanged by this decision.

## Alternatives considered

- **Point the client at the Unix socket.** libpq would drop TLS, and MySQL-family clients and redis-cli would need their socket options.
- **A new forward per relay.** A second `ssh -O forward` and socket per client, for no gain over the driver's.
- **Keep carried connections across a reconnect.** The old master would stay up as long as an idle client does.
- **Check the uid alone outside the Flatpak.** Any program of this user could use the tunnel, where the process tree can tell the client apart.
- **Refuse the Flatpak.** Its default manifest shares the network, so the relay works there for the user it runs as.
