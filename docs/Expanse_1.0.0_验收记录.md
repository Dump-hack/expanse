# Expanse 1.0.0 验收记录

2026-12-07 在 Apple Silicon Mac（macOS 15.7.3）验证。范围为首发品牌、macOS dev 构建、设置页侧栏及关于页、双语 README。局域网同步的逐项验收见[原有记录](Yonder_LAN_Sync_P0_验收记录.md)。

| 用例 | 结果与证据 |
| --- | --- |
| dev 构建与签名 | `./install-dev-deps.sh` 和 `./build-macos.sh dev` 成功。`codesign --verify --deep --strict` 通过。包名为 `Expanse.app`，显示版本和构建版本均为 `1.0.0`。包标识为 `io.github.dump-hack.yonder-lan-sync`，简体中文系统名为「憩眺」。 |
| 英文与简体中文品牌 | 从真实 App 打开两个隔离配置，英文欢迎页和设置窗口显示 `Expanse`，中文设置窗口和侧栏显示「憩眺」。测试包使用独立标识和临时资料目录。 |
| 侧栏与关于页 | 中英文侧栏均显示 `1.0.0`。中文实机界面确认侧栏底部显示状态和版本，赞助胶囊已移除。点击版本打开关于页，显示「憩眺 版本 1.0.0」及新 GitHub 仓库链接。 |
| 自动化测试 | Rust 261 项通过、3 项既有忽略，JavaScript 20 项通过。npm、Cargo 与 Tauri 的版本均为 `1.0.0`。 |
| 双语 README | [英文首页](../README.md)与[简体中文版](../README.zh-CN.md)页首互链，仓库内链接目标均已核对。 |

## 应用图标

2026-12-07 在 Apple Silicon Mac（macOS 15.7.3）验证。运行 `npm run icons` 从应用内的 SVG 生成并核对 17 个已有图标资源。正常 dev 包 `Expanse.app` 通过签名校验，其 `Info.plist` 指向的 `icon.icns` 与生成资源一致。启动独立资料的签名 dev，在欢迎页、设置侧栏和关于页确认新图标实际显示。JavaScript 20 项通过。

## 脚本目录迁移

2026-12-07 在 Apple Silicon Mac（macOS 15.7.3）运行 `./scripts/install-dev-deps.sh`，并从仓库外用绝对路径执行 `scripts/build-macos.sh dev`。工具链正确定位仓库，dev 包通过签名校验，隔离 dev 实例成功启动。按 CI 的 `ditto` 命令归档后，ZIP 完整性与包标识校验通过。Rust 261 项通过、3 项既有忽略，JavaScript 20 项通过。三个脚本通过 Bash 语法检查，两个工作流的 YAML 和调用路径通过核对。APT 脚本在缺少 GPG 密钥时按预期跳过。
