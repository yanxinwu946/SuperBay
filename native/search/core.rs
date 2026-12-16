//! Pure text search for the launcher.
//!
//! There is deliberately no query language: the whole input is split on
//! whitespace and every word must match the same entry. The module stays free
//! of `crate::` imports so `benches/search_rank.rs` can include it directly.

use unicode_normalization::UnicodeNormalization;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Query {
    pub raw: String,
    pub terms: Vec<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Hit {
    pub entry: usize,
    pub score: u32,
}

/// Borrowed searchable projection of one catalog entry. Strings are already
/// NFKC-normalized and lowercased by `catalog::SearchRecord`.
#[derive(Clone, Copy, Debug)]
pub struct Doc<'a> {
    pub name: &'a str,
    pub phonetic: &'a str,
    pub initials: &'a str,
    pub aliases_and_tags: &'a str,
    pub note: &'a str,
    pub context: &'a str,
}

pub fn normalize(value: &str) -> String {
    value.nfkc().flat_map(char::to_lowercase).collect()
}

/// Split the input on whitespace. No prefixes, quotes, filters or exclusion
/// operators are recognized; punctuation is kept as part of the word.
pub fn parse(input: &str) -> Query {
    Query {
        raw: input.to_string(),
        terms: input
            .split_whitespace()
            .map(normalize)
            .filter(|term| !term.is_empty())
            .collect(),
    }
}

pub fn score_doc(doc: &Doc<'_>, query: &Query) -> Option<u32> {
    if query.terms.is_empty() {
        return Some(0);
    }
    let mut total = 0;
    for term in &query.terms {
        total += term_score(doc, term)?;
    }
    Some(total)
}

