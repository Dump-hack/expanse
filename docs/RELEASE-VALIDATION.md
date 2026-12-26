# Expanse macOS 自签名验收

2026-12-07 · Apple Silicon · macOS 15.7.3 (24G419) · Xcode 26.2

## 工程和身份

- Tauri 配置与实际开发包一致。App 为 `Expanse.app`，显示和构建版本均为 `1.0.0`，Bundle ID 为 `io.github.dump-hack.yonder-lan-sync`，配置的最低系统目标为 macOS 10.15。双架构正式产物的 Mach-O 部署目标见下文。
- 实际开发包只有 `Contents/MacOS/yonder` 一个 Mach-O。资源含应用图标和简体中文系统名。应用未声明签名 entitlements，现有拓扑无 helper、framework 或 XPC。签名脚本保持 Hardened Runtime，发现新增嵌套代码或权限配置时停止，等待逐项审查。
- GitHub 插件查询 `Dump-hack/expanse` 的 Releases 返回空列表。已有 macOS CI 的临时签名与条件 Apple 签名流程保留，新的本地流程由发行脚本运行。
- 所有者指定的生产身份为系统钥匙串 `Expanse_sign`。公开证书及固定元数据保存在本机 `~/.config/expanse/system-signing-identity/`，私钥保留在系统钥匙串。证书为 RSA-4096、SHA-256 自签名、Code Signing EKU，有效期 7300 天，至 2046-12-02 05:56:46 UTC。该既有证书的 Key Usage 比脚本生成的新证书更广，预检只接受固定指纹。
- 生产证书 SHA-256 为 `0B42CFD4FD6A70180536121C6769F6BF4A86159F761EA0EE256B1527138D2CB1`。生产 DR 为 `identifier "io.github.dump-hack.yonder-lan-sync" and certificate leaf = H"647AB193A036CDCA1A53386FD709BBBDC01FA5B4"`。初次预检返回 `CSSMERR_TP_NOT_TRUSTED`。所有者为该证书设置信任后，正式签名的预检通过。
- 隔离测试身份为 `io.github.expanse.signing-test-fixture`，RSA-4096、SHA-256，有效期 7300 天，测试证书 SHA-256 为 `2BEABE1938FBAB2879FDCB27628272C0B0E2938A10CF99B4844CA7428710F520`。

## 执行证据

- 现有前端用例 `node --test src/js/*.test.mjs` 20 项通过。Rust 在允许本机回环连接的环境执行 `cargo test --locked --target aarch64-apple-darwin --manifest-path src-tauri/Cargo.toml`，261 项通过，3 项项目既有忽略。
- `./scripts/build-app.sh dev` 生成真实 arm64 开发包，通过 `codesign --verify --deep --strict`。`dev-dmg` 通过实际 `hdiutil create` 与 `hdiutil verify`。另从独立 Bundle ID 的 Expanse 开发包启动至初始化日志，随后关闭测试进程并清理隔离配置。
- 原构建脚本迁移到 `scripts/build-app.sh`。构建、普通 DMG 和正式 staging 使用同一 Tauri 命令及同一 `lockf` 锁。使用真实 arm64 Mach-O 和替代 Tauri 编译入口的隔离夹具，确认含空格的路径交接、两次并发构建串行、13 个负例及退出码保留。交互菜单及四种模式回归通过，夹具 DMG 使用系统工具创建和校验。编排故障注入通过 11 个负例及 1 个成功用例，覆盖密钥预检、测试失败、构建退出 42 透传、异常路径、旧签名、版本或标识错误和成功清理。
- 独立 Keychain 的临时 P12 导入、错误密码和错误容器拒绝均已验证。经所有者批准，测试期间临时设置信任，并把测试钥匙串追加到当前用户的搜索列表。临时身份通过 `sign-macos.sh` 签名 arm64 夹具 A 版 1.0.1 (101) 和 B 版 1.0.2 (102)。两版通过严格验签，证书和编译后的 DR 一致。修改已签名资源后验签失败，Ad-hoc 签名也被固定身份校验拒绝。
- `package-macos.sh --zip` 生成已签 B 版的 DMG 和 ZIP。DMG 校验、只读挂载重新验签和卸载通过。ZIP 解包后重新验签通过，两个安装包的 SHA-256 校验通过。A 和 B 在同一隔离安装位置替换后都可执行。另以打包夹具复测禁止覆盖与挂载时验签失败清理。
- 测试结束后恢复当前用户信任和钥匙串搜索列表，导出的信任设置、搜索顺序和默认钥匙串与原状态一致。撤销临时信任后，同一个原始测试 App 的系统严格验签返回 `CSSMERR_TP_NOT_TRUSTED`。本机 Gatekeeper 评估原已停用，因此不能将 `spctl` 结果作为默认防护验收。

## 1.0.0 本机正式打包

