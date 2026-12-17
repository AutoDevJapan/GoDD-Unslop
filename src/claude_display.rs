use godd_unslop::{MAX_FORMAT_BYTES, format_prose};
use serde::Deserialize;
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    borrow::Cow,
    collections::BTreeMap,
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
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
const DIGEST_BYTES: usize = 32;
const MAX_RECEIPT_BYTES: usize = MAX_BATCHES as usize * DIGEST_BYTES;
const STAGE_PREFIX: &str = ".display-stage-";
const SINGLE_BATCH_RESERVATION: &[u8] = b"Single Claude display batch";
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
    let result = match cache_path() {
        Ok(Some(cache)) => process_batch(&cache, &batch),
        Ok(None) if batch.index == 0 && batch.final_batch && is_message_id(&batch.message_id) => {
            format_single_batch(&batch)
        }
        Ok(None) => Err(io::Error::other("No private user cache directory")),
        Err(error) => Err(error),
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

fn cache_path() -> io::Result<Option<PathBuf>> {
    let configured = |name| std::env::var_os(name).filter(|value| !value.is_empty());
    let base = if cfg!(windows) {
        configured("LOCALAPPDATA").map(PathBuf::from)
    } else {
        configured("XDG_RUNTIME_DIR")
            .or_else(|| configured("XDG_CACHE_HOME"))
            .map(PathBuf::from)
            .or_else(|| configured("HOME").map(|home| PathBuf::from(home).join(".cache")))
    };
    let Some(base) = base else {
        return Ok(None);
    };
    if !base.is_absolute() {
        return Err(io::Error::other("No private user cache directory"));
    }
    Ok(Some(base.join("GoDD-Unslop").join("claude-display")))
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
    Ok(cache.join(format!("{}.pending", message_id.to_ascii_lowercase())))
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

fn prune_cache(cache: &Path) -> io::Result<usize> {
    let mut pending = 0;
    for entry in cache.read_dir()?.flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_file()) {
            continue;
        }
        let file_name = entry.file_name();
        let Some(name) = file_name.to_str() else {
            continue;
        };
        let age = entry
            .metadata()
            .and_then(|metadata| metadata.modified())
            .and_then(|modified| modified.elapsed().map_err(io::Error::other))
            .unwrap_or_default();
        let path = entry.path();
        if name.strip_suffix(".pending").is_some_and(is_message_id) {
            if (path_exists(&path.with_extension("closed")) || age > MAX_PENDING_AGE)
                && remove_if_present(&path).is_ok()
            {
                continue;
            }
            pending += 1;
        } else if name.strip_suffix(".closed").is_some_and(is_message_id) {
            // Keep the receipt if the associated body still cannot be unlinked.
            if age > MAX_CLOSED_AGE && remove_if_present(&path.with_extension("pending")).is_ok() {
                let _ = remove_if_present(&path);
            }
        } else if name.starts_with(STAGE_PREFIX) && age > MAX_PENDING_AGE {
            let _ = remove_if_present(&path);
        }
    }
    Ok(pending)
}

fn path_exists(path: &Path) -> bool {
    // An unreadable receipt must not let a writer reopen its batch cache.
    !matches!(fs::symlink_metadata(path), Err(error) if error.kind() == io::ErrorKind::NotFound)
}

fn remove_if_present(path: &Path) -> io::Result<()> {
    match fs::remove_file(path) {
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
        result => result,
    }
}

fn open_cache_file(path: &Path) -> io::Result<Option<File>> {
    match fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_file() => File::open(path).map(Some),
        Ok(_) => Err(io::Error::other(
            "Display cache entry is not a regular file",
        )),
        Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(error) => Err(error),
    }
}

fn read_cache_bytes(file: File, limit: usize) -> io::Result<Vec<u8>> {
    if file.metadata()?.len() > limit as u64 {
        return Err(io::Error::other(
            "Claude display cache exceeds the response limit",
        ));
    }
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    if bytes.len() > limit {
        return Err(io::Error::other(
            "Claude display cache exceeds the response limit",
        ));
    }
    Ok(bytes)
}

fn read_cache_file(path: &Path, limit: usize) -> io::Result<Option<Vec<u8>>> {
    open_cache_file(path)?
        .map(|file| read_cache_bytes(file, limit))
        .transpose()
}

