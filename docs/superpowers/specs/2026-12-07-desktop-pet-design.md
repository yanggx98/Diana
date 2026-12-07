# Diana 桌面宠物系统设计文档

- **日期**：2026-12-07
- **状态**：风格一（`16 × 12` 方块萌宠）与风格二（`16 × 16` 大方头 9px 身 Q 版）及独立「设置 → 宠物」标签页均已落地实现。
- **涉及模块**：`crates/diana-core/src/pet.rs`、`crates/diana-app/src/pet.rs`、`crates/diana-app/src/config.rs`、`crates/diana-app/src/settings.rs`、`crates/diana-app/src/workspace.rs`、`assets/pet/`

---

## 1. 设计目标与架构约束

1. **原创与零依赖**：所有像素形象、状态机与渲染逻辑均为 Diana 原创 Rust 实现；零外部图片解码与零 WebGL/Canvas 依赖，直接使用 GPUI 原生 `window.paint_quad` 水平合批（`PixelRun`）绘制，在任意 DPI 下边缘绝对锐利。
2. **模块解耦**：
   - `diana-core::pet` 保持零 UI 依赖，承载像素图集、调色板、状态机、叠叠乐与偶遇逻辑、简易重力回弹物理及昼夜摆件规则，可完整 headless 单元测试。
   - `diana-app::pet` 独立封装 GPUI 视图与鼠标事件，不侵入 `diana-app/src/editor/`。
3. **不干扰写作与极低功耗**：
   - 默认挂载在笔记区右下角浮层（贴近底部边缘，不挤占排版），极简模式自动隐藏；
   - 三级节拍降频并在休眠、隐藏、极简模式或窗口失焦时**彻底取消定时器（`0 fps`）**。

---

## 2. 两套像素美术风格规范

Diana 规划并保留**两套平行的像素美术风格**，均遵循「无纯黑硬描边、纯色块几何、`PX = 3` 整数倍缩放、上方预留 `5` 行情绪气泡区」原则。

### 2.1 风格一：方块萌宠风（`Mascot` · `16 × 12` 逻辑网格，已实现）

- **画布尺寸**：`16 × 12` 逻辑像素（实际渲染 `48 × 36 px`，含顶部 5 行气泡区为 `48 × 51 px`）。
- **核心特征**：角色化身小动物/萌宠形态，轮廓干练方正，零黑描边、`1×2` 竖瞳、柔和暗部色与底部半透明阴影行（第 `11` 行）。
- **标准 16 帧动画集**：`idle0 / idle1 / blink / typing0 / typing1 / happy0 / happy1 / pet0 / pet1 / feed0 / feed1 / drag0 / drag1 / yawn / sleep0 / sleep1`。
- **已定稿阵容（4 只 + 1 预留）**：

| 物种 ID | 中文 / 英文名 | 造型定稿 | 专属视觉要素 | 专属庆祝气泡 |
| :--- | :--- | :--- | :--- | :--- |
| `gemini` | Gemini | C1 星光猫（无领结纯净版） | 蓝→紫→粉三段渐变毛色、左粉(`#ec297b`)右金(`#f59e0b`)异色瞳、头顶呆毛、右耳冰蓝四角星发饰、白肚皮与小白爪 | `Star`（冰蓝四角星） |
| `claude` | Claude | 蟹 1 纯橘太阳花小螃蟹 | 纯暖陶土橘(`#e07a52`)方块蟹身、双侧小蟹钳与四条短腿、右上雏菊太阳花+深咖小飘带；写作时举起酒红小笔记本 | `Sun`（暖金太阳花） |
| `whale` | DeepSeek | 鲸 2 纯净呆毛小鲸鱼 | 钴蓝(`#3b6cf2`)鲸身 + 奶白圆肚皮 + 弯弯呆毛 + 浅蓝小蝴蝶结 + 右侧 V 字大鲸尾；写作时持续喷小水花 | `Spout`（冰蓝水花） |
| `gpt` | GPT | GPT 2 舒翼白龙 | 霜白银紫(`#f4f5fc` / `#dadcf2`)龙身、弯弯银紫龙角、紫罗兰竖瞳(`#7c6cf0`)、两侧舒展龙翼与银白龙尾 | `Frost`（淡紫霜星） |
| `grok` *(预留)* | Grok | 待用户自绘接入 | 架构已按 `PetSpecies` 枚举解耦，后续新增变体与 `SpriteBank` 即可接入 | 待定 |

- **导出美术资源规范**：存放于 `assets/pet/<id>/`，包含 `1x/`（原始像素透明 PNG）、`8x/`（最近邻高清 PNG）、`<id>-spritesheet-{1x,8x}.png`（4×4 透明拼接图）及 `<id>-preview-sheet.png`（带标注预览图）。

---

### 2.2 风格二：大方头 9px 身 Q 版人形风（`Chibi` · `16 × 16` 逻辑网格，基准已定调）

