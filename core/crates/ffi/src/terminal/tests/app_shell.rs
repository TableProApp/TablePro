// A shell the app runs, which the test plays over the descriptor it was given: what the terminal draws, types and
// resizes, and how each end reaches the other.

use std::io::{Read, Write};
use std::os::fd::{FromRawFd, OwnedFd};
use std::os::unix::net::UnixStream;

use super::*;

#[derive(Debug, PartialEq, Eq)]
enum Heard {
    Size(u16, u16),
    Close,
}

struct Device(Mutex<Sender<Heard>>);

impl TerminalAppShellDevice for Device {
    fn resize(&self, cols: u16, rows: u16, _pixel_width: u16, _pixel_height: u16) {
        let _ = self.0.lock().unwrap().send(Heard::Size(cols, rows));
    }

    fn close(&self) {
        let _ = self.0.lock().unwrap().send(Heard::Close);
    }
}

fn shell() -> (Arc<TerminalAppShell>, UnixStream, Receiver<Heard>) {
    let (sender, heard) = mpsc::channel();
    let shell = TerminalAppShell::new(Box::new(Device(Mutex::new(sender)))).unwrap();
    let descriptor = shell.take_descriptor().expect("the app's end");
    assert_eq!(shell.take_descriptor(), None);
    // SAFETY: take_descriptor hands its caller the only owner of an open socket.
    let far = UnixStream::from(unsafe { OwnedFd::from_raw_fd(descriptor) });
    far.set_read_timeout(Some(WAIT)).unwrap();
    (shell, far, heard)
}

fn sample_open() -> TerminalAppShellOpen {
    let TerminalSshShellOpen {
        size,
        scrollback_lines,
        theme,
        option_as_alt,
        ..
    } = sample_ssh_shell(true);
    TerminalAppShellOpen {
        size,
        scrollback_lines,
        theme,
        option_as_alt,
    }
}

async fn opened(shell: &TerminalAppShell) -> (Arc<TerminalSession>, Receiver<String>) {
    let (wake, wakes) = listener();
    let terminal = shell.open_terminal(sample_open(), wake, None).await.unwrap();
    (terminal, wakes)
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_shell_of_the_app_is_drawn_typed_to_resized_and_ends_with_its_code() {
    let (shell, mut far, heard) = shell();
    far.write_all(b"before the terminal\r\n").unwrap();
    let (terminal, wakes) = opened(&shell).await;
    assert_eq!(heard.recv_timeout(WAIT).unwrap(), Heard::Size(80, 24));
    assert_eq!(terminal.pid(), 0);

    assert!(terminal.write_text("ls\r".into()));
    let mut typed = [0; 3];
    far.read_exact(&mut typed).unwrap();
    assert_eq!(&typed, b"ls\r");

    terminal
        .resize(TerminalSize {
            cols: 132,
            ..sample_open().size
        })
        .unwrap();
    assert_eq!(heard.recv_timeout(WAIT).unwrap(), Heard::Size(132, 24));

    far.write_all(b"last words\r\n").unwrap();
    drop(far);
    shell.exited(Some(7), None);
    let (events, _threads) = until_exit(&terminal, &wakes);
    assert_eq!(
        events.last(),
        Some(&TerminalEvent::Exited {
            exit_code: Some(7),
            exit_signal: None
        })
    );
    let screen = terminal.text(TerminalTextRange::Viewport).await.unwrap();
    assert!(
        screen.contains("before the terminal") && screen.contains("last words"),
        "{screen}"
    );
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn closing_the_terminal_tells_the_app_and_ends_its_bytes() {
    let (shell, mut far, heard) = shell();
    let (terminal, _wakes) = opened(&shell).await;
    assert_eq!(heard.recv_timeout(WAIT).unwrap(), Heard::Size(80, 24));

    terminal.close();

    assert_eq!(heard.recv_timeout(WAIT).unwrap(), Heard::Close);
    assert_eq!(far.read(&mut [0; 8]).unwrap(), 0);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_cancelled_open_closes_the_shell_and_a_shell_opens_one_terminal() {
    let (shell, _far, heard) = shell();
    let cancel = CancelToken::new();
    cancel.cancel();
    let refused = shell.open_terminal(sample_open(), listener().0, Some(cancel)).await;
    assert_eq!(refused.expect_err("a cancel").code(), "cancelled");
    assert_eq!(heard.recv_timeout(WAIT).unwrap(), Heard::Close);

    let again = shell.open_terminal(sample_open(), listener().0, None).await;
    assert_eq!(again.expect_err("a refusal").code(), "terminal.shell_taken");
}
