# 0126: A team connection carries its kubectl or AWS SSM tunnel preset, each member approved

- **Status**: Accepted; amends 0044 and 0056
- **Date**: 2026-12-09

## Context

[0044](0044-sync-through-one-service-run-by-us-or-on-premises.md) kept tunnel commands out of every scope (What syncs, Never) and dropped them on a team pull (Fields a pull applies only with approval). A team whose databases sit behind AWS Session Manager or a Kubernetes service then shares a connection each member finishes by hand, and an SSM preset names one instance, which a replaced bastion no longer is.

The Mac's tunnel command has two presets that run a fixed program with arguments, `kubectl port-forward` and `aws ssm start-session` with the fixed `AWS-StartPortForwardingSessionToRemoteHost` document, and a custom command line. Team copies 0.73 to 0.86 published still hold the whole tunnel, custom commands and executable paths included, and every later edit sends it back up from the base.

On 2026-12-09 the maintainer decided that a team carries the two presets, approved member by member, and never a command line or an executable.

## Decision

- **What travels.** A team copy's `tunnelCommand` holds a kubectl or SSM preset with only that method's members, an empty one left out:
  - kubectl: `kubernetesResource`, `kubernetesNamespace`, `kubernetesContext`;
  - SSM: `awsTargetKind`, `instance` or `tag` and always written, then `awsTarget` for an instance or `awsTagKey` and `awsTagValue` for a tag, then `awsProfile` and `awsRegion`.
- **Never from a team.** `command` and `executablePath` stay `Dropped`. Each device finds `kubectl` or `aws` itself.
- **Approval.** `tunnelCommand` and each preset member are `Approval(Always)`, so a pulled change waits member by member, as `sshConfig` does.
- **A copy an earlier build kept.** That build never took the tunnel into the store while its base kept it, so once per team, before the first pass pulls or pushes it, each member the base holds and the store lacks waits for approval as a pulled change would, the store unchanged, and the Team Library store's `tunnels_asked` marks the team, so a later removal made on the device goes up.
- **Reading.** `team_connection` reads the preset into `device.tunnel_command`. A custom command, a method no build names and an SSM target kind this build does not know read as no tunnel.
- **Refusal.** `item_connection` hides a row whose preset kubectl or aws would misread, as it hides an SSH host `ssh` would misread:
  - a value that starts with a dash or holds whitespace, as the Mac's `TunnelCommandBuilder` checks one;
  - an instance target in no form AWS documents (`^i-[0-9a-f]{8}([0-9a-f]{9})?$`, `^mi-[0-9a-f]{17}$`, `^ecs:[A-Za-z0-9_-]+$`, `^sagemaker-cluster:[A-Za-z0-9_-]+$`), which keeps out `file://` and `fileb://`: the CLI reads such a `--target` as a file and sends what it holds;
  - an empty tag key or value, a key over 128 or a value over 256 characters;
  - an SSM preset whose target kind it cannot read.
- **Sealed destination** ([0056](0056-end-to-end-keys-per-account-and-device.md), Envelopes and history). For a `library_connection`'s `password`, `ssl_key_passphrase` and `plugin.<field id>`, `dest` adds `tunnelCommand` with `method` and the preset members above, the target kind always written, `instance` when the record names none. A record with no preset, or with a custom command, keeps the `dest` earlier builds sealed for. The SSH secrets' `dest` is unchanged.
- **The core runs none.** `connect_saved`, `connect_shared_row` and `test_connection` refuse a connection whose `device.tunnel_command` is set with `transport.tunnel_command_unsupported`, before any secret is read: the core has no tunnel command transport, and a kubectl row's host is this device's `localhost`.
- **Personal scope unchanged.** A tunnel command stays device-only there.

## Consequences

- A password sealed for a preset row by this build does not open on 0.91 or older, and one sealed there does not open here: the other build asks for it. Those Macs, Windows and Linux use no team tunnel.
- A legacy custom row shows with no tunnel and its password still opens. Its command and executable stay on the server, put back from the base on each push, and never run.
- A legacy SSM row whose target the documented forms refuse is hidden from every member until an editor fixes it.
- A preset signs in with each person's own AWS profile or kube context; each app asks before that use.
- `TunnelCommand` keeps members a newer build wrote. The previous stable drops `aws_target_kind` and the tag members on its next write of the library, so a tag target comes back as an empty instance target after a downgrade.