- **画布尺寸**：`16 × 16` 逻辑像素（实际渲染 `48 × 48 px`，含顶部 5 行气泡区为 `48 × 63 px`）。
- **核心比例规范（严格对称，中轴对齐第 `7` 列）**：
  - **超大方形头**：占第 `0..=9` 行（约 10 行高、13–14 px 宽），头部方正饱满，保留角色完整的发色渐变、呆毛、耳饰/发饰与表情细节；
  - **无描边清爽风**：延续风格一的零黑描边原则，靠发色深浅与背景对比呈现轮廓；
  - **眼睛**：`1 × 2` 竖瞳（第 `6..=7` 行，位于第 `4` 与 `10` 列，间距 5 px），配第 `8` 行柔和腮红；
  - **`3 × 3` 极简 9 像素躯干**：固定占第 `10..=12` 行 × 第 `6..=8` 列（共 `9` 个像素），用极简色块浓缩角色服装特征（上衣 / 腰带 / 裙摆）；
  - **极简手脚**：
    - **小手（2 像素）**：第 `11` 行躯干左右外侧各 `1` 像素（第 `5` 与 `9` 列）；
    - **小脚（2 像素）**：第 `13` 行躯干下方左右各 `1` 像素（第 `6` 与 `8` 列）；
  - **尾巴 / 翅膀 / 装饰**：在右侧或两侧空白列轻盈探出，不破坏 `3 × 3` 迷你身子的反差萌感；
  - **底部阴影**：第 `15` 行居中 `7` 像素半透明阴影。

#### 基准模板：Gemini（9px 身 · 无描边 1×2 眼）

**调色板**：
- `a = #6f84ff`（蓝紫发顶）、`b = #9c78f7`（中段紫发）、`c = #e697ff`（粉紫发尾）、`d = #4f5ac4`（耳廓/暗部）
- `e = #f9a8d4`（耳内/腮红）、`f = #fff0e6`（肤色与 2px 小手）
- `L = #ec297b`（左粉瞳）、`R = #f59e0b`（右金瞳）
- `n = #272356`（深蓝上衣）、`v = #7c5ce6`（紫腰带与 2px 小鞋）、`w = #f8fafc`（白裙摆与星饰核心）、`s = #8be9fd`（四角星冰蓝光）、`y = #f7d577`（写作金色小羽毛笔）、`h`（地面阴影）

**核心帧矩阵（`16 × 16`）**：

```text
// idle0                           // idle1                           // blink
.......a........                   ................                   .......a........
..da.......ad...                   .......a........                   ..da.......ad...
.daea.aaa.aead..                   ..da.......ad...                   .daea.aaa.aead..
.daaaaaaaaawad..                   .daea.aaa.aead..                   .daaaaaaaaawad..
.daaaaaaaaaswd..                   .daaaaaaaaaswd..                   .daaaaaaaaaswd..
.bbaafffffawbb..                   .bbaafffffawbb..                   .bbaafffffawbb..
.bbafLfffRfabb..                   .bbafLfffRfabb..                   .bbafffffffabb..
.bbcfLfffRfcbb..                   .bbcfLfffRfcbb..                   .bbcfdfffdfcbb..
.bccfefffefccb..                   .bccfefffefccb..                   .bccfefffefccb..
.bcccfffffcccb..                   .bcccfffffcccb..                   .bcccfffffcccb..
..cc..nnn..cc...                   ..cc..nnn..cc.a.                   ..cc..nnn..cc...
..c..fnvnf..ca..                   ..c..fnvnf..cab.                   ..c..fnvnf..ca..
......www...abc.                   ......www....c..                   ......www...abc.
......v.v....c..                   ......v.v.......                   ......v.v....c..
................                   ................                   ................
....hhhhhhh.....                   ....hhhhhhh.....                   ....hhhhhhh.....

// typing0                         // happy0                          // sleep0
.......a........                   ..da.......ad...                   ................
..da.......ad...                   .daea.aaa.aead..                   ................
.daea.aaa.aead..                   .daaaaaaaaawad..                   ................
.daaaaaaaaawad..                   .daaaaaaaaaswd..                   .......a........
.daaaaaaaaaswd..                   .bbaafffffawbb..                   ..da.......ad...
.bbaafffffawbb..                   .bbafLfffRfabb..                   .daea.aaa.aead..
.bbafLfffRfabb..                   .bccfefffefccb..                   .daaaaaaaaaswd..
.bbcfLfffRfcbb..                   .bcccfffffcccb..                   .bbafffffffabb..
.bccfefffefccy..                   ..cf..nnn..fc...                   .bbcfdfffdfcbb..
.bcccfffffccy...                   ..c...nvn...ca..                   .bccfefffefccb..
..cc..nnn..y....                   ......www...abc.                   .bcccfffffcccb..
..c...nvnf..ca..                   ......v.v....c..                   ..c..fnvnf..ca..
......www...abc.                   ................                   ...aa.www.aabc..
......v.v....c..                   ................                   ....abcccbacc...
................                   ................                   .....ccccc......
....hhhhhhh.....                   ....hhhhhhh.....                   ...hhhhhhhhh....
```

