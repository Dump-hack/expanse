# macOS RSA-4096 持久化自签名工程实施指南

> **交付对象：Codex / 项目开发者**  
> **适用项目：Expanse（macOS App）**  
> **版本：V1.4 · 2026-12-07（合并构建入口 build-app.sh 版）**  
> **目标：Persistent Self-Signed Code Signing · RSA-4096**  
> **参考实现：Pausely 的证书初始化及代码签名部分；不复制其任何签名身份。**
>
> **本版范围：** 本地生成与备份长期签名身份、本地构建、签名、验签、DMG/ZIP 打包及人工分发。不集成应用自动更新框架，不配置云端构建、签名或自动发布。新建生产身份固定 RSA-4096；保留原有 SHA-256 证书签名、7300 天有效期、固定 DR 及历史身份保护机制。**以项目现有 `scripts/build-macos.sh` 为主文件，将 V1.3 规划的 `build-release.sh` 职责直接合并进去，最终重命名为 `scripts/build-app.sh`。不保留两个旧构建入口，不新增薄包装或另写 Tauri 编译流程。**

本文提供实施规格、命令参考和验收清单，仍需在实际工程中实施和验证。本次以 V1.3 全文及用户提供的原始 `build-macos.sh`（94 行）为直接依据，保留其 Tauri 编译主体、四种构建模式及产物路径规则，并将正式发行的 staging 交接逻辑合并到统一构建入口；尚未取得 `install-dev-deps.sh`、实际 Tauri/Rust 配置、其余源码、Bundle ID 和历史证书。实际产品名称必须从项目配置读取。Codex 必须从真实工程解析路径、架构、版本及 entitlements，并在目标 macOS 上实测。文中相对路径按项目根目录解释；现有工程路径可复用，不强制搬迁。

## 0. 给 Codex 的执行指令

将本文放入项目根目录或 `docs/`，向 Codex 提交：

```text
请完整阅读本指南、AGENTS.md、README、现有 scripts/build-macos.sh、
scripts/install-dev-deps.sh、app/package.json、app/src-tauri/tauri.conf.json、
Cargo.toml/Cargo.lock、Tauri 平台配置、Info.plist、entitlements 和历史发布记录。
先审计，再实现 RSA-4096 持久化自签名的纯本地构建、签名、校验、
打包和维护流程。不要引入自动更新框架、远程签名、云端发布、
远程密钥存储或上传生产密钥的功能。
保留现有产品功能、Bundle ID、用户数据、权限配置及既有生产身份。
新建生产签名身份必须使用 RSA-4096 和 SHA-256、7300 天有效期；
若已有非 RSA-4096 生产身份，停止自动迁移并提交风险分析，由所有者批准。
不得复制参考项目的密钥、证书、Bundle ID 或品牌资源。
以现有 scripts/build-macos.sh 为主文件，直接合并 V1.3 中 build-release.sh
的参数校验、本次构建产物检查、独立 staging 复制和机器可读路径返回逻辑，
最终将主文件重命名为 scripts/build-app.sh。
不再创建 build-release.sh；若 V1.3 已实施，则合并后删除它。不保留旧名
build-macos.sh 的转发脚本、软链接或第二套编译入口。同步迁移仓库内调用点。
保留原有 dev/release/dev-dmg/release-dmg 模式、无参数交互菜单、依赖检查、
Tauri 参数、Cargo 缓存和目标架构选择，不重复实现 npm/tauri/cargo 构建。
新增 build-app.sh release --stage-dir ABSOLUTE_PATH 接口；正式发布编排器
直接调用该接口。先得到独立、未做 bundle 签名的 App，再签名、验签、打包。
不得用旧语义的 release-dmg 生成正式签名发行包。release-macos.sh 仍负责
本地签名、验签、打包编排；本次只合并两个构建脚本，不把密钥管理、签名
及发布全部塞入 build-app.sh。对构建锁及产物交接做必要的最小修改。
只修改与本任务有关的文件，不擅自改变现有产品名称、原有四种构建模式的语义或默认行为；脚本路径重命名是本次明确要求的例外。
如果源码已存在其他发布/更新功能，记录现状和退出或迁移影响；本指南
不授权擅自删除其他平台的构建流程、已部署的服务或历史发布资产。
先使用独立测试身份完成实测。首次生成生产密钥、设置本机证书信任、
修改历史签名身份及公开发布须经所有者明确批准。
提供可执行脚本、维护文档、脱敏测试证据和未通过项目；不虚构测试通过。
```

## 1. 目标、范围与不可承诺的能力

| 项目 | 目标 |
| --- | --- |
| 签名身份 | 项目专属、长期复用的 X.509 自签名 Code Signing 证书及配套私钥 |
| 证书配置 | RSA-4096（新建必选）、SHA-256 with RSA、7300 天（约 20 年） |
| 私钥保护 | 加密 PKCS#8 PEM（AES-256-CBC）、密码保护的 PKCS#12（P12） |
| macOS 工具 | `codesign`、`security`、Keychain Access |
| DR | 固定 Bundle ID + 固定叶证书 SHA-1 指纹的显式 Designated Requirement |
| 身份审计 | 固定公开证书及 SHA-256 指纹、算法与位数核验 |
| 构建与签名 | 所有者可信 Mac；`build-app.sh` 为唯一构建入口，`release --stage-dir` 交接产物，本地后签名，不上传私钥 |
| 分发 | 签名 `.app`、DMG 或 ZIP；人工上传发行包（可选 GitHub Releases） |
| 更新方式 | 用户手动下载并替换旧版本；不实现应用内自动更新 |
| Apple 开发者会员 | 不需要付费会员，不进行 Apple 公证 |
| 支持范围 | 保持项目原有 macOS 最低版本及 arm64/x86_64 架构范围 |

### 1.1 这不是 Developer ID 的替代品

- 持久化签名证明代码满足固定的签名要求及完整性校验，并帮助识别不同版本的同一应用，但不证明 Apple 已验证开发者身份。
- 自签名不能替代 Developer ID，也不能凭此申请 Apple 公证。默认 Gatekeeper 可能拒绝首次启动；即使本地 `codesign --verify` 通过也不代表能通过 Gatekeeper。
- 不要求最终用户信任自签名证书、不修改系统信任库、不关闭 Gatekeeper、不批量移除 quarantine、不修改 TCC 数据库。
- TCC 隐私授权（辅助功能、屏幕录制等）的连续性只是目标，不是保证。DR、安装位置、macOS 版本和权限类型均可能影响实际行为。
- 7300 天是证书有效期，不保证未来 20 年 macOS 都支持此方案；提前规划迁移，不用过期证书发布新版本。
- RSA-4096 提高传统密码学安全余量，不是后量子签名。RSA 私钥丢失或泄露会破坏长期身份，因此备份及访问控制是必做项。

## 2. 架构与信任模型

```mermaid
flowchart TD
  A[所有者可信 Mac 一次性初始化] --> B[RSA-4096 加密私钥 + 自签名证书]
  B --> C[加密 P12 + 密码 / 离线备份]
  B --> D[公开 PEM + 固定身份元数据]
  C --> E[专用本地 Keychain]
  R[release-macos.sh 本地发行编排] --> F[build-app.sh release --stage-dir]
  F --> G[构建锁内复制到独立 staging 的未签名 bundle]
  E --> H[从内到外 codesign]
  G --> H
  D --> H
  H --> I[证书 pin / DR / 完整性校验]
  I --> J[DMG / ZIP / SHA256SUMS]
  J --> K[重新解包与验签]
  K --> L[所有者批准后人工分发]
  L --> M[用户手动安装或替换旧版本]
```

| 文件或数据 | 作用 | 能否公开 |
| --- | --- | --- |
| `release-key.pem` | 加密 RSA 私钥 | 禁止 |
| `release.p12` | 证书和私钥容器 | 禁止 |
| `rsa.password`、`p12.password` | 密钥及容器密码 | 禁止 |
| `macos-release-cert.pem` | 仅含 X.509 证书、公钥 | 可以 |
| `identity.json` | 证书指纹、Bundle ID、算法、位数、有效期 | 可以 |
| `SHA256SUMS.txt` | 最终发行包 SHA-256 校验 | 可以 |

签名身份只需一套长期 RSA 密钥和证书。P12 是同一身份的便携封装，不是另一套密钥。公开 PEM 并不能用于签名，也不会使系统信任 App；可作为独立身份校验基准。公开证书不是强制的，但本指南保留固定公开证书这一设计，便于长期校验。不能把秘密写进源码、聊天、日志、应用资源或发行包。维护者 Mac 和本地备份是主要信任边界。

## 3. 阶段 A：审计项目与固定签名参数（P0）

