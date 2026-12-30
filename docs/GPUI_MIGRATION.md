# GPUI 版改动清单（joplin-rs 0.4.3 → GPUI）

> 依据：当前工作区源码（594bd43，0.4.3；README 有未提交改动，未触碰）、
> crates.io 上 `gpui-kit 1.2.0` / `gpui-kit-markdown-editor 0.7.0` / `gpui-component 1.2.0` / `gpui-base 1.2.0`
> 的源码与文档（2026-12-30 下载核对）。本文只是改动清单，**尚未改动任何源码**。

## 0. 目标形态

- 依赖：`gpui-kit = "=1.2.0"`（默认 feature 里的 `gpui-pre` 现在指向官方 `gpui =0.3.0`，并带
  `gpui-component 1.2.0`、`gpui-base 1.2.0`、`gpui-kit-assets`）+
  `gpui-kit-markdown-editor = "=0.7.0"`（**库名是 `markdown_editor`**，lib 名不是包名）。
- 源码模式高亮给 `gpui-kit` 加 `tree-sitter-markdown` + `tree-sitter-markdown-inline`
  （或沿用 `syntect`），配合 `EditorState::language("markdown")`。
- 全部代码迁到 Rust；数据库、同步协议、路径约定（`paths.rs`，`JOPLIN_RS_DATA_DIR`、
  `%APPDATA%\joplin-rs`）**保持不变**，老数据目录可直接复用。
- 目录建议（新 workspace，`src-tauri` 用 `exclude` 留在 workspace 外，过渡期仍能构建旧版）：

```
Cargo.toml                       # [workspace] members = ["crates/joplin-core", "crates/joplin-gpui"], exclude = ["src-tauri"]
crates/joplin-core/              # 现有 Rust 后端，去掉所有 tauri 依赖
crates/joplin-gpui/              # 新 GPUI 应用（src/main.rs + app/ + views/ + editor/ + pdf/）
```

规模：现有 Rust 5778 行中约 90% 可平移；TS/TSX 4161 行 + CSS 897 行全部作废重写。

## 1. 必须改的现有文件

### 1.1 后端（从 `src-tauri/src` 抽到 `crates/joplin-core`）

| 文件 | 行数 | 动作 |
|---|---|---|
| `paths.rs` `error.rs` `model.rs` `db.rs` `search.rs` `state.rs` | 2830 | **原样平移**。`model.rs` 的 `Serialize` 可删可留；`state.rs` 的 `AppState`、`reload()`、`refresh_from_db` 不动。 |
| `sync/webdav.rs` `sync/protocol.rs` | 742 | **不动**（无 tauri 依赖）。 |
| `sync/engine.rs` | 1525 | 只改三处：删 `use tauri::{AppHandle, Emitter}`；`run(app: &AppHandle, …)` 改成 `run(progress: &(dyn Fn(SyncProgress) + Send + Sync), …)`；`emit()` 改为调用回调。`parallel_map` 要求 `F: Sync`，回调需 `Sync`。其余 1500 行同步逻辑不动。 |
| `sync/mod.rs` | 189 | 删 `use tauri::{AppHandle, State}`、`#[tauri::command]`；`sync_get_config` / `sync_status` / `sync_set_config` / `sync_test` / `sync_preview` / `sync_run` 改成普通函数；`do_sync` 的 `app` 换成 `progress` 回调 + `&AppState`；`sync_test` 仍走 `spawn_blocking`。 |
| `commands.rs` | 596 | 去掉 `#[tauri::command]`、`State<'_, AppState>`、`AppHandle`，变为普通 `library` 服务函数；`bootstrap` 里 `version` 用 `env!("CARGO_PKG_VERSION")`、日志文案更新。**接口形态要变三处**：`read_resource` 返回 `(mime, Vec<u8>)` 或 `Arc<Image>`（删 base64）；`create_resource` 直接收 `&[u8]`（删 base64 参数）；`export_note_pdf` 整个移出。未使用的 `get_config`、`rename_folder` 可保留为普通函数。删 `app_quit`、`open_devtools`、`app_data_dir`（改为直接调 `paths::data_dir()`）。 |
| `markdown.rs` | 268 | 保留 `render()` 产出的 HTML/outline/`count_words` 供预览与状态栏；`joplin-resource://` / `joplin-note://` 的方案有两种落法（PoC 选一）：①继续用 HTML，交给 `TextView::html()` + `on_link_click` + `image_source`；②只保留 `render()` 的 outline/字数，预览改用 `TextView::markdown(body)`。 |
| `lib.rs` | 283 | Tauri `Builder`、插件、`invoke_handler` 列表、原生菜单、`app.on_menu_event` **全部作废**。`startup_log()` 和菜单项 id（`file_new_note`…）迁到 core / `menu.rs`。 |
| `print.rs` `print_macos.rs` `outline.rs` | 594 | **删除**（WebView2 `PrintToPdf` / WKWebView `createPDF` / lopdf 按命名目的地补书签），由新 PDF 管线替代，见 §3。 |
| `src-tauri/Cargo.toml` | 65 | 删 `tauri`、`tauri-plugin-*`、`webview2-com`、`windows`、`objc2-*`、`block2`、`lopdf`、`tauri-build`；`edition = "2021"` → `2024`，删 `rust-version = "1.85"`（上游无 MSRV 承诺，用本机 1.99.1 验证即可）；新增 `gpui-kit`、`gpui-kit-markdown-editor`、`rfd`/`open`/`arboard`/`image` 等。 |
| `build.rs` `tauri.conf.json` `capabilities/` `gen/` | — | Tauri 专属，对齐后删除；`icons/` 留给新打包用。 |

