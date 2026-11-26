# material-for-gpui

为 [GPUI](https://crates.io/crates/gpui) 封装的 Material You（Material Design 3）组件库。

- 主题：从一个种子色用 HCT 算法生成完整的 M3 配色（亮色 / 暗色），另有字体刻度、圆角、阴影和状态层。
- 组件：按钮、输入、导航、浮层、选择器（日期 / 时间）等 35 个左右，见下表。
- 依赖：`gpui 0.2.2`（crates.io 版）、`material-colors`。

> 状态：早期版本。组件都能编译并在 `gallery` 里手动看过，但只有少量单元测试，API 可能还会变。

## 快速开始

```rust
use gpui::{
    App, Application, Bounds, Context, Window, WindowBounds, WindowOptions, div, prelude::*, px,
    size,
};
use material_for_gpui::{Assets, init, prelude::*};

struct Demo;

impl Render for Demo {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let c = &cx.theme().colors;
        div()
            .size_full()
            .bg(c.surface)
            .text_color(c.on_surface)
            .p(px(24.0))
            .child(Button::new("hello", "Hello").on_click(|_, _, _| println!("clicked")))
    }
}

fn main() {
    // `with_assets(Assets)` 注册内置图标，用到 Icon / 带图标的组件时必须加。
    Application::new().with_assets(Assets).run(|cx: &mut App| {
        init(cx, 0x6750A4, ThemeMode::Light); // 种子色 + 亮/暗
        let bounds = Bounds::centered(None, size(px(600.0), px(400.0)), cx);
        cx.open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
            |_, cx| cx.new(|_| Demo),
        )
        .unwrap();
    });
}
```

运行完整示例：

```powershell
cargo run --example gallery
```

## 主题

`init(cx, seed, mode)` 会安装全局 `Theme`，之后用 `cx.theme()` 读取：

```rust
let t = cx.theme();
t.colors.primary;             // M3 颜色角色，如 on_surface_variant、surface_container_high
div().type_style(type_scale::LABEL_LARGE) // 文字刻度
shape::MEDIUM;                // 圆角刻度
elevation(2, t.colors.shadow) // 0-5 级阴影
```

运行时切换主题：用 `Theme` 的 `with_mode` / `with_seed` / `with_variant`（每个都会保留另外两项），然后 `cx.set_global(..)` 并 `cx.notify()`：

```rust
let theme = cx.theme().with_mode(ThemeMode::Dark);   // 亮 / 暗
let theme = cx.theme().with_seed(0x006A60);          // 换种子色
let theme = cx.theme().with_variant(Variant::Vibrant); // 换配色算法：TonalSpot / Vibrant / Expressive / Neutral ...
cx.set_global(theme);
```

**对比度**：单元测试对 4 种配色算法 × 12 个种子色（含纯红绿蓝黄青品红、浅黄、灰、纯黑、纯白）× 亮暗两种模式，检查组件实际用到的约 35 组文字 / 背景配对：正文文字 ≥ 4.5:1，边框、指示条、焦点环等非文字元素 ≥ 3:1，全部通过。禁用态按 WCAG 豁免，未检查。

**Outlined 输入框放在非 `surface` 的底色上**（比如卡片里）：浮起的标签会用底色在轮廓线上挖一个缺口，用 `.placed_on(Surface::ContainerHighest)` 告诉它底色是哪一层（`TextField` 和 `Dropdown` 都有），它会跟着主题变。

## 组件

| 类别 | 组件 |
|---|---|
| 按钮 | `Button`（Filled / Tonal / Elevated / Outlined / Text）、`IconButton`、`Fab`、`SegmentedButton` |
| 选择 | `Switch`、`Checkbox`、`Radio`、`Slider`、`Chip`（Assist / Filter / Input）、`Dropdown`（下拉选择） |
| 输入 | `TextField`（Filled / Outlined / Search；多行、密码、前后图标、字数统计、撤销）、`DatePicker`、`TimePicker` |
| 容器 | `Card`（可点击）、`Divider`（横 / 竖）、`ListItem`、`Carousel`、`Banner` |
| 导航 | `Tabs`、`NavigationBar`、`NavigationRail`、`NavigationDrawer`、`TopAppBar`、`BottomAppBar` |
| 浮层 | `Dialog`、`Menu`、`BottomSheet`、`SideSheet`、`Snackbar`、`Tooltip` |
| 反馈 | `LinearProgress`、`CircularProgress`、`Badge` |

### 使用约定

- **受控组件**：`Switch`、`Checkbox`、`Radio`、`Tabs`、`Navigation*`、`SegmentedButton` 都由你持有状态，传入当前值，在 `on_change` / `on_select` 里更新。
- **有状态的 entity**：`TextField`、`Slider`、`Dropdown`、`DatePicker`、`TimePicker` 自己持有状态，用 `cx.new(..)` 创建，通过 `cx.subscribe` 监听各自的事件（`TextFieldEvent`、`SliderEvent`、`DropdownEvent`、`DatePickerEvent`、`TimePickerEvent`），用 `.read(cx)` 取值。`TextField::new(window, cx)` 需要 `Window`。
- **浮层**（`Dialog`、`BottomSheet`、`NavigationDrawer`、`SideSheet`、`Snackbar`）：作为**不滚动**的 `relative()` 祖先的子元素，否则遮罩会随内容滚走。`Menu` 放在包着触发按钮的 `relative()` 元素里。
  - 只在显示时渲染：有进场动画，关闭时瞬间消失。
  - 始终渲染并用 `.open(bool)` 驱动：进场和退出都有动画（推荐）。
- `Button` / `IconButton` / `Fab` 支持 `.tooltip("...")`。
- 打开菜单的按钮要注意：点击菜单外部会先关闭菜单，同一次点击又落在按钮上会立刻重开。参考 gallery 里的 `just_closed`，在关闭后 250ms 内忽略按钮点击（`Dropdown` 已内置处理）。

### M3 Expressive 按钮

`Button` 和 `IconButton` 可以选择性地启用 M3 Expressive 的形状和尺寸。不设置时和原来完全一样（40dp 的全圆角）。

```rust
Button::new("a", "Save").size(ButtonSize::Large).shape(ButtonShape::Square)
Button::new("b", "Bold").shape(ButtonShape::Round).selected(self.bold)      // 切换按钮
IconButton::new("c", IconName::Favorite).size(ButtonSize::Medium).shape(ButtonShape::Round).selected(self.liked)
```

- `.size(..)`：`ExtraSmall` / `Small`（默认）/ `Medium` / `Large` / `ExtraLarge`，高度 32 / 40 / 56 / 96 / 136dp。
- `.shape(..)`：`Round`（全圆角）或 `Square`。方形按钮的圆角随尺寸为 12 / 12 / 16 / 28 / 28dp。**设置了 `.shape()` 才会有按下变形**：按下时圆角缩小到 8 / 8 / 12 / 16 / 16dp（圆形和方形都一样），松开时回弹。
- `.selected(bool)`（仅 `Button`，`Text` 变体除外）：变成切换按钮，使用规范里切换按钮的配色；状态由应用持有，在 `on_click` 里翻转。设置了 `.shape()` 时，选中的切换按钮还会把静止形状换成另一种（圆形变方形，方形变圆形）。`IconButton` 本来就有 `.selected(..)`，设置了 `.shape()` 后同样会换形状。
- 高度和三行圆角数值来自规范的 [Buttons 页](https://m3.material.io/components/buttons/specs)，正好落在圆角刻度上（`MEDIUM` / `LARGE` / `EXTRA_LARGE` / `SMALL`）。**每个尺寸的内边距、图标大小、文字样式没有对照规范核实**（规范页把它们画成图片）：`Small` 是原来的基础按钮，数值准确；其他尺寸是按 Expressive 的尺寸梯度推的。
- 没有做：窄 / 宽图标按钮、按钮组、分体按钮。

### 浮动工具栏

`FloatingToolbar` 是 M3 Expressive 的浮动工具栏（标准配色）：全圆角、`surface_container` 底色、64dp 高、项目间距 8dp、两端内边距 16dp（来自规范的 [Toolbars 页](https://m3.material.io/components/toolbars/specs)，容器形状在 Token 表里画的是圆）。它只是容器，用 `.child(..)` 放图标按钮、按钮或输入框，位置由你自己摆；`.corner(..)` 可以换圆角，`.height(..)` 可以换高度（默认 64）。

没有做：vibrant 配色、竖向布局、和 FAB 搭配。规范里工具栏项目的颜色（标准图标按钮用 `primary` 等）由调用方通过项目自己的变体决定，`IconButton` 的标准变体目前未选中时是 `on_surface_variant`。

### 动画

状态变化时会过渡（150–350ms，Material 的 emphasized decelerate 缓动）：Switch 手柄滑动、Checkbox / Radio / Chip / 分段按钮的选中态、Tabs 指示条（带位置和宽度的滑动）、导航指示器、TextField 标签上浮和指示线、悬停状态层。

动画中途改变目标值会从当前位置继续，不会跳回起点。浮层的进场 / 退出动画见上面的 `.open(bool)`。

### 键盘与涟漪

- `init()` 已绑定 `Tab` / `Shift-Tab` 在可交互组件间切换焦点；焦点在组件上时按 `Enter` / `空格` 等同点击。
- 焦点环（3px 的 `secondary` 色环）只在用键盘导航后显示，用鼠标点击后会隐藏。
- 模态浮层（Dialog、BottomSheet、NavigationDrawer、SideSheet）打开时焦点移入，`Tab` 不会跑到浮层外，`Esc` 或点击遮罩触发 `on_dismiss`。`Menu` 打开时焦点移入，`↑` `↓` 切换菜单项，`Esc` 关闭。
- `Tabs` 用 `←` `→` 在标签间移动焦点；`Slider` 获得焦点后可用 `←` `→` `↑` `↓` `Home` `End` 调整数值。
- 可点击组件按下时有涟漪：从按下位置扩散的圆形，按组件自己的形状（含每个角各自的圆角）几何裁剪。gpui 的裁剪遮罩只支持矩形，所以这里把圆和圆角矩形都转成多边形求交后再填充绘制。悬停状态层也由同一层绘制。

### TextField

```rust
TextField::new(window, cx).label("Notes").outlined().rows(3).max_rows(6)  // 多行：最少 3 行，最多 6 行后滚动
TextField::new(window, cx).label("Password").password()                    // 密码：圆点遮罩 + 显示 / 隐藏按钮
TextField::new(window, cx).label("Name").max_length(20)                    // 限长，并在下方显示 n/20
TextField::new(window, cx).leading_icon(IconName::Person).trailing_icon(IconName::Close) // 前后图标
```

- 事件：`Change`、`Submit`（单行 `Enter`，多行 `Ctrl/Cmd+Enter`）、`TrailingClick`（点击自定义尾部图标）。
- 多行里 `Enter` 换行，`↑` `↓` 按屏幕行移动，`Home` `End` 到行首 / 行尾，`Ctrl/Cmd+Home` `End` 到全文首尾，长行自动换行，滚轮滚动；单行文本过长会随光标横向滚动。
- `Ctrl/Cmd+Z` 撤销，`Ctrl/Cmd+Shift+Z` 或 `Ctrl+Y` 重做：1 秒内连续输入（或连续删除）合并成一步，粘贴、剪切、换行各自一步，输入法组合算一步。`set_text` 会清空撤销历史。
- 限长按"用户看到的字符"（字形簇）计数，不是字节数；超出的部分会被截掉。
- 光标每 530ms 闪烁，输入或移动光标后重新开始计时。

## 已知限制

- 没有 FAB 菜单（M3 Expressive 的新组件）；图标都是线性版本，没有选中时的实心变体；内置图标只有 20 来个，见 `assets/icons/`。
- `TextField`：没有单词级移动（`Ctrl+←` `→`）、双击选词，拖选超出边缘时不会自动滚动；多行时 `Home` `End` 按"硬换行"而不是屏幕上的软换行行移动；密码模式下禁用复制和剪切；输入法（IME）候选框的定位只在单行下验证过。
- `Menu` 无子菜单；`Slider` 无刻度和范围选择；`BottomSheet` 的把手只是装饰，不能拖动。
- `DatePicker` 是内嵌式月历，没有年份选择、日期范围和输入模式，月份名和星期是英文，"今天"取系统 UTC 日期；`TimePicker` 只有 12 小时制表盘，没有键盘输入模式。
- `Carousel` 是固定尺寸的单一布局，没有 M3 的 multi-browse / hero 变体。
- Switch 没有涟漪。
- 没有焦点恢复：关闭浮层后焦点不会回到触发它的按钮。
- 单元测试只覆盖纯逻辑（缓动、颜色插值、涟漪裁剪几何、日期运算、表盘角度）；渲染和交互靠 `gallery` 手动验证。
