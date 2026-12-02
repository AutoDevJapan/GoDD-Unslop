use godd_unslop::repository_skill;
use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

const AGENTS: &str = "AGENTS.md";
const OVERRIDE: &str = "AGENTS.override.md";
const CLAUDE: &str = ".claude/rules/godd-unslop.md";
const CLAUDE_STARTUP: &str = ".claude/rules/godd-unslop-always-on.md";
const COPILOT: &str = ".github/copilot-instructions.md";
const END: &str = "<!-- godd-unslop:repository:end -->";

struct Sandbox(PathBuf);

impl Sandbox {
    fn new() -> Self {
        static NEXT: AtomicUsize = AtomicUsize::new(0);
        let temp = env::temp_dir().canonicalize().unwrap();
        loop {
            let id = NEXT.fetch_add(1, Ordering::Relaxed);
            let path = temp.join(format!("godd-unslop-repo-test-{}-{id}", std::process::id()));
            match fs::create_dir(&path) {
                Ok(()) => return Self(path),
                Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(error) => panic!("Could not create test directory: {error}"),
            }
        }
    }

    fn repo(&self) -> PathBuf {
        let root = self.0.join("repo");
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join(".git")).unwrap();
        root
    }
}

impl Drop for Sandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn paths(root: &Path, names: &[&str]) -> Vec<PathBuf> {
    names.iter().map(|name| root.join(name)).collect()
}

#[cfg(feature = "mcp")]
#[test]
fn cli_can_install_and_uninstall_the_project_instructions() {
    let sandbox = Sandbox::new();
    let root = sandbox.repo();
    let invoke = |directory: &Path, args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_godd-unslop"))
            .current_dir(directory)
            .args(args)
            .output()
            .unwrap()
    };
    let missing = invoke(&root, &["install-repo", "--check"]);
    assert_eq!(missing.status.code(), Some(1));
    let changes: serde_json::Value = serde_json::from_slice(&missing.stdout).unwrap();
    assert_eq!(changes["needs_changes"].as_array().unwrap().len(), 3);
    assert!(!root.join(AGENTS).exists());

    let install = invoke(&root, &["install-repo"]);
    assert!(install.status.success(), "{:?}", install.stderr);
    let changes: serde_json::Value = serde_json::from_slice(&install.stdout).unwrap();
    assert_eq!(changes["changed"].as_array().unwrap().len(), 3);
    assert!(fs::read_to_string(root.join(AGENTS)).unwrap().contains(END));

    let current = invoke(&root, &["install-repo", "--check"]);
    assert_eq!(current.status.code(), Some(0));
    fs::write(root.join(OVERRIDE), "Existing override").unwrap();
    let stale = invoke(&root, &["install-repo", "--check"]);
    assert_eq!(stale.status.code(), Some(1));
    let changes: serde_json::Value = serde_json::from_slice(&stale.stdout).unwrap();
    assert_eq!(changes["needs_changes"].as_array().unwrap().len(), 1);
    assert_eq!(
        fs::read_to_string(root.join(OVERRIDE)).unwrap(),
        "Existing override"
    );

    let invalid = invoke(&root, &["uninstall-repo", ".", "extra"]);
    assert_eq!(invalid.status.code(), Some(2));
    assert!(invalid.stdout.is_empty());
    assert!(root.join(AGENTS).exists());

    let uninstall = invoke(&sandbox.0, &["uninstall-repo", "repo"]);
    assert!(uninstall.status.success(), "{:?}", uninstall.stderr);
    let changes: serde_json::Value = serde_json::from_slice(&uninstall.stdout).unwrap();
    assert_eq!(changes["changed"].as_array().unwrap().len(), 3);
    assert!(!root.join(AGENTS).exists());
}

#[test]
fn preserves_a_tracked_symlink_in_a_checkout_without_symlinks() {
    let sandbox = Sandbox::new();
    let root = sandbox.repo();
    git(&root, &["init", "--quiet", "--template="]);
    git(&root, &["config", "core.symlinks", "false"]);
    fs::write(root.join(AGENTS), "existing-shared-rules.md").unwrap();
    let blob = git(&root, &["hash-object", "-w", AGENTS]);
    git(
        &root,
        &[
            "update-index",
            "--add",
            "--cacheinfo",
            &format!("120000,{},{AGENTS}", blob.trim()),
        ],
    );

    for result in [
        repository_skill::install(&root),
        repository_skill::uninstall(&root),
    ] {
        let error = result.unwrap_err().to_string();
        assert!(error.contains("AGENTS.md"), "{error}");
        assert!(error.contains("シンボリックリンク"), "{error}");
    }
    assert_eq!(
        fs::read_to_string(root.join(AGENTS)).unwrap(),
        "existing-shared-rules.md"
    );
    assert!(!root.join(CLAUDE).exists());
}

#[test]
fn installs_the_writing_guidance_in_each_project_file_and_uninstalls_it() {
    let sandbox = Sandbox::new();
    let root = sandbox.repo();
    let before = "プロジェクトの規則です。\n";
    fs::write(root.join(OVERRIDE), before).unwrap();
    let changed = paths(&root, &[AGENTS, OVERRIDE, CLAUDE, COPILOT]);

    assert_eq!(repository_skill::install(&root).unwrap(), changed);
    for path in &changed {
        let text = fs::read_to_string(path).unwrap();
        assert!(text.contains("## GoDD Unslop\n\n"));
        assert!(text.contains("原則として句点で改行"));
        assert!(text.contains("同じ行の方が読みやすければ続けます"));
        assert!(text.contains("補足は別の行に置き、※も使えます"));
        assert!(text.contains("行末のバックスラッシュ"));
        assert!(text.contains("意味を保って要約し、重複を省きます"));
        assert!(text.contains("原文や資料と照合し"));
        assert!(text.contains("`godd-unslop format`"));
        assert!(text.contains("docs/distribution/godd-unslop-SKILL.md"));
        assert_eq!(text.matches(END).count(), 1);
    }
    assert!(
        fs::read_to_string(root.join(OVERRIDE))
            .unwrap()
            .ends_with(before)
    );
    assert!(repository_skill::install(&root).unwrap().is_empty());

    assert_eq!(repository_skill::uninstall(&root).unwrap(), changed);
    assert_eq!(fs::read_to_string(root.join(OVERRIDE)).unwrap(), before);
    for path in paths(&root, &[AGENTS, CLAUDE, COPILOT]) {
        assert!(!path.exists());
    }
    assert!(repository_skill::uninstall(&root).unwrap().is_empty());
    assert!(!root.join(".godd-unslop-repository.lock").exists());
}

