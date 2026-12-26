# Expanse

[简体中文](README.zh-CN.md)

<p align="center">
  <img src="app/src-tauri/icons/icon.png" width="200" alt="Expanse app icon">
</p>

**Expanse is a free, open-source alternative to LookAway for macOS and Windows.** Set up 20-20-20 eye breaks, longer rests, and posture or blink reminders. Pick up the same break timer when you switch computers, and control it straight from the menu bar or system tray.

[Download Expanse](https://github.com/Dump-hack/expanse/releases) · [LAN sharing group](#multi-device-lan-sharing-group) · [Tray card](#menu-bar-and-system-tray-card) · [v1.0.2 release notes (Chinese)](docs/CHANGELOG-v1.0.2.md)

> **Upgrading a sharing group?** Versions 1.0.2 and 1.0.1 cannot sync with each other. Update every Mac and Windows PC in the group to v1.0.2 together.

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

**See when your next break is due and act without opening Settings.** Left-click the Expanse icon in the macOS menu bar or Windows system tray to open the card. Click again or press Esc to close it, double-click to open Settings, or right-click for the shortcut menu. On macOS 27.x, Expanse uses your system double-click speed.

If you use a sharing group, the card shows how many devices are online and when the timer reconnects or switches to local timing.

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

Before the heads-up card appears, starting a break from the tray gives you a manual short break. While the card is visible, either button starts the scheduled break early, including a long break or a focus break. Both cards add time to the current countdown. With 55 seconds left, adding 5 minutes gives you 5 minutes and 55 seconds.

*Screenshots show the English interface with example devices and activity.*

## Comparison with Yonder and LookAway

| Feature | Expanse | [Yonder 1.0.13](https://github.com/RMoura98/yonder/blob/v1.0.13/README.md) | [LookAway 2.5.2](https://lookaway.com/changelog/) |
| --- | --- | --- | --- |
| Price | **Free**, including multi-device LAN collaboration | Free | Standalone license, [US$19 for one device or US$29 for two](https://lookaway.com/pricing/) |
| Source | **Open source (MIT)** | Open source (MIT) | Closed source |
| Windows | We recommend **Windows 10 version 1809 or later** (x64 or ARM64) for automatic media pausing during breaks. Both builds passed launch tests on Windows 11 ARM64. Windows 10 is untested. | Windows 10 and 11 | [Coming soon](https://lookaway.com/pricing/) |
| Linux | No published build | AppImage, DEB, and RPM | — |
| macOS | Build targets: Apple silicon 11.0+, Intel 10.15+. Selected features tested on Apple silicon with macOS 15.7.3 and 27.3. | 10.15 Catalina and later | [13 Ventura and later](https://lookaway.com/) |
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

## Keep the timer running while watching videos on Mac

Expanse can count screen time while a video is playing and visible in the **Bilibili app for macOS**, even when you’re not using the keyboard or mouse. Pause the video or minimize the player and Expanse resumes checking for keyboard and mouse activity.

This experimental feature is off by default and currently supports only the Bilibili app for macOS. In **Settings → Screen Breaks → More**, turn on **Stay active while watching videos (experimental)** and grant Expanse Accessibility access when prompted.

The setting syncs across your sharing group. When one Mac detects visible playback, the shared timer keeps running for everyone. Grant Accessibility access separately on each Mac you use to watch videos.

## Features

- Choose a full-screen break, a gentle overlay, or a notification. Set how easy it is to skip a break, or lock your Mac when a break begins.
- Run focus sessions alongside eye breaks. Expanse can merge an eye break with a nearby focus break so you step away once.
- Set **Stay until done** separately for blink, posture and custom reminders such as drinking water. A single reminder fades out after its animation unless you keep it visible. In that case, **Done** appears below the graphic. On Mac, clicking **Done** or the blink reminder’s smiley face keeps Settings in the background.
- Each new reminder plays once in due order. With **Combine due reminders** on, a summary appears only when at least two reminders are pending. Rows without **Stay until done** disappear after five seconds. With grouping off, the animations play first, then you can mark the reminders you kept visible as done one at a time.
- Automate breaks with links such as `expanse://pause/30` and `expanse://resume`.
- Use Expanse in English or Simplified Chinese. The Chinese name is **憩眺**.

## Build from source

### Build the macOS app

On a Mac, install the Xcode Command Line Tools (`xcode-select --install`) and make sure `python3` is available. To try Expanse locally, run these commands in Terminal.

```sh
git clone https://github.com/Dump-hack/expanse.git
cd expanse
./scripts/install-dev-deps.sh
./scripts/build-app.sh dev
```

The setup script finds or installs the project's pinned Node.js and Rust versions and downloads dependencies. Open `Expanse.app` at the path printed when the build finishes. For subsequent builds, run `./scripts/build-app.sh dev` from the repository root. Use `./scripts/build-app.sh dev-dmg` to also create a disk image.

### Choose a build or installer

Run `./scripts/build-app.sh` without arguments from the repository root. The menu and signing prompts are always in English. Enter a number and press Return, or enter `q` to quit.

| Output | Menu choice |
| --- | --- |
| macOS development build | **1** for the app, **3** for the app and DMG |
| Signed macOS release | **2** to build and sign the app, **4** to package an already signed app as a DMG, **5** to build, sign, and package |
| Windows development installer | **9** for x64, **10** for ARM64, **11** for both |
| Windows release installer | **6** for x64, **7** for ARM64, **8** for both |

**Signed macOS builds** require a code signing identity in Keychain. To build for both Apple Silicon and Intel, run `./scripts/install-dev-deps.sh --release-targets` first, then choose **2** or **5** and enter `both` at the architecture prompt. [Signing and packaging guide](docs/RELEASE.md#构建和打包)

**Windows installers** are cross-compiled on macOS. Before choosing **6–11**, set up the Windows Rust targets, `cargo-xwin`, LLVM, LLD, and NSIS. [Windows toolchain setup](CONTRIBUTING.md#build-windows-arm64-and-x64-installers-on-macos)

To build a Windows development installer directly, run `./scripts/build-windows-cross.sh x64 dev` or `./scripts/build-windows-cross.sh arm64 dev`. The build prints the path to the `.exe`. By default, installers go under `app/src-tauri/target/<target>/debug/bundle/nsis/` for development builds and `app/src-tauri/target/<target>/release/bundle/nsis/` for releases.

Each Windows build also copies the installers to a new directory under `dist/` at the repository root. The directory name includes the version, `dev` or `release`, and a timestamp. Options **8** and **11** put both architectures in the same directory with `SHA256SUMS.txt`. The terminal prints each archived path.

### Build message language

On macOS, build scripts use your first preferred system language for progress and results. If that setting is unavailable, they check `LC_ALL`, `LC_MESSAGES`, then `LANG`. Unsupported languages fall back to English. Menus and interactive prompts stay in English. Technical diagnostics and output from tools such as Cargo and npm keep their original wording.

To use English for a single macOS development build, run

```sh
EXPANSE_BUILD_LANG=en ./scripts/build-app.sh dev
```

Replace `en` with `zh` (Simplified Chinese), `ja` (Japanese), `de` (German), `fr` (French), `es` (Spanish), or `pt` (Portuguese). Omit `dev` to open the menu with the same language setting for the build you choose.

### Change the app version (optional)

Skip this step to build the version in the repository. To set a new version, run the following from the repository root **before building**, replacing `1.0.3` with your target version.

```sh
python3 scripts/sync-app-version.py 1.0.3
python3 scripts/sync-app-version.py --check
```

The first command updates the npm and Rust manifests and lockfiles. The second checks them without writing files. Both macOS and Windows builds run this check automatically. If you already edited `app/package.json`, run `python3 scripts/sync-app-version.py` without arguments to sync the other files. Rebuild the app and installers to pick up the change. [Versioning guide](docs/APP-VERSION.md)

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
