# Joplin RS

用**纯 Rust**重写的 Joplin 桌面客户端：原生 GPUI 界面 + 原生文本/块编辑器 + Typst 导出 PDF，**不再使用 WebView、Node 或前端构建链**。

## 目录结构

| 路径 | 说明 |
| --- | --- |
| `crates/joplin-core` | 后端核心（从旧 Tauri 版抽离，不含任何 GUI 依赖）：SQLite 笔记库、全文搜索、Markdown 渲染、WebDAV 同步、附件资源。 |
| `crates/joplin-markdown-editor` | 块级 Markdown 所见即所得编辑器（fork 自 `gpui-kit-markdown-editor 0.7.0`，包名 `joplin-markdown-editor`，lib 名仍为 `markdown_editor`）。在原有基础上补齐斜杠菜单、块手柄、图片块说明/替换、代码块复制，并修复空段落保存与列表紧密度。 |
| `crates/joplin-gpui` | 桌面应用二进制 `joplin-rs`：三栏外壳、应用内菜单栏、源码 / 打字机双编辑器、大纲、同步对话框、回收站、Typst PDF 导出、round-trip 保护、单实例与退出前保存、Windows 图标资源。 |
| `docs/GPUI_MIGRATION.md` | 迁移方案、改动清单、拍板结论与实施状态。 |

## 构建与运行

环境要求：**nightly Rust**（`rust-toolchain.toml` 已固定；`gpui` 0.3.0 的宏需要不稳定特性）、Windows 上需 MSVC 工具链与 Windows SDK（GPUI 构建时调用 `fxc.exe`）。

```bash
# 开发运行（workspace 根目录）
cargo run -p joplin-gpui

# 产出独立 exe：target/release/joplin-rs.exe
cargo build --release -p joplin-gpui

# 测试
cargo test --workspace
# 用真实笔记库的临时副本审计 round-trip 保护命中情况（不修改原库）
cargo test -p joplin-gpui scan_real_notes -- --ignored --nocapture
```

> 旧 Tauri + React 壳与 Node 构建链已移除；仓库只包含 `crates/` 下的 Rust 工作区，不依赖 Node。

## 发布（GitHub Actions）

推送 `v*` 标签即触发 `.github/workflows/release.yml`：`windows-latest` 编译单文件 `joplin-rs.exe`；`macos-latest`（Apple Silicon）编译后用 `scripts/package-macos.sh` 生成 `.app` 与 `.dmg`；最后汇总两个平台的产物创建 GitHub Release（自动生成 Release Notes）。标签版本必须与根 `Cargo.toml` 的 `version` 一致，否则流水线在构建前报错。

```bash
# 1. 更新 Cargo.toml 的 version 并提交（workflow 文件要先在 main 上，tag 才会用到它）
git commit -am "chore(release): 0.5.7" && git push
# 2. 打标签并推送，触发发布
git tag v0.5.7 && git push origin v0.5.7
```

发布产物：

- `Joplin-RS-<version>-windows-x64.exe`：Windows 可执行文件，图标已由 `build.rs` 内嵌。
- `Joplin-RS-<version>-macos-arm64.dmg`：打开后把 `Joplin RS` 拖入 Applications。`.app` 与 `.dmg` 均以 ad-hoc 身份签名（workflow 的 `CODESIGN_IDENTITY: "-"` 传入 `scripts/package-macos.sh`，签名后 `codesign --verify --deep --strict` 校验）；未做公证，首次打开仍需**右键 → 打开**。若提示「已损坏」，执行 `xattr -cr "/Applications/Joplin RS.app"` 后再打开；要彻底消除 Gatekeeper 提示需改用 Developer ID 签名并 `notarytool` 公证。

工具链在 `rust-toolchain.toml` 中固定为 `nightly-2026-12-30`（与 workflow 中 `dtolnay/rust-toolchain` 的 `toolchain` 输入保持一致），不会每次拉取最新 nightly，保证本地与 CI 可复现。

## 数据目录

所有运行时数据只写入应用自己的目录（可用 `JOPLIN_RS_DATA_DIR` 覆盖，便于隔离测试）：

