/* =============================================================
   SuperBay Docs · 交互层
   原生 JS：导航注入、主题、全文检索、目录跟随、代码复制、演示。
   ============================================================= */
(function () {
  "use strict";

  /* ---------- 数据：页面与导航 ---------- */
  const NAV = [
    {
      group: "开始",
      items: [
        { id: "index", file: "index.html", title: "产品概览", short: "概览", desc: "SuperBay 是什么、为谁而做、能解决什么。" },
        { id: "start", file: "start.html", title: "安装与上手", short: "上手", desc: "三种安装方式、首次引导与前三步。" }
      ]
    },
    {
      group: "使用",
      items: [
        { id: "workspace", file: "workspace.html", title: "工作区与目录", short: "目录", desc: "三层结构、命名规范、扫描规则与规划示例。" },
        { id: "search", file: "search.html", title: "搜索与浏览", short: "搜索", desc: "匹配字段、评分规则、视图与信息卡。" },
        { id: "launch", file: "launch.html", title: "启动与终端", short: "启动", desc: "启动方式卡片、参数卡片、外部终端与运行环境。" },
        { id: "keys", file: "keys.html", title: "快捷键与托盘", short: "快捷键", desc: "全部快捷键、热键自定义、托盘常驻与自启。" },
        { id: "scoop", file: "scoop.html", title: "Scoop 与环境", short: "Scoop", desc: "按类型分组的运行环境面板与包管理。" }
      ]
    },
    {
      group: "参考",
      items: [
        { id: "data", file: "data.html", title: "数据与安全", short: "数据", desc: "数据位置、结构版本、系统写入、备份与恢复。" },
        { id: "faq", file: "faq.html", title: "常见问题", short: "FAQ", desc: "扫描、启动、快捷键、升级的高频疑问。" },
        { id: "changelog", file: "changelog.html", title: "版本记录", short: "版本", desc: "每个版本的用户可见变化。" }
      ]
    },
    {
      group: "开发",
      items: [
        { id: "build", file: "build.html", title: "构建与架构", short: "架构", desc: "源码构建、模块分层、平台边界与发布流程。" }
      ]
    }
  ];

  const PAGES = NAV.flatMap((g) => g.items.map((it) => ({ ...it, group: g.group })));
  const CUR = document.body.dataset.page || "index";

  /* ---------- 数据：检索索引 ---------- */
  const INDEX = {
    index: [
      { t: "为什么需要它", id: "why", d: "桌面堆满快捷方式、开始菜单翻不到、脚本不知道放哪；一次扫描取代反复翻找。" },
      { t: "核心能力", id: "features", d: "自动扫描、统一搜索、启动方式卡片、目录内笔记、环境管理、托盘常驻。" },
      { t: "界面结构", id: "interface", d: "顶栏搜索、分类侧栏、结果列表、详情面板四块区域的布局示意。" },
      { t: "三步上手", id: "quickstart", d: "选择工作区、搜索工具、回车启动；已有目录无需移动任何文件。" },
      { t: "数据在你手里", id: "privacy", d: "工具与笔记留在原目录，设置与记录保存在本机，全程不联网。" },
      { t: "文档地图", id: "docs", d: "使用、参考、开发三个方向的全部文档入口。" }
    ],
    start: [
      { t: "系统要求", id: "requirements", d: "Windows 10 / 11 x64，按用户安装，不需要管理员权限。" },
      { t: "安装方式", id: "install", d: "安装包、单文件便携版、从源码构建三种方式。" },
      { t: "首次启动", id: "first-run", d: "引导页说明工作区、分类与工具的推荐结构。" },
      { t: "界面速览", id: "ui-tour", d: "顶栏、侧栏、列表与详情面板各自的职责。" },
      { t: "前三步", id: "three-steps", d: "选工作区、确认扫描结果、搜索并启动第一个工具。" },
      { t: "更新", id: "update", d: "启动十分钟后自动检查；校验 SHA-256 后替换程序本体。" },
      { t: "迁移与卸载", id: "migrate", d: "复制 config.yaml 与 data.db；卸载默认保留本地数据。" }
    ],
    workspace: [
      { t: "三层结构", id: "model", d: "工作区存放分类，分类是导航单位，工具保留一个完整文件夹。" },
      { t: "命名规范", id: "naming", d: "分类用 A-01 或 A-01-名称 命名，排序稳定并在侧栏显示字母标识。" },
      { t: "扫描规则", id: "rules", d: "识别启动入口与工程标记；合集判定；哪些目录会被跳过。" },
      { t: "侧栏与视图", id: "sidebar", d: "仅扫描规范命名目录、隐藏没有启动项的目录。" },
      { t: "规划示例", id: "examples", d: "设计与素材目录、小型单层目录两种完整示例。" },
      { t: "改名与移动", id: "rename", d: "笔记跟着目录走；固定、标签、启动方式按完整路径保存。" },
      { t: "常见错误", id: "mistakes", d: "工作区选错层、脚本放在分类目录、工具被拆散等后果与建议。" }
    ],
    search: [
      { t: "输入规则", id: "input", d: "名称、拼音、首字母、别名、标签、备注直接输入；空格分词，多词为 AND。" },
      { t: "评分规则", id: "scoring", d: "完全相等 1000、前缀 850、词首 700、包含 550、别名 400、备注 100。" },
      { t: "排序与容错", id: "ranking", d: "分数、名称、路径三级排序；长词允许一处编辑错误。" },
      { t: "明确不支持", id: "limits", d: "没有 tag:、ext: 前缀，不做全文索引，不读文件内容。" },
      { t: "浏览与视图", id: "views", d: "列表 / 网格、紧凑 / 舒展、方向键与多选。" },
      { t: "信息卡", id: "info-card", d: "Space 打开，只显示元数据，不读取文件内容。" },
      { t: "索引与性能", id: "performance", d: "启动读取数据库快照；万条目录单次排名 1.5–2.2 ms。" }
    ],
    launch: [
      { t: "一张卡片", id: "card", d: "自动入口、切换候选、保存过的启动方式一行一个。" },
      { t: "默认动作顺序", id: "default-action", d: "已选入口 → 固定命令 → 第一个启动方式 → 自动识别 → 打开文件夹。" },
      { t: "新建启动方式", id: "new-launch", d: "命令预填、名称自动生成、占位符显示成可编辑卡片。" },
      { t: "外部终端", id: "terminal", d: "自动适配 WezTerm、Windows Terminal、Alacritty，支持自定义参数。" },
      { t: "条目级终端", id: "entry-terminal", d: "在该条目目录打开，并注入它绑定的运行时环境。" },
      { t: "运行环境", id: "runtime", d: "绑定 Scoop 中的 Python、Node.js、Java 具体版本。" },
      { t: "后台运行", id: "background", d: "无窗口运行 Python 脚本或服务，日志可查，退出时一并结束。" },
      { t: "启动失败", id: "failure", d: "按原因给出提示前缀，并写入诊断日志。" }
    ],
    keys: [
      { t: "全局快捷键", id: "shortcuts", d: "从 Ctrl+K 聚焦搜索到 F5 重新扫描的完整列表。" },
      { t: "托盘常驻", id: "tray", d: "关闭行为、托盘菜单、Alt+S 召回。" },
      { t: "唤起快捷键", id: "hotkey", d: "直接按新组合键录制，支持 Ctrl、Alt 或 Win，可恢复默认。" },
      { t: "开机自启", id: "autostart", d: "写 HKCU 的 Run 项，只在设置里开启时生效。" }
    ],
    scoop: [
      { t: "环境管理", id: "hub", d: "在 Scoop 之上按运行时类型分组，版本操作仍走 Scoop。" },
      { t: "类型分组", id: "groups", d: "Python、Node.js、Java、Go、PHP、Nginx、MySQL、Redis 等。" },
      { t: "分组内操作", id: "group-actions", d: "更新、冻结、切换历史版本、打开目录、卸载。" },
      { t: "软件搜索", id: "search-bucket", d: "本地清单索引，输入即出结果，不启子进程。" },
      { t: "批量操作", id: "batch", d: "批量更新、冻结、切换版本、清理历史版本与卸载。" },
      { t: "软件源", id: "buckets", d: "添加、删除、切换软件源与 Scoop 自身设置。" }
    ],
    data: [
      { t: "数据位置", id: "locations", d: "设置与数据库在 %LOCALAPPDATA%\\SuperBay，工具与笔记在原目录。" },
      { t: "数据库结构", id: "schema", d: "SCHEMA_VERSION = 2；版本不一致时整库重建，不迁移旧记录。" },
      { t: "备份与恢复", id: "backup", d: "退出程序后复制 data.db；恢复时保留 .broken 现场。" },
      { t: "系统写入", id: "writes", d: "只写用户目录、开始菜单、HKCU 卸载项，不碰 HKLM。" },
      { t: "网络与更新", id: "network", d: "默认不联网；下载后校验 SHA-256，失败自动回滚。" },
      { t: "卸载", id: "uninstall", d: "默认保留本地数据，不触碰工作区里的工具和笔记。" }
    ],
    faq: [
      { t: "工具没有被扫描出来", id: "q-scan", d: "确认启动入口或工程标记，F5 重新扫描。" },
      { t: "目录变成了可展开的合集", id: "q-collection", d: "多个带入口的子目录会被当作合集分类处理。" },
      { t: "目录改名后固定和标签不见了", id: "q-rename", d: "元数据按完整路径保存，改名后不跟随。" },
      { t: "点击后没有反应", id: "q-launch", d: "按提示前缀区分路径、权限与参数问题，日志可查。" },
      { t: "每次启动都要 UAC 授权", id: "q-admin", d: "去掉管理员勾选，或把工具装到用户目录。" },
      { t: "快捷键没反应", id: "q-hotkey", d: "组合键可能被占用或在设置里被停用。" },
      { t: "托盘图标没出现", id: "q-tray", d: "系统未能创建托盘图标时，托盘选项会不可用。" },
      { t: "升级后记录清空了", id: "q-upgrade", d: "数据库只维护一版结构，跨版本升级会重建。" },
      { t: "做成绿色版", id: "q-portable", d: "设置 SUPERBAY_DATA_DIR，让数据跟着程序走。" },
      { t: "会不会偷偷联网", id: "q-offline", d: "默认不联网，只有检查更新才请求 api.github.com。" }
    ],
    changelog: [
      { t: "v0.3.0", id: "v030", d: "发布与数据底座：自动更新、安装包、数据库 v2、搜索缓存。" },
      { t: "v0.2.0", id: "v020", d: "首个公开版本：扫描、搜索、启动方式、笔记、Scoop 与托盘。" },
      { t: "版本号约定", id: "semver", d: "主版本.次版本.修订号，预发布用 -rc 后缀。" }
    ],
    build: [
      { t: "从源码构建", id: "build", d: "需要 Rust MSVC 工具链与 VS C++ Build Tools。" },
      { t: "模块分层", id: "modules", d: "catalog、launch、scoop、storage、platform、view 各自职责。" },
      { t: "平台边界", id: "platform", d: "Windows 调用集中在 native/platform，业务模块只表达意图。" },
      { t: "界面层", id: "design", d: "由 design 模块提供卡片、行、分段与颜色角色。" },
      { t: "性能基准", id: "bench", d: "万条目录排名 1.5–2.2 ms，复现命令与关键优化。" },
      { t: "发布流程", id: "release", d: "打标签触发流水线；三个固定资产与 SHA-256 校验。" },
      { t: "第三方组件", id: "deps", d: "GPUI、rusqlite、ureq 等依赖与许可证。" }
    ]
  };

  INDEX.index = INDEX.index || [];
  const FLAT_INDEX = Object.entries(INDEX).flatMap(([page, items]) =>
    items.map((it) => ({ ...it, page }))
  );

  /* ---------- 工具函数 ---------- */
  const $ = (sel, root = document) => root.querySelector(sel);
  const $$ = (sel, root = document) => Array.from(root.querySelectorAll(sel));
  const esc = (s) => String(s).replace(/[&<>"]/g, (c) => ({ "&": "&amp;", "<": "&lt;", ">": "&gt;", '"': "&quot;" }[c]));
  const norm = (s) => String(s).toLowerCase().normalize("NFKC").replace(/\s+/g, " ").trim();
  const pageById = (id) => PAGES.find((p) => p.id === id);
  const pageByFile = (file) => PAGES.find((p) => p.file === file);

  const ICONS = {
    menu: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><path d="M4 7h16M4 12h16M4 17h16"/></svg>',
    search: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><circle cx="11" cy="11" r="7"/><path d="m20 20-3.6-3.6"/></svg>',
    sun: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round"><circle cx="12" cy="12" r="4.2"/><path d="M12 2.5v2M12 19.5v2M2.5 12h2M19.5 12h2M5.2 5.2l1.4 1.4M17.4 17.4l1.4 1.4M18.8 5.2l-1.4 1.4M6.6 17.4l-1.4 1.4"/></svg>',
    moon: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.7" stroke-linecap="round" stroke-linejoin="round"><path d="M20 14.5A8.5 8.5 0 1 1 9.5 4a7 7 0 0 0 10.5 10.5Z"/></svg>',
    github: '<svg viewBox="0 0 24 24" fill="currentColor"><path d="M12 2C6.48 2 2 6.58 2 12.23c0 4.51 2.87 8.34 6.84 9.7.5.09.68-.22.68-.49l-.01-1.72c-2.78.62-3.37-1.37-3.37-1.37-.45-1.18-1.11-1.5-1.11-1.5-.91-.63.07-.62.07-.62 1 .07 1.53 1.05 1.53 1.05.89 1.56 2.34 1.11 2.91.85.09-.66.35-1.11.63-1.37-2.22-.26-4.56-1.14-4.56-5.06 0-1.12.39-2.03 1.03-2.75-.1-.26-.45-1.3.1-2.71 0 0 .84-.27 2.75 1.05a9.4 9.4 0 0 1 5 0c1.91-1.32 2.75-1.05 2.75-1.05.55 1.41.2 2.45.1 2.71.64.72 1.03 1.63 1.03 2.75 0 3.93-2.35 4.8-4.58 5.05.36.32.68.94.68 1.9l-.01 2.82c0 .27.18.59.69.49A10.2 10.2 0 0 0 22 12.23C22 6.58 17.52 2 12 2Z"/></svg>',
    copy: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round"><rect x="9" y="9" width="11" height="11" rx="2"/><path d="M15 5.5A1.5 1.5 0 0 0 13.5 4h-8A1.5 1.5 0 0 0 4 5.5v8A1.5 1.5 0 0 0 5.5 15"/></svg>',
    info: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round"><circle cx="12" cy="12" r="9"/><path d="M12 11v5M12 7.6v.6"/></svg>',
    alert: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"><path d="M12 4 2.8 20h18.4L12 4Z"/><path d="M12 10v4M12 17.2v.4"/></svg>',
    check: '<svg viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.9" stroke-linecap="round" stroke-linejoin="round"><path d="m4.5 12.5 5 5 10-11"/></svg>'
  };

  /* ---------- 主题 ---------- */
  const THEME_KEY = "sb-docs-theme";
  function applyTheme(t) {
    document.documentElement.dataset.theme = t;
    const btn = $("#themeBtn");
    if (btn) {
      btn.innerHTML = t === "dark" ? ICONS.sun : ICONS.moon;
      btn.setAttribute("aria-label", t === "dark" ? "切换到浅色" : "切换到深色");
    }
  }
  function initTheme() {
    let saved = null;
    try { saved = localStorage.getItem(THEME_KEY); } catch (e) { /* 隐私模式 */ }
    const sys = window.matchMedia && window.matchMedia("(prefers-color-scheme: dark)").matches ? "dark" : "light";
    applyTheme(saved === "dark" || saved === "light" ? saved : sys);
  }

  /* ---------- 顶栏 ---------- */
  function renderTopbar() {
    const host = $("#topbar");
    if (!host) return;
    const curFile = CUR + ".html";
    const topLink = (file, label) =>
      `<a href="${file}"${file === curFile ? ' class="is-active"' : ""}>${label}</a>`;
    host.className = "topbar";
    host.innerHTML = `
      <button class="icon-btn menu-btn" id="menuBtn" aria-label="打开导航" aria-expanded="false">${ICONS.menu}</button>
      <a class="brand" href="index.html">
        <img src="assets/img/logo.png" alt="SuperBay">
        <span>SuperBay</span><small>文档</small>
      </a>
      <div class="spacer"></div>
      <nav class="top-links" aria-label="主导航">
        ${topLink("start.html", "快速开始")}
        ${topLink("launch.html", "使用说明")}
        ${topLink("changelog.html", "变更记录")}
      </nav>
      <button class="search-trigger" id="searchTrigger" aria-label="搜索文档">
        ${ICONS.search}<span>搜索文档</span><span class="keys"><kbd>Ctrl K</kbd></span>
      </button>
      <button class="icon-btn" id="themeBtn" aria-label="切换主题">${ICONS.moon}</button>
      <a class="icon-btn" href="https://github.com/yanxinwu946/SuperBay" target="_blank" rel="noopener" aria-label="GitHub 仓库">${ICONS.github}</a>
    `;
    $("#themeBtn").addEventListener("click", () => {
      const next = document.documentElement.dataset.theme === "dark" ? "light" : "dark";
      applyTheme(next);
      try { localStorage.setItem(THEME_KEY, next); } catch (e) { /* ignore */ }
    });
    $("#menuBtn").addEventListener("click", () => {
      const open = document.body.classList.toggle("drawer-open");
      $("#menuBtn").setAttribute("aria-expanded", String(open));
    });
    $("#searchTrigger").addEventListener("click", () => openSearch());
  }

  /* ---------- 侧栏 ---------- */
  function renderSidebar() {
    const host = $("#sidebar");
    if (!host) return;
    host.className = "sidebar";
    host.setAttribute("aria-label", "文档导航");
    host.innerHTML =
      NAV.map(
        (g) => `
        <div class="nav-group">
          <div class="nav-label">${g.group}</div>
          ${g.items
            .map(
              (it) => `<a class="nav-link${it.id === CUR ? " is-active" : ""}" href="${it.file}"${
                it.id === CUR ? ' aria-current="page"' : ""
              }><span class="dot"></span>${it.title}</a>`
            )
            .join("")}
        </div>`
      ).join("") +
      `<div class="sidebar-card">
         <strong>当前版本 v0.3.0</strong>
         Windows 10 / 11 · 约 14 MB · 按用户安装
         <div style="margin-top:10px;display:flex;gap:8px;flex-wrap:wrap">
           <a href="https://github.com/yanxinwu946/SuperBay/releases" target="_blank" rel="noopener" style="font-size:12.5px">下载 ↓</a>
           <a href="start.html#install" style="font-size:12.5px">安装方式</a>
         </div>
       </div>`;
    const scrim = document.createElement("div");
    scrim.className = "sidebar-scrim";
    scrim.id = "sidebarScrim";
    host.parentNode.insertBefore(scrim, host.nextSibling);
    scrim.addEventListener("click", () => {
      document.body.classList.remove("drawer-open");
      const m = $("#menuBtn");
      if (m) m.setAttribute("aria-expanded", "false");
    });
  }

  /* ---------- 页脚 ---------- */
  function renderFooter() {
    const host = $("#footer");
    if (!host) return;
    host.className = "footer";
    const docs = ["start", "workspace", "search", "launch", "data", "faq"]
      .map((id) => pageById(id))
      .filter(Boolean)
      .map((p) => `<a href="${p.file}">${p.title}</a>`)
      .join("");
    host.innerHTML = `
      <div class="footer-inner">
        <div class="footer-brand">
          <img src="assets/img/logo.png" alt="">
          <div>
            <b>SuperBay</b>
            <p>让散落的工具，成为顺手的工作台。安静的 Windows 本地工具启动器。</p>
          </div>
        </div>
        <div class="footer-cols">
          <div class="footer-col"><h4>文档</h4>${docs}</div>
          <div class="footer-col">
            <h4>项目</h4>
            <a href="https://github.com/yanxinwu946/SuperBay" target="_blank" rel="noopener">GitHub 仓库</a>
            <a href="https://github.com/yanxinwu946/SuperBay/releases" target="_blank" rel="noopener">下载与发布</a>
            <a href="https://github.com/yanxinwu946/SuperBay/issues" target="_blank" rel="noopener">问题反馈</a>
            <a href="https://github.com/yanxinwu946/SuperBay/blob/main/LICENSE" target="_blank" rel="noopener">MIT 许可证</a>
          </div>
        </div>
      </div>
      <div class="footer-bottom">
        <span>© 2026 SuperBay 维护者 · 文档随版本更新</span>
        <span>Rust · GPUI · 全程本地运行</span>
      </div>`;
  }

  /* ---------- 分页 ---------- */
  function renderPager() {
    const host = $("#pager");
    if (!host) return;
    const i = PAGES.findIndex((p) => p.id === CUR);
    if (i < 0) return;
    const prev = PAGES[i - 1];
    const next = PAGES[i + 1];
    host.className = "pager";
    host.innerHTML = `
      ${prev ? `<a class="prev" href="${prev.file}"><span class="dir">上一页</span><span class="name">${prev.title}</span></a>` : "<span></span>"}
      ${next ? `<a class="next" href="${next.file}"><span class="dir">下一页</span><span class="name">${next.title}</span></a>` : "<span></span>"}`;
  }

  /* ---------- 目录与跟随 ---------- */
  function slug(text) {
    return text
      .trim()
      .toLowerCase()
      .replace(/[\s]+/g, "-")
      .replace(/[^\w\u4e00-\u9fa5-]/g, "")
      .slice(0, 40);
  }

  function initToc() {
    const article = $(".content");
    const toc = $("#toc");
    if (!article || !toc) return;
    const heads = $$("h2, h3", article);
    heads.forEach((h, idx) => {
      if (!h.id) h.id = "h-" + idx + "-" + slug(h.textContent);
      const a = document.createElement("a");
      a.href = "#" + h.id;
      a.textContent = h.textContent;
      a.className = h.tagName === "H3" ? "lvl-3" : "lvl-2";
      a.dataset.target = h.id;
      toc.appendChild(a);
      if (!h.querySelector(".anchor")) {
        const link = document.createElement("a");
        link.className = "anchor";
        link.href = "#" + h.id;
        link.textContent = "#";
        link.setAttribute("aria-label", "本节链接");
        h.appendChild(link);
      }
    });
    if (!heads.length) {
      toc.style.display = "none";
      return;
    }
    const title = document.createElement("div");
    title.className = "toc-title";
    title.textContent = "本页目录";
    toc.prepend(title);

    let ticking = false;
    const spy = () => {
      ticking = false;
      const top = window.scrollY + 120;
      let active = heads[0];
      for (const h of heads) {
        if (h.offsetTop <= top) active = h;
      }
      $$("a", toc).forEach((a) => a.classList.toggle("is-active", a.dataset.target === active.id));
    };
    const onScroll = () => {
      if (!ticking) {
        ticking = true;
        window.requestAnimationFrame(spy);
      }
    };
    window.addEventListener("scroll", onScroll, { passive: true });
    spy();
  }

  /* ---------- 阅读进度 ---------- */
  function initProgress() {
    const bar = $("#progress");
    if (!bar) return;
    let ticking = false;
    const upd = () => {
      ticking = false;
      const h = document.documentElement.scrollHeight - window.innerHeight;
      bar.style.width = (h > 0 ? Math.min(100, (window.scrollY / h) * 100) : 0) + "%";
    };
    window.addEventListener("scroll", () => {
      if (!ticking) {
        ticking = true;
        window.requestAnimationFrame(upd);
      }
    }, { passive: true });
    upd();
  }

  /* ---------- 代码复制 ---------- */
  function initCopy() {
    $$(".code").forEach((box) => {
      const btn = $(".copy", box);
      const code = $("pre code", box) || $("pre", box);
      if (!btn || !code) return;
      btn.addEventListener("click", async () => {
        const text = code.innerText.replace(/\n$/, "");
        try {
          if (navigator.clipboard && window.isSecureContext) {
            await navigator.clipboard.writeText(text);
          } else {
            const ta = document.createElement("textarea");
            ta.value = text;
            ta.style.position = "fixed";
            ta.style.opacity = "0";
            document.body.appendChild(ta);
            ta.select();
            document.execCommand("copy");
            ta.remove();
          }
          btn.textContent = "已复制";
          btn.classList.add("done");
          setTimeout(() => {
            btn.textContent = "复制";
            btn.classList.remove("done");
          }, 1600);
        } catch (e) {
          btn.textContent = "复制失败";
          setTimeout(() => (btn.textContent = "复制"), 1600);
        }
      });
    });
  }

  /* ---------- 标签页 ---------- */
  function initTabs() {
    $$(".tabs").forEach((tabs) => {
      const btns = $$(".tablist button", tabs);
      const panels = $$(".tabpanel", tabs);
      btns.forEach((btn, i) => {
        btn.addEventListener("click", () => {
          btns.forEach((b) => b.setAttribute("aria-selected", "false"));
          btn.setAttribute("aria-selected", "true");
          panels.forEach((p, j) => (p.hidden = j !== i));
        });
      });
    });
  }

  /* ---------- 检索 ---------- */
  function buildModal() {
    const modal = document.createElement("div");
    modal.className = "search-modal";
    modal.id = "searchModal";
    modal.setAttribute("role", "dialog");
    modal.setAttribute("aria-modal", "true");
    modal.setAttribute("aria-label", "搜索文档");
    modal.innerHTML = `
      <div class="search-panel">
        <div class="search-field">
          ${ICONS.search}
          <input id="searchInput" type="search" placeholder="搜索功能、设置项或概念…" autocomplete="off" spellcheck="false">
          <kbd>Esc</kbd>
        </div>
        <div class="search-results" id="searchResults"></div>
        <div class="search-foot">
          <span><kbd>↑</kbd><kbd>↓</kbd> 选择</span>
          <span><kbd>Enter</kbd> 打开</span>
          <span style="margin-left:auto">共 ${FLAT_INDEX.length} 个条目</span>
        </div>
      </div>`;
    document.body.appendChild(modal);
    modal.addEventListener("click", (e) => {
      if (e.target === modal) closeSearch();
    });
  }

  let searchState = { items: [], active: 0 };

  function highlight(text, terms) {
    let out = esc(text);
    terms.forEach((t) => {
      if (t.length < 1) return;
      const re = new RegExp("(" + t.replace(/[.*+?^${}()|[\]\\]/g, "\\$&") + ")", "gi");
      out = out.replace(re, "<mark>$1</mark>");
    });
    return out;
  }

  function renderSearch(q) {
    const host = $("#searchResults");
    const terms = norm(q).split(" ").filter(Boolean);
    if (!terms.length) {
      // 默认：展示主要页面
      const groups = NAV.map(
        (g) => `<div class="sr-group">${g.group}</div>` +
          g.items.map((it) => `<a class="sr-item" href="${it.file}">
            <div class="sr-t">${it.title}</div>
            <div class="sr-d">${it.desc}</div>
          </a>`).join("")
      ).join("");
      host.innerHTML = groups;
      searchState.items = [];
      return;
    }
    const results = [];
    FLAT_INDEX.forEach((entry) => {
      const page = pageById(entry.page);
      if (!page) return;
      const hay = norm(page.title + " " + entry.t + " " + entry.d + " " + page.desc);
      let score = 0;
      let all = true;
      terms.forEach((t) => {
        const inTitle = norm(entry.t).includes(t);
        const inPage = norm(page.title).includes(t);
        const inDesc = norm(entry.d).includes(t);
        if (!inTitle && !inPage && !inDesc) all = false;
        if (inTitle) score += 60;
        else if (inPage) score += 30;
        else if (inDesc) score += 10;
      });
      if (!all) return;
      score += Math.max(0, 20 - Math.abs(norm(entry.t).length - norm(q).length)) * 0.2;
      results.push({ ...entry, score, pageTitle: page.title, pageFile: page.file });
    });
    results.sort((a, b) => b.score - a.score);
    searchState.items = results.slice(0, 24);
    searchState.active = 0;
    if (!results.length) {
      host.innerHTML = `<div class="sr-empty">没有找到「${esc(q)}」。试试「终端」「笔记」「数据」或「快捷键」。</div>`;
      return;
    }
    let html = "";
    let lastPage = null;
    searchState.items.forEach((r, i) => {
      if (r.page !== lastPage) {
        html += `<div class="sr-group">${r.pageTitle}</div>`;
        lastPage = r.page;
      }
      html += `<a class="sr-item${i === 0 ? " on" : ""}" href="${r.pageFile}#${r.id}" data-i="${i}">
        <div class="sr-t">${highlight(r.t, terms)}</div>
        <div class="sr-d">${highlight(r.d, terms)}</div>
        <div class="sr-p">${r.pageFile} › ${r.id}</div>
      </a>`;
    });
    host.innerHTML = html;
  }

  function moveActive(delta) {
    const items = $$(".sr-item", $("#searchResults"));
    if (!items.length) return;
    searchState.active = (searchState.active + delta + items.length) % items.length;
    items.forEach((el, i) => el.classList.toggle("on", i === searchState.active));
    const cur = items[searchState.active];
    if (cur) cur.scrollIntoView({ block: "nearest" });
  }

  function openSearch() {
    const modal = $("#searchModal");
    if (!modal) return;
    modal.classList.add("open");
    const input = $("#searchInput");
    input.value = "";
    renderSearch("");
    setTimeout(() => input.focus(), 30);
  }
  function closeSearch() {
    const modal = $("#searchModal");
    if (modal) modal.classList.remove("open");
  }

  function initSearch() {
    const modal = $("#searchModal");
    if (!modal) return;
    const input = $("#searchInput");
    input.addEventListener("input", () => renderSearch(input.value));
    input.addEventListener("keydown", (e) => {
      if (e.key === "ArrowDown") {
        e.preventDefault();
        moveActive(1);
      } else if (e.key === "ArrowUp") {
        e.preventDefault();
        moveActive(-1);
      } else if (e.key === "Enter") {
        const items = $$(".sr-item", $("#searchResults"));
        const cur = items[searchState.active];
        if (cur && cur.getAttribute("href")) window.location.href = cur.getAttribute("href");
      }
    });
    document.addEventListener("keydown", (e) => {
      const isK = (e.key === "k" || e.key === "K") && (e.ctrlKey || e.metaKey);
      const slash = e.key === "/" && !/input|textarea/i.test(document.activeElement.tagName);
      if (isK || slash) {
        e.preventDefault();
        if (modal.classList.contains("open")) closeSearch();
        else openSearch();
      } else if (e.key === "Escape" && modal.classList.contains("open")) {
        closeSearch();
      }
    });
  }

  /* ---------- 首页搜索演示 ---------- */
  const DEMO = [
    { n: "ImageTool", py: "imagetool", ini: "it", alias: "修图 image", tags: "图像", path: "D:/Tools/A-01-图像处理/ImageTool", note: "批量裁剪、格式转换" },
    { n: "截图工具", py: "jietugongju", ini: "jtgj", alias: "snip", tags: "常用", path: "D:/Tools/A-01-图像处理/Snip", note: "区域截图与标注" },
    { n: "VideoTool", py: "videotool", ini: "vt", alias: "视频压缩", tags: "视频", path: "D:/Tools/B-02-视频处理/VideoTool", note: "转码与抽帧" },
    { n: "code-server", py: "codeserver", ini: "csc", alias: "浏览器 IDE", tags: "开发", path: "D:/Tools/C-01-开发/code-server", note: "远程开发环境" },
    { n: "端口扫描", py: "duankousaomiao", ini: "dksm", alias: "portscan", tags: "网络", path: "D:/Tools/C-02-网络/PortScan", note: "TCP 连通性检查" },
    { n: "Markdown 编辑器", py: "markdownbianjiqi", ini: "md", alias: "typora", tags: "写作", path: "D:/Tools/D-01-写作/Typora", note: "笔记与长文排版" },
    { n: "批量重命名", py: "piliangchongmingming", ini: "plcm", alias: "rename", tags: "脚本", path: "D:/Tools/E-01-脚本/rename", note: "按规则批量改名" },
    { n: "数据库客户端", py: "shujukukeduan", ini: "sjkkh", alias: "db client", tags: "开发", path: "D:/Tools/C-01-开发/DBClient", note: "MySQL 与 PostgreSQL" }
  ];

  function demoScore(item, q) {
    const terms = norm(q).split(" ").filter(Boolean);
    if (!terms.length) return 0;
    const name = norm(item.n);
    let total = 0;
    for (const t of terms) {
      let s = 0;
      if (name === t) s = 1000;
      else if (name.startsWith(t)) s = 850;
      else if (item.ini.includes(t) || name.split(/[\s\-_.]+/).some((w) => w.startsWith(t))) s = 700;
      else if (name.includes(t)) s = 550;
      else if (item.py === t) s = 500;
      else if (item.py.includes(t)) s = 480;
      else if (norm(item.alias + " " + item.tags).includes(t)) s = 400;
      else if (item.path.toLowerCase().includes(t)) s = 200;
      else if (norm(item.note).includes(t)) s = 100;
      if (!s) {
        // 长词容错：允许一处编辑错误
        if (t.length >= 4 && name.length >= t.length - 1) {
          const dist = editWithin(name, t);
          if (dist <= 1) s = 300;
        }
      }
      if (!s) return 0;
      total += s;
    }
    return total;
  }

  function editWithin(str, t) {
    // 简化编辑距离：只比较滑动窗口，避免长串误判
    for (let i = 0; i < str.length; i++) {
      const sub = str.substr(i, t.length);
      if (Math.abs(sub.length - t.length) > 1) continue;
      if (lev(sub, t) <= 1) return 1;
    }
    return 2;
  }
  function lev(a, b) {
    const m = a.length, n = b.length;
    let prev = Array.from({ length: n + 1 }, (_, i) => i);
    for (let i = 1; i <= m; i++) {
      const cur = [i];
      for (let j = 1; j <= n; j++) {
        cur[j] = Math.min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (a[i - 1] === b[j - 1] ? 0 : 1));
      }
      prev = cur;
    }
    return prev[n];
  }

  function initDemo() {
    const input = $("#demoInput");
    const list = $("#demoList");
    const foot = $("#demoFoot");
    if (!input || !list) return;
    const termsOf = (q) => norm(q).split(" ").filter(Boolean);
    const render = () => {
      const q = input.value;
      const terms = termsOf(q);
      let rows = DEMO.map((d) => ({ ...d, s: demoScore(d, q) })).filter((d) => (terms.length ? d.s > 0 : true));
      if (terms.length) rows.sort((a, b) => b.s - a.s || a.n.localeCompare(b.n));
      rows = rows.slice(0, 6);
      if (!rows.length) {
        list.innerHTML = `<div class="demo-empty">没有匹配。试试「jt」「视频」「port」或「数据库」。</div>`;
      } else {
        list.innerHTML = rows
          .map(
            (d) => `<div class="demo-item">
              <span class="tile ${d.tile || ""}">${esc(d.n.slice(0, 1).toUpperCase())}</span>
              <div>
                <div class="nm">${terms.length ? highlight(d.n, terms) : esc(d.n)}</div>
                <div class="mt">${esc(d.path)}</div>
              </div>
              <span class="score">${terms.length ? d.s : "—"}</span>
            </div>`
          )
          .join("");
      }
      if (foot) {
        foot.textContent = terms.length
          ? `${rows.length} 条结果 · 按文档中的评分规则实时计算`
          : "示例语料 · 输入名称、拼音首字母、别名或标签试试";
      }
    };
    input.addEventListener("input", render);
    render();
  }

  /* ---------- 移动端：导航后关闭抽屉 ---------- */
  function initDrawerClose() {
    $$(".nav-link").forEach((a) =>
      a.addEventListener("click", () => document.body.classList.remove("drawer-open"))
    );
  }

  /* ---------- 启动 ---------- */
  function init() {
    initTheme();
    renderTopbar();
    renderSidebar();
    renderFooter();
    renderPager();
    initToc();
    initProgress();
    initCopy();
    initTabs();
    buildModal();
    initSearch();
    initDemo();
    initDrawerClose();
  }

  if (document.readyState === "loading") document.addEventListener("DOMContentLoaded", init);
  else init();
})();
