# Expanse

[简体中文](README.zh-CN.md)

<p align="center">
  <img src="app/src-tauri/icons/icon.png" width="200" alt="Expanse app icon">
</p>

**Expanse is a free, open-source alternative to LookAway for macOS and Windows.** Set up 20-20-20 eye breaks, longer rests, and posture or blink reminders. Pick up the same break timer when you switch computers, and control it straight from the menu bar or system tray.

[Download Expanse](https://github.com/Dump-hack/expanse/releases) · [LAN sharing group](#multi-device-lan-sharing-group) · [Tray card](#menu-bar-and-system-tray-card)

## Multi-device LAN sharing group

**One break schedule across up to 21 computers.** Create a group on one Mac or Windows PC, then paste an invitation on each additional computer on the same local network. When you switch from your Mac to a Windows PC, you can continue the same work or rest cycle and see the same shared statistics.

<p align="center">
  <img src="media/readme/device-sync-en.webp" width="960" alt="Device sync shows three of four computers connected, with an invitation button and the status of each device.">
</p>

<details>
<summary>View Device sync in dark mode</summary>

<p align="center">
  <img src="media/readme/device-sync-en-dark.webp" width="960" alt="Dark mode Device sync page with three of four computers connected and the invitation and device list visible.">
</p>

</details>

The host can invite or remove individual devices. If a device drops offline, the other connected devices stay in sync. The offline device keeps timing locally and automatically rejoins when it can reach the host again. [Set up a sharing group](#connect-your-devices)

## Menu bar and system tray card

**See when your next break is due and act without opening Settings.** Left-click the Expanse icon in the macOS menu bar or Windows system tray to open the card. If you use a sharing group, the card shows how many devices are online and when the timer reconnects or switches to local timing.

<p align="center">
  <img src="media/readme/tray-en.webp" width="1080" alt="Three Expanse tray views side by side: the next break countdown and quick actions, daily screen score and statistics, and a monthly score calendar.">
</p>

<details>
<summary>View the tray card in light mode</summary>

<p align="center">
  <img src="media/readme/tray-en-light.webp" width="1080" alt="Light mode tray card showing the Current, Statistics, and Calendar views.">
</p>

</details>

- **Current** shows the countdown. Start a break, add 1, 5, or 15 minutes, pause or skip, or start a focus session.
- **Statistics** shows your daily screen score, break completion, and screen time.
- **Calendar** opens from Statistics so you can browse past days and see each day's score.

*Screenshots show the English interface with example devices and activity.*

## Comparison with Yonder and LookAway

| Feature | Expanse | [Yonder 1.0.13](https://github.com/RMoura98/yonder/blob/v1.0.13/README.md) | [LookAway 2.5.2](https://lookaway.com/changelog/) |
| --- | --- | --- | --- |
| Price | **Free**, including multi-device LAN collaboration | Free | Standalone license, [US$19 for one device or US$29 for two](https://lookaway.com/pricing/) |
| Source | **Open source (MIT)** | Open source (MIT) | Closed source |
| Windows | Windows 10 and 11 | Windows 10 and 11 | [Coming soon](https://lookaway.com/pricing/) |
| Linux | No published build | AppImage, DEB, and RPM | — |
| macOS | Build targets: Apple silicon 11.0+, Intel 10.15+. Verified on Apple silicon with macOS 15.7.3. | 10.15 Catalina and later | [13 Ventura and later](https://lookaway.com/) |
| Break timers and schedules | Short and recurring long breaks, fixed-time breaks, office hours, and advance notifications | Short and recurring long breaks, fixed-time breaks, office hours, and advance notifications | Short and recurring long breaks, fixed-time breaks, office hours, and advance notifications. [Settings](https://lookaway.com/docs/setting-up/) · [Planned breaks](https://lookaway.com/docs/planned-breaks/) |
| Split-screen break | macOS, with Screen Recording permission to capture the desktop | Windows, macOS 10.15+, and Linux | [macOS 26 Tahoe and later](https://lookaway.com/blog/2026/11/18/lookaway-25-custom-reminders-and-a-break-that-splits-your-screen/) |
| Custom sounds, images, gradients, and messages | Custom sounds, images, and messages, plus gradient presets and custom CSS | Yes | Yes |
| Wellness reminders | Posture, blink, and up to 5 custom reminders | Posture, blink, and up to 5 custom reminders | Posture, blink, and up to 5 custom reminders. [LookAway 2.5](https://lookaway.com/blog/2026/11/18/lookaway-25-custom-reminders-and-a-break-that-splits-your-screen/) |
| Automation | Deep links, CLI, break-event scripts, and global shortcuts | `yonder://` links, CLI, break-event scripts, and global shortcuts | Siri, Focus Filters, and global shortcuts. [Shortcuts and AppleScript](https://lookaway.com/docs/automations/) |
| Smart Pause on macOS | Microphone or camera activity, full screen, display mirroring, screen recording, and selected apps | Microphone or camera activity, full screen, display mirroring, screen recording, and selected apps | Meetings, video playback, full screen, screen recording, and selected apps. [Smart Pause](https://lookaway.com/docs/high-engagement/) |
| Stats | Daily screen score, screen time, breaks, weekly trends, streaks, yearly heatmap, and CSV / Markdown / JSON export | Daily screen score, screen time, breaks, weekly trends, streaks, yearly heatmap, and CSV / Markdown / JSON export | Screen Score, screen time, breaks, and per-app and website usage. [Stats](https://lookaway.com/docs/stats/) |
| iPhone / iPad companion | — | — | [LookAway Mirror](https://lookaway.com/docs/mobile-sync/) |
| macOS distribution | Self-signed DMGs. See [first launch instructions](#open-expanse-for-the-first-time). | macOS notarization pending ([#6](https://github.com/RMoura98/yonder/issues/6)) | Standalone DMG, Homebrew, Mac App Store, and Setapp. [Installation guide](https://lookaway.com/docs/installation/) |
| **Multi-device LAN collaboration** | **One shared timer and activity report for up to 21 Mac and Windows computers**, with local timing while disconnected and automatic rejoins | Each device keeps its own timers and statistics. | Mac-to-iPhone or iPad break sync over the internet. [LookAway Mirror](https://lookaway.com/docs/mobile-sync/) |
| **Full menu bar card** | **Current, detailed statistics, and a monthly calendar** in one card, with **+1, +5, and +15-minute** controls for the next break countdown. | Basic tray popover with a countdown, daily overview, and quick actions. | [Quick Look](https://lookaway.com/blog/2026/04/07/lookaway-20-screen-score-liquid-glass-and-more/) shows the current session, screen score, and quick actions. |

## Features

- Choose a full-screen break, a gentle overlay, or a notification. Set how easy it is to skip a break, or lock your Mac when a break begins.
- Run focus sessions alongside eye breaks. Expanse can merge an eye break with a nearby focus break so you step away once.
- Add reminders to drink water or stretch, and keep them visible until you mark them done.
- Automate breaks with links such as `expanse://pause/30` and `expanse://resume`.
- Use Expanse in English or Simplified Chinese. The Chinese name is **憩眺**.

## Build from source

Install the Xcode Command Line Tools on macOS, then run:

```sh
git clone https://github.com/Dump-hack/expanse.git
cd expanse
./scripts/install-dev-deps.sh
./scripts/build-app.sh dev
```

Open the `Expanse.app` path printed by the build. For Windows, build an installer for ARM64 or x64. [Windows build instructions](CONTRIBUTING.md#build-windows-arm64-and-x64-installers-on-macos)

## Connect your devices

1. Put all computers on the same local network. On the computer that will keep the shared timer, open **Settings → Device sync** and choose **Create a shared group**. The app chooses a local address and uses the default port 17685. You can change the name, address, or port under **Advanced options**.
2. Select **Copy invitation** on the host. On each additional computer, open **Join a shared group**, paste the invitation, and submit. If the host supplies an IP address and connection key separately, use the manual entry option.
3. For each additional computer, select **Create invitation** on the host and copy the new invitation. Every invitation expires after five minutes and can be used once. Up to 20 clients can join the host, and the host can revoke a single device while the others stay connected.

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
