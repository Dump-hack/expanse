# Yonder 项目约定

## 实机验证

- 每次修改都先确定受影响的用途和入口，再运行相关的现有测试，并尽力在真实使用环境中验证本次改动。记录实际验证的设备或系统、场景和结果。
- 改动影响 App 行为、界面、系统权限、构建或打包时，在对应平台的实机上构建并运行本次产物。通过用户实际会用的入口验证改动，并回归相邻功能。涉及多设备行为时，用对应数量的真实设备验证。macOS 构建使用根目录的 `./install-dev-deps.sh` 和 `./build-macos.sh`，按改动范围选择 dev 或 release。
- 改动脚本或配置时，在真实环境中运行受影响的命令或流程，检查结果。改动文档时，核对内容、链接和路径，按需在项目环境中试跑所写的命令。

## Git 提交门槛

- 只有当前改动的相关测试及必要实机验证均通过，且本次改动引入的问题已解决并复测通过，才可提交到 Git。提交前检查差异和暂存区，确认提交内容与验证过的改动一致。
- 发现失败时先排查、修复并复测。缺少设备、权限或其他条件导致必要验证无法完成时，保留改动在工作区，说明已验证内容、尚未验证的场景及具体阻碍，待验证通过后再提交。

<!-- CODEGRAPH_START -->
## CodeGraph

In repositories indexed by CodeGraph (a `.codegraph/` directory exists at the repo root), reach for it BEFORE grep/find or reading files when you need to understand or locate code:

- **MCP tool** (when available): `codegraph_explore` answers most code questions in one call by returning relevant source and call paths. Name a file or symbol in the query to read its current line-numbered source.
- **Shell**: `codegraph explore "<symbol names or question>"` prints the same output.

If there is no `.codegraph/` directory, skip CodeGraph entirely. Indexing is the user's decision.
<!-- CODEGRAPH_END -->
