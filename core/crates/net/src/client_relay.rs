use std::future::Future;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::sync::Arc;
use std::time::Duration;

use socket2::{Domain, Protocol, Socket, Type};
use tablepro_core::TransportStream;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{OwnedSemaphorePermit, Semaphore};
use tokio::task::JoinSet;

const ACCEPT_RETRY: Duration = Duration::from_millis(50);

// As std's listeners have it.
const BACKLOG: i32 = 128;

// Owner checks under way at once. Any process on the machine can connect, so one past these closes unread, and a flood
// of them takes no more of the blocking pool than this.
const ADMITTING: usize = 8;

// A port on 127.0.0.1 for one program the app starts, such as a terminal's database client (core ADR 0143). A
// connection whose process `admits` accepts is relayed to a stream `dial` opens; any other closes before a dial.
#[derive(Debug)]
pub struct ClientRelay {
    listener: TcpListener,
    address: SocketAddr,
    // The relay's own, so a serve that starts again shares the checks the one before it left running.
    admitting: Arc<Semaphore>,
}

impl ClientRelay {
    // Inside a runtime, which the listener registers with.
    pub fn bind() -> io::Result<Self> {
        let socket = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP))?;
        // Windows lets a socket of the same account bind a port another holds when it asks to reuse it.
        #[cfg(windows)]
        exclusive(&socket)?;
        socket.bind(&SocketAddr::from((Ipv4Addr::LOCALHOST, 0)).into())?;
        socket.listen(BACKLOG)?;
        socket.set_nonblocking(true)?;
        let listener = TcpListener::from_std(socket.into())?;
        let address = listener.local_addr()?;
        Ok(Self {
            listener,
            address,
            admitting: Arc::new(Semaphore::new(ADMITTING)),
        })
    }

    pub fn port(&self) -> u16 {
        self.address.port()
    }

    // Never returns. Dropping it closes every connection it relays, while the port stays bound until the relay drops,
    // so the program cannot reach another listener on it meanwhile. `admits` blocks, and an error from it refuses.
    // Waits past accept errors, as LoopbackListener does.
    pub async fn serve<A, D, F>(&self, admits: A, dial: D)
    where
        A: Fn(SocketAddr, SocketAddr) -> io::Result<bool> + Clone + Send + 'static,
        D: Fn() -> F + Clone + Send + 'static,
        F: Future<Output = io::Result<Box<dyn TransportStream>>> + Send + 'static,
    {
        let mut relayed = JoinSet::new();
        loop {
            while relayed.try_join_next().is_some() {}
            let (stream, peer) = match self.listener.accept().await {
                Ok(accepted) => accepted,
                Err(error) => {
                    tracing::debug!(%error, "a relay connection was lost before it was accepted");
                    tokio::time::sleep(ACCEPT_RETRY).await;
                    continue;
                }
            };
            let Ok(permit) = Arc::clone(&self.admitting).try_acquire_owned() else {
                tracing::warn!(%peer, "refused a relay connection while {ADMITTING} others were being checked");
                continue;
            };
            relayed.spawn(relay(stream, peer, self.address, permit, admits.clone(), dial.clone()));
        }
    }
}

// The permit goes with the check, which runs on even once the relay stops.
#[cfg(windows)]
fn exclusive(socket: &Socket) -> io::Result<()> {
    use std::os::windows::io::AsRawSocket;

    use windows_sys::Win32::Networking::WinSock::{SO_EXCLUSIVEADDRUSE, SOL_SOCKET, WSAGetLastError, setsockopt};

    let on: i32 = 1;
    let raw = usize::try_from(socket.as_raw_socket()).map_err(io::Error::other)?;
    let length = i32::try_from(size_of::<i32>()).map_err(io::Error::other)?;
    // SAFETY: the socket is open, and the value is a local of the length given.
    if unsafe { setsockopt(raw, SOL_SOCKET, SO_EXCLUSIVEADDRUSE, (&raw const on).cast(), length) } != 0 {
        // SAFETY: reads this thread's last Winsock error, with no other effect.
        return Err(io::Error::from_raw_os_error(unsafe { WSAGetLastError() }));
    }
    Ok(())
}

async fn relay<A, D, F>(
    mut stream: TcpStream,
    peer: SocketAddr,
    local: SocketAddr,
    permit: OwnedSemaphorePermit,
    admits: A,
    dial: D,
) where
    A: Fn(SocketAddr, SocketAddr) -> io::Result<bool> + Send + 'static,
    D: Fn() -> F,
    F: Future<Output = io::Result<Box<dyn TransportStream>>>,
{
    let admitted = tokio::task::spawn_blocking(move || {
        let _checking = permit;
        admits(peer, local)
    })
    .await
    .unwrap_or_else(|error| Err(io::Error::other(error)));
    match admitted {
        Ok(true) => {}
        Ok(false) => {
            tracing::warn!(%peer, "refused a relay connection from a process the relay does not serve");
            return;
        }
        Err(error) => {
            tracing::warn!(%peer, %error, "refused a relay connection whose process is unknown");
            return;
        }
    }
    let mut upstream = match dial().await {
        Ok(upstream) => upstream,
        Err(error) => {
            tracing::warn!(%error, "a relayed connection could not reach the server");
            return;
        }
    };
    let _ = stream.set_nodelay(true);
    if let Err(error) = tokio::io::copy_bidirectional(&mut stream, &mut upstream).await {
        tracing::debug!(%error, "a relayed connection ended");
    }
}

