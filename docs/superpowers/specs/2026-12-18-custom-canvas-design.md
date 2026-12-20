# Diana 自定义画板（Custom Canvas）设计文档

- **日期**：2026-12-18
- **状态**：Phase 1、Phase 2 与 Phase 3 均已实现并通过自动化测试（待真机窗口手工验证）。
- **涉及模块**：
  - `crates/diana-core/src/canvas/`（零 UI 依赖：数据模型、几何与吸附/对齐/分布/分组、历史栈、SVG 编解码与安全校验）
  - `crates/diana-core/src/slash.rs`、`crates/diana-core/src/attachment.rs`
  - `crates/diana-app/src/canvas/`（GPUI 原生画板视图）
  - `crates/diana-app/src/config.rs`、`crates/diana-app/src/settings/`（`canvas_stroke_feel` 线条质感与 `canvas_frame_style` 笔记嵌图边框风格配置项）
  - `crates/diana-app/src/workspace/overlays.rs`、`crates/diana-app/src/workspace/canvas.rs`
  - `crates/diana-app/src/editor/`（最小接口扩展：单图缓存刷新、可编辑画板事件与透明画板 SVG 的主题卡片底板）
  - `crates/diana-app/locales/{en,zh-CN}.toml`

---

## 1. 设计目标与硬性约束

### 1.1 产品定位

为 Diana 提供一个**面向笔记配图的原生矢量画板**（Excalidraw / 轻量绘图白板风格），补齐当前 Markdown 编辑器在可视化自由绘制与草图表达上的空白：

- 在写笔记时随时呼出画板，快速绘制流程图、架构草图、思维示意图或随手涂鸦；
- 保存后以标准图片嵌入正文，并支持随时**无损二次编辑**；
- 独立于未来的「笔记卡片桌面（Obsidian Canvas 风格）」，两者边界清晰，互不冲突。

### 1.2 硬性约束（遵循 `AGENTS.md` 与 `docs/markdown-format.md`）

1. **纯 Markdown、零专有语法**：笔记正文只写标准 `![alt](assets/...)`，在 GitHub、Obsidian、浏览器及任意 Markdown 工具中均可无损高清展示。
2. **文件即唯一真相**：不依赖额外数据库或 sidecar 双文件，画板场景数据与可渲染图形保存在同一 `.svg` 文件内。
3. **核心与 UI 彻底解耦**：
   - `diana-core::canvas` 严禁依赖 `gpui`，承载数据结构、几何运算、命中测试、笔触抽稀平滑、撤销重做、SVG 编解码与安全校验，可完整 headless 单元测试。
   - `diana-app/src/editor/` 严禁引入 `gpui-kit` / `gpui-component`；编辑器仅发出事件，画板视图独立放在 `diana-app/src/canvas/`。
4. **保存安全与无破坏**：所有文件写入均使用临时文件 + 原子重命名；二次编辑覆盖原文件前执行哈希比对，避免静默覆盖外部改动。
5. **不引入重型外部依赖**：画布渲染完全基于 GPUI 0.3 原生 `canvas`、`PathBuilder`、`paint_quad` 与文本系统；导出 PNG 复用现有 `SvgRenderer` 与 `image` crate。

---

## 2. 存储格式与读写规范

### 2.1 文件路径与笔记引用

- **存储目录**：沿用 `diana_core::attachment::ASSETS_FOLDER`，存放在当前笔记同级 `assets/` 文件夹下（不存在时自动创建，且必须在 vault 内部）。
- **命名规则**：`Drawing YYYYMMDD-HHMMSS.svg`（本地时间）；若重名依次追加 ` 2`、` 3`……永不覆盖已有文件。
- **Markdown 引用**：
  ```markdown
  ![](assets/Drawing%2020261218-105000.svg)
  ```
  - 遵循 `attachment::encode_link` 转义规则；
  - 重命名或移动笔记/文件夹时，复用现有链接改写逻辑自动更新路径，无需特判。

### 2.2 单文件可编辑 SVG 规范

导出文件是合法、自包含的 SVG 1.1 文档，同时在 `<metadata>` 中嵌入 Diana 场景 JSON：

```xml
<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 640 420" width="640" height="420">
  <metadata id="diana-canvas-v1">
    <![CDATA[{"version":1,"background":"transparent","elements":[...]}]]>
  </metadata>
  <!-- 标准矢量图元：<path>、<rect>、<ellipse>、<polygon>、<line>、<text> -->
</svg>
```