- 2026-12-07 在 Apple Silicon Mac（macOS 15.7.3）从 `99b7605` 的 App 源码和本地发行脚本构建。运行 `release-macos.sh`，选择系统钥匙串里的 `Expanse_sign` 和已固定的公开证书基准。正式构建前复跑前端和 Rust 测试，分别有 20 项和 261 项通过，另有 3 项既有 Rust 测试按配置跳过。
- 单独的 staging App 通过严格验签、固定证书和 DR 比对。共享 Cargo 产物保持无 App bundle 签名。发行脚本校验 DMG 并只读挂载，挂载中的 `Expanse.app` 再次通过验签，随后卸载。正式 App 的显示版本和构建版本为 `1.0.0`，架构为 arm64。
- 交付文件为 `dist/expanse-1.0.0-arm64/Expanse_1.0.0_arm64_release.dmg`，3,556,686 字节。最终目录的 `shasum -a 256 -c SHA256SUMS.txt` 通过。DMG 的 SHA-256 为 `9d96809c8299b69a6019e756d57c5d61d37ce0e1d8c3ffea4461e273abbfa00f`。产物保留在本机，尚未公开发行。本轮验收覆盖正式签名和安装包校验，实际安装和运行待验。

## 1.0.0 双架构正式打包

- 2026-12-07 在 Apple Silicon Mac（macOS 15.7.3，SDK 26.2）验证 `install-dev-deps.sh --release-targets` 能准备两套 Rust 目标。正式入口在宿主机运行前端和 Rust 测试，分别有 20 项和 261 项通过，另有 3 项既有 Rust 测试按配置跳过。原生 `build-app.sh dev` 实际构建成功，arm64 开发包通过严格验签。
- 正式入口分别调用 Tauri 编译 `aarch64-apple-darwin` 和 `x86_64-apple-darwin`，构建并检查两个独立 App。共享 Cargo 产物均保持无 App bundle 签名。两个暂存 App 均使用系统钥匙串 `Expanse_sign` 签名，随后各自生成 DMG。两份镜像通过完整性校验，只读挂载后均通过固定证书和 DR 验签，实际 Mach-O 架构与文件名一致。
- 交付目录为 `dist/expanse-1.0.0/`。最终目录的 `shasum -a 256 -c SHA256SUMS.txt` 校验通过。旧的单独 arm64 目录保留且重新核对通过。
- 隔离测试验证了错配架构的暂存 App 会被拒绝。模拟第二次构建失败时，脚本保留退出码，清理暂存，签名和打包均未执行。额外验证了双架构 `--zip` 的四个文件共用一份校验清单，以及重复架构和第二个镜像验签失败时的清理。
- 双架构正式包仅保存在本机。Intel 版为交叉编译，尚未在 Intel 实机上安装运行。Mach-O 部署目标来自 `vtool -show-build`，实际兼容性仍需对应系统实测。

| DMG | Mach-O 架构 | Mach-O 最低 macOS | 字节数 | SHA-256 |
| --- | --- | --- | ---: | --- |
| `Expanse_1.0.0_arm64_release.dmg` | arm64 | 11.0 | 3,556,365 | `41b38f7e049c8e752f108650aacb50fa5052442f7dfe5473626a22b60354920e` |
| `Expanse_1.0.0_x86_64_release.dmg` | x86_64 | 10.15 | 3,912,867 | `8d81ef732e853ed99cf0aa24052bb1290aea16a857f9c5a717f180505303588f` |

## 1.0.0 Apple Silicon 本机更新

- 2026-12-07 在 Apple Silicon Mac（macOS 15.7.3）从 `03686e0` 与工作区的托盘页签改动构建 arm64 正式 App。JavaScript 23 项和 Rust 266 项通过，另有 3 项 Rust 测试为既有忽略。使用系统钥匙串中的 `Expanse_sign` 签名，DMG 完整性和挂载验签通过。
- 本次产物为 `dist/expanse-1.0.0-arm64-local-20261207-181758/Expanse_1.0.0_arm64_release.dmg`，3,521,760 字节，SHA-256 为 `6f9d0b10ae0c838fc3cded662adec8f3cdf7ed8c0ccf76d3f98c972099da0852`。
- 从「关于 → 退出憩眺」正常退出旧版，将 DMG 内的已验签 App 原位替换到 `/Applications/Expanse.app`，并在用户目录的 `Expanse Backups` 保留旧版。安装后核对固定证书、DR、实际运行路径和新包可执行文件的 SHA-256。更新前后设置文件逐字节一致，新实例继续原有倒计时并显示今日统计。

## 1.0.0 Intel 单架构正式打包

- 2026-12-07 在 Apple Silicon Mac（macOS 15.7.3）从 `d5e5bc3` 交叉编译 Intel 正式 App。宿主机 JavaScript 23 项和 Rust 266 项通过，另有 3 项 Rust 测试为既有忽略。使用系统钥匙串中的 `Expanse_sign` 签名，镜像完整性、只读挂载后的固定证书与 DR 校验均通过。
- 产物为 `dist/expanse-1.0.0-x86_64-20261207-184000/Expanse_1.0.0_x86_64_release.dmg`，3,878,197 字节，SHA-256 为 `a5c633f063a79ed75496c1cb2e0a36ca2dafded53d794c805386017d635fbe55`。包内 Mach-O 为 `x86_64`，声明的最低 macOS 为 10.15。Intel 实机安装和启动待验。

## 1.0.0 com.expanse 双架构正式打包

- 2026-12-07 在 Apple Silicon Mac（macOS 15.7.3，SDK 26.2）从 `88c3cc9` 构建两种架构。JavaScript 23 项、Rust 266 项通过，另有 3 项既有 Rust 测试按配置忽略。系统钥匙串中的 `Expanse_sign` 证书与旧标识的公开基准一致，新指定要求绑定 `com.expanse`。
- 两份产物位于 `dist/expanse-1.0.0-com.expanse/`，镜像完整性与 `SHA256SUMS.txt` 校验均通过。只读挂载后，两个 App 的标识为 `com.expanse`，显示版本与构建版本均为 `1.0.0`。分别核对 Mach-O 架构、固定证书、指定要求及 Hardened Runtime 后卸载。
- 本轮验收覆盖包体和签名。产物留在本机，Intel 实机安装和启动待验。

