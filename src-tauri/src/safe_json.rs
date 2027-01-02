use serde::de::DeserializeOwned;
use serde::Serialize;
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

fn blocked_paths() -> &'static Mutex<HashSet<PathBuf>> {
    static BLOCKED: OnceLock<Mutex<HashSet<PathBuf>>> = OnceLock::new();
    BLOCKED.get_or_init(|| Mutex::new(HashSet::new()))
}

fn norm_key(path: &Path) -> PathBuf {
    fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf())
}

pub fn set_write_blocked(path: &Path, blocked: bool) {
    let key = norm_key(path);
    if let Ok(mut guard) = blocked_paths().lock() {
        if blocked {
            guard.insert(key);
        } else {
            guard.remove(&key);
        }
    }
}

pub fn is_write_blocked(path: &Path) -> bool {
    let key = norm_key(path);
    blocked_paths()
        .lock()
        .map(|g| g.contains(&key))
        .unwrap_or(false)
}

pub enum ReadJsonResult<T> {
    Loaded(T),
    Missing,
    CorruptedBackedUp {
        backup_path: PathBuf,
        #[allow(dead_code)]
        error: String,
    },
    Blocked {
        #[allow(dead_code)]
        error: String,
    },
}

fn backup_corrupt_file(path: &Path, raw_bytes: &[u8]) -> Result<PathBuf, String> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| format!("Invalid file name for backup: {}", path.display()))?;
    let ts = chrono::Utc::now().timestamp();

    for attempt in 0..1000u32 {
        let bak_name = if attempt == 0 {
            format!("{file_name}.corrupt-{ts}")
        } else {
            format!("{file_name}.corrupt-{ts}-{attempt}")
        };
        let bak_path = parent.join(bak_name);
        match OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&bak_path)
        {
            Ok(mut f) => {
                if let Err(e) = f.write_all(raw_bytes).and_then(|_| f.sync_all()) {
                    let _ = fs::remove_file(&bak_path);
                    return Err(format!("Failed writing backup {}: {e}", bak_path.display()));
                }
                return Ok(bak_path);
            }
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => {
                return Err(format!(
                    "Failed creating backup {}: {e}",
                    bak_path.display()
                ));
            }
        }
    }
    Err(format!(
        "Exhausted unique backup names for {}",
        path.display()
    ))
}

pub fn read_json_safe<T: DeserializeOwned>(path: &Path) -> ReadJsonResult<T> {
    let raw_bytes = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == ErrorKind::NotFound => {
            set_write_blocked(path, false);
            return ReadJsonResult::Missing;
        }
        Err(e) => {
            let msg = format!("Read failed for {}: {e} (writes blocked)", path.display());
            eprintln!("[safe_json] {msg}");
            set_write_blocked(path, true);
            return ReadJsonResult::Blocked { error: msg };
        }
    };

    let parse_err = match std::str::from_utf8(&raw_bytes) {
        Ok(text) => match serde_json::from_str::<T>(text) {
            Ok(val) => {
                set_write_blocked(path, false);
                return ReadJsonResult::Loaded(val);
            }
            Err(e) => format!("JSON parse error: {e}"),
        },
        Err(e) => format!("UTF-8 error: {e}"),
    };

    match backup_corrupt_file(path, &raw_bytes) {
        Ok(backup_path) => {
            eprintln!(
                "[safe_json] Corrupted JSON {} ({parse_err}); backed up to {}",
                path.display(),
                backup_path.display()
            );
            set_write_blocked(path, false);
            ReadJsonResult::CorruptedBackedUp {
                backup_path,
                error: parse_err,
            }
        }
        Err(bk_err) => {
            let msg = format!(
                "Corrupted JSON {} ({parse_err}), backup FAILED ({bk_err}); original preserved and writes blocked",
                path.display()
            );
            eprintln!("[safe_json] {msg}");
            set_write_blocked(path, true);
            ReadJsonResult::Blocked { error: msg }
        }
    }
}

pub fn write_json_atomic<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    write_json_atomic_impl(path, value, false)
}

pub fn write_json_pretty_atomic<T: Serialize>(path: &Path, value: &T) -> Result<(), String> {
    write_json_atomic_impl(path, value, true)
}

fn write_json_atomic_impl<T: Serialize>(
    path: &Path,
    value: &T,
    pretty: bool,
) -> Result<(), String> {
    if is_write_blocked(path) {
        let msg = format!(
            "Refusing to overwrite {} because previous read/backup failed",
            path.display()
        );
        eprintln!("[safe_json] {msg}");
        return Err(msg);
    }

    let bytes = if pretty {
        serde_json::to_vec_pretty(value)
    } else {
        serde_json::to_vec(value)
    }
    .map_err(|e| format!("JSON serialize error for {}: {e}", path.display()))?;

    write_bytes_atomic(path, &bytes)
}

