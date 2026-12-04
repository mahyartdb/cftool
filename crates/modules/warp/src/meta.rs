//! Exit metadata fetched through a tier-2 tunnel.

use std::io::{Read, Write};
use std::sync::Arc;

use rustls::pki_types::ServerName;
use rustls::{ClientConfig, ClientConnection, RootCertStore, StreamOwned};
use tokio::sync::Mutex;

use crate::tunnel::{META_HOST, TunnelTcp, TunnelTransport};

/// A plain browser User-Agent: without one the meta endpoint answers 403.
const USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/130.0.0.0 Safari/537.36";

/// What `https://speed.cloudflare.com/meta` says about the tunnel's exit.
#[derive(Clone, Debug, Default)]
pub struct MetaInfo {
    pub colo: String,
    pub country: String,
    pub node_location: String,
}

/// A blocking view of the async tunnel stream. Only ever touched from a
/// `spawn_blocking` thread, where parking the runtime on the async side is the
/// whole point.
struct BlockingTunnel {
    stream: Arc<Mutex<TunnelTcp>>,
    handle: tokio::runtime::Handle,
}

impl Read for BlockingTunnel {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        // `Ok(0)` means EOF to every `Read` caller, and a bare ACK carries no
        // payload: keep consuming segments until one has data or the peer FINs,
        // or rustls aborts the handshake the moment it sees an empty segment.
        self.handle.block_on(async {
            let mut stream = self.stream.lock().await;
            loop {
                match stream.recv().await.map_err(std::io::Error::other) {
                    Ok(segment) if segment.flags & crate::tunnel::TCP_FIN != 0 => return Ok(0),
                    Ok(segment) if segment.payload.is_empty() => continue,
                    Ok(segment) => {
                        let len = segment.payload.len().min(buf.len());
                        buf[..len].copy_from_slice(&segment.payload[..len]);
                        return Ok(len);
                    }
                    Err(e) => return Err(e),
                }
            }
        })
    }
}

