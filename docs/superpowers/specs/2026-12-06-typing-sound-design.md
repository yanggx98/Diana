# 打字音效（Typing Sound）设计文档

状态：已实现。日期：2026-12-06。面向执行本设计的开发者或模型：请先通读 `AGENTS.md`，再读本文。

## 1. 目标

在 Diana 编辑器中提供低延迟、自然耐听的打字音效反馈，提升长文写作的沉浸感：

1. **默认关闭**：保持默认安静体验；未开启时不初始化音频设备，零功耗、不占声卡。
2. **真实短采样**：第一版内置一套**机械键盘**（清脆/茶轴或麻将音 Thock）短采样，通过多变体轮播 + 轻微音高/音量抖动消除连打的“机关枪”机械感。
3. **按键分类发声**：区分普通字符键、空格键、回车键、退格/删除键的听感差异。
4. **良好的中文 / CJK 输入法（IME）手感（方案 A）**：拼音组合阶段每次敲击字母都发声，选词上屏时给予确认音，且不与英文直输或组合结束发生双响。
5. **便捷控制**：在设置窗口中配置开关、音效风格与音量（调节时即时试听）；启用音效后在状态栏显示快捷静音/恢复按钮。

### 非目标（V1 不做，架构预留）

- 多套预设（老式打字机、轻柔木质点击等）——V1 仅内置 `mechanical`，但 `SoundProfile` 枚举和配置字段 `typing_sound_profile` 按多预设设计，后续可直接追加。
- 用户导入本地自定义音效包目录（可参考 `emoji_packs` 在后续版本扩展）。
- 全局系统按键监听（仅在 Diana 编辑器内真实打字时发声）。
- 鼠标点击、滚动、侧边栏导航等非打字 UI 音效。

## 2. 硬性约束（来自 `AGENTS.md`）

- **`diana-core` 零音频依赖**：音效属于纯前端交互反馈，全部放在 `diana-app`。
- **`diana-app/src/editor/` 保持独立**：不得依赖 `gpui-kit` 或 `crate::sound`（已有测试检查组件库隔离）。编辑器只通过 `EditorEvent::TypeSound(TypeSoundKind)` 向上发出纯数据事件，由 `workspace.rs` 转发给音频模块。
- **永不阻塞 UI 线程**：音频流初始化、混音与播放全部在独立后台线程完成；UI 线程仅通过有界无锁/非阻塞通道 `try_send` 发送指令。
- **无声卡 / 测试环境安全**：`#[cfg(test)]` 下音频模块为 no-op，不打开真实音频设备；运行时若无音频设备或设备断开（如拔插耳机/切换蓝牙），静默降级并在后续按键尝试懒重连，绝不 `panic` 或 `unwrap()`。
- **跨平台 CI 与发布**：支持 Windows x64、macOS (Intel / Apple Silicon)、Ubuntu 24.04 x64。引入 `rodio`/`cpal` 时需同步更新 `.github/actions/native-dependencies/action.yml`，在 Linux 阶段安装 `libasound2-dev`。
- **素材许可兼容**：仓库协议为 `GPL-3.0-only`。所有内置音频采样必须为 CC0 / MIT / BSD / 自录原创，并在 `assets/sounds/README.md` 中明确标注来源、作者与协议。

## 3. 触发语义与按键分类

### 3.1 按键类型（`editor/mod.rs`）

在 `crates/diana-app/src/editor/mod.rs` 导出纯数据枚举并加入 `EditorEvent`：

```rust
/// The acoustic category of a typing action in the editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TypeSoundKind {
    /// Regular character keystroke (including IME composition keystrokes).
    Key,
    /// Space bar (also used for IME candidate commit confirmation).
    Space,
    /// Enter / Return key.
    Enter,
    /// Backspace / Delete / word deletion.
    Backspace,
}

pub enum EditorEvent {
    // ... existing variants ...
    /// The user performed a typing keystroke that may play a sound effect.
    TypeSound(TypeSoundKind),
}
```

### 3.2 触发矩阵（何时响 / 何时不响）