| DMG | Mach-O 架构 | Mach-O 最低 macOS | 字节数 | SHA-256 |
| --- | --- | --- | ---: | --- |
| `Expanse_1.0.0_arm64_release.dmg` | arm64 | 11.0 | 3,521,686 | `2b0b40d94d7584572ddfb9a9c88887e3fa1622489bb858abdf6fc2992b49df54` |
| `Expanse_1.0.0_x86_64_release.dmg` | x86_64 | 10.15 | 3,878,232 | `842a9b9ba0a688ca548f3f810f57dd0f0f635687319e9ba04e8b9f5824545aca` |

同日从上述 arm64 DMG 在本机安装到 `/Applications/Expanse.app`。安装开始时该位置为空。安装前后验签通过，已安装可执行文件与镜像一致。实机从「应用程序」启动，Launch Services 报告运行中的 Bundle ID 为 `com.expanse`，显示名为「憩眺」，应用已在新资料目录写入运行状态。

## 验收状态

状态按 v1.4 指南记录。夹具的测试范围在证据中单独注明。

| 编号 | 状态 | 证据或待验项目 |
| --- | --- | --- |
| T01 | PASS | 重复初始化保留原始文件，并发只产生一套身份，缺件停止 |
| T02 | PASS | 脚本生成 RSA-4096，公私钥匹配，拒绝 RSA-2048 |
| T03 | PASS | 核对 SHA-256 签名、代码签名 EKU、7300 天期限与证书指纹 |
| T04 | PASS | 临时 P12 成功导入并完成实际签名，错误密码和容器被拒绝 |
| T05 | PASS | A/B 夹具固定叶证书和 DR 一致，两版均满足同一验签要求 |
| T06 | PASS | RSA 签名夹具严格验签通过，篡改资源后失败 |
| T07 | PASS | 发行验签拒绝 Ad-hoc，打包入口未留下产物 |
| T08 | NOT APPLICABLE | 当前 App 无嵌套代码，额外 Mach-O 夹具按预期拒绝 |
| T09 | PASS | 正式 arm64 和 x86_64 DMG 均通过镜像校验和挂载后验签，夹具另验证了双架构 ZIP 解包 |
| T10 | PARTIAL | A/B 夹具及本机 1.0.0 同版本替换均通过。实际 Expanse 的设置、倒计时和今日统计延续，跨版本更新待验。 |
| T11 | PASS | 身份校验、构建或挂载后验签失败停止，不生成发行包 |
| T12 | PASS | 双架构正式产物包含两个请求的 DMG 和同一份 SHA-256 清单，校验通过 |
| T13 | PASS | 临时私钥和 P12 在仓库外，工作区与产物白名单核对通过 |
| T14 | NOT RUN | 损坏 P12 已从原密钥和证书重建，固定指纹不变，重建容器导入和签名待验 |
| T15 | NOT RUN | 本机评估已停用，干净 Mac 的下载隔离及 Gatekeeper 操作待验 |
| T16 | NOT RUN | 两版本升级前后的 TCC 授权连续性待验 |
| T17 | NOT RUN | 在 macOS 15.7.3 Apple Silicon 上完成双架构编译和验签，Intel 实机及其他支持系统待验 |
| T18 | PASS | 临时信任和搜索列表恢复，导出信任、搜索顺序、默认钥匙串均与测试前一致 |
| T19 | PASS | 正式文件名和内层 App 的 plist 版本一致。夹具验证不覆盖既有目录 |
| T20 | NOT RUN | 本地维护步骤已记录，所有者尚未完成正式演练 |
| T21 | PASS | 原 Tauri 编译和共享缓存保留，实际 dev、dev-dmg 与锁的夹具测试通过 |
| T22 | PASS | 夹具验证并发、旧产物、参数、失败退出码及单行绝对路径契约 |
| T23 | PASS | 两个架构的正式 Tauri 产物在各自的 staging 签名，分别生成 DMG 并挂载重新验签 |
| T24 | PASS | 真实 dev、dev-dmg 和隔离 Tauri 替代夹具的菜单、四模式回归 |
| T25 | PASS | 两份正式产物的 bundle 名与 plist 版本一致，两个文件名各自匹配实际架构 |
| T26 | PASS | README、AGENTS、贡献指南和 CI 使用新入口。旧名仅见于指南或历史证据 |
| T27 | PASS | 编排负例保留失败状态，拒绝异常 staging 输出并清理 |

首次公开发行需完成上述 P0 剩余项。该流程的操作与恢复入口见 [本地发行文档](RELEASE.md)。

## 2026-12-07 · Windows ARM64、x64 与 macOS 登录项

在 Apple Silicon Mac（macOS 15.7.3）用 Tauri、LLVM/LLD、cargo-xwin 0.24.2 和 NSIS 3.13 交叉编译。运行环境为 Parallels Desktop 上的 Windows 11 Enterprise ARM64，系统构建 26300，WebView2 158.0.4370.33。

