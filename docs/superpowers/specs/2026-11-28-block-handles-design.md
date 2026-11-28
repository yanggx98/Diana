# 块把手（Block Handles）设计文档

状态：待实现。日期：2026-11-28。面向执行本设计的开发者或模型：请先通读 `AGENTS.md`，再读本文。

## 1. 目标

在 Live 模式下，鼠标移到一个块上，块左侧出现把手 `⋮⋮`：

1. **拖动**把手，把整块移到别处（一次撤销还原）。
2. **点击**把手，弹出菜单：上移、下移、复制、删除（以及可选的"转换为…"）。
3. 表格另有**行把手**和**列把手**，用来移动行和列（补上 AGENTS.md 里 "Not done: moving rows and columns"）。
4. 键盘等价操作：Alt+↑ / Alt+↓ 上移、下移光标所在的块。

所有界面文字（菜单项、提示）用**英文**，与现有界面一致。

### 非目标

跨笔记拖动、拖到侧边栏、多块同时选择拖动、Source 模式下的把手、把手的自定义图标、移动后的动画。

## 2. 硬性约束（来自 AGENTS.md）

- `diana-core` 不依赖 gpui；块的切分与移动是纯文本操作，必须能无界面单元测试。
- `diana-app/src/editor/` 只依赖 `gpui` 和 `diana-core`，**不得出现 gpui-kit / gpui-component 的字样**（有测试检查这一点）。颜色通过 `editor::Palette` 传入；把手用普通 quad / path 绘制，不用图标库。
- 菜单、对话框等放在 `workspace.rs`（与 `render_table_menu` 同一模式）。
- 缓冲区只有 `\n`；BOM 和 CRLF 在保存时才恢复，所以块逻辑不用处理 CRLF。
- 每次修改文本都走 `Document` 的编辑入口（`apply_edit`），保证一次操作是一个撤销步骤。
- 不加新依赖。不要 `unwrap()` / `expect()` 出现在用户数据路径上。
- 完成前：`cargo fmt --all`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace` 全部通过；无法在真实窗口验证的部分要明说。
- 更新 `AGENTS.md`（Planned layout、Architecture guidelines 里加一条 "Block handles"）。

## 3. 现有代码里要用到的东西

- `diana_core::markdown::parse(text) -> Vec<Span>`；`Span { kind, range, markers, cells, tokens }`，`SpanKind` 包括 `Heading(u8)`、`CodeBlock`、`FrontMatter`、`Task`、`ListItem { ordered, depth }`、`BlockQuote { depth }`、`Rule`、`TableRow`、`TableDelimiter`、`Image` 等。**普通段落没有 span**，所以段落必须靠"空行分隔"自己识别（见 4.1）。
- `diana_core::FormatEdit { range, replacement, selection }` 与 `Document::apply_edit`：所有文本编辑的统一形式。
- `diana_core::table_edit::{apply, TableOp, ColumnAlign}`：表格结构编辑，已能把整张表读成单元格再写回。行列移动在这里扩展。
- 编辑器里 `Editor::table_op`、`EditorEvent::TableMenu` / `take_table_menu`、`Workspace::render_table_menu`、`hovered_code` + `CodeBox` + `paint_copy_button`：新功能照着这几处的做法写（悬停状态、布局里记录矩形、绘制、发事件、工作区弹菜单）。
- `EditorLayout`（`editor/layout.rs`）有每行的 `LineLayout`、`code_boxes`、`image_at`；`BlockMetrics`（`editor/style.rs`）有 `indent_per_level`、`gutter_width` 等度量。

## 4. 设计

### 4.1 `diana-core`：新模块 `block_edit.rs`

在 `lib.rs` 里注册并导出。

```rust
/// A top-level block of the note as plain data.
pub struct Block {
    pub kind: BlockKind,
    /// Byte range of the block's text: first byte of its first line up to and including the
    /// newline of its last line (or the end of the text).
    pub range: Range<usize>,
}

pub enum BlockKind {
    Paragraph,
    Heading,
    CodeBlock,
    Quote,
    List,      // a whole list at the top level (all its items and nested items)
    Table,
    Rule,
    Image,     // a picture alone on its line
    FrontMatter, // listed but never movable
}

