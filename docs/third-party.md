# 第三方组件

SuperBay 以 MIT 许可发布。下表列出直接依赖与打包工具，完整版本以 `Cargo.lock` 为准。

| 组件 | 用途 | 许可 |
| --- | --- | --- |
| [GPUI](https://github.com/zed-industries/zed/tree/main/crates/gpui) | 界面渲染与事件 | Apache-2.0 |
| [gpui-component](https://github.com/longbridge/gpui-component) | 基础控件 | Apache-2.0 |
| [rusqlite](https://github.com/rusqlite/rusqlite) | SQLite 访问（bundled） | MIT |
| [ureq](https://github.com/algesten/ureq) | 更新检查与下载 | MIT OR Apache-2.0 |
| [sha2](https://github.com/RustCrypto/hashes) | SHA-256 校验 | MIT OR Apache-2.0 |
| [serde](https://serde.rs) / [serde_json](https://github.com/serde-rs/json) | 配置与发布信息解析 | MIT OR Apache-2.0 |
| [base64](https://github.com/marshallpierce/rust-base64) | 编码更新脚本 | MIT OR Apache-2.0 |
| [anyhow](https://github.com/dtolnay/anyhow) | 错误上下文 | MIT OR Apache-2.0 |
| [tempfile](https://github.com/Stebalien/tempfile) | 临时目录 | MIT OR Apache-2.0 |
| [notify](https://github.com/notify-rs/notify) | 文件变化监听 | CC0-1.0 |
| [pinyin](https://github.com/mozillazg/rust-pinyin) | 拼音搜索 | MIT |
| [windows](https://github.com/microsoft/windows-rs) | Win32 调用 | MIT OR Apache-2.0 |
| [image](https://github.com/image-rs/image) | 图片预览解码 | MIT OR Apache-2.0 |
| [zip](https://github.com/zip-rs/zip2) | 压缩包预览 | MIT |
| [quick-xml](https://github.com/tafia/quick-xml) | Office 文档解析 | MIT |
| [criterion](https://github.com/bheisler/criterion.rs) | 搜索排序基准（仅开发） | Apache-2.0 OR MIT |
| [Inno Setup](https://jrsoftware.org/isinfo.php) | 安装包（仅构建期） | Inno Setup License |

## 借鉴与代码来源

发布流水线、更新器结构与安装包组织参考了 [Arke](https://github.com/Koimsurai/Arke) 的公开做法。Arke 使用 AGPL-3.0，SuperBay 为 MIT：只借鉴流程与接口设计，没有复制其代码。若后续需要直接复用其代码，必须先处理许可证兼容问题。

## 更新第三方依赖

```powershell
cargo update
cargo test --locked
```

升级 GPUI 相关依赖时保持 `=` 精确版本，避免上游破坏性改动直接影响界面。新增依赖前先确认许可证与 MIT 兼容，并更新本文件。
