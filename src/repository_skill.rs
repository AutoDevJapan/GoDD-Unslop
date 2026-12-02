//! Install or remove GoDD Unslop guidance in the instruction files read by supported coding assistants.
use crate::Error;
use pulldown_cmark::{Event, Options, Parser, Tag};
use std::{
    fs::{self, File, Metadata, OpenOptions, Permissions},
    io::{self, Write},
    ops::Range,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

struct Target {
    name: &'static str,
    create_if_missing: bool,
    limit: Option<(usize, Error)>,
}

const CLAUDE_RULE: &str = ".claude/rules/godd-unslop.md";
const CLAUDE_STARTUP_RULE: &str = ".claude/rules/godd-unslop-always-on.md";
const TARGETS: [Target; 5] = [
    Target {
        name: "AGENTS.md",
        create_if_missing: true,
        limit: Some((
            24_000,
            Error(
                "導入後の AGENTS.md がAntigravityの1ファイルあたりの上限24,000バイトを超えます。既存の指示を短くしてください。",
            ),
        )),
    },
    Target {
        name: "AGENTS.override.md",
        create_if_missing: false,
        limit: Some((
            32_768,
            Error(
                "導入後の AGENTS.override.md が読み込み上限32 KiBを超えます。既存の指示を整理してからやり直してください。",
            ),
        )),
    },
    Target {
        name: CLAUDE_RULE,
        create_if_missing: true,
        limit: None,
    },
    Target {
        name: CLAUDE_STARTUP_RULE,
        create_if_missing: false,
        limit: None,
    },
    Target {
        name: ".github/copilot-instructions.md",
        create_if_missing: true,
        limit: None,
    },
];
const START: &str = "<!-- godd-unslop:repository:start ";
const END: &str = "<!-- godd-unslop:repository:end -->";
const BOM: char = '\u{feff}';
const GUIDANCE: &str = concat!(
    "## GoDD Unslop\n\n",
    "このリポジトリで日本語の返信、文書、メール、Issue、PRなどを書くときは、長さにかかわらず次の手順を使ってください。\n\n",
    "1. 書き手と読み手を確かめ、伝える事実や依頼を整理します。読み手が最初に知りたいことから書きます。\n",
    "   操作を案内するときは、どこで何をするか、何が表示されれば成功かを書きます。\n",
    "2. どの条件で何をするかが、一文で分かるように書きます。補足は行を分け、話題が変わるときは空行を入れます。\n",
    "   Markdownで補足を次の行に表示したいときは、その前の行の末尾にバックスラッシュを置きます。\n",
    "3. 出力前に原文や資料と読み比べ、数値、単位、期日、主体、否定、条件、約束と確かさを保ちます。\n",
    "   引用、コード、URL、機械が読む形式はそのまま残します。原文と読み手に合う口調か、依頼が補足に埋もれていないかを確かめます。\n",
    "   `godd-unslop format` を使える環境では、完成した本文を渡し、結果を読み返してから使います。\n\n",
    "ソフトウェアの更新番号は「バージョン2.4.1」のように書きます。「Windows版」「改訂第3版」は表記を保ちます。\n\n",
    "言い回しや文体の例は、配布 Skill を参照してください。",
    " [GoDD Unslop の Skill](https://github.com/AutoDevJapan/GoDD-Unslop/blob/main/docs/distribution/godd-unslop-SKILL.md)"
);

const REDIRECT: Error =
    Error("リポジトリの対象パスにシンボリックリンクまたはリパースポイントがあります。");
const ROOT: Error = Error(".git があるリポジトリのルートを指定してください。");
const READ: Error = Error("指示ファイルまたは保存先を確認できません。");
const WRITE: Error =
    Error("リポジトリの指示を保存できません。原因を解消して同じ操作をやり直してください。");
const MARKERS: Error =
    Error("GoDD Unslopの管理マーカーが不正です。指示ファイルの管理ブロックを確認してください。");
const BUSY: Error = Error("このリポジトリでは別のGoDD Unslopの導入・解除が進行中です。");
const LOCK_ERROR: Error = Error("リポジトリの導入・解除に必要なロックを取得できません。");
const SPELLING: Error =
    Error("Gitと作業フォルダーでファイル名の大文字と小文字をそろえてください。");
const INDEX_LINK: Error =
    Error("Gitでシンボリックリンクとして登録されています。リンク先を確認してください。");
const INDEX: Error =
    Error("Gitのインデックスを確認できません。git status で状態を確認してください。");
const CODEX_LIMIT: u64 = 32 * 1024;
const CODEX_CHAIN: Error = Error(
    "GoDD Unslopを追加すると、ルートからこのファイルまでの指示がCodexの標準上限32 KiBに達します。指示を短くしてからやり直してください。",
);
const CODEX_FILES: [&str; 2] = ["AGENTS.override.md", "AGENTS.md"];

/// Add or refresh the GoDD Unslop block. Return the absolute paths of files written.
pub fn install(root: &Path) -> Result<Vec<PathBuf>, InstallError> {
    apply(root, Operation::Install)
}

/// Remove the GoDD Unslop blocks. Return the absolute paths of files changed or removed.
pub fn uninstall(root: &Path) -> Result<Vec<PathBuf>, InstallError> {
    apply(root, Operation::Uninstall)
}

/// Return the absolute paths an install would change. Leave the files intact.
pub fn check(root: &Path) -> Result<Vec<PathBuf>, InstallError> {
    let root = checked_root(root)?;
    Ok(plan_changes(&root, Operation::Install)?
        .into_iter()
        .map(|change| change.path)
        .collect())
}

#[derive(Debug, PartialEq, Eq)]
pub struct InstallError {
    path: Option<PathBuf>,
    cause: Error,
}

impl InstallError {
    fn at(path: &Path, cause: Error) -> Self {
        Self {
            path: Some(path.to_path_buf()),
            cause,
        }
    }
}

impl From<Error> for InstallError {
    fn from(cause: Error) -> Self {
        Self { path: None, cause }
    }
}

impl std::fmt::Display for InstallError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if let Some(path) = &self.path {
            write!(f, "{} — ", path.display())?;
        }
        self.cause.fmt(f)
    }
}

