# Expanse 1.0.0 验收记录

2026-12-07 在 Apple Silicon Mac（macOS 15.7.3）验证。范围为首发品牌、macOS dev 构建、设置页侧栏及关于页、双语 README。局域网同步的逐项验收见[原有记录](Yonder_LAN_Sync_P0_验收记录.md)。

| 用例 | 结果与证据 |
| --- | --- |
| dev 构建与签名 | `./install-dev-deps.sh` 和 `./build-macos.sh dev` 成功。`codesign --verify --deep --strict` 通过。包名为 `Expanse.app`，显示版本和构建版本均为 `1.0.0`。包标识为 `io.github.dump-hack.yonder-lan-sync`，简体中文系统名为「憩眺」。 |
| 英文与简体中文品牌 | 从真实 App 打开两个隔离配置，英文欢迎页和设置窗口显示 `Expanse`，中文设置窗口和侧栏显示「憩眺」。测试包使用独立标识和临时资料目录。 |
| 侧栏与关于页 | 中英文侧栏均显示 `1.0.0`。中文实机界面确认侧栏底部显示状态和版本，赞助胶囊已移除。点击版本打开关于页，显示「憩眺 版本 1.0.0」及新 GitHub 仓库链接。 |
| 自动化测试 | Rust 261 项通过、3 项既有忽略，JavaScript 20 项通过。npm、Cargo 与 Tauri 的版本均为 `1.0.0`。 |
| 双语 README | [英文首页](../README.md)与[简体中文版](../README.zh-CN.md)页首互链，仓库内链接目标均已核对。 |

同日在 macOS 15.7.3 核对双语 README 的图标标记。两份文档均在语言链接和简介之间居中引用[应用图标](../app/src-tauri/icons/icon.png)，显示宽度为 200 像素。源文件为 512 × 512 的透明 PNG。

