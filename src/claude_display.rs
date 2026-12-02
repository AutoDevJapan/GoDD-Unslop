use godd_unslop::{MAX_FORMAT_BYTES, format_prose};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const MAX_HOOK_BYTES: usize = MAX_FORMAT_BYTES * 6 + 4096;
const MAX_PENDING_AGE: Duration = Duration::from_secs(60 * 60);
const MAX_CLOSED_AGE: Duration = Duration::from_secs(60);
const CACHE_LOCK_WAIT: Duration = Duration::from_millis(500);
// Leave time for formatting and returning the result within the 10-second hook timeout.
const BATCH_WAIT: Duration = Duration::from_secs(2);
const CACHE_POLL_INTERVAL: Duration = Duration::from_millis(15);
const FRAME_HEADER_BYTES: usize = 8;
const MAX_BATCHES: u32 = 2048;
const MAX_PENDING_MESSAGES: usize = 32;
const MAX_CACHE_ENTRIES: usize = 1024;
const MAX_FRAME_OVERHEAD: usize = 1024;
const MAX_PENDING_BYTES: usize =
    MAX_FORMAT_BYTES + (FRAME_HEADER_BYTES + MAX_FRAME_OVERHEAD) * MAX_BATCHES as usize;
const DISPLAY_ERROR: &str = "GoDD Unslopで返信を補正できませんでした。";

#[cfg(windows)]
#[path = "claude_display/windows_cache.rs"]
mod windows_cache;

#[derive(Deserialize)]
struct Batch {
    hook_event_name: String,
    message_id: String,
    index: u32,
    #[serde(rename = "final")]
    final_batch: bool,
    delta: String,
}

pub fn run() -> Value {
    let Ok(input) = super::read(None, MAX_HOOK_BYTES) else {
        return hook_output(DISPLAY_ERROR);
    };
    let Ok(batch) = serde_json::from_str::<Batch>(input.trim_start_matches('\u{feff}')) else {
        return hook_output(DISPLAY_ERROR);
    };
    if batch.hook_event_name != "MessageDisplay" {
        return hook_output(DISPLAY_ERROR);
    }
    let result = if batch.index == 0 && batch.final_batch {
        if let Ok(cache) = cache_path()
            && cache.is_dir()
            && let Ok(Some(_lock)) = try_cache_lock(&cache)
        {
            let _ = prune_cache(&cache);
        }
        format_prose(&batch.delta)
            .map(|text| text.into_owned())
            .map_err(io::Error::other)
    } else {
        cache_path().and_then(|cache| process_batch(&cache, &batch))
    };
    match result {
        Ok(display) => hook_output(&display),
        Err(_) if !batch.final_batch => hook_output(""),
        Err(_) => hook_output(DISPLAY_ERROR),
    }
}

fn hook_output(display: &str) -> Value {
    json!({"hookSpecificOutput": {
        "hookEventName": "MessageDisplay",
        "displayContent": display
    }})
}

fn cache_path() -> io::Result<PathBuf> {
    let base = if cfg!(windows) {
        std::env::var_os("LOCALAPPDATA").map(PathBuf::from)
    } else {
        std::env::var_os("XDG_RUNTIME_DIR")
            .filter(|value| !value.is_empty())
            .or_else(|| std::env::var_os("XDG_CACHE_HOME"))
            .filter(|value| !value.is_empty())
            .map(PathBuf::from)
            .or_else(|| std::env::var_os("HOME").map(|home| PathBuf::from(home).join(".cache")))
    };
    let base = base
        .filter(|path| path.is_absolute())
        .ok_or_else(|| io::Error::other("No private user cache directory"))?;
    Ok(base.join("GoDD-Unslop").join("claude-display"))
}

fn is_message_id(name: &str) -> bool {
    name.len() == 36
        && name.bytes().enumerate().all(|(i, byte)| match i {
            8 | 13 | 18 | 23 => byte == b'-',
            _ => byte.is_ascii_hexdigit(),
        })
}

fn pending_path(cache: &Path, message_id: &str) -> io::Result<PathBuf> {
    if !is_message_id(message_id) {
        return Err(io::Error::other("Invalid Claude message id"));
    }
    Ok(cache.join(format!("{message_id}.pending")))
}

fn create_cache(cache: &Path) -> io::Result<()> {
    let mut builder = fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(cache)?;
    let metadata = fs::symlink_metadata(cache)?;
    if !metadata.file_type().is_dir() {
        return Err(io::Error::other("Display cache is not a directory"));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if metadata.permissions().mode() & 0o077 != 0 {
            return Err(io::Error::other("Display cache is not private to the user"));
        }
    }
    Ok(())
}

