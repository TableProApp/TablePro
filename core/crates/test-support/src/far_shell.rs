use std::io::{self, Cursor, Read, Write};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Condvar, Mutex, PoisonError};
use std::time::Duration;

use tablepro_process::{PtyChannel, PtyDevice, PtyError, PtyExit, PtySize};

use crate::lock;

// A shell on another machine, which the test plays: it prints, ends and reads what was typed, resized and closed.
#[derive(Debug)]
pub struct FarShell {
    typed: Mutex<Receiver<Vec<u8>>>,
    device: Arc<Device>,
}

impl FarShell {
    pub fn new() -> (PtyChannel, Self) {
        let (output, unread) = mpsc::channel();
        let (typing, typed) = mpsc::channel();
        let device = Arc::new(Device {
            output: Mutex::new(Some(output)),
            ..Device::default()
        });
        let channel = PtyChannel {
            reader: Box::new(FarReader {
                unread,
                chunk: Cursor::default(),
            }),
            writer: Box::new(FarWriter(typing)),
            device: Arc::new(Closing(device.clone())),
        };
        let shell = Self {
            typed: Mutex::new(typed),
            device,
        };
        (channel, shell)
    }

    // Nothing once the shell ended.
    pub fn print(&self, text: &str) {
        if let Some(output) = lock(&self.device.output).as_ref() {
            let _ = output.send(text.as_bytes().to_vec());
        }
    }

    pub fn end(&self, code: Option<i32>, signal: Option<i32>) {
        self.device.end(PtyExit { code, signal });
    }

    pub fn typed(&self, wait: Duration) -> Result<Vec<u8>, RecvTimeoutError> {
        lock(&self.typed).recv_timeout(wait)
    }

    pub fn sizes(&self) -> Vec<PtySize> {
        lock(&self.device.sizes).clone()
    }

    // The terminal closed it, or let it go.
    pub fn is_closed(&self) -> bool {
        *lock(&self.device.closed)
    }
}

#[derive(Debug, Default)]
struct Device {
    sizes: Mutex<Vec<PtySize>>,
    output: Mutex<Option<Sender<Vec<u8>>>>,
    exit: Mutex<Option<PtyExit>>,
    ended: Condvar,
    closed: Mutex<bool>,
}

impl Device {
    fn end(&self, exit: PtyExit) {
        lock(&self.exit).get_or_insert(exit);
        self.ended.notify_all();
        lock(&self.output).take();
    }
}

// Let go without a close, it closes, as a real one does.
struct Closing(Arc<Device>);

impl PtyDevice for Closing {
    fn resize(&self, size: PtySize) -> Result<(), PtyError> {
        lock(&self.0.sizes).push(size);
        Ok(())
    }

    fn close(&self) {
        *lock(&self.0.closed) = true;
        self.0.end(PtyExit {
            code: None,
            signal: None,
        });
    }

    fn exit(&self) -> Option<PtyExit> {
        *lock(&self.0.exit)
    }

    fn wait_exit(&self, timeout: Duration) -> Option<PtyExit> {
        *self
            .0
            .ended
            .wait_timeout_while(lock(&self.0.exit), timeout, |exit| exit.is_none())
            .unwrap_or_else(PoisonError::into_inner)
            .0
    }
}

impl Drop for Closing {
    fn drop(&mut self) {
        self.close();
    }
}

struct FarReader {
    unread: Receiver<Vec<u8>>,
    chunk: Cursor<Vec<u8>>,
}

impl Read for FarReader {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        loop {
            let read = self.chunk.read(buf)?;
            if read > 0 || buf.is_empty() {
                return Ok(read);
            }
            match self.unread.recv() {
                Ok(chunk) => self.chunk = Cursor::new(chunk),
                Err(_) => return Ok(0),
            }
        }
    }
}

struct FarWriter(Sender<Vec<u8>>);

impl Write for FarWriter {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0
            .send(buf.to_vec())
            .map(|()| buf.len())
            .map_err(|_| io::ErrorKind::BrokenPipe.into())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}
