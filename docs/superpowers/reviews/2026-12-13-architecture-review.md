# Diana 七阶段架构复盘

> 后续进展：下文保留复盘时的结论。[阶段 8](../plans/2026-12-13-architecture-refactor.md) 已修复四项问题，并将复现用例及 Git 保存协调测试纳入 [save_actions.rs](../../../crates/diana-app/src/workspace/tests/save_actions.rs)。无需再手动复制附录代码。

2026-12-13 · 对照 `6406311`（整理前）和 `0923c40`（阶段 7）

**建议暂停继续拆文件，先修复保存和文件操作之间的四个问题。** 两个问题可能丢失未保存的编辑，另两个会中断自动保存或误报冲突。四项都在临时笔记库的 GPUI 测试中复现。本次仅审查，尚未修复。整理前的代码已有相似路径，未在旧版本重跑，不能断定问题由这次重构引入。

## 哪些边界已经有效

| 范围 | 入口行数变化 | 实际收益与剩余问题 |
| --- | ---: | --- |
| 阶段 1–5 · Workspace | 11,448 → 1,096 | 侧边栏、浮层、动画、索引和笔记会话有明确归属。文件操作仍可以直接取消会话计时器或关闭当前笔记。 |
| 阶段 6 · Editor | 7,801 → 714 | 编辑命令和交互分离。核心编辑逻辑留在 diana-core，递归测试约束编辑器对组件库的依赖。 |
| 阶段 7 · 设置 | 4,252 → 1,968 | 七个页面独立构建，仅创建当前页面的控件。共享偏好、字体和窗口逻辑仍集中在入口。 |
| 阶段 7 · 应用层桌宠 | 818 → 154 | 行为、计时、交互和渲染独立。核心层的 pet.rs 含大量精灵数据，不能按总行数判断逻辑复杂度。 |
| 阶段 7 · 布局与绘制 | 3,171 → 770 和 3,893 → 2,064 | 布局缓存、可见区域填充和坐标映射可以分开排查。element.rs 仍集中控制绘制顺序，方便核对叠层。 |

行数按两个提交中的入口文件统计，包含注释和原先内嵌的测试，不代表总代码量或性能变化。下文源码路径相对 `crates/diana-app/src/`，行号以 `0923c40` 为准。

## 最值得修的四个问题

以下为工作区方法级复现。使用 `workspace/tests/mod.rs` 中的 `open_vault`、`open_note` 和 `type_text`，在临时目录创建内容为 A 的 a.md。输入 X 后正文应为 XA。测试通过 GPUI 调度控制操作顺序，未通过真实窗口测量触发概率。

### P0 · 第二次切库能绕过保存失败

在 a.md 输入 X，调度到空闲，外部将磁盘文件改为 external。连续调用两次 `switch_vault` 指向另一有效临时库。第一次被拒绝，第二次成功切走，旧会话关闭，XA 未保存。测试直接调用切库方法，未模拟冲突弹窗对鼠标操作的限制。

- 根因见 `workspace/navigation.rs:328–355` 和 `workspace/persistence.rs:110–145`。窗口关闭与切库共用 `can_close`。第一次写入失败会设置 `close_warned`，后续调用可直接放行。界面文案只提示再次关闭会丢弃编辑。
- 修复要求为只有明确的窗口关闭流程可消费放弃修改的确认。切库、重命名和移动必须等到保存成功或用户明确处理冲突。重复请求应保留原库、编辑器、未保存正文和外部文件。

### P0 · 重命名完成时丢弃操作期间的编辑

打开 a.md，调用 `perform_rename` 改为 c，后台任务返回前再输入 X。等待调度完成，c.md 存在，但重新打开的编辑器显示 A，预期为 XA。

- 根因见 `workspace/file_ops.rs:410–476`。回调使用发起时的 `open` 布尔值决定关闭当前会话，未核对当前编辑器和文本版本。后台还可能重写链接，不能把旧内存快照直接覆盖到新文件。
- 若操作期间允许编辑，完成后要保留新编辑并正确更新目标路径及磁盘基线。也可以在该笔记路径变更期间明确暂停编辑并显示状态。需要验证失败时恢复编辑、期间切换到另一笔记时不关闭新会话。
- 文件夹重命名、移动、删除有相似回调，建议逐项验证。这里只复现了单笔记重命名。

### P1 · 重命名其他笔记取消当前笔记自动保存

另建 b.md。在 a.md 输入 X，确认自动保存计时器存在。将无关联的 b.md 改为 c，等待完成并推进测试时钟两秒。c.md 已存在，a.md 仍为 A，预期为 XA。内存中的编辑仍可通过后续保存写入。

- `workspace/file_ops.rs:421` 无条件清空当前会话的 `save_timer`。同文件第 242、350、548、643、764 行也应检查目标归属。
- 只允许影响当前笔记的操作调整其保存任务。补测无关笔记改名、移动和删除，等待超过自动保存延时后直接检查磁盘内容。

### P1 · 目标库打开失败后，当前笔记误报冲突

在 a.md 输入 X 后切换到不存在的目录。切库失败，磁盘已写入 XA。未再编辑或修改磁盘，执行 `flush_save` 后状态变成 Conflict，预期为 Saved。

