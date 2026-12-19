// 文档站静态校验：内部链接、跨页锚点、NAV/INDEX 一致性、标签平衡、离线可用性。
// 用法：node .github/scripts/check-docs.mjs
import fs from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";

const root = path.resolve(fileURLToPath(new URL("../../superbay", import.meta.url)));
const files = fs.readdirSync(root).filter((f) => f.endsWith(".html"));
const html = Object.fromEntries(files.map((f) => [f, fs.readFileSync(path.join(root, f), "utf8")]));
const problems = [];

const ids = {};
for (const [f, src] of Object.entries(html)) {
  ids[f] = new Set([...src.matchAll(/\sid="([^"]+)"/g)].map((m) => m[1]));
}

// 1. 内部链接与锚点
for (const [f, src] of Object.entries(html)) {
  for (const m of src.matchAll(/href="([^"]+)"/g)) {
    const href = m[1];
    if (/^(https?:|mailto:)/.test(href)) continue;
    if (href.startsWith("#")) {
      if (href.length > 1 && !ids[f].has(href.slice(1))) problems.push(`${f}: 同页锚点不存在 ${href}`);
      continue;
    }
    const [filePart, hash] = href.split("#");
    if (!html[filePart]) {
      if (!fs.existsSync(path.join(root, filePart))) problems.push(`${f}: 链接目标不存在 ${href}`);
      continue;
    }
    if (hash && !ids[filePart].has(hash)) problems.push(`${f}: 跨页锚点不存在 ${href}`);
  }
}

// 2. NAV 与 INDEX
const js = fs.readFileSync(path.join(root, "assets/site.js"), "utf8");
const navFiles = [...js.matchAll(/file: "([^"]+)"/g)].map((m) => m[1]);
for (const f of navFiles) if (!html[f]) problems.push(`NAV 指向不存在的页面 ${f}`);
for (const f of files) if (!navFiles.includes(f)) problems.push(`页面未出现在 NAV 中 ${f}`);

const indexSrc = js.slice(js.indexOf("const INDEX = {"), js.indexOf("INDEX.index = INDEX.index || [];"));
let current = null;
let entries = 0;
for (const line of indexSrc.split("\n")) {
  const page = line.match(/^    ([a-z]+): \[$/);
  if (page) { current = page[1]; continue; }
  const id = line.match(/id: "([^"]+)"/);
  if (!id || !current) continue;
  entries++;
  const file = `${current}.html`;
  if (!html[file]) problems.push(`INDEX 页面不存在 ${current}`);
  else if (!ids[file].has(id[1])) problems.push(`INDEX[${current}] 锚点不存在 ${id[1]}`);
}

// 3. 标签平衡
for (const [f, src] of Object.entries(html)) {
  for (const t of ["div", "section", "details", "table", "ul", "ol", "nav", "aside", "main", "pre", "p"]) {
    const open = (src.match(new RegExp(`<${t}[\\s>]`, "g")) || []).length;
    const close = (src.match(new RegExp(`</${t}>`, "g")) || []).length;
    if (open !== close) problems.push(`${f}: <${t}> 开 ${open} / 闭 ${close}`);
  }
}

// 4. 必备结构与离线约束
for (const [f, src] of Object.entries(html)) {
  for (const need of ['id="topbar"', 'id="sidebar"', 'id="footer"', "assets/site.js", 'data-page="', "<title>"]) {
    if (!src.includes(need)) problems.push(`${f}: 缺少 ${need}`);
  }
  if (/<meta name="viewport"/.test(src) === false) problems.push(`${f}: 缺少 viewport`);
  // 只拦截会被加载的外部资源（脚本、样式、图片、字体），站外普通链接不算
  for (const m of src.matchAll(/<(?:script|img|iframe|link)[^>]*?(?:src|href)="(https?:\/\/[^"]+)"/g)) {
    problems.push(`${f}: 引用了外部资源 ${m[1]}`);
  }
}

const css = fs.readFileSync(path.join(root, "assets/style.css"), "utf8");
for (const m of css.matchAll(/url\(\s*['"]?(https?:\/\/[^)'"]+)/g)) {
  problems.push(`style.css: 引用了外部资源 ${m[1]}`);
}

console.log(`页面 ${files.length} 个 · NAV ${new Set(navFiles).size} 个 · INDEX ${entries} 条`);
if (problems.length) {
  console.error(`发现 ${problems.length} 个问题：\n` + problems.join("\n"));
  process.exit(1);
}
console.log("校验通过");