impl std::error::Error for InstallError {}

#[derive(Clone, Copy)]
enum Operation {
    Install,
    Uninstall,
}

fn checked_root(root: &Path) -> Result<PathBuf, Error> {
    // Check parent components before Windows' path normalization can erase them.
    if root
        .components()
        .any(|component| component == Component::ParentDir)
    {
        if root.is_absolute() {
            check_directories(root)?;
        } else {
            let base = std::env::current_dir().map_err(|_| ROOT)?;
            check_directories(&base.join(root))?;
        }
    }
    let root = std::path::absolute(root).map_err(|_| ROOT)?;
    check_root(&root)?;
    Ok(root)
}

fn apply(root: &Path, operation: Operation) -> Result<Vec<PathBuf>, InstallError> {
    let root = checked_root(root)?;
    let lock = RepositoryLock(lock_repository(&root)?);
    check_root(&root)?;

    let git = git_directory(&root)?;
    recover_staged(&root, &git)?;
    let plan = plan_changes(&root, operation)?;

    // Prepare every replacement before changing any instruction file.
    let mut staging = Staging::new(&root, &git);
    let at_target =
        |path: &Path, error| InstallError::at(path.strip_prefix(&root).unwrap_or(path), error);
    let result: Result<Vec<PathBuf>, InstallError> = (|| {
        let staged = plan
            .iter()
            .map(|change| {
                staging
                    .write(change)
                    .map_err(|error| at_target(&change.path, error))
            })
            .collect::<Result<Vec<_>, _>>()?;
        let mut changed = Vec::with_capacity(plan.len());
        for (change, staged) in plan.into_iter().zip(staged) {
            confirm_original(&root, &change).map_err(|error| at_target(&change.path, error))?;
            if let Some(index) = staged {
                staging
                    .publish(index, &change)
                    .map_err(|error| at_target(&change.path, error))?;
            } else {
                fs::remove_file(&change.path).map_err(|_| at_target(&change.path, WRITE))?;
            }
            changed.push(change.path);
        }
        Ok(changed)
    })();
    staging.finish()?;
    drop(lock);
    result
}

fn check_root(root: &Path) -> Result<(), Error> {
    check_directories(root)?;
    match metadata(&root.join(".git"))? {
        Some(info) if info.is_dir() || info.is_file() => Ok(()),
        _ => Err(ROOT),
    }
}

fn check_directories(root: &Path) -> Result<(), Error> {
    let ancestors: Vec<_> = root.ancestors().collect();
    for ancestor in ancestors.into_iter().rev() {
        // A trailing slash can make symlink_metadata follow a directory link.
        let ancestor = ancestor.components().as_path();
        // On Windows the drive or UNC prefix alone is not a directory.
        if ancestor.has_root() && !metadata(ancestor)?.is_some_and(|info| info.is_dir()) {
            return Err(ROOT);
        }
    }
    Ok(())
}

fn metadata(path: &Path) -> Result<Option<Metadata>, Error> {
    match fs::symlink_metadata(path) {
        Ok(info) if is_redirect(&info) => Err(REDIRECT),
        Ok(info) => Ok(Some(info)),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(READ),
    }
}

fn is_redirect(info: &Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0400;
        info.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    {
        info.file_type().is_symlink()
    }
}

fn check_parent(root: &Path, path: &Path) -> Result<bool, Error> {
    let mut parent = root.to_path_buf();
    for part in path
        .parent()
        .unwrap()
        .strip_prefix(root)
        .map_err(|_| ROOT)?
    {
        parent.push(part);
        match metadata(&parent)? {
            Some(info) if info.is_dir() => {}
            Some(_) => return Err(READ),
            None => return Ok(false),
        }
    }
    Ok(true)
}

// Hold an OS lock for the entire read/plan/write cycle. Each process opens its own
// handle, so a crashed process releases the lock without a stale-lock timeout.
struct RepositoryLock(File);

impl Drop for RepositoryLock {
    fn drop(&mut self) {
        // A concurrent fork can hold a copy of the descriptor until exec.
        // Unlock the open file description even while that copy still exists.
        #[cfg(unix)]
        {
            let _ = self.0.unlock();
        }
        #[cfg(not(unix))]
        let _ = &self.0;
    }
}

#[cfg(windows)]
const LOCK_NAME: &str = ".godd-unslop-repository.lock";

#[cfg(windows)]
fn lock_repository(root: &Path) -> Result<File, Error> {
    use std::os::windows::fs::OpenOptionsExt;
    const ERROR_SHARING_VIOLATION: i32 = 32;
    const FILE_FLAG_DELETE_ON_CLOSE: u32 = 0x0400_0000;
    let path = root.join(LOCK_NAME);
    OpenOptions::new()
        .write(true)
        .create_new(true)
        .share_mode(0)
        .custom_flags(FILE_FLAG_DELETE_ON_CLOSE)
        .open(&path)
        .map_err(|error| {
            if error.kind() == io::ErrorKind::AlreadyExists
                || error.raw_os_error() == Some(ERROR_SHARING_VIOLATION)
            {
                BUSY
            } else {
                LOCK_ERROR
            }
        })
}

#[cfg(not(windows))]
fn lock_repository(root: &Path) -> Result<File, Error> {
    use std::{thread, time::Duration};

    // flock can lock a directory on Unix. It also works with Git worktree
    // pointers without creating a lock file or following the pointer.
    let file = File::open(root).map_err(|_| LOCK_ERROR)?;
    // Another thread spawning Git can briefly inherit a locked descriptor
    // between fork and exec, even after the parent closes its copy.
    const ATTEMPTS: usize = 16;
    for attempt in 1..=ATTEMPTS {
        match file.try_lock() {
            Ok(()) => return Ok(file),
            Err(fs::TryLockError::WouldBlock) if attempt < ATTEMPTS => {
                thread::sleep(Duration::from_millis(10));
            }
            Err(fs::TryLockError::WouldBlock) => return Err(BUSY),
            Err(fs::TryLockError::Error(_)) => return Err(LOCK_ERROR),
        }
    }
    unreachable!()
}

struct Change {
    path: PathBuf,
    original: Option<String>,
    replacement: Option<String>,
    permissions: Option<Permissions>,
}

