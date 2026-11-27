# 斜杆菜单（输入 `/` 插入块）

日期：2026-11-27　状态：第 1–3 步已实现（core、编辑器、菜单与工作区）；第 4 步的手动检查（菜单位置、真实输入法、鼠标点选）待在运行的应用里做。与本文的差别：`EditorEvent::Slash` 不带内容（用 `Editor::slash()` 读）；列表项行（`- /`）目前只给行内命令；窗口失焦时菜单只是隐藏（编辑器失焦），状态不清除。

## 1. 范围

在编辑器里输入 `/` 弹出命令菜单，继续输入过滤，上下键选择，Enter/Tab 执行，Esc 或移开光标关闭。用来快速插入标题、列表、引用、代码块、表格、分隔线、图片、链接、emoji。

不做：自定义命令、插件命令、AI 命令；Source 模式下不弹（那里 `/` 就是 `/`）；文件里不留任何新语法（执行后只剩普通 Markdown，见 [markdown-format.md](../../markdown-format.md)）。

## 2. 触发规则（`diana-core`，纯函数，可无界面测试）

新文件 `diana-core/src/slash.rs`：

- `pub fn trigger(text: &str, caret: usize) -> Option<SlashTrigger>`，`SlashTrigger { start: usize, query: String }`（`start` 是 `/` 的字节位置）。
  - `/` 前面必须是行首或空白，这样 `a/b`、`https://x` 不触发。
  - `/` 到光标之间不能有空白；有空白就不再是命令（用户在写 "1 / 2 个"）。
  - 查询最长 20 个字符，超过即关闭。
  - 光标所在行不能在围栏代码块里，也不能在表格行里（用 `markdown::parse` 的块信息判断，和 `display_line_for` 同一套）。
- 菜单是**派生状态**：每次文本或光标变化都重新算 `trigger`，有结果就开、没有就关。不存"菜单是否打开"这种可能和文本不同步的状态；唯一例外是用户按 Esc 后在同一个 `start` 上保持关闭（记 `dismissed_at: Option<usize>`，`start` 变了或文本里的 `/` 没了才清掉）。
- 输入法组合中（`marked_range.is_some()`）不触发，也不关已开的菜单以外的东西。

## 3. 命令表（`diana-core`）

`SlashCommand { id, title, keywords: &[&str], action }`，`action` 是 `SlashAction::Edit(..)`（纯文本编辑）或 `SlashAction::EmojiPicker`（需要界面，由 app 处理）。

| 命令 | 插入内容（`/查询` 先删掉） | 光标 |
|---|---|---|
| 标题 1/2/3 | 当前行前加 `# `/`## `/`### `（已有标题前缀则替换） | 行内原位 |
| 无序列表 | `- ` | 其后 |
| 有序列表 | `1. ` | 其后 |
| 任务列表 | `- [ ] ` | 其后 |
| 引用 | `> ` | 其后 |
| 代码块 | ```` ```\n\n``` ```` | 中间空行；语言可接着在围栏后输入 |
| 表格 | 3 列 2 行：表头、`\| --- \|` 行、一行空单元格 | 第一个表头单元格 |
| 分隔线 | `---`，前后保证有空行 | 其后新行 |
| 图片 | `![]()` | 括号内 |
| 链接 | `[]()`，有选区时无，因为 `/` 触发时选区一定为空 | 方括号内 |
| Emoji | 不改文本，打开已有的 emoji 选择器 | — |

规则：

- 块级命令（标题、列表、引用、代码块、表格、分隔线）只在**行为空（除了 `/查询`）**或 `/` 前只有缩进时才出现在列表里；`/` 在句子中间时只提供行内命令（链接、图片、emoji）。
- 在列表项里触发块命令时沿用该行的缩进和 `> ` 前缀（复用 `list_edit` 对前缀的解析），代码块/表格内容也带上这个前缀，不然会跳出列表。
- 每个命令实现为 `fn apply(text, trigger, caret) -> FormatEdit`，直接复用 `format::FormatEdit`（范围、替换文本、编辑后选区）。整个命令是**一步撤销**：Ctrl+Z 回到只剩 `/查询` 之前的状态，再按一次才撤销输入的 `/`。
- 过滤：`filter(query) -> Vec<&SlashCommand>`，不分大小写，标题和关键词都匹配，前缀匹配排前，其次包含匹配，同级保持表中顺序；关键词含中文名（"标题"、"表格"、"代码"），英文名（"h1"、"table"、"code"、"todo"），这样中英文输入都能命中。空查询给出全部可用命令。
- 无命中时菜单直接收起（不显示"无结果"），`/` 保持为普通字符。

`format.rs` 现有 `Format` 没有有序列表，也没有引用；这两个作为 `slash` 的命令实现，不加进工具栏（工具栏本次不改）。

## 4. 编辑器（`diana-app/src/editor/`）

编辑器依赖规则不变：只依赖 `gpui` 和 `diana-core`，不碰组件库。编辑器只负责三件事：算触发、拦截按键、报告光标位置；菜单的样子在 `diana-app` 根目录。