### 1.2 前端（`src/` 全部删除，按下表重写）

| 现有文件 | 行数 | GPUI 侧去向 | 要保留/移植的东西 |
|---|---|---|---|
| `App.tsx` | 1523 | `crates/joplin-gpui/src/app.rs` + `views/` | **所有状态机与竞态保护**：`saveChain` 串行写 + `dirty` 标记、`flushSave` 先落盘再切笔记、`openTicket` 丢弃过期读取、900ms 保存防抖、160ms 渲染防抖、220ms 搜索防抖、`startupSyncWanted` 一次性启动同步、定时自动同步、60s 时钟刷新、`beforeunload` 保存、`bootstrap` 失败页、空库引导页、`clearEditor`（进出回收站）、删除后的邻居选择、打开笔记 vs 回收站只读切换、所有 confirm/prompt 弹窗状态。建议拆成不依赖 GPUI 的 `AppModel`（可单测）+ 视图。 |
| `api.ts` | 98 | 删除 | 全部调用改直接调 `joplin_core` 函数；无 IPC、无 camelCase 映射。 |
| `types.ts` | 174 | 删除 | 结构体直接用 `joplin_core::model` 与 `sync` 里的类型。 |
| `attachments.ts` | 105 | `core::resources` | `create_resource_from_file`、magic-byte `sniff_mime`（已有 Rust 版）、`normalize_inline_images`（保存前把残留 `data:image` 转为 `:/id`，必须移植）。 |
| `resources.ts` | 50 | `gpui/src/resources.rs` | 图片缓存（id → 字节 → `ImageSource::Image`）；编辑器和 `TextView` 都通过 `image_source` 回调按需解析 `:/id`。 |
| `components/Sidebar.tsx` | 323 | `views/sidebar.rs` | 全部笔记+计数、笔记本树（`buildTree`/`flatten`、按 `zh-CN` 排序、折叠状态、缩进、计数）、回收站（计数+右键）、标签列表、底部同步按钮（左键立即同步/右键开设置）+ 单程滚动 ticker。**拖动笔记卡到笔记本移动**需用 GPUI 的 drag/drop 重做。排序：Rust 无 ICU 中文排序，需加 `pinyin` 之类的比较器或接受字典序差异。ticker 动画需自己实现或降级为截断文本。 |
| `components/NoteList.tsx` | 131 | `views/note_list.rs` | 搜索框（220ms 防抖、清除按钮、Ctrl+F 聚焦）、新建按钮（回收站禁用）、卡片列表（标题/摘要/时间/未完成待办标记）、回收站卡片（删除日期、只读、不可拖）、右键回调。卡片高度不一 → 用 `gpui_component::virtual_list` / `gpui::uniform_list`（固定高可）或 `List` 变高虚拟化。 |
| `components/ContextMenu.tsx` | 114 | `views/menus.rs` | 光标定位、贴边翻转、Esc/失焦/滚动关闭；用 `gpui_component::menu` 的弹出菜单或自绘 `anchored` 层。 |
| `components/SyncDialog.tsx` | 304 | `views/sync_dialog.rs` | URL/用户名/密码（掩码）/忽略证书校验/自动同步/间隔分钟表单；测试连接（测表单当前值）、保存、预演、立即同步；进度条、下载/上传/删除（远端/本地明细）/忽略/冲突/错误清单、数据目录；打开时读 `sync_get_config` + `data_dir`。用 `InputState`、`Checkbox`、`NumberInput`、`Dialog`。 |
| `components/NotePreview.tsx` | 117 | `views/trash_preview.rs` | 回收站只读预览 + 左侧目录；`TextView` 自带 `selectable`、`scrollable`、`image_source`、`on_link_click`、`table_actions`、`code_block_actions`、`reveal_range`；外链用 `open` crate。 |
| `components/PrintSheet.tsx` | 140 | 删除 | 逻辑并入新 PDF 管线（标题、文件夹、更新时间、标签、去掉与标题重复的首个 H1、标题书签）。 |
| `components/WysiwygEditor.tsx` | 804 | `editor/wysiwyg.rs` + `editor/roundtrip.rs` | 见 §2，这是风险最集中处。 |
| `components/MarkdownEditor.tsx` | 273 | `editor/source.rs` | 见 §2。 |
| `styles.css` | 897 | `theme.rs` | 色板、字号/行高/间距、字体（中文：Windows 微软雅黑 / macOS 苹方；等宽：Cascadia Mono/Consolas）、组件样式。GPUI 无 CSS、**无毛玻璃/backdrop blur**（现有大纲抽屉透明磨砂需改为半透明纯色）。 |
| `main.tsx` `index.html` `vite.config.ts` `tsconfig.json` `package.json` `package-lock.json` `public/` | — | 删除 | 不再需要 Node/Vite/WebView。 |

