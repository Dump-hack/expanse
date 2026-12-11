# Expanse macOS 本地发行

正式发行选择所有者在系统钥匙串中已有的 `Expanse_sign` 长期自签名身份。开发构建继续使用临时签名。工程的 Bundle ID 为 `com.expanse`，最低目标为 macOS 10.15。请按产物实际架构分别验收 Apple 芯片和 Intel 版本。

## 正式签名身份

正式签名复用系统钥匙串里的原私钥。发行脚本只读取身份和发起签名，系统钥匙串的信任和锁定状态由所有者管理。更改 Bundle ID 后，指定要求（DR）改为 `com.expanse` 与原证书指纹。下列命令为新标识建立一份独立公开基准，继续使用原有证书和私钥。保留旧的 `system-signing-identity` 目录以验证已分发的旧标识安装包。迁移到另一台发行 Mac 时，需先恢复同一签名身份。

证书工具需要 OpenSSL 3 或更新版本。脚本优先选择 Homebrew 的 `openssl@3`，也可通过 `OPENSSL` 指定本机可执行文件。

```bash
identity_dir="$HOME/.config/expanse/system-signing-identity-com.expanse"
keychain=/Library/Keychains/System.keychain

(umask 077; mkdir -p "$HOME/.config/expanse")
./scripts/init-release-identity.sh --use-system-keychain \
  --identity-dir "$identity_dir" \
  --certificate-sha256 0B42CFD4FD6A70180536121C6769F6BF4A86159F761EA0EE256B1527138D2CB1
```

发行预检要求本机按照 Code Signing 策略接受该身份。检查结果见 [验收记录](RELEASE-VALIDATION.md)。这张证书的主体包含个人邮箱，公开分发的 App 签名会携带证书。请在公开发行前审阅证书主体。

## 独立测试身份

隔离测试使用专用钥匙串和单独的 Bundle ID。请从独立测试工程运行以下命令，选用仓库外的私有目录和新的公开基准目录。

```bash
private_dir="$HOME/.config/expanse/test-release-signing"
identity_dir="$PWD/signing"
keychain="$HOME/Library/Keychains/expanse-test.keychain-db"

mkdir -p "$HOME/.config/expanse"
./scripts/init-release-identity.sh --initialize \
  --private-dir "$private_dir" --identity-dir "$identity_dir"
./scripts/init-release-identity.sh --check \
  --private-dir "$private_dir" --identity-dir "$identity_dir"
```

使用 Keychain Access 创建独立的发行 Keychain。保留现有默认 Keychain，在需要时解锁专用 Keychain，然后导入经验证的 P12。

```bash
./scripts/import-release-identity.sh \
  --private-dir "$private_dir" --identity-dir "$identity_dir" --keychain "$keychain"
```

只有 `macos-release-cert.pem` 和 `identity.json` 属于公开身份基准。请核对 `identity.json` 内的 Bundle ID、证书 SHA-256、RSA 位数和到期时间。独立保存加密私钥、原始证书、P12、对应密码和公开基准。长期身份应有至少两份独立加密备份，密码放在受控的密码管理器中。

如本机签名拒绝自签名身份，在隔离环境记录 `security find-identity` 和 `codesign` 的结果。后者通过钥匙串搜索列表构建证书链。测试期间对用户信任或搜索列表的临时调整需要所有者同意，并在验收后恢复。最终用户无需导入该证书。

## 构建和打包

应用发行版本由 `app/package.json` 提供。Tauri 直接引用该文件，构建和发行脚本也从这里读取。要升版，在仓库根目录运行 `python3 scripts/sync-app-version.py 1.0.2`，将示例版本换成要发布的版本。构建前会检查这些值是否一致。参见 [应用版本号更新说明](APP-VERSION.md)。

正式发行可以在一台 Mac 上交叉编译两个架构。`--release-targets` 安装两个 macOS Rust 目标，Node.js 和 Rust 工具链仍按构建 Mac 的架构运行。请选择尚不存在的输出目录。

```bash
./scripts/install-dev-deps.sh --release-targets
mkdir -p "$PWD/dist"
version=$(node -p 'require("./app/package.json").version')
./scripts/release-macos.sh \
  --identity-dir "$HOME/.config/expanse/system-signing-identity-com.expanse" \
  --keychain /Library/Keychains/System.keychain \
  --output "$PWD/dist/expanse-${version}-macos"
```

脚本先校验证书和钥匙串，再运行现有 JS 和 Rust 测试。两个 Rust 目标分别编译，App 分别签名和打包。每个 DMG 都会重新挂载，检查包内 App 的实际 Mach-O 架构、签名和固定 DR。输出目录包含以下文件和一份 `SHA256SUMS.txt`。

