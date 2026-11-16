import Darwin

extension sockaddr_un {
    /// Fill `sun_path` from a Unix socket path, returning nil when it is too long.
    ///
    /// The client probe and request path share this byte copy so both agree on the
    /// platform's path limit and NUL-termination rules.
    static func withPath(_ socketPath: String) -> sockaddr_un? {
        var addr = sockaddr_un()
        addr.sun_family = sa_family_t(AF_UNIX)

        let pathBytes = socketPath.utf8CString
        guard pathBytes.count <= MemoryLayout.size(ofValue: addr.sun_path) else {
            return nil
        }

        withUnsafeMutablePointer(to: &addr.sun_path) { ptr in
            ptr.withMemoryRebound(to: CChar.self, capacity: pathBytes.count) { dest in
                _ = pathBytes.withUnsafeBufferPointer { src in
                    memcpy(dest, src.baseAddress!, src.count)
                }
            }
        }

        return addr
    }
}
