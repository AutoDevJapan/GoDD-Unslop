//! Install GoDD Unslop in the instruction files that project hosts discover.
use crate::{Error, skill::CONTENT};
use pulldown_cmark::{Event, Options, Parser, Tag};
use std::{
    fs::{self, File, Metadata, OpenOptions, Permissions},
    io::{self, Write},
    ops::Range,
    path::{Component, Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

const TARGETS: [(&str, bool); 4] = [
    ("AGENTS.md", true),
    ("AGENTS.override.md", false),
    ("CLAUDE.md", true),
    (".github/copilot-instructions.md", true),
];
const START: &str = "<!-- godd-unslop:repository:start ";
const END: &str = "<!-- godd-unslop:repository:end -->";
const BOM: char = '\u{feff}';
const GUIDANCE: &str = concat!(
    "## GoDD Unslop\n\n",
    "このリポジトリで回答、進捗報告、文書、Issue、PRなどの日本語を書くときは、短い文章でも、",
    "下のGoDD Unslopの手順を初稿から適用してください。",
    "出力前に原文や資料と読み比べ、事実や条件が保たれ、相手に合った口調になっているか確かめてください。"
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

/// Install or refresh the project instructions. Returns the absolute paths changed.
pub fn install(root: &Path) -> Result<Vec<PathBuf>, Error> {
    apply(root, Operation::Install)
}

/// Remove the installed blocks. Returns the absolute paths changed or removed.
pub fn uninstall(root: &Path) -> Result<Vec<PathBuf>, Error> {
    apply(root, Operation::Uninstall)
}

#[derive(Clone, Copy)]
enum Operation {
    Install,
    Uninstall,
}

fn apply(root: &Path, operation: Operation) -> Result<Vec<PathBuf>, Error> {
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
    let _lock = lock_repository(&root)?;
    check_root(&root)?;

    let plan = plan_changes(&root, operation)?;
    // Prepare all new bytes before changing any instruction file. Each
    // replacement is atomic and keeps the remaining work discoverable on retry.
    let mut staging = Staging::new(&root, &plan)?;
    let staged = plan
        .iter()
        .map(|change| staging.write(change))
        .collect::<Result<Vec<_>, _>>()?;
    let mut changed = Vec::with_capacity(plan.len());
    for (change, staged) in plan.into_iter().zip(staged) {
        confirm_original(&root, &change)?;
        if let Some(source) = staged {
            staging.publish(&source, &change.path)?;
        } else {
            fs::remove_file(&change.path).map_err(|_| WRITE)?;
        }
        changed.push(change.path);
    }
    Ok(changed)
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

fn check_github(root: &Path) -> Result<bool, Error> {
    match metadata(&root.join(".github"))? {
        Some(info) if !info.is_dir() => Err(Error(".github をフォルダーとして開けません。")),
        Some(_) => Ok(true),
        None => Ok(false),
    }
}

// Hold an OS lock for the entire read/plan/write cycle. Each process opens its own
// handle, so a crashed process releases the lock without a stale-lock timeout.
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
    // flock can lock a directory on Unix. It also works with Git worktree
    // pointers without creating a lock file or following the pointer.
    let file = File::open(root).map_err(|_| LOCK_ERROR)?;
    file.try_lock().map_err(|error| match error {
        fs::TryLockError::WouldBlock => BUSY,
        fs::TryLockError::Error(_) => LOCK_ERROR,
    })?;
    Ok(file)
}

struct Change {
    path: PathBuf,
    original: Option<String>,
    replacement: Option<String>,
    permissions: Option<Permissions>,
}

fn plan_changes(root: &Path, operation: Operation) -> Result<Vec<Change>, Error> {
    let github_exists = check_github(root)?;
    let mut plan = Vec::new();
    for (name, create_if_missing) in TARGETS {
        let path = root.join(name);
        let info = if !github_exists && name.starts_with(".github/") {
            None
        } else {
            metadata(&path)?
        };
        if info.as_ref().is_some_and(|info| !info.is_file()) {
            return Err(READ);
        }
        if info.is_none() && (!create_if_missing || matches!(operation, Operation::Uninstall)) {
            continue;
        }
        let original = info.as_ref().map(|_| read(&path)).transpose()?;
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
                (!remove_file || !remaining.is_empty()).then_some(remaining)
            }
            (Operation::Uninstall, None) => continue,
        };
        if replacement != original {
            let permissions = info.map(|info| info.permissions());
            if permissions.as_ref().is_some_and(Permissions::readonly) {
                return Err(Error(
                    "読み取り専用の指示ファイルがあります。書き込み権限を確認してください。",
                ));
            }
            plan.push(Change {
                path,
                original,
                replacement,
                permissions,
            });
        }
    }
    Ok(plan)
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
    for (event, range) in
        Parser::new_ext(body, Options::ENABLE_YAML_STYLE_METADATA_BLOCKS).into_offset_iter()
    {
        if !matches!(event, Event::Start(Tag::HtmlBlock))
            || (range.start != 0 && body.as_bytes()[range.start - 1] != b'\n')
        {
            continue;
        }
        let offset = range.start + bom_len;
        let html = &body[range];
        let line = html.split_inclusive('\n').next().unwrap_or_default();
        let marker = line.trim_end_matches(['\r', '\n']);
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
            opening = Some((offset, origin, line_ending(line)));
        } else if marker == END {
            let (from, origin, eol) = opening.take().ok_or(MARKERS)?;
            block = Some(Block {
                range: from..offset + line.len(),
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
    let skill = CONTENT.replace("\r\n", "\n");
    // The project file already supplies its own metadata. Embed the Skill body
    // as Markdown without introducing a second YAML header.
    let body = skill
        .strip_prefix("---\n")
        .and_then(|content| content.split_once("\n---\n"))
        .map_or(skill.as_str(), |(_, body)| body);
    format!(
        "{START}{state} -->\n{GUIDANCE}\n\n{}\n\n{END}",
        body.trim_end_matches('\n')
    )
    .replace('\n', eol)
}

fn confirm_original(root: &Path, change: &Change) -> Result<(), Error> {
    check_root(root)?;
    if change.path.parent() != Some(root) && !check_github(root)? {
        return Err(Error(
            "処理中に .github フォルダーがなくなりました。操作をやり直してください。",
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
    Ok(())
}

// Stage beside each destination. That keeps the rename on the same volume and
// inherits the permissions of the appropriate parent directory.
struct Staging<'a> {
    root: &'a Path,
    created_github: bool,
    files: Vec<PathBuf>,
}

impl<'a> Staging<'a> {
    fn new(root: &'a Path, plan: &[Change]) -> Result<Self, Error> {
        let needs_github = plan
            .iter()
            .any(|change| change.path.parent() != Some(root) && change.replacement.is_some());
        let created_github = needs_github && !check_github(root)?;
        if created_github {
            fs::create_dir(root.join(".github")).map_err(|_| WRITE)?;
        }
        Ok(Self {
            root,
            created_github,
            files: Vec::new(),
        })
    }

    fn write(&mut self, change: &Change) -> Result<Option<PathBuf>, Error> {
        let Some(replacement) = &change.replacement else {
            return Ok(None);
        };
        let parent = change.path.parent().unwrap();
        check_root(self.root)?;
        if parent != self.root && !check_github(self.root)? {
            return Err(WRITE);
        }
        let (path, mut file) = create_temp(parent)?;
        self.files.push(path.clone());
        file.write_all(replacement.as_bytes()).map_err(|_| WRITE)?;
        if let Some(permissions) = &change.permissions {
            file.set_permissions(permissions.clone())
                .map_err(|_| WRITE)?;
        }
        file.sync_all().map_err(|_| WRITE)?;
        Ok(Some(path))
    }

    fn publish(&mut self, source: &Path, target: &Path) -> Result<(), Error> {
        if !metadata(source)?.is_some_and(|info| info.is_file()) {
            return Err(WRITE);
        }
        fs::rename(source, target).map_err(|_| WRITE)?;
        self.files.retain(|path| path != source);
        Ok(())
    }
}

impl Drop for Staging<'_> {
    fn drop(&mut self) {
        for path in &self.files {
            if check_directories(path.parent().unwrap()).is_ok()
                && metadata(path).is_ok_and(|info| info.is_some_and(|info| info.is_file()))
            {
                let _ = fs::remove_file(path);
            }
        }
        if self.created_github && check_directories(self.root).is_ok() {
            let path = self.root.join(".github");
            if metadata(&path).is_ok_and(|info| info.is_some_and(|info| info.is_dir())) {
                // remove_dir only succeeds if nothing was published here.
                let _ = fs::remove_dir(path);
            }
        }
    }
}

fn create_temp(parent: &Path) -> Result<(PathBuf, File), Error> {
    static NEXT: AtomicUsize = AtomicUsize::new(0);
    loop {
        let id = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = parent.join(format!(".godd-unslop-{}-{id}.tmp", std::process::id()));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => return Ok((path, file)),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(_) => return Err(WRITE),
        }
    }
}