fn plan_changes(root: &Path, operation: Operation) -> Result<Vec<Change>, InstallError> {
    check_index(root)?;
    let claude_uses_alternate = matches!(operation, Operation::Install)
        && claude_rule_has_front_matter(root, CLAUDE_RULE)
            .map_err(|error| InstallError::at(Path::new(CLAUDE_RULE), error))?;
    let mut plan = Vec::new();
    for target in &TARGETS {
        let path = root.join(target.name);
        let is_alternate = claude_uses_alternate && target.name == CLAUDE_STARTUP_RULE;
        if is_alternate
            && claude_rule_has_front_matter(root, CLAUDE_STARTUP_RULE)
                .map_err(|error| InstallError::at(Path::new(CLAUDE_STARTUP_RULE), error))?
        {
            return Err(InstallError::at(
                Path::new(CLAUDE_STARTUP_RULE),
                Error(
                    "このファイルを起動時のルールとして使うには、先頭の設定を別のルールに移してください。",
                ),
            ));
        }
        let obsolete_rule = (target.name == CLAUDE_RULE && claude_uses_alternate)
            || (target.name == CLAUDE_STARTUP_RULE && !is_alternate);
        let change_operation = if obsolete_rule {
            Operation::Uninstall
        } else {
            operation
        };
        if let Some(change) = plan_change(
            root,
            &path,
            target,
            target.create_if_missing || is_alternate,
            change_operation,
        )
        .map_err(|error| InstallError::at(Path::new(target.name), error))?
        {
            plan.push(change);
        }
    }
    if matches!(operation, Operation::Install) {
        check_codex_chain(root, &plan)?;
    }
    Ok(plan)
}

fn claude_rule_has_front_matter(root: &Path, name: &str) -> Result<bool, Error> {
    let path = root.join(name);
    if !check_parent(root, &path)? || metadata(&path)?.is_none() {
        return Ok(false);
    }
    let text = read(&path)?;
    let body = text.strip_prefix(BOM).unwrap_or(&text);
    Ok(front_matter_end(body) != 0)
}

fn check_codex_chain(root: &Path, plan: &[Change]) -> Result<(), InstallError> {
    let mut before = 0;
    let mut after = 0;
    for name in CODEX_FILES {
        let path = root.join(name);
        let size = instruction_size(&path)?;
        let updated = plan
            .iter()
            .find(|change| change.path == path)
            .and_then(|change| change.replacement.as_ref());
        if before == 0 {
            before = size;
        }
        if after == 0 {
            after = updated.map_or(size, |text| text.len() as u64);
        }
    }
    if after <= before
        || (metadata(&root.join(".git"))?.is_some_and(|info| info.is_dir())
            && metadata(&root.join(".git/HEAD"))?.is_none())
    {
        return Ok(());
    }
    let files = read_git(
        root,
        &[
            "ls-files",
            "-z",
            "--cached",
            "--others",
            "--",
            ":(glob)**/AGENTS.md",
            ":(glob)**/AGENTS.override.md",
        ],
    )?;
    for bytes in files
        .split(|byte| *byte == 0)
        .filter(|name| !name.is_empty())
    {
        #[cfg(unix)]
        let relative = {
            use std::os::unix::ffi::OsStrExt;
            Path::new(std::ffi::OsStr::from_bytes(bytes))
        };
        #[cfg(not(unix))]
        let relative = Path::new(std::str::from_utf8(bytes).map_err(|_| INDEX)?);
        if !relative
            .components()
            .all(|part| matches!(part, Component::Normal(_)))
        {
            return Err(INDEX.into());
        }
        let Some(parent) = relative.parent().filter(|dir| !dir.as_os_str().is_empty()) else {
            continue;
        };
        let mut size = 0_u64;
        for directory in parent
            .ancestors()
            .take_while(|path| !path.as_os_str().is_empty())
        {
            let selected = CODEX_FILES
                .iter()
                .map(|name| instruction_size(&root.join(directory).join(name)))
                .find(|result| !matches!(result, Ok(0)))
                .transpose()?
                .unwrap_or(0);
            size = size.saturating_add(selected);
        }
        if size > 0 && after.saturating_add(size) > CODEX_LIMIT {
            return Err(InstallError::at(relative, CODEX_CHAIN));
        }
    }
    Ok(())
}

fn instruction_size(path: &Path) -> Result<u64, Error> {
    match fs::symlink_metadata(path) {
        Ok(info) if info.is_file() => Ok(info.len()),
        Ok(_) => Ok(0),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(0),
        Err(_) => Err(READ),
    }
}

fn plan_change(
    root: &Path,
    path: &Path,
    target: &Target,
    create_if_missing: bool,
    operation: Operation,
) -> Result<Option<Change>, Error> {
    check_worktree_spelling(root, target)?;
    let info = if check_parent(root, path)? {
        metadata(path)?
    } else {
        None
    };
    if info.as_ref().is_some_and(|info| !info.is_file()) {
        return Err(READ);
    }
    if info.is_none() && (!create_if_missing || matches!(operation, Operation::Uninstall)) {
        return Ok(None);
    }
    let original = info.as_ref().map(|_| read(path)).transpose()?;
    let current = original.as_deref().unwrap_or_default();
    let replacement = match (operation, managed_block(current)?) {
        (Operation::Install, Some(block)) => {
            let mut updated = current.to_owned();
            let mut replacement = render(block.origin, block.eol);
            // A final newline may have been removed by an editor.
            replacement.push_str(block.trailing_eol);
            updated.replace_range(block.range, &replacement);
            Some(updated)
        }
        (Operation::Install, None) => Some(insert(current, original.is_some())),
        (Operation::Uninstall, Some(block)) => {
            let remove_file = matches!(block.origin, Origin::Created);
            let mut remaining = current.to_owned();
            remaining.replace_range(block.removal_range(current), "");
            let keep_file = !remove_file || !remaining.is_empty();
            #[cfg(windows)]
            let keep_file = keep_file || windows::has_named_stream(path).map_err(|_| READ)?;
            keep_file.then_some(remaining)
        }
        (Operation::Uninstall, None) => return Ok(None),
    };
    if replacement == original {
        return Ok(None);
    }
    if let (Operation::Install, Some((max_bytes, error)), Some(text)) =
        (operation, &target.limit, &replacement)
        && text.len() > *max_bytes
    {
        return Err(error.clone());
    }
    let permissions = info.map(|info| info.permissions());
    if permissions.as_ref().is_some_and(Permissions::readonly) {
        return Err(Error(
            "読み取り専用の指示ファイルがあります。書き込み権限を確認してください。",
        ));
    }
    Ok(Some(Change {
        path: path.to_owned(),
        original,
        replacement,
        permissions,
    }))
}