pub fn blocks(text: &str, spans: &[Span]) -> Vec<Block>;
```

**切分规则**

- 按行扫描。front matter（`SpanKind::FrontMatter`）单独成块，标记为不可移动，也不能被其他块移到它前面。
- 围栏代码块（`CodeBlock` span）整块，包含里面的空行。
- 表格：相邻的 `TableRow` / `TableDelimiter` 行为一块。
- 引用：`BlockQuote` span 的范围整块（里面的空行以 `>` 开头，是 span 的一部分）。
- 列表：连续的 `ListItem` / `Task` 行，加上它们的缩进续行，为**一个** `List` 块；中间的空行若后面仍是同一列表（下一个非空行是列表项或比列表缩进更深的续行）则不拆开。
- 标题、分隔线、独占一行的图片各自成块。
- 其余连续的非空行为 `Paragraph`。空行不属于任何块，它们是块之间的间隔。
- 列表内部的项也要能单独移动（同一列表里上下换位置，连同其子项）：提供第二个函数

```rust
/// Items of the list block at `block_index` (top-level items with their nested items).
pub fn list_items(text: &str, spans: &[Span], list: &Block) -> Vec<Range<usize>>;
```

  第一版允许只在**同一列表的同一层级**内移动列表项；拖到别的块位置时整个列表作为一块。如果时间不够，列表项移动放到第 5 步之后，不要为此阻塞前面的步骤。

**编辑函数**（全部返回 `Option<FormatEdit>`，不可操作时返回 `None`，`selection` 落在移动后的块首）

```rust
/// Move block `from` so that it ends up before block `to` (to == blocks.len() means the end).
pub fn move_block(text: &str, spans: &[Span], from: usize, to: usize) -> Option<FormatEdit>;
pub fn move_block_up(text: &str, spans: &[Span], caret: usize) -> Option<FormatEdit>;
pub fn move_block_down(text: &str, spans: &[Span], caret: usize) -> Option<FormatEdit>;
pub fn duplicate_block(text: &str, spans: &[Span], index: usize) -> Option<FormatEdit>;
pub fn delete_block(text: &str, spans: &[Span], index: usize) -> Option<FormatEdit>;
pub fn block_at(blocks: &[Block], offset: usize) -> Option<usize>;
```

细节：

- 块与块之间保留原有的空行数量：移动一个块时，把它连同"它前面的间隔"一起搬走比较容易出错，推荐做法是——先取出块文本（不含间隔），从原位置删除并折叠多余空行，再在目标位置插入，保证目标位置前后各有且只有一个空行（若原文件块间是紧挨着的如相邻的列表/标题，也统一成一个空行，**例外**：移动的结果不能让相邻两行原本不相连的文字变成同一段落）。
- 文本末尾：保证结果以单个 `\n` 结尾（若原文本以 `\n` 结尾）；最后一个块没有结尾换行时要补上。
- `from == to` 或 `to == from + 1`（实际位置不变）返回 `None`。
- 不能移动到 front matter 之前；front matter 本身不可移动、不可删除、不可复制。
- `FormatEdit.range` 取覆盖受影响区域的**最小**范围（不要整篇替换），这样撤销和光标位置更自然。`selection` 用 `Selection::caret(移动后块首)`。
- `duplicate_block`：在原块后插入副本（前面加一个空行），光标放到副本块首。
- `delete_block`：删掉块及其一侧的间隔，光标放到相邻块首；删除后文本为空也要合法。

**表格行列移动**：在 `table_edit.rs` 的 `TableOp` 中新增

```rust
MoveRow { from: usize, to: usize },     // row indexes in the body (header is row 0 and fixed)
MoveColumn { from: usize, to: usize },  // column indexes
```

规则：表头行不能移动，也不能把别的行移到表头之前；`to` 的含义同 `move_block`（"插到第 to 行之前"，`to == 行数` 表示末尾）；列移动时每一行的单元格和对齐信息一起移动；`from == to` 或位置不变返回 `None`。沿用现有"整张表读成单元格，再写回 `| a | b |` 形式"的实现，不要另写解析。

**`core` 测试**（用具体字符串断言，放在各自模块的 `#[cfg(test)]`）：

- 切分：段落/标题/代码块（含空行）/引用/列表（含嵌套、含中间空行）/表格/图片行/分隔线/front matter 混排；空文本；只有一个块；末尾没有换行。
- 移动：首尾块、相邻块、向前向后、`from == to` 无操作、移动后空行数量正确、不会把两段合并、不会移到 front matter 之前。
- 复制、删除：中间块、首块、末块、唯一的块。
- 表格：移动行（含"表头不动"）、移动列（对齐行同步）、非法参数返回 `None`。
- 撤销：对 `Document` 应用 `apply_edit` 后 `undo` 一次回到原文本（这个测试放在 `document.rs` 或 `block_edit.rs` 里，用现有测试写法）。

### 4.2 编辑器：布局、状态、绘制（`diana-app/src/editor/`）

**布局** (`layout.rs`)