#[test]
fn preserves_bom_mixed_line_endings_no_final_newline_and_empty_files() {
    let sandbox = Sandbox::new();
    let root = sandbox.repo();
    fs::create_dir(root.join(".github")).unwrap();
    fs::create_dir_all(root.join(".claude/rules")).unwrap();
    let contents = [
        (AGENTS, "\u{feff}最初の規則\r\n次の規則\n最後の規則"),
        (OVERRIDE, ""),
        (CLAUDE, "# Existing rules"),
        (COPILOT, "\r\n\r\n"),
    ];
    for (name, text) in contents {
        fs::write(root.join(name), text).unwrap();
    }

    repository_skill::install(&root).unwrap();
    let agents = fs::read_to_string(root.join(AGENTS)).unwrap();
    assert!(agents.starts_with('\u{feff}'));
    let (managed, original) = agents.split_once(&format!("{END}\r\n")).unwrap();
    assert!(!managed.replace("\r\n", "").contains('\n'));
    assert_eq!(original, contents[0].1.trim_start_matches('\u{feff}'));
    assert!(repository_skill::install(&root).unwrap().is_empty());

    repository_skill::uninstall(&root).unwrap();
    for (name, text) in contents {
        assert_eq!(fs::read(root.join(name)).unwrap(), text.as_bytes());
    }
}

#[test]
fn keeps_front_matter_at_the_top_and_restores_its_original_bytes() {
    let sandbox = Sandbox::new();
    let root = sandbox.repo();
    fs::create_dir_all(root.join(".claude/rules")).unwrap();
    let agents = "\u{feff}---\r\ntitle: Rules\r\n---\r\n\r\n# Project rules\r\n";
    let claude = "---\ntitle: Rules\n---";
    fs::write(root.join(AGENTS), agents).unwrap();
    fs::write(root.join(CLAUDE), claude).unwrap();

    repository_skill::install(&root).unwrap();
    assert!(
        fs::read_to_string(root.join(AGENTS))
            .unwrap()
            .starts_with("\u{feff}---\r\ntitle: Rules\r\n---\r\n")
    );
    assert_eq!(fs::read_to_string(root.join(CLAUDE)).unwrap(), claude);
    assert!(
        fs::read_to_string(root.join(CLAUDE_STARTUP))
            .unwrap()
            .contains(END)
    );
    assert!(repository_skill::install(&root).unwrap().is_empty());
    repository_skill::uninstall(&root).unwrap();
    assert_eq!(fs::read(root.join(AGENTS)).unwrap(), agents.as_bytes());
    assert_eq!(fs::read(root.join(CLAUDE)).unwrap(), claude.as_bytes());

    repository_skill::install(&root).unwrap();
    let mut installed = fs::read_to_string(root.join(CLAUDE)).unwrap();
    installed.push_str("New rules.\n");
    fs::write(root.join(CLAUDE), installed).unwrap();
    repository_skill::uninstall(&root).unwrap();
    assert_eq!(
        fs::read_to_string(root.join(CLAUDE)).unwrap(),
        format!("{claude}New rules.\n")
    );
}

#[test]
fn refreshing_a_block_and_removing_it_preserve_later_user_edits() {
    let sandbox = Sandbox::new();
    let root = sandbox.repo();
    fs::write(root.join(AGENTS), "Existing\r\nrule.").unwrap();
    repository_skill::install(&root).unwrap();

    let managed = fs::read_to_string(root.join(AGENTS)).unwrap();
    let (opening, _) = managed.split_once("\r\n").unwrap();
    fs::write(
        root.join(AGENTS),
        format!("追加の前書き\n{opening}\r\nOld release guidance\r\n{END}\n編集した規則。"),
    )
    .unwrap();
    let claude = fs::read_to_string(root.join(CLAUDE)).unwrap();
    fs::write(root.join(CLAUDE), format!("{claude}\nUser-added rule.\n")).unwrap();
    let copilot = fs::read_to_string(root.join(COPILOT)).unwrap();
    fs::write(root.join(COPILOT), format!("{copilot}\n")).unwrap();

    assert_eq!(
        repository_skill::install(&root).unwrap(),
        paths(&root, &[AGENTS])
    );
    let refreshed = fs::read_to_string(root.join(AGENTS)).unwrap();
    assert!(refreshed.starts_with("追加の前書き\n"));
    assert!(refreshed.contains("## GoDD Unslop\r\n\r\n"));
    assert!(refreshed.contains("docs/distribution/godd-unslop-SKILL.md"));
    assert!(!refreshed.contains("Old release guidance"));
    assert!(refreshed.ends_with(&format!("{END}\n編集した規則。")));

    repository_skill::uninstall(&root).unwrap();
    assert_eq!(
        fs::read_to_string(root.join(AGENTS)).unwrap(),
        "追加の前書き\n編集した規則。"
    );
    assert_eq!(
        fs::read_to_string(root.join(CLAUDE)).unwrap(),
        "\nUser-added rule.\n"
    );
    assert_eq!(fs::read(root.join(COPILOT)).unwrap(), b"\n");
    assert!(!root.join(OVERRIDE).exists());
}

