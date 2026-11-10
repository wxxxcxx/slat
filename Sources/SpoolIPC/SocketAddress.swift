import Darwin

extension sockaddr_un {
    /// 用路径填充 `sun_path`，路径过长时返回 nil。
    ///
    /// 客户端的"连一次试试"与服务端的"先探测再 bind"都要同一段字节拷贝：先把 `sun_path`
    /// 重界成 `CChar`，再把 `utf8CString`（带结尾 `\0`）整段 `memcpy` 进去。写两遍就会有一遍
    /// 在改路径长度上限时被漏掉，而漏掉的那一遍只在长路径上才失败。
    ///
    /// 返回 `nil` 对应 `ENAMETOOLONG`：`sun_path` 容不下该路径，调用方各自决定是"当作不活"
    /// 还是抛错 —— 探测路径只需要一个布尔值，bind 路径必须说出原因。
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