先检查真实工程：

```bash
git status --short
git remote -v
# 审计迁移前的原始主文件；如已存在新文件，先核对是否为已迁移版本。
if [[ -f scripts/build-macos.sh ]]; then
  bash -n scripts/build-macos.sh
elif [[ -f scripts/build-app.sh ]]; then
  bash -n scripts/build-app.sh
else
  printf '%s\n' 'Missing macOS build entrypoint' >&2
  exit 1
fi
test -f scripts/install-dev-deps.sh
test -f app/src-tauri/tauri.conf.json
# 查找实际调用点；有匹配时记录，不能用全仓库无差别替换。
git grep -n -E 'build-(macos|release|app)\.sh' -- . || true
find app/src-tauri -maxdepth 2 \( -name 'tauri*.json' -o -name 'Cargo.toml' -o -name 'Cargo.lock' -o -name '*entitlements*' -o -name 'Info.plist' \) -print
```

检查可信历史 App（替换绝对路径）：

```bash
APP='/path/to/Expanse.app'
/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$APP/Contents/Info.plist"
/usr/libexec/PlistBuddy -c 'Print :CFBundleVersion' "$APP/Contents/Info.plist"
/usr/libexec/PlistBuddy -c 'Print :CFBundleShortVersionString' "$APP/Contents/Info.plist"
codesign -d --verbose=4 "$APP"
codesign -d -r- "$APP"
codesign -d --entitlements :- "$APP"
```

查找现有签名 PEM、P12、Keychain 身份和备份（不输出秘密值），确认当前构建方式、sandbox、helper、login item、XPC、framework、dylib、entitlements、最低系统及架构。检查是否已有正式发行及其叶证书 SHA-256、公钥算法、位数和 DR。

**禁止在未审计前改变已发布的 Bundle ID、DR、应用名称及签名身份。** 若已有生产 RSA-3072 证书，不可能将原密钥直接扩展到 4096 位并保持原证书指纹。应由所有者选择批准保留历史身份（记录实际算法和位数），或独立审批迁移方案；迁移可能需要用户手动安装和重新授权。旧版本使用 Ad-hoc 签名或其他身份时，也不能承诺无缝迁移。禁止为了迁移放宽签名要求。

### 3.1 现有构建脚本审计（基于本次提供的源码）

| 项目 | 现有实现 / 必须保留的行为 |
| --- | --- |
| 构建入口 | 原为 `scripts/build-macos.sh`；以它为主文件迁移到 `scripts/build-app.sh`，继续 source 同目录 `install-dev-deps.sh` |
| 工具链检查 | `expanse_configure_toolchain check`；检查 `app/node_modules/.bin/tauri` |
| 框架 | `npm run tauri -- build --target "$EXPANSE_TARGET" --bundles app --ci "${build_options[@]}" -- --locked` |
| `dev` | debug profile，`--debug`；原有开发签名行为不改变 |
| `release` | release profile，`--no-sign --no-binary-patching`；保留 Mach-O 链接器签名，跳过 App bundle 签名 |
| `dev-dmg` | 开发 App 加原有 DMG，继续用于开发用途 |
| `release-dmg` | 未做正式 bundle 签名的 release App 加原有 DMG，不可作为本指南的正式签名发行入口 |
| 目标架构 | `EXPANSE_TARGET` 由工具链辅助脚本决定；不要用 `uname -m` 代替真实编译 target |
| 缓存 | `app/src-tauri/target/macos-local/build`，保留 `CARGO_INCREMENTAL`、按 profile/target 隔离及 `--locked` |
| 并发 | 原脚本使用 `.expanse-build.lock`、文件描述符 9、`/usr/bin/lockf 9`；须实测锁确实覆盖构建及交接全过程 |
| 产品名称 | `app/src-tauri/tauri.conf.json` 的 `productName`，当前配置值为 Expanse |
| 成功产物 | `$CARGO_TARGET_DIR/$EXPANSE_TARGET/$profile/bundle/macos/$product_name.app` |
| 原有签名检查 | `release` 模式发现 `Contents/_CodeSignature` 目录时立即失败 |
| 环境隔离 | 原脚本取消 Apple 签名、公证和 Tauri 更新签名相关环境变量，继续保留该隔离 |

**本次没有提供辅助脚本和完整工程。** `EXPANSE_TARGET` 的实际值、Tauri CLI 版本、锁实现、项目 entitlements、签名历史及产物结构必须由 Codex 在目标 Mac 上确认；不假设已经支持 universal 或所有系统。

### 3.2 脚本合并、重命名与调用点迁移（P0）

以下是本版明确要求的迁移，不是再新建一份独立构建脚本：

| 原有文件 / V1.3 规划 | V1.4 处理 |
| --- | --- |
| `scripts/build-macos.sh` | 作为唯一主文件保留现有编译主体，合并交接逻辑后重命名为 `scripts/build-app.sh` |
| `scripts/build-release.sh` | 其职责合入主文件；尚未创建则不创建，已存在则审查后删除 |
| `scripts/install-dev-deps.sh` | 保留并继续复用原有工具链接口 |
| `scripts/release-macos.sh` | 保留本地发行编排职责，直接调用 `build-app.sh release --stage-dir "$STAGE"` |
| `scripts/sign-macos.sh`、`scripts/verify-release-identity.sh`、`scripts/package-macos.sh` | 保持原职责，不重复编译，不接管统一构建入口 |

先审计两旧文件与目标路径是否存在、是否已被用户修改；若 `build-app.sh` 已存在且内容冲突，不覆盖，先比较并合并实际变更。只有确认主文件可迁移且目标不存在时，才执行 `git mv scripts/build-macos.sh scripts/build-app.sh`（未跟踪文件使用相应文件移动方式），然后在新文件中完成合并。若已经有 `build-release.sh`，先核对其真实实现和调用点，再删除。不得丢弃用户尚未提交的修改。

同步更新 README、AGENTS.md、维护文档、`package.json` scripts、其他 SH 脚本、任务配置及测试中的实际调用路径。Usage 文本、错误提示、交互帮助也必须显示新名字。历史记录、迁移说明和本指南的来源审计可保留旧名称作为历史引用；任何实际调用路径不得继续依赖旧文件。不保留旧文件的 symlink 或 wrapper。其他平台构建入口不在本次重命名范围内。

### 3.3 建议目录布局

按现有项目结构适配。已有公开证书目录可原位保留；以下 `signing/` 仅是新项目示例。

```text
project/
├── signing/
│   ├── macos-release-cert.pem       # 仅公开证书
│   └── identity.json              # 公开身份基准
├── scripts/
│   ├── init-release-identity.sh    # 一次性初始化 / 恢复
│   ├── install-dev-deps.sh         # 已存在：依赖/工具链，复用
│   ├── build-app.sh                # 原 build-macos.sh 重命名并合并正式构建交接
│   ├── sign-macos.sh               # 嵌套代码和主 App 签名
│   ├── verify-release-identity.sh  # 指纹 / DR / 完整性检查
│   ├── package-macos.sh            # DMG / ZIP / SHA-256
│   └── release-macos.sh            # 本地编排，不执行公开发布
├── docs/
│   ├── RELEASE.md
│   └── RELEASE-VALIDATION.md
└── dist/                           # 不提交到 Git；独立 staging 与最终发行包分离
```

`identity.json` 固定记录 `bundleIdentifier`、`certificateSHA256`、`certificateSHA1`、`certificateKeyAlgorithm`（新建为 `RSA`）、`certificateKeyBits`（新建为 `4096`）、`certificateNotAfter`。根据实际证书生成真实值，不留占位符。该文件和公开证书的变化必须由所有者审核，不允许签名脚本自动刷新 pin 以迁就错误的私钥。全部秘密存放在仓库外。

## 4. 阶段 B：建立持久化 macOS 签名身份（P0）

### 4.1 创建原则

- 初次初始化须在所有者可信 Mac 上进行，经批准后执行；不要在每次本地构建或发布中生成证书。
- 私有目录放在仓库外，例如 `~/.config/expanse/release-signing/`，权限 `0700`，文件 `0600`；禁止自动同步至公开或共享云目录。
- 如果已有公开证书或历史身份，必须先恢复并核对旧密钥；任何缺件、指纹不一致均停止，不得静默重建。
- 开发环境建议使用经过验证的 OpenSSL 3.x（如 Homebrew `openssl@3`），不要假定 macOS 自带 LibreSSL 的选项与格式完全一致。检测 `openssl version` 和 `openssl req -help`。

### 4.2 首次生成（仅首次初始化，在本地运行）