## 2. 编辑器层：GPUI 版能直接拿到什么、缺什么、要补什么

`gpui-kit-markdown-editor 0.7.0` 事实核对（读的是 crate 源码）：

- 有：块级模型（段落、标题 1-6、嵌套有序/无序/任务列表、引用、代码块+语言、表格（含增删行列/对齐/拖拽排序）、分割线、链接、粗/斜/删/行内代码）、跨块选择、IME、撤销重做、Markdown 粘贴、**输入规则**（`# `~`###### `、`- ` `* ` `+ ` `1. `、```` ```lang ````+Enter/空格、闭合定界符触发 `` `x` ``/`**x**`/`*x*`/`~~x~~`）、离屏块裁剪、`BlockEditorState::{new,with_source,set_source,source,set_readonly,set_selection,run,set_scroll_handle,set_editor_style,set_task_checked}`、事件 `Changed{revision,origin}` / `SelectionChanged` / `LinkClicked{url}` / `LinkHovered` / `EditLinkRequested` / **`PasteRequested{request,item}`（`ClipboardPolicy::Host` 下由宿主处理，`apply_paste(request, Option<&str>)` 回填）**、可选工具栏 `component::BlockEditor::toolbar(true)`（段落样式下拉、加粗/斜体/删除线/行内代码、引用、缩进、插入菜单）。
- 图片：行内原子节点；`BlockEditor::new(&state).image_source(|uri| ImageSource)`（基础版和 `component::BlockEditor` 都有）可自定义 URL → 图片；`ImagePolicy::Placeholder` 可禁止真实加载；**文档里的图片仍以 Markdown 图片语法保存**。
- 导出：`BlockEditorState::source()` 取 Markdown；模型可查 `document().leaves()` → `BlockRef::{id,kind,text}`。

必须补的（按严重度）：

| # | 缺口 | 现状 | 要做的改动 |
|---|---|---|---|
| E1 | **无损保护**（对应 `unsafeRoundTrip` / `readonlyNotice`） | 编辑器没有 round-trip 检查；已知局限：**空段落保存后消失、列表紧密度首次保存会变**；remark 换成另一套解析/序列化器，判定阈值必须重标定 | 新建 `editor/roundtrip.rs`：移植 YAML front matter、原始 HTML 检测（排除自动链接、转义 `\<`、`<br>` 占位）、`:/id` 集合比对、长度收缩阈值；每次 `Changed` 拿 `source()` 与加载值比对，命中则 `set_readonly(true)` + 顶部提示条（「切回源码」按钮保留）；还要处理保存前的规范化提示。空段落/列表紧密度若不改上游，会被判为「规范化」或必须拦截——**需拍板：fork 修复，还是接受提示/只读**。 |
| E2 | **反引号自动配对**（`backtickPairing` 约 420 行：开反引号立即补闭合并按代码片渲染、失焦/离焦折叠、空前导回车变围栏、退格删除空对） | 新编辑器只有「闭合定界符」输入规则，`InputRule` 不暴露构造（`RuleKind` 为 `pub(crate)`），无法外挂 | fork/打补丁改 `src/state.rs` 与 `src/input_rule.rs`；或砍掉该特性只保留 `` `x` `` 闭合规则。**需拍板**。 |
| E3 | **`:/id` 附件图片显示** | 文档里有图片节点，但解析器不认 Joplin 资源协议 | 新建 `resources.rs`：打开笔记时扫描 `:/<32hex>`，后台读 `resources/`（复用 core 的 `read_resource`）解码成 `Image`，`image_source` 回调命中缓存就返回 `ImageSource::Image`，未命中返回占位图并触发加载；加载完成 `cx.notify()`。 |
| E4 | **粘贴/拖入图片** | `PasteRequested` 可拦文本/富文本；截图/剪贴板图片需平台读取；文件拖放是另一条事件通道 | 在 `PasteRequested` 里检测 `item` 是否带图片（否则 `apply_paste(request, Some(text))` 原样走）；剪贴板图片用 `arboard 3.7` 读字节（GPUI 的 `ClipboardItem` 是否带图片先在 PoC 验证）；文件拖入用 GPUI 外部文件 drop（`ExternalPaths`）或窗口 drop 回调；拿到字节 → `core::create_resource` → 在光标处插入 `![](:/id)`（有 `PasteRequest` 用 `apply_paste`；文件 drop 没有 request，需用 `state.paste(ClipboardItem::new_string(...), false, cx)` 或补 API）。保存前再跑一遍 `normalize_inline_images` 兜底。 |
| E5 | **大纲跳转** | 无 `source_offset` 映射；但模型可枚举 `BlockKind::Heading{level}` 叶子并按文档顺序取第 N 个 | 在 `editor/wysiwyg.rs` 里实现「第 N 个标题」查找：`document().leaves().filter(Heading)` → `BlockPosition::new(block.id(), 0)` → `BlockSelection` + `set_selection` + `reveal_caret`（或滚动到其 bounds）；索引与 `markdown.rs` 的 `outline`（pulldown-cmark，按出现顺序含嵌套/blockquote 内标题）对照，需用真实笔记验证两者计数一致；不一致时退回按标题文本匹配。 |
| E6 | **斜杠菜单 `+`/`/` 块手柄、图片块（说明文字、比例 alt、上传按钮）、代码块「复制」按钮** | 新编辑器只有表格/代码块的悬停手柄与拖拽排序，没有斜杠菜单、没有图片块、代码块没有复制按钮 | 三选一：接受差异（用工具栏 + 快捷键 + 拖拽，代码复制用 Ctrl+C）；或 fork 编辑器加 UI。**需拍板**；`![caption](:/id)` 的 alt 仍能保留为 alt，但 `![1.00]` 比例写法不再由编辑器产生（`canonicalImageAlt` 保留在 round-trip 里）。 |
| E7 | **内链点击** | `LinkClicked{url}` 仅在 Ctrl/Cmd+点击时触发（旧 Crepe 是普通点击） | 应用层处理 `:/id` 内链 → `openNote(id)`；外链 `open::that`；UI 上要接受「Ctrl+点击」这个操作差异，或自己拦截点击。 |
| E8 | **样式与代码高亮** | `BlockEditorStyle` 只能设前景/弱前景/光标/选区/组字下划线；标题字号、段距、引用边线、代码块底色、语法配色走 gpui-kit 主题（syntect ~200 语言或 tree-sitter） | 在 `theme.rs` 里对齐现有 CSS 色板/GitHub 配色；不能细调的部分通过主题 token 或补丁；PoC 对照截图。 |
| E9 | 无障碍 | 编辑器只把一个多行文本 + 顶层块暴露给屏幕阅读器，嵌套项/表格单元格/行内角色不暴露 | 记录为已知差异，不在首版承诺。 |

源码模式（`editor/source.rs`）：

- 用 `gpui_component::input::Editor` + `EditorState::new(window, cx).language("markdown")`（tree-sitter 或 syntect 高亮），`soft_wrap` 默认开启，行号/滚动条由 `Editor` 提供。
- 大纲跳转：CodeMirror 原来用 Lezer 的 `headingOffsets(state)[index]`；新方案用 `pulldown_cmark::Parser::into_offset_iter()` 取第 N 个 Heading 的字节偏移 → 设选区并滚动（`editor/source.rs` 内实现）。
- 粘贴/拖入图片：CodeMirror 的 `insertFiles` 要重写为 GPUI 剪贴板/文件 drop 处理（同 E4）→ 插入 `![](:/id)`。
- 变更回传：订阅 `EditorState` 的变更事件 → `onDraftChange({body})`（与旧 `updateListener` 等价）；切笔记/切模式时整个 `EditorState` 重建（对应 React `key={note.id}`）。

## 3. PDF 导出：整条链路重做

- 删除：`print.rs`、`print_macos.rs`、`outline.rs`、`PrintSheet.tsx`、`lopdf` 依赖、`export_note_pdf` 命令、前端 `pdf-capture`/`printing` class 与 4s 等待逻辑。
- 新增 `crates/joplin-gpui/src/pdf/`：输入为落库后的笔记（`flush_save` 先写），由 core 渲染/取数据：
  - 文档内容：Markdown → 版式（标题/段落/列表/任务/引用/代码块+高亮/表格/图片 `:/id` 从 `resources/` 读/链接）。
  - 纸张：A4，边距沿用现有 20mm 上下 / 18mm 左右；标题、文件夹、更新时间、标签的页眉与现有 `PrintSheet` 一致；去掉与标题重复的首个 H1。
  - 中文字体：**必须嵌入并子集化**；Windows 上不要假设目标机器有某字体，建议打包 OFL 字体（思源黑体/Noto Sans SC），需检查字体许可证与产物体积。
  - 书签：由排版器的标题标签直接生成（不再走 WebView 命名目的地 + lopdf 反查）。
  - 选型：**推荐 Typst 0.15.1 进程内编译**（Markdown→Typst 标记 + 模板 + 自动书签；代价是二进制和编译时间增加，需要 PoC 量化 exe 体积）；低层备选 `krilla 0.8.2` / `printpdf 0.14.0` + 文本整形自建（工作量大很多，仅当 Typst 体积/保真不可接受时考虑）。
- 保存对话框：`rfd 0.18`（或 GPUI 自带 prompt）另存为 `.pdf`，默认文件名规则沿用现有清洗逻辑。

## 4. 平台集成与外壳

| 项 | 现在（Tauri） | GPUI 版要做的 |
|---|---|---|
| 原生菜单 | `lib.rs` 里 Tauri 菜单（文件/视图/工具/帮助，macOS 应用菜单），事件 `menu://action` | 用 GPUI `OsMenu` / `gpui_component::native_menu` 重建同一组动作 id：`file_new_note` `file_quit` `view_source` `view_wysiwyg` `tools_sync_now` `tools_sync_preview` `tools_sync_settings` `help_about`；macOS 应用菜单的 About/Quit 位置保持；Windows 若原生菜单栏不可用则退回 `app_menu_bar` 窗口内菜单栏（PoC 验证）。 |
| 单实例 | `tauri-plugin-single-instance` | 自己实现（如 `interprocess 2.4` 命名管道/套接字或文件锁），二次启动唤醒已运行窗口；日志格式沿用 `startup.log`。 |
| 文件对话框 | `tauri-plugin-dialog` `save()` | `rfd::FileDialog::new().add_filter("PDF 文档", &["pdf"]).set_file_name(...).save_file()`。 |
| 打开外链 | `tauri-plugin-opener` | `open 5.4` crate。 |
| 剪贴板 / 拖放 | 浏览器事件（`ClipboardEvent.dataTransfer`、`DragEvent`） | GPUI 的剪贴板 + `arboard`（图片）、GPUI 拖放（卡片拖到笔记本、文件拖入编辑器）。 |
| 快捷键 | `window.addEventListener("keydown")`：F12/Ctrl+Shift+I 开发者工具、Ctrl/Cmd+N/S/F/E，Ctrl+S=先保存再同步 | GPUI `KeyBinding` / `on_key_down` 按平台区分 Ctrl/Cmd；发布版无 DevTools（`inspector` feature 仅调试）；`E` 在回收站禁用。 |
| 窗口 | 1320×840，最小 940×600，居中，标题 `Joplin RS` | `WindowOptions` 同参数；图标用 `src-tauri/icons` 现有资源。 |
| 启动日志 / 数据目录 | `startup_log`、`paths.rs` | 保持不变；`JOPLIN_RS_DATA_DIR` 覆盖继续生效。 |
| 后台任务 | `spawn_blocking` + 事件 | GPUI 执行器（`cx.background_spawn` / 线程 + `mpsc` 回主线程）；`sync engine` 回调 → channel → 主线程更新 `SyncState`；进度合并规则（同阶段替换、保留最后 3 条）从 `App.tsx` 搬过来。 |