| 场景 | 结果与证据 |
| --- | --- |
| ARM64 EXE | NSIS 安装退出码为 0。包内和已安装主程序的 SHA-256 一致，PE Machine 为 `0xAA64`。从桌面快捷方式启动后可进入中文主界面，从「今天」暂停、恢复，启动全屏休息并提前结束。 |
| x64 EXE | 在 Windows 11 ARM 的 x64 仿真环境安装，退出码为 0。已安装主程序与包内 SHA-256 一致，PE Machine 为 `0x8664`，进程打开可响应的憩眺窗口。Intel/AMD x64 实机待验。虚拟机随后恢复 ARM64 版。 |
| Windows 托盘左键 | 修复前 20:57:45 收到左键并创建卡片，窗口同一毫秒内先聚焦、短暂失焦、再聚焦，尚未布局便被关闭。修复后 21:01:54 单击触发布局、显示与聚焦，直到 21:02:06 才记录到失焦。本次依据原生运行日志核对开合，卡片内统计、月历及多屏、高 DPI 尚待逐项目视验收。 |
| 跨系统设备同步 | Windows 主界面显示「设备同步」及 Parallels 网络接口。单独运行双设备测试，Mac 主机与 Windows ARM64 客户端通过真实 WSS 完成一次性凭据配对、双向消息交换及客户端重新加载凭据后的认证重连。双端测试通过。用户界面上的跨系统设置变更和附件同步仍待逐项验收。 |
| 设置备份与凭据 | Windows 两个架构的 Rust 套件均有 255 项通过，包含设置备份及 Windows DPAPI 凭据测试。当前用户加密的凭据可重新读取，明文替换会被拒绝。设置文件选择器、导入和导出交互待用一份实际备份复验。 |
| macOS 登录项 | `build-app.sh dev` 生成的主程序和 `CFBundleExecutable` 均为 `Expanse`。保留已有登录启动偏好的隔离 App 在原位置升级后，LaunchAgent 的 `ProgramArguments[0]` 从 `yonder` 更新为 `Expanse`，`--background` 保留。系统设置的历史条目和正式版安装后的显示仍待验证。 |

JavaScript 测试 23 项通过。macOS Rust 测试 266 项通过，4 项默认忽略，其中跨设备测试另行执行通过。原生 ARM64 和仿真 x64 两份 EXE 与安装包的 SHA-256 校验均通过。Windows 产物为未签名开发版，保存在 `dist/expanse-1.0.0-windows-arm64/` 和 `dist/expanse-1.0.0-windows-x64/`。

### 托盘三页等高和月历留白的 ARM64 开发版

从当前工作区交叉编译 `aarch64-pc-windows-msvc`，安装包保存在 `dist/expanse-1.0.0-windows-arm64-tray-layout/`。Parallels Windows 11 ARM64 虚拟机覆盖安装退出码为 0。已安装主程序与安装包内主程序的 SHA-256 一致，PE Machine 为 `0xAA64`。在 Windows 交互会话打开了可响应的「憩眺」窗口。此轮验证覆盖构建、安装和启动，Windows 托盘三页的视觉检查留待手动实测。

### Windows 托盘磨砂背景

从当前工作区交叉编译并覆盖安装 ARM64 开发版。已安装主程序的 SHA-256 与 NSIS 包内主程序一致。Parallels Windows 11 ARM64 在 96 DPI 下打开深色卡片，以同一黑白条纹背景对比前后截图。卡片内采样行的亮度峰谷差从 63.7 降至 13.7（8 位），卡片外缘采样行保持 251.8。点击统计页签和月历入口，三页均保留同一模糊背景和窗口高度。JavaScript 23 项通过，macOS Rust 266 项通过、4 项既有忽略。安装包位于 `dist/expanse-1.0.0-windows-arm64-tray-glass/`。

### Windows 主程序与启动项名称

Parallels Windows 11 ARM64 上从旧版覆盖安装新版，确认安装目录改用 `Expanse.exe`，旧版 `yonder.exe` 已移除。启动项 `Expanse` 的命令改为带引号的新路径，并保留 `--background`。在覆盖安装前临时禁用该启动项，安装后核对 `StartupApproved` 字节保持一致，再恢复虚拟机原来的启用状态。任务管理器「启动应用」已显示 `Expanse.exe`，状态为「已启用」。安装前后设置文件 SHA-256 一致。

ARM64 原生与 x64 仿真安装均通过，已安装主程序与对应 NSIS 包内 SHA-256 一致，PE Machine 分别为 `0xAA64` 和 `0x8664`。虚拟机最终恢复 ARM64 版并打开「憩眺」主窗口。JavaScript 23 项通过。安装包位于 `dist/expanse-1.0.0-windows-arm64-startup-name/` 和 `dist/expanse-1.0.0-windows-x64-startup-name/`。同时更新了工作流及仓库中的 SignPath 文件名，未执行远端签名或发布。

### Windows 安装包图标与语言

ARM64、x64 安装包的 PE 资源均包含 `icons/icon.ico` 的六个图标尺寸。两份安装包各含英语、葡萄牙语、西班牙语、法语、德语、简体中文和日语，Tauri 自定义安装文案对应条目齐全。已装旧版的 Windows 11 ARM64 虚拟机中，两份安装包均弹出七语言选择。ARM64 选择简体中文后显示中文欢迎页，x64 选择日语后显示日文欢迎页。Windows Shell 提取的 ARM64 安装包图标与已安装的憩眺图标逐像素一致，资源管理器在新下载目录显示新版图标。产物位于 `dist/expanse-1.0.0-windows-arm64-localized/` 和 `dist/expanse-1.0.0-windows-x64-localized/`。

