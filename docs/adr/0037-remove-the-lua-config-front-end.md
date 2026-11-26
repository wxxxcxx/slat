# 移除 Lua 配置前端：配置只保留 JSON / TOML / YAML

> Status: Accepted. 2026-11-27.
> 修订：ADR-0036（用户配置归一为纯数据文档，Lua 只是可执行前端）；被修订：ADR-0005（用户配置是一段 Lua 脚本）。规格：`.scratch/drop-lua-config/spec.md`。

Owner 决定配置前端收敛为三种纯数据格式：JSON、TOML、YAML。ADR-0036 已经把运行时契约定成纯数据文档，Lua 只是产出它的一个前端；本决定把最后一个可执行前端也移除，随包默认与用户配置文件一并改为 TOML。

## 决策

配置的规范文档（Canonical Config Document）与唯一校验器不变；前端集合从 `{Lua, JSON, TOML, YAML}` 缩到 `{JSON, TOML, YAML}`：

1. 删除 Lua 求值器、sandbox、instruction/墙钟双预算、`mlua` 依赖（含 vendored Lua 5.4.7）与随包 `default.lua`；唯一随包默认是 `default.toml`。
2. 默认用户文件 `~/.config/spool/config.toml`；候选顺序 `config.toml` > `config.yaml` > `config.yml` > `config.json`；`--format` 只接受 `json|toml|yaml`，`show` 默认 TOML。
3. 旧 `init.lua` 明确不兼容：启动时检测到就打印「Lua 配置已移除，请改用 config.toml」的可执行诊断；不自动转换、不读取、不覆盖。
4. `schemaVersion` 保持 `1`：前端集合不是 schema 字段形状，移除前端不构成破 schema 的变更。
5. Lua 曾独有的能力损失必须被承认：它是唯一能写表达式/算术的前端，`default.lua` 里的 `ratioPresets = { 0.2, 1/3, ..., 2/3, 0.8 }` 在 TOML 里变成十进制字面量 `0.3333333333333333` / `0.6666666666666666`；注释用 TOML/YAML 自己的注释语法；表复用改为复制数据。不引入表达式解析器——那等于换个名字重建脚本前端。

## 考虑过的方案

- **保留 Lua 作为作者前端**（ADR-0036 的现状）：被 owner 否决。它带来解释器依赖、沙箱、双预算与 `config.lua:<line>` 的次等错误位置；三种数据格式已经覆盖同一契约。
- **保留只读 `show --format lua` 渲染**：否决。渲染器要保留 Lua 语法生成器与一份 Lua 侧心智模型，与「Lua 已移除」的口径冲突；迁移起点用 TOML 即可。
- **一次性迁移工具把旧 `init.lua` 转成 TOML**：否决。旧配置是任意脚本（算术、表复用、控制流）；可靠转换需要保留 Lua 求值器做 AST 级翻译，成本不低于继续维护 Lua 前端。诊断 + 手动迁移是诚实出路。
- **升 `schemaVersion` 到 2**：否决。会让所有现存 JSON/YAML/TOML 用户无谓失效；前端数量变化不改变文档结构。

## 后果

- 配置加载不再有脚本求值阶段：没有超时/死循环风险，也没有 `pcall` 沙箱的历史包袱；错误位置统一为 `file:line:col` + 字段路径。
- 用户侧丢失表达式与复用能力：比例预设、预算等过去可写 `1/3`，现在必须写字面量；配置不再能「算出来」，但变得可静态校验、可移植、可被非 Lua 工具生成。
- 依赖与护栏同时收缩：`mlua` 从 Cargo 移除；`scripts/check-workspace`、`scripts/check-doc-contracts` 与 `test-ledger.toml` 必须在同一提交更新；旧 Lua 测试删除要写可执行替代 evidence。
- `.scratch/` 里已 resolved 的 Lua spec 与票是历史记录，不回填；新决定由本 ADR 与 `.scratch/drop-lua-config/spec.md` 指向。
- 不承诺热重载；配置仍只在启动时读一次，整份回退与「永不自动创建配置文件」语义不变。