- `Editor` 增加 `slash: Option<SlashTrigger>` 和 `dismissed_at`。在 `changed`、`moved` 里重算（光标移到 `/查询` 之外自然关闭）。Source 模式不算。
- 新事件：`EditorEvent::Slash(Option<SlashState>)`，`SlashState { query, anchor: Bounds<Pixels> }`，只在状态真的变化时发（和 `Changed` 区分，移动光标不应每次都发）。`anchor` 是 `/` 所在位置的窗口坐标，用 `layout.position_for_index(start)` 加 `last_bounds.origin`（`bounds_for_range` 里已有同样的换算）和滚动偏移。
- 菜单打开时，`Up`/`Down`/`Enter`/`Tab`/`Escape` 这几个动作的处理先看 `self.slash.is_some()`：改发 `EditorEvent::SlashKey(SlashKey::{Up, Down, Accept, Close})` 并**不**执行原来的光标移动、换行、缩进。其余按键（字符、Backspace、左右键）照常走，所以继续输入就是过滤，Backspace 删掉 `/` 菜单自动关。需要新增 `Escape` 动作和绑定（目前编辑器没有）；绑定放在 `editor` 的 key context 里，没有菜单时 Esc 什么都不做，也不吞掉（要让它冒泡给工作区，比如关闭查找栏）。
- 新方法 `Editor::run_slash(&mut self, id, cx)`：删 `/查询`、做命令的编辑，走现有 `edit`（一步撤销）；`EmojiPicker` 命令则只删 `/查询` 并回报给工作区去开选择器，选择后沿用 `Editor::insert_text`。

## 5. 菜单视图与工作区（`diana-app`）

- `slash_menu.rs`（新）：`SlashMenu` 视图，只接收 `set(query, items)`、`move_selection(±1)`，只发 `SlashMenuEvent::Picked(id)`。不抢焦点（焦点始终在编辑器，输入法和快捷键不受影响）；用 `h_flex`/`v_flex` 和主题 token 画：每行图标（`IconName`）、标题、右侧灰色提示（如 `#`、`-`、`>`）；最多显示 8 行，超出滚动，选中行跟着滚。鼠标 hover 高亮，点击选中，`on_mouse_down` 里阻止冒泡，避免编辑器因点击而失去光标。
- `workspace.rs` 订阅编辑器的 `Slash`/`SlashKey` 事件，仿 `find_bar` 的 `Option<OpenSlash { view, _sub }>` 做法：事件里创建或更新视图，`Close` 时置空。菜单渲染成 `absolute` 浮层，位置在 `anchor` 下方；靠近窗口底部时翻到上方，靠近右边缘时左移（用窗口尺寸和菜单固定宽度 280 px、高度按行数算）。不遮罩、不 `occlude` 整个窗口（和 emoji 选择器的全屏遮罩不同），只让菜单自己拦鼠标。
- `overlay_open()` 要把菜单算进去吗：**不算**。菜单打开时滚轮仍应该滚动笔记（菜单会跟着 `anchor` 变，滚到屏幕外时关闭）。
- 笔记切换、窗口失焦、保存冲突弹窗出现时关闭菜单。

## 6. 测试

`diana-core`（`slash.rs` 里单元测试，主体）：

- `trigger`：行首、缩进后、列表项里、句中（有空格前缀）触发；`a/b`、`http://`、围栏代码里、表格行里、`/` 后有空格、超长查询不触发。
- `filter`：中英文关键词、前缀优先、空查询全部、句中只给行内命令。
- 每个命令的 `apply`：结果文本和选区逐个断言，含"在列表项里的缩进"、"在引用里的前缀"、"已有标题前缀被替换"、文档末尾无换行、CRLF 文件（缓冲区只有 `\n`，不用特殊处理，但加一条回归）。
- 撤销：一次命令后 `undo` 恢复到 `/查询` 状态。

`diana-app`（`#[gpui::test]`）：

- 编辑器里输入 `/h` 发出 `Slash(Some(..))`，移开光标发 `Slash(None)`；Esc 后同一 `/` 不再弹出。
- 菜单打开时 Up/Down/Enter 不动光标、不换行，改发 `SlashKey`；菜单关闭后行为恢复。
- 工作区：选择"表格"后文本正确、菜单关闭、焦点仍在编辑器；选择"Emoji"后选择器打开。
- 输入法组合中不触发（`replace_and_mark_text_in_range` 路径）。

不能由测试覆盖、要运行应用手动检查：菜单位置（含翻到上方/靠右）、滚动时跟随、真实输入法下输入 `/`、鼠标点选。这些在交付时明确说明未验证的部分。

## 7. 实施顺序（每步可单独提交、`cargo clippy -D warnings` 与测试通过）

1. `diana-core/src/slash.rs`：`trigger`、命令表、`filter`、`apply` 及全部单元测试，`lib.rs` 导出。无界面改动。
2. 编辑器：触发状态、`EditorEvent::Slash/SlashKey`、按键拦截、`Escape` 动作、`run_slash`；对应 gpui 测试。
3. `slash_menu.rs` + 工作区接线 + 定位；Emoji 命令接选择器。
4. 手动检查（运行应用），修定位和焦点问题；更新 `AGENTS.md`（新增 "Slash menu" 一条：触发规则在 `diana_core::slash`、菜单是派生状态、编辑器只发事件）和本文状态。

## 8. 待你确认的几点

- 命令范围是否够：要不要加"日期（插入今天）"、"粗体/斜体"这类行内格式？（建议先不加，工具栏和快捷键已有。）
- 代码块和表格的默认形状：表格 3 列 × 1 行数据，代码块不带语言，是否合适？
- Tab 是否也接受选择（建议是，Enter 和 Tab 都接受，菜单打开时 Tab 不再缩进）。
- 中文输入法下，`/` 常被打成全角 `、` 或 `／`：本期只认半角 `/`，是否要把 `、` 之类也当触发？（建议不要，容易误触发。）
