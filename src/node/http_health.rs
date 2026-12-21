//! Fixed, read-only loopback probes for explicitly enrolled services.
use http_body_util::{BodyExt, Empty, Limited};
use hyper::{Request, StatusCode, body::Bytes, client::conn::http1, header};
use hyper_util::rt::TokioIo;
use serde::Deserialize;
use tokio::net::TcpStream;

#[derive(Deserialize)]
struct MessagingHealth {
    status: String,
    connector: String,
    #[serde(rename = "clients")]
    _clients: u64,
}

#[derive(Clone, Copy)]
pub(super) enum Probe {
    Messaging,
    Hindsight,
}

#[derive(Deserialize)]
struct HindsightHealth {
    status: String,
    database: String,
}

impl Probe {
    fn matches(self, body: &[u8]) -> bool {
        match self {
            Self::Messaging => {
                serde_json::from_slice::<MessagingHealth>(body).is_ok_and(|health| {
                    // No attached clients does not make the connector unhealthy.
                    health.status == "ok" && health.connector == "web"
                })
            }
            Self::Hindsight => serde_json::from_slice::<HindsightHealth>(body)
                .is_ok_and(|health| health.status == "healthy" && health.database == "connected"),
        }
    }
}

pub(super) async fn responds(stream: TcpStream, port: u16, probe: Probe) -> bool {
    let Ok((mut sender, connection)) = http1::Builder::new()
        .max_buf_size(8 * 1024)
        .handshake(TokioIo::new(stream))
        .await
    else {
        return false;
    };
    let exchange = async {
        let Ok(request) = Request::get("/health")
            .header(header::HOST, format!("127.0.0.1:{port}"))
            .header(header::CONNECTION, "close")
            .body(Empty::<Bytes>::new())
        else {
            return false;
        };
        let Ok(reply) = sender.send_request(request).await else {
            return false;
        };
        if reply.status() != StatusCode::OK
            || !reply
                .headers()
                .get(header::CONTENT_TYPE)
                .is_some_and(|value| {
                    value.to_str().is_ok_and(|value| {
                        value.split(';').next().is_some_and(|mime| {
                            mime.trim().eq_ignore_ascii_case("application/json")
                        })
                    })
                })
        {
            return false;
        }
        let Ok(body) = Limited::new(reply.into_body(), 4096).collect().await else {
            return false;
        };
        probe.matches(&body.to_bytes())
    };
    tokio::pin!(exchange);
    tokio::select! {
        biased;
        result = &mut exchange => result,
        _ = connection => exchange.await,
    }
}
