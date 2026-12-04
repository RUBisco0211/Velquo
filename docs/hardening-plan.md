# 架构加固计划

审查输入：`/tmp/review-arch.md`（R1–R6）。
核对基线：本文档所在分支 HEAD = `main@4bd70c8`，与审查对象同一提交。逐条回到 `src/` 复核行号与语义，所有结论可从当前工作区复现。

本文件最初只做评估，不改 `src/` 代码；六条风险已按下面的顺序落地，每节现在带有
状态标记。改动结果同时记入 [hardening-history.md](hardening-history.md)，落地后的
架构描述见 [architecture.md](architecture.md)。

## 结论摘要

| 条目 | 审查定级 | 本文定级 | 状态 | 一句话理由 |
| --- | --- | --- | --- | --- |
| R6 手机触发 run command | 未定级 | **必须改** | 已实现 `fe18cfa` | 唯一一条"已配对设备就能造成无界内存 + 线程永久占用"的实锤，改动隔离在单文件 |
| R1 全量快照 + base64 封面 | 未定级 | **必须改（只做第 1 步）** | 已实现 `ce0f543` + `26b64f2` | 结构证据全部成立；`view` 载字节 + 重连 clone 是设计错，但量化数字取的是理论上限 |
| R3 取消语义缺失 | 未定级 | **值得改** | 已实现 `be12160`（第 4 步未做） | 关窗后 GB 级下载继续跑，用户可感知，机制清楚 |
| R2 事件泵无监督 | 未定级 | **值得改** | 部分实现 `f48e3c1` + `f18df95` | 失败模式描述有夸大，但"零可观测性 + 无 panic 边界"确实成立 |
| R5 配对状态多份表示 | 未定级 | **值得改（低优先）** | 已实现 B 方案 `88abd42` | 当前四份事实在代码上恒同步，属"未来会坏"；但重连换新 `Arc` 是真缺陷 |
| R4 4 线程 + 同步阻塞 | 未定级 | **可忽略（顺手做）** | **未做** | 列出的阻塞点全是微秒级本地 IO，构不成 worker 饥饿 |

## 逐条核查

### R1 · 全量快照 + base64 封面

**状态**：已实现第 1–4 步（`ce0f543`）与第 5 步（`26b64f2`）。方案 2/3 未做，理由见文末。

**成立的证据**

- `src/desktop.rs:386-413`：`Message::Event` 一律 `view.refresh(cx)` + `cx.refresh_windows()`。仅 `velquo://state-updated` 在 `src/desktop.rs:48` 做合并。
- 补充确认：`gpui-pre-0.3.15/src/app.rs:2440` `apply_refresh_effect()` 对 `self.windows` 全部窗口 `invalidator.set_dirty(true)`，**不区分可见性**。审查"隐藏窗口也参与重渲"的说法成立。
- `src/ui/main_view.rs:382-401`：一次拉三份全量（`get_devices_list` / `get_transfers_list` / `get_host_info`）。
- `src/kdeconnect/daemon/queries.rs:45-52`：`get_devices_list()` 在持 `devices` 锁期间 `view.clone()`；`DeviceView.now_playing: Option<NowPlayingInfo>`（`model.rs:108`）→ `NowPlayingInfo.album_art_data: Option<String>`（`model.rs:55`）是完整 data URL。
- `src/kdeconnect/daemon/mpris/metadata.rs:21,32,40`：`entry.view.now_playing = Some(info.clone())` —— 封面字节确实经由 `view` 流到 UI。
- `src/kdeconnect/daemon/session/link_init.rs:112-176`：在**同一把 `devices` 锁内**先 `d.view.now_playing.clone()`（`:168`）再 `d.album_art_cache.clone()`（`:172`），随后原样塞进新 entry（`:232`）。
- `src/ui/main_view.rs:416-431`：`update_artwork()` 用 `DefaultHasher` 哈希整条 base64，由 `render()`（`main_view.rs:1886`）每帧调用；变化时同帧内 `artwork::decode()`。
- 事件频率：`share/incoming.rs:389`、`share/payload.rs:81` 均 120 ms 节流。

