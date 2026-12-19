# SuperBay 产品文档站

`superbay/` 是 SuperBay 的产品文档站：纯静态 HTML + 一份 CSS + 一份 JS，
没有构建步骤、没有外部依赖（字体、图标、脚本全部本地），离线打开也能用。

- 面向对象：第一次听说 SuperBay 的访客、日常使用者、维护者
- 内容对应：仓库 `docs/*.md` 与 `README.md`，版本 v0.3.0
- 体积：约 250 KB（含图标），可整目录搬到任意静态托管

## 页面

| 文件 | 内容 |
| --- | --- |
| `index.html` | 首页：定位、核心能力、界面结构示意、三步上手、搜索演示、文档地图 |
| `start.html` | 安装与上手：系统要求、三种安装方式、首次引导、界面速览、更新与迁移 |
| `workspace.html` | 工作区与目录：三层结构、命名规范、扫描规则、规划示例、常见错误 |
| `search.html` | 搜索与浏览：输入规则、评分表、排序容错、信息卡、索引与性能 |
| `launch.html` | 启动与终端：启动卡片、参数卡片、外部终端、运行环境、后台运行 |
| `keys.html` | 快捷键与托盘：完整快捷键表、热键录制、关闭行为、开机自启 |
| `scoop.html` | Scoop 与环境：按类型分组、批量操作、软件源搜索 |
| `data.html` | 数据与安全：数据位置、结构版本、系统写入、备份恢复、卸载 |
| `faq.html` | 常见问题：按现象排查的折叠问答 |
| `changelog.html` | 版本记录：v0.3.0 / v0.2.0 与版本号约定 |
| `build.html` | 构建与架构：源码构建、模块分层、平台边界、基准、发布流程、依赖 |

## 本地预览

直接双击 `index.html` 可以阅读，但建议起一个本地服务器，`Ctrl+K` 搜索与相对路径都更接近线上：

```powershell
# 在仓库根目录
cd .\superbay
python -m http.server 8090
# 打开 http://localhost:8090/
```

## 发布

由 `.github/workflows/docs.yml` 自动发布到 GitHub Pages，线上地址 **<https://yanxinwu946.github.io/SuperBay/>**。

- 触发：推送到 `main` 且改动落在 `superbay/`、流水线或校验脚本上；也可以在 Actions 里手动 `workflow_dispatch`
- 流程：`check-docs.mjs` 校验链接与结构 → 打包 `superbay/` 为 Pages 工件 → 部署 → 用 curl 逐项自检首页、子页、样式、脚本、图标是否 200，任何一步失败都会让这次运行标红
- 一次性设置（已完成）：仓库 Settings → Pages → Source 选 **GitHub Actions**；`superbay/.nojekyll` 用来跳过 Jekyll 处理
- 站内全部是相对路径，所以挂在 `/<仓库名>/` 这种子路径下不需要改任何链接；换仓库名或迁到自定义域名也不用动代码

本地校验与线上一致：

```powershell
node .github\scripts\check-docs.mjs
```

## 维护约定

所有页面共用 `assets/site.js` 注入的顶栏、侧栏、页脚与翻页，页面文件里只写正文。

- **加一页**：新建 `xxx.html`（照抄任一页面的骨架，改 `data-page` 与正文）→ 在 `site.js` 的 `NAV` 里加一项 → 在 `INDEX` 里加该页的检索条目。
- **改导航顺序**：只改 `NAV`，侧栏、顶栏高亮、上一页/下一页都会跟着变。
- **正文锚点**：`h2` / `h3` 上的 `id` 用于目录与搜索结果跳转；`INDEX` 里的 `id` 必须与之一致。
- **配色**：`assets/style.css` 顶部 `:root` 与 `[data-theme="dark"]` 两套语义变量，改这两处即可换肤。
- **图标**：内联 SVG，集中在 `site.js` 的 `ICONS`；正文里直接写 SVG。

内容改动请同步仓库 `docs/*.md`，两处不一致时以 Markdown 文档为准。