## 5. 收尾清理

- 删除：`src-tauri/` 的 Tauri 壳（保留 `icons/`）、`src/`、`index.html`、`vite.config.ts`、`tsconfig.json`、`package.json`、`package-lock.json`、`public/`、`.gitignore` 里 Node 相关部分。
- 构建脚本：`npm run build:app` / `build:installer` 换成 `cargo build --release -p joplin-gpui`（+ 打包脚本）；README 重写（架构、命令、内存数字需重新实测）。
- LICENSE：仓库目前**没有 LICENSE 文件**；GPUI / gpui-kit / gpui-component / markdown_editor 均为 Apache-2.0，Zed 的 GPL 编辑器代码不使用。需定项目许可证后再发版。
- 依赖/工具链：edition 2024；本机 rustc 1.99.1；建议在 CI 钉 rust-toolchain，因为 GPUI 不承诺 MSRV。

## 6. 建议实施顺序与验收门槛

1. **Phase 0 抽 core**：建 workspace，`joplin-core` 抽离 + 去掉 tauri；旧 Tauri 版改为 path 依赖继续可构建，跑现有单测。零风险、不阻塞。
2. **Phase 1 PoC（先证明风险）**：独立小 crate 起 GPUI 窗口，加载真实 `notes.sqlite`：读笔记、源码编辑（`EditorState` markdown 高亮）、`BlockEditor` 打开一篇 1 万字中文长笔记（表格/任务/代码块/`:/id` 图片）。
   验收：微软拼音/搜狗/微信输入法 + macOS 拼音 组字/选词/失焦/撤销；`:/id` 图片；内存、启动、exe 体积对比当前 308MB / 13.1MB / Tauri 版启动耗时。