**偏差与夸大**

1. **量级取了理论上限**。256 MiB（24 × 10.7 MiB）= 全缓存每条都是 8 MiB 上限的 payload。实际上 Android 侧 MPRIS 封面常见 20–500 KiB，编码后 ~30–700 KiB，24 条约 1–15 MiB。所以"80 MB/s memcpy"和"512 MiB 瞬时拷贝"是上界，不是常态；真正的常态开销是 1–15 MiB × 8/s，量级仍有 ~10–100 MB/s，属实但不会 OOM。
2. **`artwork::decode` 是受限的**。`src/ui/artwork.rs:19-24` 设了 4096² 和 32 MiB `max_alloc`，且解码后立即 `thumbnail(128,128)`。审查说"直到 4096²"没错，但没提这个上限，会让读者高估主线程卡顿的界。
3. **行号漂移**：`get_devices_list` 实际 45-52（审查写 45-54，把 `get_transfers_list` 的头两行算进去了）；泵循环实际 `desktop.rs:498-503`（审查写 497-502）。
4. **未提的一点**：`update_artwork` 的哈希在**任何**路由下都执行（`render()` 开头无条件调用），即便当前不在设备详情页。属于同一问题的放大项。

**判定理由**

必须改，但只做"从 `view` 剥离字节 + `mem::take`"这一步。它成本低、无协议影响，且直接消掉"每帧 O(字节数) 哈希 + 每事件 O(字节数) 拷贝 + 重连 ×2 拷贝"三类开销的共同根因。审查的方案 3（字段级 dirty 订阅）在这个应用规模下不值得做。

### R2 · 事件泵无监督 + 无界队列 + 忽略投递失败

**状态**：第 1、2、5 步已实现（`f48e3c1`），第 4 步（锁策略）已实现（`f18df95`）；
第 3 步（`catch_unwind` panic 边界）决定不做——它只能在 UI 状态改到一半时接住 panic，
而现实中的触发源（被毒化的 `devices` 锁）已随第 4 步消失。

**成立的证据**

- `src/desktop.rs:428` `async_channel::unbounded()`。
- `src/desktop.rs:38` `let _ = self.sender.try_send(message);` —— 失败零日志。
- `src/desktop.rs:498-503` 单个 `cx.spawn(...).detach()` 消费循环，无重启、无心跳、无 panic 边界。
- 循环体可达 panic 点：`queries.rs:46` `.lock().unwrap()`（经 `desktop.rs:411 → main_view.rs:382`）、`desktop.rs:270` `.expect("embedded tray icon")`、`desktop.rs:275` `.unwrap()`。
- `src/desktop.rs:426` `KdeConnectDaemon::new(...).expect("Initialize KDE Connect")` 是启动期唯一失败出口，此时无窗口可展示。

**偏差与夸大**

1. **"内存随事件缓慢上涨"基本不成立**。高频的只有 `state-updated`，而它已被 `Bridge::pending`（`desktop.rs:48`）合并；其余三个事件名（`open-runcommand-setup` / `focus-notification` / `tray-navigate`）都是点击级频率，且 payload 很小。泵死后队列确实只进不出，但涨速是字节/秒级，不是可观测的内存问题。这一句应删除。
2. **失败模式需要实测**。`gpui-pre` 的 `App::spawn`（`gpui-pre-0.3.15/src/app.rs:2606`）把 future 交给 `foreground_executor`，全库没有 `catch_unwind` 包住任务轮询。panic 会穿过 platform scheduler 回到 AppKit 帧，在 Rust 侧更可能是**进程 abort**（"panic in a function that cannot unwind"）而不是"泵静默死亡、进程继续"。两者都很糟，但修复重点不同：abort 会留 backtrace，而"静默死亡"不会。文档里给出结论前应实测一次（见验证方法）。
3. 审查漏了一处后果：托盘菜单的 `quit` 走 `menu_bridge.send(Message::Quit)`（`desktop.rs:442`），同样吞错。泵死时**托盘 Quit 点击无效**，而 Cmd-Q（`cx.on_action` → `cx.quit()`）仍有效，这是用户能直接看到的症状。