fn try_cache_lock(cache: &Path) -> io::Result<Option<File>> {
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(cache.join(".lock"))?;
    match lock.try_lock() {
        Ok(()) => Ok(Some(lock)),
        Err(fs::TryLockError::WouldBlock) => Ok(None),
        Err(error) => Err(error.into()),
    }
}

fn prune_cache(cache: &Path) -> io::Result<(usize, usize)> {
    let mut pending = 0;
    let mut closed_entries = 0;
    for entry in cache.read_dir()?.flatten() {
        if !entry
            .file_name()
            .to_str()
            .and_then(|name| name.strip_suffix(".pending"))
            .is_some_and(is_message_id)
            || !entry.file_type().is_ok_and(|kind| kind.is_file())
        {
            continue;
        }
        let Ok(metadata) = entry.metadata() else {
            pending += 1;
            continue;
        };
        let closed = metadata.len() == 0;
        let max_age = if closed {
            MAX_CLOSED_AGE
        } else {
            MAX_PENDING_AGE
        };
        let expired = metadata
            .modified()
            .and_then(|modified| modified.elapsed().map_err(io::Error::other))
            .is_ok_and(|age| age > max_age);
        if expired && fs::remove_file(entry.path()).is_ok() {
            continue;
        }
        if closed {
            closed_entries += 1;
        } else {
            pending += 1;
        }
    }
    Ok((pending, closed_entries))
}

fn open_pending(path: &Path) -> io::Result<Option<File>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() => OpenOptions::new()
            .read(true)
            .write(true)
            .open(path)
            .map(Some),
        Ok(_) => Err(io::Error::other(
            "Display cache entry is not a regular file",
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn create_pending(path: &Path) -> io::Result<File> {
    let mut options = OpenOptions::new();
    options.read(true).write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    options.open(path)
}

fn close_pending(file: &File) -> io::Result<()> {
    file.set_len(0)?;
    file.set_modified(std::time::SystemTime::now())
}

fn with_cache_lock<T>(
    cache: &Path,
    deadline: Instant,
    mut wait: impl FnMut(Duration),
    mut attempt: impl FnMut(bool) -> io::Result<Option<T>>,
) -> io::Result<T> {
    loop {
        let expired = Instant::now() >= deadline;
        if let Some(_lock) = try_cache_lock(cache)?
            && let Some(result) = attempt(expired)?
        {
            return Ok(result);
        }
        if expired {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Display batches did not finish",
            ));
        }
        // Release the lock before waiting so earlier batches can still be saved.
        wait(CACHE_POLL_INTERVAL.min(deadline.saturating_duration_since(Instant::now())));
    }
}