3. **Phase 2 外壳**：Sidebar / NoteList / 标题栏与状态栏 / 保存链路 / 搜索 / 快捷键 / 菜单 / 单实例 / 上下文菜单 / 弹窗 / 同步对话框与进度（此时可先不含 WYSIWYG）。
4. **Phase 3 编辑器补齐**：round-trip 保护、反引号、图片粘贴拖放、大纲跳转、源码模式、回收站预览；对 E1/E2/E6 做出 fork 或接受降级的决定。用现有 `notes.sqlite` 的全部笔记跑 round-trip 回归（统计被标只读/规范化的笔记数）。
5. **Phase 4 PDF**：选型 PoC（先量 Typst 二进制的体积与中文字体效果），做版式 + 书签回归样例。
6. **Phase 5 打包与删除旧版**：Windows/macOS 构建、图标、签名；删 `src/`、`src-tauri/` 与 Node 工具链。

**需要你拍板的点**：(a) 项目 LICENSE；(b) 斜杠菜单/块手柄/图片块说明/代码块复制按钮是接受降级还是 fork 补齐；(c) 空段落与列表紧密度这两个上游已知局限是 fork 修还是 round-trip 拦截；(d) PDF 选 Typst 还是低层库；(e) 是否接受「内链需 Ctrl+点击」和「大纲面板不做磨砂」。