#[cfg(any(windows, unix))]
#[test]
fn install_and_uninstall_do_not_run_while_another_operation_holds_the_lock() {
    let sandbox = Sandbox::new();
    let root = sandbox.repo();
    #[cfg(unix)]
    let lock = {
        let lock = fs::File::open(&root).unwrap();
        lock.try_lock().unwrap();
        lock
    };
    #[cfg(windows)]
    let lock = {
        use std::os::windows::fs::OpenOptionsExt;
        fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .share_mode(0)
            .custom_flags(0x0400_0000) // FILE_FLAG_DELETE_ON_CLOSE
            .open(root.join(".godd-unslop-repository.lock"))
            .unwrap()
    };
    let (install, uninstall) = std::thread::scope(|scope| {
        let install = scope.spawn(|| repository_skill::install(&root));
        let uninstall = scope.spawn(|| repository_skill::uninstall(&root));
        (install.join().unwrap(), uninstall.join().unwrap())
    });
    assert_eq!(install.unwrap_err(), uninstall.unwrap_err());
    assert!(!root.join(AGENTS).exists());
    drop(lock);

    assert_eq!(repository_skill::install(&root).unwrap().len(), 3);
    assert_eq!(repository_skill::uninstall(&root).unwrap().len(), 3);
}

#[test]
fn accepts_a_git_file_at_the_worktree_root() {
    let sandbox = Sandbox::new();
    let root = sandbox.0.join("worktree");
    let gitdir = sandbox.0.join("gitdir");
    fs::create_dir(&root).unwrap();
    let mut git = std::process::Command::new("git");
    git.current_dir(&root)
        .args(["init", "--quiet", "--template=", "--separate-git-dir"])
        .arg(&gitdir);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        git.creation_flags(0x0800_0000);
    }
    let init = git.output().unwrap();
    assert!(
        init.status.success(),
        "{}",
        String::from_utf8_lossy(&init.stderr)
    );
    let gitfile = fs::read(root.join(".git")).unwrap();
    let git_entries = || {
        let mut entries: Vec<_> = fs::read_dir(&gitdir)
            .unwrap()
            .map(|entry| entry.unwrap().file_name())
            .collect();
        entries.sort();
        entries
    };
    let original_entries = git_entries();
    let child = root.join("nested");
    fs::create_dir(&child).unwrap();

    assert!(repository_skill::install(&child).is_err());
    assert!(repository_skill::uninstall(&child).is_err());
    assert!(fs::read_dir(&child).unwrap().next().is_none());

    assert_eq!(
        repository_skill::install(&root).unwrap(),
        paths(&root, &[AGENTS, CLAUDE, COPILOT])
    );
    repository_skill::uninstall(&root).unwrap();
    assert_eq!(fs::read(root.join(".git")).unwrap(), gitfile);
    assert_eq!(git_entries(), original_entries);
}

#[test]
fn validation_of_all_paths_and_markers_precedes_mutation() {
    let sandbox = Sandbox::new();
    let root = sandbox.repo();
    let original = b"Existing rules\r\n";
    fs::write(root.join(AGENTS), original).unwrap();
    fs::create_dir(root.join(".github")).unwrap();
    fs::write(root.join(COPILOT), [0xff_u8]).unwrap();

    assert!(repository_skill::install(&root).is_err());
    assert_eq!(fs::read(root.join(AGENTS)).unwrap(), original);
    assert!(!root.join(CLAUDE).exists());
    fs::remove_file(root.join(COPILOT)).unwrap();

    repository_skill::install(&root).unwrap();
    let copilot = fs::read_to_string(root.join(COPILOT)).unwrap();
    for invalid in [END.to_owned(), copilot.repeat(2)] {
        fs::write(root.join(COPILOT), invalid).unwrap();
        let agents = fs::read(root.join(AGENTS)).unwrap();
        assert!(repository_skill::install(&root).is_err());
        assert!(repository_skill::uninstall(&root).is_err());
        assert_eq!(fs::read(root.join(AGENTS)).unwrap(), agents);
    }
    fs::write(root.join(COPILOT), copilot).unwrap();
    repository_skill::uninstall(&root).unwrap();
    assert_eq!(fs::read(root.join(AGENTS)).unwrap(), original);
}

#[test]
fn a_directory_in_place_of_an_instruction_file_fails_before_any_changes() {
    let sandbox = Sandbox::new();
    let root = sandbox.repo();
    fs::create_dir_all(root.join(CLAUDE)).unwrap();
    assert!(repository_skill::install(&root).is_err());
    assert!(!root.join(AGENTS).exists());
    assert!(!root.join(".github").exists());
}

#[test]
fn marker_examples_in_a_code_fence_do_not_belong_to_the_installer() {
    let sandbox = Sandbox::new();
    let root = sandbox.repo();
    let rules = format!(
        "# Project rules\n\n```md\n<!-- godd-unslop:repository:start existing -->\nExample text\n{END}\n```\n"
    );
    fs::write(root.join(AGENTS), &rules).unwrap();
    assert!(repository_skill::uninstall(&root).unwrap().is_empty());
    repository_skill::install(&root).unwrap();
    assert!(repository_skill::install(&root).unwrap().is_empty());
    repository_skill::uninstall(&root).unwrap();
    assert_eq!(fs::read_to_string(root.join(AGENTS)).unwrap(), rules);
}