fn publish_cache_file(path: &Path, bytes: &[u8], replace: bool) -> io::Result<bool> {
    let parent = path.parent().expect("cache file has a parent");
    let mut staging = tempfile::Builder::new()
        .prefix(STAGE_PREFIX)
        .tempfile_in(parent)?;
    staging.write_all(bytes)?;
    if replace {
        staging.persist(path).map_err(|error| error.error)?;
        return Ok(true);
    }
    match staging.persist_noclobber(path) {
        Ok(_) => Ok(true),
        Err(error) if error.error.kind() == io::ErrorKind::AlreadyExists => Ok(false),
        Err(error) => Err(error.error),
    }
}

fn with_cache_lock<T>(
    cache: &Path,
    deadline: Instant,
    mut wait: impl FnMut(Duration),
    mut attempt: impl FnMut() -> io::Result<Option<T>>,
) -> io::Result<T> {
    while Instant::now() < deadline {
        if let Some(_lock) = try_cache_lock(cache)?
            && let Some(result) = attempt()?
        {
            return Ok(result);
        }
        // Release the lock before waiting so earlier batches can still be saved.
        wait(CACHE_POLL_INTERVAL.min(deadline.saturating_duration_since(Instant::now())));
    }
    Err(io::Error::new(
        io::ErrorKind::TimedOut,
        "Display batches did not finish",
    ))
}

fn replay_output(batch: &Batch, receipt: &[u8]) -> io::Result<String> {
    if receipt.is_empty() {
        return Ok(if batch.final_batch { DISPLAY_ERROR } else { "" }.into());
    }
    let digests = unseal(receipt)?;
    if digests.is_empty() || digests.len() % DIGEST_BYTES != 0 || digests.len() > MAX_RECEIPT_BYTES
    {
        return Err(io::Error::other("Invalid Claude display receipt"));
    }
    let final_index = digests.len() / DIGEST_BYTES - 1;
    let index = batch.index as usize;
    let digest = Sha256::digest(batch.delta.as_bytes());
    let exact_replay = index <= final_index
        && batch.final_batch == (index == final_index)
        && digests[index * DIGEST_BYTES..(index + 1) * DIGEST_BYTES] == digest[..];
    Ok(if exact_replay { "" } else { DISPLAY_ERROR }.into())
}

fn read_receipt(path: &Path, batch: &Batch) -> io::Result<Option<String>> {
    read_cache_file(path, MAX_RECEIPT_BYTES + MAX_FRAME_OVERHEAD)?
        .map(|receipt| replay_output(batch, &receipt))
        .transpose()
}

fn seal(bytes: &[u8]) -> io::Result<Vec<u8>> {
    #[cfg(windows)]
    let payload = windows_cache::seal(bytes)?;
    #[cfg(not(windows))]
    let payload = bytes.to_vec();
    if payload.len() > bytes.len() + MAX_FRAME_OVERHEAD {
        return Err(io::Error::other(
            "Claude display frame exceeds the storage limit",
        ));
    }
    Ok(payload)
}

fn unseal(payload: &[u8]) -> io::Result<Cow<'_, [u8]>> {
    #[cfg(windows)]
    {
        windows_cache::open(payload).map(Cow::Owned)
    }
    #[cfg(not(windows))]
    {
        Ok(Cow::Borrowed(payload))
    }
}

fn process_batch(cache: &Path, batch: &Batch) -> io::Result<String> {
    let path = pending_path(cache, &batch.message_id)?;
    let receipt = path.with_extension("closed");
    create_cache(cache)?;
    if let Some(display) = read_receipt(&receipt, batch)? {
        if path_exists(&path)
            && let Ok(Some(_lock)) = try_cache_lock(cache)
            && path_exists(&receipt)
        {
            let _ = remove_if_present(&path);
        }
        return Ok(display);
    }
    if batch.index >= MAX_BATCHES || batch.delta.len() > MAX_FORMAT_BYTES {
        return close_failed_message(cache, &path, &receipt, batch);
    }
    if batch.final_batch {
        if batch.index == 0 {
            return finish_single_batch(cache, &path, &receipt, batch);
        }
        return finish_message(
            cache,
            &path,
            &receipt,
            batch,
            Instant::now() + BATCH_WAIT,
            std::thread::sleep,
        );
    }
    store_batch(cache, &path, &receipt, batch)
}

