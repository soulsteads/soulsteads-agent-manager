//! Fixed, read-only probe of the native Agent Messaging web connector.
use http_body_util::{BodyExt, Empty, Limited};
use hyper::{Request, StatusCode, body::Bytes, client::conn::http1, header};
use hyper_util::rt::TokioIo;
use serde::Deserialize;
use tokio::net::TcpStream;

#[derive(Deserialize)]
struct Health {
    status: String,
    connector: String,
    #[serde(rename = "clients")]
    _clients: u64,
}

pub(super) async fn responds(stream: TcpStream, port: u16) -> bool {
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
        serde_json::from_slice::<Health>(&body.to_bytes()).is_ok_and(|health| {
            // A headless connector with no browser attached is still healthy.
            health.status == "ok" && health.connector == "web"
        })
    };
    tokio::pin!(exchange);
    tokio::select! {
        biased;
        result = &mut exchange => result,
        _ = connection => exchange.await,
    }
}
