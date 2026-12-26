Expanse is a free, open-source break reminder for macOS and Windows. In v1.1.0, each new wellness reminder plays in full without replaying earlier reminders. While a break alert is visible, the tray and the alert handle break controls the same way. In standalone mode, the timer uses your time-away setting when you reopen Expanse.

憩眺是一款适用于 macOS 和 Windows 的免费开源休息提醒应用。v1.1.0 让同时到期的健康提醒逐项播完，旧提醒不再重复播放。休息预告出现后，从托盘或预告卡片操作，计时结果一致。单机退出再打开，也会按你设置的离开时长决定是否重新计时。

> [!IMPORTANT]
> **Need a few more minutes?** Use **+1m**, **+5m**, or **+15m** to keep your progress. **Skip next** starts a fresh work cycle and resets all wellness reminder timers, even if **Reset reminder timers after a break** is off.
>
> **只想多工作几分钟？** 点「+1 分」「+5 分」或「+15 分」可以保留当前进度。「跳过下次」会开始新的工作周期，同时重置所有健康提醒的计时，即使关闭了「休息后重置提醒计时」也一样。

## Downloads / 下载

| Platform / 平台 | File / 文件 |
| --- | --- |
| macOS · Apple silicon / Apple 芯片 | `Expanse_1.1.0_arm64_release.dmg` |
| macOS · Intel / Intel 芯片 | `Expanse_1.1.0_x86_64_release.dmg` |
| Windows · ARM64 | `Expanse_1.1.0_arm64-setup.exe` |
| Windows · x64 | `Expanse_1.1.0_x64-setup.exe` |

## Install and verify / 安装与校验

**macOS.** Download the DMG for your Mac. In Terminal, run the line for that file and compare the result with its SHA-256 below. If it matches, quit the previous version, open the DMG, and drag Expanse into Applications.

**macOS。** 下载与 Mac 芯片对应的 DMG。在「终端」运行对应的一行命令，核对下方同名文件的 SHA-256。确认一致后，退出旧版，打开 DMG，将憩眺拖入「应用程序」。

```sh
shasum -a 256 "$HOME/Downloads/Expanse_1.1.0_arm64_release.dmg"
shasum -a 256 "$HOME/Downloads/Expanse_1.1.0_x86_64_release.dmg"
```