- 新增 `pub struct BlockBox { pub index: usize, pub top: Pixels, pub bottom: Pixels, pub first: usize, pub last: usize }`（`first`/`last` 是 `EditorLayout::lines` 的行下标，与 `CodeBox` 相同），`EditorLayout::block_boxes: Vec<BlockBox>`，以及 `block_at(&self, y: Pixels) -> Option<&BlockBox>`、`drop_slot_at(&self, y: Pixels) -> usize`（返回最近的块边界序号，用于拖动落点）。
- 块序号必须与 `block_edit::blocks` 的顺序一致：布局里不要自己再切一遍。做法：`Editor` 在文本版本变化时缓存 `Vec<Block>`（和缓存 spans 的位置一起），布局构建时按 `Block.range` 把行归入块。
- 表格的行/列盒子：`TableBox { rows: Vec<(top, bottom)>, columns: Vec<(left, right)>, … }`，来自已有的列宽和行高信息（`layout.rs` 里有按整张表算出的列宽）。

**状态** (`mod.rs`)

- `hovered_block: Option<usize>`（与 `hovered_code` 同一处更新，约在 `mod.rs:1375` 的鼠标移动逻辑附近）。鼠标在左边距的把手区域或块内都算悬停该块。
- `block_drag: Option<BlockDrag { from: usize, slot: usize, start: Point<Pixels>, active: bool }>`：按下把手后记录，移动超过 4 px 才 `active`（否则松开算点击）。
- `Editor::move_block(from, to, cx)`、`duplicate_block(i, cx)`、`delete_block(i, cx)`、`move_block_by(delta, cx)`（Alt+↑/↓）：取 spans 与缓存的 blocks，调用 core，再 `self.edit(cx, |d, now| d.apply_edit(edit, now))`，和 `table_op` 同一模式。
- 事件：`EditorEvent::BlockMenu`，配 `Editor::take_block_menu() -> Option<(usize /*block*/, Point<Pixels>)>`；表格把手用 `EditorEvent::TableHandleMenu` + `take_table_handle_menu() -> Option<(TableHandle, Point<Pixels>)>`，`TableHandle::Row(usize) | Column(usize)`。（命名可调整，保持与现有 `TableMenu` 一致的取值方式。）
- 不显示把手的条件：Source 模式、有输入法组合、`doc` 为空、正在拖动选区（鼠标按下在文本里）。有跨块的选区时仍可显示。
- 键盘：新增 `actions!`：`MoveBlockUp` / `MoveBlockDown`，在 `main` 里统一注册键位 Alt+↑ / Alt+↓（沿用现有注册方式，注意 gpui 0.3 的 `KeyBinding::new` 取 `&'static str`）。光标不在任何块（空行）时无操作。

**鼠标处理** (`input.rs` / `mod.rs`)

- 左边距的把手热区：块首行左侧一个 18 × 行高的矩形，位于文本区之外，不遮挡列表序号（gutter）与任务复选框。需要给编辑器内容左侧留出把手位置：先读 `BlockMetrics` 与 `Editor` 现有的左内边距，若不足就加一个固定的 `handle_width`（约 20 px，写成 `BlockMetrics` 字段而不是魔数），并检查所有已有测试里依赖 x 坐标的断言。
- 鼠标按下：先判断是否在把手上（优先于选区拖选、图片双击、代码块复制按钮）。在把手上则不移动光标、不开始选区。
- 鼠标移动：`active` 后更新 `slot`，并在靠近滚动容器上下边缘（24 px 内）时请求自动滚动（用现有 `ScrollHandle`，每帧滚动一小段；用 `window.on_next_frame` 保持刷新）。
- 鼠标松开：`active` → 调用 `move_block(from, slot)`；未 `active` → 发 `BlockMenu` 事件。
- Esc：取消拖动（不改文本）。
- 失去焦点或文本在拖动中被外部改变（文件监视重载）：取消拖动。

**绘制** (`element.rs`)

- 悬停块的把手：2 列 × 3 行的小圆点，颜色 `Palette::handle`，悬停在把手上时用 `Palette::handle_hover`；用 `paint_quad`（圆角 quad）画点，不用图标库。参照 `paint_copy_button`。
- 拖动中：被拖的块淡化（盖一层 `Palette` 背景色 50% 的 quad 即可），落点画一条 2 px 的插入线，颜色 `Palette::drop_indicator`（可复用 `caret` 颜色，则不新增字段）。
- `Palette` 新增 `handle`、`handle_hover`（`workspace.rs` 的 `build_palette` 由主题的 `muted_foreground` 与 `foreground` 派生，亮暗都要看得清）。

**表格把手**