fn check_worktree_spelling(root: &Path, target: &Target) -> Result<(), Error> {
    let mut parent = root.to_owned();
    for part in target.name.split('/') {
        let mut exact = None;
        for entry in fs::read_dir(&parent).map_err(|_| READ)? {
            let entry = entry.map_err(|_| READ)?;
            let name = entry.file_name();
            if name == part {
                exact = Some(entry.path());
            } else if name
                .to_str()
                .is_some_and(|name| name.eq_ignore_ascii_case(part))
            {
                return Err(SPELLING);
            }
        }
        let Some(path) = exact else { break };
        if !metadata(&path)?.is_some_and(|info| info.is_dir()) {
            break;
        }
        parent = path;
    }
    Ok(())
}

fn check_index(root: &Path) -> Result<(), InstallError> {
    // A case-insensitive checkout can have the right spelling on disk while
    // the index still records the old spelling.
    if metadata(&root.join(".git"))?.is_some_and(|info| info.is_dir())
        && metadata(&root.join(".git/index"))?.is_none()
    {
        return Ok(());
    }
    let mut args: Vec<_> = ["ls-files", "--stage", "-z", "--"]
        .map(String::from)
        .to_vec();
    for target in &TARGETS {
        args.push(format!(":(icase){}", target.name));
    }
    for row in read_git(root, &args)?
        .split(|byte| *byte == 0)
        .filter(|row| !row.is_empty())
    {
        let separator = row.iter().position(|byte| *byte == b'\t').ok_or(INDEX)?;
        let (fields, name) = (&row[..separator], &row[separator + 1..]);
        for target in &TARGETS {
            if !name.eq_ignore_ascii_case(target.name.as_bytes()) {
                continue;
            }
            if name != target.name.as_bytes() {
                return Err(InstallError::at(Path::new(target.name), SPELLING));
            }
            if fields.starts_with(b"120000 ") || fields.starts_with(b"160000 ") {
                return Err(InstallError::at(Path::new(target.name), INDEX_LINK));
            }
        }
    }
    Ok(())
}

fn read_git(root: &Path, args: &[impl AsRef<std::ffi::OsStr>]) -> Result<Vec<u8>, Error> {
    let mut command = std::process::Command::new("git");
    command
        .current_dir(root)
        .env_remove("GIT_DIR")
        .env_remove("GIT_COMMON_DIR")
        .env_remove("GIT_INDEX_FILE")
        .env_remove("GIT_WORK_TREE")
        .env("GIT_OPTIONAL_LOCKS", "0")
        .args(args);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        command.creation_flags(0x0800_0000);
    }
    let result = command.output().map_err(|_| INDEX)?;
    result
        .status
        .success()
        .then_some(result.stdout)
        .ok_or(INDEX)
}

fn read(path: &Path) -> Result<String, Error> {
    fs::read_to_string(path).map_err(|error| match error.kind() {
        io::ErrorKind::InvalidData => Error("指示ファイルをUTF-8で読み込めません。"),
        _ => READ,
    })
}

struct Block {
    range: Range<usize>,
    origin: Origin,
    eol: &'static str,
    trailing_eol: &'static str,
}

impl Block {
    fn removal_range(&self, text: &str) -> Range<usize> {
        let mut range = self.range.clone();
        if matches!(self.origin, Origin::AfterFrontMatter) {
            let body = text.strip_prefix(BOM).unwrap_or(text);
            let prefix = &text[..range.start];
            let suffix = &text[range.end..];
            // Remove the added separator only when it still follows the
            // closing YAML fence and user content does not need it.
            let eol = newline_suffix(prefix);
            if range.start == front_matter_end(body) + text.len() - body.len()
                && (suffix.is_empty() || suffix.starts_with('\n') || suffix.starts_with("\r\n"))
            {
                range.start -= eol.len();
            }
        }
        range
    }
}

#[derive(Clone, Copy)]
enum Origin {
    Existing,
    AfterFrontMatter,
    Created,
}

fn managed_block(text: &str) -> Result<Option<Block>, Error> {
    let body = text.strip_prefix(BOM).unwrap_or(text);
    if !body.contains("<!-- godd-unslop:repository:") {
        return Ok(None);
    }
    let bom_len = text.len() - body.len();
    let mut opening = None;
    let mut block = None;
    // A marker shown in a code example or quote is not an installed block.
    let mut excluded = Vec::new();
    for (event, range) in
        Parser::new_ext(body, Options::ENABLE_YAML_STYLE_METADATA_BLOCKS).into_offset_iter()
    {
        if matches!(
            event,
            Event::Start(Tag::CodeBlock(_) | Tag::BlockQuote(_) | Tag::MetadataBlock(_))
        ) {
            excluded.push(range);
        }
    }
    let mut offset = bom_len;
    for line in body.split_inclusive('\n') {
        let at = offset;
        offset += line.len();
        if !line.starts_with("<!-- godd-unslop:repository:")
            || excluded.iter().any(|range| range.contains(&(at - bom_len)))
        {
            continue;
        }
        let marker = line.trim_end_matches(['\r', '\n', ' ', '\t']);
        if let Some(fields) = marker.strip_prefix(START) {
            if opening.is_some() || block.is_some() {
                return Err(MARKERS);
            }
            let origin = match fields {
                "existing -->" => Origin::Existing,
                "existing after-front-matter -->" => Origin::AfterFrontMatter,
                "created -->" => Origin::Created,
                _ => return Err(MARKERS),
            };
            opening = Some((at, origin, line_ending(line)));
        } else if marker == END {
            let (from, origin, eol) = opening.take().ok_or(MARKERS)?;
            block = Some(Block {
                range: from..offset,
                origin,
                eol,
                trailing_eol: newline_suffix(line),
            });
        } else if marker.starts_with("<!-- godd-unslop:repository:") {
            return Err(MARKERS);
        }
    }
    if opening.is_some() {
        return Err(MARKERS);
    }
    Ok(block)
}

