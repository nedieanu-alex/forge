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
        let IpcEndpoint::Pipe(name) = endpoint else {
            return Err(io::Error::other("not a pipe endpoint"));
        };
        // Owner-only DACL, no remote clients, and the name must be free (no squatter).
        let next = forge_paths::os::create_owner_only_pipe(name, true)?;
        Ok(Self {
            name: name.clone(),
            next,
        })
    }

    pub(crate) async fn accept(&mut self) -> io::Result<BoxIo> {
        if let Err(err) = self.next.connect().await {
            // A client that connected and vanished before `connect` leaves this instance
            // unusable (ERROR_NO_DATA); retrying it would loop forever, so swap in a new one.
            if let Ok(fresh) = forge_paths::os::create_owner_only_pipe(&self.name, false) {
                self.next = fresh;
            }
            return Err(err);
        }
        let fresh = forge_paths::os::create_owner_only_pipe(&self.name, false)?;
        Ok(Box::new(std::mem::replace(&mut self.next, fresh)))
    }
}

#[cfg(windows)]
pub(crate) async fn connect(endpoint: &IpcEndpoint) -> io::Result<BoxIo> {
    connect_expecting(endpoint, None).await
}

/// Connect to the pipe and refuse unless its server runs as `expected_sid` (default: the
/// current user). Nothing is written before the check, so a squatter never sees the token.
#[cfg(windows)]
pub(crate) async fn connect_expecting(
    endpoint: &IpcEndpoint,
    expected_sid: Option<&str>,
) -> io::Result<BoxIo> {
    use std::os::windows::io::AsRawHandle;
    use std::time::Duration;
    use tokio::net::windows::named_pipe::ClientOptions;
    const ERROR_PIPE_BUSY: i32 = 231;
    let IpcEndpoint::Pipe(name) = endpoint else {
        return Err(io::Error::other("not a pipe endpoint"));
    };
    for _ in 0..40 {
        match ClientOptions::new().open(name) {
            Ok(client) => {
                forge_paths::os::check_pipe_server_owner(client.as_raw_handle(), expected_sid)?;
                return Ok(Box::new(client));
            }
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

#[cfg(all(test, windows))]
#[allow(clippy::unwrap_used, clippy::expect_used)]
mod tests {
    use std::sync::atomic::{AtomicU32, Ordering};
    use std::time::Duration;

    use tokio::io::AsyncReadExt;
    use tokio::net::windows::named_pipe::{ClientOptions, ServerOptions};

    use super::*;

    fn unique_endpoint() -> IpcEndpoint {
        static N: AtomicU32 = AtomicU32::new(0);
        IpcEndpoint::Pipe(format!(
            r"\\.\pipe\forge-unit-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ))
    }

    #[tokio::test]
    async fn listener_recovers_after_a_client_vanishes_before_connect() {
        let endpoint = unique_endpoint();
        let IpcEndpoint::Pipe(name) = &endpoint else {
            unreachable!()
        };
        let mut listener = Listener::bind(&endpoint).unwrap();
        // A client that connects and closes before the server reaches ConnectNamedPipe.
        drop(ClientOptions::new().open(name).unwrap());
        let _ = tokio::time::timeout(Duration::from_secs(1), listener.accept()).await;
        let accept_loop = tokio::spawn(async move {
            loop {
                let _ = listener.accept().await;
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        });
        let connected = tokio::time::timeout(Duration::from_secs(2), connect(&endpoint)).await;
        accept_loop.abort();
        assert!(connected.expect("no listener within 2 s").is_ok());
    }

    #[tokio::test]
    async fn client_refuses_a_server_of_another_user_before_sending_anything() {
        let endpoint = unique_endpoint();
        let IpcEndpoint::Pipe(name) = &endpoint else {
            unreachable!()
        };
        // A non-daemon server squatting on the name (same user here, so the test names a
        // different expected owner to stand in for another account).
        let mut squatter = ServerOptions::new().create(name).unwrap();
        let seen = tokio::spawn(async move {
            squatter.connect().await.unwrap();
            let mut buf = [0u8; 16];
            tokio::time::timeout(Duration::from_secs(2), squatter.read(&mut buf)).await
        });
        let err = connect_expecting(&endpoint, Some("S-1-5-18"))
            .await
            .err()
            .expect("must refuse");
        assert_eq!(err.kind(), io::ErrorKind::PermissionDenied);
        // The squatter got EOF: not one byte (no Hello, no token) was written.
        assert_eq!(seen.await.unwrap().unwrap().unwrap(), 0);
    }

    #[tokio::test]
    async fn client_accepts_the_daemons_own_pipe() {
        let endpoint = unique_endpoint();
        let mut listener = Listener::bind(&endpoint).unwrap();
        let accepting = tokio::spawn(async move { listener.accept().await.map(|_| ()) });
        assert!(connect(&endpoint).await.is_ok());
        accepting.await.unwrap().unwrap();
    }

    #[tokio::test]
    async fn the_pipe_name_cannot_be_taken_twice() {
        let endpoint = unique_endpoint();
        let _first = Listener::bind(&endpoint).unwrap();
        assert!(Listener::bind(&endpoint).is_err());
    }
}