pub fn rank_docs(docs: &[Doc<'_>], query: &Query, limit: usize) -> Vec<Hit> {
    if query.terms.is_empty() {
        let take = if limit == 0 {
            docs.len()
        } else {
            limit.min(docs.len())
        };
        return (0..take).map(|entry| Hit { entry, score: 0 }).collect();
    }
    let mut hits: Vec<Hit> = docs
        .iter()
        .enumerate()
        .filter_map(|(entry, doc)| score_doc(doc, query).map(|score| Hit { entry, score }))
        .collect();
    hits.sort_by(|left, right| {
        right
            .score
            .cmp(&left.score)
            .then_with(|| docs[left.entry].name.cmp(docs[right.entry].name))
            .then_with(|| docs[left.entry].context.cmp(docs[right.entry].context))
    });
    if limit > 0 {
        hits.truncate(limit);
    }
    hits
}

fn term_score(doc: &Doc<'_>, term: &str) -> Option<u32> {
    if term.is_empty() {
        return None;
    }
    if doc.name == term {
        return Some(1000);
    }
    if doc.name.starts_with(term) {
        return Some(850);
    }
    if doc.initials == term
        || doc
            .name
            .split(|ch: char| !ch.is_ascii_alphanumeric())
            .any(|word| !word.is_empty() && word == term)
    {
        return Some(700);
    }
    if doc.name.contains(term) {
        return Some(550);
    }
    if doc.phonetic == term {
        return Some(500);
    }
    if doc.phonetic.contains(term) {
        return Some(480);
    }
    if doc.aliases_and_tags.contains(term) {
        return Some(400);
    }
    if fuzzy_match(doc, term) {
        return Some(300);
    }
    if doc.context.contains(term) {
        return Some(200);
    }
    if doc.note.contains(term) {
        return Some(100);
    }
    None
}

fn fuzzy_match(doc: &Doc<'_>, term: &str) -> bool {
    if term.chars().count() < 4 {
        return false;
    }
    if within_one_edit(term, doc.name) {
        return true;
    }
    doc.name
        .split(|ch: char| !ch.is_alphanumeric())
        .filter(|word| word.chars().count() >= 3)
        .any(|word| within_one_edit(term, word))
}

/// True when one insertion, deletion, substitution or adjacent transposition
/// turns `a` into `b`. Iterator-based so the hot path allocates nothing for the
/// common "far from a match" case.
fn within_one_edit(a: &str, b: &str) -> bool {
    let a_len = a.chars().count();
    let b_len = b.chars().count();
    if a_len.abs_diff(b_len) > 1 {
        return false;
    }
    if a_len == b_len {
        let mut first: Option<(usize, char, char)> = None;
        let mut second: Option<(usize, char, char)> = None;
        for (index, (left, right)) in a.chars().zip(b.chars()).enumerate() {
            if left == right {
                continue;
            }
            if first.is_none() {
                first = Some((index, left, right));
            } else if second.is_none() {
                second = Some((index, left, right));
            } else {
                return false;
            }
        }
        return match (first, second) {
            (None, _) => true,
            (Some(_), None) => true,
            (
                Some((first_index, first_left, first_right)),
                Some((second_index, second_left, second_right)),
            ) => {
                second_index == first_index + 1
                    && first_left == second_right
                    && first_right == second_left
            }
        };
    }
    let (shorter, longer) = if a_len < b_len { (a, b) } else { (b, a) };
    let mut shorter = shorter.chars();
    let mut expected = shorter.next();
    let mut skipped = false;
    for ch in longer.chars() {
        if expected == Some(ch) {
            expected = shorter.next();
        } else if skipped {
            return false;
        } else {
            skipped = true;
        }
    }
    expected.is_none()
}

#[cfg(test)]
#[allow(dead_code)]
mod tests {
    use super::*;

    fn doc<'a>(name: &'a str) -> Doc<'a> {
        Doc {
            name,
            phonetic: "",
            initials: "",
            aliases_and_tags: "",
            note: "",
            context: "",
        }
    }

    #[test]
    fn parses_plain_terms_and_keeps_raw_input() {
        let query = parse("  Visual   Studio  ");
        assert_eq!(query.raw, "  Visual   Studio  ");
        assert_eq!(query.terms, ["visual", "studio"]);
    }

    #[test]
    fn chinese_terms_and_wide_spaces_are_normalized() {
        let query = parse("图像　处理");
        assert_eq!(query.terms, ["图像", "处理"]);
    }

    #[test]
    fn fullwidth_latin_folds_to_ascii() {
        let query = parse("ＶＳＣＯＤＥ");
        assert_eq!(query.terms, ["vscode"]);
    }

    #[test]
    fn colons_are_plain_text_not_filters() {
        let query = parse("tag:图像");
        assert_eq!(query.terms, ["tag:图像"]);
    }

    #[test]
    fn empty_query_matches_everything_in_input_order() {
        let query = parse("   ");
        let docs = [doc("beta"), doc("alpha")];
        let hits = rank_docs(&docs, &query, 0);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].entry, 0);
    }

    #[test]
    fn exact_prefix_and_contains_are_ordered() {
        let query = parse("report");
        let exact = doc("report");
        let prefix = doc("report-generator");
        let contains = doc("weekly-report");
        let exact_score = score_doc(&exact, &query).unwrap();
        let prefix_score = score_doc(&prefix, &query).unwrap();
        let contains_score = score_doc(&contains, &query).unwrap();
        assert!(exact_score > prefix_score);
        assert!(prefix_score > contains_score);
    }

    #[test]
    fn initials_and_word_starts_score_below_prefix() {
        let query = parse("csc");
        let mut target = doc("code-server-client");
        target.initials = "csc";
        let hit = score_doc(&target, &query).unwrap();
        assert_eq!(hit, 700);
    }

    #[test]
    fn pinyin_matches_full_and_partial() {
        let query = parse("zhushou");
        let mut target = doc("图像助手");
        target.phonetic = "tuxiangzhushou";
        let hit = score_doc(&target, &query).unwrap();
        assert_eq!(hit, 480);
    }

    #[test]
    fn aliases_and_tags_are_matched() {
        let query = parse("启动器");
        let mut target = doc("launcher");
        target.aliases_and_tags = "启动器 工具";
        let hit = score_doc(&target, &query).unwrap();
        assert_eq!(hit, 400);
    }

    #[test]
    fn note_and_context_are_lower_priority() {
        let query = parse("deploy");
        let mut context = doc("alpha");
        context.context = "deploy/alpha";
        let mut note = doc("alpha");
        note.note = "deploy helper";
        let context_score = score_doc(&context, &query).unwrap();
        let note_score = score_doc(&note, &query).unwrap();
        assert!(context_score > note_score);
    }

    #[test]
    fn fuzzy_tolerates_one_typo_for_long_terms() {
        let query = parse("generater");
        let target = doc("generator");
        let hit = score_doc(&target, &query).unwrap();
        assert_eq!(hit, 300);
    }

    #[test]
    fn short_terms_do_not_fuzzy_match() {
        let query = parse("pth");
        let target = doc("python");
        assert!(score_doc(&target, &query).is_none());
    }

    #[test]
    fn all_terms_must_match_the_same_entry() {
        let query = parse("weekly report");
        let mut target = doc("weekly-report");
        target.aliases_and_tags = "report";
        assert!(score_doc(&target, &query).is_some());
        assert!(score_doc(&doc("weekly"), &query).is_none());
    }

    #[test]
    fn ranking_is_stable_and_respects_limit() {
        let query = parse("tool");
        let docs = [doc("tool-b"), doc("tool-a"), doc("tool-c")];
        let first = rank_docs(&docs, &query, 2);
        let second = rank_docs(&docs, &query, 2);
        assert_eq!(first.len(), 2);
        assert_eq!(first[0].entry, 1);
        assert_eq!(first[1].entry, 0);
        assert_eq!(
            first.iter().map(|hit| hit.entry).collect::<Vec<_>>(),
            second.iter().map(|hit| hit.entry).collect::<Vec<_>>()
        );
    }

    #[test]
    fn transposition_and_insertion_count_as_one_edit() {
        assert!(within_one_edit("formta", "format"));
        assert!(within_one_edit("format", "formats"));
        assert!(!within_one_edit("format", "farmatx"));
    }
}
