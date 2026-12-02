use godd_unslop::{MAX_FORMAT_BYTES, format_prose};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::Duration,
};

const MAX_HOOK_BYTES: usize = MAX_FORMAT_BYTES * 6 + 4096;
const MAX_PENDING_AGE: Duration = Duration::from_secs(60 * 60);
const FRAME_HEADER_BYTES: usize = 8;
const MAX_BATCHES: u32 = 2048;
const MAX_PENDING_MESSAGES: usize = 32;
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
        {
            let _ = maintain_cache(&cache);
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

fn maintain_cache(cache: &Path) -> io::Result<Option<(File, usize)>> {
    let lock = OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(cache.join(".lock"))?;
    match lock.try_lock() {
        Ok(()) => {}
        Err(fs::TryLockError::WouldBlock) => return Ok(None),
        Err(error) => return Err(error.into()),
    }
    let mut pending = 0;
    for entry in cache.read_dir()?.flatten() {
        let name = entry.file_name();
        if name
            .to_str()
            .and_then(|name| name.strip_suffix(".pending"))
            .is_some_and(is_message_id)
            && entry.file_type().is_ok_and(|kind| kind.is_file())
        {
            let expired = entry
                .metadata()
                .and_then(|metadata| metadata.modified())
                .and_then(|modified| modified.elapsed().map_err(io::Error::other))
                .is_ok_and(|age| age > MAX_PENDING_AGE);
            if !expired || fs::remove_file(entry.path()).is_err() {
                pending += 1;
            }
        }
    }
    Ok(Some((lock, pending)))
}

fn process_batch(cache: &Path, batch: &Batch) -> io::Result<String> {
    let path = pending_path(cache, &batch.message_id)?;
    if batch.index >= MAX_BATCHES || batch.delta.len() > MAX_FORMAT_BYTES {
        let _ = fs::remove_file(&path);
        return Err(io::Error::other("Claude message exceeds the display limit"));
    }
    if batch.final_batch {
        // Claude waits for the hook's response before starting the next batch.
        let result = read_message(&path, batch);
        let _ = fs::remove_file(&path);
        let text = result?;
        return format_prose(&text)
            .map(|formatted| formatted.into_owned())
            .map_err(io::Error::other);
    }
    let _cache_lock = if batch.index == 0 {
        create_cache(cache)?;
        let deadline = std::time::Instant::now() + Duration::from_millis(500);
        let (lock, pending) = loop {
            if let Some(cache) = maintain_cache(cache)? {
                break cache;
            }
            if std::time::Instant::now() >= deadline {
                return Err(io::Error::other("Display cache is busy"));
            }
            std::thread::sleep(Duration::from_millis(10));
        };
        if pending >= MAX_PENDING_MESSAGES {
            return Err(io::Error::other(
                "Too many unfinished Claude display messages",
            ));
        }
        Some(lock)
    } else {
        None
    };
    let mut options = OpenOptions::new();
    options.append(true).create_new(batch.index == 0);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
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
    let mut file = options.open(path)?;
    let length = file.metadata()?.len();
    if length + (payload.len() + FRAME_HEADER_BYTES) as u64 > MAX_PENDING_BYTES as u64 {
        return Err(io::Error::other("Claude message exceeds the display limit"));
    }
    let mut frame = Vec::with_capacity(FRAME_HEADER_BYTES + payload.len());
    frame.extend(batch.index.to_le_bytes());
    frame.extend((payload.len() as u32).to_le_bytes());
    frame.extend_from_slice(payload.as_ref());
    file.write_all(&frame)?;
    Ok(String::new())
}

fn read_message(path: &Path, final_batch: &Batch) -> io::Result<String> {
    let mut file = File::open(path)?;
    if file.metadata()?.len() > MAX_PENDING_BYTES as u64 {
        return Err(io::Error::other(
            "Claude display cache exceeds the response limit",
        ));
    }
    let mut text = String::new();
    for index in 0..final_batch.index {
        let mut header = [0; FRAME_HEADER_BYTES];
        file.read_exact(&mut header)?;
        let actual = u32::from_le_bytes(header[..4].try_into().unwrap());
        let length = u32::from_le_bytes(header[4..].try_into().unwrap()) as usize;
        if index != actual || length > MAX_FORMAT_BYTES - text.len() + MAX_FRAME_OVERHEAD {
            return Err(io::Error::other("Incomplete Claude display message"));
        }
        let mut payload = vec![0; length];
        file.read_exact(&mut payload)?;
        #[cfg(windows)]
        let payload = windows_cache::open(payload)?;
        if payload.len() > MAX_FORMAT_BYTES - text.len() {
            return Err(io::Error::other(
                "Claude display message exceeds the response limit",
            ));
        }
        text.push_str(std::str::from_utf8(&payload).map_err(io::Error::other)?);
    }
    if file.read(&mut [0])? != 0 || final_batch.delta.len() > MAX_FORMAT_BYTES - text.len() {
        return Err(io::Error::other("Invalid Claude display message"));
    }
    text.push_str(&final_batch.delta);
    Ok(text)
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
        assert!(!pending_path(&cache, id).unwrap().exists());
        fs::remove_file(cache.join(".lock")).unwrap();
        fs::remove_dir(cache).unwrap();
    }

    #[test]
    fn rejects_message_ids_that_could_escape_the_cache() {
        assert!(pending_path(Path::new("cache"), "../../elsewhere").is_err());
    }
}