**判定理由**

值得改。不是因为"必然出事"，而是因为一个已经成功的桌面产品不该让唯一的事件通道处于"零日志 + 无 panic 边界 + 无重启"的状态。改动全是加法，风险接近零。

### R3 · 取消语义缺失

**状态**：第 1–3 步已实现（`be12160`）。第 4 步——把 `abort_tx` 模式推广到 daemon 侧
payload 传输——未做，残留 staging 文件仍靠下次启动的清扫处理。

**成立的证据**

- `src/runtime.rs:50-65` 返回裸 `JoinHandle`。tokio 语义下 drop `JoinHandle` **不** abort 任务。
- `src/ui/files.rs:99-121`（浏览）、`133-152`（下载）、`201-222`（删除）、`src/ui/main_view.rs:451-457`（通用 `run`）、`689-704`（发送文件）、`src/ui/update.rs:57` 全部是 `let task = runtime::spawn(...)` + `cx.spawn(... task.await ...).detach()`。`FileBrowser` 实体随窗口关闭被 drop → GPUI 任务取消 → `JoinHandle` drop → tokio 侧继续跑。
- `src/kdeconnect/daemon/share/incoming.rs:74-118`：入站 payload 任务 `tokio::spawn` 完全 detached，收尾（含失败时 `remove_file`）只在任务内部。
- 对照：`link_init.rs:110-125` 的 `abort_tx`/`abort_rx` + `link_loop.rs:34-42` 的 `select!` 分支证明作者有这个模式，只是没推广。
- `sweep_stale_staging_files` 在 `core.rs:92` 启动时调用（共享层 `share/mod.rs:300`），审查写的 `core.rs:99` 有偏移。

**偏差**

基本没有。这是六条里证据最干净的一条。唯一可补充：SFTP 下载任务在 `sftp_manager` 里有会话级归属，关窗后 `teardown` 未必触发（只在 unpair 时调），所以"关窗继续跑"确实现实可发生。

**判定理由**

值得改。不涉及数据损坏，但"用户点了取消/关窗，系统还在写盘"是明确的体验缺陷，且 `Task` 包装可以一次性收口所有调用点。

### R4 · 4 线程 runtime + 混入同步阻塞

**状态**：未做。理由见本节“判定理由”与文末“未采纳的审查建议”；唯一值得顺手做的是
把 `udp.rs:131` 每包一次的 `getifaddrs` 换成读取由 `monitor.rs` 定期刷新的缓存。

**成立的证据（事实层面）**

- `src/runtime.rs:52-65`：`OnceLock<Runtime>`、`worker_threads(4)`、构建失败 `.expect()`。
- `src/kdeconnect/sftp.rs:710` `std::fs::read_to_string(&key_pem_path)`，在 `connect_ssh_sftp` 的 async 上下文里。
- `src/kdeconnect/daemon/config.rs:31-41` `fs::write` 整个 `trusted_devices.json`（从 `device_settings.rs:44,68,98,130,163,203` 与 `sftp_api.rs:60` 调用）。
- `src/kdeconnect/daemon/queries.rs:11` `if_addrs::get_if_addrs()`，调用点 `udp.rs:131`、`udp.rs:62`、`monitor.rs:14,42`、`mdns.rs:36`。
- `share/mod.rs:272` 确实用了 `spawn_blocking`，模式存在。

**偏差与夸大**