以下演示生成加密 PKCS#8 RSA-4096 私钥、证书和密码保护的 P12。实际初始化脚本须加入历史身份检查、原子写入、临时文件清理、完整性校验和显式 `--initialize` 模式。`OPENSSL` 可替换为 `$(brew --prefix openssl@3)/bin/openssl`。

```bash
#!/usr/bin/env bash
set -euo pipefail
umask 077
OPENSSL=${OPENSSL:-openssl}
DIR="$HOME/.config/expanse/release-signing"
PUB='signing/macos-release-cert.pem'
# 仅在所有者确认无既有发布身份、已批准初始化后执行。
# 出现历史证书/私有目录时立即停止并走恢复流程。
if [[ -e "$DIR" || -e "$PUB" ]]; then
  echo '已有或不完整的签名身份；禁止重新生成。' >&2
  exit 1
fi
mkdir -p "$(dirname "$DIR")"
# mkdir 不使用 -p，避免并发初始化覆盖同一路径。
mkdir -m 700 "$DIR"

"$OPENSSL" rand -hex 32 > "$DIR/rsa.password"
"$OPENSSL" rand -hex 32 > "$DIR/p12.password"

"$OPENSSL" genpkey -algorithm RSA \
  -pkeyopt rsa_keygen_bits:4096 -aes-256-cbc \
  -pass "file:$DIR/rsa.password" \
  -out "$DIR/release-key.pem"

"$OPENSSL" req -new -x509 -sha256 -days 7300 \
  -key "$DIR/release-key.pem" -passin "file:$DIR/rsa.password" \
  -subj '/CN=Expanse Release Signing/O=Expanse' \
  -addext 'basicConstraints=critical,CA:FALSE' \
  -addext 'keyUsage=critical,digitalSignature' \
  -addext 'extendedKeyUsage=codeSigning' \
  -out "$DIR/release-cert.pem"

"$OPENSSL" pkcs12 -export \
  -inkey "$DIR/release-key.pem" -passin "file:$DIR/rsa.password" \
  -in "$DIR/release-cert.pem" -name 'Expanse Release Signing' \
  -passout "file:$DIR/p12.password" -out "$DIR/release.p12"

mkdir -p "$(dirname "$PUB")"
install -m 644 "$DIR/release-cert.pem" "$PUB"
"$OPENSSL" x509 -in "$PUB" -noout -subject -dates -fingerprint -sha256
```

兼容性注意：OpenSSL 3 生成的 P12 若无法被目标 macOS `security import` 解析，先实测并选择兼容的 P12 导出参数或使用 Keychain Access 重新导出。不要因此重新生成证书或 RSA 私钥。不要把不安全的降级算法当默认配置。密码文件与密钥同机存放不等于对整机失陷的保护；正式备份须使用加密介质或密码管理器，分离备份访问权限。

### 4.3 确认密钥与证书匹配

```bash
OPENSSL=${OPENSSL:-openssl}
DIR="$HOME/.config/expanse/release-signing"
PUB='signing/macos-release-cert.pem'
# 两条输出应完全一致（比较公钥，不输出私钥）。
"$OPENSSL" pkey -in "$DIR/release-key.pem" \
  -passin "file:$DIR/rsa.password" -pubout -outform DER | "$OPENSSL" dgst -sha256
"$OPENSSL" x509 -in "$PUB" -pubkey -noout | \
  "$OPENSSL" pkey -pubin -outform DER | "$OPENSSL" dgst -sha256
# 检查证书公钥算法和位数（仅使用公开证书，不输出私钥）。
# 在 set -euo pipefail 的 Bash 脚本中运行；新建身份必须恰好为 RSA-4096。
# 以下固定 4096 检查用于新建身份；已获批准保留历史身份时，
# 正式脚本改为校验记录的原算法/位数和固定指纹，而非执行此固定 4096 分支。
export LC_ALL=C
KEY_INFO=$("$OPENSSL" x509 -in "$PUB" -pubkey -noout | \
  "$OPENSSL" rsa -pubin -noout -text)
if ! printf '%s\n' "$KEY_INFO" | grep -Eq 'Public-Key: \(4096 bit\)'; then
  echo '证书公钥不是 RSA-4096；停止发布并检查身份策略。' >&2
  exit 1
fi
# 检查证书有效期和扩展
"$OPENSSL" x509 -in "$PUB" -noout -text
"$OPENSSL" x509 -in "$PUB" -noout -checkend 0
```

在正式脚本中必须自动比较结果并失败退出。建议在发布前 180 天告警（`openssl x509 -checkend 15552000`），实际过期或身份不一致时停止发布。P12 也需提取公开证书检查 SHA-256 指纹一致，然后实际导入和签名，以证明其中含有配套私钥。对新建身份必须核对 RSA-4096；对所有者批准保留的旧身份，使用明确记录的历史算法/位数及固定指纹进行验证，禁止自动降级或将旧身份误报为 RSA-4096。

### 4.4 为什么使用两个证书指纹？

- SHA-256：用于证书审计、本地发布 pin 校验、公开身份记录。
- SHA-1：macOS `codesign` 身份选择及 `certificate leaf = H"..."` 证书哈希要求中使用的传统指纹格式。必须在当前 `codesign`/DR 实测；不是用 SHA-1 生成证书签名。

```bash
CERT='signing/macos-release-cert.pem'
openssl x509 -in "$CERT" -outform DER | shasum -a 256
openssl x509 -in "$CERT" -outform DER | shasum -a 1
```

严禁使用仅依赖证书 CN 或 `identifier` 的宽松 DR。CN 可以重复，而证书指纹 pin 可限定具体证书。即使重新使用原 RSA 私钥生成新证书，证书 DER 及其哈希也可能改变，原 DR 不再匹配。

### 4.5 初始化脚本幂等性契约

| 状态 | 操作 |
| --- | --- |
| 从未发布、无密钥且显式批准 | 初始化一次 RSA-4096 身份 |
| 本地备份完整、公开证书一致 | 复用；必要时重新导出 P12，不改变证书 |
| 已有生产 RSA-3072 或其他历史身份 | 停止自动迁移；由所有者批准保留例外或独立迁移，不得直接覆盖 |
| 已有公开证书但本地密钥缺失 | 失败；要求从备份恢复 |
| 证书和私钥不匹配 | 失败；不得覆盖 |
| P12 损坏 | 从原证书和私钥重建 P12，并核对指纹 |
| 证书临近过期 | 报警并规划迁移，不自动替换 |

## 5. 阶段 C：将签名身份导入本地 Keychain（P0）

### 5.1 推荐：专用本地签名 Keychain

使用可信、已启用 FileVault 的开发 Mac；建议专用发布账户，或通过 Keychain Access 创建仅用于 Expanse 发布的独立 Keychain。不要使用系统级 Keychain，不改变全局默认 Keychain。

1. 通过 Keychain Access 创建并设置专用 Keychain 密码，保存实际 keychain 文件的绝对路径。
2. 将经过核对的 `release.p12` 导入该 Keychain，通过系统界面输入 P12 密码。确认“我的证书”中证书下有匹配的私钥；仅导入 PEM 无法签名。
3. 检查证书 SHA-256 与 `identity.json` 和公开 PEM 一致、RSA 位数及有效期符合批准策略。
4. 仅在签名时解锁专用 Keychain，并在系统弹窗中确认 `codesign` 的必要访问。不要授权所有应用读取私钥。
5. 发布结束锁定专用 Keychain。重新发布时解锁同一 Keychain，或从原 P12 恢复同一身份，不再生成密钥。

下面通过命令检查（路径必须由 Codex 从实际设置获取）：

```bash
KC='/absolute/path/to/expanse-release.keychain-db'
CERT='signing/macos-release-cert.pem'
# 交互式输入钥匙串密码；不把密码写进脚本或 shell 历史。
security unlock-keychain "$KC"
security find-identity -p codesigning "$KC"
security find-identity -v -p codesigning "$KC"
openssl x509 -in "$CERT" -outform DER | shasum -a 1
```

`codesign --keychain "$KC"` 只在指定文件 Keychain 查找身份。若需要调整搜索列表以满足目标系统的信任链解析，先记录当前用户原列表，最小化变更，完成后恢复；禁止用 `security list-keychains -d user -s "$KC"` 直接覆盖日常 Mac 的其他 Keychain。不要把 `security import -A` 当作便利设置。

### 5.2 自签名证书的本地信任问题

如果出现 `unable to build chain to self-signed root`、`0 valid identities found` 或签名失败，先检查导入的私钥、证书有效期、EKU、Keychain 锁定状态和完整证书指纹。

