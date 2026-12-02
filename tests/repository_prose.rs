use godd_unslop::{format_prose, repository_skill};
use serde_json::Value;
use std::{fs, path::Path, process::Command};

#[test]
fn repository_prose_matches_the_local_formatter() {
    let root = Path::new(env!("CARGO_MANIFEST_DIR"));
    if !root.join(".git").exists() {
        // Source archives have no index. This test runs in a Git checkout.
        return;
    }

    let needs_install = repository_skill::check(root)
        .unwrap_or_else(|error| panic!("Could not check the GoDD Unslop instructions: {error}"));
    assert!(
        needs_install.is_empty(),
        "Run godd-unslop install-repo to restore the project instructions: {needs_install:?}"
    );

    let mut git = Command::new("git");
    git.current_dir(root)
        .env_remove("GIT_DIR")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_WORK_TREE")
        .args(["ls-files", "--stage", "-z", "--", "*.md", "*.txt", "*.json"]);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        git.creation_flags(0x0800_0000);
    }
    let listing = git
        .output()
        .expect("Git is needed to list the repository's files");
    assert!(
        listing.status.success(),
        "git ls-files failed: {}",
        String::from_utf8_lossy(&listing.stderr)
    );
    let listing = String::from_utf8(listing.stdout).expect("Repository paths must be UTF-8");
    let mut checked = 0;
    let mut findings = Vec::new();
    for entry in listing.split_terminator('\0') {
        let (index, path) = entry.split_once('\t').expect("Expected a Git index entry");
        if !index.starts_with("100") {
            continue;
        }

        // This is the exact input for the first CLI example.
        if path == "docs/guide-examples/article.txt" {
            continue;
        }
        let text = fs::read_to_string(root.join(path))
            .unwrap_or_else(|error| panic!("Cannot read {path} as UTF-8: {error}"));
        checked += 1;
        if path.ends_with(".json") {
            let document: Value = serde_json::from_str(&text)
                .unwrap_or_else(|error| panic!("Cannot read {path} as JSON: {error}"));
            check_json(&document, path, &mut findings);
        } else {
            check_text(&text, path, &mut findings);
        }
    }

    assert!(checked > 0, "No repository prose files found");
    assert!(
        findings.is_empty(),
        "GoDD Unslop can format prose in these files or JSON fields:\n{}",
        findings.join("\n")
    );
}

fn check_json(value: &Value, location: &str, findings: &mut Vec<String>) {
    match value {
        Value::String(text) if !is_original_example(location) => {
            check_text(text, location, findings);
        }
        Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                check_json(item, &format!("{location}/{index}"), findings);
            }
        }
        Value::Object(fields) => {
            for (key, item) in fields {
                check_json(item, &format!("{location}/{key}"), findings);
            }
        }
        _ => {}
    }
}

// Preserve the literal inputs used to demonstrate findings and layout changes.
fn is_original_example(location: &str) -> bool {
    let Some(sample) = location.strip_prefix("docs/guide-examples/") else {
        return false;
    };
    matches!(
        sample,
        "plan-request.json/text" | "rewrite-request.json/text" | "style-review-request.json/text"
    ) || ((sample.starts_with("learn-request.json/examples/")
        || sample.starts_with("style-review-request.json/profile/rules/"))
        && sample.ends_with("/before"))
}

fn check_text(text: &str, location: &str, findings: &mut Vec<String>) {
    let formatted = format_prose(text)
        .unwrap_or_else(|error| panic!("GoDD Unslop could not format {location}: {error}"));
    if formatted != text {
        findings.push(location.to_owned());
    }
}
