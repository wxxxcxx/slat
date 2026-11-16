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

    pub fn call(&self, request: RPCRequest, timeout: Duration) -> std::io::Result<RPCResponse> {
        let mut stream = UnixStream::connect(&self.socket_path)?;
        stream.set_read_timeout(Some(timeout))?;
        stream.set_write_timeout(Some(timeout))?;

        let request_bytes = serde_json::to_vec(&request).map_err(std::io::Error::other)?;
        stream.write_all(&request_bytes)?;
        stream.flush()?;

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
                Err(error) => return Err(error),
            }
        }

        serde_json::from_slice(&response_bytes).map_err(std::io::Error::other)
    }
}
