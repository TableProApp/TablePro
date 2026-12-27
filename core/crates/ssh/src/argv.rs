use std::ffi::OsString;
use std::os::unix::ffi::{OsStrExt, OsStringExt};
use std::path::Path;

use tablepro_core::{LivenessPolicy, NetworkEndpoint};

use crate::host_key_checking::HostKeyChecking;
use crate::{SshAuth, SshConfig};

const FORCED_OPTIONS: [&str; 14] = [
    "ControlMaster=yes",
    "ControlPersist=no",
    "ForkAfterAuthentication=no",
    "StreamLocalBindMask=0177",
    "BatchMode=no",
    "VisualHostKey=no",
    "Tunnel=no",
    "ClearAllForwardings=yes",
    "ExitOnForwardFailure=yes",
    "ForwardAgent=no",
    "ForwardX11=no",
    "PermitLocalCommand=no",
    "RequestTTY=no",
    "LogLevel=INFO",
];

#[derive(Debug, Clone, Copy)]
pub(crate) enum ControlOp<'a> {
    Check,
    Forward {
        listen: &'a Path,
        target: &'a NetworkEndpoint,
    },
    Cancel {
        listen: &'a Path,
        target: &'a NetworkEndpoint,
    },
    Exit,
}

/// `config_file` is the ssh_config the master and every jump host's ssh
/// read in place of OpenSSH's own, which ssh.c hands on to each hop.
pub(crate) fn master_args(
    config: &SshConfig,
    control: &Path,
    liveness: &LivenessPolicy,
    host_keys: Option<HostKeyChecking>,
    config_file: Option<&Path>,
    identities_only: bool,
) -> Vec<OsString> {
    let mut args: Vec<OsString> = Vec::new();
    if let Some(config_file) = config_file {
        args.push("-F".into());
        args.push(config_file.as_os_str().to_owned());
    }
    args.extend(["-M", "-N", "-T"].into_iter().map(OsString::from));
    push_option(&mut args, control_path_option(control));
    for option in &FORCED_OPTIONS[..FORCED_OPTIONS.len() - 1] {
        push_option(&mut args, OsString::from(option));
    }
    // The app's dialog is the trust decision, so accept-new and no are raised to ask; a config's yes stays a refusal.
    if matches!(host_keys, Some(HostKeyChecking::AcceptNew | HostKeyChecking::No)) {
        push_option(&mut args, OsString::from("StrictHostKeyChecking=ask"));
    }
    push_option(
        &mut args,
        format!("ConnectTimeout={}", liveness.connect_timeout.as_secs()).into(),
    );
    push_option(
        &mut args,
        format!("ServerAliveInterval={}", liveness.ssh_keepalive_interval.as_secs()).into(),
    );
    push_option(
        &mut args,
        format!("ServerAliveCountMax={}", liveness.ssh_keepalive_max).into(),
    );
    push_option(&mut args, OsString::from("LogLevel=INFO"));

    if !config.jump_hosts.is_empty() {
        let hops: Vec<String> = config.jump_hosts.iter().map(ToString::to_string).collect();
        args.push("-J".into());
        args.push(hops.join(",").into());
    }
    match &config.auth {
        SshAuth::Agent => {}
        SshAuth::PrivateKey { path, .. } => {
            if let Some(path) = path {
                args.push("-i".into());
                args.push(path.as_os_str().to_owned());
                // ssh offers the agent's other keys before a file-only key; MaxAuthTries can end the login first.
                if identities_only {
                    push_option(&mut args, "IdentitiesOnly=yes".into());
                }
            }
        }
        SshAuth::Password { .. } => {
            push_option(
                &mut args,
                "PreferredAuthentications=password,keyboard-interactive,publickey".into(),
            );
        }
        SshAuth::KeyboardInteractive => {
            push_option(
                &mut args,
                "PreferredAuthentications=keyboard-interactive,password,publickey".into(),
            );
        }
    }
    if let Some(port) = config.destination.port() {
        args.push("-p".into());
        args.push(port.to_string().into());
    }
    if let Some(user) = config.destination.user() {
        args.push("-l".into());
        args.push(user.into());
    }
    args.push("--".into());
    args.push(config.destination.host().into());
    args
}