fn finish_single_batch(
    cache: &Path,
    path: &Path,
    receipt: &Path,
    batch: &Batch,
) -> io::Result<String> {
    let display = format_single_batch(batch)?;
    let digests = seal(&Sha256::digest(batch.delta.as_bytes()))?;

    // The reservation and the first multipart snapshot compete for the same name.
    // A complete single batch does not need the shared lock to claim that name.
    if !publish_cache_file(path, SINGLE_BATCH_RESERVATION, false)? {
        if let Some(display) = read_receipt(receipt, batch)? {
            return Ok(display);
        }
        if let Some(existing) = read_cache_file(path, MAX_PENDING_BYTES)?
            && existing != SINGLE_BATCH_RESERVATION
        {
            return close_failed_message(cache, path, receipt, batch);
        }
    }

    let published = publish_cache_file(receipt, &digests, false)?;
    let _ = remove_if_present(path);
    if let Ok(Some(_lock)) = try_cache_lock(cache) {
        let _ = prune_cache(cache);
    }
    if published {
        return Ok(display);
    }
    read_receipt(receipt, batch)?
        .ok_or_else(|| io::Error::other("Claude display receipt disappeared"))
}

fn format_single_batch(batch: &Batch) -> io::Result<String> {
    format_prose(&batch.delta)
        .map(|text| text.into_owned())
        .map_err(io::Error::other)
}

fn reject_conflicting_batch(path: &Path, receipt: &Path, batch: &Batch) -> io::Result<String> {
    let published = publish_cache_file(receipt, &[], false)?;
    let _ = remove_if_present(path);
    if published {
        return Ok(String::new());
    }
    read_receipt(receipt, batch)?
        .ok_or_else(|| io::Error::other("Claude display receipt disappeared"))
}

fn store_batch(cache: &Path, path: &Path, receipt: &Path, batch: &Batch) -> io::Result<String> {
    let payload = seal(batch.delta.as_bytes())?;
    with_cache_lock(
        cache,
        Instant::now() + CACHE_LOCK_WAIT,
        std::thread::sleep,
        || {
            if let Some(display) = read_receipt(receipt, batch)? {
                let _ = remove_if_present(path);
                return Ok(Some(display));
            }
            let current = read_cache_file(path, MAX_PENDING_BYTES)?;
            if current.is_none() && prune_cache(cache)? >= MAX_PENDING_MESSAGES {
                return Err(io::Error::other(
                    "Too many unfinished Claude display messages",
                ));
            }
            if current.as_deref() == Some(SINGLE_BATCH_RESERVATION) {
                return reject_conflicting_batch(path, receipt, batch).map(Some);
            }
            let replace = current.is_some();
            let mut bytes = current.unwrap_or_default();
            let frames = index_frames(&bytes)?;
            if let Some(existing) = frames.get(&batch.index) {
                if unseal(existing)?.as_ref() != batch.delta.as_bytes() {
                    let _ = publish_cache_file(receipt, &[], false)?;
                    let _ = remove_if_present(path);
                }
                return Ok(Some(String::new()));
            }
            if bytes.len() + FRAME_HEADER_BYTES + payload.len() > MAX_PENDING_BYTES {
                let _ = publish_cache_file(receipt, &[], false)?;
                let _ = remove_if_present(path);
                return Ok(Some(String::new()));
            }

            bytes.extend(batch.index.to_le_bytes());
            bytes.extend((payload.len() as u32).to_le_bytes());
            bytes.extend_from_slice(&payload);
            // Replace the cache name. Never append to or truncate an existing file.
            if !publish_cache_file(path, &bytes, replace)? {
                return reject_conflicting_batch(path, receipt, batch).map(Some);
            }

            // A final hook can record failure independently while this lock is held.
            if let Some(display) = read_receipt(receipt, batch)? {
                let _ = remove_if_present(path);
                return Ok(Some(display));
            }
            Ok(Some(String::new()))
        },
    )
}

fn close_failed_message(
    cache: &Path,
    path: &Path,
    receipt: &Path,
    batch: &Batch,
) -> io::Result<String> {
    // Publish even when the cache lock is still held. A writer must observe the
    // receipt before it can create another snapshot for this message.
    let published = publish_cache_file(receipt, &[], false)?;
    if let Ok(Some(_lock)) = try_cache_lock(cache)
        && path_exists(receipt)
    {
        let _ = remove_if_present(path);
    }
    if published {
        return Ok(if batch.final_batch { DISPLAY_ERROR } else { "" }.into());
    }
    read_receipt(receipt, batch)?
        .ok_or_else(|| io::Error::other("Claude display receipt disappeared"))
}

