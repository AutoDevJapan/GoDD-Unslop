use godd_unslop::{repository_skill, skill};
use std::{
    env, fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

const AGENTS: &str = "AGENTS.md";
const OVERRIDE: &str = "AGENTS.override.md";
const CLAUDE: &str = "CLAUDE.md";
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
    let install = invoke(&root, &["install-repo"]);
    assert!(install.status.success(), "{:?}", install.stderr);
    let changes: serde_json::Value = serde_json::from_slice(&install.stdout).unwrap();
    assert_eq!(changes["changed"].as_array().unwrap().len(), 3);
    assert!(fs::read_to_string(root.join(AGENTS)).unwrap().contains(END));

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
fn installs_the_distributed_guidance_in_each_project_file_and_uninstalls_it() {
    let sandbox = Sandbox::new();
    let root = sandbox.repo();
    let before = "プロジェクトの規則です。\n";
    fs::write(root.join(OVERRIDE), before).unwrap();
    let changed = paths(&root, &[AGENTS, OVERRIDE, CLAUDE, COPILOT]);

    assert_eq!(repository_skill::install(&root).unwrap(), changed);
    let skill = skill::CONTENT.replace("\r\n", "\n");
    let skill_body = skill.split_once("\n---\n").unwrap().1.trim_end();
    for path in &changed {
        let text = fs::read_to_string(path).unwrap();
        assert!(text.contains("GoDD Unslop"));
        assert!(text.contains("出力前に"));
        assert!(text.contains(skill_body));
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
    assert!(
        fs::read_to_string(root.join(CLAUDE))
            .unwrap()
            .starts_with(&format!("{claude}\n"))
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
        format!("{claude}\nNew rules.\n")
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
    assert!(refreshed.contains("出力前に"));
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
fn accepts_a_git_file_at_the_worktree_root_without_following_it() {
    let sandbox = Sandbox::new();
    let root = sandbox.0.join("worktree");
    let gitdir = sandbox.0.join("gitdir");
    fs::create_dir(&root).unwrap();
    fs::create_dir(&gitdir).unwrap();
    let gitfile = b"gitdir: ../gitdir\n";
    fs::write(root.join(".git"), gitfile).unwrap();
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
    assert!(fs::read_dir(&gitdir).unwrap().next().is_none());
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
    fs::create_dir(root.join(CLAUDE)).unwrap();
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

#[cfg(unix)]
#[test]
fn refuses_an_instruction_file_symlink_even_when_the_destination_is_missing() {
    use std::os::unix::fs::symlink;

    let sandbox = Sandbox::new();
    let root = sandbox.repo();
    let outside = sandbox.0.join("outside.md");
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
