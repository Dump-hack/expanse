# Expanse 项目约定

## 实机验证

- 每次修改都先确定受影响的用途和入口，再运行相关的现有测试，并尽力在真实使用环境中验证本次改动。记录实际验证的设备或系统、场景和结果。
- 改动影响 App 行为、界面、系统权限、构建或打包时，在对应平台的实机上构建并运行本次产物。通过用户实际会用的入口验证改动，并回归相邻功能。涉及多设备行为时，用对应数量的真实设备验证。
- 开发阶段（含实机测试与验收）默认只构建 dev（debug）版 App。macOS 在仓库根目录运行 `./scripts/install-dev-deps.sh` 安装开发依赖，再用 `./scripts/build-app.sh dev` 构建。仅在用户明确要求时构建 release 版 App，macOS 对应命令为 `./scripts/build-app.sh release`。
- 使用独立开发版进行测试或验证时，完成后须及时在每台参与验证的设备上退出并移除该开发版程序，清理其专属数据（包括配置、缓存和日志）。清理前先确认归属，避免误删用户日常使用的程序和数据。
- 确认独立开发版不再使用后，须及时清除各设备上该版本的编译产物、编译中间文件和增量编译缓存，并删除该版本专用的构建目录、打包目录和临时目录。共享目录中只清理确认属于该版本且未被其他构建复用的内容。
- 改动脚本或配置时，在真实环境中运行受影响的命令或流程，检查结果。改动文档时，核对内容、链接和路径，按需在项目环境中试跑所写的命令。

## 验收测试流程

1. 每轮验收前，先确定本轮范围，阅读相关的 PRD、设计规范和已有验收记录。按适用文档的验收标准逐项核对当前状态。
2. 在本轮范围内，优先补测尚未测试或尚未完成验收的项目，并复测修复后待验证的问题。逐项收集证据。
3. 每轮验收结束后，更新对应的验收记录和逐项状态。没有对应记录时，建立一份。写明验证环境、用例、结果和证据，仍未完成的项目注明缺项及阻碍。涉及多份规范时，标明各用例所属文档。

## Git 提交门槛

- 只有当前改动的相关测试及必要实机验证均通过，且本次改动引入的问题已解决并复测通过，才可提交到 Git。提交前检查差异和暂存区，确认提交内容与验证过的改动一致。
- 发现失败时先排查、修复并复测。缺少设备、权限或其他条件导致必要验证无法完成时，保留改动在工作区，说明已验证内容、尚未验证的场景及具体阻碍，待验证通过后再提交。

## Git 提交拆分

- 每项新功能或缺陷修复单独验证、单独提交。每个提交只包含一项逻辑变更，可以同时包含为这项变更所需的实现、测试、文档和依赖更新。大型改动可拆成多个按顺序验证的提交。
- 每次只提交一项新功能或一项缺陷修复。同一任务涉及多项时，逐项完成相关测试和必要的实机验证，每项通过后单独暂存并提交到 Git。
- 同一文件包含多项改动时，用 `git add -p` 按项暂存。逐项用 `git diff --cached` 核对暂存范围，并用 `git diff --cached --check` 检查空白错误。相关测试和必要的实机验证应覆盖本次提交对应的代码状态。
- 本项目的所有 Git 提交信息（包括标题和正文）必须仅使用英文。
- 提交标题简短、具体。新功能使用 `feat:`，缺陷修复使用 `fix:`，有明确模块时可加范围，如 `fix(timer):`。需要补充说明时，在正文记录改动原因和验证结果。

提交拆分和消息写法参考 [Kubernetes 贡献指南](https://www.kubernetes.dev/docs/guide/pull-requests/)与 [Pro Git 提交指南](https://git-scm.com/book/en/v2/Distributed-Git-Contributing-to-a-Project#_commit_guidelines)。

<!-- CODEGRAPH_START -->
## CodeGraph

In repositories indexed by CodeGraph (a `.codegraph/` directory exists at the repo root), reach for it BEFORE grep/find or reading files when you need to understand or locate code:

- **MCP tool** (when available): `codegraph_explore` answers most code questions in one call by returning relevant source and call paths. Name a file or symbol in the query to read its current line-numbered source.
- **Shell**: `codegraph explore "<symbol names or question>"` prints the same output.

If there is no `.codegraph/` directory, skip CodeGraph entirely. Indexing is the user's decision.
<!-- CODEGRAPH_END -->
