# macOS 视频播放信号探针

这是 Expanse 视频播放离开判定的阶段 A 工具。它随独立的 Cargo 工程构建，输出只读诊断 JSONL，供人工标注的播放、暂停及静音状态交叉核对。 [需求设计](../../docs/Expanse_Video_Playback_Presence_PRD.md) · [阶段 A 验收记录](../../docs/Expanse_Video_Playback_Presence_Acceptance_Record.md)

## 从仓库根目录运行

```bash
cargo build --locked --manifest-path tools/video-presence-probe/Cargo.toml
mkdir -p tools/video-presence-probe/target/phase-a
tools/video-presence-probe/target/debug/video-presence-probe \
  --app '/Applications/哔哩哔哩.app' --case V01-window-audible \
  --samples 90 --delay 5 \
  > tools/video-presence-probe/target/phase-a/V01-window-audible.jsonl
```

在当前 Mac 的 GUI 会话打开播放器。`--delay` 为切换回播放器预留秒数，`--samples` 默认为 15，采样间隔为 1 秒。用不同 `--case` 标记播放、暂停、静音、全屏等操作，或在同一轨迹中另行记录实际操作时间。用进度条或已知媒体时间标注实际播放状态，观察阶段尽量不使用键鼠。`target/` 已被 Git 忽略，适合存放本机轨迹。

首行给出环境、选定 App 的包版本、用例和探针当前是否具备辅助功能信任。随后各行包含单调相对时间、采样耗时、选定包内可见的进程 ID、窗口 ID、窗口与显示器几何、会话标志、系统输入空闲秒数、默认输出设备活动、CoreAudio 进程输出和选定进程持有的电源断言计数。`observed_unix_ms` 是本轮采样开始时的墙钟，只用于与独立测试标记对齐。计算采样间隔用单调时间 `elapsed_ms`。辅助功能信任只查询状态，无权限请求，也不读取其他应用的辅助功能树。

- 进程按实际可执行文件所在的选定 App 包匹配，包外的 XPC 服务或音频守护进程不会自动归到播放器名下。
- `null` 表示未取得观测。旧系统缺少进程级 HAL 属性时，仍可观察设备级信号。若在受限或无 GUI 会话的环境读不到窗口、会话及设备信号，使用当前正常登录的 macOS 终端重测。
- 显示器休眠与 on-screen 窗口标志只是辅助证据。它们不能确认解锁、遮挡、媒体类型或时间线是否推进。探针不做正式播放分类，也不读取窗口标题、媒体 URL、音频样本、屏幕像素或输入内容。
