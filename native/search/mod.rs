//! Search engine: `core` is pure, `rank` adapts catalog entries to it.

mod core;

// Re-exported for the command palette and the search panel.
pub use core::{Doc, Hit, Query, parse, rank_docs};

use crate::catalog::Entry;

/// Rank a catalog slice for a plain-text query. Parsing happens once per call;
/// callers should parse the query themselves when they need it for more than
/// one catalog.
pub fn rank(entries: &[Entry], query: &Query, limit: usize) -> Vec<Hit> {
    let docs: Vec<Doc<'_>> = entries.iter().map(entry_doc).collect();
    rank_docs(&docs, query, limit)
}

pub(crate) fn entry_doc(entry: &Entry) -> Doc<'_> {
    let fields = entry.search_fields();
    Doc {
        name: fields.name,
        phonetic: fields.phonetic,
        initials: fields.initials,
        aliases_and_tags: fields.aliases_and_tags,
        note: fields.note,
        context: fields.context,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalog::Kind;
    use std::path::PathBuf;

    fn entry(name: &str) -> Entry {
        let path = PathBuf::from(format!("D:/tools/{name}.exe"));
        let mut entry = Entry::restore(
            path,
            name.to_string(),
            0,
            "Test".to_string(),
            false,
            Some(1024),
            None,
            vec![Kind::Exe],
            None,
            String::new(),
            String::new(),
            "tool",
        );
        entry.reindex("Test");
        entry
    }

    #[test]
    fn adapter_scores_names_and_aliases() {
        let mut entries = vec![entry("alpha")];
        entries[0].metadata.aliases = vec!["启动器".to_string()];
        entries[0].reindex("Test");
        let query = parse("启动器");
        let hits = rank(&entries, &query, 10);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].score, 400);
    }

    #[test]
    fn adapter_keeps_all_terms_on_one_entry() {
        let entries = vec![entry("alpha"), entry("beta")];
        let query = parse("alpha beta");
        assert!(rank(&entries, &query, 10).is_empty());
    }
}
