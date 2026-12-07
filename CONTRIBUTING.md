# Contributing to Expanse

Use [GitHub Issues](https://github.com/Dump-hack/expanse/issues) to report bugs or suggest features. For LAN sync issues, include the macOS versions and whether you reproduced the behavior on one or two Macs.

## Development setup

Install the Xcode Command Line Tools. Then clone and build the app:

```sh
git clone https://github.com/Dump-hack/expanse.git
cd expanse
./scripts/install-dev-deps.sh
./scripts/build-macos.sh dev
```

From the repository root, run the Rust and JavaScript test suites:

```sh
bash -c '
  source ./scripts/install-dev-deps.sh
  yonder_configure_toolchain check
  cargo test --locked --manifest-path app/src-tauri/Cargo.toml
  node --test app/src/js/*.test.mjs
'
```

## Where things live

```
app/src/                 The UI: plain HTML, CSS and JavaScript (no framework, no bundler)
  index.html, js/settings.js   Settings window
  break.html, js/break.js      Break screen (blurred desktop, split screen, backdrops)
  prebreak.html, cursor.html   Heads-up card and the cursor countdown
  reminders.html               Posture, blink and custom reminders
  js/sounds.js                 Synthesized sounds (Web Audio)
  js/backgrounds.js            Animated backdrops, gradients, split-screen textures
app/src-tauri/src/
  engine.rs                The break scheduler: a 1-second state machine that returns effects
  lib.rs                   Tray, windows, commands, global shortcuts, the tick loop
  platform.rs              OS integrations: idle time, smart pause, lock screen, screenshots, tray glyph
  settings.rs, stats.rs    Persisted settings and daily stats
website/                   The original Yonder website
```

A good mental model: `engine.rs` decides **what** should happen, `lib.rs` makes it happen on screen,
and `platform.rs` talks to the operating system.

## Adding a translation

All text lives in `app/src/i18n/<code>.json`. The files are keyed by the English text, so anything missing
simply shows in English.

1. Copy `app/src/i18n/en.json` to `app/src/i18n/<code>.json` (e.g. `it.json`) and translate the **values**.
   Keep `{placeholders}` and `<code>`/`<kbd>` tags as they are.
2. Add the language to `LANGUAGES` in `app/src/js/i18n.js` (with its native name) and, if it needs special
   ordinals or plurals, to `ordinal()` / `plural()` there.
3. Add the file to `dicts()` and the code to `SUPPORTED` in `app/src-tauri/src/i18n.rs`. The tray menu and
   status line read the same file.
4. Run the app, pick the language in Settings → General, and check that long strings still fit.

## Pull requests

- Keep each PR focused on one change, and describe what you tested and on which OS.
- Use clear commit messages in the [Conventional Commits](https://www.conventionalcommits.org/) style
  (`feat(ui): …`, `fix(core): …`, `docs: …`).
- Match the existing style: `cargo fmt` for Rust; for the UI, plain modern JavaScript and the CSS tokens in
  `app/src/css/base.css` (both light and dark themes).
- UI changes: please attach a screenshot or short clip, and if the change shows up in a teaser, re-record it with
  `node tools/teasers/teasers.mjs <scene>` (see [tools/teasers](tools/teasers/README.md)) and commit the new media too.
- Respect privacy: Keep single-device use local. Device sync should only send the data required to paired devices on the local network.

## Code of conduct

Be kind, assume good intent, and keep discussions constructive. Harassment of any kind isn't tolerated.
