//! Unix-domain-socket client used by the CLI and lifecycle tests.
use crate::{RPCRequest, RPCResponse};
use std::io::{Read, Write};
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::time::Duration;

#[derive(Debug, Clone)]
pub struct RpcClient {
    socket_path: PathBuf,
}

impl RpcClient {
    pub fn new(socket_path: impl Into<PathBuf>) -> Self {
        Self {
            socket_path: socket_path.into(),
        }
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    pub fn is_live(&self) -> bool {
        UnixStream::connect(&self.socket_path).is_ok()
    }

    /// The legacy transport: every failure collapses into one `io::Error`.
    pub fn call(&self, request: RPCRequest, timeout: Duration) -> std::io::Result<RPCResponse> {
        self.call_classified(request, timeout)
            .map_err(RpcCallError::into_io_error)
    }

    /// [`Self::call`] with the failure classified, so a client can tell a
    /// daemon that is not running from one that is running but not answering.
    pub fn call_classified(
        &self,
        request: RPCRequest,
        timeout: Duration,
    ) -> Result<RPCResponse, RpcCallError> {
        let mut stream = UnixStream::connect(&self.socket_path).map_err(RpcCallError::Connect)?;
        stream
            .set_read_timeout(Some(timeout))
            .map_err(RpcCallError::Protocol)?;
        stream
            .set_write_timeout(Some(timeout))
            .map_err(RpcCallError::Protocol)?;

        let request_bytes = serde_json::to_vec(&request)
            .map_err(|error| RpcCallError::Protocol(std::io::Error::other(error)))?;
        write_all(&mut stream, &request_bytes)?;
        write_all(&mut stream, &[])?;

        let mut response_bytes = Vec::new();
        let mut buffer = [0_u8; 4096];
        loop {
            match stream.read(&mut buffer) {
                Ok(0) => break,
                Ok(count) => {
                    response_bytes.extend_from_slice(&buffer[..count]);
                    if serde_json::from_slice::<RPCResponse>(&response_bytes).is_ok() {
                        break;
                    }
                }
                Err(error) => return Err(classify_io(error)),
            }
        }

        serde_json::from_slice(&response_bytes)
            .map_err(|error| RpcCallError::Protocol(std::io::Error::other(error)))
    }
}

/// A timed-out socket read or write surfaces as `WouldBlock` on a Unix
/// socket; anything else is a transport failure, not a timing one.
fn classify_io(error: std::io::Error) -> RpcCallError {
    match error.kind() {
        std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut => {
            RpcCallError::Timeout(error)
        }
        _ => RpcCallError::Protocol(error),
    }
}

/// `write_all` plus `flush`, with the flush errors classified like write ones.
fn write_all(stream: &mut UnixStream, bytes: &[u8]) -> Result<(), RpcCallError> {
    stream.write_all(bytes).map_err(classify_io)?;
    stream.flush().map_err(classify_io)
}

/// Why one client call failed, split by what the caller can do about it.
#[derive(Debug)]
pub enum RpcCallError {
    /// The socket path could not be connected to at all.
    Connect(std::io::Error),
    /// The daemon accepted the connection but did not answer within the timeout.
    Timeout(std::io::Error),
    /// The connection failed mid-call or answered something that is not a response.
    Protocol(std::io::Error),
}

impl RpcCallError {
    /// Whether no daemon is listening: the socket path does not exist, or a
    /// stale socket file has nothing bound to it.
    pub fn is_daemon_unreachable(&self) -> bool {
        matches!(
            self,
            Self::Connect(error)
                if matches!(
                    error.kind(),
                    std::io::ErrorKind::NotFound | std::io::ErrorKind::ConnectionRefused
                )
        )
    }

    /// The legacy single-error shape of [`RpcClient::call`].
    pub fn into_io_error(self) -> std::io::Error {
        match self {
            Self::Connect(error) | Self::Timeout(error) | Self::Protocol(error) => error,
        }
    }
}

impl std::fmt::Display for RpcCallError {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Connect(error) => {
                write!(formatter, "cannot connect to the Spool daemon: {error}")
            }
            Self::Timeout(error) => write!(
                formatter,
                "the Spool daemon did not answer in time: {error}"
            ),
            Self::Protocol(error) => write!(
                formatter,
                "protocol error talking to the Spool daemon: {error}"
            ),
        }
    }
}

impl std::error::Error for RpcCallError {}