确有必要时，只在所有者批准的专用签名账户或隔离 Mac 中，为已经核对指纹的证书配置最小范围的本地 Code Signing 信任。可使用 Keychain Access 的证书信任设置，只调整 Code Signing 用途；不设置全用途 Always Trust，不修改系统或管理员信任域。若考虑命令行 `security add-trusted-cert`，先在实际系统核对 `man security` 的 `-p codeSign`、信任域与自签名信任参数，记录原设置，保证可以恢复。任何非预期错误必须停止，不允许回退到 Ad-hoc 签名来冒充发布签名。

Apple TN3161 说明 `codesign` 在选择签名身份时需要检查有效期和信任链；自签名证书能用于 macOS 代码签名，但并不满足 Gatekeeper 默认分发信任要求。开发者机器上的本地信任设置不能作为最终用户的安装步骤。

### 5.3 P12 导入前的公开证书核验

用实际选定的 OpenSSL 3.x 执行以下检查（密码通过本地受保护文件读取，不输出私钥）：

```bash
set -euo pipefail
OPENSSL=${OPENSSL:-openssl}
DIR="$HOME/.config/expanse/release-signing"
CERT='signing/macos-release-cert.pem'
EXPECTED=$("$OPENSSL" x509 -in "$CERT" -outform DER | shasum -a 256 | awk '{print $1}')
ACTUAL=$("$OPENSSL" pkcs12 -in "$DIR/release.p12" \
  -passin "file:$DIR/p12.password" -clcerts -nokeys | \
  "$OPENSSL" x509 -outform DER | shasum -a 256 | awk '{print $1}')
[[ "$EXPECTED" == "$ACTUAL" ]] || { echo 'P12 identity mismatch' >&2; exit 1; }
```

实际脚本还要验证 `EXPECTED` 等于受审查的 `identity.json` 中的 SHA-256；证书和 P12 匹配仅说明身份一致，仍须实际导入和签名以验证配套私钥可用。应拒绝意外的多个签名身份、缺失或不一致的公开元数据。

## 6. 阶段 D：本地构建与代码签名（P0）

### 6.1 构建阶段：合并为唯一的 `build-app.sh`（P0）

#### 6.1.1 职责边界与对外接口

在用户提供的 94 行原脚本上做增量修改，而不是从空文件另写构建器。V1.3 中薄包装层的职责（参数校验、受限 staging、调用原编译流程、校验本次 App、返回实际绝对路径）都纳入同一个 `build-app.sh` 进程。编译代码只保留一份，不允许在 `release` 与正式交接模式分别调用不同的 Tauri 构建实现，不允许脚本递归调用自身来实现正式模式。

| 调用方式（项目根目录下） | 行为 |
| --- | --- |
| `bash scripts/build-app.sh` | 原有交互菜单：四种模式及退出选项；实际项目名称保持原配置 |
| `bash scripts/build-app.sh dev` | 原有 debug App；不读取生产签名身份 |
| `bash scripts/build-app.sh release` | 原有 release App；跳过 bundle 签名，保留 Mach-O 链接器签名 |
| `bash scripts/build-app.sh dev-dmg` | 原有 debug App + 开发 DMG |
| `bash scripts/build-app.sh release-dmg` | 原有 release App + 未做正式 bundle 签名的 DMG；提示仅用于未签名构建，不可当正式签名发行包 |
| `bash scripts/build-app.sh release --stage-dir ABSOLUTE_PATH` | 新增正式构建交接接口；执行同一 release 编译，锁内复制并验证本次产物，stdout 只返回独立 App 绝对路径 |

最后一行是 `release-macos.sh` 的唯一正式构建入口。它不新增菜单项，不自动初始化证书、不解锁生产 Keychain、不对共享 Cargo 输出签名，也不直接发布。除 `release --stage-dir` 外，不接受该参数与其他模式组合。参数错误、空 staging 路径及构建失败均返回非零状态；不得隐式改走普通模式。

```bash
# 普通本地构建（原模式保持）：
bash scripts/build-app.sh release
# 正式构建交接（STAGE 由 release-macos.sh 创建并独占）：
APP=$(bash scripts/build-app.sh release --stage-dir "$STAGE")
```

**必须区分普通 release-dmg 与正式签名发行：** 现有 DMG 分支会将当时的 App 复制入磁盘镜像。正式发布必须按 `release --stage-dir → codesign → 验签 → DMG` 执行，不能先生成未签名 DMG 再签其外部 App。本次选择保留四种旧模式的原语义，只增加明确的正式交接接口；实际日常签名发布仍从 8.1 的编排器进入。

#### 6.1.2 基于原文件的增量修改点

保留原始脚本的 `#!/bin/bash`、`set -euo pipefail`、同目录 `install-dev-deps.sh`、`expanse_configure_toolchain check`、`EXPANSE_REPO_ROOT`、`EXPANSE_TARGET`、`CARGO_TARGET_DIR`、`CARGO_INCREMENTAL`、构建锁、`productName` 读取、Apple/Tauri 签名变量隔离、原有 profile 和 DMG 分支。兼容目标系统 Bash，不依赖 Bash 4+ 特性。核心 Tauri 命令仍只有一处：

```bash
npm run tauri -- build --target "$EXPANSE_TARGET" --bundles app --ci "${build_options[@]}" -- --locked
```

release 继续用 `build_options=(--no-sign --no-binary-patching)`，dev 继续用 `build_options=(--debug)`；保留 Rust 锁文件策略和原有缓存。未做 bundle 签名不等于主 Mach-O 完全没有签名；保留原脚本所述链接器签名，最终身份由 6.2–6.4 核验。

推荐将原文件开头调整为以下形态：在 `source install-dev-deps.sh` 之前识别正式交接参数并预留机器可读输出；原先的 `case $#`、交互菜单及 mode/profile 处理紧跟其后，仍由原文件负责。以下为待合并片段，不是另一个脚本：

```bash
#!/bin/bash
set -euo pipefail

usage='Usage: ./scripts/build-app.sh [dev|release|dev-dmg|release-dmg] or ./scripts/build-app.sh release --stage-dir ABSOLUTE_PATH'
fail() { printf '%s\n' "$*" >&2; exit 1; }
stage_requested=0
stage=''
if [[ $# -eq 3 && $1 == release && $2 == --stage-dir ]]; then
  stage_requested=1
  stage=$3
  [[ $stage == /* && $stage != / && -d $stage && ! -L $stage ]] || fail 'Invalid release staging directory'
  stage=$(cd -- "$stage" && pwd -P)
  [[ $stage != / ]] || fail 'Invalid release staging directory'
  [[ $stage != *$'\n'* && $stage != *$'\r'* ]] || fail 'Invalid staging path'
  # macOS BSD stat: require an owner-only directory created by the caller.
  [[ $(/usr/bin/stat -f '%u' "$stage") == "$(id -u)" ]] || fail 'Invalid staging owner'
  [[ $(/usr/bin/stat -f '%Lp' "$stage") == 700 ]] || fail 'Invalid staging permissions'
  entries=$(/usr/bin/find "$stage" -mindepth 1 -maxdepth 1 -print -quit)
  [[ -z $entries ]] || fail 'Release staging directory must be empty'
  # Reserve stdout for the final path; all toolchain and build logs go to stderr.
  # Audit the sourced helper so it does not reuse/close fd 3 or print to it.
  exec 3>&1
  exec 1>&2
  set -- release
elif [[ $# -gt 1 ]]; then
  fail "$usage"
fi

source "$(dirname "${BASH_SOURCE[0]}")/install-dev-deps.sh"
# Continue with the original case $# / menu / mode and profile selection.
```

实际实现须确保 helper 不覆盖 `stage_requested`、`stage`、`usage` 或机器输出描述符；如发生冲突，调整为项目专属变量或函数作用域。保留普通模式原 stdout/stderr 行为；正式交接模式中，不得让 helper、Tauri 或其他子进程向结果通道写日志，必要时对子进程关闭保留的结果 FD（在主进程继续保留）。本地 Bash 必须执行 `bash -n` 并实测；如果使用其他可靠的结构化输出实现，也必须保持本节命令和 stdout 契约不变。

#### 6.1.3 构建锁、本次产物与独立 staging 交接

原 App 产物规则不变：

```text
<repo>/app/src-tauri/target/macos-local/build/<EXPANSE_TARGET>/release/bundle/macos/<productName>.app
```

`EXPANSE_TARGET`、`productName` 和 `profile` 由原脚本实际解析。可以将 `bundle_dir`、`bundle` 的计算提前到编译前（保持表达式唯一），便于在锁内核对旧产物；不得靠扫描目录、读取日志、`find ... | head -1` 或硬编码 App 包名来定位产物。正式交接目录由 `release-macos.sh` 通过 `mktemp -d` 创建，权限 `0700`，每次调用独占；必须在 Cargo 输出树之外，且不能是它的祖先，不能与已发布资产或签名密钥目录重合。整个流程使用绝对路径，支持包含空格的项目和产品名。

