//! Asks a kumo-proxy whether it can send from an address (spec 021 D1).
//!
//! kumo-proxy answers SOCKS5 `BIND` by binding the address on its own host, as it does
//! before each connection for KumoMTA. Nobody else is contacted.

use std::net::{IpAddr, SocketAddr};
use std::time::Duration;

use iris_core::proxy_route::RouteState;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpSocket, TcpStream};
use tokio::time::timeout;

const TIMEOUT: Duration = Duration::from_secs(5);

const VERSION: u8 = 5;
const NO_LOGIN: u8 = 0;
const NO_METHOD: u8 = 0xff;
const BIND: u8 = 2;
const UDP_ASSOCIATE: u8 = 3;
const NOT_SUPPORTED: u8 = 7;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Answer {
    pub state: RouteState,
    pub detail: String,
}

fn answer(state: RouteState, detail: impl Into<String>) -> Answer {
    Answer {
        state,
        detail: detail.into(),
    }
}

fn silent() -> Answer {
    let text = "it accepts connections, but does not answer as a proxy";
    answer(RouteState::NotAProxy, text)
}

/// Connects and agrees on no login.
async fn greet(endpoint: &str) -> Result<TcpStream, Answer> {
    let unreachable = |why: String| {
        answer(
            RouteState::Unreachable,
            format!("no connection to the proxy {endpoint}: {why}"),
        )
    };
    let mut stream = match timeout(TIMEOUT, TcpStream::connect(endpoint)).await {
        Ok(Ok(stream)) => stream,
        Ok(Err(e)) => return Err(unreachable(e.to_string())),
        Err(_) => return Err(unreachable("no answer".into())),
    };
    let mut reply = [0; 2];
    let talk = async {
        stream.write_all(&[VERSION, 1, NO_LOGIN]).await?;
        stream.read_exact(&mut reply).await
    };
    if !matches!(timeout(TIMEOUT, talk).await, Ok(Ok(_))) {
        return Err(silent());
    }
    match reply {
        [VERSION, NO_LOGIN] => Ok(stream),
        [VERSION, NO_METHOD] => {
            let text = format!("the proxy {endpoint} wants a login");
            Err(answer(RouteState::LoginRequired, text))
        }
        _ => Err(silent()),
    }
}

fn request(command: u8, ip: IpAddr) -> Vec<u8> {
    let (kind, address) = match ip {
        IpAddr::V4(ip) => (1, ip.octets().to_vec()),
        IpAddr::V6(ip) => (4, ip.octets().to_vec()),
    };
    // Any port.
    [&[VERSION, command, 0, kind], &address[..], &[0, 0]].concat()
}

/// The status of a reply.
async fn reply(stream: &mut TcpStream) -> std::io::Result<u8> {
    let mut head = [0; 4];
    stream.read_exact(&mut head).await?;
    let address = match head[3] {
        1 => 4,
        4 => 16,
        3 => usize::from(stream.read_u8().await?),
        _ => return Err(std::io::ErrorKind::InvalidData.into()),
    };
    let mut rest = vec![0; address + 2];
    stream.read_exact(&mut rest).await?;
    if head[0] == VERSION {
        Ok(head[1])
    } else {
        Err(std::io::ErrorKind::InvalidData.into())
    }
}

async fn bind(stream: &mut TcpStream, ip: IpAddr) -> std::io::Result<u8> {
    stream.write_all(&request(BIND, ip)).await?;
    let status = reply(stream).await?;
    if status == 0 {
        leave(stream, ip).await?;
    }
    Ok(status)
}

/// kumo-proxy logs an error if a client just leaves. It declines this and is done.
async fn leave(stream: &mut TcpStream, ip: IpAddr) -> std::io::Result<()> {
    stream.write_all(&request(UDP_ASSOCIATE, ip)).await?;
    reply(stream).await.map(|_| ())
}

/// Whether something answers there as a proxy without a login.
pub async fn answers(endpoint: &str) -> Answer {
    match greet(endpoint).await {
        Ok(mut stream) => {
            // What it says to that does not matter.
            let any = IpAddr::from([0, 0, 0, 0]);
            let _ = timeout(TIMEOUT, leave(&mut stream, any)).await;
            answer(RouteState::Works, "the proxy answers")
        }
        Err(problem) => problem,
    }
}

