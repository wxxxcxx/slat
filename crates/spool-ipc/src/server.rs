//! Unix-domain-socket server transport shared by daemon implementations.
use crate::{RPCRequest, RPCResponse};
use std::fs;
use std::io::{Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

const CONNECTION_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AfterResponse {
    Continue,
    Shutdown,
}

#[derive(Debug, Clone)]
pub enum ReceiveOutcome {
    Request(RPCRequest),
    InvalidPayload,
    Empty,
}

#[derive(Debug)]
pub struct RpcConnection {
    stream: UnixStream,
}

impl RpcConnection {
    pub fn receive(&mut self) -> std::io::Result<ReceiveOutcome> {
        let mut request_bytes = [0_u8; 8192];
        let count = match self.stream.read(&mut request_bytes)? {
            0 => return Ok(ReceiveOutcome::Empty),
            count => count,
        };
        match serde_json::from_slice(&request_bytes[..count]) {
            Ok(request) => Ok(ReceiveOutcome::Request(request)),
            Err(_) => Ok(ReceiveOutcome::InvalidPayload),
        }
    }

    pub fn respond(&mut self, response: &RPCResponse) -> std::io::Result<()> {
        write_response(&mut self.stream, response)
    }
}

#[derive(Debug)]
pub struct RpcServer {
    listener: UnixListener,
    socket_path: PathBuf,
}

impl RpcServer {
    pub fn bind(socket_path: impl Into<PathBuf>) -> std::io::Result<Self> {
        let socket_path = socket_path.into();
        if socket_is_live(&socket_path) {
            return Err(std::io::Error::from(std::io::ErrorKind::AddrInUse));
        }
        if socket_path.exists() {
            fs::remove_file(&socket_path)?;
        }

        let listener = UnixListener::bind(&socket_path)?;
        fs::set_permissions(&socket_path, fs::Permissions::from_mode(0o600))?;
        Ok(Self {
            listener,
            socket_path,
        })
    }

    pub fn socket_path(&self) -> &Path {
        &self.socket_path
    }

    pub fn accept(&self) -> std::io::Result<RpcConnection> {
        let (stream, _) = self.listener.accept()?;
        // The per-connection timeouts are defensive, not a precondition for
        // reading the request. macOS rejects both `SO_RCVTIMEO` and
        // `SO_SNDTIMEO` with EINVAL once the peer has already disconnected;
        // such a connection still carries the bytes the client wrote before
        // leaving (a read returns them or EOF without blocking, and a write
        // fails with EPIPE). Dropping the connection here would discard a
        // `quit` that arrived while the daemon was still starting up, so a
        // failed `setsockopt` must never abort the accept.
        let _ = stream.set_read_timeout(Some(CONNECTION_TIMEOUT));
        let _ = stream.set_write_timeout(Some(CONNECTION_TIMEOUT));
        Ok(RpcConnection { stream })
    }

    pub fn serve_next<F>(&self, handler: F) -> std::io::Result<AfterResponse>
    where
        F: FnOnce(RPCRequest) -> (RPCResponse, AfterResponse),
    {
        let mut connection = self.accept()?;
        match connection.receive()? {
            ReceiveOutcome::Empty => Ok(AfterResponse::Continue),
            ReceiveOutcome::InvalidPayload => {
                connection.respond(&RPCResponse::failure(
                    "unknown",
                    "Invalid JSON-RPC request payload",
                ))?;
                Ok(AfterResponse::Continue)
            }
            ReceiveOutcome::Request(request) => {
                let (response, disposition) = handler(request);
                connection.respond(&response)?;
                Ok(disposition)
            }
        }
    }

    pub fn remove_socket(&self) -> std::io::Result<()> {
        match fs::remove_file(&self.socket_path) {
            Ok(()) => Ok(()),
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(error) => Err(error),
        }
    }
}

impl Drop for RpcServer {
    fn drop(&mut self) {
        let _ = self.remove_socket();
    }
}

fn write_response(stream: &mut UnixStream, response: &RPCResponse) -> std::io::Result<()> {
    let bytes = serde_json::to_vec(response).map_err(std::io::Error::other)?;
    stream.write_all(&bytes)?;
    stream.flush()
}

fn socket_is_live(path: &Path) -> bool {
    UnixStream::connect(path).is_ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_socket(name: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        PathBuf::from("/tmp").join(format!(
            "spool-ipc-{name}-{}-{unique}.sock",
            std::process::id()
        ))
    }

    /// A client may disconnect before the daemon accepts its connection: the
    /// quit path deliberately does not depend on the reader still being there.
    /// On macOS that state makes `setsockopt(SO_RCVTIMEO)` fail with EINVAL,
    /// which must not discard the accepted connection (and the buffered
    /// `quit` inside it).
    #[test]
    fn a_request_written_before_the_client_disconnects_is_still_received() {
        let socket = temp_socket("disconnected-client");
        let server = RpcServer::bind(&socket).unwrap();

        let mut client = UnixStream::connect(&socket).unwrap();
        client
            .write_all(br#"{"id":"quit-no-reader","method":"quit"}"#)
            .unwrap();
        client.shutdown(std::net::Shutdown::Both).unwrap();
        drop(client);

        let mut connection = server
            .accept()
            .expect("a disconnected client must not abort accept");
        match connection.receive().unwrap() {
            ReceiveOutcome::Request(request) => {
                assert_eq!(request.id, "quit-no-reader");
                assert_eq!(request.method, "quit");
            }
            other => panic!("expected the buffered request, got {other:?}"),
        }

        server.remove_socket().unwrap();
    }
}