- Windows：`%APPDATA%\joplin-rs\`
- 内容：`notes.sqlite`（笔记库）、`resources/`（附件）、`profile.json`、`sync.json`、`startup.log`。

## 功能

- 三栏界面：笔记本/标签/回收站侧栏 → 笔记列表（含搜索）→ 编辑器与大纲；可选隐藏大纲。
- 双编辑模式（`Ctrl+E` 切换）：
  - **源码**：`gpui-component` 的 `EditorState`（tree-sitter Markdown 高亮）。
  - **打字机 / 所见即所得**：块编辑器，支持标题、嵌套列表、任务项、引用、代码块、表格、链接、行内标记、图片。
    - 输入 `/` 打开斜杠菜单：正文、H1–H3、无序/有序/任务列表、引用、代码块、分隔线、表格、图片；支持关键字过滤、上下键选择、Enter/Tab 确认、Esc/点外部关闭。
    - 悬停顶层块左侧显示 `+`（在其后插入段落）与六点拖拽手柄（点击选中块、拖动重排）。
    - 代码块悬停出现「复制」按钮（写入系统剪贴板，短暂显示「已复制」）。
    - 图片块下方有说明行（alt 可点击编辑）与「上传/更换图片」按钮；`:/id` 附件图片实时解码显示。
    - 粘贴走宿主拦截：剪贴板位图或图片文件保存为 Joplin 资源并插入 `![](:/id)`，普通文本照常粘贴。
    - 反引号自动配对：输入单个 `` ` `` 自动补一对并把光标放在中间；输入闭合反引号转为行内代码，空对再按 `` ` `` 扩成 ``` 围栏（随后空格/Enter 成代码块），空对按 Backspace 一起删除；光标离开未闭合的对时自动折成行内代码或清除空对；选中文本按 `` ` `` 直接包成行内代码。
    - `Ctrl+K` 编辑/移除光标处链接；`Ctrl+点击` 打开链接（`:/id` 内链在应用内打开，外链交系统浏览器）。
- round-trip 保护：打开打字机视图时比较编辑器序列化结果与原文，发现无法无损保存的内容（YAML front matter、原始 HTML、`:/id` 引用丢失、实质内容大幅收缩）时自动只读并显示黄色提示条与「切到源码」按钮；仅排版会被规范化时显示蓝色提示条。规则与阈值见 `crates/joplin-gpui/src/roundtrip.rs`。
- 搜索（SQLite 全文检索）、标签、笔记本、回收站（预览/恢复/彻底删除/清空）、新建/删除/移动笔记。
- WebDAV 同步：配置对话框、连接测试、手动同步、预演（不落盘）、定时自动同步与启动同步。
- PDF 导出（Typst 0.15 进程内排版）：A4、页眉（标题·笔记本·时间）、页脚页码、标题书签、表格/列表/引用/代码块/链接/图片（含 `:/id` 资源）；中文字体读取系统字体。
- 菜单：文件（新建笔记、退出）、视图（源码、打字机）、工具（立即同步、同步预演、同步设置…）、帮助（关于）；macOS 走系统菜单栏，Windows/Linux 使用应用内菜单栏（`AppMenuBar`，支持 Alt/F10 键操作），菜单动作与快捷键/侧栏共用同一套处理。
- 单实例：重复启动立即退出并把已有 `Joplin RS` 窗口恢复到前台（Windows 命名互斥量）。
- 保存防抖（约 0.9 秒）并在切换笔记/模式、关闭窗口、退出、同步前强制落盘；`Ctrl+N` 新建、`Ctrl+S` 保存并同步、`Ctrl+F` 搜索、`Ctrl+E` 切换模式、`Ctrl+Q` 退出。macOS 下应用级快捷键使用 Command（`⌘N` / `⌘S` / `⌘F` / `⌘E` / `⌘Q`）替代 Ctrl。
- 编辑器内部快捷键同样按平台区分：macOS 使用 `⌘B` / `⌘I` / `⇧⌘E`（行内代码）/ `⌘K`（链接）等；`Ctrl+A/E/K/D/H` 仅作为 macOS 原生 Cocoa 文本键保留，且都有对应的 Command 键（`⌘←/→`、`⌘⌫/⌘⌦` 等）。

## 已知限制

- 界面风格以浅色为主。
- 中文输入法与长文档滚动仅在单元测试与启动冒烟下验证过，尚未做完整人工实测（微软拼音/搜狗长文输入手感、长文滚动帧率）。
- Windows 上 GPUI 0.3 没有内建 Win32 菜单栏，已在窗口顶部用应用内菜单栏呈现同一套菜单；macOS 使用系统原生菜单。