## 7. 实施状态（2026-12-30，按拍板结果）

已落地并有测试/实测验证：
- workspace 根 + `rust-toolchain.toml`（nightly）；`crates/joplin-core`（去 Tauri，35 单测通过）。
- `crates/joplin-markdown-editor`（fork 自 0.7.0，包名 `joplin-markdown-editor`，lib 名仍 `markdown_editor`）：
  - 空段落：块之间（后随非空内容）的空段落序列化为 `&nbsp;` 段落，导入时还原为空段落（尾随空段仍不落盘）。
  - 列表紧密度：导入时按源码空行判定 loose 并把该列表所有 item 的 spread 置 true，首次保存不再由松变紧。
  - 265 个单测通过（含新增 2 个回归）。
- `crates/joplin-gpui`：主题、资源图片缓存、源码/所见即所得双编辑器、三栏外壳、保存防抖、搜索、大纲、同步管线/对话框/进度吐司、回收站、PDF 导出。
  - PDF 走 Typst 0.15（`typst` + `typst-layout` + `typst-pdf`）：A4、页边距、页眉（标题·笔记本·时间）、页脚页码、标题自动书签、跳过与标题重复的首个 H1、表格/列表/引用/代码块/链接/`:/id` 图片，字体运行时读系统 msyh/simsun/simhei/consola；单测生成约 65KB PDF 并用 mutool 核对版式与书签。
  - debug exe 以 `JOPLIN_RS_DATA_DIR` 指向隔离数据副本实测启动：921 篇笔记加载正常、无 panic、工作集约 108MB。
- 编辑器交互补齐（已完成，272 单测）：
  - 斜杠菜单：段落输入 `/` 弹出（12 项：正文/H1–H3/无序/有序/任务/引用/代码/分隔线/表格/图片），关键字过滤、上下键选择、Enter/Tab 确认、Esc/点击外部关闭。
  - 通用块手柄：悬停顶层块左侧显示 `+`（在其后插入新段落）与 6 点拖拽手柄（点击选中块、拖动重排）；编辑区左侧留 72px。
  - 代码块悬停“复制”按钮（写系统剪贴板，1.4 秒“已复制”反馈）。
  - 图片块：说明行（alt 可点击编辑，经宿主弹窗回写）+ 上传/更换按钮（经宿主选图存为资源并替换 URL）；`![alt](:/id)` 往返保持。
  - 宿主事件接入：`InsertImageRequested`/`ImageCaptionRequested`/`ImageReplaceRequested`/`PasteRequested`（`ClipboardPolicy::Host`）/`EditLinkRequested`；剪贴板位图与图片文件存为 Joplin 资源后插入 `![](:/id)`，文本透传；Ctrl+K 链接编辑弹窗（留空移除）；`:/id` 内链点击打开笔记、外链交系统打开。
- round-trip 保护（`crates/joplin-gpui/src/roundtrip.rs`，移植自旧版 `WysiwygEditor.tsx`）：
  - 规则：YAML front matter；原始 HTML（先屏蔽代码块/行内代码，排除 `<br*>`、Markdown 自动链接、`\<转义>`，报告 1-based 行号）；`:/<32hex>` 集合必须一致；内容量（字母数字字符、剔除 URL 与反斜杠转义）收缩超过 `max(200, 25%)` 判为“部分内容”。内容量口径是对旧版字符长度口径的修正——旧口径会把表格对齐空白与 `[url](url)`→自动链接的缩短误判为丢失。
  - 命中即 `set_readonly(true)`，编辑器上方显示黄色横幅与「切到源码」按钮，状态栏显示“只读保护”；未命中但排版会被规范化时显示蓝色提示条。
  - 用真实库 921 篇扫描：只读锁定 15 篇（全部为原始 HTML，无“部分内容”误报），规范化提示 743 篇，完全一致 163 篇；扫描脚本为 `cargo test -p joplin-gpui scan_real_notes -- --ignored --nocapture`（用临时副本，不碰原库）。
  - 单测：`joplin-gpui` 9 个（round-trip 8 + PDF 1）+ 忽略的扫描 1 个。