Both Mac apps are self-signed and have not been notarized by Apple. If the source is trusted and the hash matches, try opening Expanse once. If macOS cannot verify the developer, go to **System Settings → Privacy & Security → Open Anyway**. Stop if the hash differs or macOS reports malware. [Apple Support](https://support.apple.com/en-us/102445)

两个 Mac 版本均为自签名，未经 Apple 公证。确认来源可信、校验值一致后，先尝试打开一次憩眺。如果 macOS 提示无法验证开发者，可在「系统设置 → 隐私与安全性」中选择「仍要打开」。如果校验值不一致或系统报告恶意软件，请停止打开。[Apple 支持](https://support.apple.com/zh-cn/102445)

```sh
# Optional, after verification and installation / 校验并安装后按需执行
xattr -dr com.apple.quarantine "/Applications/Expanse.app"
```

**Windows.** Check **Settings → System → About → System type** to choose ARM64 or x64. Run the matching line in PowerShell and install only if the hash matches. Both installers are unsigned, so Windows may show a SmartScreen warning. [Microsoft Learn](https://learn.microsoft.com/en-us/windows/apps/package-and-deploy/smartscreen-reputation)

**Windows。** 在「设置 → 系统 → 关于」查看「系统类型」，选择 ARM64 或 x64 安装包。在 PowerShell 中运行对应的一行命令，确认校验值一致后再安装。两份安装包均未签名，Windows 可能显示 SmartScreen 提示。[Microsoft Learn](https://learn.microsoft.com/zh-cn/windows/apps/package-and-deploy/smartscreen-reputation)

```powershell
Get-FileHash -Algorithm SHA256 "$env:USERPROFILE\Downloads\Expanse_1.1.0_arm64-setup.exe"
Get-FileHash -Algorithm SHA256 "$env:USERPROFILE\Downloads\Expanse_1.1.0_x64-setup.exe"
```

### SHA-256

```text
5d37661619a46b929d00192602802d4c7183dce4ddc048e132cb5f25ecde801e  Expanse_1.1.0_arm64_release.dmg
2805034f351a67e92363c10e63b88edf20e2f81c1b90c0945bab75f48366482d  Expanse_1.1.0_x86_64_release.dmg
31a8f817b0ac145ad2983f0966d91b08cf5d8f5fea719d9a83e2036409afc1e5  Expanse_1.1.0_arm64-setup.exe
b146cff2bb7933f20948806c2bf5b0e7ac2d19ce69253695b89c55a3aafa58b2  Expanse_1.1.0_x64-setup.exe
```

## Changelog / 更新日志

### Wellness reminders / 健康提醒

**One reminder, one animation.** A single reminder no longer opens a separate card or shows a **Dismiss reminder** button. With **Stay until done** on, the animation holds on the last frame. Click the graphic or **Done** below it. With the option off, the reminder fades out when the animation ends.

**单项提醒只播一次动画。** 不再额外弹出单行卡片，也去掉了「忽略提醒」胶囊。开启「保持显示直到完成」后，动画会停在最后一帧，点击图形或下方的「完成」即可。关闭时，动画播完就自动收起。

**Only new reminders play.** If **Drink water** comes due before you finish **Blink**, the blink reminder fades out while the water animation plays. The blink reminder then returns without replaying or being counted twice.

**新提醒来了，旧提醒先淡出。** 比如眨眼还没点「完成」，喝水又到期了，屏幕上就只播放喝水动画。播完后，眨眼会重新出现，既不重播动画，也不重复计算提醒次数。

**Several reminders at once.** Even with combining off, each new reminder plays in full, in the order it came due. You hear at most one sound per batch. Set **Stay until done** for each reminder and use **Combine due reminders** to choose what happens next.

**多项同时到期，动画依次播完。** 无论是否合并，新提醒都按到期顺序各播放一次，同一批最多响一次。你可以为每项提醒单独设置「保持显示直到完成」，再用「合并到期的提醒」决定是否汇总。

| Stay until done / 保持显示直到完成 | Combine due reminders / 合并到期的提醒 | After the animations / 多项动画播完后 |
| --- | --- | --- |
| Off / 关 | Off / 关 | The reminders fade out automatically. / 自动收起，无需点击。 |
| Off / 关 | On / 开 | One card appears for 5 seconds, then fades out. / 显示一张合并卡片，停留 5 秒后淡出。 |
| On / 开 | Off / 关 | Click **Done** under each graphic to see the next one. / 按到期顺序显示图形，点击下方的「完成」后显示下一项。 |
| On / 开 | On / 开 | Finish individual items on one card or click **Mark all done**. / 在合并卡片中逐项完成，或点击「全部完成」。 |

A combined card opens only when at least two reminders are pending. If **Blink** and **Drink water** appear together and only **Blink** has **Stay until done** on, the water reminder disappears after 5 seconds. The blink reminder stays on the card. We fixed an issue on some Macs where **Mark all done** stayed visible with only one item left. Automatic dismissal never counts as completion.

至少有两项待处理时才会出现合并卡片。比如眨眼和喝水同时到期，只有眨眼开启了「保持显示直到完成」，5 秒后喝水会自动消失，眨眼留在原来的卡片里。修复了部分 Mac 此时仍显示「全部完成」的问题。自动收起不计为完成。

**A consistent look.** The combined card, custom reminders like **Drink water**, and the single **Done** button now use the same translucent dark style as the break countdown in both light and dark themes.

**卡片和胶囊样式统一。** 合并卡片、喝水等自定义提醒的胶囊和单项「完成」按钮都沿用休息倒计时的深色半透明样式，浅色和深色主题下保持一致。

**Other fixes.** When Smart Pause ends, delayed reminders use your latest settings. Disabled or deleted reminders stay hidden. The Chinese interface no longer mistakes the last letter of words like `StandingStretch` for a time unit. On macOS 27, the first reminder no longer interrupts typing.

**其他修复。** 智能暂停结束后，暂缓的提醒按最新设置显示，已关闭或删除的项目不再弹出。中文界面不再把 `StandingStretch` 等自定义文字的末尾误当成时间单位。修复了 macOS 27 上首次弹出健康提醒时可能打断键盘输入的问题。

### Break and reminder timers / 休息和健康提醒的计时

**Skipping resets both timers.** Suppose you take a break every 50 minutes and get a blink reminder every 15 minutes. Click **Skip next** after 12 minutes of work and the next break is 50 minutes away, with the next blink reminder in 15 minutes. Reminders already on screen remain available.

**「跳过下次」同时重置两种计时。** 假设每工作 50 分钟休息一次，每 15 分钟提醒眨眼。工作 12 分钟后点「跳过下次」，下次休息还剩 50 分钟，下次眨眼还剩 15 分钟。已经显示的提醒仍可处理。

**A fresh start after a break.** With **Reset reminder timers after a break** on, finishing a break or spending enough time away resets reminder progress and clears reminders still waiting to appear. A shorter absence preserves your progress.

**休息后按设置重新计时。** 开启「休息后重置提醒计时」后，完成休息或离开电脑达到设定时长，都会清零提醒进度，清除上一轮还没弹出的提醒。短暂离开仍保留进度。

**Breaks take priority.** When a break and a reminder are due together, the reminder waits while you finish typing and take your break. If reminder resets are off, it appears after the break.

**休息和健康提醒同时到期，优先休息。** 从等待你打完字到休息结束，健康提醒都不会抢先弹出。关闭「休息后重置提醒计时」时，同时到期的提醒会在休息后显示。

**Restarting in standalone mode.** The **Treat time away as a break after** setting now applies when you quit and reopen Expanse. The fixed 10-minute limit is gone. Set it to 15 minutes and quit during a work cycle. Reopen after 10 minutes to pick up where you left off, or after 15 minutes to start a new cycle. Time while the app is closed never counts as work.

**单机退出再打开，也按设定的离开时长计时。** 取消了原来固定的 10 分钟限制。比如将「离开电脑超过以下时间视为休息」设为 15 分钟，工作中退出憩眺，10 分钟后打开会接着原来的进度计时，满 15 分钟再打开才会开始新一轮。退出期间不累计工作时间。

### Break alerts, tray controls, and focus sessions / 休息预告、托盘与专注时段

**The tray follows the break alert.** Before an alert appears, **Start break** in the tray starts a manual short break. While the alert is visible, both cards let you start the scheduled break early, add time, or skip it. Long breaks and focus breaks keep their full duration. The Chinese label for **Start break** now makes it clear the break begins immediately.

**预告出现后，从两处操作结果一致。** 中文托盘卡片上的「开始休息」改为「立即休息」。预告出现前，点它仍会开始一次手动短休息。预告显示期间，从托盘或预告卡片都能提前开始本次计划休息，长休息和专注休息均按原定时长进行。加时和跳过的处理也一致。

**Extra minutes add up.** With 55 seconds left, **+1m**, **+5m**, and **+15m** give you 1:55, 5:55, and 15:55 respectively. Work and reminder progress stay intact. If you add time in the last 10 seconds, the final warning clears and returns when the countdown reaches 10 seconds again.

**加时从当前剩余时间算起。** 比如还剩 55 秒，分别点「+1 分」「+5 分」或「+15 分」，倒计时会变为 1 分 55 秒、5 分 55 秒或 15 分 55 秒。已累计的工作和健康提醒时间都会保留。在最后 10 秒加时后，预告会恢复普通提示，再次倒数到 10 秒时才提示休息即将开始。

**Focus and eye breaks move together.** Postponing a combined break delays both parts and preserves the focus time you’ve earned. Skipping a long break makes the next break a short one. Rescheduling also clears any time spent waiting for you to stop typing.

**专注休息和护眼休息一起推迟。** 推迟合并的休息时，护眼休息不会在原定时间单独弹出，已完成的专注时间也会保留。跳过长休息后，下一次从短休息开始。重新安排休息时间后，上一轮等待你停止输入的时间不会带到下一轮。

### Shared timers / 多台电脑共享计时

**The timer pauses when everyone steps away.** When all devices are idle, brief network delays no longer cause Expanse to count time away as work.

**离开电脑后不再误算工作时间。** 当所有设备都处于空闲状态时，短暂的网络延迟不会再打断全组的离开计时。

**Reminders stay in sync.** Reminders at the end of a long queue now have time to play on every device. Finish an item on one computer and it closes on the others. On a shared card, **×** closes the item for everyone without marking it done. A single shared reminder with **Stay until done** on expires after 120 seconds. This also leaves the completion count unchanged.

**多项提醒能在各台设备上依次播完。** 修复了队列靠后的提醒可能还没播完就过期的问题。在一台电脑上完成提醒，其他在线设备会同步收起对应项目。在共享卡片上点「×」会为全组关闭该项。协同模式下，如果只有一项开启了「保持显示直到完成」的提醒，120 秒后会自动收起。这两种情况都不计为完成。

**Your local settings return when you leave.** If you rejoin a group and later leave, Expanse restores the settings you had just before you rejoined. Reconnecting after a brief outage keeps the existing backup. Other devices receive more reliable notifications when a member leaves, a device is removed, or the group is disbanded.

**退组时恢复本机设置。** 即使多次加入同一个共享组，退组时也会恢复最近一次入组前的设置。短暂断线后自动重连仍保留原来的备份。成员退出、设备被移除或共享组解散时，其他设备也能更可靠地收到通知。

### Building from source / 自行构建

Build and signing menus, prompts, and input errors now use English. Build progress follows your system language and supports Chinese, English, Japanese, German, French, Spanish, and Portuguese.

构建和签名脚本的菜单、输入提示和输入错误提示统一使用英文。构建进度跟随系统语言，支持中文、英文、日文、德文、法文、西班牙文和葡萄牙文。

## Verification / 验证范围

All four release packages matched their SHA-256 manifests. We verified the app version and architecture in each package, both Mac app signatures, and the integrity of both Windows installers.

四份正式安装包的 SHA-256 均与各自的校验清单一致。已核对每个包内的应用版本和架构，两份 Mac 应用通过签名校验，两份 Windows 安装包通过完整性检查。

We tested reminders, tray controls, and shared timers with development builds on two Macs (macOS 27.3 and 15.7.3) and a Windows 11 ARM64 virtual machine. These tests did not include installing the four release packages.

健康提醒、托盘操作和共享计时使用开发版在两台 Mac（macOS 27.3 和 15.7.3）及 Windows 11 ARM64 虚拟机上验证。这些测试未包含四份正式安装包的安装流程。

[Full changelog / 完整更新日志](https://github.com/Dump-hack/expanse/blob/v1.1.0/docs/CHANGELOG-v1.1.0.md) · [Compare v1.0.2 and v1.1.0 / 查看代码变更](https://github.com/Dump-hack/expanse/compare/v1.0.2...v1.1.0)