**关键规则**：
1. **自动裁剪视口**：导出时计算全部可见图元的合并包围盒（AABB），四周加统一内边距（如 `24 px`）作为 `viewBox`，避免大片无意义空白。
2. **往返无损**：Diana 打开该 SVG 时解析 `id="diana-canvas-v1"` 的 `<metadata>`，校验版本与字段后完整还原 `CanvasDoc`；无法识别的未知字段在未来版本间保持向后兼容，损坏或不含元数据的普通 SVG 只当作普通图片，不进入画板编辑。
3. **安全与资源上限**：
   - 拒绝包含 `<script>`、`<foreignObject>`、`<feImage>` 以及外链/非内联 `<image>` 的异常 SVG；仅放行严格限定为内联 `data:image/(png|jpeg|webp);base64,...` 的 `<image>`（用于画板内截图/图片批注），禁止 SVG-in-SVG 或外部 URL/文件路径引用；
   - 限制单画板 SVG 体积（`<= 8 MiB`）、单张内嵌图片 Base64 上限（`<= 4 MiB`）与图元/采样点总数上限，防止恶意或超大文件卡死 UI。
4. **亮暗主题语义色板**：
   - 颜色以语义枚举为主（如 `Ink` 默认前景色 + 固定调色板色名 `Gray / Red / Orange / Yellow / Green / Teal / Blue / Purple / Pink`），同时允许显式 Hex 色值扩展；
   - 导出 SVG 时默认按清晰可读的浅色（或用户选定背景）输出具体色值，保证外部工具可见；Diana 内部画板与预览根据当前亮/暗主题动态映射语义色板。

---

## 3. 交互入口与工作流

### 3.1 新建画板
- **Slash 菜单**：输入 `/draw`、`/canvas`、`/board`、`/画板`、`/涂鸦`，触发 `SlashAction::Drawing`（类似 `SlashAction::Attachment` / `Emoji`，移除 `/query` 后由 `Workspace` 在下一帧打开画板浮层）。
- **工具栏 / 编辑器右键菜单**：提供「插入画板」入口。
- **打开条件**：必须在已打开笔记的状态下新建（否则在状态栏提示先打开一篇笔记，与附件上传一致）。

### 3.2 浮层编辑与保存回流
- 画板作为模态浮层挂载在 `Workspace` 的 `OverlayState` 中（纳入 `is_covering()`），默认大尺寸居中浮层，支持一键切换全屏/窗口铺满。
- **新建保存（`Ctrl+S` 或「保存并插入」）**：
  1. 在后台线程序列化 SVG 并原子写入 `assets/Drawing ....svg`；
  2. 回到 UI 线程校验当前编辑器会话仍为原笔记，调用 `Editor::insert_attachments` 在光标处插入 Markdown 图片并关闭浮层。
- **未保存保护**：若存在未保存修改，按 `Esc`、点击遮罩或点击关闭时弹出二次确认（保存 / 放弃 / 取消），防止误丢手绘内容。

### 3.3 二次编辑与原位刷新
- **识别方式**：在笔记加载本地 `.svg` 图片时（或在后台轻量探测 `<metadata id="diana-canvas-v1">`），标记该图片是否属于可编辑画板。
- **触发入口**：
  - 悬停在可编辑画板图片上时，右上角显示轻量悬浮操作按钮「编辑画板」；
  - 图片右键菜单同时提供「编辑画板」与「灯箱放大查看」（双击仍保持打开灯箱，或待 UI 细化时最终敲定）。
- **覆写与刷新**：
  - 打开画板时记录磁盘原文件哈希；
  - 保存时执行 `write_checked` 风格哈希校验（若磁盘已被外部修改则提示冲突，不静默覆盖）；
  - 写入成功后，通知 `Editor` 精确失效该路径在 `ImageStore` 中的缓存并重新解码渲染，**笔记 `.md` 文件本身无需任何改动**。

### 3.4 快捷导出
- 画板内提供「复制为 PNG」（调用 `SvgRenderer` 按适当倍率光栅化并编码 PNG 写入系统剪贴板），方便直接粘贴到聊天软件或外部文档。

---

## 4. 核心数据模型与分阶段规划

### 4.1 `diana-core::canvas` 核心数据结构草案