## 1.0.1 正式构建验证

- `app/package.json` 提供发行版本，Tauri 直接引用。用隔离副本验证同步命令从 1.0.1 升到 1.0.2 后四处清单一致，故意改回单个 Cargo 字段时预检能报错。
- Apple Silicon 和 Intel 两份 DMG 均核对为 `com.expanse` 1.0.1，挂载后通过镜像、二进制架构和 `Expanse_sign` 签名验证。Intel Mac 实机启动未验证。
- Windows 11 ARM64 虚拟机依次安装并启动 x64 仿真版和 ARM64 原生版，安装包与主程序均为 1.0.1，可响应的主窗口显示「憩眺」。升级前后设置文件与启动命令一致，最后保留 ARM64 版。两份 Windows 安装包均为未签名的 Release 构建。
- JavaScript 23 项通过，macOS Rust 266 项通过、4 项既有忽略。四个安装包及通过复核的 `SHA256SUMS.txt` 位于 `dist/expanse-1.0.1/`。

### 2026-12-08 Expanse 开发预览

- macOS 本机的 Vite 托盘原型构建通过。`/api/expanse-stats` 返回预期结构，跨站请求返回 403，非 GET 请求返回 405。
- 在 macOS 用临时 Chrome 配置运行演示录制器。预览页显示 Expanse，实际 App 页面正常注入测试接口，版本接口返回 1.0.1，成功录制 14 帧。

### 2026-12-08 Expanse 运行与构建命名

- 在 macOS 15.7.3 Apple Silicon 上构建并验签开发版。macOS 的 App 元数据和两个 Windows 开发安装包均注册 `expanse://`。Windows 安装包分别解包核对 ARM64 和 x64 主程序。
- 在本机 macOS、Parallels Windows 11 ARM64 原生和 x64 仿真中启动隔离开发版。三个开发版均通过 `expanse://break` 发起休息，钩子收到 `EXPANSE_*` 环境变量，并写入 `expanse.log`。Windows 正式版开机启动登记与测试前一致。
- Rust 280 项通过、4 项既有忽略，涵盖新旧自动化链接。JavaScript 39 项通过。在 macOS 的临时工作目录中复验图标生成脚本的工具链回退，生成 17 个桌面图标，图像内容与仓库版本一致。

### 2026-12-08 Expanse 设置备份格式

- 在 macOS 15.7.3 Apple Silicon 的 WebKit 和 Parallels Windows 11 ARM64 的 WebView2 中，使用隔离开发版运行「关于」页的设置导出与导入处理。用旧格式测试文件确认导入被拒绝，用新格式导入设置和 CSS，修改休息间隔后立即导出。文件名以 `.expanse.json` 结尾，内容含最新的设置值、`expanse_backup` 标记和 CSS，重新导入能恢复刚导出的间隔。

### 2026-12-08 多设备协同后的四架构重建

- 从 `f59a2db` 重新构建 Apple Silicon 和 Intel DMG，以及 Windows 11 ARM64 和 x64 NSIS 安装包。构建前检查版本为 1.0.1。JavaScript 39 项、Rust 280 项通过，4 项既有 Rust 测试按配置跳过。
- 两个 DMG 通过镜像校验和只读挂载后的 `com.expanse`、架构及 `Expanse_sign` 签名校验。两个 Windows 安装包通过 NSIS 完整性检查，并核对安装器和包内主程序版本及主程序 PE 架构。Windows 安装包为未签名的 Release 构建。
- 产物及通过复核的 `SHA256SUMS.txt` 位于 `dist/expanse-1.0.1-f59a2db/`。本轮验证覆盖正式包构建、内容和签名，未重新安装运行这四个包。 [v1.0.1 变更日志](CHANGELOG-v1.0.1.md)

### 2026-12-08 四架构正式包最终重建

- 本轮构建输入与 `4fbc432` 的 `app/` 和 `scripts/` 一致。相对 `f59a2db` 的构建输入差异 SHA-256 为 `e854707583f0aba98c1429aff8c4711ca2011dda3d5da9fb9436b06e84c2f1e0`，含 Expanse 命名、新设置备份格式及托盘等高修复。JavaScript 40 项、Rust 280 项通过，4 项既有 Rust 测试按配置跳过。
- 在 Apple Silicon Mac 上重建并校验两份 DMG。挂载后分别核对 ARM64 和 x86_64 主程序、`com.expanse`、版本 1.0.1 和 `Expanse_sign` 签名要求。两个 Windows 11 EXE 通过 NSIS 完整性校验。解包后确认 ARM64 原生与 x64 主程序架构正确，安装器和主程序版本均为 1.0.1，均未附加 Authenticode 签名。
- 四份产物及核对通过的 `SHA256SUMS.txt` 位于 `dist/expanse-1.0.1-20261208/`。本轮正式包覆盖重建、解包和签名验证。安装和启动使用隔离开发版复验关键改动，正式包未覆盖安装。Intel Mac 实机和原生 x64 Windows 实机启动仍待验证。 [v1.0.1 变更日志](CHANGELOG-v1.0.1.md)

### 2026-12-08 设置导出使用系统保存窗口

