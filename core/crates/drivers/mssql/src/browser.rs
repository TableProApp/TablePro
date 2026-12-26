//! SQL Server Browser, which gives the TCP port of a named instance: the
//! CLNT_UCAST_INST request of MC-SQLR. tiberius' own client takes an answer
//! from any sender, asks once and opens its own stream, past our transport.
//!
//! The answer is unauthenticated, so only a port is taken from it. The
//! server's certificate is still checked against the host the user named.

use std::io::ErrorKind;
use std::net::{Ipv4Addr, Ipv6Addr, SocketAddr};
use std::time::Duration;

use futures_util::StreamExt;
use futures_util::stream::FuturesUnordered;
use tablepro_core::{InstanceProblem, TimeoutPhase, TransportError};
use tokio::net::UdpSocket;
use tokio::time::Instant;

const PORT: u16 = 1434;
const ASK_FOR_INSTANCE: u8 = 0x04;
const ANSWER: u8 = 0x05;
const HEADER: usize = 3;
/// MC-SQLR 2.2.5: the most an answer about one instance holds.
const MAX_ANSWER: usize = 1024;
const TRIES: u32 = 3;
const WAIT: Duration = Duration::from_secs(1);
/// The most a lookup adds to opening a connection.
pub(crate) const LOOKUP_TIMEOUT: Duration = Duration::from_secs(4);
/// A name may resolve to any number of addresses.
const MAX_ADDRESSES: usize = 8;
/// Windows fails a read of a datagram longer than the buffer.
const WSAEMSGSIZE: i32 = 10040;

/// Where Browser listens, which only a test changes.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Browser {
    port: u16,
    wait: Duration,
}

impl Default for Browser {
    fn default() -> Self {
        Self { port: PORT, wait: WAIT }
    }
}

impl Browser {
    #[cfg(test)]
    pub(crate) fn at(port: u16) -> Self {
        Self {
            port,
            wait: Duration::from_millis(100),
        }
    }

    /// The port `instance` listens on. Every address of `host` is asked at
    /// once, and the first usable answer wins.
    pub(crate) async fn find_port(&self, host: &str, instance: &str) -> Result<u16, TransportError> {
        let deadline = Instant::now() + LOOKUP_TIMEOUT;
        let addresses = match tokio::time::timeout_at(deadline, tokio::net::lookup_host((host, self.port))).await {
            Ok(Ok(addresses)) => addresses.take(MAX_ADDRESSES),
            Ok(Err(error)) => {
                return Err(TransportError::NameResolution {
                    host: host.to_owned(),
                    detail: error.to_string(),
                });
            }
            Err(_) => {
                return Err(TransportError::Timeout {
                    phase: TimeoutPhase::Connect,
                });
            }
        };
        let mut asking: FuturesUnordered<_> = addresses.map(|address| self.ask(address, instance)).collect();
        let first = async {
            while let Some(answer) = asking.next().await {
                if answer.is_some() {
                    return answer;
                }
            }
            None
        };
        let problem = match tokio::time::timeout_at(deadline, first).await {
            Ok(Some(Answer::Port(port))) => return Ok(port),
            Ok(Some(Answer::NoTcp)) => InstanceProblem::TcpDisabled,
            Ok(None) | Err(_) => InstanceProblem::NoAnswer,
        };
        Err(TransportError::NamedInstance {
            host: host.to_owned(),
            instance: instance.to_owned(),
            problem,
        })
    }

    async fn ask(&self, browser: SocketAddr, instance: &str) -> Option<Answer> {
        let any: SocketAddr = match browser {
            SocketAddr::V4(_) => (Ipv4Addr::UNSPECIFIED, 0).into(),
            SocketAddr::V6(_) => (Ipv6Addr::UNSPECIFIED, 0).into(),
        };
        let socket = UdpSocket::bind(any).await.ok()?;
        // The system then drops a datagram from any other address or port.
        socket.connect(browser).await.ok()?;
        let request = [&[ASK_FOR_INSTANCE], instance.as_bytes(), &[0]].concat();
        for _ in 0..TRIES {
            socket.send(&request).await.ok()?;
            if let Ok(heard) = tokio::time::timeout(self.wait, listen(&socket, instance)).await {
                return heard;
            }
        }
        None
    }
}