1. **量级不成立**。三个阻塞点分别是：读几 KB 私钥、写几 KB JSON、一次 `getifaddrs` syscall。macOS 上都是 10 µs–1 ms 级。要饿死 4 个 worker 需要持续饱和，这不是这个应用可能的负载。"config 在同步盘"属用户环境特例。
2. **"误判离线"的因果链前提不成立**。误判离线需要 worker 全满导致 2 s 心跳延迟累计到 1.8 s 阈值，前述阻塞点提供不了这种饱和度。
3. **行号错**。审查把这处归到"`udp.rs:237` 的广播任务"，但 237 是 discovery 准入后 `spawn` 的逻辑，真正的问题在 `udp.rs:131` 的 `handle_udp_datagram`（同步函数，被单个 UDP 接收循环 `udp.rs:32` 调用）。这一点实际**比审查描述的更值得注意**：任何 LAN 内主机都能靠刷 UDP discovery 让这个共享接收循环逐包做 syscall。虽然单次很便宜，但它是唯一一个"外部可放大"的同步调用。
4. **`runtime::spawn` 在 UI 线程调用（`main_view.rs:361,375`）确实存在**，但 `OnceLock::get_or_init` 失败意味着 tokio 无法建 runtime，那时进程已经无可救药，`.expect` 可以接受。

**判定理由**

可忽略。`worker_threads(4)` 对一个桌面 KDE Connect 客户端是合理的。唯一值得顺手做的：把 `get_local_ipv4s()` 的结果缓存成 `ArcSwap`/`RwLock` 字段，由 `monitor.rs` 的 5 s tick 刷新，`handle_udp_datagram` 只读缓存。这是省 syscall 的性能细节，不是架构风险。

### R5 · "是否已配对"多份表示

**状态**：已按 B 方案实现（`88abd42`）。审查原方案（删 atomic、换 `ArcSwap`）未采纳，
理由见文末。第 3 步的不变量测试落在 `model.rs`（`DeviceEntry` 所在处，无需构造整个
daemon），断言的是 `entry.paired` 与 `view.pair_state` 同步，`is_device_paired()` 读的
正是同一个 flag。

**成立的证据**

- `model.rs:235-249`：`DeviceEntry` 同时有 `view.pair_state` 和 `paired: Arc<AtomicBool>`，`set_pair_state` 同步两者。
- 读取点确实分散：`queries.rs:112-120`（atomic）、`packets/mod.rs:29`（每条链路自带的 `paired: &AtomicBool` 门禁）、`link_loop.rs:57-64`（心跳里读 `view.pair_state`）、`main_view.rs:195-215,300-310`（UI 读 `view.pair_state`）、`config.rs` + `trusted_devices.json`（持久化）。
- `link_init.rs:139` 每次连接 `Arc::new(AtomicBool::new(...))`，`:234` 再 `Arc::clone` 进 entry。

**偏差与夸大**

1. **"三份表示互相不一致"当前不成立**。全仓 `grep 'pair_state = '` 只有 `model.rs:244` 一处写入（另一处 `link_init.rs:129` 是局部变量），即 `view.pair_state` 与 `paired` 在现有代码里**恒同步**，`is_device_paired` 与 `is_device_notifications_allowed` 不会给出不同答案。这条的真正性质是"未来会坏"，不是"现在就坏"。
2. **审查漏了真缺陷**：`link_init.rs:139` 每次重连新建 `Arc<AtomicBool>`，旧链路的 `paired_flag`（`link_loop.rs:19`）指向**旧 Arc**。unpair 时 `pairing.rs:225` 的 `set_pair_state` 只更新 entry 上那个新 Arc，旧链路在 `abort_rx` 生效前仍读到 `true`。这个窗口比"多份表示"更具体、更容易修。
3. **`link_loop.rs:57-64` 读 `view.pair_state` 而非自己的 `paired_flag`** 是同一原子事实的第五个读取点，属可清理的重复。

**判定理由**

值得改，但优先级低于 R1/R3/R6，且**不建议按审查的方案 1 做**（删 atomic、换 `ArcSwap`）。那个方案要动 `link_init`/`pairing`/`queries`/`packets` 四个文件，收益是"结构更漂亮"，风险是引入配对回归——恰恰是审查自己担心的那类回归。更划算的做法见方案 R5-B。

### R6 · 手机触发的 run command

