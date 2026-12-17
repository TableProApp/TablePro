# 0136: A client behind a tunnel or proxy dials the app's relay

- **Status**: Accepted; amends 0133; what a relay refuses the clients of 0138 is there; the Linux relay and its peer check amended by 0142; the Windows FFI's relay added by [0143](0143-a-windows-client-through-an-ssh-tunnel-dials-a-relay-of-its-own.md)
- **Date**: 2026-12-15

## Context

[0133](0133-a-session-opens-its-own-client-in-a-terminal.md) opens a connection's own client only on a direct route, and refuses every other with `cli.route_unsupported`.

On macOS the app holds a port on 127.0.0.1 for each tunnel or proxy it dials through, and the driver dials that port (`DatabaseManager.tunneledConnection`):

- SSH: the app's own libssh2 forward.
- SOCKS: the app's own listener, which relays each connection it accepts through the proxy.
- Cloud SQL, Cloudflare and a tunnel command: the listener of the program the app runs.

The driver keeps the server's name for TLS through that port (`DriverConnectionConfig.tunneledServerName`). A remote file and a remote SQLite session speak only the app's own transport, so no client can follow them. The core's own sessions, on Linux and Windows, give a client no port of their tunnel.

`apple/scripts/probes/check-terminal-relay-routes.sh` measured, against a relay that binds and accepts as the app's SSH forward does:

- The relay takes its own child and any other local client alike.
- psql with `host=<name> hostaddr=127.0.0.1` passes `verify-full` and finds its password line by `<name>:<relay port>`.
- redis-cli with `--sni <name>` passes through the relay. It checks the chain under any SNI name, and refuses a chain from another CA.
- MariaDB's client 13.0.2 with `--ssl-verify-server-cert` dialling 127.0.0.1, ::1 or a socket checks the chain only, never the name. It checks the name dialling `localhost` over TCP.
- `getsockopt(LOCAL_PEERPID)` on an accepted TCP socket fails with ENOPROTOOPT.

## Decision

- **A target names the relay beside the server.** `CliTarget.relay_port` is the relay's port on 127.0.0.1. `host` and `port` stay the server's: TLS and a client's password lookup use them, and the client dials the relay.
- **The route needs a relay.** `cli_route(route, relayed)` accepts Direct only without a relay, SSH, SOCKS, Cloud SQL, Cloudflare and a tunnel command only with one, and a remote file never. `cli::prepare` passes whether the target has a relay. `check_cli`, and so every plan, refuses a SQLite target with a relay as a remote file, since sqlite3 opens a path on this machine. A target from a core session's request has none, so `open_cli_terminal` still refuses an SSH route.
- **Each client keeps what the driver checks, or is refused.**
  - psql gets `--host=<name>`, `PGHOSTADDR=127.0.0.1` and `--port=<relay>` in every TLS mode, with its password line under `<name>:<relay>`, as the driver's connection string names them. Verify Full checks the server's name.
  - psql gets `PGGSSENCMODE=disable` in Verify CA and Verify Full, direct or relayed. libpq takes GSS encryption over TLS whatever `sslmode` says, which would check no certificate; the driver turns it off too. GSS sign-in inside TLS still works.
  - redis-cli gets `-h 127.0.0.1 -p <relay>` and `--sni <name>` when the name is not an address. Its modes are 0133's.
  - MySQL's client checks the host it dials, so through a relay Verify Full is refused with `cli.server_name_unsupported` unless the server is 127.0.0.1 itself. Its other modes check no name and are kept.
  - MariaDB's client checks no name on 127.0.0.1, ::1 or a socket, so Verify Full is refused with `cli.server_name_unsupported` on each, direct or relayed. This replaces 0133's acceptance of a socket with the name `localhost` for MariaDB's client; MySQL's keeps it. Required and Verify CA are kept.
- **Through the FFI.** `TerminalCliTarget.relay_port` defaults to none, and `terminal_cli_route(route, relayed)` takes whether the target has one.
- **On macOS.**
  - The registry reads the relay from the session's effective connection: the port the driver dialled, and `preTunnelHost` and `preTunnelPort` for the server. A saved row never names a relay, since `buildEffectiveConnection` clears both fields.
  - A remote SQLite session maps to the remote file route.
  - A PostgreSQL connection with Kerberos sign-in and GSS Encryption at Required gets no client. The target carries no GSS setting, and psql's plan turns GSS encryption off in a verifying mode.
  - A relayed launch needs a live session with no redial under way, on the port it began with, or it fails as not connected: a redial rebuilds the relay on another port.
  - Before the core opens a relayed client, the tunnel's manager must still list that port. A relay that dies while the connect still runs starts no recovery, so the session alone does not show it.
  - No launch opens while a disconnect of its connection runs, which ends the clients before it closes the tunnel.
