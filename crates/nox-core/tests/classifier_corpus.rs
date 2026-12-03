//! Classifier golden tests: every tests/corpus/**/*.txt classified as in its .expected.json. 100%. (Phase 2.)
//! Integration test reads files; `nox-core` itself stays I/O-free (check_deps scans src/ only).

use nox_core::classify::{classify, ClassifyInput};
use std::path::Path;

fn lang_for(dir: &str) -> &'static str {
    match dir {
        "python" => "python",
        "rust" => "rust",
        "js" => "javascript",
        "java" => "java",
        "c" => "c",
        "cpp" => "cpp",
        _ => "other",
    }
}

#[test]
fn corpus_100_percent() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/corpus");
    let mut total = 0usize;
    let mut wrong = 0usize;
    let mut misses = Vec::new();

    let mut langs: Vec<_> = std::fs::read_dir(&root)
        .unwrap()
        .map(|e| e.unwrap().path())
        .collect();
    langs.sort();
    for lang_dir in langs {
        if !lang_dir.is_dir() {
            continue;
        }
        let lang = lang_for(lang_dir.file_name().unwrap().to_str().unwrap());
        let mut txts: Vec<_> = std::fs::read_dir(&lang_dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .filter(|p| p.extension().map(|e| e == "txt").unwrap_or(false))
            .collect();
        txts.sort();
        for txt in txts {
            let output = std::fs::read_to_string(&txt).unwrap();
            let exp_path = txt.with_extension("expected.json");
            let exp: serde_json::Value =
                serde_json::from_str(&std::fs::read_to_string(&exp_path).unwrap()).unwrap();
            let expected = exp["class"].as_str().unwrap().to_string();

            let got = classify(&ClassifyInput {
                output,
                language: Some(lang.into()),
                ..Default::default()
            });
            total += 1;
            if nox_core::classify::class_name(got.class) != expected {
                wrong += 1;
                misses.push(format!(
                    "{} :: {} -> {} (expected {})",
                    lang,
                    txt.file_name().unwrap().to_str().unwrap(),
                    nox_core::classify::class_name(got.class),
                    expected
                ));
            }
        }
    }

    eprintln!("classifier corpus: {total} total, {wrong} wrong");
    for m in &misses {
        eprintln!("  {m}");
    }
    assert_eq!(
        wrong,
        0,
        "classifier must be 100% on corpus; {} misses:\n{}",
        misses.len(),
        misses.join("\n")
    );
    assert!(total >= 8 * 5, "need >=8 per language");
}