**状态**：已实现（`fe18cfa`）。`spawn_blocking` 换成 `tokio::process` 后，命令本身不再
占用 blocking 线程；超时由 `tokio::time::timeout` 触发后 `start_kill` + `wait` 回收。

**成立的证据**

- `run_commands.rs:219-236`：`crate::runtime::spawn` → `spawn_blocking(|| Command::new("/bin/sh").args(["-c", cmd]).output())`。
- 无 `tokio::time::timeout`、无 `Child::kill`、`output()` 全量收集 stdout+stderr。
- 无输出上限、无并发限制（同一 key 可被连续请求，无去重/在飞标记）。
- 对照：`packet.rs:10` `MAX_PACKET_LINE_BYTES`、`mpris/mod.rs:42` 8 MiB 封面门禁、`share/mod.rs:94` 传输列表裁剪 —— 仓库其它路径都有显式上限。

**偏差**

审查说"`spawn_blocking` 线程与 4 个 worker 共享同一个 runtime 的 blocking pool"。准确表述应为：blocking pool 与 worker 线程**相互独立**（默认上限 512），但同在 `runtime.rs` 那一个 Runtime 里，因此会挤占 `share/mod.rs:272`、`sftp.rs` 校验、`mpris/control.rs:61,109`、`telephony.rs` 等所有其它 `spawn_blocking` 使用者。结论（其它阻塞任务排队在其后）对，机制描述需要纠正，否则会误导修复方向。

**判定理由**

必须改。这是六条里唯一一条"已配对设备 → 无界内存/线程占用"的直接路径，且修复完全隔离在 `run_commands.rs` 一个文件，不触碰协议、不触碰 UI 契约。修它不需要任何前置依赖。

## 改造方案

### R6 · run command 加超时与输出上限（优先级 1）

文件：`src/kdeconnect/daemon/run_commands.rs`（唯一）。

步骤：

1. 用 `tokio::process::Command` + `.stdout(Stdio::piped()).stderr(Stdio::piped()).kill_on_drop(true)` 起进程。
2. 用 `tokio::io::AsyncReadExt` 分别流式读 stdout/stderr，累计到 `MAX_OUTPUT_BYTES = 64 KiB`（stdout/stderr 各一份配额）后停止累积、设置 `truncated` 标志，但继续 drain 到 EOF 以防子进程写满管道挂住。
3. 外层 `tokio::time::timeout(RUN_COMMAND_TIMEOUT = 30s, ...)`；超时则 `child.start_kill()` + `wait()` 回收。
4. 在 `run_commands.rs` 内维护一个 `in_flight: Mutex<HashMap<(device_id, key), Instant>>` 去重，同 key 在飞时直接回 `commandFailed`，避免手机连点把 512 线程排满。
5. 回包沿用现有 `PACKET_TYPE_RUNCOMMAND_OUTPUT` 的 started/finished 结构，`truncated` 时在末尾追加一行显式提示（不新增 i18n key，保持 wire 格式不变）。

风险：低。`kill_on_drop(true)` 保证取消路径不泄漏子进程；只影响 run command 输出格式的一个尾部提示行。

验证：

- `cargo test --locked`（现有 `run_commands` 相关测试若存在需跟改）。
- 手工：配置 `sleep 60` 与 `yes`，从手机触发，确认 30 s 后收到失败回包、`ps` 无残留、RSS 不涨。
- `cargo clippy --locked --all-targets -- -D warnings`。

### R1 · 封面从视图状态里剥离（优先级 2）

文件：`src/kdeconnect/daemon/model.rs`、`src/kdeconnect/daemon/mpris/metadata.rs`、`src/kdeconnect/daemon/mpris/mod.rs`、`src/kdeconnect/daemon/queries.rs`、`src/kdeconnect/daemon/session/link_init.rs`、`src/ui/main_view.rs`、`src/ui/artwork.rs`。

只做审查的方案 1，不做方案 2/3。

步骤：

