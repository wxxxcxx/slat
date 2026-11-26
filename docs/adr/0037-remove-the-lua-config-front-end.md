# 移除 Lua 配置前端：配置只保留 JSON / TOML / YAML

> Status: Accepted. 2026-11-27.
> 修订：ADR-0036（用户配置归一为纯数据文档，Lua 只是可执行前端）；被修订：ADR-0005（用户配置是一段 Lua 脚本）。规格：`.scratch/drop-lua-config/spec.md`。

Owner 决定配置前端收敛为三种纯数据格式：JSON、TOML、YAML。ADR-0036 已经把运行时契约定成纯数据文档，Lua 只是产出它的一个前端；本决定把最后一个可执行前端也移除，随包默认与用户配置文件一并改为 TOML。

一个改变拆分顺序的事实：owner 自己的 `~/.config/spool/init.lua` 是 **2748 字节的真实自定义配置**，另有多个 `.bak`。纯硬断会让 owner 自己的配置立即失效，因此先交付一条能保住值的迁移路径，再删 Lua。

## 决策

配置的规范文档（Canonical Config Document）与唯一校验器不变；前端集合从 `{Lua, JSON, TOML, YAML}` 缩到 `{JSON, TOML, YAML}`：

1. **先过渡：增加一次性命令 `spool config migrate`**。它读取旧 `init.lua`，调用已有 `lua_document(source, chunk_name)` 求值成 `ConfigValue`，校验后调用已有 `render(&value, ConfigFormat::Toml)` 渲染并写入 `config.toml`。这是「求值 + 渲染」，**不是 AST 翻译**：`render.rs` 的契约保证输出能被同一前端解析回同一棵树，所以配置**值无损**；只丢 Lua 注释、变量复用与中间算式（`1/3` 变成 `0.3333333333333333`）。命令只在过渡版本存在，删除 Lua 时一并移除。
2. 迁移安全：`migrate` 只读 `init.lua`、不改不删；目标 `config.toml` 已存在时默认拒绝，`--force` 才覆盖并先备份目标；输出来源、目标、保留键数摘要；Lua 语法/运行时错误给带行号的诊断且不写盘。
3. 删除 Lua 求值器、sandbox、instruction/墙钟双预算、`mlua` 依赖（含 vendored Lua 5.4.7）与随包 `default.lua`；唯一随包默认是 `default.toml`，同时移除过渡命令 `migrate`。
4. 最终默认用户文件 `~/.config/spool/config.toml`；候选顺序 `config.toml` > `config.yaml` > `config.yml` > `config.json`；`--format` 只接受 `json|toml|yaml`，`show` 默认 TOML。过渡版本仍可 `show --format lua` 供对照。
5. 未迁移用户的 `init.lua` 启动诊断保留为**兜底**：文件不再被读取或参与发现，但检测到时打印一次明确提示，说明 Lua 支持已移除并指向迁移出路；诊断不修改文件。
6. `schemaVersion` 保持 `1`：前端集合不是 schema 字段形状，移除前端不构成破 schema 的变更。
7. Lua 曾独有的能力损失必须被承认：它是唯一能写表达式/算术的前端，`default.lua` 里的 `ratioPresets = { 0.2, 1/3, ..., 2/3, 0.8 }` 迁移后在 TOML 里变成十进制字面量 `0.3333333333333333` / `0.6666666666666666`；注释需用 TOML/YAML 自己的注释语法；表复用改为复制数据。不引入表达式解析器——那等于换个名字重建脚本前端。

## 考虑过的方案

- **保留 Lua 作为作者前端**（ADR-0036 的现状）：被 owner 否决。它带来解释器依赖、沙箱、双预算与 `config.lua:<line>` 的次等错误位置；三种数据格式已经覆盖同一契约。
- **纯硬断 + 启动诊断、不做迁移命令**：否决。owner 自己的 2748 字节真实配置会直接失效；诊断只能解释原因，不能保住用户的键位与数值。
- **AST 翻译或保留注释/脚本语义的转换**：否决。旧配置是任意脚本（算术、表复用、控制流）；保留语义与注释需要保留求值器/AST，等于留下要删的运行时。**只有这一类转换**才不划算——这不适用于「求值 + 渲染」搬值。
- **保留只读 `show --format lua` 永久渲染**：否决。永久保留会留下 Lua 语法生成器与 Lua 侧心智模型，与「Lua 已移除」矛盾；过渡版本短期保留以服务迁移即可。
- **升 `schemaVersion` 到 2**：否决。会让所有现存 JSON/YAML/TOML 用户无谓失效；前端数量变化不改变文档结构。

## 后果

- 迁移是两阶段交付：过渡版本仍含 `mlua`，`migrate` 是临时命令；删除票落地后 `mlua`、Lua 运行时与 `migrate` 同时消失，不留死代码。
- 求值 + 渲染保住配置值，但保不住注释与控制流：用户迁移后应检查 `config effective` 与输出摘要中的键数，确认没有因未知全局被忽略而丢字段。
- 配置加载最终不再有脚本求值阶段：没有超时/死循环风险，也没有 `pcall` 沙箱的历史包袱；错误位置统一为 `file:line:col` + 字段路径。
- 用户侧长期丢失表达式与复用能力：比例预设、预算等过去可写 `1/3`，现在必须写字面量；配置不再能「算出来」，但变得可静态校验、可移植、可被非 Lua 工具生成。
- 依赖与护栏同时收缩：`mlua` 从 Cargo 移除；`scripts/check-workspace`、`scripts/check-doc-contracts` 与 `test-ledger.toml` 必须在同一提交更新；旧 Lua 测试删除要写可执行替代 evidence。
- `.scratch/` 里已 resolved 的 Lua spec 与票是历史记录，不回填；新决定由本 ADR 与 `.scratch/drop-lua-config/spec.md` 指向。
- 不承诺热重载；配置仍只在启动时读一次，整份回退与「永不自动创建配置文件」语义不变。