fn insert(current: &str, original: bool) -> String {
    let body = current.strip_prefix(BOM).unwrap_or(current);
    let insertion = current.len() - body.len() + front_matter_end(body);
    let (prefix, suffix) = current.split_at(insertion);
    let eol = line_ending(body);
    let mut updated = prefix.to_owned();
    let origin = if !original {
        Origin::Created
    } else if insertion > current.len() - body.len() && !prefix.ends_with('\n') {
        updated.push_str(eol);
        Origin::AfterFrontMatter
    } else {
        Origin::Existing
    };
    updated.push_str(&render(origin, eol));
    updated.push_str(eol);
    updated.push_str(suffix);
    updated
}

fn front_matter_end(text: &str) -> usize {
    if !text.starts_with("---") {
        return 0;
    }
    let first = Parser::new_ext(text, Options::ENABLE_YAML_STYLE_METADATA_BLOCKS)
        .into_offset_iter()
        .next();
    match first {
        Some((Event::Start(Tag::MetadataBlock(_)), range)) if range.start == 0 => {
            let eol = text[range.end..]
                .strip_prefix("\r\n")
                .or_else(|| text[range.end..].strip_prefix('\n'));
            eol.map_or(range.end, |rest| text.len() - rest.len())
        }
        _ => 0,
    }
}

fn line_ending(text: &str) -> &'static str {
    if text
        .split_once('\n')
        .is_some_and(|(first, _)| first.ends_with('\r'))
    {
        "\r\n"
    } else {
        "\n"
    }
}

fn newline_suffix(text: &str) -> &'static str {
    if text.ends_with("\r\n") {
        "\r\n"
    } else if text.ends_with('\n') {
        "\n"
    } else {
        ""
    }
}

fn render(origin: Origin, eol: &str) -> String {
    let state = match origin {
        Origin::AfterFrontMatter => "existing after-front-matter",
        Origin::Existing => "existing",
        Origin::Created => "created",
    };
    format!("{START}{state} -->\n{GUIDANCE}\n\n{END}").replace('\n', eol)
}

fn confirm_original(root: &Path, change: &Change) -> Result<(), Error> {
    check_root(root)?;
    if !check_parent(root, &change.path)? {
        return Err(Error(
            "処理中に指示ファイルのフォルダーがなくなりました。操作をやり直してください。",
        ));
    }
    let (current, permissions) = match metadata(&change.path)? {
        Some(info) if info.is_file() => (Some(read(&change.path)?), Some(info.permissions())),
        Some(_) => return Err(READ),
        None => (None, None),
    };
    if current != change.original || permissions != change.permissions {
        return Err(Error(
            "処理中に指示ファイルが変更されました。操作をやり直してください。",
        ));
    }
    #[cfg(windows)]
    if change.replacement.is_none() && windows::has_named_stream(&change.path).map_err(|_| READ)? {
        return Err(Error(
            "処理中に指示ファイルに代替データストリームが追加されました。操作をやり直してください。",
        ));
    }
    Ok(())
}

const STAGE_PREFIX: &str = "godd-unslop-stage-";
const STAGE_RECORD: &str = "target-v1";
const STAGED_FILE: &str = "replacement";
const BACKUP_FILE: &str = "original";
const STAGING_ERROR: Error =
    Error("Git の管理ディレクトリにある指示ファイルの一時領域を操作できません。");
#[cfg(unix)]
const UNIX_METADATA_ERROR: Error =
    Error("指示ファイルの所有者、権限、または拡張属性を引き継げません。");
const VOLUME_ERROR: Error =
    Error("Git の管理ディレクトリと指示ファイルは同じボリュームに置いてください。");
const RECOVERY_ERROR: Error = Error(
    "指示ファイルを復元できません。Git の管理ディレクトリの godd-unslop-stage- で始まるフォルダーにある original を確認してください。",
);

fn git_directory(root: &Path) -> Result<PathBuf, Error> {
    let marker = root.join(".git");
    let info = metadata(&marker)?.ok_or(ROOT)?;
    let directory = if info.is_file() {
        // Git writes a gitfile for linked worktrees. Relative paths start at the
        // gitfile's parent, and may contain spaces or end with CRLF.
        let gitfile = fs::read(&marker).map_err(|_| STAGING_ERROR)?;
        let value = gitfile.strip_prefix(b"gitdir: ").ok_or(STAGING_ERROR)?;
        let end = value
            .iter()
            .rposition(|byte| !matches!(byte, b'\r' | b'\n'))
            .ok_or(STAGING_ERROR)?;
        let value = &value[..=end];
        #[cfg(unix)]
        let path = {
            use std::os::unix::ffi::OsStrExt;
            std::ffi::OsStr::from_bytes(value)
        };
        #[cfg(not(unix))]
        let path = std::ffi::OsStr::new(std::str::from_utf8(value).map_err(|_| STAGING_ERROR)?);
        root.join(path)
    } else {
        marker
    };
    check_directories(&directory)?;
    let directory = fs::canonicalize(&directory).map_err(|_| STAGING_ERROR)?;
    // A gitfile can point inside the worktree. Staged text must stay outside
    // the paths that Git can add, even for a nonstandard gitfile.
    if info.is_file() && directory.starts_with(fs::canonicalize(root).map_err(|_| ROOT)?) {
        return Err(STAGING_ERROR);
    }
    Ok(directory)
}

struct Staged {
    directory: PathBuf,
    target: PathBuf,
    #[cfg(unix)]
    original_metadata: Option<Metadata>,
}