**在真正获得与所有构建模式共用的排他锁后，才能做以下操作：**

1. 解析并核对真实构建目录、目标、profile 和 App 名称；拒绝异常路径、符号链接产物根和不安全的目录重叠。正式交接模式必须确认本次输出位置可控；在共享锁内清除或隔离精确的上一次生成的 App bundle（若存在），绝不能删除整个 Cargo target/cache，也不得删除仓库外文件、安装目录或用户数据。若有旧产物且无法安全确认其归属，停止构建。禁止从失败构建回退到旧 App。普通四种模式不新增清除行为。
2. 运行原有 Tauri 构建命令；非零退出立即停止，保留失败状态。成功后检查预期 `$bundle` 确实由本次构建产生、目录存在、plist/主程序完整，并保留原有 release 的 `_CodeSignature` 检查。签名前还必须运行实际工程测试（审计 `app/package.json` 和 Rust workspace 后确定），不把编译成功等同于测试通过。
3. 正式交接模式在锁仍有效时，复制真实 `$bundle` 到本次 staging，完成必要的预检（见 6.1.4），再返回路径。之后退出此模式，不执行旧的 DMG 分支；普通模式继续走原有日志和 DMG 分支。

原文件有 `.expanse-build.lock`、FD 9 及 `/usr/bin/lockf 9`。本次未验证目标 Mac 的该命令语义。**Codex 必须先确认实际锁覆盖 Tauri 编译、旧产物处理及快照复制全过程。** 如原写法不满足要求，最小化修复为目标 macOS 确实支持的锁持有方式（所有模式共用同一锁文件；不能在取得锁后立即释放再编译）。若改用持锁子进程，确保退出码、结果输出及 FD 管理正确；不得因重命名而产生两把互不约束的锁。并发互斥不通过则停止正式发行。

将下列交接片段置于原文件构建成功和原有 App 检查之后、普通 DMG 分支之前。实际实现须补齐上述锁内安全预检、真实 plist/可执行文件及架构检查；代码片段演示的是替代原薄包装的路径交接方式。

```bash
# build-app.sh 内部；此时仍持有有效构建锁，且原始 Tauri 构建已成功。
if [[ $stage_requested -eq 1 ]]; then
  [[ $mode == release && $app_mode == release ]] || fail 'Invalid release handoff mode'
  [[ -n $product_name && $product_name != */* && $product_name != . && $product_name != .. && $product_name != *$'\n'* && $product_name != *$'\r'* ]] || fail 'Invalid productName'
  [[ -d $bundle && ! -L $bundle && -f "$bundle/Contents/Info.plist" ]] || fail 'Invalid current App bundle'
  [[ ! -e "$bundle/Contents/_CodeSignature" && ! -L "$bundle/Contents/_CodeSignature" ]] || fail 'Unexpected bundle signature'
  # Recheck the staging path and ownership before copying; no stale results.
  [[ -d $stage && ! -L $stage && $(cd -- "$stage" && pwd -P) == "$stage" ]] || fail 'Staging changed'
  [[ $(/usr/bin/stat -f '%u' "$stage") == "$(id -u)" && $(/usr/bin/stat -f '%Lp' "$stage") == 700 ]] || fail 'Staging owner or permissions changed'
  entries=$(/usr/bin/find "$stage" -mindepth 1 -maxdepth 1 -print -quit)
  [[ -z $entries ]] || fail 'Staging is no longer empty'
  # build_root is the physical path to the real Cargo target directory.
  build_root=$(cd -- "$CARGO_TARGET_DIR" && pwd -P)
  case "$stage" in "$build_root"|"$build_root/"*) fail 'Staging overlaps Cargo output' ;; esac
  case "$build_root" in "$stage/"*) fail 'Staging contains Cargo output' ;; esac
  staged_app="$stage/$product_name.app"
  /usr/bin/ditto "$bundle" "$staged_app" 3>&-
  [[ -d $staged_app && ! -L $staged_app && -f "$staged_app/Contents/Info.plist" ]] || fail 'Staged App is incomplete'
  [[ ! -e "$staged_app/Contents/_CodeSignature" && ! -L "$staged_app/Contents/_CodeSignature" ]] || fail 'Unexpected staged signature'
  # Before emitting the path, validate actual Bundle ID/version/executable/architecture
  # using the audited project configuration (see 6.1.4).
  printf '%s\n' "$staged_app" >&3
  exec 3>&-
  exit 0
fi
# The original normal-mode output and *-dmg branch follow unchanged.
```

不再使用上一版的 `EXPANSE_RELEASE_STAGE_DIR` 与 `app-path.txt` 双重跨脚本交接机制。如果 V1.3 已部分实施，移除这些旧接口的实际调用及重复代码，迁移为新参数和同进程 `staged_app` 变量；原始构建输出路径保留。正式交接只在完整检查后写出一行绝对路径；任何失败不允许输出成功路径，`release-macos.sh` 必须检查子命令退出状态，清理其自身创建的 staging，拒绝错误/多行输出或 staging 外部路径，绝不继续签名。

本节代码为合并设计参考，不应当作为另一份可独立运行的脚本。Codex 必须把预检、编译与复制放在正确的锁范围，并将新增逻辑合入真实 `build-app.sh`；不得仅创建一个同名 wrapper 调用旧文件。

#### 6.1.4 签名前固定产物参数

- `CFBundleIdentifier` 与批准的 `identity.json` 一致；`CFBundleShortVersionString` 与本次人工发布版本一致，保持历史 `CFBundleVersion` 的排序规则。
- `productName`、实际 App 文件名、`CFBundleExecutable` 和真实 Mach-O 架构从本次构建及 plist 确认；真实架构以产物为准，不以宿主 `uname -m` 推断。保持已有架构支持，不新引入 universal 合并流程。
- 所有资源写入、plist 修改、`install_name_tool`、必要的架构处理必须在正式签名前完成；不要在共享 Cargo 产物上签名，签名后不得修改 bundle 内容。
- 主程序与实际 sidecar/helper/framework 等的签名选项和 entitlements 必须按 Tauri 配置和真实产物审计。不要为了简化签名关闭已有 sandbox、Hardened Runtime 或增加无关权限。
- `build-app.sh` 的 `release` 未签名检查与最终 `codesign` 签名是两阶段不同的契约；统一构建脚本不负责生成 RSA 证书或导入私钥。

### 6.2 固定 DR 与主 App 签名

以下是主 App 的签名核心形式，必须在所有嵌套组件已签名、已确认身份、已解锁专用 Keychain 后执行。命令示例由实际工程补齐 entitlements 等参数。

```bash
set -euo pipefail
# APP 必须是 6.1 返回的本次独立 staging App 绝对路径。
: "${APP:?missing staged App path}"
KC='/absolute/path/to/expanse-release.keychain-db'
CERT='signing/macos-release-cert.pem'
OPENSSL=${OPENSSL:-openssl}
BUNDLE_ID=$(/usr/libexec/PlistBuddy -c 'Print :CFBundleIdentifier' "$APP/Contents/Info.plist")
CERT_SHA1=$("$OPENSSL" x509 -in "$CERT" -outform DER | shasum -a 1 | awk '{print $1}')
REQUIREMENT="identifier \"$BUNDLE_ID\" and certificate leaf = H\"$CERT_SHA1\""
# 此前必须比对批准的 Bundle ID、SHA-256、SHA-1、公钥算法/位数和有效期。
# KC 必须是已导入配套私钥、经核验且已解锁的专用 Keychain。
codesign --force --sign "$CERT_SHA1" --keychain "$KC" \
  --timestamp=none --requirements "designated => $REQUIREMENT" \
  "$APP"
```

真实项目若有 entitlements，签名时为对应 target 显式传入审查后的 `--entitlements` 参数，并保留必要的 runtime 标志；不能将主 App entitlements 复制给所有组件。`--timestamp=none` 不请求 Apple Developer ID 安全时间戳。证书使用 SHA-256 签名与 DR 使用传统 SHA-1 证书指纹是不同概念。

### 6.3 嵌套代码从内到外签名

**禁止使用 `codesign --deep --force --sign ...` 作为正式发行签名方式。** `--deep` 只用于递归验证。

审计实际 `.app` 内的 Mach-O、dylib、framework、helper、XPC、登录项、独立 app bundle 等。先签最内层独立代码，再签外层 framework 或 helper bundle，最后签主 App。不要对所有普通资源或 framework 符号链接逐一盲签。保留实际 target 所需的 entitlements、identifier 和 runtime。Codex 应生成明确的签名目标清单，并在验证报告记录每个 target；如确实没有嵌套代码，应说明证据。