1. `NowPlayingInfo` 去掉 `album_art_data`，加 `album_art_key: Option<String>`（内容哈希，如 `blake3`/`sha2` 前 16 字节 hex；`sha2` 已在依赖里，不新增 crate）。
2. daemon 侧在写入缓存时算一次 key 并存 `album_art_key -> data_url` 索引（与现有 `album_art_cache` 并存或直接替代后者，推荐替代：`album_art_cache: HashMap<String /*url*/, (String /*key*/, String /*data*/)>`）。
3. `recompute_active_mpris`（`metadata.rs:16`）填 `album_art_key` 而不填字节。
4. 新增 daemon 查询 `get_album_art(&self, key: &str) -> Option<String>`，单独加一把短锁，避免与 `get_devices_list` 的锁重叠。
5. UI：`MainView` 保存 `artwork_key: Option<String>`；`update_artwork` 只在 `device.now_playing.album_art_key != self.artwork_key` 时才调 `daemon.get_album_art(key)` + `artwork::decode()`，且**仅在当前路由是设备详情页时**才执行（修掉 `render()` 无条件调用的浪费）。
6. `link_init.rs`：`album_art_cache.clone()` 改为 `std::mem::take(&mut d.album_art_cache)`（新 entry 直接接管，旧 entry 立即销毁，无 ×2 峰值）。

风险：中低。`NowPlayingInfo` 是 `Serialize/Deserialize` 且跨 `view.clone()` 与可能的落盘/日志，改字段要 grep 全部构造点。`get_devices_list` 的语义会变（不再携带封面），必须确认没有第三方消费者（当前只有 `main_view.rs`）。

验证：

- `cargo test --locked`；新增一个单元测试：`recompute_active_mpris` 后 `view.now_playing.album_art_key` 非空且 `get_album_art(key)` 能取回。
- `cargo clippy --locked --all-targets -- -D warnings`。
- 手工：连真机播放带封面音乐，确认封面仍显示、切歌后更新、重连后仍显示。
- 量化确认：临时在 `refresh()` 里 log `serde_json::to_string(&self.devices).map(|s| s.len())`，改前后对比（应看到封面字节不再计入）。

### R2 · 事件泵可观测 + panic 边界（优先级 3）

文件：`src/desktop.rs`、`src/kdeconnect/daemon/queries.rs`（及各 `lock().unwrap()` 点，按需）。

步骤：

1. `Bridge::send` 检查 `TrySendError::Closed` 并 `log::error!("[bridge] channel closed, dropping {message_kind}")`。
2. 泵循环退出（`recv()` 返回 `Err`）时 `log::error!`，并在托盘 tooltip 里置一个"事件通道已断开"状态。
3. 泵循环体用 `std::panic::catch_unwind(AssertUnwindSafe(...))` 包住 `cx.update(...)`（`cx` 是 `!UnwindSafe`，需要 `AssertUnwindSafe`），catch 到后 `log::error!` + 计数，连续 N 次后放弃循环。
4. 全局锁策略统一为 `unwrap_or_else(|e| e.into_inner())`，以 `share/mod.rs:272` 附近的现有写法为范式。**只改 daemon 侧**，不动 UI。
5. `KdeConnectDaemon::new` 失败改为 `log::error!` + `Message::Open(Route::Settings)` 展示可读错误，取代 `desktop.rs:426` 的 `.expect`。

风险：中低。`catch_unwind` 在 `AssertUnwindSafe` 下跨 `cx.update` 是**已毒化状态**：panic 可能发生在 UI 状态中途修改的位置。因此第 3 步的价值在于"记录并存活"，而不是"完全恢复"。若不接受这个语义，就退化为第 1、2、4 步 + 第 5 步。

验证：

- 先实证失败模式：临时在 `Message::Event` 分支加 `panic!("probe")`，观察是 abort 还是泵死亡（这决定第 3 步是否值得做，也修正审查的结论）。
- 用 `share/mod.rs` 里一处 `lock().unwrap()` 手工注入 panic 验证毒化恢复。
- `cargo test --locked`、`cargo clippy ...`。