```rust
pub struct CanvasDoc {
    pub version: u32,
    pub background: CanvasBackground, // Transparent | Theme | Light | Dark
    pub stroke_feel: StrokeFeel,      // Crisp | Sketch（新建时取设置项默认值）
    pub elements: Vec<CanvasElement>, // 按绘制 z-order 排列
}

pub struct CanvasElement {
    pub id: u64,
    pub kind: ElementKind,
    pub style: ElementStyle,
    /// 可选图形内居中文字（仅 Rect / Ellipse / Diamond 使用，向后兼容旧版 JSON）。
    pub label: Option<String>,
    /// 可选分组 ID（Group / Ungroup，选中任一成员即选中整组）。
    pub group_id: Option<u64>,
}

pub enum ElementKind {
    Freehand { points: Vec<Vec2> },
    /// 荧光笔宽幅半透明方头笔触（线宽倍率 6×，不透明度 0.32）。
    Highlighter { points: Vec<Vec2> },
    Rect { origin: Vec2, size: Vec2, radius: CornerRadius }, // Sharp(0) | Small(4) | Medium(8) | Large(14)
    Ellipse { origin: Vec2, size: Vec2 },
    Diamond { origin: Vec2, size: Vec2 },
    /// 统一表达纯直线与单/双向箭头（支持起止端点磁吸绑定至图形边缘/顶点并动态跟随）。
    Connector {
        start: Vec2,
        end: Vec2,
        start_head: ArrowHead, // None | OpenV | SolidTriangle | Stealth
        end_head: ArrowHead,
        start_binding: Option<ConnectorBinding>,
        end_binding: Option<ConnectorBinding>,
    },
    Text { origin: Vec2, content: String, font_size: f32, align: TextAlign },
    /// 粘贴或拖入的本地截图/位图批注（安全内联 data:image/(png|jpeg|webp);base64,...）。
    Image { origin: Vec2, size: Vec2, mime: String, data_base64: String },
    /// 空间白板笔记引用卡片（相对路径存储，随笔记重命名自动重写，实时刷新 Markdown 摘要预览）。
    NoteCard { origin: Vec2, size: Vec2, note_path: String, title: String, excerpt: String },
    /// 自由多行文本卡片（双击原地编辑标题与多行正文，支持语义色与磁吸连线）。
    TextCard { origin: Vec2, size: Vec2, title: String, body: String },
}

pub struct ElementStyle {
    pub stroke: CanvasColor,       // 8 色语义文档调色板 + 可选自定义色
    pub fill: FillStyle,           // None | Tint | Card | Hatch | CrossHatch | Dots | Solid | Zigzag | Marker
    pub stroke_width: StrokeWidth, // Thin(1.5) | Medium(2.2) | Bold(4.0)
    pub stroke_style: StrokeStyle, // Solid | Dashed(6.0, 4.5)
    pub opacity: f32,              // 0.0..=1.0
}
```

### 4.2 Phase 1（首期 MVP，范围已确认）

1. **无限画布视口**：
   - 平移：中键拖拽 / `Space + 左键拖拽` / 抓手工具（`H`）；
   - 缩放：`Ctrl + 滚轮`（以指针为中心，范围 `25% ~ 400%`）、工具栏缩放按钮、一键居中适应内容（`Ctrl+0` / `Shift+1`）；
   - 背景辅助：点阵 / 网格 / 空白切换。
2. **核心工具集**：
   - 选择（`V` / `1`）：单击选中、拖拽平移、空白处框选多选、8 控点缩放、`Delete/Backspace` 删除；
   - 自由画笔（`P` / `2`）：距离过滤采样 + Douglas-Peucker 抽稀 + 平滑曲线拟合；
   - 矩形（`R` / `3`）、椭圆（`O` / `4`）、菱形（`D` / `5`）：拖拽生成，`Shift` 锁定正图形；
   - 直线（`L` / `6`）、箭头（`A` / `7`）：拖拽生成，`Shift` 锁定 45° 增量角度；
   - 文字（`T` / `8`）：单击画布弹出临时浮动输入框（复用 `gpui-kit` `InputState`，支持中文 IME），确认后生成矢量 `Text` 图元，双击已有文本可重新编辑；
   - 橡皮擦（`E` / `9`）：点击或按住划过整笔擦除命中图元。