- macOS 15.7.3 Apple Silicon 隔离开发版在「关于」页点击导出时显示系统保存窗口和默认文件名。复验取消后可重新导出，选择临时目录并点击「存储」后，确认备份写入该目录，文件格式标记为 `expanse_backup: 1`，保存了测试设置的 47 分钟工作间隔。
- Parallels Windows 11 ARM64 原生隔离开发版在「关于」页导出后，核对桌面生成的 `.expanse.json`，格式标记和 47 分钟测试设置一致。Windows x64 开发版在同一虚拟机的 x64 仿真下启动并打开「关于」页。Windows x64 与 Linux 的保存窗口流程待验证。
- JavaScript 42 项通过，覆盖保存成功前不提示、取消、写入错误及导入相邻功能。Rust 280 项通过，4 项既有忽略。

### 2026-12-08 设置导出另存为后的四架构重建

- 本轮构建输入与 `80abbea` 的 `app/` 和 `scripts/` 一致。相对 `89e044f` 的构建输入差异 SHA-256 为 `81024b04f22e86437da4c38fca5756b535be28dc6aeb77142fda53f7da8db072`。构建时 JavaScript 42 项、Rust 280 项通过，4 项既有 Rust 测试按配置跳过。
- Apple Silicon 和 Intel 两份 DMG 均通过镜像完整性校验，挂载后核对 `com.expanse`、1.0.1 版本、主程序架构及 `Expanse_sign` 签名。Windows ARM64 和 x64 安装包均通过 NSIS 完整性校验，解包后核对安装器及主程序版本与主程序 PE 架构。两份 EXE 均未附加 Authenticode 签名。
- 产物和通过复核的 `SHA256SUMS.txt` 位于 `dist/expanse-1.0.1-save-as/`。本轮使用隔离开发版验证交互，正式安装包完成结构、版本和签名状态检查。 [v1.0.1 变更日志](CHANGELOG-v1.0.1.md)

### 2026-12-10 视频保活分支的 arm64 正式打包

- 输入为 `codex/feat-video-playback-presence` 的 `ab5020e`，另修复 `video_presence/ax.rs` 三处调试日志在 release 中引用不可用宏的问题：仅新增 `debug_assertions` 条件，检测逻辑保持原实现。首次 release 编译复现 E0433，修复后同一标准入口成功生成 `1.0.1 / com.expanse / arm64` 的 release App。视频检测相关 debug 回归 27 项通过。
- 系统钥匙串授权完成后，使用原有 `Expanse_sign` 身份签名，公开基准为 `system-signing-identity-com.expanse`。App 严格验签、固定叶证书指纹、`com.expanse` 指定要求和 Hardened Runtime 均校验通过。随后封装 DMG，镜像完整性、只读挂载后的包内 App 验签及主程序逐字节比对通过，挂载已卸载。未更改钥匙串信任或访问设置。
- 构建、初次失败、修复补丁和回归日志在 `app/src-tauri/target/release-20261210-ab5020e/`。既有视频功能待补测项保持原验收状态。

- 产物：`dist/expanse-1.0.1-arm64-video-presence-20261210/Expanse_1.0.1_arm64_release.dmg`，3,666,075 字节，SHA-256 为 `1905eeac6f36ad1b1d8ff5087bc96a764908d8d21ce1b49d54b1308d29cd56a4`。同目录 `SHA256SUMS.txt` 在最终交付路径复核通过。此包为自签名正式构建，未作 Apple 公证；本轮覆盖构建、签名和镜像内容验证，未覆盖安装正式 App，视频功能仍保留既有待补测范围。构建修复和本记录作为同一项 release 编译修复提交。

### 2026-12-11 macOS 签名和打包交互菜单

在 Apple Silicon Mac 使用隔离的签名配置实测选项 2、4 和 5。首次取消选择时未生成配置或产物。选定本机代码签名身份后生成 JSON，后续菜单读取同一证书指纹。选项 2 仅输出已验签的 arm64 App。选项 4 对新生成及历史签名 App 分别打包成功，且拒绝缺少有效发行签名的 App。选项 5 同时保留签名 App 和 DMG。两项打包均通过挂载后验签、主程序比对和 SHA-256 清单校验。构建前的 JavaScript 测试 42 项通过，Rust 测试 329 项通过、4 项既有忽略。本轮实测使用本机自签名身份和 arm64 目标。

### 2026-12-11 Windows 安装包交互菜单

- 菜单分支测试确认选项 6 单独调用 x64 release，选项 7 单独调用 ARM64 release，选项 8 依次调用两者。取消时不启动构建，首个目标失败时返回该错误。
- 在 Apple Silicon Mac 通过选项 8 和本机 Windows 交叉编译工具链构建两份 1.0.1 NSIS 安装包。两包均通过完整性检查，解包后确认主程序分别为 x86-64 和 ARM64。Windows 安装包未签名，Windows 安装和启动未在本轮复测。

### 2026-12-11 Windows 开发版安装包交互菜单

- 菜单分支测试覆盖选项 6–11、退出及构建失败时的退出码。选项 9 和 10 分别调用 x64 和 ARM64 的 `dev`，选项 11 依次调用两者。
- 在 Apple Silicon Mac 通过选项 11 构建两份 1.0.1 debug NSIS 安装包。两包均通过完整性检查，解包后确认主程序架构分别为 x86-64 和 ARM64。Windows 安装和启动未在本轮复测。

### 2026-12-11 版本同步迁移到 Python 3