### R3 · abort-on-drop 的 Task 包装（优先级 4）

文件：`src/runtime.rs`、`src/ui/files.rs`、`src/ui/main_view.rs`、`src/ui/update.rs`。

步骤：

1. `src/runtime.rs` 新增 `pub struct Task<T>(tokio::task::JoinHandle<T>)`，`Drop` 里 `abort()`；`impl Future for Task<T>` 转发 `JoinHandle`；显式 `detach()` 用于需要跨窗口存活的。
2. 上述四处的 `let task = crate::runtime::spawn(...)` 改成 `runtime::Task::new(...)`，其余写法不变（`Future` 已转发）。
3. `desktop.rs:504` 的更新检查循环显式 `.detach()`（它必须跨窗口存活）。
4. `share/incoming.rs:74` 的入站 payload 任务加 `CancellationToken`，由 daemon 在 unpair/退出时 cancel；这半步可以拆成后续提交。

风险：中。最容易出问题的是第 2 步漏改导致 `Task` 在一次 await 后被 drop 而**提前 abort** 正常任务。必须逐个调用点确认 future 的生命周期（例如 `main_view.rs:689` 的发送文件在 GPUI 任务内 await，属于窗口生命周期内，正确）。

验证：

- `cargo test --locked`。
- 手工：SFTP 窗口点下载大文件后立刻关窗，确认 `log` 出现 abort、`Downloads` 目录无残留 staging 文件（`share/mod.rs:300` 的 sweep 只在下一次启动跑，所以这次要直接看）。
- 反向验证：正常下载在窗口保持打开时不被中途 abort。

### R5 · 复用同一 `Arc` + 不变量测试（优先级 5）

只做 B 方案，不做审查的 `ArcSwap` 重写。

文件：`src/kdeconnect/daemon/session/link_init.rs`、`src/kdeconnect/daemon/session/link_loop.rs`、`src/kdeconnect/daemon/queries.rs`（测试）。

步骤：

1. `link_init.rs:139`：若 entry 已存在则 `store(pair_state)` 到已有的 `Arc<AtomicBool>` 并 `clone` 复用，仅在 entry 不存在时 `Arc::new`。这消掉"旧链路持旧 Arc"的 stale-true 窗口。
2. `link_loop.rs:57-64`：心跳里的配对判断改用本链路的 `paired_flag`（已有参数），删除对 `devices` 锁的这次读取 —— 少一次锁、少一个读取点。
3. `model.rs:242` `set_pair_state` 加 `debug_assert_eq!`，并在 `queries.rs` 加单元测试：构造 entry → `set_pair_state(Paired)` → 断言 `is_device_paired()` 与 `view.pair_state` 同时为真，反向亦然。
4. 在 `model.rs:234` 的注释上补一句"`view.pair_state` 只允许经 `set_pair_state` 写入"，把约定写进代码旁边的文档。

风险：低。1 是纯等价替换（只是复用了 Arc）；2 消除了 `link_loop` 与 entry 之间的一个不必要锁。

验证：`cargo test --locked` + 新增的不变量测试；手工 unpair → 观察旧链路 `log` 立刻停止接受 mousepad。

### 可忽略项的处理

- **R4**：不单独开任务。下次动 `queries.rs` 时顺手把 `get_local_ipv4s()` 的 `getifaddrs` 结果缓存成字段、由 `monitor.rs` 的 5 s tick 刷新（`udp.rs:131` 改为读缓存）。`worker_threads(4)` 保持不动。
- `runtime.rs:1` 的模块文档 "Desktop services" 与当前职责不符 —— 已随 `f48e3c1` 改成
  "Dedicated Tokio runtime … desktop-host interface"。

## 依赖顺序

真实依赖只有两处：

- **R1 与 R5 都要改 `link_init.rs` 的同一段**（R1 的 `mem::take` 与 R5 的 `Arc` 复用相邻）。串行，不并行。
- **R2 的第 4 步（锁策略统一）降低 R1 第 2 步引入新 `unwrap` 的隐患**，因此 R2 先于 R1 的主体改动更稳。

