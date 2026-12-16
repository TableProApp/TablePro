// A shell over the in-process transport, against a server in this process that does what each test asks of it.

use std::error::Error;
use std::io::{Read, Write};
use std::net::Ipv4Addr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

use russh::keys::PrivateKey;
use russh::keys::ssh_key::private::Ed25519Keypair;
use russh::server::{Auth, ChannelOpenHandle, Config, Handler, Msg, Session};
use russh::{Channel, ChannelId, ChannelOpenFailure, Disconnect, Pty, Sig};
use secrecy::SecretString;
use tablepro_core::credentials::{CredentialInteraction, PromptReply};
use tablepro_core::{LivenessPolicy, NetworkEndpoint, SshFailure, TransportError};
use tablepro_process::{PtyChannel, PtyExit, PtySize};
use tablepro_ssh::{InProcessSession, InProcessSsh, SshAuth, SshConfig, SshDestination, SshShellError};
use tablepro_test_support::FakePrompter;
use tokio::io::AsyncReadExt;
use tokio::net::TcpListener;
use tokio_util::sync::CancellationToken;

type TestResult<T = ()> = Result<T, Box<dyn Error>>;

const WAIT: Duration = Duration::from_secs(10);
const SIZE: PtySize = PtySize {
    cols: 100,
    rows: 30,
    pixel_width: 800,
    pixel_height: 480,
};
const FLOOD: usize = 24 * 1024 * 1024;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum Refuses {
    #[default]
    Nothing,
    Session,
    Terminal,
    Shell,
    // The shell request gets no answer at all.
    Silently,
    // The channel open gets no answer until the test gives it.
    Unanswered,
    // The pty-req gets output, and no answer.
    Chattily,
}

// The terminal type, columns, rows, pixel width and height, and modes a pty-req asked for.
type PtyRequest = (String, [u32; 4], Vec<(Pty, u32)>);

#[derive(Default)]
struct Seen {
    refuses: Refuses,
    unanswered: Mutex<Vec<ChannelOpenHandle>>,
    terminals: Mutex<Vec<PtyRequest>>,
    shells: AtomicUsize,
    closed: AtomicUsize,
}

// Answers a line at a time: `exit N`, `kill`, `flood`, `drop` and `half` do what they say, `linger N` reports exit N and
// keeps the channel open, anything else comes back.
#[derive(Clone)]
struct Server {
    seen: Arc<Seen>,
    line: Vec<u8>,
}

impl Handler for Server {
    type Error = russh::Error;

    async fn auth_password(&mut self, _user: &str, password: &str) -> Result<Auth, Self::Error> {
        Ok(match password {
            "s3cret" => Auth::Accept,
            _ => Auth::reject(),
        })
    }

    async fn channel_open_session(
        &mut self,
        _channel: Channel<Msg>,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        match self.seen.refuses {
            Refuses::Session => reply.reject(ChannelOpenFailure::AdministrativelyProhibited).await,
            Refuses::Unanswered => self
                .seen
                .unanswered
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(reply),
            _ => reply.accept().await,
        }
        Ok(())
    }

    async fn channel_open_direct_tcpip(
        &mut self,
        channel: Channel<Msg>,
        _host_to_connect: &str,
        _port_to_connect: u32,
        _originator_address: &str,
        _originator_port: u32,
        reply: ChannelOpenHandle,
        _session: &mut Session,
    ) -> Result<(), Self::Error> {
        reply.accept().await;
        tokio::spawn(async move { channel.data_bytes(&b"database"[..]).await });
        Ok(())
    }

    async fn pty_request(
        &mut self,
        channel: ChannelId,
        term: &str,
        col_width: u32,
        row_height: u32,
        pix_width: u32,
        pix_height: u32,
        modes: &[(Pty, u32)],
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        match self.seen.refuses {
            Refuses::Terminal => return session.channel_failure(channel),
            Refuses::Chattily => {
                let handle = session.handle();
                tokio::spawn(async move {
                    let chunk = vec![b'x'; 32 * 1024];
                    for _ in 0..FLOOD / chunk.len() {
                        if handle.data(channel, chunk.clone()).await.is_err() {
                            return;
                        }
                    }
                });
                return Ok(());
            }
            _ => {}
        }
        self.seen
            .terminals
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .push((
                term.to_owned(),
                [col_width, row_height, pix_width, pix_height],
                modes.to_vec(),
            ));
        session.channel_success(channel)
    }

