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
        stream.set_read_timeout(Some(CONNECTION_TIMEOUT))?;
        stream.set_write_timeout(Some(CONNECTION_TIMEOUT))?;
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