/// Whether the proxy can send from this address.
pub async fn check(endpoint: &str, ip: IpAddr) -> Answer {
    let mut stream = match greet(endpoint).await {
        Ok(stream) => stream,
        Err(problem) => return problem,
    };
    match timeout(TIMEOUT, bind(&mut stream, ip)).await {
        Ok(Ok(0)) => answer(RouteState::Works, "the proxy can send from it"),
        Ok(Ok(NOT_SUPPORTED)) => answer(
            RouteState::Unknown,
            format!("the proxy {endpoint} is not a kumo-proxy and cannot be asked"),
        ),
        Ok(Ok(_)) => answer(
            RouteState::AddressMissing,
            format!("the host of the proxy {endpoint} does not have the address"),
        ),
        _ => silent(),
    }
}

/// Whether this host has the address.
#[must_use]
pub fn is_local(ip: IpAddr) -> Answer {
    let socket = if ip.is_ipv4() {
        TcpSocket::new_v4()
    } else {
        TcpSocket::new_v6()
    };
    match socket.and_then(|s| s.bind(SocketAddr::new(ip, 0))) {
        Ok(()) => answer(RouteState::Works, "the node has the address"),
        Err(e) if e.kind() == std::io::ErrorKind::AddrNotAvailable => answer(
            RouteState::AddressMissing,
            "the node does not have the address",
        ),
        Err(e) => answer(RouteState::Unknown, format!("it could not be tried: {e}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tokio::net::TcpListener;

    const IP: &str = "192.0.2.1";

    /// Answers each message of a client with the next of these.
    async fn server(answers: &'static [&'static [u8]]) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = listener.local_addr().unwrap().to_string();
        tokio::spawn(async move {
            while let Ok((mut client, _)) = listener.accept().await {
                for a in answers {
                    let mut asked = [0; 64];
                    if client.read(&mut asked).await.unwrap_or(0) == 0 {
                        break;
                    }
                    client.write_all(a).await.unwrap();
                }
            }
        });
        address
    }

    async fn state(answers: &'static [&'static [u8]]) -> RouteState {
        check(&server(answers).await, IP.parse().unwrap())
            .await
            .state
    }

    #[tokio::test]
    async fn each_answer_has_its_meaning() {
        const HELLO: &[u8] = &[5, 0];
        const GOOD: &[u8] = &[5, 0, 0, 1, 192, 0, 2, 1, 0x12, 0x34];
        const FAILED: &[u8] = &[5, 1, 0, 1, 0, 0, 0, 0, 0, 0];
        const NO_BIND: &[u8] = &[5, 7, 0, 3, 1, b'x', 0, 0];
        assert_eq!(state(&[HELLO, GOOD, NO_BIND]).await, RouteState::Works);
        assert_eq!(state(&[HELLO, FAILED]).await, RouteState::AddressMissing);
        assert_eq!(state(&[HELLO, NO_BIND]).await, RouteState::Unknown);
        assert_eq!(state(&[&[5, 0xff]]).await, RouteState::LoginRequired);
        assert_eq!(state(&[b"HTTP/1.1 400"]).await, RouteState::NotAProxy);
        assert_eq!(
            state(&[HELLO, b"\x05\x00\x00\x09"]).await,
            RouteState::NotAProxy
        );
        assert_eq!(
            answers(&server(&[HELLO]).await).await.state,
            RouteState::Works
        );
    }

    #[tokio::test]
    async fn nothing_listens() {
        let free = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let address = free.local_addr().unwrap().to_string();
        drop(free);
        let found = check(&address, IP.parse().unwrap()).await;
        assert_eq!(found.state, RouteState::Unreachable);
        assert!(found.detail.contains(&address), "{}", found.detail);
    }

    #[tokio::test]
    async fn own_addresses() {
        assert_eq!(
            is_local("127.0.0.1".parse().unwrap()).state,
            RouteState::Works
        );
        let missing = is_local(IP.parse().unwrap()).state;
        assert_eq!(missing, RouteState::AddressMissing);
    }

    #[test]
    fn requests_have_the_form_of_rfc_1928() {
        assert_eq!(
            request(2, IP.parse().unwrap()),
            [5, 2, 0, 1, 192, 0, 2, 1, 0, 0]
        );
        let v6 = request(2, "::1".parse().unwrap());
        assert_eq!((v6.len(), v6[3], v6[19]), (22, 4, 1));
    }
}