| 操作 | 触发位置 | 音效类型 | 说明 |
|---|---|---|---|
| 英文/符号直接键入 | `editor/input.rs::replace_text_in_range` | `Key`（若 `new_text == " "` 则 `Space`） | 仅在非组合提交且非空文本时 |
| 中文 IME 拼音敲击 | `editor/input.rs::replace_and_mark_text_in_range` | `Key`（若组合串变短如按退格，则为 `Backspace`） | 仅当组合文本内容实际变化时触发 |
| 中文 IME 选词上屏 | `editor/input.rs::replace_text_in_range` (`composing == true`) | `Space`（柔和确认感）或 `Key` | 见下方 IME 去重规则 |
| 回车换行 / 列表续行 / 表格换行 | `editor/mod.rs` `Enter` action | `Enter` | 包括图片后换行、代码块换行 |
| 退格 / 删除 / 按词删除 | `editor/mod.rs` `Backspace` / `Delete` / `DeleteWord*` | `Backspace` | 仅当实际有内容可删或执行删除动作时 |
| Tab / Shift+Tab 缩进 | `editor/mod.rs` `Tab` / `OutdentLine` | `Space` | 大键手感 |
| 粘贴（`Paste`） | — | **静音** | 粘贴整段文本不发打字音 |
| 撤销 / 重做（`Undo` / `Redo`） | — | **静音** | — |
| 工具栏 / 快捷键格式化（`Ctrl+B` 等） | — | **静音** | — |
| 方向键 / Home / End / 翻页 / 选区移动 | — | **静音** | 避免阅读浏览时产生噪音 |
| 斜杠菜单 / 笔记链接补全插入 | — | **静音** | 程序自动替换文本，不算按键 |
| 加载 / 切换 / 外部重载笔记 | — | **静音** | — |

### 3.3 中文 IME 与短冷却防抖细节

1. **IME 拼音变化判断**：在 `replace_and_mark_text_in_range` 中，比较编辑前 `self.marked_range` 对应的字节长度 `old_len` 与新组合文本长度 `new_len`：
   - `new_len > old_len`：发出 `TypeSoundKind::Key`（敲入新拼音字母）。
   - `new_len < old_len`：发出 `TypeSoundKind::Backspace`（在拼音串内按退格）。
   - `new_len == old_len` 且内容变化（例如候选翻页/拼音校正）：发出 `TypeSoundKind::Key`；若内容完全未变则不发声。
2. **IME 上屏去重**：在 `replace_text_in_range` 中，若 `composing == true` 且 `!new_text.is_empty()`，发出一次 `TypeSoundKind::Space` 作为上屏确认音；若 `new_text.is_empty()`（Esc 取消组合）则发 `Backspace` 或静音（推荐静音）。
3. **全局冷却防抖（`sound.rs`）**：
   - 在音频调度层记录最近一次发声时间 `last_played: Instant`。
   - 若距上次发声不足 `15 ms`（例如自动括号配对、某些平台 IME 在同帧连续回调两次），直接合并忽略，彻底杜绝异常双响。

## 4. 音频引擎设计（`crates/diana-app/src/sound.rs`）

### 4.1 依赖选型

在 `crates/diana-app/Cargo.toml` 中引入 `rodio`（关闭默认全量编解码器，只保留所需格式以减少依赖和编译时间）：

```toml
rodio = { version = "0.20", default-features = false, features = ["wav"] }
```

*(若最终选用的采样为 `.ogg`，则启用 `vorbis`；考虑到单声道短采样 50–120ms 在 22.05kHz/16-bit WAV 下每个仅约 3–5KB，全套 7–8 个文件总计 < 40KB，`wav` 解码最快且依赖最轻，**推荐直接用精简 WAV**。)*

### 4.2 采样资源布局

```
assets/
└── sounds/
    ├── README.md                  # 音频来源、作者、许可（CC0/MIT）及采样参数说明
    └── mechanical/
        ├── key_1.wav              # 普通字符键变体 1
        ├── key_2.wav              # 普通字符键变体 2
        ├── key_3.wav              # 普通字符键变体 3
        ├── key_4.wav              # 普通字符键变体 4
        ├── space.wav              # 空格键（偏低沉饱满）
        ├── enter.wav              # 回车键（偏厚实清脆）
        └── backspace.wav          # 退格键（偏干脆沉稳）
```

通过 `include_bytes!("../../../assets/sounds/mechanical/...")` 编译进二进制，确保离线、单可执行文件 / `.app` 包开箱即用。

### 4.3 预解码 PCM 缓存与自然化处理