enum FinishedMessage {
    New(String),
    Replay(String),
}

fn finish_message(
    cache: &Path,
    path: &Path,
    receipt: &Path,
    batch: &Batch,
    deadline: Instant,
    wait: impl FnMut(Duration),
) -> io::Result<String> {
    let mut last_len = None;
    let result = with_cache_lock(cache, deadline, wait, || {
        if let Some(display) = read_receipt(receipt, batch)? {
            let _ = remove_if_present(path);
            return Ok(Some(FinishedMessage::Replay(display)));
        }
        if last_len.is_none() {
            let _ = prune_cache(cache);
        }
        let file = open_cache_file(path)?;
        let len = file
            .as_ref()
            .map(File::metadata)
            .transpose()?
            .map_or(0, |m| m.len());
        if last_len == Some(len) {
            return Ok(None);
        }
        let bytes = file
            .map(|file| read_cache_bytes(file, MAX_PENDING_BYTES))
            .transpose()?
            .unwrap_or_default();
        let frames = index_frames(&bytes)?;
        if frames
            .last_key_value()
            .is_some_and(|(last, _)| *last >= batch.index)
        {
            return Err(io::Error::other("Unexpected Claude display batch"));
        }
        if frames.len() != batch.index as usize {
            last_len = Some(len);
            return Ok(None);
        }

        let (text, digests) = assemble_message(frames, &batch.delta)?;
        let digests = seal(&digests)?;
        if Instant::now() >= deadline {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "Display batches did not finish",
            ));
        }
        let published = publish_cache_file(receipt, &digests, false)?;
        let _ = remove_if_present(path);
        if published {
            Ok(Some(FinishedMessage::New(text)))
        } else {
            read_receipt(receipt, batch).map(|value| value.map(FinishedMessage::Replay))
        }
    });
    match result {
        Ok(FinishedMessage::New(text)) => format_prose(&text)
            .map(|value| value.into_owned())
            .map_err(io::Error::other),
        Ok(FinishedMessage::Replay(display)) => Ok(display),
        Err(_) => close_failed_message(cache, path, receipt, batch),
    }
}

fn index_frames(mut bytes: &[u8]) -> io::Result<BTreeMap<u32, &[u8]>> {
    let mut frames = BTreeMap::new();
    while !bytes.is_empty() {
        let (header, body) = bytes
            .split_at_checked(FRAME_HEADER_BYTES)
            .ok_or_else(|| io::Error::other("Incomplete Claude display frame"))?;
        let index = u32::from_le_bytes(header[..4].try_into().unwrap());
        let length = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
        let (payload, remaining) = body
            .split_at_checked(length)
            .ok_or_else(|| io::Error::other("Incomplete Claude display frame"))?;
        if index >= MAX_BATCHES
            || length > MAX_FORMAT_BYTES + MAX_FRAME_OVERHEAD
            || frames.insert(index, payload).is_some()
        {
            return Err(io::Error::other(
                "Unexpected or duplicate Claude display batch",
            ));
        }
        bytes = remaining;
    }
    Ok(frames)
}