- `workspace/persistence.rs:132` 的同步写入成功后只返回 true，未调用 `mark_saved`。随后 `workspace/navigation.rs:332` 打开目标库失败，旧编辑器继续持有旧哈希。已有 `switching_to_a_missing_folder_changes_nothing` 未打开并修改笔记。
- 可先验证目标库，再执行切换前保存。任何成功写入后仍保留会话的分支，都要同步已保存文本、磁盘哈希和保存状态，复用 `finish_save` 的成功处理规则。

## 下一轮建议

1. **先收紧保存规则。** 分开窗口关闭确认与普通操作前保存，覆盖上述切库场景。保留原有的写入期间继续输入、最后一次切换请求优先和失败取消切换测试。
2. **再处理文件操作。** 参考 `workspace/session.rs:68–114` 的请求身份检查、`workspace/watching.rs:148–153` 的编辑器及版本检查。异步返回时分别判断是否仍在原库、是否仍操作同一笔记、期间是否有新编辑。磁盘已改名时还要刷新目录并处理路径映射，单纯忽略回调不够。
3. **补齐阶段 4 验收。** 原计划仍有未勾选项。已有测试覆盖外部更新、冲突和保存失败，但未找到贯穿 `GitPanelEvent::FlushSave → resume_git → GitPanel::saved` 的行为测试。用本地临时仓库或记录回调次数的替身，验证写入完成前不启动、成功只启动一次、失败或仍有未保存编辑时不启动且解除忙碌状态。
4. **按数据决定性能工作。** `editor/mod.rs:455–465` 按文本版本缓存 Markdown，版本变化时同步解析全文。布局的可见区域填充不能省掉这次解析。建议用含表格及代码块的 100 KB、1 MB 文档，分别测量连续输入到下一帧的中位数和 P95，区分解析、布局与绘制耗时。本轮没有基准数据，暂不做异步解析改造。

保留现有单 Workspace 和 NoteSession。建议等保存回归通过后再考虑多标签或分屏。阶段 7 记录的 Windows 无障碍线程异常仍需单独跟踪，本次未复测。

## 附录 · 可重复运行的四个测试

本轮在 Windows 上使用隔离的临时库运行以下四个测试，四个保护性断言均失败。移除临时测试后，格式检查、全目标 Clippy 和原有 677 个测试（应用 308、核心 369）均通过。没有修改应用代码或真实笔记。

将以下代码放到 `crates/diana-app/src/workspace/tests/mod.rs` 的模块顶层，执行 `cargo test -p diana-app review_probe_`。这些断言描述期望行为。若采用重命名期间暂停编辑的方案，第四个测试应改为模拟输入并验证暂停和恢复，而非直接调用底层编辑方法。

```rust
#[gpui::test]
fn review_probe_switch_twice(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"A")], cx);
    open_note(&f, "a.md", cx);
    type_text(&f, "X", cx);
    cx.run_until_parked();
    fs::write(note(&f, "a.md").path, b"external").unwrap();
    let other = tempfile::tempdir().unwrap();
    assert!(
        !f.ws
            .update(cx, |w, cx| w.switch_vault(other.path().into(), cx))
    );
    assert!(
        !f.ws
            .update(cx, |w, cx| w.switch_vault(other.path().into(), cx)),
        "second switch dropped session"
    );
}

#[gpui::test]
fn review_probe_missing_target(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"A")], cx);
    open_note(&f, "a.md", cx);
    type_text(&f, "X", cx);
    cx.run_until_parked();
    assert!(
        !f.ws
            .update(cx, |w, cx| w.switch_vault(f.dir.path().join("missing"), cx))
    );
    assert_eq!(fs::read(note(&f, "a.md").path).unwrap(), b"XA");
    f.ws.update(cx, |w, cx| w.flush_save(cx));
    cx.run_until_parked();
    assert_eq!(save_state(&f, cx), SaveState::Saved);
}

#[gpui::test]
fn review_probe_other_rename(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"A"), ("b.md", b"B")], cx);
    open_note(&f, "a.md", cx);
    type_text(&f, "X", cx);
    cx.run_until_parked();
    assert!(f.ws.read_with(cx, |w, _| w.session.save_timer.is_some()));
    f.ws.update(cx, |w, cx| {
        w.perform_rename(note(&f, "b.md"), "c".into(), cx)
    });
    cx.run_until_parked();
    cx.executor().advance_clock(Duration::from_secs(2));
    cx.run_until_parked();
    assert!(f.dir.path().join("c.md").exists());
    assert_eq!(fs::read(note(&f, "a.md").path).unwrap(), b"XA");
}

#[gpui::test]
fn review_probe_late_rename(cx: &mut TestAppContext) {
    let (f, cx) = open_vault(&[("a.md", b"A")], cx);
    open_note(&f, "a.md", cx);
    f.ws.update(cx, |w, cx| {
        w.perform_rename(note(&f, "a.md"), "c".into(), cx)
    });
    type_text(&f, "X", cx);
    cx.run_until_parked();
    assert!(f.dir.path().join("c.md").exists());
    assert_eq!(
        f.ws.read_with(cx, |w, cx| w
            .session
            .editor()
            .unwrap()
            .read(cx)
            .doc()
            .text()
            .to_owned()),
        "XA"
    );
}
```
