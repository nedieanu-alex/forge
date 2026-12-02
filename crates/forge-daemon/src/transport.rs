//! The local transport: a named pipe on Windows, a Unix socket elsewhere. Never TCP.

use std::io;

use forge_paths::{DataDir, IpcEndpoint};
use tokio::io::{AsyncRead, AsyncWrite};

/// A connected byte stream.
pub trait Io: AsyncRead + AsyncWrite + Send + Unpin + 'static {}
impl<T: AsyncRead + AsyncWrite + Send + Unpin + 'static> Io for T {}

pub(crate) type BoxIo = Box<dyn Io>;

/// Open the daemon's endpoint without any handshake. For tests that speak the protocol by hand.
#[doc(hidden)]
pub async fn connect_raw(data: &DataDir) -> io::Result<impl Io> {
    connect(&data.ipc_endpoint().map_err(io::Error::other)?).await
}

#[cfg(windows)]
pub(crate) struct Listener {
    name: String,
    next: tokio::net::windows::named_pipe::NamedPipeServer,
}

#[cfg(windows)]
impl Listener {
    pub(crate) fn bind(endpoint: &IpcEndpoint) -> io::Result<Self> {
        use tokio::net::windows::named_pipe::ServerOptions;
        let IpcEndpoint::Pipe(name) = endpoint else {
            return Err(io::Error::other("not a pipe endpoint"));
        };
        let next = ServerOptions::new()
            .first_pipe_instance(true)
            .reject_remote_clients(true)
            .create(name)?;
        Ok(Self {
            name: name.clone(),
            next,
        })
    }

    pub(crate) async fn accept(&mut self) -> io::Result<BoxIo> {
        use tokio::net::windows::named_pipe::ServerOptions;
        self.next.connect().await?;
        let fresh = ServerOptions::new()
            .reject_remote_clients(true)
            .create(&self.name)?;
        Ok(Box::new(std::mem::replace(&mut self.next, fresh)))
    }
}

#[cfg(windows)]
pub(crate) async fn connect(endpoint: &IpcEndpoint) -> io::Result<BoxIo> {
    use std::time::Duration;
    use tokio::net::windows::named_pipe::ClientOptions;
    const ERROR_PIPE_BUSY: i32 = 231;
    let IpcEndpoint::Pipe(name) = endpoint else {
        return Err(io::Error::other("not a pipe endpoint"));
    };
    for _ in 0..40 {
        match ClientOptions::new().open(name) {
            Ok(client) => return Ok(Box::new(client)),
            Err(err) if err.raw_os_error() == Some(ERROR_PIPE_BUSY) => {
                tokio::time::sleep(Duration::from_millis(25)).await;
            }
            Err(err) => return Err(err),
        }
    }
    Err(io::Error::new(io::ErrorKind::TimedOut, "pipe stayed busy"))
}

#[cfg(unix)]
pub(crate) struct Listener {
    inner: tokio::net::UnixListener,
    path: std::path::PathBuf,
}

#[cfg(unix)]
impl Listener {
    pub(crate) fn bind(endpoint: &IpcEndpoint) -> io::Result<Self> {
        use std::os::unix::fs::PermissionsExt;
        let IpcEndpoint::Socket(path) = endpoint else {
            return Err(io::Error::other("not a socket endpoint"));
        };
        // The instance lock is held, so any socket file left here is stale.
        match std::fs::remove_file(path) {
            Ok(()) => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => {}
            Err(err) => return Err(err),
        }
        let inner = tokio::net::UnixListener::bind(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        Ok(Self {
            inner,
            path: path.clone(),
        })
    }

    pub(crate) async fn accept(&mut self) -> io::Result<BoxIo> {
        let (stream, _) = self.inner.accept().await?;
        Ok(Box::new(stream))
    }
}

#[cfg(unix)]
impl Drop for Listener {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

#[cfg(unix)]
pub(crate) async fn connect(endpoint: &IpcEndpoint) -> io::Result<BoxIo> {
    let IpcEndpoint::Socket(path) = endpoint else {
        return Err(io::Error::other("not a socket endpoint"));
    };
    Ok(Box::new(tokio::net::UnixStream::connect(path).await?))
}