#[test]
fn block_markers_remain_visible_after_a_user_html_block() {
    let sandbox = Sandbox::new();
    let root = sandbox.repo();
    fs::write(root.join(AGENTS), "# Project rules\n").unwrap();
    repository_skill::install(&root).unwrap();
    let existing = fs::read_to_string(root.join(AGENTS)).unwrap();
    let prefix = "<div>追加のメモ</div>\n";
    fs::write(root.join(AGENTS), format!("{prefix}{existing}")).unwrap();
    assert!(repository_skill::install(&root).unwrap().is_empty());

    let edited = fs::read_to_string(root.join(AGENTS)).unwrap();
    fs::write(root.join(AGENTS), edited.replace(END, &format!("{END}  "))).unwrap();
    repository_skill::uninstall(&root).unwrap();
    assert_eq!(
        fs::read_to_string(root.join(AGENTS)).unwrap(),
        format!("{prefix}# Project rules\n")
    );
}

#[test]
fn keeps_claude_startup_instructions_in_place() {
    let sandbox = Sandbox::new();
    let root = sandbox.repo();
    fs::write(root.join(AGENTS), "Existing shared rule.\n").unwrap();
    repository_skill::install(&root).unwrap();
    assert!(!root.join("CLAUDE.md").exists());
    assert!(fs::read_to_string(root.join(CLAUDE)).unwrap().contains(END));
    assert!(
        fs::read_to_string(root.join(AGENTS))
            .unwrap()
            .ends_with("Existing shared rule.\n")
    );

    let custom = root.join("CLAUDE.md");
    fs::write(&custom, "Existing Claude rule.\n").unwrap();
    repository_skill::uninstall(&root).unwrap();
    assert_eq!(
        fs::read_to_string(custom).unwrap(),
        "Existing Claude rule.\n"
    );
    assert!(!root.join(CLAUDE).exists());
}

#[test]
fn installs_a_startup_rule_without_altering_existing_path_scoped_rules() {
    let sandbox = Sandbox::new();
    let root = sandbox.repo();
    fs::create_dir_all(root.join(".claude/rules")).unwrap();
    fs::write(root.join("CLAUDE.md"), "Existing startup instructions.\n").unwrap();
    let scoped = "---\npaths:\n  - '**/*.rs'\n---\nExisting rules for Rust files.\n";
    fs::write(root.join(CLAUDE), scoped).unwrap();
    repository_skill::install(&root).unwrap();
    assert_eq!(fs::read_to_string(root.join(CLAUDE)).unwrap(), scoped);
    assert!(
        fs::read_to_string(root.join(CLAUDE_STARTUP))
            .unwrap()
            .starts_with("<!--")
    );
    assert!(repository_skill::check(&root).unwrap().is_empty());
    assert!(
        repository_skill::uninstall(&root)
            .unwrap()
            .contains(&root.join(CLAUDE_STARTUP))
    );
    assert_eq!(fs::read_to_string(root.join(CLAUDE)).unwrap(), scoped);
    assert!(!root.join(CLAUDE_STARTUP).exists());

    let different_case = root.join(".claude/rules/GoDD-Unslop.md");
    fs::remove_file(root.join(CLAUDE)).unwrap();
    fs::write(&different_case, scoped).unwrap();
    let error = repository_skill::install(&root).unwrap_err().to_string();
    assert!(error.contains("大文字"), "{error}");
    assert_eq!(fs::read_to_string(different_case).unwrap(), scoped);
    assert!(!root.join(CLAUDE_STARTUP).exists());
}

#[test]
fn moves_managed_claude_guidance_when_a_rule_becomes_path_scoped() {
    let sandbox = Sandbox::new();
    let root = sandbox.repo();
    repository_skill::install(&root).unwrap();
    let old_rule = root.join(CLAUDE);
    let installed = fs::read_to_string(&old_rule).unwrap();
    let header = "---\npaths:\n  - '**/*.rs'\n---\n";
    let own_rule = "Existing rule.\n";
    fs::write(&old_rule, format!("{header}{installed}{own_rule}")).unwrap();
    let expected = paths(&root, &[CLAUDE, CLAUDE_STARTUP]);
    assert_eq!(repository_skill::check(&root).unwrap(), expected);
    assert_eq!(repository_skill::install(&root).unwrap(), expected);
    assert!(repository_skill::check(&root).unwrap().is_empty());
    assert_eq!(
        fs::read_to_string(&old_rule).unwrap(),
        format!("{header}{own_rule}")
    );
    assert!(
        fs::read_to_string(root.join(CLAUDE_STARTUP))
            .unwrap()
            .contains(END)
    );

    repository_skill::uninstall(&root).unwrap();
    assert_eq!(
        fs::read_to_string(old_rule).unwrap(),
        format!("{header}{own_rule}")
    );
    assert!(!root.join(CLAUDE_STARTUP).exists());
}

#[test]
fn adds_a_short_rule_without_truncating_existing_instructions() {
    let sandbox = Sandbox::new();
    let root = sandbox.repo();
    let original = format!(
        "{}\nExisting instruction at the end.\n",
        "Rule.\n".repeat(3700)
    );
    fs::write(root.join(AGENTS), &original).unwrap();
    repository_skill::install(&root).unwrap();
    let updated = fs::read_to_string(root.join(AGENTS)).unwrap();
    assert!(updated.len() < 24_000);
    assert!(updated.contains("## GoDD Unslop"));
    assert!(updated.ends_with(&original));
    repository_skill::uninstall(&root).unwrap();

    // UTF-8 bytes added by 47a32a9 to an existing AGENTS.md,
    // including both markers and the final line ending.
    for (eol, old_added_bytes) in [("\n", 1_383), ("\r\n", 1_398)] {
        let original = "x".repeat(24_000 - old_added_bytes - eol.len()) + eol;
        fs::write(root.join(AGENTS), &original).unwrap();
        repository_skill::install(&root).unwrap();
        let updated = fs::read_to_string(root.join(AGENTS)).unwrap();
        let added = updated.strip_suffix(&original).unwrap();
        assert!(
            added.len() <= old_added_bytes,
            "{eol:?}: added {} bytes, previously {old_added_bytes}",
            added.len()
        );
        assert!(added.ends_with(&format!("{END}{eol}")));
        repository_skill::uninstall(&root).unwrap();
        assert_eq!(fs::read_to_string(root.join(AGENTS)).unwrap(), original);
    }

    let too_long = "x".repeat(24_000);
    fs::write(root.join(AGENTS), &too_long).unwrap();
    assert!(
        repository_skill::install(&root)
            .unwrap_err()
            .to_string()
            .contains("24,000")
    );
    assert_eq!(fs::read_to_string(root.join(AGENTS)).unwrap(), too_long);
    assert!(!root.join(CLAUDE).exists());
}

