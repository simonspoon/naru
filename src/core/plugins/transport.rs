//! The one local-socket seam (`docs/plugins.md` section 6). The host and the
//! codec are written against [`Transport`] and nothing else is
//! platform-aware. `Local` is a type alias, so on Unix the compiled code is a
//! `UnixListener` used directly and no Windows code is in the binary.

use std::future::Future;
use std::io;
use std::path::{Path, PathBuf};

use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncWrite};

/// Where a transport listens: a socket path on Unix, a pipe name on Windows.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Endpoint(pub PathBuf);

impl Endpoint {
    pub fn display(&self) -> String {
        self.0.display().to_string()
    }
}

pub(crate) trait Transport: Sized {
    type Stream: AsyncRead + AsyncWrite + Unpin + Send + 'static;
    fn bind(endpoint: &Endpoint) -> io::Result<Self>;
    fn accept(&mut self) -> impl Future<Output = io::Result<Self::Stream>> + Send;
}

#[cfg(unix)]
pub(crate) type Local = UnixTransport;
#[cfg(windows)]
pub(crate) type Local = PipeTransport;

/// The longest socket path used as is: `sun_path` holds 104 bytes on macOS
/// (108 on Linux), so anything longer falls back to `/tmp`.
#[cfg(unix)]
const SOCKET_PATH_MAX: usize = 100;

/// First 16 hex chars of the SHA-256 of the canonical home.
pub(crate) fn home_hash(home: &Path) -> String {
    let canon = home.canonicalize().unwrap_or_else(|_| home.to_path_buf());
    let digest = Sha256::digest(canon.to_string_lossy().as_bytes());
    digest.iter().take(8).map(|b| format!("{b:02x}")).collect()
}

/// `<home>/run/plugins.sock`, or `/tmp/naru-<h>/plugins.sock` when that path
/// is longer than 100 bytes. A pure function of `home`.
#[cfg(unix)]
pub(crate) fn socket_path(home: &Path) -> PathBuf {
    let direct = home.join("run").join("plugins.sock");
    if direct.as_os_str().len() <= SOCKET_PATH_MAX {
        return direct;
    }
    PathBuf::from("/tmp")
        .join(format!("naru-{}", home_hash(home)))
        .join("plugins.sock")
}

/// The endpoint the host of `home` listens on.
pub(crate) fn endpoint_for(home: &Path) -> Endpoint {
    #[cfg(unix)]
    return Endpoint(socket_path(home));
    #[cfg(windows)]
    return Endpoint(PathBuf::from(format!(
        r"\\.\pipe\naru-{}-plugins",
        home_hash(home)
    )));
}

#[cfg(unix)]
pub(crate) struct UnixTransport {
    listener: tokio::net::UnixListener,
}

#[cfg(unix)]
impl Transport for UnixTransport {
    type Stream = tokio::net::UnixStream;

    /// Creates the socket's directory (0700), removes a stale socket file
    /// (the caller holds the host lock) and binds with mode 0600. Needs a
    /// tokio runtime.
    fn bind(endpoint: &Endpoint) -> io::Result<Self> {
        use std::os::unix::fs::PermissionsExt;
        let path = &endpoint.0;
        if let Some(dir) = path.parent() {
            std::fs::create_dir_all(dir)?;
            std::fs::set_permissions(dir, std::fs::Permissions::from_mode(0o700))?;
        }
        match std::fs::remove_file(path) {
            Ok(()) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(e),
        }
        let listener = tokio::net::UnixListener::bind(path)?;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
        Ok(UnixTransport { listener })
    }

    async fn accept(&mut self) -> io::Result<Self::Stream> {
        self.listener.accept().await.map(|(s, _)| s)
    }
}

#[cfg(windows)]
pub(crate) struct PipeTransport {
    name: PathBuf,
    server: tokio::net::windows::named_pipe::NamedPipeServer,
}

// The current-user ACL the design asks for needs an unsafe Win32 security
// descriptor and is not written yet (follow-up to naru task 3022).
#[cfg(windows)]
impl Transport for PipeTransport {
    type Stream = tokio::net::windows::named_pipe::NamedPipeServer;

    fn bind(endpoint: &Endpoint) -> io::Result<Self> {
        use tokio::net::windows::named_pipe::ServerOptions;
        let server = ServerOptions::new()
            .first_pipe_instance(true)
            .reject_remote_clients(true)
            .create(&endpoint.0)?;
        Ok(PipeTransport {
            name: endpoint.0.clone(),
            server,
        })
    }

    async fn accept(&mut self) -> io::Result<Self::Stream> {
        use tokio::net::windows::named_pipe::ServerOptions;
        self.server.connect().await?;
        let next = ServerOptions::new()
            .reject_remote_clients(true)
            .create(&self.name)?;
        Ok(std::mem::replace(&mut self.server, next))
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn a_short_home_keeps_its_socket_inside_it() {
        let home = Path::new("/tmp/h");
        assert_eq!(socket_path(home), home.join("run").join("plugins.sock"));
    }

    #[test]
    fn a_long_home_falls_back_to_tmp_by_hash() {
        let home = PathBuf::from(format!("/tmp/{}", "x".repeat(120)));
        let sock = socket_path(&home);
        assert!(sock.as_os_str().len() <= SOCKET_PATH_MAX);
        let h = home_hash(&home);
        assert_eq!(h.len(), 16);
        assert_eq!(sock, PathBuf::from(format!("/tmp/naru-{h}/plugins.sock")));
        // A pure function of the home: the same home gives the same path, and
        // another home another one.
        assert_eq!(socket_path(&home), sock);
        let other = PathBuf::from(format!("/tmp/{}", "y".repeat(120)));
        assert_ne!(socket_path(&other), sock);
        // Exactly 100 bytes stays direct, 101 falls back.
        let fixed = "/run/plugins.sock".len();
        let at = PathBuf::from(format!("/{}", "a".repeat(SOCKET_PATH_MAX - fixed - 1)));
        assert_eq!(
            at.join("run/plugins.sock").as_os_str().len(),
            SOCKET_PATH_MAX
        );
        assert_eq!(socket_path(&at), at.join("run/plugins.sock"));
        let over = PathBuf::from(format!("/{}", "a".repeat(SOCKET_PATH_MAX - fixed)));
        assert_ne!(socket_path(&over), over.join("run/plugins.sock"));
    }
}
