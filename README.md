# Expanse

[简体中文](README.zh-CN.md)

Expanse is an open-source break reminder for macOS. Pair two Macs on the same local network to carry work and break timers between them, or use the app on a single Mac.

## Features

- Get reminders for screen breaks, posture, blinking, and custom activities. Choose a full-screen break, a gentler overlay, or a notification.
- Pause or postpone breaks, start a focus session, and check your daily activity in the menu bar.
- Pair two Macs with a short-lived pairing key. A disconnected Mac keeps running locally and automatically reconnects when the peer is reachable.
- Use the app in English or Simplified Chinese. The Chinese name is **憩眺**.

## Build from source

Install the Xcode Command Line Tools on macOS, then run:

```sh
git clone https://github.com/Dump-hack/expanse.git
cd expanse
./install-dev-deps.sh
./build-macos.sh dev
```

Open the `Expanse.app` path printed by the build. In Settings, open **Device sync** to pair two Macs. Keep both devices on the same local network during pairing.

## Contributing and license

See [CONTRIBUTING.md](CONTRIBUTING.md) for development and testing. Report problems in [GitHub Issues](https://github.com/Dump-hack/expanse/issues).

Expanse is based on [Yonder 1.0.13](https://github.com/RMoura98/yonder). Thanks to Yonder's contributors for the original app. The code is distributed under the [MIT License](LICENSE). [Material Symbols](https://fonts.google.com/icons) are licensed under Apache 2.0.