- 在 Apple Silicon Mac 使用 Python 3.9.6 和 3.15.2 检查版本同步，临时副本覆盖指定版本、按 `package.json` 补同步、无效参数、只读检查及 CRLF 换行。npm 命令也验证通过。
- 通过本机 macOS 开发版和 Windows 双架构开发版入口构建，版本检查均通过，产物仍为 1.0.1。本轮覆盖本地构建，未运行 GitHub 发行工作流或安装应用。

### 2026-12-11 Windows 虚拟机运行补测

- Parallels Windows 11 ARM64（系统构建 26300.10075）中，分别从本轮 debug NSIS 安装包提取 ARM64 和 x64 主程序，校验 SHA-256 后复制至用户临时目录，使用各自独立的 APPDATA 和 LOCALAPPDATA 启动。两者运行 12 秒后进程均存在，Windows 报告响应正常。x64 通过系统兼容层运行。
- 本轮通过提取的主程序验证启动，未运行安装向导或核验界面交互。原有 Expanse 安装未被覆盖。

### 2026-12-12 Expanse 1.0.2 版本号验收

- 直接运行 Python 版本同步脚本和通过 npm 运行版本检查均通过。npm 与 Rust 两套清单及锁文件均为 1.0.2，45 项前端测试通过。
- Apple Silicon Mac（macOS 15.7.3）构建开发版成功，App 的版本号为 1.0.2，签名校验通过。使用独立应用标识启动验收副本，启动日志确认版本为 1.0.2。
- Windows ARM64 和 x64 的 1.0.2 开发版 NSIS 安装包均通过完整性检查，解包确认了两个主程序的架构。在 Parallels Windows 11 ARM64（系统构建 26300.10251）中，分别使用独立的应用数据目录启动两个主程序，约 8 秒后均确认进程仍在运行。x64 通过系统兼容层运行。本轮未运行安装向导或验收界面交互。

### 2026-12-12 Windows 构建入口与 cargo-xwin 查找

- 在 macOS 15.7.3（Apple 芯片）上，终端的 `PATH` 中没有 `cargo-xwin`，项目的 `app/src-tauri/target/windows-cross/tools/bin/` 中已有 0.24.2。修复前，从 `scripts/` 选择菜单 11 时，Tauri 报 `cargo-xwin` 找不到。
- 修复后，分别在仓库根目录和 `scripts/` 运行 `./build-app.sh` 并选择 11。两次均成功生成 1.0.2 的 x64 和 ARM64 开发版安装包，逐包通过 7-Zip 完整性检查，解包后主程序架构与选项一致。模拟 npm 入口核对菜单 8，两处均能按 x64、ARM64 的顺序找到真实的 `cargo-xwin` 并传递正式版参数，未构建正式版。
- 隔离测试覆盖原有 `PATH` 优先、Cargo 安装目录、含空格的项目路径和缺少工具时的安装提示。两个菜单入口的退出行为和无效参数返回值一致。
- 在 Parallels Windows 11 ARM64（26300.10251）中，用独立数据目录启动本轮解包的 ARM64 和 x64 开发版主程序。约 8 秒后两个进程分别仍在运行（PID 7488、8752），检查后已退出。未运行安装向导。

### 2026-12-12 Windows 安装包归档

- 在 macOS 15.7.3（Apple 芯片）上复现。1.0.2 的 x64 和 ARM64 正式版、开发版安装包均已生成在各自的 `bundle/nsis/` 下，`dist/` 中没有副本。Windows 构建脚本在 Tauri 打包后直接结束。
- 修复后，在仓库根目录运行 `./build-app.sh` 选择 11，实际构建两份开发版，归档到 `dist/expanse-1.0.2-windows-dev-20261212-174529.DKSaio/`。在 `scripts/` 选择 8，用临时 npm 替身校验正式版参数并将已有的两份正式包复制到临时 Cargo 输出目录，脚本将它们归档到 `dist/expanse-1.0.2-windows-release-20261212-174553.HCi6l1/`。本轮未重新编译正式版。
- 四个归档安装包与原始 NSIS 安装包逐字节一致，均通过 7-Zip 完整性检查和同目录的 `shasum -a 256 -c SHA256SUMS.txt` 校验。解包检查主程序 PE 架构，x64 和 ARM64 均与文件名相符。
- 在 Parallels Windows 11 ARM64（构建 26300）中逐一启动四个归档安装包，均打开可响应的 `Installer Language` 窗口。关闭测试窗口后原有 Expanse 进程仍在运行。未执行覆盖安装。
- `bash scripts/tests/windows-archive.sh` 使用模拟打包输出，覆盖菜单 6–11、直接构建、含空格的路径、自定义 `CARGO_TARGET_DIR`、同版本重复构建和旧包排除。修复前双架构用例报 `Missing release archive`，修复后全部通过。

### 2026-12-12 1.0.2 四架构正式包构建

