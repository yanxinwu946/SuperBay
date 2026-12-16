# 界面层约定

界面的形状由 `native/view/design/` 提供，页面只负责内容。目标是把设置页、工作台和对话框收敛到同一套卡片、行与颜色角色，避免各自长出相似但细节不同的样式。

## 结构

| 位置 | 职责 |
| --- | --- |
| `design.rs` | 颜色角色 `Tone`、圆角常量、卡片头 `section_head` |
| `design/components.rs` | `card`、`row`、`rows`、`switch_row`、`segments`、`notice` |
| `view/icons.rs` | 图标枚举与渲染，不直接写 SVG |

## 规则

- 颜色只从 `Tone` 取：`ink` 正文、`muted` 次要文字、`line` 分隔线、`surface` 卡片底、`inset` 分段轨道、`selection` 强调底、`accent` 强调前景。
- 卡片、设置行、开关行、分段控制器一律用上面的组件；页面里不再复制 `rounded + border + bg` 的组合。
- 页面需要新形状时，先在 `components.rs` 加一个带语义名字的组件或变体，再在页面使用；不要先在页面写一份再复制。
- 间距按 4 的倍数；卡片圆角用 `RADIUS_LG`，控件与提示块用 10px。
- 文案直接传入组件，不在组件内部拼业务句子。

## 现状

设计层本身已经可用，但页面接入尚未完成：

- 设置页已全部改用这一层。
- 条目预览只用了 `Tone` 和 `RADIUS_LG`。
- 工作台仍使用本地 `Palette`（硬编码色值）与 `icon_tile`、`keycap` 等 helper。
- 引导页仍有本地 `guide_card`；对话框与 Scoop 工作台仍是各自样式。

后续按「引导页 → 对话框 → 工作台 → Scoop」逐页迁移，保持现有视觉不变，每步编译测试。迁移时先把重复形状提取成 `design` 组件，再替换页面。