```bash
# 示例：仅在实际存在这些 target 时替换为真实路径和参数。
SIGN=(/usr/bin/codesign --force --sign "$CERT_SHA1" --keychain "$KC" --timestamp=none)
# "${SIGN[@]}" "$APP/Contents/Frameworks/ActualLibrary.dylib"
# "${SIGN[@]}" --entitlements ActualHelper.entitlements "$APP/Contents/Library/LoginItems/ActualHelper.app"
# "${SIGN[@]}" "$APP/Contents/Frameworks/ActualFramework.framework"
# 最后执行 6.2 的主 App 签名。
```

仅采用真实工程中确实需要的参数；不要添加示例里的虚构 target。签名报错、entitlements 不一致、嵌套代码校验失败或 library validation 问题均为发布阻塞，必须修复或如实记录。

### 6.4 签名验收

```bash
codesign --verify --deep --strict --verbose=4 "$APP"
codesign -d --verbose=4 "$APP"
codesign -d -r- "$APP"
codesign --verify --strict -R="$REQUIREMENT" "$APP"
codesign -d --entitlements :- "$APP"
```

提取实际叶证书并比对 DER SHA-256（使用绝对 App 路径，避免在项目目录留下临时文件）：

```bash
(
  set -euo pipefail
  umask 077
  WORK=$(mktemp -d)
  trap 'rm -rf "$WORK"' EXIT
  cd "$WORK"
  codesign --display --extract-certificates "$APP"
  test -s codesign0
  ACTUAL=$(shasum -a 256 codesign0 | awk '{print $1}')
  [[ "$ACTUAL" == "$EXPECTED_CERT_SHA256" ]] || { echo 'Leaf certificate mismatch' >&2; exit 1; }
)
```

`EXPECTED_CERT_SHA256` 来自批准的 `identity.json`，不能从实际签名产物倒推。这里提取 `codesign0` 的方式参考 Apple TN3161；具体参数以目标系统手册为准。正式脚本须拒绝 Ad-hoc、空证书、错误位数（新身份非 RSA-4096）、证书 pin 不一致、DR 不一致及任何签名完整性失败。对嵌套组件按签名清单校验真实预期身份和 entitlements。

另行执行 Gatekeeper 检查，记录真实退出码和提示：

```bash
spctl --assess --type execute --verbose=4 "$APP"
```

未公证的自签名 App 被默认 Gatekeeper 拒绝是预期风险，不等于代码签名完整性失败。应在未安装自签名信任的干净测试环境记录真实结果。不要用 `|| true` 掩盖 `codesign`、DR 或证书核验错误；对 `spctl` 的结果做独立记录，不将它伪报为通过。

### 6.5 本地签名后的清理

完成签名与验证后锁定专用 Keychain：

```bash
security lock-keychain "$KC"
```

实际发布脚本须在异常退出时同样清理自身创建的临时文件、签名会话和临时设置，避免删除长期签名 Keychain、备份及其他应用的证书。不打印秘密值，不使用 `set -x`，不把 P12、私钥、密码放入 `dist/`。如果签名操作需要交互，直接提示所有者在可信 Mac 上完成，禁止通过上传密钥消除交互。

## 7. 阶段 E：本地打包与分发产物检查（P0）

### 7.1 签名完成后打包

保持项目既有发布格式。默认 DMG 用于拖拽安装；ZIP 可作为手动分发的可选格式。如果只需要 DMG，不强制同时发布 ZIP。打包后的 `.app` 必须和已验签产物一致。`package-macos.sh` 优先复用迁移到 `build-app.sh` 的原有 DMG 打包逻辑（`ditto`、Applications 链接、HFS+、UDZO、`hdiutil verify`），输入必须是已经完成正式签名及验签的 staging App，而不是重新调用构建入口。若提取共用打包函数，保持旧四种模式和文件输出行为兼容；不直接调用原 `release-dmg` 生成正式包。

```bash
# APP、OUT_DIR 来自上层；OUT_DIR 为本次发行独立输出目录。
: "${APP:?missing signed App path}"
: "${OUT_DIR:?missing release output directory}"
PRODUCT_NAME=$(basename "$APP" .app)
VERSION=$(/usr/bin/plutil -extract CFBundleShortVersionString raw "$APP/Contents/Info.plist")
# ARCH_LABEL 由实际 Mach-O 架构检查得出，例如 arm64 或 x86_64；
# 如确有 universal 产物，再根据验证后的切片设置 universal。
: "${ARCH_LABEL:?missing verified architecture label}"
ASSET_BASE="${PRODUCT_NAME}_${VERSION}_${ARCH_LABEL}_release"
# ZIP 为可选项；实际发布脚本须拒绝覆盖历史产物。
[[ ! -e "$OUT_DIR/$ASSET_BASE.zip" ]] || { echo 'Release ZIP already exists' >&2; exit 1; }
/usr/bin/ditto -c -k --sequesterRsrc --keepParent \
  "$APP" "$OUT_DIR/$ASSET_BASE.zip"
```

DMG 示例（复用现有脚本的 staging/payload 与磁盘镜像参数；只接收已验签 App）：

```bash
(
  set -euo pipefail
  DMG_STAGE=$(mktemp -d "$OUT_DIR/.release-dmg.XXXXXXXX")
  trap 'rm -rf "$DMG_STAGE"' EXIT
  mkdir "$DMG_STAGE/payload"
  /usr/bin/ditto "$APP" "$DMG_STAGE/payload/$PRODUCT_NAME.app"
  ln -s /Applications "$DMG_STAGE/payload/Applications"
  /usr/bin/hdiutil create -srcfolder "$DMG_STAGE/payload" -fs HFS+ -format UDZO \
    -volname "$PRODUCT_NAME release" "$DMG_STAGE/image.dmg"
  /usr/bin/hdiutil verify "$DMG_STAGE/image.dmg"
  [[ ! -e "$OUT_DIR/$ASSET_BASE.dmg" ]] || { echo 'Release DMG already exists' >&2; exit 1; }
  mv "$DMG_STAGE/image.dmg" "$OUT_DIR/$ASSET_BASE.dmg"
)
```

实际打包脚本须对 staging App 再次验签并拒绝未签名/Ad-hoc 输入；文件名复用原项目的产品名、版本与 `release` 后缀，架构标签使用真实产物而不是宿主架构。输出目录由上层独占，拒绝覆盖历史包，完成所有检查前不得标记为可发布；不要把 staging 放进 App bundle 或最终分发文件。DMG 内的 App 已签名，不表示 DMG 外层已签名或公证；本指南默认只签 App。DMG 结构验证与 App 代码签名验证是不同检查。

### 7.2 重新解包、挂载并校验

- ZIP 解压到独立临时目录，保持 bundle 元数据，运行 6.4 的全部验证。
- DMG 以只读方式挂载，在实际挂载点验证 App 证书、DR、架构、版本和完整性；检查后可靠卸载。不要依赖固定卷名猜测路径。
- 两种格式均提供时，应包含同一版本、同一签名身份、同一构建产物。
- 用负面测试证明修改 App 受保护资源后完整性检查失败；使用其他测试身份重新签名后，固定证书校验失败。
- 扫描最终发行包、Git diff 和日志，确保没有私钥、P12、密码、Keychain、备份或不应分发的文件。

### 7.3 SHA-256 校验清单

仅对实际发行文件计算（下面示例为两种格式均提供）：

```bash
(cd "$OUT_DIR" && shasum -a 256 "$ASSET_BASE.dmg" "$ASSET_BASE.zip" > SHA256SUMS.txt)
(cd "$OUT_DIR" && shasum -a 256 -c SHA256SUMS.txt)
```

若只有 DMG，则只列 DMG；不要使用通配符无意包含秘密或旧版本。校验文件可以公开，但与安装包同源时不能独立证明发布者身份；用户须从可信渠道获取原始证书/指纹。内层 App 的证书、DR 和签名验证仍是身份及代码完整性检查的核心。

## 8. 阶段 F：本地日常发布和手动安装（P0/P1）

### 8.1 本地发布脚本契约

`release-macos.sh` 只编排本机操作，不需要网络、仓库写权限、远程凭据或自动发布服务。项目依赖首次获取或常规构建是否需要联网以实际工程为准；签名和验签本身不需要云端服务。

建议参数为实际工程适配后的 `--version`、`--keychain`、`--output`。默认不生成身份、不修改证书基准、不覆盖历史发行文件、不执行上传。执行顺序：