    async fn shell_request(&mut self, channel: ChannelId, session: &mut Session) -> Result<(), Self::Error> {
        self.seen.shells.fetch_add(1, Ordering::SeqCst);
        match self.seen.refuses {
            Refuses::Shell => session.channel_failure(channel),
            Refuses::Silently => Ok(()),
            _ => {
                session.channel_success(channel)?;
                session.data(channel, &b"welcome\r\n"[..])
            }
        }
    }

    async fn window_change_request(
        &mut self,
        channel: ChannelId,
        col_width: u32,
        row_height: u32,
        _pix_width: u32,
        _pix_height: u32,
        session: &mut Session,
    ) -> Result<(), Self::Error> {
        session.data(channel, format!("size {col_width}x{row_height}\r\n"))
    }

    async fn channel_close(&mut self, _channel: ChannelId, _session: &mut Session) -> Result<(), Self::Error> {
        self.seen.closed.fetch_add(1, Ordering::SeqCst);
        Ok(())
    }

    async fn data(&mut self, channel: ChannelId, data: &[u8], session: &mut Session) -> Result<(), Self::Error> {
        self.line.extend_from_slice(data);
        let Some(end) = self.line.iter().position(|byte| *byte == b'\r') else {
            return Ok(());
        };
        let line: Vec<u8> = self.line.drain(..=end).collect();
        match String::from_utf8_lossy(&line).trim_end() {
            "kill" => {
                session.exit_signal_request(channel, Sig::TERM, false, "", "")?;
                session.close(channel)
            }
            "drop" => session.disconnect(Disconnect::ByApplication, "maintenance", ""),
            // The end of the output first and the status after, as a server may send them.
            "half" => {
                session.eof(channel)?;
                session.exit_status_request(channel, 3)?;
                session.close(channel)
            }
            "flood" => {
                let handle = session.handle();
                tokio::spawn(async move {
                    let chunk = vec![b'x'; 32 * 1024];
                    for _ in 0..FLOOD / chunk.len() {
                        if handle.data(channel, chunk.clone()).await.is_err() {
                            return;
                        }
                    }
                    let _ = handle.data(channel, &b"\r\nflooded\r\n"[..]).await;
                });
                Ok(())
            }
            text => {
                if let Some(status) = text.strip_prefix("linger ").and_then(|status| status.parse().ok()) {
                    return session.exit_status_request(channel, status);
                }
                match text.strip_prefix("exit ").and_then(|status| status.parse().ok()) {
                    Some(status) => {
                        session.exit_status_request(channel, status)?;
                        session.eof(channel)?;
                        session.close(channel)
                    }
                    None => session.data(channel, format!("got {text}\r\n")),
                }
            }
        }
    }
}

struct Host {
    session: Arc<InProcessSession>,
    seen: Arc<Seen>,
    _dir: tempfile::TempDir,
}

impl Host {
    async fn start(refuses: Refuses) -> TestResult<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let port = listener.local_addr()?.port();
        let seen = Arc::new(Seen {
            refuses,
            ..Seen::default()
        });
        let config = Arc::new(Config {
            keys: vec![PrivateKey::from(Ed25519Keypair::from_seed(&[7; 32]))],
            ..Config::default()
        });
        let server = Server {
            seen: seen.clone(),
            line: Vec::new(),
        };
        tokio::spawn(async move {
            if let Ok((stream, _)) = listener.accept().await
                && let Ok(running) = russh::server::run_stream(config, stream, server).await
            {
                let _ = running.await;
            }
        });
        let dir = tempfile::tempdir()?;
        let services = InProcessSsh {
            user_known_hosts: Some(dir.path().join("known_hosts")),
            other_known_hosts: Vec::new(),
            identity_files: Vec::new(),
            agent: None,
            pageant: false,
        };
        let config = SshConfig {
            destination: SshDestination::new("127.0.0.1", Some(port), Some("deploy".to_owned()))?,
            jump_hosts: Vec::new(),
            auth: SshAuth::Password {
                password: SecretString::from("s3cret"),
            },
        };
        let accept = PromptReply::Submitted {
            values: Vec::new(),
            remember: false,
        };
        let session = InProcessSession::connect(
            &config,
            &services,
            &LivenessPolicy::DESKTOP,
            CredentialInteraction::Attended(Arc::new(FakePrompter::new(vec![accept]))),
            CancellationToken::new(),
        )
        .await?;
        Ok(Self {
            session,
            seen,
            _dir: dir,
        })
    }

    async fn shell(&self) -> Result<PtyChannel, SshShellError> {
        self.session
            .open_shell(SIZE, &LivenessPolicy::DESKTOP, Box::new(|| true))
            .await
    }

    async fn answer_late(&self) {
        let unanswered: Vec<_> = self
            .seen
            .unanswered
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .drain(..)
            .collect();
        for reply in unanswered {
            reply.accept().await;
        }
    }

    async fn closes(&self, channels: usize) -> bool {
        let deadline = Instant::now() + WAIT;
        while self.seen.closed.load(Ordering::SeqCst) < channels {
            if Instant::now() >= deadline {
                return false;
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
        true
    }
}

// The shell as the terminal's threads drive it, off the runtime.
async fn on_thread<T: Send + 'static>(body: impl FnOnce() -> T + Send + 'static) -> TestResult<T> {
    Ok(tokio::time::timeout(WAIT, tokio::task::spawn_blocking(body)).await??)
}

