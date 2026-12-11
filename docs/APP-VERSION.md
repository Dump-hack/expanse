# 更新 Expanse 应用版本号

应用版本号以 `app/package.json` 的 `version` 为准。用 [sync-app-version.py](../scripts/sync-app-version.py) 一次同步 npm 和 Rust 的应用版本，供 macOS 和 Windows 打包使用。直接运行只需要 Python 3，无需安装第三方 Python 包或 Node.js。

## 更新到新版本

在项目根目录运行以下命令。把示例中的 `1.0.2` 换成目标版本。

```bash
python3 scripts/sync-app-version.py 1.0.2
python3 scripts/sync-app-version.py --check
```

Windows 上通过 Python Launcher 运行时，使用以下命令。

```powershell
py -3 scripts/sync-app-version.py 1.0.2
py -3 scripts/sync-app-version.py --check
```

正式版通常使用 `主版本.次版本.修订号`，脚本也接受 `1.0.2-beta.1` 这样的预发行版本和 `1.0.2+build.5` 这样的构建元数据。同步和检查成功时都会打印 `Expanse 1.0.2`。

## 同步范围

| 文件 | 更新内容 |
| --- | --- |
| `app/package.json` | 应用版本号的来源 `version` |
| `app/package-lock.json` | 锁文件顶层和根包 `packages[""]` 的版本 |
| `app/src-tauri/Cargo.toml` | Rust 应用包 `expanse` 的版本 |
| `app/src-tauri/Cargo.lock` | 锁文件中 `expanse` 包的版本 |

`app/src-tauri/tauri.conf.json` 的 `version` 保持为 `"../package.json"`，Tauri 会读取其中的版本号。脚本同步的是应用自身的版本，依赖版本由各自的依赖配置管理。已生成的 App、DMG 和 Windows 安装包要重新构建才会带上新版本号。参见 [构建和打包](RELEASE.md#构建和打包)。

## 检查与补同步

`--check` 只读检查，不会写入文件。发现不一致时，脚本会列出相关路径并以非零状态退出。要查看工作区的改动，可以运行：

```bash
git diff -- app/package.json app/package-lock.json app/src-tauri/Cargo.toml app/src-tauri/Cargo.lock
```

如果报 `Version differs in ...`，先确认 `app/package.json` 中的版本是否正确。版本正确时，用无参数命令补同步，再单独运行检查。版本号参数和 `--check` 需要分开使用。

```bash
python3 scripts/sync-app-version.py
python3 scripts/sync-app-version.py --check
```

原有 npm 入口 `npm --prefix app run version:sync -- 1.0.2` 也会调用同一个 Python 脚本，需要 `python3` 在命令搜索路径中。