- 反引号自动配对（第三轮，`crates/joplin-markdown-editor/src/state.rs`）：输入单个 `` ` `` 插入 `` `` `` 并把光标夹在中间并记录 `PendingTick`；输入闭合 `` ` `` 且中间非空时折叠为只带 code mark 的行内代码（独立撤销组，撤销恢复字面反引号）；空对再按 `` ` `` 扩为 ``` 围栏并吞掉多余反引号，随后空格/Enter 走既有代码块规则；空对 Backspace 一次删两 tick；光标离开（方向键/点击/失焦/Enter/粘贴）时 `sync_pending_tick` 自动把未闭合对折成行内代码或清除空对；IME 组合期间保持 pair 位置并随拼音/汉字更新；在已有行内代码内输入反引号作为字面量并保持 code mark；选中文本按 `` ` `` 直接包成行内代码。新增 5 个 `backtick_*` 测试并更新旧的 closing-first 用例（反引号改由配对接管，`*`/`**`/`~~` 保留 closing-first）；编辑器单测 277 通过。
- 平台件（第三轮）：
  - 菜单动作 `ViewSource`/`ViewWysiwyg`/`SyncNow`/`SyncPreview`/`SyncSettings`/`About` 接入 `AppView`；macOS 用 `cx.set_menus` 原生菜单，Windows/Linux 由 `gpui-component` 的 `AppMenuBar` 在窗口顶部渲染同一套菜单（读取 `GlobalState.app_menus`，文件/视图/工具/帮助四组，支持 Alt/F10 键操作与弹出子菜单）。
  - 单实例（`crates/joplin-gpui/src/single.rs`）：Windows 命名互斥量 `Local\joplin-rs-single-instance`，第二实例立即退出并 `FindWindowW("Joplin RS")` + `ShowWindow(SW_RESTORE)` + `SetForegroundWindow` 唤起已有窗口；实测第二实例 56ms 退出，进程数保持 1。
  - 窗口关闭保存收口：`window.on_window_should_close` 注册回调，关闭前调用 `flush_save`；菜单退出 `quit()` 同样先 `flush_save` 再 `cx.quit()`。
  - Windows 窗口/EXE 图标：`crates/joplin-gpui/assets/icon.ico`（来自旧 `src-tauri/icons/icon.ico`）+ `build.rs` 用 `embed-resource` 编译 `assets/icon.rc`（资源 ID 1，对应 gpui-fast-windows 的 `LoadImageW` 图标加载）。
  - 清理：删除旧 `src/`（React）、`src-tauri/`、`public/`、`index.html`、`package*.json`、`tsconfig*.json`、`vite.config.ts`、`node_modules/`、`dist/`；根 `Cargo.toml` 去掉 `exclude`；`.gitignore` 精简为 `/target/` 等；README 重写为 GPUI 版完整说明。旧文件仍可从 git 历史取回。
- 验证（第三轮）：`cargo test --workspace` 全绿（core 35、editor 277 + 文档测试 6、gpui 9 + 1 ignored）；debug 构建 921 篇笔记隔离启动冒烟正常（无 panic，约 114MB，响应正常，窗口标题 `Joplin RS`）；release 最终构建 `target/release/joplin-rs.exe` 为 52,292,608 字节（约 49.9 MiB，耗时 7m19s），隔离启动 921 篇、工作集约 103MB、无 panic、第二实例 30ms 退出且仅保留一个进程；单实例实测通过。
- 仍待人工实测：中文 IME（微软拼音/搜狗）长文输入手感、长文滚动帧率、对应用内菜单栏/横幅/弹窗做像素级视觉核对（无头环境无法截屏）。

## 8. 第四轮：与 Tauri 版的视觉差异收口（第 2、3 项）

以 `docs/screenshots/` 的同尺寸对比截图和 `git show HEAD:src/styles.css`（旧版 CSS）为基准，修复「2. 侧栏与笔记列表」「3. 编辑器正文」两大项；第 1 项「顶部与整体信息密度」不在本轮范围。

### 侧栏与笔记列表（`crates/joplin-gpui/src/ui.rs`、`theme.rs`）
- 侧栏 hover/active 色改为 `#2c313a` / `#2a3a57`；`side_row` 对齐 30px 高、`padding 6px 10px`、圆角 6、gap 7、13px；计数改 11px 纯文本（去掉胶囊）；section head 用 `side_section_head`（`padding 16px 10px 5px`、11px），文件夹 `paddingLeft = 12 + depth*14`，箭头宽 12 / 10px；标签行 `#` 图标；footer 与旧版一致（`#171c25`、上边框、ticker 10.5px/lh1.5）。
- 文件夹排序补 `zh_sort_key`：汉字用 `pinyin` crate 的带调拼音（`with_tone_num_end`）优先、其余按小写字符，与 Tauri `localeCompare(zh-CN)` 顺序一致（安雷、谙心私有云、暗物…Android、ASPM…）。
- 笔记列表宽 320px、head 56px、搜索框 27px（icon/clear/new-note 按钮绝对定位）、新建按钮固定文案「＋ 新建笔记」并启用禁用态 `opacity .45`；列表 `padding 8px`；卡片 `padding 10px 12px`、圆角 7、两行摘要（11.5px/lh1.55）、选中态白底 + `#c7d8f2` 边框 + 1px/4px 蓝阴影，回收站卡弱化字重与颜色；空态文案对齐。
- 编辑器 header 改 56px 两行布局：标题 23px/650 无边框输入，meta 11.5px baseline gap 6（回收站徽章、📖 笔记本、`·`、`更新于 …`），标签行与 36×21 自绘开关（knob 17px、on 位移 15px）；outline 开关移到正文左上角 28×28（有 round-trip 横幅时下移避开横幅）。
- 图标：`Segoe UI Emoji` / `Segoe MDL2 Assets` 的 PUA 字形在 GPUI 文本管线里渲染成方框，改为内联 SVG（tinted alpha mask）：`ICON_BOOK`（笔记本/回收站徽章用 `ICON_TRASH`），侧栏与 meta 共用 `meta_icon` / `nav_emoji`。