- 悬停在表格的单元格时，在表格左侧每行出现行把手（竖排三点），上方每列出现列把手（横排三点）；表头行没有行把手。
- 行把手、列把手都支持拖动（落点线横向/纵向）和点击（弹菜单，菜单项复用 `TableOp`：在上方/下方插入行、删除行；在左侧/右侧插入列、删除列、对齐）。
- 拖动结果调用 `Editor::table_op(TableOp::MoveRow / MoveColumn, cx)`，但这两个操作需要显式的 `from`/`to`，所以 `table_op` 照旧取光标所在表格即可（拖动开始时先把光标放进该表格的对应单元格，或给 `table_edit::apply` 增加按表格首行偏移指定表格的重载）。选后者更干净：`table_edit::apply_at(text, spans, table_start, op)`，`apply` 内部调用它。

### 4.3 工作区：菜单（`workspace.rs`）

- `block_menu: Option<(usize, Point<Pixels>)>`；`render_block_menu` 仿 `render_table_menu`（浮层、点击外部或 Esc 关闭、纳入"打开的浮层"判断，打开时编辑器不抢焦点逻辑与表格菜单一致）。
- 菜单项（英文）：
  - "Move up"、"Move down"：图标 `IconName::ArrowUp` / `ArrowDown`；第一个块没有 "Move up"、最后一个没有 "Move down"，置灰或不显示。
  - "Duplicate block"（`Copy`）、"Delete block"（`Trash`）。
  - 分隔线后可选："Turn into" 子项（Heading 1/2/3、Bulleted list、Numbered list、Task、Quote、Text），实现为对块首行加/换前缀的 `FormatEdit`，复用 `diana_core::slash` 里的命令逻辑；**第一版可不做**，在文档完成后单列为后续。
- 表格把手菜单：`render_table_handle_menu`，菜单项沿用现有表格菜单的英文文案：Insert row above / Insert row below / Delete row；Insert column left / Insert column right / Delete column；Align column left / center / right / No alignment。

## 5. 实施步骤（每步可单独验收并提交）

1. **core：块切分**。`block_edit::blocks` 与测试。验收：各种混排文本的切分断言通过。
2. **core：块操作**。`move_block`、`move_block_up/down`、`duplicate_block`、`delete_block` 与测试，含撤销一次还原。
3. **编辑器：把手显示与点击菜单**。`BlockBox` 布局、`hovered_block`、把手绘制、左边距、`BlockMenu` 事件、`render_block_menu`（上移/下移/复制/删除），键盘 Alt+↑/↓。验收：`#[gpui::test]` 覆盖 `Editor::move_block_by`、`duplicate_block`、`delete_block`、事件发出；真实窗口检查把手位置、悬停、菜单。
4. **拖动**。`block_drag`、插入线、自动滚动、Esc 取消。`#[gpui::test]` 里用 `Editor` 的方法直接模拟（设置 `block_drag` 后调用结束拖动的内部函数），鼠标本身在真实窗口检查。
5. **表格行列把手**。`TableOp::MoveRow` / `MoveColumn`（core 测试先行）、`apply_at`、行列把手绘制与拖动、`render_table_handle_menu`。
6. **收尾**。更新 `AGENTS.md`（把 "moving rows and columns" 从 Not done 中去掉并新增 "Block handles" 说明），`cargo fmt`、clippy、全部测试。
7. **（可选后续）** "转换为…" 子菜单、列表项在同层内移动。

## 6. 风险与注意

- **块边界必须与 `markdown::parse` 一致**。不要为列表、引用另写一套规则；有疑问时以 span 范围为准，段落以外的块都有 span。
- **列表**是最容易出错的部分：中间空行、嵌套缩进、有序列表编号（移动后不重新编号，保持原文，Markdown 渲染本来就会重排）。
- **鼠标冲突**：把手区域优先于选区拖选、图片双击放大（`enlarge_picture_at_local`）、代码块复制按钮（`copy_code_at`）。写清命中顺序并加测试覆盖能测的部分。
- **左边距变化会影响已有测试**里依赖 x 坐标的断言，改完要全部跑通。
- **自动保存**：移动后文本变化，走现有的 1 秒自动保存，无需额外处理；拖动过程中不要写盘。
- **图片/表格/代码块**的"露出源码"规则按行生效，块移动不应改变光标是否触及它们的判断：移动后光标放在块首，会触发正常的 reveal，这是预期行为。
- 无法用无界面测试覆盖的：真实鼠标拖动、绘制效果、自动滚动手感。完成时必须在真实窗口里检查并如实报告。

## 7. 完成标准

- Live 模式下任意块都能通过把手或 Alt+↑/↓ 移动、复制、删除，且一次 Ctrl+Z 还原。
- 表格行、列可以拖动换位，表头行不动。
- 所有新增界面文字是英文，与现有界面一致。
- `cargo fmt --all`、clippy（`-D warnings`）、`cargo test --workspace` 通过；`AGENTS.md` 已更新；报告里写明哪些部分只在代码层面验证、哪些在真实窗口里验证。