**后续落地规划（风格二）**：
- 按同一 `16 × 16`（大方头 + `3 × 3` 9px 身 + 2px 手脚）模板补齐 **Claude / 大肥鱼 / GPT / Grok**；
- 在 `diana-core::pet` 引入 `PetStyle::{Mascot, Chibi}`，并在 `config.toml` 与「设置 → 编辑器」增加 `pet_style` 切换选项，让用户随时在「方块萌宠」和「大方头 Q 版」之间切换。

---

## 3. 昼夜栖息地小摆件规范（`8 × 9` 逻辑网格）

小摆件固定在宠物区最右侧（`24 × 27 px`），支持按时段自动切换、关闭或固定某一款：

| 摆件 | 自动时段 | 视觉设计 | 点击即时反馈 |
| :--- | :--- | :--- | :--- |
| `Coffee`（咖啡） | `06:00–11:59` | 陶瓷热咖啡杯 + 飘动热气 | 触发 `700 ms` 加速热气波 |
| `Books`（书堆） | `12:00–17:59` | **书 1 · 错落精装书堆**（红/蓝/绿三本错开、左书脊右白页 + 金书签） | 顶层红棕精装书轻跳一下 |
| `Plant`（盆栽） | `18:00–20:59` | 陶土小盆 + 绿色多肉 | 顶部冒出像素小花 |
| `Lamp`（台灯） | `21:00–05:59` | 暖黄台灯 + 双层柔和圆角暖光晕 | **手动开灯 / 关灯**（灯泡明暗与光晕同步切换） |

---

## 4. 交互、物理与功耗规范

### 4.1 单宠交互与写作联动
- **单击**：轻戳（`Happy` + `Heart`）。
- **长按 `360 ms`**：轻抚摸头（`Petting` + `Heart`）。
- **右键**：投喂小点心（`Feeding` + `Heart`）。
- **左键拖拽**：超过 `5 px` 进入拖拽（`Dragging`），松手带初速度做重力抛物线与弹跳落地（`GRAVITY = 1650 px/s²`、`BOUNCE_DAMPING = 0.34`）。
- **写作联动**：编辑器发生修改时全员进入 `Writing`（停笔 `1.5 s` 恢复 `Idle`）；笔记保存成功时全员按各自物种触发庆祝气泡。

### 4.2 多宠生态：叠叠乐与自由散步
- **叠叠乐（`MAX_STACK_HEIGHT = 4`）**：
  - 慢速（`|vx| < 180 && |vy| < 180`）把一只宠物拖到另一只空头顶宠物上方（`|dx| <= 30 px`）松手，自动吸合落到对方头顶（`STACK_STEP_Y = 30 px`），上下两只一起开心庆祝；
  - **拆塔规则（方案 B）**：拖走任意下层宠物时，其上方所有叠坐的宠物全部脱离并附带轻微横向分散速度，受重力弹跳落地。
- **自由散步与偶遇**：
  - 处于 `Idle`、在地面、未入塔、未打盹的宠物，每隔约 `12–20 s` 会偶尔慢速散步 `1.6–2.6 s`（`26 px/s`），遇轨道边缘自动折返；
  - 两只散步迎面靠近（`<= 42 px`）：轻弹开并冒 `!` 与星星；一只路过静止的另一只：停下冒 `♪` 与爱心打招呼（冷却 `4.5 s`）；
  - 散步**不重置 `last_activity_ms`**，不影响自然休眠。

### 4.3 三级功耗节拍（`0 fps` 休眠）
1. `Physics`（`16 ms` / 60 fps）：仅在有宠物处于空中下落/弹跳时启用；
2. `Active`（`100 ms` / 10 fps）：活跃姿态、待机呼吸、散步或摆件点击反馈期；
3. `Sleep`（`400 ms` / 2.5 fps）：空闲 `45 s` 打哈欠后进入打盹（`Zzz`）；
4. `Off`（`0 fps`）：打盹 `25 s` 后进入 `Dormant`，或宠物关闭、进入极简模式、窗口失焦时，**彻底取消后台定时器**。

---

## 5. 持久化配置（`config.toml`）

| 字段 | 类型 | 默认值 | 说明 |
| :--- | :--- | :--- | :--- |
| `show_pet` | `Option<bool>` | `true` | 桌面宠物总开关（极简模式下自动隐藏） |
| `enabled_pets` | `Option<Vec<String>>` | 全部启用 | 同屏启用的物种 ID 列表（`["gemini", "claude", "whale", "gpt"]`） |
| `pet_prop` | `Option<String>` | `"auto"` | 小摆件模式（`"auto" / "off" / "coffee" / "books" / "plant" / "lamp"`） |
| `pet_style` *(规划)* | `Option<String>` | `"mascot"` | 美术风格切换（`"mascot"` 方块萌宠 / `"chibi"` 大方头 9px 身 Q 版） |
