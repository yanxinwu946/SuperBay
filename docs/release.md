# 发布流程

面向维护者。发布由打标签触发，不在本地手工上传文件。

## 版本约定

- 版本号写在 `Cargo.toml` 的 `package.version`，同时用于窗口标题、设置页和更新检查。
- 标签格式 `v<版本>`，例如 `v0.3.0`；预发布用 `v0.3.0-rc.1`。更新器把 `-rc` 视为低于同号正式版。
- `CHANGELOG.md` 先写本次变化，再打标签；Release 说明由 GitHub 自动生成，细节以 CHANGELOG 为准。

## 发布步骤

1. 确认 `main` 上 `cargo fmt --all -- --check`、`cargo clippy --all-targets --locked`、`cargo test --locked` 全绿。
2. 修改 `Cargo.toml` 版本号并更新 `CHANGELOG.md`，提交。
3. 打标签并推送：

   ```powershell
   git tag v0.3.0
   git push origin v0.3.0
   ```

4. `.github/workflows/release.yml` 依次执行：复用 `tests.yml` 跑测试 → `cargo build --release --locked` → Inno Setup 打包 → 生成校验和 → 创建 GitHub Release。

## Release 资产

每次发布必须包含以下三个文件，更新器只认这套命名：

| 文件 | 用途 |
| --- | --- |
| `superbay.exe` | 单文件程序，自动更新直接下载它 |
| `SuperBay-<版本>-setup.exe` | 安装包，首次安装用 |
| `SHA256SUMS.txt` | 校验和，每行 `hash 文件名`（两个空格，或 `*文件名`） |

`SHA256SUMS.txt` 必须包含 `superbay.exe` 的哈希，否则客户端会拒绝这次更新并提示原因。

## 安装包

`installer/superbay.iss` 由 Inno Setup 6 编译，CI 用 `choco install innosetup` 提供编译器。

- 按用户安装到 `%LOCALAPPDATA%\Programs\SuperBay`，不需要管理员权限。
- 快捷方式可选；开机启动只由程序内设置控制（写 `HKCU\...\Run`），安装包不额外写启动项。
- 卸载默认保留 `%LOCALAPPDATA%\SuperBay` 里的配置与数据，只在用户勾选确认后删除。

本地验证安装包：

```powershell
cargo build --release --locked
& "${env:ProgramFiles(x86)}\Inno Setup 6\ISCC.exe" "/DAppVersion=0.3.0" "installer\superbay.iss"
```

产物在 `dist\`。在干净虚拟机里走一遍安装 → 启动 → 卸载 → 重装。

## 自动更新

1. 启动十分钟后（且设置里开启自动检查）请求 GitHub `releases/latest`，比较语义版本。
2. 用户点「下载并安装」后下载到 `%LOCALAPPDATA%\SuperBay\updates\`，先写 `.part` 再改名。
3. 流式计算 SHA-256，与 `SHA256SUMS.txt` 比对；不一致直接失败，不进入替换。
4. 启动一段隐藏的 PowerShell：等待当前 PID 退出 → 备份 `superbay.exe.old` → 覆盖 → 失败回滚 → 重启新版本。
5. 成功后旧文件保留为 `.old`，下次启动可覆盖清理；更新目录可随时整个删除。

已知限制：程序被其他进程占用或安装在受保护目录时，替换会失败并回滚；此时提示用户手动下载安装包。

## 回滚

- 客户端：`superbay.exe.old` 就是替换前的版本，退出程序后改名覆盖即可。
- 发布侧：GitHub Release 可以删除错误资产后重传，但不要复用已发布的版本号；修版本请发修订号。

## 本地检查清单

- [ ] 旧版本数据库升级后按预期重建，新结构可正常读写。
- [ ] 设置「关于」页能看到当前版本、检查更新与自动检查开关。
- [ ] 故意改坏 `SHA256SUMS.txt` 后更新被拒绝，并给出可读错误。
- [ ] 安装包在无管理员权限账户下可安装、可卸载。
- [ ] README、CHANGELOG 与 `Cargo.toml` 版本一致。
