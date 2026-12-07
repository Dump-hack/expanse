# 憩眺（Expanse）

[English](README.md)

憩眺是一款 macOS 开源休息提醒工具。你可以独立使用一台 Mac，也可以在同一局域网内配对两台 Mac，让工作和休息倒计时随设备切换继续运行。

## 主要功能

- 提醒你休息屏幕、调整姿势、眨眼，也支持自定义提醒。可选全屏休息、轻柔遮罩或通知提醒。
- 可以暂停或推迟休息、开启专注会话，并从菜单栏查看当天活动。
- 用短时有效的配对密钥连接两台 Mac。断网后各自继续计时，重新连通后自动回组。
- 支持简体中文和英文界面。英文名为 **Expanse**。

## 从源码构建

在 macOS 上安装 Xcode 命令行工具，然后运行：

```sh
git clone https://github.com/Dump-hack/expanse.git
cd expanse
./install-dev-deps.sh
./build-macos.sh dev
```

打开构建完成后输出的 `Expanse.app`。需要双机同步时，在设置中进入「设备同步」完成配对。配对时请让两台 Mac 处于同一局域网。

## 从 Yonder LAN Sync 升级

先退出 Yonder LAN Sync，再用 `Expanse.app` 替换旧版。如果启用了「登录时启动」，请先在旧版关闭，移动旧应用后再在憩眺中重新开启。

憩眺沿用应用标识 `io.github.dump-hack.yonder-lan-sync` 和数据目录 `~/Library/Application Support/io.github.dump-hack.yonder-lan-sync/`，可继续使用已有数据。原有的自动化链接仍可用，例如 `yonder-lan-sync://settings`。

## 参与贡献与许可证

开发和测试方法见 [CONTRIBUTING.md](CONTRIBUTING.md)。遇到问题可以提交到 [GitHub Issues](https://github.com/Dump-hack/expanse/issues)。

憩眺基于 [Yonder 1.0.13](https://github.com/RMoura98/yonder)，感谢 Yonder 贡献者开发原版。代码采用 [MIT 许可证](LICENSE) 发布。[Material Symbols](https://fonts.google.com/icons) 图标采用 Apache 2.0 许可证。