pub(crate) fn control_args(control: &Path, op: ControlOp<'_>) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec!["-F".into(), "none".into()];
    push_option(&mut args, control_path_option(control));
    push_option(&mut args, "LogLevel=INFO".into());
    let (name, forward) = match op {
        ControlOp::Check => ("check", None),
        ControlOp::Forward { listen, target } => ("forward", Some((listen, target))),
        ControlOp::Cancel { listen, target } => ("cancel", Some((listen, target))),
        ControlOp::Exit => ("exit", None),
    };
    args.push("-O".into());
    args.push(name.into());
    if let Some((listen, target)) = forward {
        let mut spec = listen.as_os_str().to_owned();
        spec.push(format!(":{target}"));
        args.push("-L".into());
        args.push(spec);
    }
    args.push("--".into());
    args.push("tablepro".into());
    args
}

// A shell as a client of the running master. ssh that finds no master, or one whose server refuses the session, goes on
// to log in by itself: the proxy command gives that connection nothing to talk to, and nothing here could answer a
// prompt. No escape character, so a line that starts with ~ reaches the server as typed.
#[cfg(not(any(target_os = "ios", target_os = "android")))]
pub(crate) fn shell_args(control: &Path) -> Vec<OsString> {
    let mut args: Vec<OsString> = vec!["-F".into(), "none".into(), "-tt".into()];
    push_option(&mut args, control_path_option(control));
    for option in [
        "ControlMaster=no",
        "ProxyCommand=false",
        "BatchMode=yes",
        "StrictHostKeyChecking=yes",
        "ForwardAgent=no",
        "ForwardX11=no",
        "PermitLocalCommand=no",
        "EscapeChar=none",
        "LogLevel=ERROR",
    ] {
        push_option(&mut args, option.into());
    }
    args.push("--".into());
    args.push("tablepro".into());
    args
}

fn push_option(args: &mut Vec<OsString>, option: OsString) {
    args.push("-o".into());
    args.push(option);
}

fn control_path_option(control: &Path) -> OsString {
    let mut bytes = b"ControlPath=".to_vec();
    for &byte in control.as_os_str().as_bytes() {
        if byte == b'%' {
            bytes.push(b'%');
        }
        bytes.push(byte);
    }
    OsString::from_vec(bytes)
}

#[cfg(test)]
mod tests {
    use std::ffi::OsStr;
    use std::path::PathBuf;

    use secrecy::SecretString;

    use super::*;
    use crate::SshDestination;

    fn config(port: Option<u16>, user: Option<&str>, auth: SshAuth) -> SshConfig {
        SshConfig {
            destination: SshDestination::new("db-bastion", port, user.map(str::to_owned)).unwrap(),
            jump_hosts: Vec::new(),
            auth,
        }
    }

    fn strings(args: &[OsString]) -> Vec<&str> {
        args.iter().map(|arg| arg.to_str().unwrap()).collect()
    }

    #[test]
    fn master_argv_is_exact() {
        let args = master_args(
            &config(None, None, SshAuth::Agent),
            Path::new("/run/user/1000/app/ssh/0123456789abcdef/89abcdef/control"),
            &LivenessPolicy::DESKTOP,
            None,
            None,
            false,
        );
        assert_eq!(
            strings(&args),
            [
                "-M",
                "-N",
                "-T",
                "-o",
                "ControlPath=/run/user/1000/app/ssh/0123456789abcdef/89abcdef/control",
                "-o",
                "ControlMaster=yes",
                "-o",
                "ControlPersist=no",
                "-o",
                "ForkAfterAuthentication=no",
                "-o",
                "StreamLocalBindMask=0177",
                "-o",
                "BatchMode=no",
                "-o",
                "VisualHostKey=no",
                "-o",
                "Tunnel=no",
                "-o",
                "ClearAllForwardings=yes",
                "-o",
                "ExitOnForwardFailure=yes",
                "-o",
                "ForwardAgent=no",
                "-o",
                "ForwardX11=no",
                "-o",
                "PermitLocalCommand=no",
                "-o",
                "RequestTTY=no",
                "-o",
                "ConnectTimeout=10",
                "-o",
                "ServerAliveInterval=15",
                "-o",
                "ServerAliveCountMax=3",
                "-o",
                "LogLevel=INFO",
                "--",
                "db-bastion",
            ]
        );
    }

