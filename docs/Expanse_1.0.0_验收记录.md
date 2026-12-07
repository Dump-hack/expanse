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

同日在 Apple Silicon Mac（macOS 15.7.3）更新为用户提供的 `expanse-new.svg`。将 1220×1221 的画布等比适配为方形，重新生成并核对 17 个既有图标资源。正常 dev 包通过严格验签，内置 `icon.icns` 与新资源一致。隔离开发版实机确认设置侧栏与关于页显示新图标，JavaScript 20 项通过。

新增 `./scripts/generate-icons.sh`，以 `app/src/assets/logo.svg` 为源图。Apple Silicon Mac（macOS 15.7.3）从仓库外以绝对路径运行脚本，复核 17 个打包图标均与现有图案一致，未产生额外图标文件。单独验证 `npm run icons` 仍默认输出到 `src-tauri/icons`。

同日在 Apple Silicon Mac（macOS 15.7.3）用 `expanse (1).svg` 更新图标。旧 SVG 的四角画有浅色底，新 SVG 的四角留空，外缘仍有少量描摹留下的浅色像素。以新 SVG 自身的绿色轮廓裁切并修整边缘，再等比重生成 17 个打包资源。逐个核对 15 张 PNG、10 个 ICNS 尺寸和 6 个 ICO 尺寸的四角均完全透明，512×512 PNG 的眼睛图案与新 SVG 裁切前的渲染逐像素一致。

从仓库外运行脚本通过。将旧白底源图放进隔离目录复测，脚本在替换文件前拒绝了不透明四角，17 个已有文件的校验和一致。JavaScript 23 项通过，正常开发包通过严格验签，内置 ICNS 与生成文件一致。隔离开发版实机确认欢迎页、设置侧栏和关于页均显示新图标。

同日在 Apple Silicon Mac（macOS 15.7.3）将源图原样替换为 `codia-studio-1a1iu3.svg`，移除生成脚本的四角像素检查和 `pngjs` 依赖。从仓库外运行脚本，按原比例生成 17 个资源。独立检查 15 张 PNG、10 个 ICNS 尺寸和 6 个 ICO 尺寸，四角均完全透明，轮廓保留绿色抗锯齿，中央保留米白色眼睛图案。另用隔离的白底 SVG 确认脚本可以直接生成有底色的图标。JavaScript 23 项通过，正常开发包通过严格验签，包内 ICNS 与生成文件一致。隔离开发版实机确认设置侧栏和关于页显示新图标。

## 脚本目录迁移

2026-12-07 在 Apple Silicon Mac（macOS 15.7.3）运行 `./scripts/install-dev-deps.sh`，并从仓库外用绝对路径执行 `scripts/build-macos.sh dev`。工具链正确定位仓库，dev 包通过签名校验，隔离 dev 实例成功启动。按 CI 的 `ditto` 命令归档后，ZIP 完整性与包标识校验通过。Rust 261 项通过、3 项既有忽略，JavaScript 20 项通过。三个脚本通过 Bash 语法检查，两个工作流的 YAML 和调用路径通过核对。APT 脚本在缺少 GPG 密钥时按预期跳过。

## 关于页的项目链接

2026-12-07 在 Apple Silicon Mac（macOS 15.7.3）移除关于页的上游赞助按钮及对应的简体中文文案。检查页面只保留 GitHub 和反馈链接，并验证两者分别将 `Dump-hack/expanse` 仓库和新建 Issue 的地址传给 `open_url`。从本项暂存快照构建的隔离开发包通过严格验签，JavaScript 20 项通过。从中文设置窗口点击版本进入关于页，确认赞助入口已移除，GitHub 和反馈链接均显示正确目标。
