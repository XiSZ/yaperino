//! Opens the chat websockets. `tungstenite::connect` waits without limit, so a server that
//! takes the connection but never answers would hang a chat for good.

use std::io::ErrorKind;
use std::net::{TcpStream, ToSocketAddrs};
use std::time::Duration;
use tungstenite::client::IntoClientRequest;
use tungstenite::stream::MaybeTlsStream;
use tungstenite::{Error, HandshakeError, WebSocket};

pub type Ws = WebSocket<MaybeTlsStream<TcpStream>>;

/// For each address of the server.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
/// For each answer during the TLS and websocket handshakes, and for every later write.
const HANDSHAKE_TIMEOUT: Duration = Duration::from_secs(10);

/// Connects; afterwards a read without data gives up after `read_timeout`.
pub fn connect(request: impl IntoClientRequest, read_timeout: Duration) -> Result<Ws, String> {
    connect_within(request, read_timeout, HANDSHAKE_TIMEOUT)
}

fn connect_within(
    request: impl IntoClientRequest,
    read_timeout: Duration,
    handshake_timeout: Duration,
) -> Result<Ws, String> {
    let request = request.into_client_request().map_err(|e| e.to_string())?;
    let uri = request.uri();
    let host = uri
        .host()
        .ok_or("no server in the address")?
        .trim_matches(['[', ']'])
        .to_string();
    let default_port = if uri.scheme_str() == Some("ws") {
        80
    } else {
        443
    };
    let port = uri.port_u16().unwrap_or(default_port);
    let failed = |e: std::io::Error| format!("couldn't connect to {host}: {e}");

    let mut tcp = Err(std::io::Error::from(ErrorKind::NotFound));
    for addr in (host.as_str(), port).to_socket_addrs().map_err(failed)? {
        tcp = TcpStream::connect_timeout(&addr, CONNECT_TIMEOUT);
        if tcp.is_ok() {
            break;
        }
    }
    let tcp = tcp.map_err(failed)?;
    tcp.set_nodelay(true).map_err(failed)?;
    tcp.set_read_timeout(Some(handshake_timeout))
        .map_err(failed)?;
    tcp.set_write_timeout(Some(handshake_timeout))
        .map_err(failed)?;

    let (ws, _) = tungstenite::client_tls(request, tcp).map_err(|e| match e {
        // a read timeout is WouldBlock on Linux / macOS and TimedOut on Windows
        HandshakeError::Interrupted(_) => format!("{host} doesn't answer"),
        HandshakeError::Failure(Error::Io(e)) if e.kind() == ErrorKind::TimedOut => {
            format!("{host} doesn't answer")
        }
        HandshakeError::Failure(e) => e.to_string(),
    })?;
    // on the stream itself: on Windows a cloned socket has timeouts of its own
    let tcp = match ws.get_ref() {
        MaybeTlsStream::Plain(s) => s,
        MaybeTlsStream::Rustls(s) => s.get_ref(),
        _ => return Err("unknown kind of connection".into()),
    };
    tcp.set_read_timeout(Some(read_timeout)).map_err(failed)?;
    Ok(ws)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;
    use std::time::Instant;

    #[test]
    fn a_silent_server_does_not_hang_the_connect() {
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        for scheme in ["ws", "wss"] {
            let start = Instant::now();
            let short = Duration::from_millis(100);
            let r = connect_within(format!("{scheme}://127.0.0.1:{port}/"), short, short);
            assert_eq!(r.err().as_deref(), Some("127.0.0.1 doesn't answer"));
            assert!(start.elapsed() < Duration::from_secs(5));
        }
    }

    #[test]
    // the closure's types are tungstenite's
    #[allow(clippy::result_large_err)]
    fn headers_arrive_and_reads_give_up() {
        // "localhost" is often ::1 first: the server only listens on 127.0.0.1
        let server = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = server.local_addr().unwrap().port();
        let serve = std::thread::spawn(move || {
            use tungstenite::handshake::server::{Request, Response};
            let mut cookie = None;
            let ws = tungstenite::accept_hdr(
                server.accept().unwrap().0,
                |req: &Request, res: Response| {
                    cookie = req.headers().get("Cookie").cloned();
                    Ok(res)
                },
            )
            .unwrap();
            (ws, cookie)
        });
        let mut req = format!("ws://localhost:{port}/")
            .into_client_request()
            .unwrap();
        req.headers_mut()
            .insert("Cookie", "ttwid=x".parse().unwrap());
        let mut ws = connect(req, Duration::from_millis(50)).unwrap();
        let (_open, cookie) = serve.join().unwrap();
        assert_eq!(cookie.unwrap(), "ttwid=x");
        let start = Instant::now();
        assert!(matches!(ws.read(), Err(Error::Io(_))));
        assert!(start.elapsed() < Duration::from_secs(5));
    }
}