3. **样式与图层控制**：
   - 8 色语义文档调色板（支持亮暗主题自动适配）；
   - 9 种填充样式（纯描边 / 柔和半透明 / 不透明卡片底 / 单向斜线 / 交叉排线 / 细点阵纹理 / 实心强调 / 之字连笔涂鸦 / 马克笔轻刷）；
   - 4 档矩形圆角（`0 / 4 / 8 / 14 px`）、纯平面无阴影；
   - 3 档线宽（`1.5 / 2.2 / 4.0 px`）、实线与虚线（`6 / 4.5`）、透明度；
   - 4 种连线端点（无箭头 / 开放 V 型 / 实心三角 / 燕尾箭头），起点与终点独立可选；
   - 线条质感（`规整精准` / `微手绘抖动`）作为全局配置项写入 `config.toml` 并在「设置」中切换；
   - 图层置顶 / 置底（Bring to front / Send to back）；
   - 完整撤销 / 重做（`Ctrl+Z` / `Ctrl+Shift+Z` / `Ctrl+Y`）。
4. **笔记闭环与国际化**：
   - Slash / 工具栏新建、保存插入、可编辑 SVG 识别与二次编辑原位刷新、复制为 PNG；
   - 中英双语文案（`en.toml` & `zh-CN.toml`）。

### 4.3 Phase 2（效率增强，已完成）

- **图形内居中文字**：双击矩形 / 椭圆 / 菱形（或单选后按 `Enter`）打开中文 IME 居中输入框，自动居中渲染于图形内并导出至 SVG（`FillStyle::Solid` 自动切换高对比反色文字）；
- **网格吸附与智能参考线**：默认开启 `20 px` 网格吸附（工具栏可一键开关，按住 `Alt` 临时关闭）；拖拽图元时自动吸附其他图元左/中/右与顶/中/底边线，显示玫红色智能对齐参考线；
- **箭头端点磁吸与动态跟随**：绘制或拖拽连线端点时自动吸附图形四边与角点（及菱形四顶点），移动或缩放图形时绑定连线自动跟随，删除目标图形时安全解绑；
- **分组、复制粘贴与对齐分布**：
  - 成组 / 拆组（`Ctrl+G` / `Ctrl+Shift+G` 与工具栏按钮），单击/框选任一成员自动选中整组；
  - 复制 / 粘贴 / 快速复制（`Ctrl+C` / `Ctrl+V` / `Ctrl+D`），按 `20 px` 步进偏移，自动重映射图元 ID、组内连线绑定与分组 ID；
  - 6 向对齐（左/水平居中/右/顶/垂直居中/底）与水平/垂直等距分布（样式浮窗提供按钮）；
- **荧光笔工具（`M` / `0`）**：宽幅半透明方头笔触（`6×` 线宽、`0.32` 透明度、`square` 笔头 + `bevel` 转角），未选中图元且当前为默认墨色时自动切换为琥珀黄，适合截图与架构图标注；
- **截图 / 本地图片粘贴与拖入批注**：画板内 `Ctrl+V` 优先粘贴系统剪贴板截图或复制的图片文件，或直接将 PNG/JPEG/WebP/BMP/GIF 文件拖入画布，安全内联为 Base64 `<image>` 图元，支持缩放、移动、与荧光笔/箭头/文字同层批注并完整导出单文件 SVG。

### 4.4 Phase 3（独立白板与融合空间画布，已完成）

- **独立 `.svg` 白板文件管理**：沿用单文件可编辑 SVG 规范（`<metadata id="diana-canvas-v1">`），存放在普通笔记目录中（自动排除 `assets/` 内嵌配图与不含元数据的普通 SVG）；侧边栏顶部与文件夹右键菜单支持「新建画板」，文件树以独立图标与 `.md` 笔记同级展示，支持重命名、拖拽移动、移入回收站、图标设置与外部改动监听；
- **主内容区嵌入式打开与自动保存**：点击侧边栏白板直接在右侧主区域铺满打开（`CanvasHostMode::Embedded`），复用 `NoteSession` 与 `Vault::write_checked`（1 s 防抖自动保存、切笔记/关闭前自动落盘、冲突弹窗、支持极简聚焦模式与 `Ctrl +/-/0` 画布缩放）；
- **融合空间卡片**：
  - **笔记卡片（`NoteCard`）**：支持从侧边栏直接拖拽 `.md` 笔记到白板，或通过顶部工具栏搜索插入器（`N`）放置；实时渲染笔记标题与 Markdown 摘要预览，点击右上角 `↗` / 双击 / 选中按 `Enter` 直接跳转打开原笔记；重命名或移动 `.md` 笔记/文件夹/白板时自动重写卡片相对路径并更新标题；
  - **文本卡片（`TextCard`，`C`）**：支持自由标题 + 多行正文（双击原地多行编辑），支持 8 色语义卡片配色；
  - 两类卡片均原生支持磁吸边缘/顶点连线（拖动或缩放卡片时连线自动跟随）、分组、复制、对齐分布、智能参考线与标准独立 SVG 卡片导出。