fn read_until(reader: &mut dyn Read, needle: &str) -> String {
    let mut seen = Vec::new();
    let mut buffer = [0_u8; 4096];
    loop {
        match reader.read(&mut buffer) {
            Ok(0) | Err(_) => break,
            Ok(read) => seen.extend_from_slice(&buffer[..read]),
        }
        if seen.windows(needle.len()).any(|window| window == needle.as_bytes()) {
            break;
        }
    }
    String::from_utf8_lossy(&seen).into_owned()
}

#[tokio::test(flavor = "multi_thread")]
async fn a_shell_gets_the_terminal_the_tab_has_and_carries_bytes_both_ways() -> TestResult {
    let host = Host::start(Refuses::Nothing).await?;
    let PtyChannel {
        mut reader,
        mut writer,
        device,
    } = host.shell().await?;

    let answered = on_thread(move || {
        let welcome = read_until(&mut reader, "welcome");
        let _ = writer.write_all("chào\r".as_bytes());
        (welcome, read_until(&mut reader, "got chào"), reader, writer)
    })
    .await?;
    let (welcome, echoed, mut reader, _writer) = answered;
    device.resize(PtySize {
        cols: 132,
        rows: 43,
        ..SIZE
    })?;
    let resized = on_thread(move || read_until(&mut reader, "size 132x43")).await?;

    assert!(welcome.contains("welcome"), "{welcome}");
    assert!(echoed.contains("got chào"), "{echoed}");
    assert!(resized.contains("size 132x43"), "{resized}");
    let terminals = host.seen.terminals.lock().unwrap_or_else(PoisonError::into_inner);
    let [(term, size, modes)] = terminals.as_slice() else {
        return Err(format!("{} terminals", terminals.len()).into());
    };
    assert_eq!(term, "xterm-256color");
    assert_eq!(*size, [100, 30, 800, 480]);
    assert!(modes.contains(&(Pty::IUTF8, 1)), "{modes:?}");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn the_shell_s_own_end_is_its_exit_and_the_end_of_its_output() -> TestResult {
    let host = Host::start(Refuses::Nothing).await?;
    for (line, code, signal) in [
        ("exit 7\r", Some(7), None),
        ("kill\r", None, Some(15)),
        ("half\r", Some(3), None),
    ] {
        let PtyChannel {
            mut reader,
            mut writer,
            device,
        } = host.shell().await?;
        let waiting = Arc::clone(&device);

        let exit = on_thread(move || {
            let _ = writer.write_all(line.as_bytes());
            read_until(&mut reader, "no such text");
            waiting.wait_exit(WAIT)
        })
        .await?;

        assert_eq!(exit, Some(PtyExit { code, signal }), "{line:?}");
        assert_eq!(device.exit(), exit);
    }
    assert!(!host.session.is_closed(), "a shell's end closed the tunnel's session");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn each_refusal_names_what_was_refused_and_leaves_no_channel_open() -> TestResult {
    for (refuses, code) in [
        (Refuses::Session, "ssh_shell.refused"),
        (Refuses::Terminal, "ssh_shell.terminal_refused"),
        (Refuses::Shell, "ssh_shell.refused"),
    ] {
        let host = Host::start(refuses).await?;
        let refused = host.shell().await;
        assert_eq!(refused.err().map(|error| error.code()), Some(code));
        if refuses != Refuses::Session {
            assert!(host.closes(1).await, "{refuses:?} left its channel open");
        }
    }
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_server_that_prints_instead_of_answering_is_refused_before_memory_runs_out() -> TestResult {
    let host = Host::start(Refuses::Chattily).await?;

    let refused = host.shell().await;

    assert_eq!(
        refused.err().map(|error| error.code()),
        Some("ssh_shell.terminal_refused")
    );
    assert!(host.closes(1).await, "a flooded channel stayed open");
    assert!(!host.session.is_closed());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_given_up_before_the_channel_opens_lets_its_permit_go_and_closes_the_late_channel() -> TestResult {
    let host = Host::start(Refuses::Unanswered).await?;
    let hurried = LivenessPolicy {
        ssh_channel_open_timeout: Duration::from_millis(300),
        ..LivenessPolicy::DESKTOP
    };
    let held = Arc::new(());
    let permit = {
        let held = Arc::clone(&held);
        move || Arc::strong_count(&held) > 0
    };

    let late = host.session.open_shell(SIZE, &hurried, Box::new(permit)).await;

    assert!(
        matches!(&late, Err(SshShellError::Transport(TransportError::Timeout { .. }))),
        "{late:?}"
    );
    let deadline = Instant::now() + WAIT;
    while Arc::strong_count(&held) > 1 && Instant::now() < deadline {
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    assert_eq!(Arc::strong_count(&held), 1, "an unanswered open kept the permit");
    host.answer_late().await;
    assert!(host.closes(1).await, "a channel confirmed after the call stayed open");
    assert_eq!(host.seen.shells.load(Ordering::SeqCst), 0);
    Ok(())
}

// A server may report an exit and keep the channel: the shell has ended only once the channel is gone.
#[tokio::test(flavor = "multi_thread")]
async fn a_reported_exit_ends_the_shell_only_with_its_channel() -> TestResult {
    let host = Host::start(Refuses::Nothing).await?;
    let PtyChannel {
        mut reader,
        mut writer,
        device,
    } = host.shell().await?;
    let waiting = Arc::clone(&device);

    let (after, early, _reader, _writer) = on_thread(move || {
        let _ = writer.write_all(b"linger 4\r");
        let _ = writer.write_all(b"after\r");
        let after = read_until(&mut reader, "got after");
        (after, waiting.wait_exit(Duration::from_millis(200)), reader, writer)
    })
    .await?;

    assert!(after.contains("got after"), "{after}");
    assert_eq!(early, None, "a reported exit ended a shell whose channel is open");
    assert_eq!(device.exit(), None);
    device.close();
    let waiting = Arc::clone(&device);
    let exit = on_thread(move || waiting.wait_exit(WAIT)).await?;
    assert_eq!(
        exit,
        Some(PtyExit {
            code: Some(4),
            signal: None
        })
    );
    assert!(host.closes(1).await);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_a_shell_nobody_reads_still_closes_its_channel() -> TestResult {
    let host = Host::start(Refuses::Nothing).await?;
    let PtyChannel {
        mut reader,
        mut writer,
        device,
    } = host.shell().await?;
    let _unread = on_thread(move || {
        let _ = writer.write_all(b"flood\r");
        read_until(&mut reader, "xxxx");
        (reader, writer)
    })
    .await?;

    device.close();

    let waiting = Arc::clone(&device);
    assert!(on_thread(move || waiting.wait_exit(WAIT)).await?.is_some());
    assert!(host.closes(1).await, "a close behind unread output was lost");
    assert!(!host.session.is_closed());
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_permit_taken_back_starts_no_shell() -> TestResult {
    let host = Host::start(Refuses::Nothing).await?;

    let refused = host
        .session
        .open_shell(SIZE, &LivenessPolicy::DESKTOP, Box::new(|| false))
        .await;

    assert!(matches!(refused, Err(SshShellError::NotPermitted)), "{refused:?}");
    assert!(host.closes(1).await);
    assert_eq!(host.seen.shells.load(Ordering::SeqCst), 0);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_call_dropped_or_out_of_time_closes_the_channel_the_server_opened() -> TestResult {
    let host = Host::start(Refuses::Silently).await?;
    let hurried = LivenessPolicy {
        ssh_channel_open_timeout: Duration::from_millis(300),
        ..LivenessPolicy::DESKTOP
    };

    let late = host.session.open_shell(SIZE, &hurried, Box::new(|| true)).await;

    assert!(
        matches!(&late, Err(SshShellError::Transport(TransportError::Timeout { .. }))),
        "{late:?}"
    );
    assert!(host.closes(1).await);
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn closing_the_terminal_closes_the_channel_and_keeps_the_tunnel() -> TestResult {
    let host = Host::start(Refuses::Nothing).await?;
    let shell = host.shell().await?;
    let device = Arc::clone(&shell.device);

    device.close();
    device.close();
    let (read, written, exit) = on_thread(move || {
        let PtyChannel {
            mut reader,
            mut writer,
            device,
        } = shell;
        let read = read_until(&mut reader, "no such text");
        // The first can still fit the queue; the bridge is gone for good after that.
        let written = (0..4).all(|_| writer.write_all(b"late\r").is_ok());
        (read, written, device.wait_exit(WAIT))
    })
    .await?;

    assert!(!read.contains("no such text"));
    assert!(!written, "a closed shell still took input");
    assert_eq!(
        exit,
        Some(PtyExit {
            code: None,
            signal: None
        })
    );
    assert!(host.closes(1).await);
    assert!(!host.session.is_closed());

    drop(host.shell().await?);
    assert!(host.closes(2).await, "a dropped terminal left its shell running");
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_lost_session_ends_the_shell_and_a_later_one_says_so() -> TestResult {
    let host = Host::start(Refuses::Nothing).await?;
    let PtyChannel {
        mut reader,
        mut writer,
        device,
    } = host.shell().await?;

    let exit = on_thread(move || {
        let _ = writer.write_all(b"drop\r");
        read_until(&mut reader, "no such text");
        device.wait_exit(WAIT)
    })
    .await?;

    assert_eq!(exit.and_then(|exit| exit.code), None);
    tokio::time::timeout(WAIT, host.session.closed()).await?;
    let after = host.shell().await;
    assert!(
        matches!(
            &after,
            Err(SshShellError::Transport(TransportError::Ssh(
                SshFailure::MasterExited { .. }
            )))
        ),
        "{after:?}"
    );
    Ok(())
}

// The shell outlives the tunnel's own holders, as when a reconnect replaced the connection, and lets the session go
// with its channel.
#[tokio::test(flavor = "multi_thread")]
async fn a_running_shell_keeps_its_session_until_it_ends() -> TestResult {
    let Host {
        session,
        seen: _seen,
        _dir,
    } = Host::start(Refuses::Nothing).await?;
    let closed = session.closed();
    let shell = session
        .open_shell(SIZE, &LivenessPolicy::DESKTOP, Box::new(|| true))
        .await?;
    drop(session);

    let PtyChannel {
        mut reader,
        mut writer,
        device,
    } = shell;
    let answered = on_thread(move || {
        let _ = writer.write_all(b"still\r");
        (read_until(&mut reader, "got still"), reader, writer)
    })
    .await?;
    assert!(answered.0.contains("got still"), "{}", answered.0);

    device.close();
    tokio::time::timeout(WAIT, closed).await?;
    Ok(())
}

#[tokio::test(flavor = "multi_thread")]
async fn a_flood_arrives_whole_and_the_tunnel_still_opens_beside_it() -> TestResult {
    let host = Host::start(Refuses::Nothing).await?;
    let PtyChannel {
        mut reader,
        mut writer,
        device: _device,
    } = host.shell().await?;

    let reading = tokio::task::spawn_blocking(move || {
        let _ = writer.write_all(b"flood\r");
        let mut flooded = 0;
        let mut buffer = vec![0_u8; 64 * 1024];
        while flooded < FLOOD {
            match reader.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(read) => flooded += buffer[..read].iter().filter(|byte| **byte == b'x').count(),
            }
        }
        (flooded, reader, writer)
    });
    let target = NetworkEndpoint::new("127.0.0.1", 5432)?;
    let mut stream = host
        .session
        .forward(target, &LivenessPolicy::DESKTOP)
        .await?
        .open()
        .await?;
    let mut beside = [0_u8; 8];
    tokio::time::timeout(WAIT, stream.read_exact(&mut beside)).await??;
    let (flooded, _reader, _writer) = tokio::time::timeout(Duration::from_secs(60), reading).await??;

    assert_eq!(&beside, b"database");
    assert_eq!(flooded, FLOOD);
    Ok(())
}