fn process_batch(cache: &Path, batch: &Batch) -> io::Result<String> {
    let path = pending_path(cache, &batch.message_id)?;
    if batch.index >= MAX_BATCHES || batch.delta.len() > MAX_FORMAT_BYTES {
        if cache.is_dir() {
            with_cache_lock(
                cache,
                Instant::now() + CACHE_LOCK_WAIT,
                std::thread::sleep,
                |expired| {
                    if expired {
                        return Ok(None);
                    }
                    if let Some(file) = open_pending(&path)? {
                        close_pending(&file)?;
                    }
                    Ok(Some(()))
                },
            )?;
        }
        return Err(io::Error::other("Claude message exceeds the display limit"));
    }
    create_cache(cache)?;

    if batch.final_batch {
        let frames = wait_for_frames(
            cache,
            &path,
            batch.index,
            Instant::now() + BATCH_WAIT,
            std::thread::sleep,
        )?;
        return format_message(frames, &batch.delta);
    }

    #[cfg(windows)]
    let payload = windows_cache::seal(batch.delta.as_bytes())?;
    #[cfg(not(windows))]
    let payload = batch.delta.as_bytes();
    if payload.len() > batch.delta.len() + MAX_FRAME_OVERHEAD {
        return Err(io::Error::other(
            "Claude display frame exceeds the storage limit",
        ));
    }
    let mut frame = Vec::with_capacity(FRAME_HEADER_BYTES + payload.len());
    frame.extend(batch.index.to_le_bytes());
    frame.extend((payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(payload.as_ref());

    with_cache_lock(
        cache,
        Instant::now() + CACHE_LOCK_WAIT,
        std::thread::sleep,
        |expired| {
            if expired {
                return Ok(None);
            }
            let mut file = match open_pending(&path)? {
                Some(file) if file.metadata()?.len() == 0 => return Ok(Some(String::new())),
                Some(file) => file,
                None => {
                    let (pending, closed_entries) = prune_cache(cache)?;
                    if pending >= MAX_PENDING_MESSAGES
                        || pending + closed_entries >= MAX_CACHE_ENTRIES
                    {
                        return Err(io::Error::other(
                            "Too many unfinished Claude display messages",
                        ));
                    }
                    create_pending(&path)?
                }
            };
            let len = file.seek(SeekFrom::End(0))?;
            if len.saturating_add(frame.len() as u64) > MAX_PENDING_BYTES as u64 {
                close_pending(&file)?;
                return Err(io::Error::other("Claude message exceeds the display limit"));
            }
            file.write_all(&frame)?;
            Ok(Some(String::new()))
        },
    )
}

fn wait_for_frames(
    cache: &Path,
    path: &Path,
    final_index: u32,
    deadline: Instant,
    wait: impl FnMut(Duration),
) -> io::Result<Vec<Vec<u8>>> {
    let mut last_len = None;
    with_cache_lock(cache, deadline, wait, |expired| {
        let Some(mut file) = open_pending(path)? else {
            if expired {
                // A late hook must not reopen a message whose final hook gave up.
                let (pending, closed_entries) = prune_cache(cache)?;
                if pending + closed_entries < MAX_CACHE_ENTRIES {
                    create_pending(path)?;
                }
            }
            return Ok(None);
        };
        let len = file.metadata()?.len();
        if len == 0 {
            return Err(io::Error::other("Claude display message already closed"));
        }
        if expired {
            close_pending(&file)?;
            return Ok(None);
        }
        if last_len == Some(len) {
            return Ok(None);
        }

        match read_frames(&mut file, len, final_index) {
            Ok(None) => {
                last_len = Some(len);
                Ok(None)
            }
            result => {
                // Keep only an empty marker briefly to prevent late writes or duplicate finals.
                close_pending(&file)?;
                result
            }
        }
    })
}

fn read_frames(file: &mut File, len: u64, final_index: u32) -> io::Result<Option<Vec<Vec<u8>>>> {
    if len > MAX_PENDING_BYTES as u64 {
        return Err(io::Error::other(
            "Claude display cache exceeds the response limit",
        ));
    }
    let mut remaining = len as usize;
    let mut frames = vec![None; final_index as usize];
    while remaining != 0 {
        let mut header = [0; FRAME_HEADER_BYTES];
        file.read_exact(&mut header)?;
        let index = u32::from_le_bytes(header[..4].try_into().unwrap()) as usize;
        let length = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
        let slot = frames
            .get_mut(index)
            .filter(|slot| slot.is_none())
            .ok_or_else(|| io::Error::other("Unexpected or duplicate Claude display batch"))?;
        if length > MAX_FORMAT_BYTES + MAX_FRAME_OVERHEAD || FRAME_HEADER_BYTES + length > remaining
        {
            return Err(io::Error::other("Invalid Claude display frame size"));
        }
        let mut payload = vec![0; length];
        file.read_exact(&mut payload)?;
        *slot = Some(payload);
        remaining -= FRAME_HEADER_BYTES + length;
    }
    Ok(frames.into_iter().collect())
}

fn format_message(frames: Vec<Vec<u8>>, final_delta: &str) -> io::Result<String> {
    let mut text = String::new();
    for frame in frames {
        #[cfg(windows)]
        let frame = windows_cache::open(frame)?;
        if frame.len() > MAX_FORMAT_BYTES - text.len() {
            return Err(io::Error::other("Claude message exceeds the display limit"));
        }
        text.push_str(std::str::from_utf8(&frame).map_err(io::Error::other)?);
    }
    if final_delta.len() > MAX_FORMAT_BYTES - text.len() {
        return Err(io::Error::other("Claude message exceeds the display limit"));
    }
    text.push_str(final_delta);
    format_prose(&text)
        .map(|formatted| formatted.into_owned())
        .map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_the_whole_message_and_cleans_up_the_pending_file() {
        let cache = std::env::temp_dir().join(format!("unslop-display-{}", std::process::id()));
        let id = "5b2a9c8e-1f63-4d8a-b7c4-9e0d2a6f1c3b";
        let mut batch = Batch {
            hook_event_name: "MessageDisplay".into(),
            message_id: id.into(),
            index: 0,
            final_batch: false,
            delta: "確認を行いました。\n\n```text\n".into(),
        };
        assert!(process_batch(&cache, &batch).unwrap().is_empty());
        #[cfg(windows)]
        assert!(
            !fs::read(pending_path(&cache, id).unwrap())
                .unwrap()
                .windows(batch.delta.len())
                .any(|bytes| bytes == batch.delta.as_bytes())
        );
        batch.index = 1;
        batch.delta = "確認を行いました。\n```\n\n".into();
        assert!(process_batch(&cache, &batch).unwrap().is_empty());
        batch.index = 2;
        batch.final_batch = true;
        batch.delta = "設定の確認を行いました。".into();
        assert_eq!(
            process_batch(&cache, &batch).unwrap(),
            "確認しました。\n\n```text\n確認を行いました。\n```\n\n設定を確認しました。"
        );
        let pending = pending_path(&cache, id).unwrap();
        assert_eq!(fs::metadata(&pending).unwrap().len(), 0);
        fs::remove_file(pending).unwrap();
        fs::remove_file(cache.join(".lock")).unwrap();
        fs::remove_dir(cache).unwrap();
    }

    #[test]
    fn assembles_batches_in_message_order() {
        let cache =
            std::env::temp_dir().join(format!("unslop-display-order-{}", std::process::id()));
        let mut batch = Batch {
            hook_event_name: "MessageDisplay".into(),
            message_id: "3fb915e5-009a-4803-9cb2-f21d083ba9ca".into(),
            index: 0,
            final_batch: false,
            delta: "確認を行いました。\r\n\r\n".into(),
        };
        assert!(process_batch(&cache, &batch).unwrap().is_empty());
        batch.index = 2;
        batch.delta = "3回失敗した場合だけ再送します。\r\n".into();
        assert!(process_batch(&cache, &batch).unwrap().is_empty());
        batch.index = 1;
        batch.delta = "設定の確認を行いました。\r\n".into();
        assert!(process_batch(&cache, &batch).unwrap().is_empty());
        batch.index = 3;
        batch.final_batch = true;
        batch.delta.clear();
        let result = process_batch(&cache, &batch);
        let pending = pending_path(&cache, &batch.message_id).unwrap();
        assert_eq!(fs::metadata(&pending).unwrap().len(), 0);
        fs::remove_file(pending).unwrap();
        fs::remove_file(cache.join(".lock")).unwrap();
        fs::remove_dir(cache).unwrap();
        assert_eq!(
            result.unwrap(),
            "確認しました。\r\n\r\n設定を確認しました。\r\n3回失敗した場合だけ再送します。\r\n"
        );
    }

    fn batch(index: u32, final_batch: bool, delta: &str) -> Batch {
        Batch {
            hook_event_name: "MessageDisplay".into(),
            message_id: "ea57bf5c-8297-455b-a062-d01dcbb43a02".into(),
            index,
            final_batch,
            delta: delta.into(),
        }
    }

    fn isolated_cache(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!("unslop-display-{name}-{}", std::process::id()))
    }

    #[test]
    fn waits_for_a_gap_without_holding_the_lock() {
        let cache = isolated_cache("gap");
        let first = batch(0, false, "確認を行いました。\r\n");
        process_batch(&cache, &first).unwrap();
        let path = pending_path(&cache, &first.message_id).unwrap();
        let mut waited = false;
        let frames = wait_for_frames(
            &cache,
            &path,
            2,
            Instant::now() + Duration::from_secs(5),
            |_| {
                assert!(!waited);
                waited = true;
                process_batch(&cache, &batch(1, false, "3回の場合だけ再送します。\r\n")).unwrap();
            },
        )
        .unwrap();
        assert!(waited);
        assert_eq!(
            format_message(frames, "終わりました。").unwrap(),
            "確認しました。\r\n3回の場合だけ再送します。\r\n終わりました。"
        );
        assert_eq!(fs::metadata(&path).unwrap().len(), 0);
        fs::remove_dir_all(cache).unwrap();
    }

    #[test]
    fn absent_batch_expires_without_allowing_late_writes() {
        let cache = isolated_cache("missing");
        let middle = batch(1, false, "保存を行いました。");
        process_batch(&cache, &middle).unwrap();
        let path = pending_path(&cache, &middle.message_id).unwrap();

        assert_eq!(
            wait_for_frames(&cache, &path, 2, Instant::now(), |_| unreachable!())
                .unwrap_err()
                .kind(),
            io::ErrorKind::TimedOut
        );
        assert_eq!(fs::metadata(&path).unwrap().len(), 0);
        assert!(
            process_batch(&cache, &batch(0, false, "遅れました。"))
                .unwrap()
                .is_empty()
        );
        assert!(process_batch(&cache, &batch(2, true, "")).is_err());
        assert_eq!(fs::metadata(&path).unwrap().len(), 0);
        fs::remove_dir_all(cache).unwrap();
    }

    #[test]
    fn duplicate_batch_fails_without_displaying_partial_text() {
        let cache = isolated_cache("duplicate");
        let first = batch(0, false, "確認を行いました。");
        process_batch(&cache, &first).unwrap();
        process_batch(&cache, &first).unwrap();
        assert!(process_batch(&cache, &batch(1, true, "")).is_err());
        let path = pending_path(&cache, &first.message_id).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().len(), 0);
        fs::remove_dir_all(cache).unwrap();
    }

    #[test]
    fn expires_cancelled_batches() {
        let cache = isolated_cache("cancelled");
        let first = batch(0, false, "確認を行いました。");
        process_batch(&cache, &first).unwrap();
        let path = pending_path(&cache, &first.message_id).unwrap();
        let file = open_pending(&path).unwrap().unwrap();
        file.set_modified(std::time::SystemTime::now() - MAX_PENDING_AGE - Duration::from_secs(15))
            .unwrap();
        drop(file);
        let _lock = try_cache_lock(&cache).unwrap().unwrap();
        assert_eq!(prune_cache(&cache).unwrap(), (0, 0));
        assert!(!path.exists());
        drop(_lock);
        fs::remove_dir_all(cache).unwrap();
    }

    #[test]
    fn concurrent_finals_consume_the_message_once() {
        let cache = isolated_cache("concurrent-final");
        process_batch(&cache, &batch(0, false, "確認を行いました。")).unwrap();
        let final_batch = batch(1, true, "");
        let results = std::thread::scope(|scope| {
            let first = scope.spawn(|| process_batch(&cache, &final_batch));
            let second = process_batch(&cache, &final_batch);
            [first.join().unwrap(), second]
        });
        assert_eq!(results.iter().filter(|result| result.is_ok()).count(), 1);
        assert_eq!(
            results.into_iter().find_map(Result::ok).unwrap(),
            "確認しました。"
        );
        fs::remove_dir_all(cache).unwrap();
    }

    #[test]
    fn an_oversized_batch_closes_the_pending_message() {
        let cache = isolated_cache("oversized");
        process_batch(&cache, &batch(0, false, "確認を行いました。")).unwrap();
        assert!(process_batch(&cache, &batch(MAX_BATCHES, false, "")).is_err());
        assert!(process_batch(&cache, &batch(1, true, "")).is_err());
        fs::remove_dir_all(cache).unwrap();
    }

    #[test]
    fn final_batch_can_start_before_the_cache_entry_exists() {
        let cache = isolated_cache("final-first");
        create_cache(&cache).unwrap();
        let first = batch(0, false, "確認を行いました。");
        let path = pending_path(&cache, &first.message_id).unwrap();
        let mut waited = false;
        let frames = wait_for_frames(
            &cache,
            &path,
            1,
            Instant::now() + Duration::from_secs(5),
            |_| {
                assert!(!waited);
                assert!(!path.exists());
                waited = true;
                process_batch(&cache, &first).unwrap();
            },
        )
        .unwrap();
        assert!(waited);
        assert_eq!(format_message(frames, "").unwrap(), "確認しました。");
        assert_eq!(fs::metadata(&path).unwrap().len(), 0);
        fs::remove_dir_all(cache).unwrap();
    }

    #[test]
    fn final_batch_without_any_predecessors_closes_at_the_deadline() {
        let cache = isolated_cache("final-alone");
        create_cache(&cache).unwrap();
        let first = batch(0, false, "確認を行いました。");
        let path = pending_path(&cache, &first.message_id).unwrap();
        assert!(!path.exists());
        assert_eq!(
            wait_for_frames(&cache, &path, 1, Instant::now(), |_| unreachable!())
                .unwrap_err()
                .kind(),
            io::ErrorKind::TimedOut
        );
        assert_eq!(fs::metadata(&path).unwrap().len(), 0);
        process_batch(&cache, &first).unwrap();
        assert_eq!(fs::metadata(&path).unwrap().len(), 0);
        fs::remove_dir_all(cache).unwrap();
    }

    #[test]
    fn rejects_message_ids_that_could_escape_the_cache() {
        assert!(pending_path(Path::new("cache"), "../../elsewhere").is_err());
    }
}