- 在 macOS 15.7.3（Apple 芯片）上从 `f0d0999` 构建。版本一致性检查和 Windows 归档脚本测试通过。JavaScript 51 项、Rust 333 项通过，另有 4 项 Rust 测试按配置忽略。
- 在仓库根目录运行 `./build-app.sh` 选择 8，重新编译 Windows x64 和 ARM64 正式版。两份未签名的 NSIS 安装包归档至 `dist/expanse-1.0.2-windows-release-20261212-193545.igJLdJ/`，与构建输出逐字节一致，SHA-256 和 7-Zip 完整性检查均通过。安装器和包内主程序版本均为 1.0.2，主程序 PE 架构分别为 x64 和 ARM64。
- 在 Parallels Windows 11 ARM64（构建 26300）中复核两份安装包的 SHA-256，依次启动 x64（PID 11844）和 ARM64（PID 8960）安装器。两者均显示可响应的 `Installer Language` 窗口，随后正常关闭。未执行覆盖安装，未在原生 x64 设备上运行。
- macOS arm64 和 x86_64 正式版各生成一份 DMG 和 ZIP。两个 DMG 均通过 `hdiutil verify`，两个 ZIP 均通过 `unzip -tq`。只读挂载镜像、解压 ZIP 后复核包内 App，标识为 `com.expanse`，版本为 1.0.2，架构与文件名一致。`Expanse_sign` 自签名及证书指纹校验通过，未进行 Apple 公证。本轮未在 Mac 上安装运行正式包。
- 六份发布包和 `SHA256SUMS.txt` 已汇总到 `dist/expanse-1.0.2-f0d0999/`。在该目录运行 `shasum -a 256 -c SHA256SUMS.txt`，六项均通过。清单自身的 SHA-256 为 `24dec9d30def3dcf4b16131d37dd3830b0a0092efe5d341571ab9a00004eefd1`。

## 2026-12-17 · 1.0.2 Windows ARM64 交叉编译

在 Apple Silicon Mac（macOS 27.3、cargo-xwin 0.24.2）上验证。初始 PATH 不含 Homebrew LLVM 时，cargo-xwin 将 LLVM 加到路径首位，绕过了项目的参数转换脚本，导致 ring 0.17.14 编译时 Clang 把 `/imsvc` 当作文件名。

- `bash scripts/tests/windows-archive.sh` 新增的用例在修复前复现相同错误，修复后通过。菜单 6–11 使用模拟打包流程，ARM64 参数检查使用真实 Clang。
- 分别执行 `./scripts/build-windows-cross.sh arm64 dev` 和 `./scripts/build-windows-cross.sh arm64 release`，均成功生成 NSIS 安装包。两份主程序经 `file` 确认为 Windows Aarch64，两份安装包均通过 SHA-256 校验。
- 开发版 SHA-256 为 `f148fcdf18256e2efbe25a1f94917c66bc7b5a4e45ba802d97b394acd686adab`。
- 正式版 SHA-256 为 `6cc798ea7ff44b9b0d4951882413dc584ccac987c39e21f47e5ee8c8ae588232`。
- 在 Parallels Windows 11 ARM64（构建 26300.10253）中复核两份安装包的 SHA-256。正式版（PID 2988）和开发版（PID 4760）均打开可响应的 `Installer Language` 窗口，随后正常关闭。安装包未签名，未执行覆盖安装。

## 2026-12-18 · 构建菜单和输出语言

Apple Silicon，macOS 27.3，系统首选语言为简体中文，终端为 `C.UTF-8`。按 [README 构建说明](../README.zh-CN.md#选择构建和打包方式) 验证脚本入口。

- 仓库根目录和 `scripts/` 下的 `build-app.sh` 都显示英文菜单。检查了无效选项、退出、架构和路径输入错误。菜单编号及默认值保持不变。
- 运行依赖安装脚本，选项 1 构建 macOS 开发版，选项 10 交叉构建 Windows ARM64 开发版。环境、构建和归档提示自动显示中文。设置 `EXPANSE_BUILD_LANG=en` 后重新构建 macOS 开发版，进度与结果显示英文。
- 选项 4 使用已有签名的 ARM64 应用制作 DMG，输入提示为英文，验签和打包结果为中文。DMG 和 Windows 开发版安装包的 SHA-256 清单校验均通过。
- `bash scripts/tests/build-messages.sh` 覆盖七种语言、英文回退和菜单语言。 `bash scripts/tests/windows-archive.sh` 使用模拟打包验证选项 6–11。所有 Shell 脚本通过 Bash 语法检查。未重新构建或签名正式版，未在其他系统语言的实机上验证。
- 提交前单独导出英文菜单的暂存版本，发现无效输入时依赖后续提交中的函数。将该函数移入菜单入口后，两个入口的退出、无效选项、架构和路径提示均复测通过，Windows 归档模拟测试通过。

## 2026-12-26 · Expanse 1.1.0 版本号验收

- 按[应用版本号更新说明](APP-VERSION.md)运行 `python3 scripts/sync-app-version.py 1.1.0`。Python 和 npm 的 `--check` 均通过，Cargo 离线读取的版本为 1.1.0。与上一提交相比，两套清单和锁文件只有应用版本的 5 处字段变化。69 项前端测试通过。
- 在独立副本中仅替换应用标识和深层链接协议，保留相同的版本清单和 Tauri 版本引用。macOS 27.3（Apple 芯片）开发版通过签名检查，App 的两个版本字段、启动日志和设置侧栏均显示 1.1.0。
- Windows ARM64、x64 开发版 NSIS 安装包通过 SHA-256 和 7-Zip 完整性检查。解包核对了主程序架构。在 Parallels 的 Windows 11 ARM64（26300）中分别运行两个主程序，文件版本、产品版本和启动日志均为 1.1.0。两者启动 7 秒后进程仍在运行，x64 通过系统仿真运行。未执行安装向导或构建正式版。
