use std::path::Path;

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd)]
pub enum Format {
    Folder,
    Document,
    Image,
    Media,
    Archive,
    Other,
}

impl Format {
    pub fn from_path(path: &Path, directory: bool) -> Self {
        if directory {
            return Self::Folder;
        }
        match extension(path).as_str() {
            "pdf" | "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "odt" | "ods" | "odp"
            | "rtf" | "epub" => Self::Document,
            "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "ico" | "svg" | "tif" | "tiff"
            | "avif" | "heic" => Self::Image,
            "mp4" | "mkv" | "mov" | "avi" | "webm" | "mp3" | "flac" | "wav" | "ogg" | "m4a" => {
                Self::Media
            }
            "zip" | "7z" | "rar" | "tar" | "gz" | "xz" | "zst" | "bz2" => Self::Archive,
            _ if plain_text(path) => Self::Document,
            _ => Self::Other,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Folder => "文件夹",
            Self::Document => "文档",
            Self::Image => "图片",
            Self::Media => "音视频",
            Self::Archive => "压缩包",
            Self::Other => "其他文件",
        }
    }
}

pub fn extension(path: &Path) -> String {
    path.extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}

pub fn plain_text(path: &Path) -> bool {
    matches!(
        extension(path).as_str(),
        "md" | "markdown"
            | "txt"
            | "log"
            | "csv"
            | "tsv"
            | "json"
            | "xml"
            | "yaml"
            | "yml"
            | "toml"
            | "ini"
            | "cfg"
            | "conf"
            | "rs"
            | "py"
            | "js"
            | "ts"
            | "go"
            | "java"
            | "cs"
            | "sh"
            | "cmd"
            | "bat"
            | "ps1"
            | "sql"
            | "html"
            | "css"
    )
}

pub fn size_label(size: u64) -> String {
    for (unit, bytes) in [
        ("GiB", 1024u64.pow(3)),
        ("MiB", 1024u64.pow(2)),
        ("KiB", 1024),
    ] {
        if size >= bytes {
            return format!("{:.1} {unit}", size as f64 / bytes as f64);
        }
    }
    format!("{size} B")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_are_inferred_from_extension() {
        assert_eq!(
            Format::from_path(Path::new("photo.PNG"), false),
            Format::Image
        );
        assert_eq!(
            Format::from_path(Path::new("report.docx"), false),
            Format::Document
        );
    }
}