impl Write for BlockingTunnel {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.handle.block_on(async {
            let mut stream = self.stream.lock().await;
            stream.write_all(buf).await.map_err(std::io::Error::other)?;
            Ok(buf.len())
        })
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Fetches `/meta` over TLS through the tunnel. `speed.cloudflare.com` is
/// resolved on the host (the tunnel only carries packets, not DNS) and then
/// reached through the tunnel's own exit.
pub async fn fetch_meta(transport: &TunnelTransport) -> Result<MetaInfo, String> {
    let dst = tokio::net::lookup_host((META_HOST, 443))
        .await
        .map_err(|e| format!("cannot resolve {META_HOST}: {e}"))?
        .find(|addr| addr.is_ipv4())
        .ok_or_else(|| format!("{META_HOST} has no IPv4 address"))?;
    let stream = transport
        .tcp_connect(dst)
        .await
        .map_err(|e| format!("cannot reach {META_HOST} through the tunnel: {e}"))?;
    let stream = Arc::new(Mutex::new(stream));
    let handle = tokio::runtime::Handle::current();

    tokio::task::spawn_blocking(move || {
        // Exactly one provider is compiled in (ring), but rustls 0.23 still
        // wants it named rather than guessed from enabled features.
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let roots = RootCertStore::from_iter(webpki_roots::TLS_SERVER_ROOTS.iter().cloned());
        let config = ClientConfig::builder_with_provider(provider)
            .with_safe_default_protocol_versions()
            .map_err(|e| format!("TLS setup failed: {e}"))?
            .with_root_certificates(roots)
            .with_no_client_auth();
        let mut config = config;
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        let server_name =
            ServerName::try_from(META_HOST).map_err(|e| format!("bad server name: {e}"))?;
        let conn = ClientConnection::new(Arc::new(config), server_name)
            .map_err(|e| format!("TLS setup failed: {e}"))?;

        let socket = BlockingTunnel { stream, handle };
        let mut tls = StreamOwned::new(conn, socket);
        // `/meta` answers 403 to every client now (verified from the host, not
        // only through the tunnel); `/cdn-cgi/trace` is the supported endpoint
        // and carries the same facts: colo, loc, and the exit ip.
        tls.write_all(
            format!(
                "GET /cdn-cgi/trace HTTP/1.1\r\nHost: {META_HOST}\r\nUser-Agent: {USER_AGENT}\r\nAccept: */*\r\nConnection: close\r\n\r\n"
            )
            .as_bytes(),
        )
        .map_err(|e| format!("cannot send the meta request: {e}"))?;
        // `Connection: close` ends with the server closing the socket, and HTTP
        // servers do not send TLS `close_notify`: that end is the response's
        // end, not a failure. Anything else really is a read error.
        let mut response = Vec::new();
        match tls.read_to_end(&mut response) {
            Ok(_) => {}
            Err(e) if is_close_without_notify(&e) => {}
            Err(e) => return Err(format!("cannot read the meta response: {e}")),
        }
        parse_trace(&response)
    })
    .await
    .map_err(|e| format!("meta task failed: {e}"))?
}

/// True for the error rustls reports when the peer closes without a TLS
/// `close_notify`: the normal end of an HTTP response over `Connection: close`.
fn is_close_without_notify(error: &std::io::Error) -> bool {
    error.kind() == std::io::ErrorKind::UnexpectedEof
}

/// Splits an HTTP/1.1 response and reads the `key=value` lines of a
/// `/cdn-cgi/trace` body. `colo` is the IATA code of the edge node the tunnel
/// landed on; `loc` is the country the exit is seen as.
fn parse_trace(response: &[u8]) -> Result<MetaInfo, String> {
    let text = String::from_utf8_lossy(response);
    let (head, body) = text
        .split_once("\r\n\r\n")
        .ok_or("trace response has no header terminator")?;
    let status = head
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .ok_or("trace response has no status line")?;
    if status != "200" {
        return Err(format!("trace endpoint answered {status}"));
    }
    let field = |key: &str| {
        body.lines()
            .find_map(|line| {
                line.strip_prefix(key)
                    .and_then(|rest| rest.strip_prefix('='))
            })
            .unwrap_or_default()
            .to_string()
    };
    Ok(MetaInfo {
        colo: field("colo"),
        country: field("loc"),
        node_location: String::new(),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_colo_and_country_from_trace() {
        let body = concat!(
            "HTTP/1.1 200 OK\r\nContent-Type: text/plain\r\n\r\n",
            "fl=123f\r\nh=www.cloudflare.com\r\nip=172.64.0.1\r\n",
            "ts=1.0\r\nvisit_scheme=https\r\nuag=Mozilla\r\ncolo=FRA\r\n",
            "sliver=none\r\nhttp=http/1.1\r\nloc=DE\r\ntls=TLSv1.3\r\n",
        );
        let info = parse_trace(body.as_bytes()).expect("parses");
        assert_eq!(info.colo, "FRA");
        assert_eq!(info.country, "DE");
    }

    #[test]
    fn missing_fields_are_empty_not_wrong() {
        // `loc` absent: nothing is guessed from `colo`.
        let body = concat!("HTTP/1.1 200 OK\r\n\r\n", "ip=1.2.3.4\r\ncolo=DME\r\n");
        let info = parse_trace(body.as_bytes()).expect("parses");
        assert_eq!(info.colo, "DME");
        assert_eq!(info.country, "");
    }

    #[test]
    fn a_prefix_that_is_not_the_key_is_ignored() {
        // `loc` must not match `location=` or `colo` must not match `colox=`.
        let body = concat!(
            "HTTP/1.1 200 OK\r\n\r\n",
            "location=nowhere\r\ncolox=XXX\r\ncolo=ARN\r\nloc=SE\r\n",
        );
        let info = parse_trace(body.as_bytes()).expect("parses");
        assert_eq!(info.colo, "ARN");
        assert_eq!(info.country, "SE");
    }

    #[test]
    fn non_200_is_an_error() {
        let body = b"HTTP/1.1 301 Moved Permanently\r\n\r\n";
        assert!(parse_trace(body).is_err());
    }
}
