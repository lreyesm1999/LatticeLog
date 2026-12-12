use axum::extract::connect_info::Connected;
use axum::serve::{IncomingStream, Listener};
use std::{
    io,
    net::SocketAddr,
    pin::Pin,
    task::{Context, Poll},
    time::Duration,
};
use tokio::{
    io::{AsyncRead, AsyncWrite, ReadBuf},
    net::{TcpListener, TcpStream},
    task::JoinSet,
};
use tokio_native_tls::{TlsAcceptor, TlsStream};

// On Windows (SChannel) a TLS stream is a few hundred bytes; one per connection, so not worth a box.
#[allow(clippy::large_enum_variant)]
pub enum Connection {
    Plain(TcpStream),
    Tls(TlsStream<TcpStream>),
}

impl AsyncRead for Connection {
    fn poll_read(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &mut ReadBuf<'_>,
    ) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_read(cx, buf),
            Self::Tls(stream) => Pin::new(stream).poll_read(cx, buf),
        }
    }
}

impl AsyncWrite for Connection {
    fn poll_write(
        self: Pin<&mut Self>,
        cx: &mut Context<'_>,
        buf: &[u8],
    ) -> Poll<io::Result<usize>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_write(cx, buf),
            Self::Tls(stream) => Pin::new(stream).poll_write(cx, buf),
        }
    }

    fn poll_flush(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_flush(cx),
            Self::Tls(stream) => Pin::new(stream).poll_flush(cx),
        }
    }

    fn poll_shutdown(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<io::Result<()>> {
        match self.get_mut() {
            Self::Plain(stream) => Pin::new(stream).poll_shutdown(cx),
            Self::Tls(stream) => Pin::new(stream).poll_shutdown(cx),
        }
    }
}

pub struct Transport {
    tcp: TcpListener,
    tls: Option<TlsAcceptor>,
    handshakes: JoinSet<Option<(Connection, SocketAddr)>>,
}

impl Transport {
    pub fn new(tcp: TcpListener, tls: Option<TlsAcceptor>) -> Self {
        Self {
            tcp,
            tls,
            handshakes: JoinSet::new(),
        }
    }
}

impl Listener for Transport {
    type Io = Connection;
    type Addr = SocketAddr;

    async fn accept(&mut self) -> (Connection, SocketAddr) {
        let Some(tls) = &self.tls else {
            let (stream, address) = Listener::accept(&mut self.tcp).await;
            return (Connection::Plain(stream), address);
        };
        loop {
            tokio::select! {
                completed = self.handshakes.join_next(), if !self.handshakes.is_empty() => {
                    if let Some(Ok(Some(connection))) = completed {
                        return connection;
                    }
                }
                (stream, address) = Listener::accept(&mut self.tcp), if self.handshakes.len() < 64 => {
                    let tls = tls.clone();
                    self.handshakes.spawn(async move {
                        let stream = tokio::time::timeout(Duration::from_secs(5), tls.accept(stream))
                            .await.ok()?.ok()?;
                        Some((Connection::Tls(stream), address))
                    });
                }
            }
        }
    }

    fn local_addr(&self) -> io::Result<Self::Addr> {
        self.tcp.local_addr()
    }
}

#[derive(Clone, Copy)]
pub struct Peer(pub SocketAddr);

impl Connected<IncomingStream<'_, Transport>> for Peer {
    fn connect_info(stream: IncomingStream<'_, Transport>) -> Self {
        Self(*stream.remote_addr())
    }
}

/// A stop asked for from outside the process's signals: the Windows service control manager's Stop and Shutdown,
/// or a restart from the console (`server_config`).
static STOP: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// Asks a running server to stop as on Ctrl+C. A request made before the server waits for it is kept.
pub fn request_stop() {
    STOP.notify_one();
}

pub async fn shutdown(stdin: bool) {
    if stdin {
        // A thread of its own, not a blocking task: the runtime would wait for the read when it shuts down after a
        // stop request.
        let (closed, stdin_closed) = tokio::sync::oneshot::channel::<()>();
        std::thread::spawn(move || {
            let _ = io::stdin().read_line(&mut String::new());
            let _ = closed.send(());
        });
        tokio::select! {
            _ = stdin_closed => {},
            _ = STOP.notified() => {},
        }
        return;
    }
    #[cfg(unix)]
    if let Ok(mut terminate) =
        tokio::signal::unix::signal(tokio::signal::unix::SignalKind::terminate())
    {
        tokio::select! {
            _ = terminate.recv() => {},
            _ = tokio::signal::ctrl_c() => {},
            _ = STOP.notified() => {},
        }
        return;
    }
    // Without a console (a Windows service), Ctrl+C may not be available: then only a stop request ends the server.
    tokio::select! {
        result = tokio::signal::ctrl_c() => if result.is_err() { STOP.notified().await },
        _ = STOP.notified() => {},
    }
}