    #[test]
    fn only_a_config_that_would_skip_the_host_key_dialog_is_overridden() {
        let cases = [
            (None, None),
            (Some(HostKeyChecking::Yes), None),
            (Some(HostKeyChecking::Ask), None),
            (Some(HostKeyChecking::AcceptNew), Some("StrictHostKeyChecking=ask")),
            (Some(HostKeyChecking::No), Some("StrictHostKeyChecking=ask")),
        ];
        for (host_keys, expected) in cases {
            let auths = [
                SshAuth::Agent,
                SshAuth::PrivateKey {
                    path: None,
                    passphrase: None,
                },
                SshAuth::Password {
                    password: SecretString::from("secret"),
                },
                SshAuth::KeyboardInteractive,
            ];
            for auth in auths {
                let args = master_args(
                    &config(None, None, auth),
                    Path::new("/tmp/control"),
                    &LivenessPolicy::DESKTOP,
                    host_keys,
                    None,
                    false,
                );
                let strict: Vec<&str> = strings(&args)
                    .into_iter()
                    .filter(|arg| arg.starts_with("StrictHostKeyChecking="))
                    .collect();
                assert_eq!(strict, expected.into_iter().collect::<Vec<_>>(), "{host_keys:?}");
            }
        }
    }

    #[test]
    fn port_and_user_only_when_set() {
        let control = Path::new("/tmp/control");
        let without = strings(&master_args(
            &config(None, None, SshAuth::Agent),
            control,
            &LivenessPolicy::DESKTOP,
            None,
            None,
            false,
        ))
        .join(" ");
        assert!(!without.contains(" -p ") && !without.contains(" -l "));
        let with = master_args(
            &config(Some(2222), Some("deploy"), SshAuth::Agent),
            control,
            &LivenessPolicy::DESKTOP,
            None,
            None,
            false,
        );
        assert_eq!(
            strings(&with[with.len() - 6..]),
            ["-p", "2222", "-l", "deploy", "--", "db-bastion"]
        );
    }

    #[test]
    fn jump_hosts_render_one_minus_j() {
        let mut with_jumps = config(None, None, SshAuth::Agent);
        with_jumps.jump_hosts = SshDestination::parse_jump_list("ops@jump1:2200,[fd00::1]").unwrap();
        let args = master_args(
            &with_jumps,
            Path::new("/tmp/control"),
            &LivenessPolicy::DESKTOP,
            None,
            None,
            false,
        );
        let args = strings(&args);
        assert_eq!(args.iter().filter(|arg| **arg == "-J").count(), 1);
        let position = args.iter().position(|arg| *arg == "-J").unwrap();
        assert_eq!(args[position + 1], "ops@jump1:2200,[fd00::1]");
    }

    #[test]
    fn a_config_file_comes_first_so_every_hop_gets_it() {
        let args = master_args(
            &config(None, None, SshAuth::Agent),
            Path::new("/tmp/control"),
            &LivenessPolicy::DESKTOP,
            None,
            Some(Path::new("/run/user/1000/m/ssh_config")),
            false,
        );

        assert_eq!(strings(&args)[..3], ["-F", "/run/user/1000/m/ssh_config", "-M"]);
        assert_eq!(strings(&args).iter().filter(|arg| **arg == "-F").count(), 1);
    }