- **启动不解码**：仅在用户首次开启音效（或启动时配置已开启）进入后台线程时，将当前 `SoundProfile` 的 WAV 字节一次性解码为 `Arc<[f32]>`（统一单声道，记录 `sample_rate`）。
- **轮播（Round-Robin）+ 微随机抖动**：
  - `TypeSoundKind::Key` 拥有 4 个采样变体，按伪随机（避免连续两次选同一个变体）轮播。
  - 每次播放施加极轻微的：
    - 音高抖动（通过 `rodio::Source::speed`）：`0.97..=1.03`
    - 音量抖动：`0.92..=1.00`
  - 使用极轻量的局部 `xorshift64` 随机数，无需引入 `rand` crate。
- **感知音量曲线**：
  - UI 设置的线性音量 `v ∈ [0.0, 1.0]` 映射为增益 `gain = v * v`（二次曲线），让低音量档位（如 20%–30%）足够轻柔，不会一开就太响。

### 4.4 后台线程、复音控制与节电休眠

```rust
enum SoundCmd {
    Play {
        kind: TypeSoundKind,
        profile: SoundProfile,
        volume: f32,
    },
    Preload(SoundProfile),
}
```

- **通道**：`std::sync::mpsc::sync_channel::<SoundCmd>(16)`。UI 线程只调用 `tx.try_send(...)`，队列满直接丢弃，绝不阻塞。
- **复音上限**：后台线程维护活动播放槽位（或使用 `rodio::OutputStreamHandle` 配合活动计数上限 `MAX_POLYPHONY = 10`），超过上限时丢弃新触发或复用最旧槽位，防止长按按键爆音。
- **空闲自动释放音频流**：
  - 后台线程使用 `rx.recv_timeout(Duration::from_secs(30))`。
  - 连续 30 秒无任何按键指令时，主动 `drop(output_stream)` 释放系统声卡句柄，降低笔记本待机功耗。
  - 下次收到 `Play` 时懒重建 `OutputStream`（典型耗时 5–15ms，仅在 30 秒静默后的第一下有极微小延迟，后续按键全部 < 1ms 零延迟）。
- **容错降级**：`OutputStream::try_default()` 返回 `Err` 时记录一次 `eprintln!`（不刷屏），并设置短暂重试退避（如 5 秒内不再重复尝试打开设备）。

## 5. 配置持久化、全局状态与 UI 集成

### 5.1 配置文件（`crates/diana-app/src/config.rs`）

在 `Config` 中新增 3 个可选字段（`#[serde(default)]`，完全兼容旧版 `config.toml`）：

```rust
/// Whether typing sound effects are enabled; `None` means off (`false`).
pub typing_sound: Option<bool>,
/// Selected typing sound profile ID (e.g. `"mechanical"`); `None` means `"mechanical"`.
pub typing_sound_profile: Option<String>,
/// Typing sound volume in `0.1..=1.0`; `None` means default (`0.5`).
pub typing_sound_volume: Option<f32>,
```

### 5.2 GPUI 全局状态（`crates/diana-app/src/sound.rs`）

```rust
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SoundProfile {
    #[default]
    Mechanical,
}

#[derive(Clone, Copy, Debug)]
pub struct TypingSoundSettings {
    /// Persisted master switch from Settings.
    pub enabled: bool,
    /// Ephemeral session mute toggled from the status bar (not persisted, resets on restart).
    pub muted: bool,
    pub profile: SoundProfile,
    /// Linear UI volume in `0.1..=1.0`.
    pub volume: f32,
}

impl Global for TypingSoundSettings {}
```

- **为什么区分 `enabled` 与 `muted`**：
  - 在设置页开启 `enabled = true` 后，状态栏右下角才会出现打字音效快捷图标，平时不需要该功能的用户界面保持零干扰。
  - 写作中临时开会或想安静一会儿，点一下状态栏图标将 `muted` 切为 `true`（图标变为静音态 `VolumeX`，不隐藏按钮），方便随时再点一下恢复；彻底不需要时去设置页关闭 `enabled`。

### 5.3 状态栏入口（`crates/diana-app/src/workspace.rs`）

- 仅当 `settings.enabled == true` 时，在状态栏右侧（字数统计/模式切换旁）渲染一个紧凑的 ghost 图标按钮：
  - 发声态：`IconName::Volume2`，tooltip 显示「静音打字音效 / Mute typing sound」。
  - 静音态：`IconName::VolumeX`（弱化前景色），tooltip 显示「取消静音打字音效 / Unmute typing sound」。
- 点击切换 `muted`，并调用 `cx.refresh_windows()`；若从静音恢复，可轻响一次 `TypeSoundKind::Key` 给予即时听觉确认。

