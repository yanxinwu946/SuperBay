//! Standalone benchmark for the pure ranking core. It includes `core.rs`
//! directly so criterion does not have to build GPUI or any UI module.

use criterion::{Criterion, black_box, criterion_group, criterion_main};

#[path = "../native/search/core.rs"]
mod core;

use core::{Doc, parse, rank_docs};

struct Owned {
    name: String,
    phonetic: String,
    initials: String,
    aliases: String,
    note: String,
    context: String,
}

fn corpus(count: usize) -> Vec<Owned> {
    (0..count)
        .map(|index| {
            let name = format!("tool-{index:05}");
            Owned {
                name: name.clone(),
                phonetic: name.clone(),
                initials: if index % 7 == 0 {
                    "tx".to_string()
                } else {
                    "t".to_string()
                },
                aliases: if index % 11 == 0 {
                    "启动 工具".to_string()
                } else {
                    String::new()
                },
                note: if index % 17 == 0 {
                    "deploy helper for reports".to_string()
                } else {
                    String::new()
                },
                context: format!("d:/tools/{name}"),
            }
        })
        .collect()
}

fn docs<'a>(owned: &'a [Owned]) -> Vec<Doc<'a>> {
    owned
        .iter()
        .map(|item| Doc {
            name: &item.name,
            phonetic: &item.phonetic,
            initials: &item.initials,
            aliases_and_tags: &item.aliases,
            note: &item.note,
            context: &item.context,
        })
        .collect()
}

fn search(c: &mut Criterion) {
    let owned = corpus(10_000);
    let docs = docs(&owned);
    let exact = parse("tool-0042");
    let fuzzy = parse("tool-0043x");
    let multi = parse("tool 0042");

    c.bench_function("rank_10k_exact", |b| {
        b.iter(|| rank_docs(black_box(&docs), black_box(&exact), 500))
    });
    c.bench_function("rank_10k_fuzzy", |b| {
        b.iter(|| rank_docs(black_box(&docs), black_box(&fuzzy), 500))
    });
    c.bench_function("rank_10k_two_terms", |b| {
        b.iter(|| rank_docs(black_box(&docs), black_box(&multi), 500))
    });
    c.bench_function("parse_query", |b| {
        b.iter(|| parse(black_box("图像 处理 工具")))
    });
}

criterion_group!(benches, search);
criterion_main!(benches);