    #[test]
    fn private_key_path_adds_minus_i() {
        let key_file = |identities_only| {
            let auth = SshAuth::PrivateKey {
                path: Some(PathBuf::from("/home/deploy/.ssh/id_ed25519")),
                passphrase: None,
            };
            let args = master_args(
                &config(None, None, auth),
                Path::new("/tmp/control"),
                &LivenessPolicy::DESKTOP,
                None,
                None,
                identities_only,
            );
            strings(&args).join(" ")
        };
        let pinned = key_file(true);
        let unpinned = key_file(false);
        assert!(
            pinned.contains(" -i /home/deploy/.ssh/id_ed25519 -o IdentitiesOnly=yes -- db-bastion"),
            "{pinned}"
        );
        assert!(
            unpinned.contains(" -i /home/deploy/.ssh/id_ed25519 -- db-bastion"),
            "{unpinned}"
        );

        let without_path = SshAuth::PrivateKey {
            path: None,
            passphrase: None,
        };
        let args = master_args(
            &config(None, None, without_path),
            Path::new("/tmp/control"),
            &LivenessPolicy::DESKTOP,
            None,
            None,
            true,
        );
        assert!(!strings(&args).contains(&"-i"));
        assert!(!strings(&args).contains(&"IdentitiesOnly=yes"));
    }

    #[test]
    fn preferred_authentications_per_mode() {
        let cases = [
            (SshAuth::Agent, None),
            (
                SshAuth::Password {
                    password: SecretString::from("secret"),
                },
                Some("PreferredAuthentications=password,keyboard-interactive,publickey"),
            ),
            (
                SshAuth::KeyboardInteractive,
                Some("PreferredAuthentications=keyboard-interactive,password,publickey"),
            ),
        ];
        for (auth, expected) in cases {
            let args = master_args(
                &config(None, None, auth),
                Path::new("/tmp/control"),
                &LivenessPolicy::DESKTOP,
                None,
                None,
                false,
            );
            let preferred = strings(&args)
                .into_iter()
                .find(|arg| arg.starts_with("PreferredAuthentications="));
            assert_eq!(preferred, expected);
        }
    }

    #[test]
    fn a_shell_only_ever_joins_the_running_master() {
        assert_eq!(
            strings(&shell_args(Path::new("/run/user/1000/m/control%"))),
            [
                "-F",
                "none",
                "-tt",
                "-o",
                "ControlPath=/run/user/1000/m/control%%",
                "-o",
                "ControlMaster=no",
                "-o",
                "ProxyCommand=false",
                "-o",
                "BatchMode=yes",
                "-o",
                "StrictHostKeyChecking=yes",
                "-o",
                "ForwardAgent=no",
                "-o",
                "ForwardX11=no",
                "-o",
                "PermitLocalCommand=no",
                "-o",
                "EscapeChar=none",
                "-o",
                "LogLevel=ERROR",
                "--",
                "tablepro",
            ]
        );
    }

    #[test]
    fn control_commands_start_with_f_none() {
        let target = NetworkEndpoint::new("fd00::5", 5432).unwrap();
        let listen = PathBuf::from("/run/user/1000/m/f1");
        let control = Path::new("/run/user/1000/m/control%");
        let ops = [
            ControlOp::Check,
            ControlOp::Forward {
                listen: &listen,
                target: &target,
            },
            ControlOp::Cancel {
                listen: &listen,
                target: &target,
            },
            ControlOp::Exit,
        ];
        for op in ops {
            let args = control_args(control, op);
            let args = strings(&args);
            assert_eq!(
                args[..6],
                [
                    "-F",
                    "none",
                    "-o",
                    "ControlPath=/run/user/1000/m/control%%",
                    "-o",
                    "LogLevel=INFO"
                ]
            );
            assert_eq!(args[args.len() - 2..], ["--", "tablepro"]);
        }
        let forward = control_args(
            control,
            ControlOp::Forward {
                listen: &listen,
                target: &target,
            },
        );
        assert_eq!(
            strings(&forward)[6..10],
            ["-O", "forward", "-L", "/run/user/1000/m/f1:[fd00::5]:5432"]
        );
        assert_eq!(OsStr::new("check"), control_args(control, ControlOp::Check)[7]);
    }
}
