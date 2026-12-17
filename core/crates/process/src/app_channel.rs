// A shell the app runs itself, such as one on an SSH session it holds outside the core (core ADR 0144). Its bytes
// travel over a socket pair, whose far end the app relays, so each side waits while the other does not read.

use std::io;
use std::net::Shutdown;
use std::os::fd::OwnedFd;
use std::os::unix::net::UnixStream;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, MutexGuard, PoisonError};
use std::time::Duration;

use crate::pty_device::{PtyChannel, PtyDevice, PtyError, PtyExit, PtySize};

// Both calls return at once.
pub trait AppShell: Send + Sync {
    fn resize(&self, size: PtySize);

    // Once, when the terminal closes the shell or lets it go.
    fn close(&self);
}

// The app's end is its own to close: the terminal's output ends when it does.
pub fn app_channel(shell: Box<dyn AppShell>) -> io::Result<(PtyChannel, OwnedFd, AppShellExit)> {
    let (near, far) = UnixStream::pair()?;
    // A library's process may leave SIGPIPE at its default, which ends the app on a write to a shell that is gone.
    #[cfg(target_vendor = "apple")]
    rustix::net::sockopt::set_socket_nosigpipe(&near, true)?;
    let exit = AppShellExit::default();
    let channel = PtyChannel {
        reader: Box::new(near.try_clone()?),
        writer: Box::new(near.try_clone()?),
        device: Arc::new(AppDevice {
            shell,
            near,
            exit: exit.clone(),
            closed: AtomicBool::new(false),
        }),
    };
    Ok((channel, far.into(), exit))
}

// How the app says its shell ended. The first report stands.
#[derive(Debug, Clone, Default)]
pub struct AppShellExit(Arc<Ending>);

#[derive(Debug, Default)]
struct Ending {
    exit: Mutex<Option<PtyExit>>,
    reported: Condvar,
}

impl AppShellExit {
    pub fn report(&self, exit: PtyExit) {
        self.lock().get_or_insert(exit);
        self.0.reported.notify_all();
    }

    fn wait(&self, timeout: Duration) -> Option<PtyExit> {
        let exit = self.lock();
        *self
            .0
            .reported
            .wait_timeout_while(exit, timeout, |exit| exit.is_none())
            .unwrap_or_else(PoisonError::into_inner)
            .0
    }

    fn lock(&self) -> MutexGuard<'_, Option<PtyExit>> {
        self.0.exit.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

struct AppDevice {
    shell: Box<dyn AppShell>,
    near: UnixStream,
    exit: AppShellExit,
    closed: AtomicBool,
}

impl PtyDevice for AppDevice {
    fn resize(&self, size: PtySize) -> Result<(), PtyError> {
        if !self.closed.load(Ordering::Acquire) && self.exit().is_none() {
            self.shell.resize(size);
        }
        Ok(())
    }

    fn close(&self) {
        if self.closed.swap(true, Ordering::AcqRel) {
            return;
        }
        // Wakes the reader and the writer, whatever the app does with its end.
        let _ = self.near.shutdown(Shutdown::Both);
        self.shell.close();
    }

    fn exit(&self) -> Option<PtyExit> {
        *self.exit.lock()
    }

    fn wait_exit(&self, timeout: Duration) -> Option<PtyExit> {
        self.exit.wait(timeout)
    }
}

impl Drop for AppDevice {
    fn drop(&mut self) {
        self.close();
    }
}

#[cfg(test)]
mod tests {
    use std::io::{Read, Write};

    use super::*;

    #[derive(Default)]
    struct Heard {
        sizes: Mutex<Vec<(u16, u16)>>,
        closes: Mutex<u32>,
    }

    struct Far(Arc<Heard>);

    impl AppShell for Far {
        fn resize(&self, size: PtySize) {
            self.0.sizes.lock().unwrap().push((size.cols, size.rows));
        }

        fn close(&self) {
            *self.0.closes.lock().unwrap() += 1;
        }
    }

    fn opened() -> (PtyChannel, UnixStream, AppShellExit, Arc<Heard>) {
        let heard = Arc::new(Heard::default());
        let (channel, far, exit) = app_channel(Box::new(Far(Arc::clone(&heard)))).unwrap();
        (channel, UnixStream::from(far), exit, heard)
    }

    const SIZE: PtySize = PtySize {
        cols: 80,
        rows: 24,
        pixel_width: 800,
        pixel_height: 480,
    };

    const EXIT: PtyExit = PtyExit {
        code: Some(3),
        signal: None,
    };

    #[test]
    fn bytes_cross_both_ways_and_the_output_ends_with_the_apps_end() {
        let (mut channel, mut far, _exit, _heard) = opened();
        channel.writer.write_all(b"ls\r").unwrap();
        let mut typed = [0; 3];
        far.read_exact(&mut typed).unwrap();
        assert_eq!(&typed, b"ls\r");

        far.write_all(b"last words").unwrap();
        drop(far);
        let mut output = Vec::new();
        channel.reader.read_to_end(&mut output).unwrap();
        assert_eq!(output, b"last words");
        assert!(channel.writer.write_all(b"x").is_err());
    }

    #[test]
    fn the_app_hears_each_size_until_the_shell_ended_and_one_close() {
        let (channel, _far, exit, heard) = opened();
        channel.device.resize(SIZE).unwrap();
        assert_eq!(channel.device.wait_exit(Duration::ZERO), None);
        exit.report(EXIT);
        exit.report(PtyExit {
            code: None,
            signal: Some(9),
        });
        channel.device.resize(PtySize { cols: 100, ..SIZE }).unwrap();
        assert_eq!(*heard.sizes.lock().unwrap(), [(80, 24)]);
        assert_eq!(channel.device.wait_exit(Duration::ZERO), Some(EXIT));

        channel.device.close();
        drop(channel);
        assert_eq!(*heard.closes.lock().unwrap(), 1);
    }

    #[test]
    fn a_close_wakes_a_reader_and_a_writer_the_app_left_waiting() {
        let (channel, _far, _exit, heard) = opened();
        let PtyChannel {
            mut reader,
            mut writer,
            device,
        } = channel;
        let reading = std::thread::spawn(move || reader.read(&mut [0; 8]));
        let writing = std::thread::spawn(move || writer.write_all(&vec![0; 8 << 20]));
        std::thread::sleep(Duration::from_millis(50));
        device.close();
        assert_eq!(reading.join().unwrap().unwrap(), 0);
        assert!(writing.join().unwrap().is_err());
        assert_eq!(*heard.closes.lock().unwrap(), 1);
    }

    #[test]
    fn a_shell_let_go_without_a_close_hears_one() {
        let (channel, _far, _exit, heard) = opened();
        drop(channel);
        assert_eq!(*heard.closes.lock().unwrap(), 1);
    }
}