#[cfg(test)]
mod tests {
    use std::pin::Pin;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Condvar, Mutex};

    use tokio::io::{AsyncReadExt, AsyncWriteExt, DuplexStream};
    use tokio::sync::mpsc;

    use super::*;

    const WAIT: Duration = Duration::from_secs(5);

    type Dialled = Pin<Box<dyn Future<Output = io::Result<Box<dyn TransportStream>>> + Send>>;

    // Each dial hands the test the server's end of a pipe and counts itself.
    fn piped() -> (
        impl Fn() -> Dialled + Clone + Send + 'static,
        mpsc::UnboundedReceiver<DuplexStream>,
        Arc<AtomicUsize>,
    ) {
        let (servers, received) = mpsc::unbounded_channel();
        let dials = Arc::new(AtomicUsize::new(0));
        let counted = Arc::clone(&dials);
        let dial = move || -> Dialled {
            let servers = servers.clone();
            counted.fetch_add(1, Ordering::SeqCst);
            Box::pin(async move {
                let (client, server) = tokio::io::duplex(64);
                servers.send(server).map_err(io::Error::other)?;
                Ok(Box::new(client) as Box<dyn TransportStream>)
            })
        };
        (dial, received, dials)
    }

    async fn closed(stream: &mut TcpStream) -> bool {
        let mut byte = [0_u8; 1];
        matches!(
            tokio::time::timeout(WAIT, stream.read(&mut byte)).await,
            Ok(Ok(0) | Err(_))
        )
    }

    #[tokio::test]
    async fn bytes_cross_between_an_admitted_connection_and_what_the_dial_opened() {
        let relay = ClientRelay::bind().unwrap();
        let (dial, mut servers, _) = piped();
        let serving = relay.serve(|_, _| Ok(true), dial);
        tokio::pin!(serving);

        let mut client = TcpStream::connect((Ipv4Addr::LOCALHOST, relay.port())).await.unwrap();
        let mut server = tokio::select! {
            () = &mut serving => unreachable!("serve never returns"),
            server = servers.recv() => server.unwrap(),
        };
        client.write_all(b"to the server").await.unwrap();
        let mut inbound = [0_u8; 13];
        server.read_exact(&mut inbound).await.unwrap();
        server.write_all(b"back").await.unwrap();
        let mut outbound = [0_u8; 4];
        client.read_exact(&mut outbound).await.unwrap();

        assert_eq!(&inbound, b"to the server");
        assert_eq!(&outbound, b"back");
    }

    #[tokio::test]
    async fn a_connection_the_check_refuses_or_cannot_answer_closes_and_is_never_dialled() {
        for answer in [false, true] {
            let relay = ClientRelay::bind().unwrap();
            let (dial, _servers, dials) = piped();
            let admits = move |_, _| match answer {
                false => Ok(false),
                true => Err(io::Error::other("the owner is unknown")),
            };
            let serving = relay.serve(admits, dial);
            tokio::pin!(serving);

            let mut client = TcpStream::connect((Ipv4Addr::LOCALHOST, relay.port())).await.unwrap();
            let shut = tokio::select! {
                () = &mut serving => unreachable!("serve never returns"),
                shut = closed(&mut client) => shut,
            };

            assert!(shut, "the relay kept a connection it refused");
            assert_eq!(dials.load(Ordering::SeqCst), 0);
        }
    }

    #[tokio::test]
    async fn a_connection_past_the_checks_under_way_closes_unchecked() {
        let relay = ClientRelay::bind().unwrap();
        let (dial, _servers, dials) = piped();
        let released = Arc::new((Mutex::new(false), Condvar::new()));
        let checks = Arc::new(AtomicUsize::new(0));
        let admits = {
            let released = Arc::clone(&released);
            let checks = Arc::clone(&checks);
            move |_, _| {
                checks.fetch_add(1, Ordering::SeqCst);
                let (released, wake) = &*released;
                drop(
                    wake.wait_while(released.lock().unwrap(), |released| !*released)
                        .unwrap(),
                );
                Ok(true)
            }
        };
        let serving = relay.serve(admits, dial);
        tokio::pin!(serving);
        let mut stalled = Vec::new();
        for _ in 0..ADMITTING {
            stalled.push(TcpStream::connect((Ipv4Addr::LOCALHOST, relay.port())).await.unwrap());
        }

        let mut past = tokio::select! {
            () = &mut serving => unreachable!("serve never returns"),
            past = async {
                while checks.load(Ordering::SeqCst) < ADMITTING {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                TcpStream::connect((Ipv4Addr::LOCALHOST, relay.port())).await.unwrap()
            } => past,
        };
        let shut = tokio::select! {
            () = &mut serving => unreachable!("serve never returns"),
            shut = closed(&mut past) => shut,
        };
        let (flag, wake) = &*released;
        *flag.lock().unwrap() = true;
        wake.notify_all();

        assert!(shut, "a connection past the bound waited for a check");
        assert_eq!(checks.load(Ordering::SeqCst), ADMITTING);
        assert_eq!(dials.load(Ordering::SeqCst), 0);
    }

    #[tokio::test]
    async fn a_serve_that_starts_again_shares_the_checks_the_one_before_left_running() {
        let relay = ClientRelay::bind().unwrap();
        let released = Arc::new((Mutex::new(false), Condvar::new()));
        let checks = Arc::new(AtomicUsize::new(0));
        let admits = {
            let released = Arc::clone(&released);
            let checks = Arc::clone(&checks);
            move |_, _| {
                checks.fetch_add(1, Ordering::SeqCst);
                let (released, wake) = &*released;
                drop(
                    wake.wait_while(released.lock().unwrap(), |released| !*released)
                        .unwrap(),
                );
                Ok(false)
            }
        };
        let (dial, _servers, _) = piped();
        let mut stalled = Vec::new();
        {
            let serving = relay.serve(admits.clone(), dial.clone());
            tokio::pin!(serving);
            for _ in 0..ADMITTING {
                stalled.push(TcpStream::connect((Ipv4Addr::LOCALHOST, relay.port())).await.unwrap());
            }
            tokio::select! {
                () = &mut serving => unreachable!("serve never returns"),
                () = async {
                    while checks.load(Ordering::SeqCst) < ADMITTING {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                } => {}
            }
        }

        let serving = relay.serve(admits, dial);
        tokio::pin!(serving);
        let mut past = TcpStream::connect((Ipv4Addr::LOCALHOST, relay.port())).await.unwrap();
        let shut = tokio::select! {
            () = &mut serving => unreachable!("serve never returns"),
            shut = closed(&mut past) => shut,
        };
        let (flag, wake) = &*released;
        *flag.lock().unwrap() = true;
        wake.notify_all();

        assert!(shut, "a serve started again ran checks past the bound");
        assert_eq!(checks.load(Ordering::SeqCst), ADMITTING);
    }

    #[cfg(windows)]
    #[test]
    fn no_other_socket_can_bind_the_port_even_asking_to_reuse_it() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let _entered = runtime.enter();
        let relay = ClientRelay::bind().unwrap();
        let rival = Socket::new(Domain::IPV4, Type::STREAM, Some(Protocol::TCP)).unwrap();
        rival.set_reuse_address(true).unwrap();

        assert!(
            rival
                .bind(&SocketAddr::from((Ipv4Addr::LOCALHOST, relay.port())).into())
                .is_err()
        );
    }

    #[tokio::test]
    async fn a_dial_that_fails_closes_the_connection() {
        let relay = ClientRelay::bind().unwrap();
        let dial = || async { Err::<Box<dyn TransportStream>, _>(io::Error::other("the tunnel is down")) };
        let serving = relay.serve(|_, _| Ok(true), dial);
        tokio::pin!(serving);

        let mut client = TcpStream::connect((Ipv4Addr::LOCALHOST, relay.port())).await.unwrap();
        let shut = tokio::select! {
            () = &mut serving => unreachable!("serve never returns"),
            shut = closed(&mut client) => shut,
        };

        assert!(shut);
    }

    #[tokio::test]
    async fn stopping_the_relay_closes_what_it_relayed_and_keeps_its_port() {
        let relay = ClientRelay::bind().unwrap();
        let (dial, mut servers, _) = piped();
        let mut serving = Box::pin(relay.serve(|_, _| Ok(true), dial));
        let mut client = TcpStream::connect((Ipv4Addr::LOCALHOST, relay.port())).await.unwrap();
        let mut server = tokio::select! {
            () = &mut serving => unreachable!("serve never returns"),
            server = servers.recv() => server.unwrap(),
        };

        drop(serving);

        assert!(
            closed(&mut client).await,
            "a relayed connection outlived the relay's serve"
        );
        let mut byte = [0_u8; 1];
        assert_eq!(
            tokio::time::timeout(WAIT, server.read(&mut byte))
                .await
                .unwrap()
                .unwrap(),
            0
        );
        assert!(
            std::net::TcpListener::bind((Ipv4Addr::LOCALHOST, relay.port())).is_err(),
            "the port was free while the relay still held it"
        );
    }
}