---

## 5. 架构拆分与模块边界

```text
crates/diana-core/src/
└── canvas/
    ├── mod.rs          # CanvasDoc / CanvasElement / ElementStyle / 错误类型
    ├── geometry.rs     # AABB、命中测试、框选判定、缩放变换、Douglas-Peucker 抽稀与平滑
    ├── history.rs      # 撤销/重做栈与合并策略
    └── svg.rs          # SVG 渲染导出、metadata 编解码与安全校验

crates/diana-app/src/
├── canvas/
│   ├── mod.rs          # CanvasView Entity、视口与工具状态、CanvasEvent::{Saved, Closed}
│   ├── render.rs       # GPUI canvas 元素绘制（网格、图元、选区控点、框选框、橡皮轨迹）
│   ├── interaction.rs  # 鼠标/滚轮/键盘状态机与临时文字输入框同步
│   └── toolbar.rs      # 顶部工具栏、样式面板、底部视口栏与保存操作区
└── workspace/
    ├── overlays.rs     # OverlayState::canvas
    └── canvas.rs       # 生命周期管理、后台原子写入、编辑器图片缓存失效与插入
```

**对 `editor/` 的边界要求**：
- `Editor` 只新增轻量的单图缓存失效方法（如 `invalidate_image(&mut self, source: &str)`）与可编辑画板入口事件（如 `EditorEvent::EditDrawing` + `take_edit_drawing()`）；
- 悬停按钮绘制继续遵守无图标库原则（`paint_quad` + `PathBuilder`），确保 `editor/tests.rs` 依赖检查零违规。

---

## 6. UI 风格与布局规范（已定稿）

### 6.1 浮层容器与空间形态

- **默认形态**：大尺寸居中圆角卡片，占应用窗口约 `90%`（四周留白约 `22–28 px`），底衬半透明暗色遮罩（亮色 `rgba(15, 23, 42, 0.34)` / 暗色 `rgba(0, 0, 0, 0.56)`），保留“身处当前笔记”的空间锚定感；圆角 `12 px`，`1 px` `theme.border` 描边。
- **一键全屏**：右上角操作胶囊提供全窗口铺满切换按钮（全屏时外边距与圆角归零），满足复杂大图绘制需求。

### 6.2 界面布局：方案 3 · 极简聚焦风

画布四边全通透，零常驻侧边栏，所有控件以轻量半透明胶囊（`bg = popover/94%`、`1 px border`、轻阴影、`10 px` 圆角）贴边悬浮：

1. **顶部居中 · 极简工具胶囊**：
   - 工具图标顺序：`选择 (V/1)`、`抓手 (H)` `|` `画笔 (P/2)`、`荧光笔 (M/0)`、`矩形 (R/3)`、`椭圆 (O/4)`、`菱形 (D/5)`、`直线 (L/6)`、`箭头 (A/7)`、`文字 (T/8)`、`橡皮 (E/9)` `|` `网格吸附开关`、`样式触发按钮`（带当前描边色圆点）。
   - 点击「样式」按钮在工具栏正下方按需弹出完整样式浮窗（描边色、9 种填充、圆角、线宽、线型、起止箭头、透明度、网格背景切换、6 向对齐与等距分布、成组/拆组、快速复制、图层置顶/置底与删除）；点击画布空白或按 `Esc` 收起。
2. **顶部右侧 · 操作胶囊**：
   - 复制 PNG、全屏切换、「保存」（`primary` 主按钮）、关闭（`×`）；若有未保存改动，保存旁显示细微琥珀色圆点提示。
3. **图元上方 · 上下文悬浮迷你样式条**：
   - 当画布中选中单个或多个图元时，在选区包围盒上方（靠近顶部边缘时自动翻到下方）浮出紧凑横向样式条：快捷色点 + 填充切换 + 线宽/圆角或起止箭头快捷切换 + 图层置顶/置底 + 删除。