- **A relayed client lives as long as its relay.** `TerminalSessions.endRelayed(connectionId:)` ends the connection's relayed clients and withdraws its launches still opening, which cancels their opens in the core. DatabaseManager calls it before it closes or replaces a tunnel:
  - when a tunnel dies, before its recovery;
  - when it builds a tunnel for the connection, on a connect or a reconnect, a database switch's included;
  - when a failed connect, a reconnect that gives up or a cancelled ensure-connected closes it.

  A disconnect already ends every client of the connection. The tab stays, says the connection's tunnel or proxy closed, and offers Reopen, which dials the relay the session holds then. Cloud SQL, Cloudflare and a tunnel command report a death only for the process they list, so a replaced one that exits late leaves its successor listed and watched.
- **No peer check is added.** The relays accept any local peer, for the driver too. What that means is under Consequences.

## Rationale

- The client reaches the server the driver reaches only through the relay the session holds, and checks what the driver checks or is refused. A tunnel the client opened itself would need the app's SSH secrets and consent in the client's environment.
- psql, MySQL's client with `--reconnect` and redis-cli each redial the same port on their next command after the link drops. A rebuilt tunnel listens on another port, and the old one is free for any program on this Mac to bind, which would then receive the client's login. So a client ends with its relay, even when a redial would bring the server back.
- A peer check cannot hold on macOS:
  - Cloud SQL, Cloudflare and a tunnel command listen in another program, which the app does not accept for.
  - macOS names no TCP peer. `LOCAL_PEERPID` is for Unix sockets only (measured), the `net.inet.tcp.pcblist` structures are private, and a libproc scan of open sockets sees only this user's processes.
  - An XPC or launchd helper the app starts is not its descendant, so a descendant rule would refuse it.

## Consequences

- While a tunnelled connection is open, any local account's process can reach the server through its 127.0.0.1 port and must still log in. A server that admits the relay's far end with no login, such as Redis with no password or a pg_hba `trust` line for the bastion, is open to them, as it is today for the driver. A terminal adds no listener and no time to the relay's life.
- A planned close or rebuild hangs its relayed clients up before the tunnel goes, and does not wait for them to exit. The hangup goes out on the terminal's own thread, so the tunnel can close a moment before it lands. psql, mysql, mariadb and redis-cli end on the hangup. A client that ignores it is killed after the terminal's grace, and could redial the old port until then. Both windows are part of the contract.
- A tunnel command's death is seen once its output closes. A helper it started that keeps that output open delays it, and until then the manager still lists the relay, a launch is admitted to it and its clients run. The driver has the same delay today.
- A relay that dies leaves a window, a few milliseconds on the main actor, between its port closing and its clients ending. A client that sends a command then gets a refused connection, or redials a port another program bound in that window. That window is the contract; closing it would need the relay to outlive its tunnel.
- A relay that closes while the core opens a client cancels that open's token, which the core checks right before the spawn, as 0133 has it. One that closes after that check leaves the started client one dial to the old port before the app closes it. That window is part of the same contract.
- A database switch that reconnects a tunnelled session ends its relayed clients.
- On Linux and Windows two things change: MariaDB's client loses Verify Full on 127.0.0.1, ::1 and a socket, and psql never takes GSS encryption in a verifying mode.

## Alternatives considered

- **Rewrite host to 127.0.0.1 and pass the server's name as `server_name`.** The route check could no longer tell a relay from a server on loopback, and MySQL-family clients would still refuse the name.
- **Refuse SOCKS, as a client cannot speak SOCKS itself.** On macOS the app's SOCKS listener relays each connection to the server, so a client dials it as it dials an SSH forward.
- **Let the client run on after its relay closes.** Its next redial reaches whatever holds the port then.
- **Check the peer's uid or pid.** Not available for TCP on macOS, and the other relays are not the app's to check.