### 5.4 设置页面（`crates/diana-app/src/settings.rs`）与多语言

放在编辑器交互设置区域（紧邻 `smooth_caret` 和 `block_anim`）：

1. **打字音效开关（Switch）**：开启时立即后台预加载当前音效包并轻响一次试听。
2. **音效风格（Profile）**：与 `block_anim_row` 风格一致的选项按钮组（V1 展示「机械键盘 / Mechanical」，后续扩充预设直接追加即可），仅在 `enabled == true` 时展开或可交互。
3. **音量调节（Volume）**：采用现有步进按钮风格（`-` / `50%` / `+`，步长 `10%`，范围 `10%..=100%`），每次调节后轻响一次 `TypeSoundKind::Key` 实时试听音量；附带一个「试听 / Preview」小按钮（依次轻播 `Key` → `Key` → `Space` → `Enter` 的短节奏或单次按键）。
4. **多语言词条**：同步补全 `crates/diana-app/locales/en.toml` 与 `crates/diana-app/locales/zh-CN.toml`。

## 6. 分步实施计划

1. **准备音频素材与 CI 依赖**
   - 选定并整理 CC0/MIT 机械键盘短采样（4 个普通键 + 空格 + 回车 + 退格，统一单声道精简 WAV），放入 `assets/sounds/mechanical/` 并编写 `assets/sounds/README.md`。
   - 在 `crates/diana-app/Cargo.toml` 添加 `rodio`（仅 `wav` feature），在 `.github/actions/native-dependencies/action.yml` Linux 依赖中添加 `libasound2-dev`。
2. **实现 `crates/diana-app/src/sound.rs`**
   - 实现 `SoundProfile`、`TypingSoundSettings`、`SoundEngine`（后台线程、WAV 解码缓存、轮播 + 微抖动、15ms 防抖、复音上限、30s 空闲释放、无声卡降级、`#[cfg(test)]` no-op）。
   - 编写单元测试覆盖：防抖逻辑、轮播不连重、感知音量曲线、配置边界钳位、无声卡降级不 panic。
3. **编辑器事件接入（`editor/mod.rs` & `editor/input.rs`）**
   - 定义 `TypeSoundKind` 与 `EditorEvent::TypeSound(TypeSoundKind)`。
   - 在 `input.rs`（普通键入 + IME 组合/上屏）与 `editor/mod.rs`（`Enter` / `Backspace` / `Delete` / `DeleteWord*` / `Tab` / `OutdentLine`）发出事件；确保粘贴、撤销、格式化、方向键等不触发。
   - 补充 `#[gpui::test]` 验证各类编辑操作发出的 `TypeSoundKind` 准确且无双响。
4. **工作区与状态栏集成（`workspace.rs`）**
   - 订阅 `EditorEvent::TypeSound(kind)` 转发给 `sound::play(cx, kind)`。
   - 在状态栏添加启用态可见的静音/恢复按钮。
5. **配置持久化与设置 UI（`config.rs`、`settings.rs`、`locales/*.toml`）**
   - 接入 3 个 `Config` 字段与启动加载逻辑。
   - 在设置页添加开关、风格与音量控制及中英文文案。
6. **文档与质量检查**
   - 更新 `AGENTS.md` 和 `CHANGELOG.md`（`## [Unreleased]`）。
   - 运行 `cargo fmt --all`、`cargo clippy --workspace --all-targets -- -D warnings`、`cargo test --workspace`。

## 7. 验证清单

- **自动化测试**：
  - `diana-app/src/editor/` 仍不引用 `gpui-kit` 或 `crate::sound`。
  - `#[gpui::test]` 验证：输入字符、空格、回车、退格、Tab、IME 组合与上屏分别发出正确的 `TypeSoundKind`；粘贴、撤销、快捷键格式化、方向键不发出事件。
  - `sound.rs` 单元测试验证防抖、音量映射、profile 解析与序列化往返。
- **人工实机验证**（GUI 音频与真实 IME 无法在无头测试覆盖，须启动应用实测）：
  - 英文快速盲打：无明显延迟、无卡顿、连打自然不机械。
  - 中文拼音输入法（微软拼音 / 搜狗等）：敲拼音字母每键有声、选词上屏不双响、Esc 取消组合不误响。
  - 设置页开关、音量步进试听、状态栏一键静音/恢复。
  - 拔插耳机或切换蓝牙输出设备后继续打字，应用不崩溃且能恢复出声。
