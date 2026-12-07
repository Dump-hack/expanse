# Expanse

[简体中文](README.zh-CN.md)

<p align="center">
  <img src="app/src-tauri/icons/icon.png" width="200" alt="Expanse app icon">
</p>

Expanse is an open-source break reminder for macOS. Pair two Macs on the same local network to carry work and break timers between them, or use the app on a single Mac.

## Comparison with Yonder and LookAway

| Feature | Expanse | [Yonder 1.0.13](https://github.com/RMoura98/yonder/blob/v1.0.13/README.md) | [LookAway](https://lookaway.com/) |
| --- | --- | --- | --- |
| Price | **Free** | Free | One-time standalone license from [US$19](https://lookaway.com/pricing/) |
| Source | **Open source (MIT)** | Open source (MIT) | Closed source |
| Windows | No published build | Windows 10 and 11 | Announced |
| Linux | No published build | AppImage, DEB, and RPM | — |
| macOS | Build target 10.15+. Verified on an Apple silicon Mac running macOS 15.7.3. | 10.15 Catalina and later | 13 Ventura and later |
| Split-screen break | macOS, with Screen Recording permission to capture the desktop | Windows, macOS 10.15+, and Linux | macOS 26 Tahoe and later |
| Custom sounds, images, gradients, and messages | Custom sounds, images, and messages, plus gradient presets and custom CSS | Yes | Yes |
| Custom reminders | Up to 5 | Up to 5 | Up to 5 |
| Automation | Deep links, CLI, break-event scripts, and global shortcuts | `yonder://` links, CLI, break-event scripts, and global shortcuts | Shortcuts, AppleScript, Siri, and Focus Filters |
| Smart pause on macOS | Microphone or camera activity, full screen, display mirroring, screen recording, and selected apps | Microphone or camera activity, full screen, display mirroring, screen recording, and selected apps | Meetings, video playback, full screen, and screen recording |
| Stats | Screen time, breaks, weekly comparisons, streaks, yearly heatmap, and CSV / Markdown / JSON export | Screen time, breaks, weekly comparisons, streaks, yearly heatmap, and CSV / Markdown / JSON export | Screen time, breaks, screen score, and app and website usage |
| iPhone / iPad companion | — | — | LookAway Mirror |
| Signed & notarized | Ad hoc signing for dev builds | macOS notarization pending ([#6](https://github.com/RMoura98/yonder/issues/6)) | Yes |
| **Two-Mac LAN collaboration** | **Two Macs share work and break timers and statistics over the local network.** They keep timing locally if disconnected and rejoin automatically. | Each device keeps its own timers and statistics. | [LookAway Mirror](https://lookaway.com/docs/mobile-sync/) syncs breaks from Mac to iPhone or iPad over the internet. |
| **Full menu bar card** | **Current, detailed statistics, and a monthly calendar** in one card, with **+1, +5, and +15-minute** controls for the next break countdown. | Basic tray popover with a countdown, daily overview, and quick actions. | [Quick Look](https://lookaway.com/blog/2026/04/07/lookaway-20-screen-score-liquid-glass-and-more/) shows the current session, screen score, and quick actions. |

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
./scripts/install-dev-deps.sh
./scripts/build-app.sh dev
```

Open the `Expanse.app` path printed by the build. In Settings, open **Device sync** to pair two Macs. Keep both devices on the same local network during pairing.

## macOS release signing

The local release process uses a persistent self-signed identity. The packages ship without Apple notarization, so Gatekeeper may block the first launch. [Release guide](docs/RELEASE.md)

### Open Expanse for the first time

Download the DMG for your Mac, compare its SHA-256 with the value in the release notes, and drag `Expanse.app` into **Applications**. To upgrade, quit the old copy first and replace it with the verified version. [Official releases](https://github.com/Dump-hack/expanse/releases)

If macOS blocks the installed app because it cannot verify the developer, use the commands below in Terminal to remove the download quarantine attribute from that copy of Expanse and open it.

```bash
xattr -dr com.apple.quarantine "/Applications/Expanse.app"
open "/Applications/Expanse.app"
```

If the warning persists, try opening Expanse once and choose **Open Anyway** in **System Settings → Privacy & Security**. Stop if the checksum differs or macOS reports malware. [Apple Support](https://support.apple.com/en-us/102445)

## Contributing and license

See [CONTRIBUTING.md](CONTRIBUTING.md) for development and testing. Report problems in [GitHub Issues](https://github.com/Dump-hack/expanse/issues).

Expanse is based on [Yonder 1.0.13](https://github.com/RMoura98/yonder). Thanks to Yonder's contributors for the original app. The code is distributed under the [MIT License](LICENSE). [Material Symbols](https://fonts.google.com/icons) are licensed under Apache 2.0.