4. **左下角 · 视口微胶囊**：
   - 撤销 / 重做按钮 + 当前缩放比例（点击可重置 `100%` 或「适应内容」）。

### 6.3 画布视觉与全局配置

- **克制文档风（shadcn / Notion 感）**：画布底色直接复用 Diana 当前主题 `theme.background`，默认极淡点阵（间距 `20 px`，半径 `1 px`，`foreground` 约 `14%–16%` 透明度），支持在样式面板切换「点阵 / 方格 / 纯色」。
- **线条质感设置项（`config.toml` + Settings）**：
  - `canvas_stroke_feel`: `"crisp"`（规整精准，默认）或 `"sketch"`（手绘风格）。
  - 在「设置 → 编辑器」提供可视化切换开关；新建画板自动继承当前设置，同时单画板场景记录自身 `stroke_feel`，确保再次打开与导出 SVG 视觉一致。
  - **手绘确定性约束**：`sketch` 模式的双笔微抖动路径与手绘纹理（斜线、交叉、点描、涂鸦）必须以图元 `id` 作为确定性随机种子生成，确保平移、缩放、重绘与导出 SVG 时线条绝不跳动闪烁，且与导出结果逐像素一致。

### 6.4 图形视觉规范（纯平面、无阴影）

- **纯平面原则**：所有图形节点一律**不加阴影**，保持文档克制感并确保导出 SVG 在外部渲染器中完全一致。
- **8 色语义文档调色板（亮 / 暗自动映射）**：

| 语义色 ID | 中文名 | 亮色描边 | 亮色柔和填充 | 暗色描边 | 暗色柔和填充 |
| :--- | :--- | :--- | :--- | :--- | :--- |
| `ink` | 默认墨色 | `#1e293b` | `rgba(30,41,59,0.07)` | `#e4e4e7` | `rgba(228,228,231,0.09)` |
| `gray` | 石板灰 | `#64748b` | `rgba(100,116,139,0.10)` | `#94a3b8` | `rgba(148,163,184,0.13)` |
| `blue` | 信息蓝 | `#3b82f6` | `rgba(59,130,246,0.11)` | `#60a5fa` | `rgba(96,165,250,0.15)` |
| `green` | 成功绿 | `#16a34a` | `rgba(22,163,74,0.11)` | `#4ade80` | `rgba(74,222,128,0.14)` |
| `amber` | 提醒琥珀 | `#d97706` | `rgba(217,119,6,0.12)` | `#fbbf24` | `rgba(251,191,36,0.14)` |
| `rose` | 警示玫红 | `#e11d48` | `rgba(225,29,72,0.10)` | `#fb7185` | `rgba(251,113,133,0.15)` |
| `purple` | 灵感紫 | `#7c3aed` | `rgba(124,58,237,0.10)` | `#a78bfa` | `rgba(167,139,250,0.15)` |
| `teal` | 青碧色 | `#0d9488` | `rgba(13,148,136,0.11)` | `#2dd4bf` | `rgba(45,212,191,0.14)` |

- **9 种填充样式**（画板内可选，规整与手绘两种线条质感下均可用，导出标准 SVG `fill` / `<pattern>` / `<clipPath>`）：
  1. `None`（纯描边）：透明无填充；
  2. `Tint`（柔和半透明，默认）：上表对应的柔和填充色；
  3. `Card`（不透明卡片底）：亮色 `#ffffff` / 暗色 `#1b1b20`，遮挡下方网格与交叉连线；
  4. `Hatch`（单向斜线）：45° 细斜线排线（规整模式间距 `8 px`，手绘模式自动呈现自然微曲斜线）；
  5. `CrossHatch`（交叉排线）：双向 45° 交叉细网纹（规整模式间距 `9 px`，手绘模式自动呈现自然交叉草图排线）；
  6. `Dots`（点阵 / 点描）：规整模式为均匀微点阵（间距 `7 px`），手绘模式自动呈现错落有机点描质感；
  7. `Solid`（实心强调）：使用当前语义色实心填充，配套高对比反色文字；
  8. `Zigzag`（之字连笔涂鸦）：经典 Excalidraw 风格连续来回之字形手绘涂色（裁切在图形轮廓内）；
  9. `Marker`（马克笔轻刷）：宽幅半透明圆头笔触横刷叠加，呈现荧光笔/水彩涂抹质感。