### 编辑器正文（`crates/joplin-gpui/src/syntax.rs` 新增，`crates/joplin-markdown-editor/src/chrome.rs`、`element.rs`）
- `TextViewDefaults::install` 注入 `markdown_text_style(&Theme)`：正文 16px/lh1.6 `#333`、字体栈 Segoe UI + Segoe UI Emoji + Microsoft YaHei；h1/h2/h3 在编辑器内 28/24/20px 且 h1、h2 带 `#eee` 下边框；`paragraph_gap = rems(0.8)`；链接 `#4183c4`、引用左边框 4px `#dfe2e5`、表格 `#dfe2e5` 边框 + `#f8f8f8` 表头、单元格 `padding 6px 13px`、行内代码 chip（`#f3f4f4` 底 + `#e7eaed` 边 + 圆角 3、14.4px）。
- 代码块：`StyleRefinement` 覆盖 padding/border/圆角/背景/13.5px/lh1.55，并设 `overflow.x = Scroll` 打开横向滚动；`syntax::highlight_code_block` 用 `two-face` + `syntect` 自建 One Dark 色表（`find_syntax` 别名、`semantic_name` scope 映射、逐行 `ParseState`/`ScopeStack`）作为全局 `with_code_block_highlighter`。
- 行号：最初用 `anchored_overlay` + div 列绘制，会把行号画到窗口坐标上并贯穿全文；改为在 `BlockEditorElement` 的绘制树里加 `canvas`（`paint_code_line_numbers`）：读 `frame.leaves` 的代码块叶子，按 `leaf.line_height()` 逐行 `shape_line().paint(... TextAlign::Right)`，只在 `visible_bounds` 内绘制，并在左侧 padding 画 `#f8f8f8` 遮挡横滚的代码。
- 复制按钮：新增 `hover_code`（`update_hover_block` 同时维护，readonly 也生效），按钮以 `frame.content.right()` / 叶子 bounds 推导代码块右上角、放在语言标签左侧，22px 高、46px 宽、12px/600、圆角 4，复制后 1.4s 绿色「已复制」；`copy_code_block` 保持原有剪贴板语义（有单测覆盖）。
- 正文容器：`padding 0 36px` + `max-width 860px` + `padding 20px 34px 120px`，与 Tauri `.ProseMirror` 一致；回收站只读预览同样套用。

### 验证
- `cargo build -p joplin-gpui --offline` 通过；`cargo test --workspace --offline` 全绿（core 35、gpui 9 + 1 ignored、editor 277 + 文档 6）。
- 以 `JOPLIN_RS_DATA_DIR` 指向 `%TEMP%\joplin-rs-verify` 的数据副本启动 debug exe（921 篇），把窗口调整为 2666×1751 物理像素，用 Python ctypes 截屏/点击逐项核对：侧栏拼音序与 footer、列表卡片两行摘要与选中蓝框、搜索框/新建按钮、标题与 meta/开关、h1/h2 下边框、行内代码 chip、引用 4px 左边框、代码块行号对齐/语法高亮/横滚、复制按钮与横幅下移后的 outline 开关、内联 SVG 图标不再显示方框。未改动真实 `%APPDATA%\joplin-rs`。