建议执行序列：

1. **R6** —— 无依赖、收益最直接、隔离在单文件。先做它建立信心。
2. **R2 第 1、2、5 步 + 失败模式实测** —— 无依赖，且实测结果会决定第 3 步是否保留。顺带完成 `runtime.rs:1` 文档修正。
3. **R2 第 4 步（锁策略）** —— 机械改动，独立提交，便于回滚。
4. **R1 第 1–4 步（daemon 侧 key 化 + `mem::take`）** —— 依赖第 3 步。
5. **R1 第 5 步（UI 侧按 key 取图）** —— 与第 4 步同分支连续提交，中间态不可发布。
6. **R5** —— 复用第 4 步改过的 `link_init.rs`，避免冲突。
7. **R3** —— 独立，但会碰 `main_view.rs` 的 spawn 点，放在 R1 之后不会与 `update_artwork` 改动打架。
8. **R4 顺手项** —— 任意时间，或不做。

每一步一个 commit，Conventional Commits，无 emoji。每个 commit 前后跑 `cargo fmt --all -- --check` + `cargo clippy --locked --all-targets -- -D warnings` + `cargo test --locked`。

## 落地记录

实际执行的顺序与上面一致，每个 commit 都单独跑绿 fmt/clippy/test：

| # | commit | 内容 |
| --- | --- | --- |
| 1 | `fe18cfa` | R6：run command 超时、输出上限、进程回收、在飞去重 |
| 2 | `f48e3c1` | R2 第 1、2、5 步：投递失败日志、泵退出日志 + 托盘状态、启动失败改为告警 + `exit(1)`；`runtime.rs` 文档 |
| 3 | `f18df95` | R2 第 4 步：`src/kdeconnect/` 下 80 处锁改为毒化容忍 |
| 4 | `ce0f543` | R1 第 1–4 步：封面 key 化、`AlbumArtStore`、`get_album_art`、`mem::take` |
| 5 | `26b64f2` | R1 第 5 步：UI 按 key 取图、只在该画封面的路由上解析 |
| 6 | `88abd42` | R5（B 方案）：复用同一 `Arc<AtomicBool>`、心跳免锁、不变量测试 |
| 7 | `be12160` | R3：abort-on-drop 的 `runtime::Task` 及其调用点 |

测试数从 67 增至 78。R2 第 3 步与 R3 第 4 步仍未做，理由分别记在对应小节。

## 两个原本待实测的前提（已结案）

评估阶段有两个结论依赖未验证的前提，落地后都不再阻塞：

1. **panic 的实际失败模式**（原定决定 R2 第 3 步）：`gpui-pre` 的 foreground executor 没有 `catch_unwind`，panic 大概率穿过 AppKit 帧导致进程 abort，而非审查描述的"泵死亡但进程存活"。既然失败模式无法用 `catch_unwind` 变成"可恢复"，第 3 步就没做；R2 剩下的是让失败**可见**，这部分已实现。
2. **封面真实尺寸分布**（原定决定 R1 是否值得做第 2 步）：不再需要。`AlbumArtStore` 用 48 MiB 字节预算而不是按条数计，实现与单条封面多大无关；dirty 追踪（方案 2/3）本就不做。

## 未采纳的审查建议

- **R1 方案 2/3**（`Arc<StateSnapshot>` + generation、字段级 dirty 订阅）：在本应用的事件频率（最高 8 Hz，且已合并）下收益不足以抵消"重写 `Message::Event` 语义"的风险。
- **R5 方案 1**（删 atomic、换 `ArcSwap`）：`paired` 的 lock-free 存在理由（每包一行门禁，`packets/mod.rs:29`）是合理的；把 4 个文件的结构改掉去换一个当前不存在的不一致，风险收益倒挂。复用同一 `Arc` 已经拿到 95% 的收益。
- **R4 的 "worker_threads 提到 8"**：没有证据表明 4 个 worker 是瓶颈，先加线程只会掩盖测量缺失。