1. 验证当前工作区和待发布版本，确认已有签名身份及公开基准。
2. 创建独立空 staging（权限 `0700`）；直接调用 `build-app.sh release --stage-dir "$STAGE"`。捕获实际 App 绝对路径，校验退出状态、路径归属、本次构建及测试结果；失败立即退出。不得经过任何旧构建入口。
3. 所有者解锁专用 Keychain；只对 staging App 逐层签名，不签共享 Cargo 输出。
4. 严格验签、身份及 DR 核对、版本及架构验证。
5. `package-macos.sh` 从该已验签 App 打包（不再编译、不调用 `release-dmg`）；重新解包或挂载检查、生成最终 SHA-256 清单。
6. 清理临时内容、锁定 Keychain；输出脱敏验证报告及明确的产物路径。

本地命令示例（需 Codex 实现实际脚本，而非直接复制占位路径）：

```bash
# 首次且已批准时才执行：
# bash scripts/init-release-identity.sh --initialize
# 日常发布：
bash scripts/release-macos.sh --version 1.2.3
```

上层的构建调用形式如下（仅展示阶段交接，实际脚本还需执行版本/身份预检、测试、签名和打包，负责整个生命周期的 staging 清理）：

```bash
# STAGE 为 release-macos.sh 通过 mktemp -d 创建的本次独立空目录，权限 0700；
# 编排器须在创建后立即注册清理 trap，负责失败和成功后的临时文件清理。
# ROOT 指实际项目根目录；使用绝对脚本路径，避免受 cwd 变化影响。
if APP=$(/bin/bash "$ROOT/scripts/build-app.sh" release --stage-dir "$STAGE"); then
  [[ -n $APP && $APP != *$'\n'* && $APP != *$'\r'* ]] || { echo 'Invalid build result' >&2; exit 1; }
  [[ $APP == "$STAGE/"*.app && ${APP%/*} == "$STAGE" ]] || { echo 'Unexpected staged App path' >&2; exit 1; }
  [[ -d $APP && ! -L $APP && -f "$APP/Contents/Info.plist" ]] || { echo 'Invalid staged App' >&2; exit 1; }
  [[ ! -e "$APP/Contents/_CodeSignature" && ! -L "$APP/Contents/_CodeSignature" ]] || { echo 'Unexpected pre-signed App' >&2; exit 1; }
else
  status=$?
  printf 'Build failed (exit %s)\n' "$status" >&2
  exit "$status"
fi
# STAGE 应预先规范为物理绝对路径，与 build-app.sh 输出一致。
# 再对照固定 Bundle ID、版本、可执行文件与实际架构；将该 APP 显式传入
# sign-macos.sh、verify-release-identity.sh、package-macos.sh。
# 禁止下游重新查找共享 Cargo 产物或重新构建。
```

任一 P0 校验失败时不得输出标记为可发布的产物；保留必要的脱敏诊断信息供修复。测试模式与生产模式使用不同证书、Bundle ID、输出路径。测试 Bundle ID 的实现应使用独立测试配置/工作区，不能把临时测试设置残留到生产配置。

### 8.2 人工分发（可选 GitHub Releases）

所有者审阅测试报告后，可使用 GitHub 网页手动创建 Release、填写版本和更新说明、上传经过验签的 DMG（及可选 ZIP）和 `SHA256SUMS.txt`，也可通过其他可信渠道分发。无需将签名身份、P12 或密码上传到任何平台。

上传后下载最终公开安装包并核对 SHA-256，再解包验签。已经公开的同版本资产不覆盖；发现坏版本时发布更高版本修复，并告知用户，不自动替换签名证书。此步骤由所有者人工完成，不属于本地签名脚本。

### 8.3 用户安装和版本替换

README 应如实说明：项目没有付费 Apple Developer ID，发行包未公证，首次运行可能被 Gatekeeper 拦截。只从官方发行渠道下载；确认来源和签名身份后，按目标 macOS 提供的“系统设置 → 隐私与安全性”逐 App 放行方式操作（若系统及管理策略允许）。不要求最终用户修改证书信任设置或关闭系统保护。

用户手动升级：退出旧版，将经过校验的新版本拖入 `/Applications` 并替换旧 App；从同一固定位置启动，确认版本、功能和用户配置。避免同时运行多个副本，避免从 DMG 直接运行。TCC 继承必须在真实系统验证；如果需要重新授权，给出最小且明确的用户提示。不要清空全局授权。

## 9. 密钥备份、恢复及事故处理（P0）

### 9.1 必须离线备份

至少两个独立加密备份（不同介质或异地），保存原始加密 RSA 私钥、原证书 PEM、P12、相应密码及公开身份元数据。密码使用可信密码管理器或分离保护，不与唯一备份放在无保护介质上。FileVault 保护静态磁盘，不替代备份和对已解锁机器的访问控制。

恢复必须实测：在隔离 Mac/账户中恢复原 P12 或重新封装原私钥和证书，核对 SHA-256、RSA 位数和 DR，执行测试签名及验证。不能仅凭备份存在就认定可恢复。证书原件必须保留；重新生成证书即使复用同一私钥也可能改变 pin。

### 9.2 禁止提交或上传敏感文件

在项目 `.gitignore` 添加适用模式，保留仅公开证书的例外。私钥和密码仍以存放于仓库外为主要防线：

```gitignore
/dist/
*.p12
*.pfx
*.key
*.key.pem
*-private.pem
release-key.pem
*.password
*.password.txt
*.keychain
*.keychain-db
.env
.env.*
!.env.example
```

不能笼统认为所有 `.pem` 都可公开；公开 PEM 必须确认只有证书内容，不含任何 `PRIVATE KEY`。结合本地 secret scanning、pre-commit 检查、打包白名单，不在报告里显示匹配到的秘密内容。若误提交私钥，删除当前文件不足以处理泄露，须启动事故响应。

### 9.3 事故矩阵

| 场景 | 处理 |
| --- | --- |
| 更换 Mac / 重装系统 | 恢复原 P12 与公开基准，导入专用 Keychain，核对原指纹并验签 |
| 忘记 P12 密码但原私钥可用 | 用原证书和原私钥重新导出 P12；原证书 DER SHA-256 必须保持不变 |
| 本地 Keychain 损坏 | 从原 P12 恢复，不重新生成生产身份 |
| RSA 私钥丢失 | 暂停发行并恢复备份；无备份则必须明确迁移新身份，可能需用户重新安装/授权 |
| RSA 私钥泄露 | 停止签名及分发，通知用户，确认受影响版本并另建可信发布渠道；自签名不存在 Apple 官方吊销机制 |
| 证书即将过期 | 提前规划并批准迁移；不自动替换原证书及 DR |
| 已发布坏版本 | 保留历史证据，停止推广有问题的安装包，发布修复版并通知用户 |
| 已有较短 RSA 生产身份 | 保留经批准的历史例外或独立迁移，禁止静默覆盖 |

## 10. 验收标准（必须实际测试）

P0 失败则禁止正式公开发行；P1 为重要兼容性与体验项，未通过应记录实际风险，由所有者决定。用独立测试身份进行破坏性测试，严禁污染生产证书、现有用户数据或授权。