impl Staged {
    fn recover(&self, root: &Path) -> Result<(), Error> {
        check_directories(&self.directory)?;
        let backup = self.directory.join(BACKUP_FILE);
        let replacement = self.directory.join(STAGED_FILE);
        let replacement_exists = regular_file(&replacement)?;
        if regular_file(&backup)? {
            // ReplaceFileW can leave the old file under the backup name after
            // a failed or interrupted move. Never overwrite a concurrent edit.
            check_root(root)?;
            if !check_parent(root, &self.target)? {
                return Err(RECOVERY_ERROR);
            }
            if !regular_file(&self.target)? {
                move_new(&backup, &self.target).map_err(|_| RECOVERY_ERROR)?;
            } else if replacement_exists {
                return Err(RECOVERY_ERROR);
            } else {
                // The replacement name is consumed once the new file is live.
                fs::remove_file(&backup).map_err(|_| STAGING_ERROR)?;
            }
        }
        if replacement_exists {
            fs::remove_file(&replacement).map_err(|_| STAGING_ERROR)?;
        }
        fs::remove_file(self.directory.join(STAGE_RECORD)).map_err(|_| STAGING_ERROR)?;
        match fs::remove_dir(&self.directory) {
            Ok(()) => Ok(()),
            // Leave any unrelated files in the staging directory.
            Err(error) if error.kind() == io::ErrorKind::DirectoryNotEmpty => Ok(()),
            Err(_) => Err(STAGING_ERROR),
        }
    }
}

fn regular_file(path: &Path) -> Result<bool, Error> {
    match metadata(path)? {
        Some(info) if info.is_file() => Ok(true),
        Some(_) => Err(STAGING_ERROR),
        None => Ok(false),
    }
}

fn recover_staged(root: &Path, git: &Path) -> Result<(), Error> {
    for entry in fs::read_dir(git).map_err(|_| STAGING_ERROR)? {
        let entry = entry.map_err(|_| STAGING_ERROR)?;
        let name = entry.file_name();
        let Some((pid, sequence)) = name
            .to_str()
            .and_then(|name| name.strip_prefix(STAGE_PREFIX))
            .and_then(|id| id.split_once('-'))
        else {
            continue;
        };
        if pid.parse::<u32>().is_err() || sequence.parse::<usize>().is_err() {
            continue;
        }
        let directory = entry.path();
        if !entry.file_type().map_err(|_| STAGING_ERROR)?.is_dir()
            || !metadata(&directory)?.is_some_and(|info| info.is_dir())
        {
            continue;
        }
        let record = directory.join(STAGE_RECORD);
        if !regular_file(&record)? {
            continue;
        }
        let name = fs::read(&record).map_err(|_| STAGING_ERROR)?;
        let Some(target) = TARGETS
            .iter()
            .find(|target| name.strip_suffix(b"\n") == Some(target.name.as_bytes()))
        else {
            continue;
        };
        Staged {
            directory,
            target: root.join(target.name),
            #[cfg(unix)]
            original_metadata: None,
        }
        .recover(root)?;
    }
    Ok(())
}

struct Staging<'a> {
    root: &'a Path,
    git: &'a Path,
    created_parents: Vec<PathBuf>,
    files: Vec<Staged>,
}

impl<'a> Staging<'a> {
    fn new(root: &'a Path, git: &'a Path) -> Self {
        Self {
            root,
            git,
            created_parents: Vec::new(),
            files: Vec::new(),
        }
    }

    fn prepare_parent(&mut self, target: &Path) -> Result<(), Error> {
        check_root(self.root)?;
        if !check_parent(self.root, target)? {
            let relative = target
                .parent()
                .and_then(|parent| parent.strip_prefix(self.root).ok())
                .ok_or(ROOT)?;
            let mut parent = self.root.to_path_buf();
            for part in relative.components() {
                parent.push(part);
                match metadata(&parent)? {
                    Some(info) if info.is_dir() => {}
                    Some(_) => return Err(WRITE),
                    None => {
                        fs::create_dir(&parent).map_err(|_| WRITE)?;
                        self.created_parents.push(parent.clone());
                    }
                }
            }
        }
        check_volume(self.git, target.parent().ok_or(ROOT)?)
    }

    fn write(&mut self, change: &Change) -> Result<Option<usize>, Error> {
        let Some(replacement) = &change.replacement else {
            return Ok(None);
        };
        self.prepare_parent(&change.path)?;
        let target = change.path.strip_prefix(self.root).map_err(|_| ROOT)?;
        let name = TARGETS
            .iter()
            .find(|entry| Path::new(entry.name) == target)
            .ok_or(ROOT)?
            .name;
        let directory = create_stage_directory(self.git)?;
        let index = self.files.len();
        self.files.push(Staged {
            directory,
            target: change.path.clone(),
            #[cfg(unix)]
            original_metadata: None,
        });
        let directory = &self.files[index].directory;
        // Make the destination recoverable before creating any file with text.
        let mut record = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(directory.join(STAGE_RECORD))
            .map_err(|_| STAGING_ERROR)?;
        writeln!(record, "{name}").map_err(|_| STAGING_ERROR)?;
        record.sync_all().map_err(|_| STAGING_ERROR)?;

        let staged_path = directory.join(STAGED_FILE);
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        if change.original.is_some() {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = match change.original.as_ref() {
            #[cfg(any(unix, windows))]
            None => stage_new_file(&mut options, &change.path, &staged_path)?,
            _ => options.open(&staged_path).map_err(|_| WRITE)?,
        };

        file.write_all(replacement.as_bytes()).map_err(|_| WRITE)?;
        #[cfg(unix)]
        if change.original.is_some() {
            self.files[index].original_metadata = Some(copy_unix_metadata(&change.path, &file)?);
        }
        file.sync_all().map_err(|_| WRITE)?;
        Ok(Some(index))
    }

    fn publish(&self, index: usize, change: &Change) -> Result<(), Error> {
        let stage = &self.files[index];
        check_directories(&stage.directory)?;
        let source = stage.directory.join(STAGED_FILE);
        if !regular_file(&source)? {
            return Err(WRITE);
        }
        #[cfg(unix)]
        if let Some(original) = &stage.original_metadata {
            let current = metadata(&change.path)?.ok_or(UNIX_METADATA_ERROR)?;
            if !unix_metadata_unchanged(original, &current) {
                return Err(UNIX_METADATA_ERROR);
            }
        }
        if change.original.is_some() {
            #[cfg(windows)]
            windows::replace_existing(&source, &change.path, &stage.directory.join(BACKUP_FILE))
                .map_err(|_| WRITE)?;
            #[cfg(not(windows))]
            fs::rename(&source, &change.path).map_err(|_| WRITE)?;
        } else {
            move_new(&source, &change.path).map_err(|_| WRITE)?;
        }
        Ok(())
    }

    fn finish(self) -> Result<(), Error> {
        let mut cleanup = Ok(());
        for stage in &self.files {
            // If writing the record failed, no instruction text was staged.
            let result = match regular_file(&stage.directory.join(STAGE_RECORD)) {
                Ok(false) => {
                    let _ = fs::remove_dir(&stage.directory);
                    Ok(())
                }
                Ok(true) => stage.recover(self.root),
                Err(error) => Err(error),
            };
            if result.is_err() {
                cleanup = result;
            }
        }
        for parent in self.created_parents.iter().rev() {
            if check_directories(parent).is_ok() {
                let _ = fs::remove_dir(parent);
            }
        }
        cleanup
    }
}

fn create_stage_directory(git: &Path) -> Result<PathBuf, Error> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    let builder = fs::DirBuilder::new();
    #[cfg(unix)]
    let builder = {
        use std::os::unix::fs::DirBuilderExt;
        let mut builder = builder;
        builder.mode(0o700);
        builder
    };
    check_directories(git)?;
    loop {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = git.join(format!("{STAGE_PREFIX}{}-{id}", std::process::id()));
        match builder.create(&path) {
            Ok(()) => {
                #[cfg(target_os = "macos")]
                if unix_metadata::make_private(&path).is_err() {
                    let _ = fs::remove_dir(&path);
                    return Err(UNIX_METADATA_ERROR);
                }
                return Ok(path);
            }
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err(STAGING_ERROR),
        }
    }
}