fn assemble_message(
    frames: BTreeMap<u32, &[u8]>,
    final_delta: &str,
) -> io::Result<(String, Vec<u8>)> {
    let mut text = String::new();
    let mut digests = Vec::with_capacity((frames.len() + 1) * DIGEST_BYTES);
    for payload in frames.into_values() {
        let body = unseal(payload)?;
        if body.len() > MAX_FORMAT_BYTES - text.len() {
            return Err(io::Error::other("Claude message exceeds the display limit"));
        }
        text.push_str(std::str::from_utf8(body.as_ref()).map_err(io::Error::other)?);
        digests.extend_from_slice(&Sha256::digest(body.as_ref()));
    }
    if final_delta.len() > MAX_FORMAT_BYTES - text.len() {
        return Err(io::Error::other("Claude message exceeds the display limit"));
    }
    text.push_str(final_delta);
    digests.extend_from_slice(&Sha256::digest(final_delta.as_bytes()));
    Ok((text, digests))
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
        if cfg!(windows) {
            assert!(
                !fs::read(pending_path(&cache, id).unwrap())
                    .unwrap()
                    .windows(batch.delta.len())
                    .any(|bytes| bytes == batch.delta.as_bytes())
            );
        }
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
        assert!(!pending.exists());
        fs::remove_file(pending.with_extension("closed")).unwrap();
        fs::remove_file(cache.join(".lock")).unwrap();
        fs::remove_dir(cache).unwrap();
    }

    #[test]
    fn assembles_batches_in_message_order() {
        let root = isolated_cache();
        let cache = root.path().join("cache");
        let first = batch(0, false, "確認を行いました。\r\n\r\n");
        process_batch(&cache, &first).unwrap();
        process_batch(
            &cache,
            &batch(2, false, "3回失敗した場合だけ再送します。\r\n"),
        )
        .unwrap();
        process_batch(&cache, &batch(1, false, "設定の確認を行いました。\r\n")).unwrap();
        assert_eq!(
            process_batch(&cache, &batch(3, true, "")).unwrap(),
            "確認しました。\r\n\r\n設定を確認しました。\r\n3回失敗した場合だけ再送します。\r\n"
        );
        assert!(!pending(&cache).exists());
        assert!(receipt(&cache).is_file());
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

    fn isolated_cache() -> tempfile::TempDir {
        let root = tempfile::tempdir().unwrap();
        create_cache(&root.path().join("cache")).unwrap();
        root
    }

    fn pending(cache: &Path) -> PathBuf {
        pending_path(cache, &batch(0, false, "").message_id).unwrap()
    }

    fn receipt(cache: &Path) -> PathBuf {
        pending(cache).with_extension("closed")
    }

    fn finish(
        cache: &Path,
        batch: &Batch,
        deadline: Instant,
        wait: impl FnMut(Duration),
    ) -> String {
        finish_message(
            cache,
            &pending(cache),
            &receipt(cache),
            batch,
            deadline,
            wait,
        )
        .unwrap()
    }

    #[test]
    fn waits_for_a_gap_without_holding_the_lock() {
        let root = isolated_cache();
        let cache = root.path().join("cache");
        process_batch(&cache, &batch(0, false, "確認を行いました。\r\n")).unwrap();
        let mut waited = false;
        let text = finish(
            &cache,
            &batch(2, true, "終わりました。"),
            Instant::now() + BATCH_WAIT,
            |_| {
                assert!(!waited);
                waited = true;
                process_batch(&cache, &batch(1, false, "3回の場合だけ再送します。\r\n")).unwrap();
            },
        );
        assert!(waited);
        assert_eq!(
            text,
            "確認しました。\r\n3回の場合だけ再送します。\r\n終わりました。"
        );
        assert!(!pending(&cache).exists());
    }

    #[test]
    fn final_batch_can_start_before_the_cache_entry_exists() {
        let root = isolated_cache();
        let cache = root.path().join("cache");
        let mut waited = false;
        let text = finish(
            &cache,
            &batch(1, true, ""),
            Instant::now() + BATCH_WAIT,
            |_| {
                assert!(!waited);
                assert!(!pending(&cache).exists());
                waited = true;
                process_batch(&cache, &batch(0, false, "確認を行いました。")).unwrap();
            },
        );
        assert!(waited);
        assert_eq!(text, "確認しました。");
        assert!(!pending(&cache).exists());
    }

    #[test]
    fn missing_batches_close_with_or_without_predecessors() {
        for some_batches in [false, true] {
            let root = isolated_cache();
            let cache = root.path().join("cache");
            if some_batches {
                process_batch(&cache, &batch(1, false, "保存を行いました。")).unwrap();
            }
            let final_batch = batch(2, true, "");
            assert_eq!(
                finish(&cache, &final_batch, Instant::now(), |_| unreachable!()),
                DISPLAY_ERROR
            );
            assert!(!pending(&cache).exists());
            assert!(fs::read(receipt(&cache)).unwrap().is_empty());
            assert_eq!(
                process_batch(&cache, &batch(0, false, "遅れました。")).unwrap(),
                ""
            );
            assert!(!pending(&cache).exists());
        }
    }

    #[test]
    fn deadline_records_failure_even_when_the_cache_lock_is_busy() {
        let root = isolated_cache();
        let cache = root.path().join("cache");
        for some_batches in [false, true] {
            if some_batches {
                process_batch(&cache, &batch(0, false, "確認を行いました。")).unwrap();
            }
            let lock = try_cache_lock(&cache).unwrap().unwrap();
            let final_batch = batch(2, true, "");
            assert_eq!(
                finish(
                    &cache,
                    &final_batch,
                    Instant::now() + Duration::from_millis(20),
                    std::thread::sleep
                ),
                DISPLAY_ERROR
            );
            assert!(fs::read(receipt(&cache)).unwrap().is_empty());
            drop(lock);

            for index in [0, 1] {
                assert_eq!(
                    process_batch(&cache, &batch(index, false, "遅れました。")).unwrap(),
                    ""
                );
            }
            assert!(!pending(&cache).exists());
            assert_eq!(process_batch(&cache, &final_batch).unwrap(), DISPLAY_ERROR);
            fs::remove_file(receipt(&cache)).unwrap();
        }
    }

    #[test]
    fn identical_middle_and_final_retries_do_not_repeat_output() {
        let root = isolated_cache();
        let cache = root.path().join("cache");
        let first = batch(0, false, "確認を行いました。");
        let final_batch = batch(1, true, "3回失敗した場合だけ再送します。");
        for _ in 0..2 {
            assert_eq!(process_batch(&cache, &first).unwrap(), "");
        }
        assert_eq!(
            process_batch(&cache, &final_batch).unwrap(),
            "確認しました。3回失敗した場合だけ再送します。"
        );
        assert_eq!(process_batch(&cache, &first).unwrap(), "");
        assert_eq!(process_batch(&cache, &final_batch).unwrap(), "");
        assert_eq!(
            process_batch(&cache, &batch(0, false, "矛盾した本文。")).unwrap(),
            DISPLAY_ERROR
        );
        assert_eq!(
            process_batch(&cache, &batch(1, true, "矛盾した末尾。")).unwrap(),
            DISPLAY_ERROR
        );
        assert!(!pending(&cache).exists());
    }

    #[test]
    fn conflicting_middle_invalidates_the_message() {
        let root = isolated_cache();
        let cache = root.path().join("cache");
        process_batch(&cache, &batch(0, false, "確認を行いました。")).unwrap();
        process_batch(&cache, &batch(0, false, "異なる本文。")).unwrap();
        assert_eq!(
            process_batch(&cache, &batch(1, true, "")).unwrap(),
            DISPLAY_ERROR
        );
        assert!(!pending(&cache).exists());
    }

    #[test]
    fn concurrent_finals_display_once_for_split_and_single_messages() {
        for index in [0, 1] {
            let root = isolated_cache();
            let cache = root.path().join("cache");
            if index == 1 {
                process_batch(&cache, &batch(0, false, "確認を行いました。")).unwrap();
            }
            let final_batch = batch(
                index,
                true,
                if index == 0 {
                    "確認を行いました。"
                } else {
                    ""
                },
            );
            let mut results = std::thread::scope(|scope| {
                let first = scope.spawn(|| process_batch(&cache, &final_batch));
                let second = process_batch(&cache, &final_batch).unwrap();
                [first.join().unwrap().unwrap(), second]
            });
            results.sort();
            assert_eq!(results, ["", "確認しました。"]);
            assert!(!pending(&cache).exists());
        }
    }

    #[test]
    fn linked_cache_files_are_never_mutated() {
        let root = isolated_cache();
        let cache = root.path().join("cache");
        let outside = root.path().join("outside");
        let original = b"Keep the original bytes.\r\n";
        fs::write(&outside, original).unwrap();
        fs::hard_link(&outside, pending(&cache)).unwrap();

        assert_eq!(
            process_batch(&cache, &batch(1, true, "")).unwrap(),
            DISPLAY_ERROR
        );
        assert!(!pending(&cache).exists());
        assert_eq!(fs::read(&outside).unwrap(), original);

        fs::remove_file(receipt(&cache)).unwrap();
        process_batch(&cache, &batch(0, false, "確認を行いました。")).unwrap();
        let snapshot = root.path().join("snapshot");
        fs::hard_link(pending(&cache), &snapshot).unwrap();
        let original_snapshot = fs::read(&snapshot).unwrap();
        process_batch(&cache, &batch(1, false, "最後の中間バッチ。")).unwrap();
        assert_eq!(fs::read(&snapshot).unwrap(), original_snapshot);
        process_batch(&cache, &batch(2, true, "")).unwrap();
        assert!(!pending(&cache).exists());
        assert_eq!(fs::read(&snapshot).unwrap(), original_snapshot);
    }

    #[test]
    fn expires_cancelled_batches_and_completed_receipts() {
        let root = isolated_cache();
        let cache = root.path().join("cache");
        process_batch(&cache, &batch(0, false, "確認を行いました。")).unwrap();
        let pending = pending(&cache);
        OpenOptions::new()
            .write(true)
            .open(&pending)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - MAX_PENDING_AGE - Duration::from_secs(15))
            .unwrap();
        assert_eq!(prune_cache(&cache).unwrap(), 0);
        assert!(!pending.exists());
        process_batch(&cache, &batch(0, true, "保存を行いました。")).unwrap();
        let receipt = receipt(&cache);
        OpenOptions::new()
            .write(true)
            .open(&receipt)
            .unwrap()
            .set_modified(std::time::SystemTime::now() - MAX_CLOSED_AGE - Duration::from_secs(15))
            .unwrap();
        assert_eq!(prune_cache(&cache).unwrap(), 0);
        assert!(!receipt.exists());
    }

    #[test]
    fn concurrent_messages_keep_their_batches_separate() {
        let root = isolated_cache();
        let cache = root.path().join("cache");
        process_batch(&cache, &batch(0, false, "確認を行いました。")).unwrap();
        let mut other = batch(0, true, "設定の確認を行いました。");
        other.message_id = "5b2a9c8e-1f63-4d8a-b7c4-9e0d2a6f1c3b".into();
        let mut waited = false;
        let display = finish(
            &cache,
            &batch(2, true, "."),
            Instant::now() + BATCH_WAIT,
            |_| {
                assert!(!waited);
                waited = true;
                assert_eq!(
                    process_batch(&cache, &other).unwrap(),
                    "設定を確認しました。"
                );
                process_batch(&cache, &batch(1, false, "3回だけ再送します")).unwrap();
            },
        );
        assert!(waited);
        assert_eq!(display, "確認しました。3回だけ再送します.");
    }

    #[test]
    fn single_final_conflicts_with_existing_split_batches() {
        let root = isolated_cache();
        let cache = root.path().join("cache");
        process_batch(&cache, &batch(0, false, "確認を行いました。")).unwrap();
        let lock = try_cache_lock(&cache).unwrap().unwrap();
        let single = batch(0, true, "異なる本文。");
        assert_eq!(process_batch(&cache, &single).unwrap(), DISPLAY_ERROR);
        assert!(fs::read(receipt(&cache)).unwrap().is_empty());
        drop(lock);
        assert_eq!(
            process_batch(&cache, &batch(1, false, "遅れました。")).unwrap(),
            ""
        );
        assert_eq!(
            process_batch(&cache, &batch(2, true, "")).unwrap(),
            DISPLAY_ERROR
        );
        assert!(!pending(&cache).exists());
    }

    #[test]
    fn split_writer_cannot_overwrite_a_single_batch_reservation() {
        let root = isolated_cache();
        let cache = root.path().join("cache");
        assert!(publish_cache_file(&pending(&cache), SINGLE_BATCH_RESERVATION, false).unwrap());
        assert_eq!(
            process_batch(&cache, &batch(0, false, "分割された本文。")).unwrap(),
            ""
        );
        assert!(fs::read(receipt(&cache)).unwrap().is_empty());
        assert!(!pending(&cache).exists());
        assert_eq!(
            process_batch(&cache, &batch(0, true, "確認を行いました。")).unwrap(),
            DISPLAY_ERROR
        );
    }

    #[test]
    fn an_oversized_batch_closes_the_pending_message() {
        let root = isolated_cache();
        let cache = root.path().join("cache");
        process_batch(&cache, &batch(0, false, "確認を行いました。")).unwrap();
        process_batch(&cache, &batch(MAX_BATCHES, false, "")).unwrap();
        assert_eq!(
            process_batch(&cache, &batch(1, true, "")).unwrap(),
            DISPLAY_ERROR
        );
        assert!(!pending(&cache).exists());
    }

    #[test]
    fn rejects_message_ids_that_could_escape_the_cache() {
        assert!(pending_path(Path::new("cache"), "../../elsewhere").is_err());
    }
}
