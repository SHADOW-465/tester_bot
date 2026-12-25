//! The proxy: every browser connection goes through it, and only to addresses the guard checked.

use std::convert::Infallible;
use std::io;
use std::net::{Ipv4Addr, SocketAddr};
use std::time::Duration;

use bytes::Bytes;
use http_body_util::combinators::UnsyncBoxBody;
use http_body_util::{BodyExt, Empty, Full};
use hyper::body::Incoming;
use hyper::header::{CONNECTION, HOST, HeaderMap, HeaderName, HeaderValue};
use hyper::http::uri::PathAndQuery;
use hyper::server::conn::http1;
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode, Uri};
use hyper_util::rt::TokioIo;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::watch;
use tokio::task::{JoinHandle, JoinSet};

use crate::guard::{Guard, Layer};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(10);

/// Headers for one connection only. They are never passed on.
const HOP_BY_HOP: [&str; 9] = [
    "connection",
    "keep-alive",
    "proxy-connection",
    "proxy-authenticate",
    "proxy-authorization",
    "te",
    "trailer",
    "transfer-encoding",
    "upgrade",
];

type Body = UnsyncBoxBody<Bytes, hyper::Error>;

/// A running proxy. Point the browser at [`Proxy::addr`]. Dropping it stops it too.
pub struct Proxy {
    addr: SocketAddr,
    stop: watch::Sender<bool>,
    task: JoinHandle<()>,
}

impl Proxy {
    /// Starts a proxy for `guard` on `127.0.0.1`, on a port the OS picks.
    /// Never `0.0.0.0`: that would open it to the network and trigger the Windows firewall prompt.
    ///
    /// # Errors
    /// If the port can't be opened.
    pub async fn start(guard: Guard) -> io::Result<Self> {
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).await?;
        let addr = listener.local_addr()?;
        let (stop, stopped) = watch::channel(false);
        let task = tokio::spawn(accept(listener, guard, stopped));
        Ok(Self { addr, stop, task })
    }

    /// Where the proxy listens.
    #[must_use]
    pub const fn addr(&self) -> SocketAddr {
        self.addr
    }

    /// Stops listening and closes every open connection and tunnel.
    pub async fn close(self) {
        // Fails only if everything has stopped already.
        let _ = self.stop.send(true);
        let _ = self.task.await;
    }
}

async fn accept(listener: TcpListener, guard: Guard, mut stopped: watch::Receiver<bool>) {
    let for_connections = stopped.clone();
    let mut connections = JoinSet::new();
    loop {
        tokio::select! {
            _ = stopped.changed() => break,
            accepted = listener.accept() => {
                if let Ok((stream, _)) = accepted {
                    connections.spawn(serve(stream, guard.clone(), for_connections.clone()));
                }
            }
            Some(_) = connections.join_next(), if !connections.is_empty() => {}
        }
    }
    connections.shutdown().await;
}

async fn serve(stream: TcpStream, guard: Guard, mut stopped: watch::Receiver<bool>) {
    let for_tunnels = stopped.clone();
    let service = service_fn(move |request| handle(guard.clone(), for_tunnels.clone(), request));
    let connection = http1::Builder::new()
        .serve_connection(TokioIo::new(stream), service)
        .with_upgrades();
    tokio::select! {
        _ = connection => {}
        _ = stopped.changed() => {}
    }
}

async fn handle(
    guard: Guard,
    stopped: watch::Receiver<bool>,
    request: Request<Incoming>,
) -> Result<Response<Body>, Infallible> {
    Ok(if request.method() == Method::CONNECT {
        tunnel(&guard, stopped, request).await
    } else {
        forward(&guard, request).await
    })
}