#[cfg(any(unix, windows))]
fn stage_new_file(
    options: &mut OpenOptions,
    target: &Path,
    staged_path: &Path,
) -> Result<File, Error> {
    #[cfg(unix)]
    use std::os::unix::fs::MetadataExt;
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        use windows_sys::Win32::Storage::FileSystem::{FILE_SHARE_DELETE, FILE_SHARE_READ};
        options.share_mode(FILE_SHARE_READ | FILE_SHARE_DELETE);
    }

    let stage_name = staged_path
        .parent()
        .and_then(Path::file_name)
        .ok_or(STAGING_ERROR)?;
    let mut name = std::ffi::OsString::from(".");
    name.push(stage_name);
    name.push(".empty");
    let empty_path = target.with_file_name(name);
    // Create with the destination directory's permissions. Write the body
    // only after moving the empty file to the staging directory.
    let file = options.open(&empty_path).map_err(|_| WRITE)?;
    #[cfg(unix)]
    let opened = file.metadata().map_err(|_| WRITE)?;
    #[cfg(windows)]
    let opened = windows::file_info(&file).map_err(|_| WRITE)?;
    #[cfg(unix)]
    let matches_opened = |path: &Path| {
        fs::symlink_metadata(path).is_ok_and(|info| {
            info.is_file() && info.ino() == opened.ino() && info.dev() == opened.dev()
        })
    };
    #[cfg(windows)]
    let matches_opened = |path: &Path| windows::matches_file(path, &opened);
    #[cfg(unix)]
    let moved = fs::rename(&empty_path, staged_path);
    #[cfg(windows)]
    let moved = windows::move_new(&empty_path, staged_path);
    if moved.is_err() {
        if matches_opened(&empty_path) {
            let _ = fs::remove_file(&empty_path);
        }
        return Err(WRITE);
    }
    #[cfg(unix)]
    let single_empty_file = file
        .metadata()
        .is_ok_and(|info| info.nlink() == 1 && info.len() == 0);
    #[cfg(windows)]
    let single_empty_file = windows::file_info(&file).is_ok_and(|info| {
        info.nNumberOfLinks == 1 && info.nFileSizeHigh == 0 && info.nFileSizeLow == 0
    });
    if !matches_opened(staged_path) || !single_empty_file {
        return Err(WRITE);
    }
    Ok(file)
}

#[cfg(unix)]
fn copy_unix_metadata(source: &Path, staged: &File) -> Result<Metadata, Error> {
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    {
        let current = metadata(source)?.filter(Metadata::is_file).ok_or(READ)?;
        let original = File::open(source).map_err(|_| READ)?;
        let opened = original.metadata().map_err(|_| READ)?;
        if !unix_metadata_unchanged(&current, &opened) {
            return Err(UNIX_METADATA_ERROR);
        }
        unix_metadata::copy(&original, staged).map_err(|_| UNIX_METADATA_ERROR)?;
        if !unix_metadata_unchanged(&opened, &original.metadata().map_err(|_| READ)?) {
            return Err(UNIX_METADATA_ERROR);
        }
        Ok(opened)
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos")))]
    {
        // A mode-only copy could silently remove an ACL on these platforms.
        let _ = (source, staged);
        Err(UNIX_METADATA_ERROR)
    }
}

#[cfg(unix)]
fn unix_metadata_unchanged(before: &Metadata, after: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;

    // The inode change time includes permission and ACL changes.
    before.dev() == after.dev()
        && before.ino() == after.ino()
        && before.ctime() == after.ctime()
        && before.ctime_nsec() == after.ctime_nsec()
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
mod unix_metadata;

fn check_volume(git: &Path, parent: &Path) -> Result<(), Error> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let device = |path| {
            fs::metadata(path)
                .map(|info| info.dev())
                .map_err(|_| STAGING_ERROR)
        };
        if device(git)? != device(parent)? {
            return Err(VOLUME_ERROR);
        }
    }
    #[cfg(windows)]
    if windows::volume(git).map_err(|_| STAGING_ERROR)?
        != windows::volume(parent).map_err(|_| STAGING_ERROR)?
    {
        return Err(VOLUME_ERROR);
    }
    Ok(())
}

fn move_new(source: &Path, target: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        windows::move_new(source, target)
    }
    #[cfg(not(windows))]
    {
        // A hard link publishes complete bytes and fails if the name is already
        // occupied. A stop before unlink is recovered from the stage record.
        fs::hard_link(source, target)?;
        fs::remove_file(source)
    }
}

