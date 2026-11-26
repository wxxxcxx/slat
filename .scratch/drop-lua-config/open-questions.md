# 开放问题（默认推荐 = spec 当前决策）

> 这些是 owner 可覆盖的开放问题。推荐列已经写进 [spec.md](./spec.md) 与票中；覆盖时先改 spec / ADR，再动实现票。

| # | 问题 | 选项 | 推荐 | 理由 / 影响 |
| --- | --- | --- | --- | --- |
| Q1 | 默认格式与文件名 | (a) TOML `config.toml` (b) JSON `config.json` (c) YAML `config.yaml` | **(a)** | TOML 支持注释与内联表，最接近 `default.lua` 的可读性；`config.toml` 已是最早的第二候选，迁移路径最短。JSON/YAML 保留为一等前端，`--format` 三种。 |
| Q2 | 候选发现顺序 | (a) `config.toml` > `config.yaml` > `config.yml` > `config.json` (b) JSON 优先 (c) 多候选报错 | **(a)** | 沿用既有顺序去掉 `init.lua`，避免无谓改变现有 JSON/YAML 用户行为；诊断沿用 `report_discovery`。 |
| Q3 | 旧 `init.lua` 兼容策略 | (a) 纯硬断 + 启动诊断 (b) 一次性「求值 + 渲染」迁移命令 + 诊断兜底 (c) 静默忽略 | **(b)** | owner 的 `~/.config/spool/init.lua` 是 2748 字节真实配置（另有多个 `.bak`），纯硬断会让 owner 自己失效。先交付过渡命令 `spool config migrate` 保住值，再删 Lua；未迁移者仍有启动诊断兜底。诊断文案见 spec「CLI 行为」。 |
| Q4 | 迁移工具成本估计 | (a) AST 翻译 / 保留注释转换 (b) 复用 `lua_document` + `render(Toml)` | **(b)，成本极低** | 两个 seam 已存在：`lua_document(source, chunk)` 产出 `ConfigValue`，`render(&value, ConfigFormat::Toml)` 保证渲染结果能被同一前端解析回同一棵树，值无损（`1/3` → `0.3333333333333333`）。只有需要保留脚本语义或 Lua 注释的转换才不划算（须保留求值器/AST，等于留下要删的运行时）；本决定明确只搬值，注释与中间算式丢弃。 |
| Q5 | `config show --format lua` | (a) 最终删除，报 unknown format；过渡版本保留 (b) 永久保留只读渲染（把默认 TOML 转成 Lua 文本） | **(a)** | 过渡版本保留 `lua` 输出便于用户对照迁移；删除 Lua 时一起移除，永久保留会留下 Lua 语法生成器，与「Lua 已移除」矛盾；用户迁移只需 TOML/JSON/YAML 三种起点。 |
| Q6 | `schemaVersion` 是否随本次变化 | (a) 保持 `1` (b) 升 `2` | **(a)** | 前端集合不是 schema 字段形状；升版会让所有现存数据格式用户无谓失效。将来字段结构变了另开票。 |
| Q7 | `1/3`、`2/3` 的表达 | (a) 十进制字面量 (b) 保留表达式字符串 + 解析器 | **(a)** | 字面量 `0.3333333333333333` / `0.6666666666666666` 与 ADR-0036 的纯数据一致；引入表达式解析等于再造一个迷你脚本前端。 |
| Q8 | `config reset` 写出格式 | (a) TOML (b) 沿用被替换文件格式 | **(a)** | 默认格式唯一；被替换文件若是 JSON/YAML，备份仍在 `.bak` 里，不丢数据。 |
| Q9 | 已 resolved 的旧 Lua spec / 票是否改写 | (a) 留历史，新 ADR 指向 (b) 全文回填 | **(a)** | 它们是决策时点记录；doc contract 对 `.scratch/lua-config/spec.md` 的 50 条数字校验仍引用旧文件，保留最省事。若 owner 要回填，票 04 必须同步 guard。 |
| Q10 | `docs/third-party/LUA-LICENSE.txt` | (a) 留历史 (b) 随依赖删除 | **(a)**（可由实现票改判） | 许可证记录本身无害；是否清理取决于公司对历史第三方清单的要求，不影响运行时。 |

## 覆盖流程

1. Owner 在某项的「决定」栏给出新选择。
2. 先把本文件该行与 `spec.md` 对应段落、ADR-0037 更新。
3. 再让实现票按更新后的 spec 执行；票已开工时由协调者决定是否重切。