async fn tunnel(
    guard: &Guard,
    mut stopped: watch::Receiver<bool>,
    request: Request<Incoming>,
) -> Response<Body> {
    let Some(authority) = request.uri().authority().cloned() else {
        return answer(StatusCode::BAD_REQUEST, "CONNECT needs host:port");
    };
    let url = format!("https://{authority}/");
    let addrs = match guard.admit(Layer::Proxy, "CONNECT", &url).await {
        Ok(addrs) => addrs,
        Err(reason) => return answer(StatusCode::FORBIDDEN, &reason),
    };
    let Ok(mut upstream) = connect(&addrs).await else {
        return answer(StatusCode::BAD_GATEWAY, "could not connect to the site");
    };
    tokio::spawn(async move {
        let Ok(upgraded) = hyper::upgrade::on(request).await else {
            return;
        };
        let mut client = TokioIo::new(upgraded);
        tokio::select! {
            _ = tokio::io::copy_bidirectional(&mut client, &mut upstream) => {}
            _ = stopped.changed() => {}
        }
    });
    Response::new(
        Empty::<Bytes>::new()
            .map_err(|never| match never {})
            .boxed_unsync(),
    )
}

async fn forward(guard: &Guard, mut request: Request<Incoming>) -> Response<Body> {
    let uri = request.uri().clone();
    let (Some("http"), Some(authority)) = (uri.scheme_str(), uri.authority()) else {
        return answer(
            StatusCode::BAD_REQUEST,
            "the proxy takes absolute http:// URLs, and CONNECT for everything else",
        );
    };
    let method = request.method().as_str().to_owned();
    let addrs = match guard.admit(Layer::Proxy, &method, &uri.to_string()).await {
        Ok(addrs) => addrs,
        Err(reason) => return answer(StatusCode::FORBIDDEN, &reason),
    };
    let Ok(stream) = connect(&addrs).await else {
        return answer(StatusCode::BAD_GATEWAY, "could not connect to the site");
    };
    let Ok((mut sender, connection)) =
        hyper::client::conn::http1::handshake(TokioIo::new(stream)).await
    else {
        return answer(StatusCode::BAD_GATEWAY, "could not connect to the site");
    };
    tokio::spawn(connection);

    // The Host header must name the host that was checked. Another value could reach a
    // different site that shares the same address.
    let host = match authority.port_u16() {
        Some(port) => format!("{}:{port}", authority.host()),
        None => authority.host().to_owned(),
    };
    let path = uri
        .path_and_query()
        .cloned()
        .unwrap_or_else(|| PathAndQuery::from_static("/"));
    *request.uri_mut() = Uri::from(path);
    strip_hop_by_hop(request.headers_mut());
    let Ok(host) = HeaderValue::from_str(&host) else {
        return answer(StatusCode::BAD_REQUEST, "bad host");
    };
    request.headers_mut().insert(HOST, host);
    match sender.send_request(request).await {
        Ok(mut response) => {
            strip_hop_by_hop(response.headers_mut());
            response.map(BodyExt::boxed_unsync)
        }
        Err(_) => answer(StatusCode::BAD_GATEWAY, "the site closed the connection"),
    }
}

/// Connects to the checked addresses only, in order. There is no second DNS lookup.
async fn connect(addrs: &[SocketAddr]) -> io::Result<TcpStream> {
    tokio::time::timeout(CONNECT_TIMEOUT, TcpStream::connect(addrs))
        .await
        .unwrap_or_else(|_| Err(io::ErrorKind::TimedOut.into()))
}

fn strip_hop_by_hop(headers: &mut HeaderMap) {
    let named: Vec<HeaderName> = headers
        .get_all(CONNECTION)
        .iter()
        .filter_map(|value| value.to_str().ok())
        .flat_map(|value| value.split(','))
        .filter_map(|name| HeaderName::from_bytes(name.trim().as_bytes()).ok())
        .collect();
    for name in named {
        headers.remove(name);
    }
    for name in HOP_BY_HOP {
        headers.remove(name);
    }
}

fn answer(status: StatusCode, reason: &str) -> Response<Body> {
    let body = Full::new(Bytes::from(format!("qa guard: {reason}")));
    let mut response = Response::new(body.map_err(|never| match never {}).boxed_unsync());
    *response.status_mut() = status;
    response
}
