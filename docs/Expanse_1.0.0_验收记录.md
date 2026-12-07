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