#[cfg(windows)]
mod windows {
    use super::{File, OpenOptions, Path, fs, io};
    use std::{
        mem::MaybeUninit,
        os::windows::{ffi::OsStrExt, fs::OpenOptionsExt, io::AsRawHandle},
        ptr,
    };
    use windows_sys::Win32::{
        Foundation::{ERROR_HANDLE_EOF, ERROR_INVALID_PARAMETER, INVALID_HANDLE_VALUE},
        Storage::FileSystem::{
            BY_HANDLE_FILE_INFORMATION, FILE_ATTRIBUTE_REPARSE_POINT, FILE_FLAG_OPEN_REPARSE_POINT,
            FindClose, FindFirstStreamW, FindNextStreamW, FindStreamInfoStandard,
            GetFileInformationByHandle, WIN32_FIND_STREAM_DATA,
        },
    };

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn ReplaceFileW(
            target: *const u16,
            source: *const u16,
            backup: *const u16,
            flags: u32,
            exclude: *mut std::ffi::c_void,
            reserved: *mut std::ffi::c_void,
        ) -> i32;
        fn MoveFileExW(source: *const u16, target: *const u16, flags: u32) -> i32;
        fn GetVolumePathNameW(path: *const u16, volume: *mut u16, capacity: u32) -> i32;
    }

    fn wide(path: &Path) -> Vec<u16> {
        path.as_os_str().encode_wide().chain([0]).collect()
    }

    fn wide_file(path: &Path) -> io::Result<Vec<u16>> {
        let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else {
            return Err(io::ErrorKind::InvalidInput.into());
        };
        // Canonicalizing the parent gives Win32 a verbatim path, including for
        // long paths and UNC shares, without following the final file name.
        Ok(wide(&fs::canonicalize(parent)?.join(name)))
    }

    pub(super) fn has_named_stream(path: &Path) -> io::Result<bool> {
        let path = wide_file(path)?;
        let mut stream = MaybeUninit::<WIN32_FIND_STREAM_DATA>::uninit();
        // SAFETY: path is NUL-terminated and stream has the documented output size.
        let search = unsafe {
            FindFirstStreamW(
                path.as_ptr(),
                FindStreamInfoStandard,
                stream.as_mut_ptr().cast(),
                0,
            )
        };
        if search == INVALID_HANDLE_VALUE {
            let error = io::Error::last_os_error();
            return match error.raw_os_error().map(|code| code as u32) {
                // A filesystem without stream support reports ERROR_INVALID_PARAMETER.
                Some(ERROR_HANDLE_EOF | ERROR_INVALID_PARAMETER) => Ok(false),
                _ => Err(error),
            };
        }
        // The first stream of a file is always the unnamed data stream.
        // SAFETY: search is a valid enumeration handle and stream is writable.
        let found = unsafe { FindNextStreamW(search, stream.as_mut_ptr().cast()) };
        let named = if found != 0 {
            Ok(true)
        } else {
            let error = io::Error::last_os_error();
            match error.raw_os_error().map(|code| code as u32) {
                Some(ERROR_HANDLE_EOF) => Ok(false),
                _ => Err(error),
            }
        };
        // SAFETY: FindFirstStreamW returned this handle and it has not been closed.
        unsafe { FindClose(search) };
        named
    }

    pub(super) fn file_info(file: &File) -> io::Result<BY_HANDLE_FILE_INFORMATION> {
        let mut info = BY_HANDLE_FILE_INFORMATION::default();
        // SAFETY: the File keeps the handle open and info is a writable output buffer.
        result(unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut info) })?;
        Ok(info)
    }

    pub(super) fn matches_file(path: &Path, opened: &BY_HANDLE_FILE_INFORMATION) -> bool {
        OpenOptions::new()
            .access_mode(0)
            .custom_flags(FILE_FLAG_OPEN_REPARSE_POINT)
            .open(path)
            .and_then(|file| file_info(&file))
            .is_ok_and(|info| {
                info.dwFileAttributes & FILE_ATTRIBUTE_REPARSE_POINT == 0
                    && info.dwVolumeSerialNumber == opened.dwVolumeSerialNumber
                    && info.nFileIndexHigh == opened.nFileIndexHigh
                    && info.nFileIndexLow == opened.nFileIndexLow
            })
    }

    pub(super) fn volume(path: &Path) -> io::Result<Vec<u16>> {
        let path = wide(&fs::canonicalize(path)?);
        let mut buffer = vec![0; 32_768];
        // SAFETY: the path is NUL-terminated and buffer has capacity u16s.
        let ok =
            unsafe { GetVolumePathNameW(path.as_ptr(), buffer.as_mut_ptr(), buffer.len() as u32) };
        result(ok)?;
        buffer.truncate(
            buffer
                .iter()
                .position(|&code| code == 0)
                .unwrap_or(buffer.len()),
        );
        Ok(buffer)
    }

    pub(super) fn replace_existing(source: &Path, target: &Path, backup: &Path) -> io::Result<()> {
        let source = wide_file(source)?;
        let target = wide_file(target)?;
        let backup = wide_file(backup)?;
        // SAFETY: the three buffers are NUL-terminated. ReplaceFileW can leave
        // the old file at backup even on failure. The stage record covers both
        // normal errors and a process stop before recovery. Flags of zero tell
        // Windows to report DACL/stream merge errors.
        result(unsafe {
            ReplaceFileW(
                target.as_ptr(),
                source.as_ptr(),
                backup.as_ptr(),
                0,
                ptr::null_mut(),
                ptr::null_mut(),
            )
        })
    }

    pub(super) fn move_new(source: &Path, target: &Path) -> io::Result<()> {
        let source = wide_file(source)?;
        let target = wide_file(target)?;
        // SAFETY: both buffers are NUL-terminated. Zero flags forbid replacing
        // an existing name or falling back to a copy across volumes.
        result(unsafe { MoveFileExW(source.as_ptr(), target.as_ptr(), 0) })
    }

    fn result(ok: i32) -> io::Result<()> {
        if ok == 0 {
            Err(io::Error::last_os_error())
        } else {
            Ok(())
        }
    }
}
