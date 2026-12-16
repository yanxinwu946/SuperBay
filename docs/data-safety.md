# 数据、系统写入与恢复

SuperBay 的所有状态都在本机，不上传、不联网同步。这份文档说明数据放在哪、会写系统哪些位置、版本变化时怎么处理。

## 数据位置

| 内容 | 位置 |
| --- | --- |
| 设置与数据库 | `%LOCALAPPDATA%\SuperBay\config\config.yaml`、`config\data.db` |
| 更新缓存 | `%LOCALAPPDATA%\SuperBay\updates\` |
| 工具、笔记 | 用户自己的工作区目录，SuperBay 只读不改 |

设置数据库使用 WAL 模式，运行时同目录还会出现 `data.db-wal`、`data.db-shm`，退出后自动合并。

## 数据库结构

当前 `SCHEMA_VERSION = 2`，只维护这一版结构：

- `meta`、`stats`：工具元数据与启动统计
- `scoop_manifest`、`scoop_size`、`scoop_bucket`：Scoop 清单与体积缓存
- `cache`：目录索引等可丢弃缓存

**版本不一致时整库重建，不做旧数据迁移。** 重建会清空固定、标签、别名、启动方式和启动次数，只保留表结构。升级前如需保留记录，请先退出程序并手动复制 `config\data.db`。

## 手动恢复

1. 完全退出 SuperBay（托盘图标也要退出）。
2. 把 `config\data.db` 改名为 `data.db.broken`，保留现场。
3. 把升级前手动复制的 `data.db` 放回 `config\`。
4. 重新启动。版本不一致时仍会重建，因此备份文件必须来自同一结构版本。

`config.yaml` 独立于数据库；主题、快捷键等设置丢失时删掉它即可回到默认值。

## 卸载

安装包卸载时询问「是否同时删除本地数据」，默认保留。删除范围仅 `%LOCALAPPDATA%\SuperBay`，不触碰工作区里的工具和笔记。

## 缓存表

`cache` 里的内容都可随时丢弃：删表、清空或换机器只会让下一次扫描变慢，不会丢用户数据。写入方需保证值自带版本或校验信息，读到不合法内容时按未命中处理。

## 系统写入

默认按用户安装（`PrivilegesRequired=lowest`），不需要管理员权限。安装包只写以下位置，卸载时一并删除：

| 位置 | 内容 |
| --- | --- |
| `%LOCALAPPDATA%\Programs\SuperBay\` | `superbay.exe` 与更新残留 |
| `%APPDATA%\Microsoft\Windows\Start Menu\Programs\SuperBay\` | 开始菜单快捷方式 |
| 桌面 `SuperBay.lnk` | 仅在勾选「创建桌面快捷方式」时 |
| `HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\...` | 卸载信息 |

不写 `HKLM`，不注册服务，不装驱动，不改系统 `PATH`。

运行期间还会写入：

| 位置 | 何时 |
| --- | --- |
| `%LOCALAPPDATA%\SuperBay\` | 首次启动，保存配置、数据库与更新缓存 |
| `HKCU\...\Run\SuperBay` | 仅在设置里开启「开机自动启动」 |
| 全局快捷键 | 运行期间注册，退出时注销 |

工作区默认只读。唯一例外是笔记功能：只在用户明确打开的工具目录里写 `NOTE.md`。

## 网络与更新

- 默认不联网。开启自动检查更新后，启动十分钟请求一次 `api.github.com`。
- 只有用户点「下载并安装」才下载 `superbay.exe`，并在校验 SHA-256 后替换。
- 更新由一段隐藏的 PowerShell 完成：等待旧进程退出、覆盖 exe、失败时回滚；不注册计划任务，不留常驻脚本。
- Scoop 操作沿用本机 Scoop 配置访问软件源，与 SuperBay 自身更新无关。

## 进程行为

- 单实例：重复启动只会唤回已有窗口。
- 托盘常驻，关闭行为可在设置里选「退出」或「最小化到托盘」。