| 适用设备 | Rust 目标 | DMG |
| --- | --- | --- |
| Apple Silicon Mac | `aarch64-apple-darwin` | `Expanse_<版本>_arm64_release.dmg` |
| Intel Mac | `x86_64-apple-darwin` | `Expanse_<版本>_x86_64_release.dmg` |

加上 `--zip` 会为每个架构多生成一个 ZIP，解包验签后纳入同一份校验清单。脚本将产物保留在本机，并拒绝覆盖已有输出目录。使用专用测试钥匙串时，操作者事先解锁，由发行脚本在签名后锁定。

不带参数运行 `./scripts/build-app.sh` 可以打开交互菜单。首次构建签名 App 时，菜单会列出已配置钥匙串中系统认可的代码签名身份。选择后，菜单把证书名称、指纹、钥匙串路径和公开证书基准的位置写入 `~/.config/expanse/macos-signing.json`。以后的交互构建读取这份配置。若需另选身份，可通过 `EXPANSE_SIGNING_CONFIG` 指定一个新的配置文件路径。仓库忽略 `macos-signing.json` 和自动保存的公开证书基准目录。

构建选项默认选择本机架构，也可选择 `arm64`、`x86_64` 或 `both`。选择 `both` 前先安装两个目标。若首次操作是给已有 App 打包，菜单会要求输入该 App 的公开签名基准目录。

| 菜单 | 操作 | 输出 |
| --- | --- | --- |
| 2 | 构建并签名正式版 App | 按架构保存可供后续打包的 `Expanse.app`。 |
| 4 | 使用已有签名 App 打包 DMG | 输入 `.app` 的绝对路径。脚本验签后生成 DMG 和 SHA-256 清单。 |
| 5 | 构建、签名正式版 App 并打包 DMG | 在同一个输出目录的 `apps/` 和 `dmg/` 中分别保留签名 App 和磁盘映像。 |

自动化可以用 `./scripts/release-macos.sh --app-only` 配合签名参数单独输出签名 App，再用 `./scripts/package-macos.sh` 打包已有 App。`--target` 可在正式构建时指定一个 Rust 目标。`./scripts/build-app.sh` 的显式 `dev`、`dev-dmg`、`release`、`release-dmg` 参数仍可用于原有构建流程。

## 验证与人工分发

在可信渠道发布前完成对应版本的验收，并由所有者批准。从独立渠道确认公钥证书指纹后，可以核对安装包清单和解包得到的 App。

```bash
# 在安装包目录中执行
shasum -a 256 -c SHA256SUMS.txt

# 回到仓库根目录，替换为本机实际验证的 App 路径
./scripts/verify-release-identity.sh --identity-dir "$identity_dir" /path/to/Expanse.app
```

发行脚本生成本地资产。所有者可人工上传 DMG、可选 ZIP 和 SHA-256 清单，再重新下载核对。保留已公开的历史资产，修复通过新版本发行。未公证的安装包可能被 Gatekeeper 拦截。安装前核对来源和签名，再使用 macOS 提供的单 App 放行选项。

升级时退出 Expanse，并在相同的「应用程序」位置替换旧版。使用 `com.expanse` 的版本会在 `~/Library/Application Support/com.expanse/` 使用独立的本地资料。设置导入和导出使用 `.expanse.json` 备份及 `expanse_backup` 格式标记。旧格式备份需在原版本中使用。要重新配对，请打开「设备同步」。首次启动时如果 macOS 提示访问本地网络或录屏，请为新标识授权。在「系统设置 → 通用 → 登录项」核对开机启动状态。

在「设置 → 关于」点击「导出设置」后，在系统保存窗口选择文件夹和文件名，再点击保存。取消会关闭窗口且不生成备份。

## 恢复

系统钥匙串中的 `Expanse_sign` 从所有者保管的原始身份备份恢复。恢复后再次核对证书指纹，并用隔离产物确认签名。

对于本项目脚本生成的身份，还原原始加密私钥、`rsa.password`、原始证书和公开基准，再运行 `--check`。私有目录使用 `0700` 权限，文件使用 `0600`。若仅 P12 损坏或丢失，恢复原来的 `p12.password` 或生成新的安全密码文件，然后按原证书和私钥重封装。

```bash
./scripts/init-release-identity.sh --rebuild-p12 \
  --private-dir "$private_dir" --identity-dir "$identity_dir"
```

恢复后确认原证书 SHA-256 与原 DR 一致。脚本会把被替换的 P12 保留为 `release.p12.previous`，再次修复前需先归档该备份。签名私钥丢失或疑似泄露时暂停发行，由所有者处理身份迁移。