#[test]
fn refuses_to_truncate_a_codex_instruction_in_a_subdirectory() {
    let sandbox = Sandbox::new();
    let root = sandbox.repo();
    git(&root, &["init", "--quiet", "--template="]);
    let child = root.join("docs");
    fs::create_dir(&child).unwrap();
    let base = "x".repeat(22_500);
    fs::write(root.join(AGENTS), &base).unwrap();
    assert!(repository_skill::check(&root).is_ok());
    fs::write(child.join(AGENTS), "x".repeat(10_000)).unwrap();
    let error = repository_skill::check(&root).unwrap_err().to_string();
    assert!(
        error.contains("docs/AGENTS.md") || error.contains(r"docs\AGENTS.md"),
        "{error}"
    );
    assert!(error.contains("32 KiB"));
    assert!(repository_skill::install(&root).is_err());
    assert_eq!(fs::read_to_string(root.join(AGENTS)).unwrap(), base);
    assert!(!root.join(CLAUDE).exists());

    fs::write(root.join(".gitignore"), "/docs/\n").unwrap();
    let error = repository_skill::check(&root).unwrap_err().to_string();
    assert!(error.contains("32 KiB"), "{error}");

    fs::write(child.join(AGENTS), "x".repeat(11_000)).unwrap();
    let error = repository_skill::check(&root).unwrap_err().to_string();
    assert!(error.contains("32 KiB"), "{error}");

    fs::write(child.join(OVERRIDE), "Use this instead").unwrap();
    repository_skill::install(&root).unwrap();
    assert!(
        fs::read_to_string(root.join(AGENTS))
            .unwrap()
            .ends_with(&base)
    );
}

#[test]
fn refuses_a_near_match_for_a_host_instruction_path() {
    let sandbox = Sandbox::new();
    let root = sandbox.repo();
    let wrong = root.join("agents.md");
    fs::write(&wrong, "Existing rules").unwrap();
    assert!(
        repository_skill::install(&root)
            .unwrap_err()
            .to_string()
            .contains("大文字")
    );
    assert_eq!(fs::read_to_string(wrong).unwrap(), "Existing rules");
    assert!(!root.join(CLAUDE).exists());
}

#[test]
fn refuses_spelling_that_differs_from_a_tracked_instruction_path() {
    let sandbox = Sandbox::new();
    let root = sandbox.0.join("repo");
    fs::create_dir(&root).unwrap();
    let git = |args: &[&str]| {
        let mut command = std::process::Command::new("git");
        command.current_dir(&root).args(args);
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            command.creation_flags(0x0800_0000);
        }
        let output = command.output().unwrap();
        assert!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
    };
    git(&["init", "--quiet", "--template="]);
    fs::write(root.join("agents.md"), "Existing instructions").unwrap();
    git(&["add", "--", "agents.md"]);
    let intermediate = root.join("instruction-file.move");
    fs::rename(root.join("agents.md"), &intermediate).unwrap();
    fs::rename(intermediate, root.join(AGENTS)).unwrap();

    assert!(
        repository_skill::install(&root)
            .unwrap_err()
            .to_string()
            .contains("大文字")
    );
    assert_eq!(
        fs::read_to_string(root.join(AGENTS)).unwrap(),
        "Existing instructions"
    );
    assert!(!root.join(CLAUDE).exists());
}

#[cfg(unix)]
#[test]
fn refuses_an_instruction_file_symlink_even_when_the_destination_is_missing() {
    use std::os::unix::fs::symlink;

    let sandbox = Sandbox::new();
    let root = sandbox.repo();
    let outside = sandbox.0.join("outside.md");
    fs::create_dir_all(root.join(".claude/rules")).unwrap();
    symlink(&outside, root.join(CLAUDE)).unwrap();
    assert!(repository_skill::install(&root).is_err());
    assert!(repository_skill::uninstall(&root).is_err());
    assert!(!root.join(AGENTS).exists());
    assert!(!outside.exists());
}

#[cfg(any(windows, unix))]
#[test]
fn rejects_redirected_root_and_github_directory() {
    let sandbox = Sandbox::new();
    let root = sandbox.repo();
    let outside = sandbox.0.join("outside");
    fs::create_dir(&outside).unwrap();
    let outside_rules = outside.join("copilot-instructions.md");
    fs::write(&outside_rules, "Outside rules").unwrap();
    let alias = sandbox.0.join("alias");
    link_directory(&root, &alias);
    assert!(repository_skill::install(&alias).is_err());
    assert!(repository_skill::uninstall(&alias).is_err());
    let with_separator = PathBuf::from(format!("{}{}", alias.display(), std::path::MAIN_SEPARATOR));
    assert!(repository_skill::install(&with_separator).is_err());
    let through_alias = PathBuf::from(format!(
        "{}{}..{}repo",
        alias.display(),
        std::path::MAIN_SEPARATOR,
        std::path::MAIN_SEPARATOR
    ));
    assert!(repository_skill::install(&through_alias).is_err());

    link_directory(&outside, &root.join(".github"));
    assert!(repository_skill::install(&root).is_err());
    assert!(repository_skill::uninstall(&root).is_err());
    assert!(!root.join(AGENTS).exists());
    assert_eq!(fs::read_to_string(outside_rules).unwrap(), "Outside rules");
}