/// Wait for a usable answer. None when the address says nothing listens.
async fn listen(socket: &UdpSocket, instance: &str) -> Option<Answer> {
    // One byte more than an answer may hold shows one that is too long.
    let mut datagram = [0u8; HEADER + MAX_ANSWER + 1];
    loop {
        match socket.recv(&mut datagram).await {
            Ok(length) => {
                if let Some(answer) = datagram.get(..length).and_then(|answer| parse(answer, instance)) {
                    return Some(answer);
                }
            }
            Err(error) if error.kind() == ErrorKind::Interrupted || error.raw_os_error() == Some(WSAEMSGSIZE) => {}
            Err(_) => return None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Answer {
    Port(u16),
    /// The instance is described with no TCP endpoint.
    NoTcp,
}

/// SVR_RESP, MC-SQLR 2.2.5, about `instance` alone. None for anything else.
fn parse(datagram: &[u8], instance: &str) -> Option<Answer> {
    let (&[ANSWER, low, high], data) = datagram.split_first_chunk::<HEADER>()? else {
        return None;
    };
    if data.len() > MAX_ANSWER || data.len() != usize::from(u16::from_le_bytes([low, high])) {
        return None;
    }
    let mut fields = data.strip_suffix(b";;")?.split(|byte| *byte == b';');
    let mut field = |name: &str| (fields.next()? == name.as_bytes()).then(|| fields.next())?;
    field("ServerName")?;
    if !field("InstanceName")?.eq_ignore_ascii_case(instance.as_bytes()) {
        return None;
    }
    field("IsClustered")?;
    field("Version")?;
    let mut tcp = None;
    while let Some(protocol) = fields.next() {
        let value = fields.next()?;
        match protocol {
            b"tcp" if tcp.is_none() => tcp = Some(port(value)?),
            b"np" | b"via" | b"rpc" | b"spx" | b"adsp" => {}
            _ => return None,
        }
    }
    Some(tcp.map_or(Answer::NoTcp, Answer::Port))
}

fn port(text: &[u8]) -> Option<u16> {
    // `parse` alone would take a leading plus sign.
    if !text.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(text).ok()?.parse().ok().filter(|port| *port != 0)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    const SALES: &str = "ServerName;SQL01;InstanceName;SALES;IsClustered;No;Version;16.0.1000.6;tcp;51433;;";

    pub(crate) fn answer(data: &str) -> Vec<u8> {
        let length = u16::try_from(data.len()).unwrap().to_le_bytes();
        [&[ANSWER], length.as_slice(), data.as_bytes()].concat()
    }

    fn read(data: &str) -> Option<Answer> {
        parse(&answer(data), "SALES")
    }

    /// A Browser on `address` that answers the nth request with the nth
    /// list of datagrams, and says what it was asked.
    pub(crate) async fn responder(
        address: &str,
        answers: Vec<Vec<Vec<u8>>>,
    ) -> (u16, tokio::task::JoinHandle<Vec<Vec<u8>>>) {
        let socket = UdpSocket::bind((address, 0)).await.unwrap();
        let port = socket.local_addr().unwrap().port();
        let serving = tokio::spawn(async move {
            let mut asked = Vec::new();
            for datagrams in answers {
                let mut request = [0u8; 64];
                let (length, client) = socket.recv_from(&mut request).await.unwrap();
                asked.push(request[..length].to_vec());
                for datagram in datagrams {
                    socket.send_to(&datagram, client).await.unwrap();
                }
            }
            asked
        });
        (port, serving)
    }

    fn unanswered(problem: InstanceProblem) -> Result<u16, TransportError> {
        Err(TransportError::NamedInstance {
            host: "127.0.0.1".to_owned(),
            instance: "SALES".to_owned(),
            problem,
        })
    }

    #[test]
    fn reads_the_port_among_the_protocols_in_any_order() {
        assert_eq!(read(SALES), Some(Answer::Port(51433)));
        assert_eq!(
            read(
                "ServerName;SQL01;InstanceName;sales;IsClustered;Yes;Version;9.00.1399.06;np;\\\\SQL01\\pipe\\MSSQL$SALES\\sql\\query;tcp;1433;;"
            ),
            Some(Answer::Port(1433))
        );
        assert_eq!(
            read("ServerName;SQL01;InstanceName;SALES;IsClustered;No;Version;16.0.1000.6;;"),
            Some(Answer::NoTcp)
        );
    }

    #[test]
    fn refuses_an_answer_that_is_not_about_the_instance_or_breaks_the_grammar() {
        let head = "ServerName;SQL01;InstanceName;SALES;IsClustered;No;Version;16.0.1000.6";
        for data in [
            SALES.replace("SALES", "OTHER"),
            SALES.replace("InstanceName", "Instance"),
            SALES.trim_end_matches(";;").to_owned(),
            format!("{head};tcp;0;;"),
            format!("{head};tcp;65536;;"),
            format!("{head};tcp;+1433;;"),
            format!("{head};tcp;;;"),
            format!("{head};tcp;evil.example,1433;;"),
            format!("{head};tcp;1433;tcp;1434;;"),
            format!("{head};udp;1433;;"),
            format!("{SALES}{SALES}"),
            format!("{head};np;{};tcp;1433;;", "A".repeat(MAX_ANSWER)),
            String::new(),
        ] {
            assert_eq!(read(&data), None, "{data}");
        }
    }

    #[test]
    fn refuses_a_datagram_whose_header_does_not_match_its_data() {
        let good = answer(SALES);
        let mut wrong_kind = good.clone();
        wrong_kind[0] = ASK_FOR_INSTANCE;
        let mut wrong_size = good.clone();
        wrong_size[1] += 1;
        let trailing = [good.as_slice(), b"x"].concat();

        for datagram in [&wrong_kind, &wrong_size, &trailing, &good[..good.len() - 1], &good[..2]] {
            assert_eq!(parse(datagram, "SALES"), None);
        }
    }

    #[tokio::test]
    async fn asks_for_the_instance_and_takes_the_port() {
        let (port, serving) = responder("127.0.0.1", vec![vec![answer(SALES)]]).await;

        assert_eq!(Browser::at(port).find_port("127.0.0.1", "SALES").await, Ok(51433));
        assert_eq!(serving.await.unwrap(), [b"\x04SALES\0".to_vec()]);
    }

    #[tokio::test]
    async fn asks_over_ipv6() {
        let (port, _serving) = responder("::1", vec![vec![answer(SALES)]]).await;

        assert_eq!(Browser::at(port).find_port("::1", "SALES").await, Ok(51433));
    }

    #[tokio::test]
    async fn a_lost_or_malformed_answer_is_asked_for_again() {
        let junk = vec![
            b"\x05".to_vec(),
            answer(&SALES.replace("SALES", "OTHER")),
            vec![5; 4000],
        ];
        let (port, serving) = responder("127.0.0.1", vec![vec![], junk, vec![answer(SALES)]]).await;

        assert_eq!(Browser::at(port).find_port("127.0.0.1", "SALES").await, Ok(51433));
        assert_eq!(serving.await.unwrap().len(), 3);
    }

    #[tokio::test]
    async fn an_answer_from_another_address_is_dropped() {
        let browser = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let port = browser.local_addr().unwrap().port();
        let _spoofing = tokio::spawn(async move {
            let stranger = UdpSocket::bind("127.0.0.1:0").await.unwrap();
            let mut request = [0u8; 64];
            loop {
                let (_, client) = browser.recv_from(&mut request).await.unwrap();
                stranger.send_to(&answer(SALES), client).await.unwrap();
            }
        });

        assert_eq!(
            Browser::at(port).find_port("127.0.0.1", "SALES").await,
            unanswered(InstanceProblem::NoAnswer)
        );
    }

    #[tokio::test]
    async fn silence_ends_after_the_last_try() {
        let silent = UdpSocket::bind("127.0.0.1:0").await.unwrap();
        let port = silent.local_addr().unwrap().port();

        assert_eq!(
            Browser::at(port).find_port("127.0.0.1", "SALES").await,
            unanswered(InstanceProblem::NoAnswer)
        );
        let mut request = [0u8; 64];
        for _ in 0..TRIES {
            assert_eq!(silent.try_recv(&mut request).unwrap(), 7);
        }
        assert!(silent.try_recv(&mut request).is_err());
    }

    #[tokio::test]
    async fn an_instance_without_tcp_says_so() {
        let without = answer("ServerName;SQL01;InstanceName;SALES;IsClustered;No;Version;16.0.1000.6;;");
        let (port, _serving) = responder("127.0.0.1", vec![vec![without]]).await;

        assert_eq!(
            Browser::at(port).find_port("127.0.0.1", "SALES").await,
            unanswered(InstanceProblem::TcpDisabled)
        );
    }

    #[test]
    fn the_tries_fit_the_lookup_timeout() {
        assert!(WAIT * TRIES < LOOKUP_TIMEOUT);
    }
}