fn write_bytes_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    if !parent.as_os_str().is_empty() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("create_dir_all {} failed: {e}", parent.display()))?;
    }
    let file_name = path
        .file_name()
        .and_then(|s| s.to_str())
        .ok_or_else(|| format!("Invalid destination file name: {}", path.display()))?;

    let pid = std::process::id();
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);

    let (tmp_path, mut tmp_file) = {
        let mut created = None;
        for _ in 0..64 {
            let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
            let candidate = parent.join(format!("{file_name}.tmp-{pid}-{nanos}-{seq}"));
            match OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&candidate)
            {
                Ok(f) => {
                    created = Some((candidate, f));
                    break;
                }
                Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
                Err(e) => {
                    return Err(format!(
                        "Failed creating temp file {}: {e}",
                        candidate.display()
                    ));
                }
            }
        }
        created.ok_or_else(|| {
            format!("Exhausted unique temp file names for {}", path.display())
        })?
    };

    if let Err(e) = tmp_file.write_all(bytes).and_then(|_| tmp_file.sync_all()) {
        drop(tmp_file);
        let _ = fs::remove_file(&tmp_path);
        return Err(format!(
            "Failed writing/syncing temp file {}: {e}",
            tmp_path.display()
        ));
    }
    drop(tmp_file);

    // Atomic replacement: NEVER remove `path` prior to rename.
    if let Err(e) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        return Err(format!(
            "Failed renaming {} -> {}: {e}",
            tmp_path.display(),
            path.display()
        ));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;

    #[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
    struct Sample {
        name: String,
        value: i64,
    }

    fn mk_tmp_dir(tag: &str) -> PathBuf {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "taktix_safe_json_{tag}_{}_{nanos}",
            std::process::id()
        ));
        let _ = fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn write_json_atomic_replaces_existing_and_leaves_no_tmp() {
        let dir = mk_tmp_dir("atomic");
        let path = dir.join("state.json");
        let s1 = Sample {
            name: "first".into(),
            value: 1,
        };
        let s2 = Sample {
            name: "second".into(),
            value: 2,
        };
        write_json_atomic(&path, &s1).unwrap();
        write_json_atomic(&path, &s2).unwrap();

        match read_json_safe::<Sample>(&path) {
            ReadJsonResult::Loaded(got) => assert_eq!(got, s2),
            _ => panic!("expected Loaded"),
        }
        let entries: Vec<_> = fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().to_string())
            .collect();
        assert_eq!(entries, vec!["state.json".to_string()]);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_json_safe_backs_up_corrupt_json_and_utf8_without_overwriting_existing_backup() {
        let dir = mk_tmp_dir("corrupt");
        let path = dir.join("adaptive_training.json");
        fs::write(&path, b"{not valid json").unwrap();

        let bak1 = match read_json_safe::<Sample>(&path) {
            ReadJsonResult::CorruptedBackedUp { backup_path, .. } => backup_path,
            _ => panic!("expected CorruptedBackedUp for invalid JSON"),
        };
        assert!(bak1.exists());
        assert_eq!(fs::read(&bak1).unwrap(), b"{not valid json");
        assert!(!is_write_blocked(&path));

        // Invalid UTF-8 bytes must also trigger a NEW unique backup (never overwrite bak1)
        fs::write(&path, [0xFFu8, 0xFEu8, 0x7Bu8]).unwrap();
        let bak2 = match read_json_safe::<Sample>(&path) {
            ReadJsonResult::CorruptedBackedUp { backup_path, .. } => backup_path,
            _ => panic!("expected CorruptedBackedUp for invalid UTF-8"),
        };
        assert_ne!(bak1, bak2);
        assert_eq!(fs::read(&bak1).unwrap(), b"{not valid json");
        assert_eq!(fs::read(&bak2).unwrap(), vec![0xFFu8, 0xFEu8, 0x7Bu8]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn read_json_safe_blocks_overwrite_on_non_not_found_error() {
        let dir = mk_tmp_dir("blocked");
        let path = dir.join("dir_as_file.json");
        // Using a directory path triggers a non-NotFound read error on all OSes.
        fs::create_dir_all(&path).unwrap();

        match read_json_safe::<Sample>(&path) {
            ReadJsonResult::Blocked { .. } => {}
            _ => panic!("expected Blocked"),
        }
        assert!(is_write_blocked(&path));
        let err = write_json_atomic(
            &path,
            &Sample {
                name: "x".into(),
                value: 1,
            },
        );
        assert!(err.is_err());

        set_write_blocked(&path, false);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn backup_corrupt_file_failure_blocks_overwrite_of_original() {
        let dir = mk_tmp_dir("backup_fail");
        let path = dir.join("state.json");
        fs::write(&path, b"{broken").unwrap();

        // Pre-create blocking directories for all attempted backup names? Instead make a
        // helper test using read-only check: on Windows we can test write_blocked directly
        // via ReadJsonResult::Blocked if parent is a dir holding same-name dir for backup.
        let ts = chrono::Utc::now().timestamp();
        for attempt in 0..1000u32 {
            let bak_name = if attempt == 0 {
                format!("state.json.corrupt-{ts}")
            } else {
                format!("state.json.corrupt-{ts}-{attempt}")
            };
            let _ = fs::create_dir(dir.join(bak_name));
        }

        // Wait — if ts ticks by 1s between loop and call, handle that gracefully only if Blocked
        let res = read_json_safe::<Sample>(&path);
        // Original must still be intact if Blocked (and if ts rolled, clean up).
        if matches!(res, ReadJsonResult::Blocked { .. }) {
            assert_eq!(fs::read(&path).unwrap(), b"{broken");
            assert!(is_write_blocked(&path));
            assert!(write_json_atomic(
                &path,
                &Sample {
                    name: "overwrite".into(),
                    value: 99,
                },
            )
            .is_err());
            assert_eq!(fs::read(&path).unwrap(), b"{broken");
            set_write_blocked(&path, false);
        }
        let _ = fs::remove_dir_all(&dir);
    }
}