#[cfg(unix)]
fn link_directory(target: &Path, path: &Path) {
    std::os::unix::fs::symlink(target, path).unwrap();
}

#[cfg(windows)]
fn link_directory(target: &Path, path: &Path) {
    use std::{os::windows::process::CommandExt, process::Command};

    let output = Command::new("powershell.exe")
        .args([
            "-NoProfile",
            "-NonInteractive",
            "-Command",
            "New-Item -ItemType Junction -Path $env:GODD_UNSLOP_TEST_LINK -Target $env:GODD_UNSLOP_TEST_LINK_TARGET -ErrorAction Stop | Out-Null",
        ])
        .env("GODD_UNSLOP_TEST_LINK", normal_windows_path(path))
        .env("GODD_UNSLOP_TEST_LINK_TARGET", normal_windows_path(target))
        .creation_flags(0x08000000)
        .output()
        .unwrap();
    assert!(output.status.success(), "{:?}", output);
}

#[cfg(windows)]
fn normal_windows_path(path: &Path) -> String {
    let path = path.to_str().unwrap();
    path.strip_prefix(r"\\?\").unwrap_or(path).to_owned()
}

#[cfg(windows)]
#[test]
fn refuses_a_reparse_point_at_an_instruction_file() {
    let sandbox = Sandbox::new();
    let root = sandbox.repo();
    let outside = sandbox.0.join("outside");
    fs::create_dir(&outside).unwrap();
    let rules = outside.join("rules.md");
    fs::write(&rules, "Outside rules").unwrap();
    // A junction needs no Developer Mode and is rejected irrespective of its name.
    let path = root.join(CLAUDE);
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    link_directory(&outside, &path);
    let error = repository_skill::install(&root).unwrap_err();
    assert!(error.to_string().contains("リパースポイント"));
    assert_eq!(fs::read_to_string(rules).unwrap(), "Outside rules");
}

#[cfg(windows)]
#[test]
fn retries_install_and_uninstall_after_an_interrupted_replacement() {
    use std::os::windows::fs::OpenOptionsExt;

    let sandbox = Sandbox::new();
    let root = sandbox.repo();
    fs::create_dir_all(root.join(".claude/rules")).unwrap();
    fs::write(root.join(CLAUDE), "Existing Claude rules.").unwrap();
    let hold_claude = || {
        // Allow reads and writes, but withhold FILE_SHARE_DELETE so replacement fails.
        fs::OpenOptions::new()
            .read(true)
            .share_mode(0x0003)
            .open(root.join(CLAUDE))
            .unwrap()
    };
    let held = hold_claude();
    assert!(repository_skill::install(&root).is_err());
    assert!(fs::read_to_string(root.join(AGENTS)).unwrap().contains(END));
    assert_eq!(
        fs::read_to_string(root.join(CLAUDE)).unwrap(),
        "Existing Claude rules."
    );
    assert!(fs::read_dir(&root).unwrap().all(|entry| {
        !entry
            .unwrap()
            .file_name()
            .to_string_lossy()
            .starts_with(".godd-unslop-")
    }));
    assert!(!root.join(".github").exists());
    drop(held);
    assert_eq!(
        repository_skill::install(&root).unwrap(),
        paths(&root, &[CLAUDE, COPILOT])
    );

    let held = hold_claude();
    assert!(repository_skill::uninstall(&root).is_err());
    assert!(!root.join(AGENTS).exists());
    assert!(fs::read_to_string(root.join(CLAUDE)).unwrap().contains(END));
    drop(held);
    assert_eq!(
        repository_skill::uninstall(&root).unwrap(),
        paths(&root, &[CLAUDE, COPILOT])
    );
    assert_eq!(
        fs::read_to_string(root.join(CLAUDE)).unwrap(),
        "Existing Claude rules."
    );
    assert!(!root.join(COPILOT).exists());
}

#[cfg(windows)]
#[test]
fn preserves_existing_dacl_and_named_stream_through_install_and_uninstall() {
    use std::{os::windows::process::CommandExt, process::Command};

    let sandbox = Sandbox::new();
    let root = sandbox.repo();
    let agents = root.join(AGENTS);
    let original = b"# Existing rules\r\n\r\nKeep this.";
    let stream = agents.with_file_name("AGENTS.md:unslop-test-notes");
    let notes = b"Notes kept in a separate NTFS stream";
    fs::write(&agents, original).unwrap();
    fs::write(&stream, notes).unwrap();

    let icacls = |args: &[&str]| {
        let output = Command::new("icacls.exe")
            .current_dir(&root)
            .arg(AGENTS)
            .args(args)
            .creation_flags(0x08000000)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
    };
    // Keep the inherited permissions as explicit entries and give the
    // well-known Anonymous Logon SID a separate deny entry.
    icacls(&["/inheritancelevel:d", "/deny", "*S-1-5-7:(RD)"]);
    let get_acl = |name: &str| {
        let path = sandbox.0.join(name);
        icacls(&["/save", &normal_windows_path(&path)]);
        fs::read(path).unwrap()
    };

    let original_acl = get_acl("original.acl");
    repository_skill::install(&root).unwrap();
    assert!(fs::read_to_string(&agents).unwrap().contains(END));
    assert_eq!(get_acl("installed.acl"), original_acl);
    assert_eq!(fs::read(&stream).unwrap(), notes);

    repository_skill::uninstall(&root).unwrap();
    assert_eq!(fs::read(&agents).unwrap(), original);
    assert_eq!(get_acl("uninstalled.acl"), original_acl);
    assert_eq!(fs::read(&stream).unwrap(), notes);
}

#[cfg(windows)]
#[test]
fn recovers_original_after_windows_replacement_stops_between_renames() {
    let sandbox = Sandbox::new();
    let root = sandbox.repo();
    let agents = root.join(AGENTS);
    let original = b"# Original project rules\r\n";
    fs::write(&agents, original).unwrap();
    let stage = unfinished_stage(&root.join(".git"), "1");
    // The old file has moved to the backup name in the documented
    // ERROR_UNABLE_TO_MOVE_REPLACEMENT_2 state.
    fs::rename(&agents, stage.join("original")).unwrap();
    let backup_stream = stage.join("original:unslop-test-notes");
    fs::write(backup_stream, b"Original notes").unwrap();

    // If the editor has already created a new file, preserve both versions.
    fs::write(&agents, b"New editor content").unwrap();
    assert!(repository_skill::uninstall(&root).is_err());
    assert_eq!(fs::read(&agents).unwrap(), b"New editor content");
    assert_eq!(fs::read(stage.join("original")).unwrap(), original);
    fs::remove_file(&agents).unwrap();

    assert!(repository_skill::uninstall(&root).unwrap().is_empty());
    assert_eq!(fs::read(&agents).unwrap(), original);
    assert_eq!(
        fs::read(root.join("AGENTS.md:unslop-test-notes")).unwrap(),
        b"Original notes"
    );
    assert!(!stage.exists());
}

#[test]
fn recovers_staging_in_real_clone_and_linked_worktree_without_touching_user_files() {
    let sandbox = Sandbox::new();
    let upstream = sandbox.repo();
    git(&upstream, &["init", "-q", "."]);
    git(
        &upstream,
        &[
            "-c",
            "user.name=Unslop test",
            "-c",
            "user.email=unslop-test@example.invalid",
            "-c",
            "commit.gpgSign=false",
            "commit",
            "--quiet",
            "--allow-empty",
            "--no-verify",
            "-m",
            "Initial commit",
        ],
    );
    git(
        &sandbox.0,
        &["clone", "--quiet", "--local", "repo", "clone"],
    );
    let clone = sandbox.0.join("clone");
    git(
        &clone,
        &["worktree", "add", "--quiet", "--detach", "../linked"],
    );
    let linked = sandbox.0.join("linked");

    for root in [&clone, &linked] {
        let gitdir = git(root, &["rev-parse", "--absolute-git-dir"]);
        let gitdir = PathBuf::from(gitdir.trim());
        let original = b"# Existing project rules\r\n";
        fs::write(root.join(AGENTS), original).unwrap();

        let left_by_user = root.join(".godd-unslop-12345-2.tmp");
        fs::write(&left_by_user, b"User-created notes").unwrap();
        let unmarked = gitdir.join("godd-unslop-stage-12345-3");
        fs::create_dir(&unmarked).unwrap();
        fs::write(unmarked.join("replacement"), b"User-created file").unwrap();
        let stage = unfinished_stage(&gitdir, "4");

        let untracked = git(root, &["status", "--short", "--untracked-files=all"]);
        assert_eq!(
            untracked.lines().collect::<Vec<_>>(),
            ["?? .godd-unslop-12345-2.tmp", "?? AGENTS.md"]
        );

        assert!(repository_skill::uninstall(root).unwrap().is_empty());
        assert!(!stage.exists());
        assert_eq!(fs::read(&left_by_user).unwrap(), b"User-created notes");
        assert_eq!(
            fs::read(unmarked.join("replacement")).unwrap(),
            b"User-created file"
        );

        repository_skill::install(root).unwrap();
        assert!(root.join(".claude/rules").is_dir());
        repository_skill::uninstall(root).unwrap();
        assert_eq!(fs::read(root.join(AGENTS)).unwrap(), original);
    }
}

fn unfinished_stage(gitdir: &Path, sequence: &str) -> PathBuf {
    let directory = gitdir.join(format!("godd-unslop-stage-12345-{sequence}"));
    fs::create_dir(&directory).unwrap();
    fs::write(directory.join("target-v1"), b"AGENTS.md\n").unwrap();
    fs::write(directory.join("replacement"), b"Unfinished replacement").unwrap();
    directory
}

fn git(directory: &Path, args: &[&str]) -> String {
    let mut command = std::process::Command::new("git");
    command.current_dir(directory).args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x08000000);
    }
    let output = command.output().unwrap();
    assert!(output.status.success(), "{args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[cfg(target_os = "linux")]
#[test]
fn staging_preserves_unix_permissions_and_extended_attributes() {
    use std::{
        ffi::{CStr, c_char, c_int, c_void},
        os::{
            fd::AsRawFd,
            unix::fs::{MetadataExt, PermissionsExt},
        },
    };

    unsafe extern "C" {
        fn fgetxattr(fd: c_int, name: *const c_char, value: *mut c_void, len: usize) -> isize;
        fn fsetxattr(
            fd: c_int,
            name: *const c_char,
            value: *const c_void,
            len: usize,
            flags: c_int,
        ) -> c_int;
    }

    fn set_attr(path: &Path, name: &CStr, value: &[u8]) {
        let file = fs::File::open(path).unwrap();
        // SAFETY: the file, NUL-terminated name and value bytes live through the call.
        let result = unsafe {
            fsetxattr(
                file.as_raw_fd(),
                name.as_ptr(),
                value.as_ptr().cast(),
                value.len(),
                0,
            )
        };
        assert_eq!(
            result,
            0,
            "setattr {path:?}: {}",
            std::io::Error::last_os_error()
        );
    }

    fn attr(path: &Path, name: &CStr) -> Vec<u8> {
        let file = fs::File::open(path).unwrap();
        let mut value = [0; 64];
        // SAFETY: name is NUL-terminated and value has the supplied writable length.
        let bytes = unsafe {
            fgetxattr(
                file.as_raw_fd(),
                name.as_ptr(),
                value.as_mut_ptr().cast(),
                value.len(),
            )
        };
        assert!(
            bytes >= 0,
            "getattr {path:?}: {}",
            std::io::Error::last_os_error()
        );
        value[..bytes as usize].to_vec()
    }

    fn acl(user: u32, owner_mode: u16) -> Vec<u8> {
        // Linux POSIX ACL xattr version 2, with one named user and a mask.
        let mut acl = 2u32.to_le_bytes().to_vec();
        for (tag, mode, id) in [
            (1u16, owner_mode, u32::MAX),
            (2, 4, user),
            (4, 0, u32::MAX),
            (16, 4, u32::MAX),
            (32, 0, u32::MAX),
        ] {
            acl.extend(tag.to_le_bytes());
            acl.extend(mode.to_le_bytes());
            acl.extend(id.to_le_bytes());
        }
        acl
    }

    let sandbox = Sandbox::new();
    let root = sandbox.repo();
    let gitdir = root.join(".git");
    let agents = root.join(AGENTS);
    let direct = root.join("created-directly");
    let default_acl = c"system.posix_acl_default";
    let access_acl = c"system.posix_acl_access";
    let notes = c"user.unslop-test-notes";
    let owner = fs::metadata(&root).unwrap();
    if owner.uid() == 0 {
        std::os::unix::fs::chown(&root, None, Some(12345)).unwrap();
        fs::set_permissions(&root, fs::Permissions::from_mode(0o2770)).unwrap();
    }
    set_attr(&root, default_acl, &acl(12346, 7));
    set_attr(&gitdir, default_acl, &acl(12347, 7));
    fs::write(&direct, b"").unwrap();

    let permissions = |file: &Path| {
        let info = fs::metadata(file).unwrap();
        (info.uid(), info.gid(), info.mode(), attr(file, access_acl))
    };
    repository_skill::install(&root).unwrap();
    assert_eq!(permissions(&agents), permissions(&direct));
    repository_skill::uninstall(&root).unwrap();
    assert!(!agents.exists());

    let original = b"# Existing rules\r\n";
    fs::write(&agents, original).unwrap();
    set_attr(&agents, access_acl, &acl(12348, 6));
    set_attr(&agents, notes, b"Existing notes");
    let original_permissions = permissions(&agents);
    repository_skill::install(&root).unwrap();
    assert!(fs::read_to_string(&agents).unwrap().contains(END));
    assert_eq!(permissions(&agents), original_permissions);
    assert_eq!(attr(&agents, notes), b"Existing notes");
    repository_skill::uninstall(&root).unwrap();
    assert_eq!(fs::read(&agents).unwrap(), original);
    assert_eq!(permissions(&agents), original_permissions);
    assert_eq!(attr(&agents, notes), b"Existing notes");
}

#[cfg(windows)]
#[test]
fn new_windows_instruction_file_inherits_the_destination_acl() {
    use std::{os::windows::process::CommandExt, process::Command};

    let sandbox = Sandbox::new();
    let root = sandbox.repo();
    let icacls = |path: &str, args: &[&str]| {
        let result = Command::new("icacls.exe")
            .current_dir(&root)
            .arg(path)
            .args(args)
            .creation_flags(0x0800_0000)
            .output()
            .unwrap();
        assert!(result.status.success(), "{result:?}");
    };
    icacls(".git", &["/deny", "*S-1-5-7:(OI)(CI)(RD)"]);
    fs::write(root.join("reference.md"), "").unwrap();
    fs::write(root.join(".git/reference.md"), "").unwrap();
    let acl = |path: &str, receipt: &str| {
        let receipt = sandbox.0.join(receipt);
        icacls(path, &["/save", &normal_windows_path(&receipt)]);
        let bytes = fs::read(receipt).unwrap();
        let (pairs, remainder) = bytes.as_chunks::<2>();
        assert!(remainder.is_empty());
        let utf16: Vec<_> = pairs.iter().copied().map(u16::from_le_bytes).collect();
        String::from_utf16(&utf16)
            .unwrap()
            .lines()
            .nth(1)
            .expect("saved DACL")
            .to_owned()
    };
    let expected = acl("reference.md", "worktree.acl");
    assert_ne!(acl(".git\\reference.md", "git.acl"), expected);

    repository_skill::install(&root).unwrap();
    assert_eq!(acl(AGENTS, "installed.acl"), expected);
    assert!(fs::read_to_string(root.join(AGENTS)).unwrap().contains(END));
}

#[cfg(windows)]
#[test]
fn uninstall_leaves_streams_added_to_an_installer_created_file() {
    let sandbox = Sandbox::new();
    let root = sandbox.repo();
    let agents = root.join(AGENTS);
    let notes = root.join("AGENTS.md:unslop-test-notes");
    let claude = root.join(CLAUDE);
    let empty_stream = root.join(format!("{CLAUDE}:unslop-test-empty"));
    repository_skill::install(&root).unwrap();
    fs::write(&notes, b"User-added notes").unwrap();
    fs::write(&empty_stream, b"").unwrap();

    let changed = repository_skill::uninstall(&root).unwrap();
    assert!(changed.contains(&agents));
    assert!(changed.contains(&claude));
    assert_eq!(fs::read(&agents).unwrap(), b"");
    assert_eq!(fs::read(&notes).unwrap(), b"User-added notes");
    assert_eq!(fs::read(&claude).unwrap(), b"");
    assert_eq!(fs::read(&empty_stream).unwrap(), b"");
    assert!(!root.join(COPILOT).exists());
    assert!(repository_skill::uninstall(&root).unwrap().is_empty());
}