同日在 macOS 15.7.3 核对双语 README 的 LookAway 对比。按官网的 2.5.2 更新日志、定价及功能文档核对对比项，并与 Expanse 的设置、统计和设备同步入口对照。两份文档的 16 项对比、章节锚点和仓库内链接检查通过。JavaScript 测试 23 项通过。[LookAway 更新日志](https://lookaway.com/changelog/) · [官网定价](https://lookaway.com/pricing/)

## 应用图标

2026-12-07 在 Apple Silicon Mac（macOS 15.7.3）验证。运行 `npm run icons` 从应用内的 SVG 生成并核对 17 个已有图标资源。正常 dev 包 `Expanse.app` 通过签名校验，其 `Info.plist` 指向的 `icon.icns` 与生成资源一致。启动独立资料的签名 dev，在欢迎页、设置侧栏和关于页确认新图标实际显示。JavaScript 20 项通过。

同日在 Apple Silicon Mac（macOS 15.7.3）更新为用户提供的 `expanse-new.svg`。将 1220×1221 的画布等比适配为方形，重新生成并核对 17 个既有图标资源。正常 dev 包通过严格验签，内置 `icon.icns` 与新资源一致。隔离开发版实机确认设置侧栏与关于页显示新图标，JavaScript 20 项通过。

新增 `./scripts/generate-icons.sh`，以 `app/src/assets/logo.svg` 为源图。Apple Silicon Mac（macOS 15.7.3）从仓库外以绝对路径运行脚本，复核 17 个打包图标均与现有图案一致，未产生额外图标文件。单独验证 `npm run icons` 仍默认输出到 `src-tauri/icons`。

同日在 Apple Silicon Mac（macOS 15.7.3）用 `expanse (1).svg` 更新图标。旧 SVG 的四角画有浅色底，新 SVG 的四角留空，外缘仍有少量描摹留下的浅色像素。以新 SVG 自身的绿色轮廓裁切并修整边缘，再等比重生成 17 个打包资源。逐个核对 15 张 PNG、10 个 ICNS 尺寸和 6 个 ICO 尺寸的四角均完全透明，512×512 PNG 的眼睛图案与新 SVG 裁切前的渲染逐像素一致。

从仓库外运行脚本通过。将旧白底源图放进隔离目录复测，脚本在替换文件前拒绝了不透明四角，17 个已有文件的校验和一致。JavaScript 23 项通过，正常开发包通过严格验签，内置 ICNS 与生成文件一致。隔离开发版实机确认欢迎页、设置侧栏和关于页均显示新图标。

同日在 Apple Silicon Mac（macOS 15.7.3）将源图原样替换为 `codia-studio-1a1iu3.svg`，移除生成脚本的四角像素检查和 `pngjs` 依赖。从仓库外运行脚本，按原比例生成 17 个资源。独立检查 15 张 PNG、10 个 ICNS 尺寸和 6 个 ICO 尺寸，四角均完全透明，轮廓保留绿色抗锯齿，中央保留米白色眼睛图案。另用隔离的白底 SVG 确认脚本可以直接生成有底色的图标。JavaScript 23 项通过，正常开发包通过严格验签，包内 ICNS 与生成文件一致。隔离开发版实机确认设置侧栏和关于页显示新图标。

## 脚本目录迁移

2026-12-07 在 Apple Silicon Mac（macOS 15.7.3）运行 `./scripts/install-dev-deps.sh`，并从仓库外用绝对路径执行 `scripts/build-macos.sh dev`。工具链正确定位仓库，dev 包通过签名校验，隔离 dev 实例成功启动。按 CI 的 `ditto` 命令归档后，ZIP 完整性与包标识校验通过。Rust 261 项通过、3 项既有忽略，JavaScript 20 项通过。三个脚本通过 Bash 语法检查，两个工作流的 YAML 和调用路径通过核对。APT 脚本在缺少 GPG 密钥时按预期跳过。

同日从暂存快照验证构建入口改名为 `scripts/build-app.sh`。实际运行菜单退出、`dev` 和 `dev-dmg`，开发包通过严格验签，DMG 通过 `hdiutil verify`。CI 工作流的 YAML 和新入口核对通过，按 CI 命令生成的 ZIP 通过解压检查。

同日在 Apple Silicon Mac（macOS 15.7.3，SDK 26.2）运行 `./scripts/install-dev-deps.sh` 和 `./scripts/install-dev-deps.sh --release-targets`。默认入口准备宿主 ARM 目标，显式选项为 `aarch64-apple-darwin` 和 `x86_64-apple-darwin` 准备并检查 Rust 目标及锁定依赖。两种方式均通过，本轮验证范围为工具链准备。

## 关于页的项目链接

2026-12-07 在 Apple Silicon Mac（macOS 15.7.3）移除关于页的上游赞助按钮及对应的简体中文文案。检查页面只保留 GitHub 和反馈链接，并验证两者分别将 `Dump-hack/expanse` 仓库和新建 Issue 的地址传给 `open_url`。从本项暂存快照构建的隔离开发包通过严格验签，JavaScript 20 项通过。从中文设置窗口点击版本进入关于页，确认赞助入口已移除，GitHub 和反馈链接均显示正确目标。

## 设置备份与还原

2026-12-07 在 Apple Silicon Mac（macOS 15.7.3）验证。导出使用设置写入队列，先保存当前编辑，再取同一份设置与附件快照。导入替换备份中的设置，保留应用备份期间的新编辑。备份所引用的声音、背景或样式表缺失时，导出提示错误。还原先准备附件，在设置保存失败时回滚文件。旧版 V1 备份继续按原有迁移规则读入。现有单机模式还原规则继续适用。

隔离签名开发版以测试资料走过实际 WebView 的导出、修改、导入和重新读取路径。即时导出包含尚在保存队列里的值，导入后 48 个顶层设置字段及其嵌套值和备份一致，声音、背景与样式表也已核对。前端 23 项通过。Rust 266 项通过、3 项既有忽略，覆盖写入失败后的附件回滚、备份大小限制及局域网附件缺失或摘要不匹配。正常开发包通过严格验签。局域网附件已在自动化夹具里复核，本轮未在两台 Mac 上重新配对。

同日从本项暂存快照构建同一份签名 dev，在 Apple Silicon Mac 92 和 Mac 114 上使用独立测试资料。主机先导入 `lan-backup-qa.css`，再通过专用端口与客户端配对。两端进入 2/2 在线后，均通过「关于 → 导出设置」生成备份。两份备份的格式标记均为 1，包含 48 个顶层设置字段及共享工作时长 20 分钟，附件逐字节匹配，SHA-256 为 `d6dcf1fca114811c56fe85955a77c0fb48febebe3cba1c86ef69dc3b96785cb2`。提交快照的 JavaScript 23 项、Rust 265 项通过，另有 3 项 Rust 测试为既有忽略。两端测试进程已退出。

## macOS Bundle ID

2026-12-07 在 Apple Silicon Mac（macOS 15.7.3，24G419）执行 `./scripts/build-app.sh dev`。开发包通过严格验签，`Info.plist` 的 `CFBundleIdentifier` 为 `com.expanse`，版本为 `1.0.0`，原有 `yonder-lan-sync` URL scheme 仍在包内。

使用新标识目录内的临时设置启动开发包，在「今天」打开工作倒计时，实测暂停 30 分钟及恢复。确认临时资料位于 `~/Library/Application Support/com.expanse/`，现有安装仍使用旧标识，登录项文件校验和一致。测试实例已退出，临时资料已移出应用数据目录。本轮按独立资料使用，旧设置及双 Mac 配对数据迁移不在验收范围内。

JavaScript 23 项、Rust 266 项通过，另有 3 项 Rust 测试为既有忽略。发行预检在临时目录固定原系统签名证书的公开基准，证书与旧基准一致，新指定要求绑定 `com.expanse`。隔离打包夹具验证旧标识的缓存 App 可正常替换，无关标识的缓存 App 被拒绝。本轮构建为开发版。