- **矩形圆角（4 档画板可选）**：`0 px`（尖角）、`4 px`（微圆角）、`8 px`（中圆角，默认）、`14 px`（大圆角）。
- **线宽与线型**：
  - 线宽：`Thin = 1.5 px`、`Medium = 2.2 px`（默认）、`Bold = 4.0 px`，线帽与转角均为圆润（`round`）；
  - 线型：实线 / 虚线（`dash = 6.0 px, gap = 4.5 px`）。
- **连线与箭头（4 种端点，起止独立可选）**：
  - `None`（无箭头，纯直线）、`OpenV`（开放 V 型，箭头默认）、`SolidTriangle`（实心三角）、`Stealth`（燕尾箭头）；
  - 起点与终点可分别独立设置，支持纯直线、单向箭头与双向箭头任意切换。
- **选中态与 8 控点**：
  - 选区外框：围绕图元包围盒外扩 `6 px`，`1.2 px` 主题强调蓝实线，圆角 `4 px`；
  - 8 控点：**圆点样式**（半径 `4 px`，内部填充画布实色，外圈 `1.6 px` 主题强调蓝描边）。

### 6.5 笔记正文内呈现与二次编辑入口

- **常态**：为透明底画板 SVG 提供不透明背景卡片容器，防止外部阴影透出变灰；在「设置 → 编辑器」提供 4 种可切换的嵌图画布边框风格（`canvas_frame_style`：`Card` 浅底卡片、`DottedCard` 点阵卡片默认、`DottedFlat` 纯平点阵框、`Tint` 极淡底色），并随笔记亮/暗主题动态重绘语义色板。
- **悬停**：鼠标移至可编辑画板 SVG 上时，右上角柔和浮出「编辑画板」按钮（交互逻辑与代码块右上角复制按钮一致，在 `editor/` 中用原生 `paint_quad` + `PathBuilder` 绘制）。
- **点击约定**：点击「编辑画板」或右键菜单「编辑画板」打开原位二次编辑；双击图片仍沿用灯箱放大查看。

---

## 7. 技术风险与前置核对项

1. **GPUI 0.3 `PathBuilder` 能力核对**：编码前需查阅本地 `gpui-pre 0.3.14` 源码确认 `PathBuilder::stroke` 对虚线、线帽、连接样式的支持情况；若不支持，虚线在几何层拆分，圆润笔触采用平滑轮廓多边形或端点补圆，确保画布实时渲染与导出 SVG 视觉一致。
2. **自由笔触与大图性能**：绘制阶段按屏幕距离阈值节流采样，抬笔执行抽稀；渲染阶段按当前视口范围做 AABB 剔除。
3. **SVG 本地加载与缓存刷新**：核对 `editor/image.rs` 及 GPUI asset loader 对同名 `.svg` 文件覆写后的刷新行为，确保二次编辑保存后笔记内画面立刻更新，不残留旧缓存。
4. **中文字体与基线对齐**：导出 SVG `<text>` 时显式声明跨平台无衬线字体栈与基线属性，控制 GPUI 实时排版与导出 SVG 之间的视觉偏差在可接受范围内。

---

## 8. 测试与验证计划

- **`diana-core` 单元测试**：
  - `CanvasDoc` ↔ SVG 字节级/结构往返无损测试；
  - 损坏 SVG、无 metadata 普通 SVG、含 `<script>`/`<image>` 等不安全 SVG 的拒绝与降级测试；
  - 各类图元的命中测试、框选、8 控点缩放（含反向拖拽翻转）、笔触抽稀与包围盒裁剪测试；
  - 撤销/重做栈边界测试。
- **`diana-app` 集成测试（`#[gpui::test]`）**：
  - Slash `/draw` 触发与取消、保存插入标准 Markdown 图片；
  - 二次编辑保存覆写原 SVG 且 `.md` 文本未发生变更；
  - `editor/` 零 `gpui-kit` 依赖守卫测试继续通过。
- **真机窗口手工验证**：
  - 鼠标/触控板手绘流畅度、中键/空格平移与 `Ctrl+滚轮` 缩放；
  - 中文 IME 输入画板文字、亮/暗主题切换、导出复制 PNG 粘贴到外部应用、其他 Markdown 查看器打开验证。