| 编号 | 优先级 | 验收项 | 通过标准 |
| --- | --- | --- | --- |
| T01 | P0 | 初始化幂等 | 第二次执行不覆盖原身份；历史身份缺件时失败 |
| T02 | P0 | RSA-4096 | 新证书及私钥匹配，RSA 恰为 4096 位；错误位数拒绝；历史例外单独记录 |
| T03 | P0 | 证书配置 | SHA-256 证书签名、正确 EKU、有效期及固定 SHA-256 指纹 |
| T04 | P0 | P12 | 正确容器导入并实际签名；错误证书或密码导致失败 |
| T05 | P0 | DR 一致 | A/B 两版本使用同一批准证书及 Bundle ID，并满足彼此 DR |
| T06 | P0 | 完整性 | `codesign --verify --deep --strict` 成功；篡改受保护资源后失败 |
| T07 | P0 | 错误身份 | 用其他测试证书或 Ad-hoc 签名的 App 被身份校验拒绝 |
| T08 | P0 | 嵌套代码 | 实际 helper、framework、XPC 等签名及运行正常；不存在则记录 |
| T09 | P0 | 分发包 | 实际发布的 ZIP/DMG 解包或挂载后仍符合所有签名要求 |
| T10 | P0 | 手动升级 | A 手动替换为 B 后能启动，版本、核心功能和用户数据正常 |
| T11 | P0 | 失败安全 | 身份错误、构建失败、验签失败均停止；不退回临时签名 |
| T12 | P0 | 最终资产 | 所有要求产物齐全；SHA-256 清单和真实文件匹配 |
| T13 | P0 | 密钥保密 | 源码、日志、产物无秘密；不上传生产密钥 |
| T14 | P0 | 密钥恢复 | 隔离环境恢复原身份，证书 pin 不变并成功签名 |
| T15 | P1 | Gatekeeper | 干净 Mac 上记录真实警告和逐 App 放行能力，不假设默认信任 |
| T16 | P1 | TCC | 手动升级前后记录实际权限连续性及需要重新授权的项目 |
| T17 | P1 | 系统与架构 | 声称支持的 macOS 版本及架构实际测试或标明未验证 |
| T18 | P1 | 本地环境恢复 | 签名失败后不破坏已有 Keychain 搜索列表、信任设置和其他身份 |
| T19 | P1 | 版本管理 | 发行版本、实际 App 版本一致；不覆盖历史包 |
| T20 | P1 | 日常维护 | 所有者能按文档完成本地构建、签名、打包与恢复，无需修改密钥源码 |
| T21 | P0 | 构建合并 | `build-app.sh` 由原主文件增量迁移，内含交接逻辑；所有模式共用唯一 Tauri 编译实现，工具链、缓存、参数和锁策略得到保留或经实测最小修正 |
| T22 | P0 | 可靠交接 | `release --stage-dir` 锁内复制本次产物；路径含空格可用；stdout 仅一行绝对路径；缺少交接、错误/非空目录、旧产物、失败构建被拒绝；并发互斥有效 |
| T23 | P0 | 签名与打包顺序 | 原始 Cargo App 保持未做正式 bundle 签名；正式签名只修改 staging；正式 DMG 取自同一已签名 App，不调用 `release-dmg` |
| T24 | P0 | 原模式回归 | `build-app.sh` 无参数交互菜单与四种显式模式保持原有语义；普通 dev/release/DMG 不触发生产身份或正式 staging；错误参数组合被拒绝 |
| T25 | P0 | 真实名称/架构 | 非硬编码路径、产品名、版本、目标架构；产物实际架构与文件名及验证报告一致 |
| T26 | P0 | 重命名与引用迁移 | 最终仅 `build-app.sh` 承担构建；无 `build-macos.sh`/`build-release.sh` 文件、转发层或实际调用；所有调用方、Usage 和测试使用新名字 |
| T27 | P0 | 正式编排与失败路径 | `release-macos.sh` 直接调用新接口；返回非零时保留失败状态，不签名、不打包；错误输出、旧缓存、路径逃逸被拒绝并清理本次 staging |

### 10.1 必做 A→B 手动升级测试

1. 建立独立 RSA-4096 测试身份及专用测试 Bundle ID，使用独立安装位置与测试数据。
2. 本地构建、签名并安装 A，记录签名指纹、DR、版本、应用配置和实际权限。
3. 使用同一证书与 Bundle ID 构建 B，确保版本递增；打包后重新验签。
4. 正常退出 A，手动替换安装 B 并启动；比较配置、数据、权限、核心功能及固定身份。
5. 对不同测试证书、Ad-hoc、被篡改的资源、错误 P12、较短 RSA 位数执行失败测试，不得误发布。
6. 生产签名前须由所有者批准；若尚无历史生产版本，将首次生产 A→B 回归列为第二次发布时的必做事项，不能伪造通过记录。

### 10.2 Codex 最终交付报告

输出 `docs/RELEASE.md`（日常本地操作）及 `docs/RELEASE-VALIDATION.md`（验收报告）。至少包括实际工程结构、Bundle ID、构建方式、最低系统/架构、公开证书 SHA-256、算法/位数/有效期、DR、脚本变更清单、执行命令、每项 T01–T27 的 `PASS / FAIL / NOT RUN / NOT APPLICABLE` 及脱敏证据；还需说明旧文件到 `build-app.sh` 的迁移 diff、移除旧入口及更新调用点的证据、唯一 Tauri 构建命令、原有模式回归、新接口的退出码及 stdout 契约、锁持有范围和并发测试、staging 隔离、实际产物路径，以及本机 Keychain 配置与恢复步骤、仍需所有者执行的动作、未解决风险。不得把静态审查等同于实际 macOS 运行。

## 11. 开发顺序及完成定义

- [ ] A：审计工程、历史发布、证书与权限。
- [ ] B：实现一次性初始化、恢复和固定 RSA-4096 身份校验（先测试身份）。
- [ ] C：建立专用本地 Keychain 导入、锁定与最小信任流程。
- [ ] D：以现有 `build-macos.sh` 为主文件合并 V1.3 的正式交接职责，重命名为 `build-app.sh`，迁移全部调用点、移除旧入口；完成 staging/并发/失败回归，再实现逐层签名和身份核验。
- [ ] E：复用原有 DMG 打包参数；仅对已签名 staging App 打包，重新验签及生成 SHA-256 清单。
- [ ] F：执行 A→B 手动升级、篡改、错误身份、TCC 和 Gatekeeper 实测。
- [ ] G：经批准完成生产身份配置、离线备份及生产签名。
- [ ] H：交付维护文档与验证报告，所有者验收后人工分发。

**完成定义：** 固定 RSA-4096 新建身份、可重复的本地签名、严格完整性和 DR 校验、可手动安装和升级、私钥可恢复、失败时不发布。正式构建必须在合并后的唯一 `build-app.sh` 中复用原 Tauri 编译主体、原模式兼容、所有实际调用点已迁移、产物交接可靠、签名后才打包。不是只写完脚本，也不是消除 Gatekeeper 警告。

## 12. 参考资料

本版构建部分以 V1.3 指南与用户提供的 94 行 `build-macos.sh` 原文件为直接依据；Pausely 仅作证书及 DR 实现参考，不参考其构建方式替换项目现有 Tauri 脚本。保留 V1.1 中与本地签名直接相关的资料。其 `main` 分支可能变化，复用代码前核对实际 commit 和许可证。

- Pausely 自签名证书初始化脚本（参考项目使用 RSA-3072；本指南新建身份用 RSA-4096）：https://github.com/pdevh/Pausely/blob/main/scripts/setup-macos-self-signing.sh
- Pausely 构建脚本（固定证书 DR）：https://github.com/pdevh/Pausely/blob/main/build.sh
- OpenSSL `genpkey`：https://docs.openssl.org/3.5/man1/openssl-genpkey/
- Apple TN3161（证书、签名身份、P12、证书提取及信任）：https://developer.apple.com/documentation/technotes/tn3161-inside-code-signing-certificates/
- Apple TN2206（代码签名、DR、有效期）：https://developer.apple.com/library/archive/technotes/tn2206/
- Apple Code Signing Tasks（自签名证书）：https://developer.apple.com/library/archive/documentation/Security/Conceptual/CodeSigningGuide/Procedures/Procedures.html
- Apple distribution signing（嵌套代码签名）：https://developer.apple.com/documentation/xcode/creating-distribution-signed-code-for-the-mac/
- Apple notarization 限制：https://developer.apple.com/documentation/security/resolving-common-notarization-issues
- 目标 macOS 本地手册：`man codesign`、`man security`、`man spctl`、`man ditto`、`man hdiutil`。

---

**V1.4 交付状态：** 以 V1.3 和用户提供的原始 `build-macos.sh` 为基础修订，要求在主文件中合并 V1.3 的正式构建交接职责，并重命名为 `build-app.sh`；不保留独立薄包装或旧入口。继续保留 RSA-4096、SHA-256、7300 天、固定 DR、独立本地 Keychain、公开 PEM、手动分发和历史身份保护。

**本版明确的工程选择：** 保留原有四种构建模式和交互菜单的语义，新增 `release --stage-dir ABSOLUTE_PATH` 正式交接模式；保留独立 `release-macos.sh` 编排器以及证书、签名、验签、打包的职责边界，不将其一并合入构建文件。产物路径从实际构建取得，锁内复制到独立 staging，正式签名后才打包。新增路径迁移、stdout 及失败状态的验收要求。

**验证边界：** 本次交付仅为修改后的 Markdown 实施指南，不修改用户上传的原 SH 文件，不声称仓库已完成重命名或脚本合并。未取得 `install-dev-deps.sh`、完整 Tauri/Rust 工程、真实 macOS 环境、历史生产证书。未执行真实 Tauri 构建、macOS 构建锁、Keychain、codesign、DMG 挂载或手动升级测试，不生成生产密钥、不执行公开发布。Codex 必须按 T01–T27 实测并如实记录结果。

**本次文档检查：** 22 个 Bash 示例通过 `bash -n` 静态语法检查；T01–T27 验收项连续且完整；统一构建入口、旧路径迁移与保留的签名流程在各章节已同步。静态语法检查不是运行验证，代码片段仍需按真实项目实现。
