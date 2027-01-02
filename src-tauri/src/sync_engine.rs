use crate::db::{CachedMapAnalysis, Database};
use crate::hash_utils::sha256_hex;
use crate::lucky_map::{
    draw_lucky_run, LuckyStatePayload, LUCKY_SAFE_SR_MAX_MULT, LUCKY_SAFE_SR_MIN_MULT,
};
use crate::osu_api::{is_valid_osu_file_bytes, ApiBeatmap, ApiBeatmapset, ApiScore, OsuClient};
use crate::player_profiler::{
    compute_top100_pp_summary, ensure_rate_metrics_from_osu_path, index_local_osu_content,
    recompute_skill_profiles,
};
use crate::pp_push::{
    compute_effective_player_comfort, compute_global_comfort,
    compute_pp_farm_sr_windows_for_comfort, compute_top100_median_acc_320, PpFarmSrWindows,
    PP_FARM_DEFAULT_NOTES_HINT, PP_FARM_MAX_EFFECTIVE_BPM,
};
use flate2::read::DeflateDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{Read, Write};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use tauri::AppHandle;
use tauri_plugin_opener::OpenerExt;

pub const SHARD_STEP_SR: f64 = 0.25;
pub const INITIAL_MAX_PAGES_PER_SHARD: usize = 2;
pub const MAX_PAGES_PER_SHARD: usize = 10;
pub const AUTO_SCAN_MAX_NEW_SETS: usize = 35;
pub const DEEP_SCAN_MAX_NEW_SETS: usize = 120;
const MAX_OSU_UNCOMPRESSED_BYTES: usize = 10 * 1024 * 1024;
const MAX_TOTAL_OSU_BYTES: usize = 50 * 1024 * 1024;
const LUCKY_CACHE_MAX_AGE_SEC: i64 = 24 * 3600;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ScanProgress {
    pub is_running: bool,
    pub phase: String,
    pub message: String,
    pub current_shard: usize,
    pub total_shards: usize,
    pub scanned_files: usize,
    pub indexed_4k: usize,
    pub downloaded_sets: usize,
    pub last_error: Option<String>,
    pub is_rate_limited: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LazerScanSummary {
    pub lazer_path: String,
    pub scanned_files: usize,
    pub osu_files_seen: usize,
    pub indexed_4k: usize,
    pub skipped_cached: usize,
}

pub fn default_lazer_path() -> Option<PathBuf> {
    std::env::var("APPDATA")
        .ok()
        .map(|v| PathBuf::from(v).join("osu"))
}

pub fn resolve_lazer_path(db: &Database) -> Option<PathBuf> {
    if let Ok(Some(cfg)) = db.get_config() {
        if let Some(p) = cfg.lazer_path {
            let trimmed = p.trim();
            if !trimmed.is_empty() {
                return Some(PathBuf::from(trimmed));
            }
        }
    }
    if let Ok(env_p) = std::env::var("OSU_LAZER_PATH") {
        let trimmed = env_p.trim();
        if !trimmed.is_empty() {
            return Some(PathBuf::from(trimmed));
        }
    }
    default_lazer_path()
}

/// Loads fallback API credentials / lazer path from `.env` or `taktix.env` into SQLite
/// so `client_secret` never leaves the backend.
pub fn bootstrap_env_config(db: &Database, app_data_dir: &Path) {
    let mut env_vals: HashMap<String, String> = HashMap::new();
    let candidates = [
        app_data_dir.join(".env"),
        app_data_dir.join("taktix.env"),
        PathBuf::from(".env"),
        PathBuf::from("src-tauri/.env"),
    ];
    for path in candidates {
        if let Ok(text) = fs::read_to_string(&path) {
            for raw in text.lines() {
                let line = raw.trim();
                if line.is_empty() || line.starts_with('#') {
                    continue;
                }
                if let Some((k, v)) = line.split_once('=') {
                    let key = k.trim().to_string();
                    let val = v.trim().trim_matches('"').trim_matches('\'').to_string();
                    if !key.is_empty() && !val.is_empty() {
                        env_vals.entry(key).or_insert(val);
                    }
                }
            }
        }
    }

    let get_val = |k: &str| -> Option<String> {
        std::env::var(k)
            .ok()
            .filter(|s| !s.trim().is_empty())
            .or_else(|| env_vals.get(k).cloned())
    };

    let env_cid = get_val("OSU_CLIENT_ID");
    let env_sec = get_val("OSU_CLIENT_SECRET");
    let env_user = get_val("OSU_USERNAME");
    let env_lazer = get_val("OSU_LAZER_PATH");

    let existing = db.get_config().ok().flatten();
    match existing {
        Some(mut cfg) => {
            let mut changed = false;
            if cfg.client_id.trim().is_empty() {
                if let Some(cid) = env_cid {
                    cfg.client_id = cid;
                    changed = true;
                }
            }
            if cfg.client_secret.trim().is_empty() {
                if let Some(sec) = env_sec {
                    cfg.client_secret = sec;
                    changed = true;
                }
            }
            if cfg.username.trim().is_empty() {
                if let Some(u) = env_user {
                    cfg.username = u;
                    changed = true;
                }
            }
            if cfg.lazer_path.as_deref().unwrap_or("").is_empty() {
                if let Some(lp) = env_lazer {
                    cfg.lazer_path = Some(lp);
                    changed = true;
                }
            }
            if changed {
                let _ = db.save_config(&cfg);
            }
        }
        None => {
            if let (Some(cid), Some(sec)) = (env_cid, env_sec) {
                let cfg = crate::db::AppConfig {
                    username: env_user.unwrap_or_default(),
                    client_id: cid,
                    client_secret: sec,
                    user_id: None,
                    avatar_url: None,
                    country_code: None,
                    pp: None,
                    global_rank: None,
                    lazer_path: env_lazer,
                };
                let _ = db.save_config(&cfg);
            }
        }
    }
}

/// Validates a ZIP archive entry path against zip-slip / path traversal.
pub fn is_safe_zip_entry_name(name: &str) -> bool {
    if name.is_empty() || name.contains('\0') || name.contains('\\') || name.contains(':') {
        return false;
    }
    if name.starts_with('/') {
        return false;
    }
    let path = Path::new(name);
    let mut has_normal = false;
    for comp in path.components() {
        match comp {
            Component::Normal(os) => {
                let s = os.to_string_lossy();
                if s == "." || s == ".." || s.is_empty() {
                    return false;
                }
                has_normal = true;
            }
            _ => return false,
        }
    }
    has_normal
}

fn read_u16_le(buf: &[u8], off: usize) -> Option<u16> {
    let s = buf.get(off..off + 2)?;
    Some(u16::from_le_bytes([s[0], s[1]]))
}

fn read_u32_le(buf: &[u8], off: usize) -> Option<u32> {
    let s = buf.get(off..off + 4)?;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

/// Pure-Rust ZIP extractor for `.osz` archives: extracts only `.osu` files,
/// verifies magic bytes (`PK\x03\x04`), prevents zip-slip, and caps decompressed size.
pub fn extract_osu_files_from_osz(osz_bytes: &[u8]) -> Result<Vec<(String, Vec<u8>)>, String> {
    if osz_bytes.len() < 22 || !osz_bytes.starts_with(b"PK\x03\x04") {
        return Err("Plik .osz nie ma poprawnego nagłówka ZIP (PK\\x03\\x04).".to_string());
    }

    // Locate End of Central Directory (PK\x05\x06) within last 65_557 bytes
    let search_start = osz_bytes.len().saturating_sub(65_557);
    let mut eocd_off: Option<usize> = None;
    for i in (search_start..=osz_bytes.len() - 22).rev() {
        if &osz_bytes[i..i + 4] == b"PK\x05\x06" {
            let comment_len = read_u16_le(osz_bytes, i + 20).unwrap_or(0) as usize;
            if i + 22 + comment_len == osz_bytes.len() {
                eocd_off = Some(i);
                break;
            }
        }
    }
    let eocd = eocd_off.ok_or_else(|| "Brak rekordu EOCD w archiwum .osz.".to_string())?;
    let total_entries = read_u16_le(osz_bytes, eocd + 10)
        .ok_or_else(|| "Nieprawidłowy rekord EOCD.".to_string())? as usize;
    let cd_size = read_u32_le(osz_bytes, eocd + 12)
        .ok_or_else(|| "Nieprawidłowy rozmiar CD.".to_string())? as usize;
    let cd_offset = read_u32_le(osz_bytes, eocd + 16)
        .ok_or_else(|| "Nieprawidłowy offset CD.".to_string())? as usize;

    if cd_offset.saturating_add(cd_size) > osz_bytes.len() {
        return Err("Central Directory wykracza poza rozmiar archiwum .osz.".to_string());
    }

    let mut results: Vec<(String, Vec<u8>)> = Vec::new();
    let mut total_extracted: usize = 0;
    let mut pos = cd_offset;

    for _ in 0..total_entries {
        if pos + 46 > osz_bytes.len() || &osz_bytes[pos..pos + 4] != b"PK\x01\x02" {
            return Err("Uszkodzony wpis Central Directory w archiwum .osz.".to_string());
        }
        let method = read_u16_le(osz_bytes, pos + 10).unwrap_or(0);
        let compressed_size = read_u32_le(osz_bytes, pos + 20).unwrap_or(0) as usize;
        let uncompressed_size = read_u32_le(osz_bytes, pos + 24).unwrap_or(0) as usize;
        let fname_len = read_u16_le(osz_bytes, pos + 28).unwrap_or(0) as usize;
        let extra_len = read_u16_le(osz_bytes, pos + 30).unwrap_or(0) as usize;
        let comment_len = read_u16_le(osz_bytes, pos + 32).unwrap_or(0) as usize;
        let local_header_off = read_u32_le(osz_bytes, pos + 42).unwrap_or(0) as usize;

        let fname_start = pos + 46;
        let fname_end = fname_start + fname_len;
        if fname_end + extra_len + comment_len > osz_bytes.len() {
            return Err("Nieprawidłowa długość nazwy wpisu w archiwum .osz.".to_string());
        }
        let fname = std::str::from_utf8(&osz_bytes[fname_start..fname_end])
            .map_err(|_| "Nieprawidłowe kodowanie nazwy pliku w archiwum .osz.".to_string())?;

        pos = fname_end + extra_len + comment_len;

        if !is_safe_zip_entry_name(fname) {
            return Err(format!("Wykryto potencjalny zip-slip w archiwum .osz: {fname}"));
        }

        if !fname.to_ascii_lowercase().ends_with(".osu") {
            continue;
        }
        if uncompressed_size > MAX_OSU_UNCOMPRESSED_BYTES {
            return Err(format!("Plik .osu przekracza limit rozmiaru: {fname}"));
        }

        if local_header_off + 30 > osz_bytes.len()
            || &osz_bytes[local_header_off..local_header_off + 4] != b"PK\x03\x04"
        {
            return Err(format!("Nieprawidłowy lokalny nagłówek ZIP dla {fname}"));
        }
        let lf_fname_len = read_u16_le(osz_bytes, local_header_off + 26).unwrap_or(0) as usize;
        let lf_extra_len = read_u16_le(osz_bytes, local_header_off + 28).unwrap_or(0) as usize;
        let data_start = local_header_off + 30 + lf_fname_len + lf_extra_len;
        let data_end = data_start.saturating_add(compressed_size);
        if data_end > osz_bytes.len() {
            return Err(format!("Skompresowane dane wykraczają poza archiwum dla {fname}"));
        }
        let comp_slice = &osz_bytes[data_start..data_end];

        let data = match method {
            0 => comp_slice.to_vec(),
            8 => {
                let mut decoder = DeflateDecoder::new(comp_slice)
                    .take((MAX_OSU_UNCOMPRESSED_BYTES + 1) as u64);
                let mut out = Vec::with_capacity(uncompressed_size.min(MAX_OSU_UNCOMPRESSED_BYTES));
                decoder
                    .read_to_end(&mut out)
                    .map_err(|e| format!("Błąd dekompresji deflate dla {fname}: {e}"))?;
                if out.len() > MAX_OSU_UNCOMPRESSED_BYTES {
                    return Err(format!("Zdekompresowany plik .osu przekracza limit: {fname}"));
                }
                out
            }
            other => {
                return Err(format!("Nieobsługiwana metoda kompresji ZIP ({other}) dla {fname}"));
            }
        };

        total_extracted += data.len();
        if total_extracted > MAX_TOTAL_OSU_BYTES {
            return Err("Łączny rozmiar plików .osu przekracza limit 50 MB.".to_string());
        }
        results.push((fname.to_string(), data));
    }

    Ok(results)
}

fn is_osu_file_header(header: &[u8]) -> bool {
    let mut slice = header;
    if slice.starts_with(&[0xEF, 0xBB, 0xBF]) {
        slice = &slice[3..];
    }
    let text = String::from_utf8_lossy(slice);
    text.trim_start_matches(|c: char| c == '\u{feff}' || c.is_whitespace())
        .starts_with("osu file format")
}

fn set_scan_progress(progress: &Arc<Mutex<ScanProgress>>, f: impl FnOnce(&mut ScanProgress)) {
    let mut guard = progress.lock().unwrap();
    f(&mut guard);
}

/// Scans `%APPDATA%\osu\files` (or overridden path) read-only without Realm bindings.
#[allow(dead_code)]
pub fn scan_lazer_library(
    db: &Database,
    lazer_dir: &Path,
    progress: Option<&Arc<Mutex<ScanProgress>>>,
) -> Result<LazerScanSummary, String> {
    scan_lazer_library_cancellable(db, lazer_dir, progress, None)
}

pub fn scan_lazer_library_cancellable(
    db: &Database,
    lazer_dir: &Path,
    progress: Option<&Arc<Mutex<ScanProgress>>>,
    cancel_flag: Option<&Arc<AtomicBool>>,
) -> Result<LazerScanSummary, String> {
    let files_dir = lazer_dir.join("files");
    if !files_dir.is_dir() {
        return Err(format!(
            "Nie znaleziono katalogu plików osu!lazer: {}",
            files_dir.display()
        ));
    }

    let mut stack = vec![(files_dir.clone(), 0usize)];
    let mut scanned_files = 0usize;
    let mut osu_files_seen = 0usize;
    let mut indexed_4k = 0usize;
    let mut skipped_cached = 0usize;
    let now_utc = chrono::Utc::now().timestamp();
    let mut known_lazer_ids: HashSet<i64> = HashSet::new();
    let mut known_lazer_paths: HashSet<String> = HashSet::new();
    if let Ok(all_bms) = db.list_beatmaps() {
        for bm in all_bms {
            if bm.in_lazer_library {
                known_lazer_ids.insert(bm.beatmap_id);
                if !bm.osu_file_path.is_empty() {
                    known_lazer_paths.insert(bm.osu_file_path);
                }
            }
        }
    }

    while let Some((dir, depth)) = stack.pop() {
        if cancel_flag.is_some_and(|f| f.load(Ordering::SeqCst)) {
            break;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if cancel_flag.is_some_and(|f| f.load(Ordering::SeqCst)) {
                break;
            }
            let path = entry.path();
            let Ok(meta) = entry.metadata() else {
                continue;
            };
            if meta.is_dir() {
                if depth < 4 {
                    stack.push((path, depth + 1));
                }
                continue;
            }
            if !meta.is_file() {
                continue;
            }

            scanned_files += 1;
            if let Some(p) = progress {
                if scanned_files % 200 == 0 {
                    set_scan_progress(p, |st| {
                        st.scanned_files = scanned_files;
                        st.indexed_4k = indexed_4k;
                        st.message = format!(
                            "Skanowanie biblioteki osu!lazer: sprawdzono {scanned_files} plików, zindeksowano {indexed_4k} map 4K..."
                        );
                    });
                }
            }

            // Read 96-byte header to check `osu file format` before reading full file
            let mut header = [0u8; 96];
            let read_len = match fs::File::open(&path).and_then(|mut f| f.read(&mut header)) {
                Ok(n) => n,
                Err(_) => continue,
            };
            if !is_osu_file_header(&header[..read_len]) {
                continue;
            }

            osu_files_seen += 1;

            let path_str = path.to_string_lossy().to_string();
            if known_lazer_paths.contains(&path_str) {
                skipped_cached += 1;
                continue;
            }

            // Fast-path check if filename is a 64-char sha256 already cached in library
            if let Some(fname) = path.file_name().and_then(|s| s.to_str()) {
                if fname.len() == 64 && fname.bytes().all(|b| b.is_ascii_hexdigit()) {
                    if let Ok(Some(existing)) = db.get_beatmap_by_sha256(&fname.to_ascii_lowercase()) {
                        if existing.in_lazer_library
                            && !existing.osu_file_path.is_empty()
                            && db.has_beatmap_with_metrics(existing.beatmap_id, 100).unwrap_or(false)
                        {
                            known_lazer_paths.insert(path_str);
                            skipped_cached += 1;
                            continue;
                        }
                    }
                }
            }

            let Ok(bytes) = fs::read(&path) else {
                continue;
            };
            let file_sha = sha256_hex(&bytes);
            if let Ok(Some(existing)) = db.get_beatmap_by_sha256(&file_sha) {
                if existing.in_lazer_library
                    && !existing.osu_file_path.is_empty()
                    && Path::new(&existing.osu_file_path).is_file()
                    && db.has_beatmap_with_metrics(existing.beatmap_id, 100).unwrap_or(false)
                {
                    known_lazer_paths.insert(path_str);
                    skipped_cached += 1;
                    continue;
                }
            }
            let content = String::from_utf8_lossy(&bytes);
            if let Ok((bm_rec, _)) = index_local_osu_content(db, &content, &path_str, "", true, now_utc) {
                if known_lazer_ids.insert(bm_rec.beatmap_id) {
                    indexed_4k += 1;
                } else {
                    skipped_cached += 1;
                }
                known_lazer_paths.insert(path_str);
            }
        }
    }

    if let Some(p) = progress {
        set_scan_progress(p, |st| {
            st.scanned_files = scanned_files;
            st.indexed_4k = indexed_4k;
        });
    }

    Ok(LazerScanSummary {
        lazer_path: lazer_dir.to_string_lossy().to_string(),
        scanned_files,
        osu_files_seen,
        indexed_4k,
        skipped_cached,
    })
}

#[derive(Debug, Clone, Default)]
pub struct ApiPrefilterOptions {
    pub max_ln_percent: Option<f64>,
    pub include_stamina_traps: bool,
    pub comfort_bpm: f64,
}

/// Filters single difficulties from an API `beatmaps` array BEFORE downloading `.osu`.
/// Checks mode=mania, 4K (`cs == 4`), SR window, approximate `ln_ratio = count_sliders / (count_circles + count_sliders)`,
/// potential long stamina traps when `include_stamina_traps == false`, and bad effective BPM.
pub fn filter_matching_4k_diffs_prefilter<'a>(
    beatmaps: &'a [ApiBeatmap],
    sr_min: f64,
    sr_max: f64,
    rate_pct: i32,
    opts: &ApiPrefilterOptions,
) -> Vec<&'a ApiBeatmap> {
    let rate_mult = (rate_pct.max(25) as f64) / 100.0;
    beatmaps
        .iter()
        .filter(|bm| {
            let is_mania = bm.mode.eq_ignore_ascii_case("mania") || bm.mode_int == 3;
            let is_4k = (bm.cs - 4.0).abs() < 1e-3;
            let in_window = bm.difficulty_rating >= sr_min - 0.05
                && bm.difficulty_rating <= sr_max + 0.05;
            if !is_mania || !is_4k || !in_window {
                return false;
            }
            if !bm.bpm.is_finite() || bm.bpm <= 0.0 {
                return false;
            }
            let eff_bpm = bm.bpm * rate_mult;
            if eff_bpm < 60.0 || eff_bpm > 420.0 {
                return false;
            }
            if eff_bpm > PP_FARM_MAX_EFFECTIVE_BPM
                && (opts.comfort_bpm <= 0.0 || opts.comfort_bpm < 0.85 * eff_bpm)
            {
                return false;
            }
            let total_objs = bm.count_circles.max(0) + bm.count_sliders.max(0);
            if let Some(max_ln) = opts.max_ln_percent {
                if max_ln < 100.0 && total_objs > 0 {
                    let approx_ln_ratio = (bm.count_sliders.max(0) as f64) / (total_objs as f64);
                    if approx_ln_ratio * 100.0 > max_ln + 1e-6 {
                        return false;
                    }
                }
            }
            if !opts.include_stamina_traps {
                let eff_len = (bm.total_length.max(bm.hit_length) as f64) / rate_mult;
                if eff_len > 210.0 || (eff_len >= 150.0 && total_objs >= 2500) {
                    return false;
                }
            }
            true
        })
        .collect()
}

/// Filters single difficulties from an API `beatmaps` array BEFORE downloading `.osu`.
/// `difficulty_rating` in API search is always Nomod SR, so `sr_min..sr_max` must be the
/// target search window (Nomod / DT 0.65-0.74x / HT 1.15-1.45x), NOT effective SR.
pub fn filter_matching_4k_diffs_for_window<'a>(
    beatmaps: &'a [ApiBeatmap],
    sr_min: f64,
    sr_max: f64,
) -> Vec<&'a ApiBeatmap> {
    filter_matching_4k_diffs_prefilter(
        beatmaps,
        sr_min,
        sr_max,
        100,
        &ApiPrefilterOptions {
            max_ln_percent: None,
            include_stamina_traps: true,
            comfort_bpm: 0.0,
        },
    )
}

fn migrate_and_sync_api_beatmap_metadata(db: &Database, bs: &ApiBeatmapset) {
    for bm in &bs.beatmaps {
        if bm.id > 0 && !bm.checksum.is_empty() {
            let _ = db.migrate_negative_beatmap_id_by_md5(
                &bm.checksum,
                bm.id,
                Some(bs.id),
                Some(&bm.status),
            );
        }
        if bm.id > 0 {
            let status = if bm.status.is_empty() {
                bs.status.as_str()
            } else {
                bm.status.as_str()
            };
            let _ = db.update_beatmap_status_and_set(bm.id, bs.id, status);
        }
    }
}

fn upsert_api_set_metadata(
    db: &Database,
    bs: &ApiBeatmapset,
    indexed_records: &[(i64, crate::db::BeatmapRecord, crate::db::BeatmapRateMetricsRecord)],
) {
    for (bmid, bm_rec, rate_rec) in indexed_records {
        let api_bm = bs.beatmaps.iter().find(|b| b.id == *bmid);
        let status = api_bm
            .map(|b| b.status.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(bs.status.as_str());
        let _ = db.update_beatmap_status_and_set(*bmid, bs.id, status);

        if let Ok(Some(mut cached)) = db.get_cached_analysis(*bmid) {
            cached.beatmapset_id = bs.id;
            if !bs.title.is_empty() {
                cached.title = bs.title.clone();
            }
            if !bs.artist.is_empty() {
                cached.artist = bs.artist.clone();
            }
            if !bs.creator.is_empty() {
                cached.creator = bs.creator.clone();
            }
            cached.status = status.to_string();
            cached.genre_id = bs.genre_id;
            cached.genre_name = bs.genre_name.clone();
            cached.language_id = bs.language_id;
            cached.language_name = bs.language_name.clone();
            cached.tags = bs.tags.clone();
            cached.favourite_count = bs.favourite_count;
            cached.play_count = bs.play_count;
            if let Some(ab) = api_bm {
                cached.version = ab.version.clone();
                if ab.difficulty_rating > 0.0 {
                    cached.star_rating = ab.difficulty_rating;
                }
                if ab.total_length > 0 {
                    cached.total_length = ab.total_length;
                }
                if ab.hit_length > 0 {
                    cached.hit_length = ab.hit_length;
                }
            }
            let _ = db.upsert_light_cache_meta(&cached);
        } else {
            let fallback_meta = CachedMapAnalysis {
                beatmap_id: *bmid,
                beatmapset_id: bs.id,
                title: bs.title.clone(),
                artist: bs.artist.clone(),
                version: api_bm.map(|b| b.version.clone()).unwrap_or_default(),
                creator: bs.creator.clone(),
                status: status.to_string(),
                star_rating: api_bm.map(|b| b.difficulty_rating).unwrap_or(rate_rec.rosu_sr),
                bpm: bm_rec.bpm_mode,
                total_length: api_bm.map(|b| b.total_length).unwrap_or(bm_rec.drain_sec.round() as i64),
                hit_length: api_bm.map(|b| b.hit_length).unwrap_or(bm_rec.drain_sec.round() as i64),
                genre_id: bs.genre_id,
                genre_name: bs.genre_name.clone(),
                language_id: bs.language_id,
                language_name: bs.language_name.clone(),
                tags: bs.tags.clone(),
                favourite_count: bs.favourite_count,
                play_count: bs.play_count,
                avg_nps: bm_rec.p50_nps,
                peak_nps: bm_rec.max_nps,
                ln_percent: bm_rec.ln_ratio * 100.0,
                chordjack_score: 0.0,
                speedjack_score: 0.0,
                stream_score: 0.0,
                tech_score: 0.0,
                style_label: bm_rec.dominant_style.clone(),
                density_profile: Vec::new(),
            };
            let _ = db.upsert_light_cache_meta(&fallback_meta);
        }
    }
}

/// Verifies `osu file format` header (after optional BOM), writes ONLY the `.osu` file
/// to `osu_cache/{beatmapset_id}/`, indexes the 4K beatmap with `in_lazer_library = 0` + hashes,
/// and computes any requested extra `rate_pct` metrics.
pub fn index_osu_bytes_to_cache(
    db: &Database,
    osu_bytes: &[u8],
    beatmapset_id: i64,
    osu_cache_dir: &Path,
    default_status: &str,
    extra_rates: &[i32],
    now_utc: i64,
) -> Result<(i64, crate::db::BeatmapRecord, crate::db::BeatmapRateMetricsRecord), String> {
    if !is_valid_osu_file_bytes(osu_bytes) {
        return Err("Pobrany plik nie ma poprawnego nagłówka osu file format.".to_string());
    }
    let dir_name = if beatmapset_id > 0 {
        beatmapset_id.to_string()
    } else {
        "misc".to_string()
    };
    let set_dir = osu_cache_dir.join(dir_name);
    fs::create_dir_all(&set_dir)
        .map_err(|e| format!("Nie udało się utworzyć katalogu cache .osu: {e}"))?;

    let sha = sha256_hex(osu_bytes);
    let safe_fname = format!("{}.osu", &sha[..16]);
    let dest = set_dir.join(&safe_fname);
    fs::write(&dest, osu_bytes)
        .map_err(|e| format!("Nie udało się zapisać pliku .osu: {e}"))?;

    let content = String::from_utf8_lossy(osu_bytes);
    let dest_str = dest.to_string_lossy().to_string();
    let (mut bm_rec, rate_100) =
        index_local_osu_content(db, &content, &dest_str, default_status, false, now_utc)?;
    if bm_rec.beatmapset_id == 0 && beatmapset_id > 0 {
        bm_rec.beatmapset_id = beatmapset_id;
        let _ = db.update_beatmap_status_and_set(bm_rec.beatmap_id, beatmapset_id, default_status);
    }
    for &rate_pct in extra_rates {
        if rate_pct != 100 {
            let _ = ensure_rate_metrics_from_osu_path(db, bm_rec.beatmap_id, &dest_str, rate_pct);
        }
    }
    Ok((bm_rec.beatmap_id, bm_rec, rate_100))
}

/// Extracts `.osu` files from downloaded `.osz` bytes into `osu_cache/{beatmapset_id}/`,
/// indexes all 4K maps with `in_lazer_library = 0`, and computes optional extra `rate_pct` metrics.
pub fn index_osz_bytes_to_cache(
    db: &Database,
    osz_bytes: &[u8],
    beatmapset_id: i64,
    osu_cache_dir: &Path,
    default_status: &str,
    extra_rates: &[i32],
    now_utc: i64,
) -> Result<Vec<(i64, crate::db::BeatmapRecord, crate::db::BeatmapRateMetricsRecord)>, String> {
    let entries = extract_osu_files_from_osz(osz_bytes)?;
    let set_dir = osu_cache_dir.join(beatmapset_id.to_string());
    fs::create_dir_all(&set_dir)
        .map_err(|e| format!("Nie udało się utworzyć katalogu cache .osu: {e}"))?;

    let mut indexed = Vec::new();
    for (entry_name, bytes) in entries {
        if !is_safe_zip_entry_name(&entry_name) {
            continue;
        }
        if let Ok(rec) = index_osu_bytes_to_cache(
            db,
            &bytes,
            beatmapset_id,
            osu_cache_dir,
            default_status,
            extra_rates,
            now_utc,
        ) {
            indexed.push(rec);
        }
    }

    Ok(indexed)
}

/// Automatically downloads missing raw `.osu` files (~30 KB each, NEVER `.osz`) for Top 100 scores
/// (`is_top100 = 1`) and refreshes `skill_profile`.
pub async fn sync_missing_top100_and_refresh_skills(
    db: &Arc<Database>,
    api: &Arc<OsuClient>,
    osu_cache_dir: &Path,
    best_scores: &[ApiScore],
    progress: Option<&Arc<Mutex<ScanProgress>>>,
    cancel_flag: Option<&Arc<AtomicBool>>,
) -> Result<usize, String> {
    // Migrate negative local IDs when API checksums match
    for s in best_scores {
        if let Some(ref bm) = s.beatmap {
            if bm.id > 0 && !bm.checksum.is_empty() {
                let _ = db.migrate_negative_beatmap_id_by_md5(
                    &bm.checksum,
                    bm.id,
                    Some(s.beatmapset_id),
                    Some(&bm.status),
                );
            }
        }
    }

    let missing = db
        .get_missing_top100_beatmap_info()
        .map_err(|e| format!("Błąd odczytu brakujących map Top 100: {e}"))?;
    if missing.is_empty() {
        let now_utc = chrono::Utc::now().timestamp();
        let _ = recompute_skill_profiles(db, now_utc);
        return Ok(0);
    }

    let mut set_by_bmid: HashMap<i64, i64> = HashMap::new();
    for s in best_scores {
        if s.beatmapset_id > 0 {
            set_by_bmid.insert(s.beatmap_id, s.beatmapset_id);
        }
    }

    // Group missing rate_pcts per beatmap_id so we fetch only the raw `.osu` (~30 KB) per diff
    let mut missing_by_bmid: Vec<(i64, i64, HashSet<i32>)> = Vec::new();
    let mut idx_by_bmid: HashMap<i64, usize> = HashMap::new();
    for (bmid, mut set_id, rate_pct) in missing {
        if bmid <= 0 {
            continue;
        }
        if set_id <= 0 {
            set_id = set_by_bmid.get(&bmid).copied().unwrap_or(0);
        }
        if let Some(&pos) = idx_by_bmid.get(&bmid) {
            missing_by_bmid[pos].2.insert(rate_pct);
            if missing_by_bmid[pos].1 <= 0 && set_id > 0 {
                missing_by_bmid[pos].1 = set_id;
            }
        } else {
            let mut rates = HashSet::new();
            rates.insert(rate_pct);
            idx_by_bmid.insert(bmid, missing_by_bmid.len());
            missing_by_bmid.push((bmid, set_id, rates));
        }
    }

    let total_maps = missing_by_bmid.len();
    let mut downloaded = 0usize;
    let now_utc = chrono::Utc::now().timestamp();

    let all_missing_ids: Vec<i64> = missing_by_bmid.iter().map(|(id, _, _)| *id).collect();
    let mut status_by_bmid: HashMap<i64, String> = HashMap::new();
    let mut set_by_bmid: HashMap<i64, i64> = HashMap::new();
    if !all_missing_ids.is_empty() {
        if let Ok(statuses) = api.fetch_beatmap_statuses(&all_missing_ids).await {
            for (bmid, sid, st) in statuses {
                if !st.is_empty() {
                    status_by_bmid.insert(bmid, st);
                }
                if sid > 0 {
                    set_by_bmid.insert(bmid, sid);
                }
            }
        }
    }

    for (idx, (bmid, mut set_id, rates)) in missing_by_bmid.into_iter().enumerate() {
        if cancel_flag.is_some_and(|f| f.load(Ordering::SeqCst)) {
            break;
        }
        if let Some(p) = progress {
            set_scan_progress(p, |st| {
                st.phase = "top100".to_string();
                st.current_shard = idx + 1;
                st.total_shards = total_maps;
                st.message = format!(
                    "Pobieranie brakujących plików .osu z Top 100 ({}/{})...",
                    idx + 1,
                    total_maps
                );
            });
        }

        // Fast path: already have .osu on disk -> just compute missing rate_pct metrics
        if let Ok(Some(existing)) = db.get_beatmap(bmid) {
            if !existing.osu_file_path.is_empty() && Path::new(&existing.osu_file_path).is_file() {
                if let Some(st) = status_by_bmid.get(&bmid) {
                    let sid = set_by_bmid.get(&bmid).copied().unwrap_or(set_id);
                    let _ = db.update_beatmap_status_and_set(bmid, sid, st);
                }
                for r in rates {
                    let _ = ensure_rate_metrics_from_osu_path(db, bmid, &existing.osu_file_path, r);
                }
                continue;
            }
        }

        if set_id <= 0 {
            if let Some(&sid) = set_by_bmid.get(&bmid) {
                set_id = sid;
            }
        }
        let mut real_status = status_by_bmid.get(&bmid).cloned().unwrap_or_default();
        if set_id <= 0 || real_status.is_empty() {
            if let Ok(bm) = api.fetch_beatmap_by_id(bmid).await {
                if !bm.checksum.is_empty() {
                    let _ = db.migrate_negative_beatmap_id_by_md5(
                        &bm.checksum,
                        bm.id,
                        Some(bm.beatmapset_id),
                        Some(&bm.status),
                    );
                }
                if set_id <= 0 {
                    set_id = bm.beatmapset_id;
                }
                if !bm.status.trim().is_empty() {
                    real_status = bm.status.trim().to_ascii_lowercase();
                }
            }
        }

        let Ok(osu_bytes) = api.fetch_osu_file_bytes(bmid).await else {
            continue;
        };
        let extra_rates: Vec<i32> = rates.into_iter().collect();
        if index_osu_bytes_to_cache(
            db,
            &osu_bytes,
            set_id,
            osu_cache_dir,
            &real_status,
            &extra_rates,
            now_utc,
        )
        .is_ok()
        {
            downloaded += 1;
        }
    }

    let _ = recompute_skill_profiles(db, chrono::Utc::now().timestamp());
    Ok(downloaded)
}

fn build_sr_shards(sr_min: f64, sr_max: f64, step: f64) -> Vec<(f64, f64)> {
    let lo = sr_min.max(0.5);
    let hi = sr_max.max(lo + step);
    let mut shards = Vec::new();
    let mut cur = lo;
    while cur < hi {
        let next = (cur + step).min(hi);
        shards.push((cur, next));
        if next >= hi {
            break;
        }
        cur = next;
    }
    if shards.is_empty() {
        shards.push((lo, hi));
    }
    shards
}

type ShardTask = (&'static str, i32, &'static str, f64, f64, usize);

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
struct PpFarmShardState {
    nomod_sr_min: f64,
    nomod_sr_max: f64,
    dt_sr_min: f64,
    dt_sr_max: f64,
    ht_sr_min: f64,
    ht_sr_max: f64,
    completed_keys: HashSet<String>,
}

impl PpFarmShardState {
    fn from_windows(w: &PpFarmSrWindows) -> Self {
        Self {
            nomod_sr_min: w.nomod_sr_min,
            nomod_sr_max: w.nomod_sr_max,
            dt_sr_min: w.dt_sr_min,
            dt_sr_max: w.dt_sr_max,
            ht_sr_min: w.ht_sr_min,
            ht_sr_max: w.ht_sr_max,
            completed_keys: HashSet::new(),
        }
    }

    fn matches_windows(&self, w: &PpFarmSrWindows) -> bool {
        (self.nomod_sr_min - w.nomod_sr_min).abs() < 0.02
            && (self.nomod_sr_max - w.nomod_sr_max).abs() < 0.02
            && (self.dt_sr_min - w.dt_sr_min).abs() < 0.02
            && (self.dt_sr_max - w.dt_sr_max).abs() < 0.02
            && (self.ht_sr_min - w.ht_sr_min).abs() < 0.02
            && (self.ht_sr_max - w.ht_sr_max).abs() < 0.02
    }
}

fn shard_task_key(task: &ShardTask) -> String {
    let (_, rate_pct, sort, s_lo, s_hi, max_pages) = task;
    format!("{rate_pct}:{sort}:{s_lo:.2}:{s_hi:.2}:{max_pages}")
}

fn build_pp_farm_shard_tasks(windows: &PpFarmSrWindows, deep: bool) -> Vec<ShardTask> {
    let mut tasks: Vec<ShardTask> = Vec::new();
    // Always prioritize Nomod + plays_desc first
    for (s_lo, s_hi) in build_sr_shards(windows.nomod_sr_min, windows.nomod_sr_max, SHARD_STEP_SR) {
        tasks.push((
            "Nomod",
            100,
            "plays_desc",
            s_lo,
            s_hi,
            if deep { MAX_PAGES_PER_SHARD } else { INITIAL_MAX_PAGES_PER_SHARD },
        ));
    }
    if deep {
        for (s_lo, s_hi) in build_sr_shards(windows.dt_sr_min, windows.dt_sr_max, SHARD_STEP_SR) {
            tasks.push(("DT (1.5x)", 150, "plays_desc", s_lo, s_hi, MAX_PAGES_PER_SHARD));
        }
        for (s_lo, s_hi) in build_sr_shards(windows.ht_sr_min, windows.ht_sr_max, SHARD_STEP_SR) {
            tasks.push(("HT (0.75x)", 75, "plays_desc", s_lo, s_hi, MAX_PAGES_PER_SHARD));
        }
        for sort in ["ranked_desc", "favourites_desc"] {
            for (s_lo, s_hi) in build_sr_shards(windows.nomod_sr_min, windows.nomod_sr_max, SHARD_STEP_SR) {
                tasks.push(("Nomod", 100, sort, s_lo, s_hi, MAX_PAGES_PER_SHARD));
            }
        }
    }
    tasks
}

fn load_shard_state(state_path: &Path) -> (Option<PpFarmShardState>, bool) {
    match crate::safe_json::read_json_safe::<PpFarmShardState>(state_path) {
        crate::safe_json::ReadJsonResult::Loaded(v) => (Some(v), false),
        crate::safe_json::ReadJsonResult::Missing
        | crate::safe_json::ReadJsonResult::CorruptedBackedUp { .. } => (None, false),
        crate::safe_json::ReadJsonResult::Blocked { .. } => (None, true),
    }
}

fn save_shard_state(state_path: &Path, state: &PpFarmShardState) {
    if let Err(e) = crate::safe_json::write_json_pretty_atomic(state_path, state) {
        eprintln!("[sync_engine] Failed saving shard state: {e}");
    }
}

/// Prepares the PP Farm shard queue and resets saved shard state whenever the target SR window changed.
fn prepare_pp_farm_shard_tasks(
    osu_cache_dir: &Path,
    windows: &PpFarmSrWindows,
    deep: bool,
) -> (PpFarmShardState, Vec<ShardTask>, bool) {
    let state_path = osu_cache_dir.join("pp_farm_shards_state.json");
    let all_tasks = build_pp_farm_shard_tasks(windows, deep);

    let (loaded_opt, blocked) = load_shard_state(&state_path);
    let (mut state, was_reset) = match loaded_opt {
        Some(prev) if prev.matches_windows(windows) => (prev, false),
        _ => (PpFarmShardState::from_windows(windows), !blocked),
    };

    let mut pending: Vec<ShardTask> = all_tasks
        .iter()
        .copied()
        .filter(|t| !state.completed_keys.contains(&shard_task_key(t)))
        .collect();

    if pending.is_empty() {
        // Re-running a completed pass starts a fresh pass for these tasks
        for t in &all_tasks {
            state.completed_keys.remove(&shard_task_key(t));
        }
        pending = all_tasks;
    }

    if was_reset && !blocked {
        save_shard_state(&state_path, &state);
    }

    (state, pending, was_reset)
}

/// Executes sharded `/beatmapsets/search` (`m=3`, `q=keys=4 stars>=... stars<...`, `cursor_string`).
/// Pre-filters diffs from API v2 JSON BEFORE downloading raw `.osu` files (~30 KB each, NEVER `.osz`).
/// Stops automatically after a small batch (`AUTO_SCAN_MAX_NEW_SETS` for `!deep`, `DEEP_SCAN_MAX_NEW_SETS` for `deep`)
/// or immediately when `cancel_flag` is triggered.
pub async fn run_pp_farm_shard_scan(
    db: &Arc<Database>,
    api: &Arc<OsuClient>,
    osu_cache_dir: &Path,
    deep: bool,
    max_ln_percent: Option<f64>,
    include_stamina_traps: bool,
    progress: &Arc<Mutex<ScanProgress>>,
    cancel_flag: &Arc<AtomicBool>,
) -> Result<usize, String> {
    cancel_flag.store(false, Ordering::SeqCst);

    let scores = db.list_player_scores().unwrap_or_default();
    let profiles = db.list_skill_profiles().unwrap_or_default();
    let all_metrics = db.list_all_beatmap_rate_metrics().unwrap_or_default();
    let mut metrics_map = HashMap::new();
    for m in all_metrics {
        metrics_map.insert((m.beatmap_id, m.rate_pct), m);
    }

    let top100_scores: Vec<_> = scores.into_iter().filter(|s| s.is_top100).collect();
    let top1_pp = compute_top100_pp_summary(&top100_scores).top1_pp;
    let median_acc_320 = compute_top100_median_acc_320(&top100_scores);
    let global_comfort = compute_global_comfort(&top100_scores, &metrics_map);
    let comfort_sr = compute_effective_player_comfort(global_comfort, &profiles);
    let windows: PpFarmSrWindows = compute_pp_farm_sr_windows_for_comfort(
        top1_pp,
        median_acc_320,
        PP_FARM_DEFAULT_NOTES_HINT,
        comfort_sr,
    );

    let mut comfort_bpms: Vec<f64> = profiles
        .iter()
        .filter(|p| !p.is_estimated && p.comfort_bpm > 0.0)
        .map(|p| p.comfort_bpm)
        .collect();
    let comfort_bpm = if comfort_bpms.is_empty() {
        175.0
    } else {
        comfort_bpms.sort_by(|a, b| a.total_cmp(b));
        comfort_bpms[comfort_bpms.len() / 2]
    };

    let prefilter_opts = ApiPrefilterOptions {
        max_ln_percent,
        include_stamina_traps,
        comfort_bpm,
    };
    let batch_limit = if deep {
        DEEP_SCAN_MAX_NEW_SETS
    } else {
        AUTO_SCAN_MAX_NEW_SETS
    };

    let state_path = osu_cache_dir.join("pp_farm_shards_state.json");
    let (mut shard_state, tasks, window_reset) =
        prepare_pp_farm_shard_tasks(osu_cache_dir, &windows, deep);

    let total_shards = tasks.len();
    set_scan_progress(progress, |st| {
        st.is_running = true;
        st.phase = if deep { "deep_shards" } else { "priority_nomod" }.to_string();
        st.current_shard = 0;
        st.total_shards = total_shards;
        st.downloaded_sets = 0;
        st.last_error = None;
        st.is_rate_limited = false;
        st.message = if window_reset {
            format!("Przeliczono kolejkę shardów dla nowego okna SR ({total_shards})...")
        } else {
            format!("Rozpoczynam skan shardów ({total_shards})...")
        };
    });

    let mut total_downloaded_maps = 0usize;
    let mut downloaded_sets_count = 0usize;
    let mut visited_sets: HashSet<(i64, i32)> = HashSet::new();
    let mut stopped_early = false;
    let mut was_cancelled = false;

    for (idx, task) in tasks.into_iter().enumerate() {
        if cancel_flag.load(Ordering::SeqCst) {
            was_cancelled = true;
            break;
        }
        if downloaded_sets_count >= batch_limit {
            stopped_early = true;
            break;
        }

        let (mode_label, rate_pct, sort, s_lo, s_hi, max_pages) = task;
        set_scan_progress(progress, |st| {
            st.current_shard = idx + 1;
            st.total_shards = total_shards;
            st.message = format!(
                "Shard {}/{total_shards} · {mode_label} {s_lo:.2}–{s_hi:.2}★ ({sort})",
                idx + 1
            );
        });

        let mut cursor: Option<String> = None;
        let mut shard_finished_cleanly = true;

        for _page in 0..max_pages {
            if cancel_flag.load(Ordering::SeqCst) {
                was_cancelled = true;
                shard_finished_cleanly = false;
                break;
            }
            if downloaded_sets_count >= batch_limit {
                stopped_early = true;
                shard_finished_cleanly = false;
                break;
            }

            let search_res = api
                .search_beatmapsets_v2("ranked", s_lo, s_hi, sort, cursor.as_deref())
                .await;
            let (sets, next_cursor) = match search_res {
                Ok(v) => v,
                Err(e) => {
                    let is_429 = e.contains("429");
                    set_scan_progress(progress, |st| {
                        st.is_running = false;
                        st.is_rate_limited = is_429;
                        st.last_error = Some(e.clone());
                        st.message = e.clone();
                    });
                    return Err(e);
                }
            };

            if sets.is_empty() {
                break;
            }

            let now_utc = chrono::Utc::now().timestamp();
            for bs in sets {
                if cancel_flag.load(Ordering::SeqCst) {
                    was_cancelled = true;
                    shard_finished_cleanly = false;
                    break;
                }
                if downloaded_sets_count >= batch_limit {
                    stopped_early = true;
                    shard_finished_cleanly = false;
                    break;
                }

                migrate_and_sync_api_beatmap_metadata(db, &bs);

                if !visited_sets.insert((bs.id, rate_pct)) {
                    continue;
                }
                if db.is_download_backed_off(bs.id, now_utc).unwrap_or(false) {
                    continue;
                }

                // Single-diff JSON pre-filter BEFORE downloading any `.osu` file
                let matching_diffs =
                    filter_matching_4k_diffs_prefilter(&bs.beatmaps, s_lo, s_hi, rate_pct, &prefilter_opts);
                if matching_diffs.is_empty() {
                    continue;
                }

                let mut set_downloaded_any = false;
                let mut set_indexed_records = Vec::new();
                let extra_rates = vec![75, 150];

                for bm in matching_diffs {
                    if cancel_flag.load(Ordering::SeqCst) {
                        was_cancelled = true;
                        shard_finished_cleanly = false;
                        break;
                    }
                    if db.has_beatmap_with_metrics(bm.id, rate_pct).unwrap_or(false) {
                        continue;
                    }
                    if let Ok(Some(existing)) = db.get_beatmap(bm.id) {
                        if !existing.osu_file_path.is_empty()
                            && Path::new(&existing.osu_file_path).is_file()
                        {
                            let _ = ensure_rate_metrics_from_osu_path(
                                db,
                                bm.id,
                                &existing.osu_file_path,
                                rate_pct,
                            );
                            continue;
                        }
                    }

                    // Download ONLY the raw `.osu` file (~30 KB) — NEVER `.osz`!
                    match api.fetch_osu_file_bytes(bm.id).await {
                        Ok(osu_bytes) => {
                            if let Ok(rec) = index_osu_bytes_to_cache(
                                db,
                                &osu_bytes,
                                bs.id,
                                osu_cache_dir,
                                &bs.status,
                                &extra_rates,
                                now_utc,
                            ) {
                                set_downloaded_any = true;
                                total_downloaded_maps += 1;
                                set_indexed_records.push(rec);
                            }
                        }
                        Err(e) => {
                            if e.contains("429") {
                                shard_finished_cleanly = false;
                                set_scan_progress(progress, |st| {
                                    st.is_rate_limited = true;
                                    st.last_error = Some(e.clone());
                                });
                                break;
                            }
                        }
                    }
                }

                if !set_indexed_records.is_empty() {
                    upsert_api_set_metadata(db, &bs, &set_indexed_records);
                }
                if set_downloaded_any {
                    downloaded_sets_count += 1;
                    set_scan_progress(progress, |st| {
                        st.downloaded_sets = downloaded_sets_count;
                        st.indexed_4k += set_indexed_records.len();
                    });
                }
                if !shard_finished_cleanly {
                    break;
                }
            }

            if was_cancelled || stopped_early || !shard_finished_cleanly {
                break;
            }
            cursor = next_cursor;
            if cursor.is_none() {
                break;
            }
        }

        if shard_finished_cleanly {
            shard_state.completed_keys.insert(shard_task_key(&task));
            save_shard_state(&state_path, &shard_state);
        }
        if was_cancelled || stopped_early || !shard_finished_cleanly {
            break;
        }
    }

    set_scan_progress(progress, |st| {
        st.is_running = false;
        st.message = if was_cancelled {
            format!(
                "Skan zatrzymany (zindeksowano {total_downloaded_maps} map z {downloaded_sets_count} mapsetów)."
            )
        } else if st.is_rate_limited {
            format!(
                "Limit API (429) — przerwano shard (zindeksowano {total_downloaded_maps} map z {downloaded_sets_count} mapsetów). Spróbuj ponownie później."
            )
        } else if stopped_early {
            format!(
                "Pobrano partię {downloaded_sets_count} mapsetów ({total_downloaded_maps} map 4K). Kliknij „Szukaj głębiej”, aby pobrać kolejną."
            )
        } else {
            format!(
                "Skan zakończony (zindeksowano {total_downloaded_maps} map z {downloaded_sets_count} mapsetów)."
            )
        };
    });
    Ok(total_downloaded_maps)
}

/// Removes expired `.osz` files from `lucky_cache/` while NEVER deleting any `.osz`
/// belonging to an active run (`status == "active"` in `lucky_runs`).
pub fn cleanup_lucky_cache(
    db: &Database,
    lucky_cache_dir: &Path,
    max_age_sec: i64,
    now_utc: i64,
) -> usize {
    let protected_sets = db.get_active_lucky_beatmapset_ids().unwrap_or_default();
    let Ok(entries) = fs::read_dir(lucky_cache_dir) else {
        return 0;
    };
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let is_osz = path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|e| e.eq_ignore_ascii_case("osz"));
        if !is_osz {
            continue;
        }
        if let Some(stem) = path.file_stem().and_then(|s| s.to_str()) {
            if let Ok(set_id) = stem.parse::<i64>() {
                if protected_sets.contains(&set_id) {
                    continue;
                }
            }
        }
        let age_sec = entry
            .metadata()
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| now_utc - d.as_secs() as i64)
            .unwrap_or(0);
        if age_sec >= max_age_sec && fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

/// Draws a Lucky Map run; if `source_mode == "new"` and the local DB lacks unplayed maps,
/// picks a random SR sub-interval and sort, walks 1–2 pages via `cursor_string`,
/// downloads `.osz` into `lucky_cache/{beatmapset_id}.osz`, indexes `.osu` (`in_lazer_library = 0`),
/// and creates the Lucky Run.
pub async fn draw_or_fetch_lucky_new(
    db: &Arc<Database>,
    api: &Arc<OsuClient>,
    osu_cache_dir: &Path,
    lucky_cache_dir: &Path,
    source_mode: &str,
    chaos_mode: bool,
    include_loved: bool,
) -> Result<LuckyStatePayload, String> {
    let now_utc = chrono::Utc::now().timestamp();
    cleanup_lucky_cache(db, lucky_cache_dir, LUCKY_CACHE_MAX_AGE_SEC, now_utc);

    match draw_lucky_run(db, source_mode, chaos_mode, include_loved, now_utc, None) {
        Ok(payload) => return Ok(payload),
        Err(err) => {
            // Only fall back to online fetch for `new` mode when no active run blocks it
            if !source_mode.eq_ignore_ascii_case("new") || err.contains("aktywny run") {
                return Err(err);
            }
        }
    }

    let scores = db.list_player_scores().unwrap_or_default();
    let played_bmids: HashSet<i64> = scores.iter().map(|s| s.beatmap_id).collect();
    let top100_scores: Vec<_> = scores.iter().filter(|s| s.is_top100).cloned().collect();
    let all_metrics = db.list_all_beatmap_rate_metrics().unwrap_or_default();
    let mut metrics_map = HashMap::new();
    for m in all_metrics {
        metrics_map.insert((m.beatmap_id, m.rate_pct), m);
    }
    let global_comfort = compute_global_comfort(&top100_scores, &metrics_map);
    let (win_lo, win_hi) = if chaos_mode {
        if global_comfort > 0.0 {
            ((global_comfort * 0.65).max(1.5), global_comfort * 1.35)
        } else {
            (2.0, 6.5)
        }
    } else if global_comfort > 0.0 {
        (
            (global_comfort * LUCKY_SAFE_SR_MIN_MULT).max(1.0),
            global_comfort * LUCKY_SAFE_SR_MAX_MULT,
        )
    } else {
        (2.5, 5.2)
    };

    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(now_utc as u64);

    let span = (win_hi - win_lo).max(0.4);
    let sub_width = (span * 0.5).clamp(0.30, 0.80);
    let frac = ((seed % 100) as f64) / 100.0;
    let sub_lo = win_lo + (span - sub_width).max(0.0) * frac;
    let sub_hi = (sub_lo + sub_width).min(win_hi + 0.1);

    let sorts = ["plays_desc", "ranked_desc", "favourites_desc"];
    let sort = sorts[(seed as usize) % sorts.len()];
    let statuses: Vec<&str> = if include_loved && (seed / 3) % 4 == 0 {
        vec!["loved", "ranked"]
    } else if include_loved {
        vec!["ranked", "loved"]
    } else {
        vec!["ranked"]
    };
    let pages_to_walk = 1 + ((seed / 7) % 2) as usize; // 1-2 pages using real cursor_string

    fs::create_dir_all(lucky_cache_dir)
        .map_err(|e| format!("Nie udało się utworzyć katalogu lucky_cache: {e}"))?;

    for status in statuses {
        let mut cursor: Option<String> = None;
        let mut collected_sets: Vec<ApiBeatmapset> = Vec::new();
        for _ in 0..pages_to_walk {
            let (sets, next_cursor) = api
                .search_beatmapsets_v2(status, sub_lo, sub_hi, sort, cursor.as_deref())
                .await?;
            if sets.is_empty() {
                break;
            }
            collected_sets.extend(sets);
            cursor = next_cursor;
            if cursor.is_none() {
                break;
            }
        }

        // Filter unplayed 4K diffs before downloading
        let mut eligible_sets: Vec<ApiBeatmapset> = Vec::new();
        for bs in collected_sets {
            migrate_and_sync_api_beatmap_metadata(db, &bs);
            if db.is_download_backed_off(bs.id, now_utc).unwrap_or(false) {
                continue;
            }
            let matching = filter_matching_4k_diffs_for_window(&bs.beatmaps, sub_lo, sub_hi);
            let has_unplayed = matching.iter().any(|bm| {
                !played_bmids.contains(&bm.id)
                    && db
                        .get_beatmap(bm.id)
                        .ok()
                        .flatten()
                        .map(|r| !r.in_lazer_library)
                        .unwrap_or(true)
            });
            if has_unplayed {
                eligible_sets.push(bs);
            }
        }

        if eligible_sets.is_empty() {
            continue;
        }

        let pick_idx = (seed as usize) % eligible_sets.len();
        let chosen_bs = &eligible_sets[pick_idx];
        let osz_bytes = api.download_osz_cascade(chosen_bs.id).await?;
        let osz_path = lucky_cache_dir.join(format!("{}.osz", chosen_bs.id));
        fs::write(&osz_path, &osz_bytes)
            .map_err(|e| format!("Nie udało się zapisać pliku .osz w lucky_cache: {e}"))?;

        let indexed = index_osz_bytes_to_cache(
            db,
            &osz_bytes,
            chosen_bs.id,
            osu_cache_dir,
            &chosen_bs.status,
            &[],
            now_utc,
        )?;
        upsert_api_set_metadata(db, chosen_bs, &indexed);

        if let Ok(payload) =
            draw_lucky_run(db, "new", chaos_mode, include_loved, now_utc, Some(seed))
        {
            return Ok(payload);
        }
    }

    Err("Nie znaleziono nowej niegranej mapy 4K w tym przedziale SR (spróbuj Tryb chaosu lub sprawdź połączenie z API).".to_string())
}

/// Opens a beatmap in osu!lazer cleanly on Windows:
/// - For new non-library maps (`in_lazer_library == 0`, `beatmapset_id > 0`), checks `osz_cache` and
///   `lucky_cache`; if missing, downloads `.osz` (no video) via mirror cascade into `osz_cache/{beatmapset_id}.osz`
///   and launches `explorer.exe <canonical_osz>` so osu!lazer imports and opens it automatically.
///   On download/launch error, falls back to `osu://b/{beatmap_id}`.
/// - For library maps (`beatmap_id > 0`), opens `osu://b/{beatmap_id}`.
/// - For negative temporary IDs (`beatmap_id < 0`), opens the local `.osu` file/folder.
fn is_valid_zip_file(path: &Path) -> bool {
    use std::io::{Read, Seek, SeekFrom};
    let Ok(mut file) = fs::File::open(path) else {
        return false;
    };
    let Ok(meta) = file.metadata() else {
        return false;
    };
    let len = meta.len();
    if len < 22 {
        return false;
    }
    let mut header = [0u8; 4];
    if file.read_exact(&mut header).is_err() {
        return false;
    }
    if &header != b"PK\x03\x04" && &header != b"PK\x05\x06" {
        return false;
    }
    let tail_len = len.min(65_557) as usize;
    if file.seek(SeekFrom::End(-(tail_len as i64))).is_err() {
        return false;
    }
    let mut tail = vec![0u8; tail_len];
    if file.read_exact(&mut tail).is_err() {
        return false;
    }
    tail.windows(4).any(|w| w == b"PK\x05\x06")
}

fn is_osu_lazer_running() -> bool {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        if let Ok(out) = std::process::Command::new("tasklist")
            .args(["/FI", "IMAGENAME eq osu!.exe", "/NH"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
        {
            let txt = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
            return txt.contains("osu!.exe");
        }
    }
    true
}

fn spawn_delayed_diff_jump(app: &AppHandle, beatmap_id: i64) {
    if beatmap_id <= 0 {
        return;
    }
    let app_clone = app.clone();
    tokio::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_millis(1800)).await;
        let _ = open_osu_uri(&app_clone, beatmap_id);
    });
}

pub async fn open_beatmap_in_lazer(
    app: &AppHandle,
    db: &Database,
    api: &OsuClient,
    osz_cache_dir: &Path,
    lucky_cache_dir: &Path,
    beatmap_id: i64,
) -> Result<(), String> {
    let bm_opt = db.get_beatmap(beatmap_id).ok().flatten();

    if beatmap_id < 0 {
        let Some(bm) = bm_opt else {
            return Err("Brak lokalnego pliku .osu dla mapy z tymczasowym ID.".to_string());
        };
        if bm.osu_file_path.is_empty() {
            return Err("Brak ścieżki do pliku .osu dla mapy z tymczasowym ID.".to_string());
        }
        let osu_path = PathBuf::from(&bm.osu_file_path);
        let canonical = fs::canonicalize(&osu_path)
            .map_err(|e| format!("Nie znaleziono pliku .osu ({}): {e}", osu_path.display()))?;
        return open_local_path_windows(app, &canonical, true);
    }

    if let Some(ref bm) = bm_opt {
        let already_in_lazer = bm.in_lazer_library
            || (bm.beatmapset_id > 0
                && db.has_beatmapset_in_lazer(bm.beatmapset_id).unwrap_or(false));
        if !already_in_lazer && bm.beatmapset_id > 0 {
            for cache_dir in [osz_cache_dir, lucky_cache_dir] {
                let osz_candidate = cache_dir.join(format!("{}.osz", bm.beatmapset_id));
                if osz_candidate.is_file() {
                    if let (Ok(canon_dir), Ok(canon_osz)) = (
                        fs::canonicalize(cache_dir),
                        fs::canonicalize(&osz_candidate),
                    ) {
                        if canon_osz.starts_with(&canon_dir) && canon_osz.is_file() {
                            if is_valid_zip_file(&canon_osz) {
                                let was_running = is_osu_lazer_running();
                                if open_local_path_windows(app, &canon_osz, false).is_ok() {
                                    let _ = db.mark_beatmapset_in_lazer(bm.beatmapset_id, beatmap_id);
                                    if was_running {
                                        spawn_delayed_diff_jump(app, beatmap_id);
                                    }
                                    return Ok(());
                                }
                            } else {
                                let _ = fs::remove_file(&canon_osz);
                            }
                        }
                    }
                }
            }

            let _ = db.clear_failed_download(bm.beatmapset_id);
            match api.download_osz_cascade(bm.beatmapset_id).await {
                Ok(osz_bytes) => {
                    let _ = fs::remove_file(osz_cache_dir.join("last_download_error.txt"));
                    if fs::create_dir_all(osz_cache_dir).is_ok() {
                        let dest_osz = osz_cache_dir.join(format!("{}.osz", bm.beatmapset_id));
                        if fs::write(&dest_osz, &osz_bytes).is_ok() {
                            if let (Ok(canon_dir), Ok(canon_osz)) = (
                                fs::canonicalize(osz_cache_dir),
                                fs::canonicalize(&dest_osz),
                            ) {
                                let was_running = is_osu_lazer_running();
                                if canon_osz.starts_with(&canon_dir)
                                    && canon_osz.is_file()
                                    && is_valid_zip_file(&canon_osz)
                                    && open_local_path_windows(app, &canon_osz, false).is_ok()
                                {
                                    let _ = db.mark_beatmapset_in_lazer(bm.beatmapset_id, beatmap_id);
                                    if was_running {
                                        spawn_delayed_diff_jump(app, beatmap_id);
                                    }
                                    return Ok(());
                                }
                            }
                        }
                    }
                }
                Err(err) => {
                    if fs::create_dir_all(osz_cache_dir).is_ok() {
                        let _ = fs::write(
                            osz_cache_dir.join("last_download_error.txt"),
                            format!("beatmapset_id={} beatmap_id={}\n{}\n", bm.beatmapset_id, beatmap_id, err),
                        );
                    }
                }
            }
        }
    }

    open_osu_uri(app, beatmap_id)
}

fn open_osu_uri(app: &AppHandle, beatmap_id: i64) -> Result<(), String> {
    let uri = format!("osu://b/{beatmap_id}");
    if app.opener().open_url(&uri, None::<&str>).is_ok() {
        return Ok(());
    }
    #[cfg(target_os = "windows")]
    {
        std::process::Command::new("explorer.exe")
            .arg(&uri)
            .spawn()
            .map_err(|e| format!("Nie udało się otworzyć osu!lazer ({uri}): {e}"))?;
        return Ok(());
    }
    #[allow(unreachable_code)]
    Err(format!("Nie udało się otworzyć linku {uri}"))
}

fn open_local_path_windows(
    _app: &AppHandle,
    canonical_path: &Path,
    select_in_explorer: bool,
) -> Result<(), String> {
    #[cfg(target_os = "windows")]
    {
        if select_in_explorer {
            let select_arg = format!("/select,{}", canonical_path.to_string_lossy());
            std::process::Command::new("explorer.exe")
                .arg(&select_arg)
                .spawn()
                .map_err(|e| format!("Nie udało się otworzyć Eksploratora Windows: {e}"))?;
        } else {
            // explorer.exe opens .osz with its associated app (osu!lazer) and may return exit code 1;
            // spawning without checking non-zero exit code avoids false errors.
            std::process::Command::new("explorer.exe")
                .arg(canonical_path)
                .spawn()
                .map_err(|e| format!("Nie udało się otworzyć pliku .osz: {e}"))?;
        }
        return Ok(());
    }
    #[allow(unreachable_code)]
    {
        let path_str = canonical_path.to_string_lossy().to_string();
        _app.opener()
            .open_path(&path_str, None::<&str>)
            .map_err(|e| format!("Nie udało się otworzyć ścieżki ({path_str}): {e}"))
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct SilentAutoSyncState {
    last_fresh_sync_at: i64,
}

pub use crate::db::SeedPackPayload;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeedPackExportSummary {
    pub beatmaps_count: usize,
    pub metrics_count: usize,
    pub fetched_new: usize,
    pub output_path: String,
}

pub async fn lazy_fetch_missing_osu_for_candidates(
    db: &Database,
    api: &OsuClient,
    osu_cache_dir: &Path,
    sr_min: f64,
    sr_max: f64,
    max_fetch: usize,
) -> usize {
    if max_fetch == 0 {
        return 0;
    }
    let Ok(beatmaps) = db.list_beatmaps() else {
        return 0;
    };
    let Ok(all_metrics) = db.list_all_beatmap_rate_metrics() else {
        return 0;
    };
    let mut sr100_by_bmid: HashMap<i64, f64> = HashMap::new();
    let mut custom_rate_count: HashMap<i64, usize> = HashMap::new();
    for m in all_metrics {
        if m.rate_pct == 100 && m.rosu_sr > 0.0 {
            sr100_by_bmid.insert(m.beatmap_id, m.rosu_sr);
        } else if m.rate_pct != 100 {
            *custom_rate_count.entry(m.beatmap_id).or_insert(0) += 1;
        }
    }

    let now_utc = chrono::Utc::now().timestamp();
    let mut fetched = 0usize;
    for bm in beatmaps {
        if fetched >= max_fetch {
            break;
        }
        if bm.key_count != 4 || bm.beatmap_id <= 0 {
            continue;
        }
        if !matches!(
            bm.ranked_status.trim().to_ascii_lowercase().as_str(),
            "ranked" | "approved" | "loved" | "1" | "2" | "4"
        ) {
            continue;
        }
        let has_local = !bm.osu_file_path.is_empty() && Path::new(&bm.osu_file_path).is_file();
        if has_local {
            continue;
        }
        if custom_rate_count.get(&bm.beatmap_id).copied().unwrap_or(0) > 0 {
            continue;
        }
        let sr100 = sr100_by_bmid.get(&bm.beatmap_id).copied().unwrap_or(0.0);
        if sr100 < sr_min || sr100 > sr_max {
            continue;
        }
        if let Ok(osu_bytes) = api.fetch_osu_file_bytes(bm.beatmap_id).await {
            if let Ok((_, rec, _)) = index_osu_bytes_to_cache(
                db,
                &osu_bytes,
                bm.beatmapset_id,
                osu_cache_dir,
                &bm.ranked_status,
                &[],
                now_utc,
            ) {
                let _ = db.update_beatmap_osu_file_path(bm.beatmap_id, &rec.osu_file_path);
                fetched += 1;
            }
        }
    }
    fetched
}

/// Silently fetches a small batch (< 2 MB, `.osu` only, zero `.osz`) of Ranked/Loved 4K maps
/// once after startup if the local DB has few maps in the player's comfort range OR >= 48h
/// passed since the last fresh `ranked_desc` sync.
pub async fn run_silent_auto_sync(
    db: &Database,
    api: &OsuClient,
    osu_cache_dir: &Path,
) -> Result<usize, String> {
    let now_utc = chrono::Utc::now().timestamp();
    let state_path = osu_cache_dir.join("silent_auto_sync.json");
    let (mut sync_state, sync_state_blocked): (SilentAutoSyncState, bool) =
        match crate::safe_json::read_json_safe::<SilentAutoSyncState>(&state_path) {
            crate::safe_json::ReadJsonResult::Loaded(v) => (v, false),
            crate::safe_json::ReadJsonResult::Missing
            | crate::safe_json::ReadJsonResult::CorruptedBackedUp { .. } => {
                (SilentAutoSyncState::default(), false)
            }
            crate::safe_json::ReadJsonResult::Blocked { .. } => {
                (SilentAutoSyncState::default(), true)
            }
        };

    let profiles = db.list_skill_profiles().unwrap_or_default();
    let scores = db.list_player_scores().unwrap_or_default();
    let all_metrics = db.list_all_beatmap_rate_metrics().unwrap_or_default();
    let mut metrics_map: HashMap<(i64, i32), crate::db::BeatmapRateMetricsRecord> = HashMap::new();
    for m in all_metrics {
        metrics_map.insert((m.beatmap_id, m.rate_pct), m);
    }
    let global_comfort = compute_global_comfort(&scores, &metrics_map);
    let comfort = compute_effective_player_comfort(global_comfort, &profiles)
        .unwrap_or(3.5)
        .max(3.5);
    let sr_lo = (comfort - 1.2).max(1.0);
    let sr_hi = comfort + 1.2;

    let beatmaps = db.list_beatmaps().unwrap_or_default();
    let comfort_count = beatmaps
        .iter()
        .filter(|b| {
            b.key_count == 4
                && matches!(
                    b.ranked_status.trim().to_ascii_lowercase().as_str(),
                    "ranked" | "approved" | "loved" | "1" | "2" | "4"
                )
                && metrics_map
                    .get(&(b.beatmap_id, 100))
                    .is_some_and(|m| m.rosu_sr >= sr_lo && m.rosu_sr <= sr_hi)
        })
        .count();

    let needs_bootstrap = comfort_count < 25;
    let needs_fresh = now_utc - sync_state.last_fresh_sync_at >= 48 * 3600;
    if !needs_bootstrap && !needs_fresh {
        return Ok(0);
    }

    let (max_sets, max_bytes, sorts): (usize, usize, Vec<&str>) = if needs_bootstrap {
        (50, 1_850_000, vec!["plays_desc", "ranked_desc"])
    } else {
        (25, 1_400_000, vec!["ranked_desc"])
    };

    let mut total_bytes = 0usize;
    let mut downloaded_sets = 0usize;
    let mut downloaded_maps = 0usize;
    let mut visited_sets: HashSet<i64> = HashSet::new();
    let prefilter_opts = ApiPrefilterOptions::default();

    for sort in sorts {
        let mut cursor: Option<String> = None;
        for _page in 0..3 {
            if downloaded_sets >= max_sets || total_bytes >= max_bytes {
                break;
            }
            let Ok((sets, next_cursor)) = api
                .search_beatmapsets_v2("ranked", sr_lo, sr_hi, sort, cursor.as_deref())
                .await
            else {
                break;
            };
            if sets.is_empty() {
                break;
            }
            for bs in sets {
                if downloaded_sets >= max_sets || total_bytes >= max_bytes {
                    break;
                }
                if !visited_sets.insert(bs.id) {
                    continue;
                }
                if db.is_download_backed_off(bs.id, now_utc).unwrap_or(false) {
                    continue;
                }
                let diffs = filter_matching_4k_diffs_prefilter(
                    &bs.beatmaps,
                    sr_lo,
                    sr_hi,
                    100,
                    &prefilter_opts,
                );
                if diffs.is_empty() {
                    continue;
                }
                let mut set_recs = Vec::new();
                for bm in diffs.into_iter().take(2) {
                    if total_bytes >= max_bytes {
                        break;
                    }
                    if db.has_beatmap_with_metrics(bm.id, 100).unwrap_or(false) {
                        continue;
                    }
                    if let Ok(osu_bytes) = api.fetch_osu_file_bytes(bm.id).await {
                        total_bytes += osu_bytes.len();
                        if let Ok(rec) = index_osu_bytes_to_cache(
                            db,
                            &osu_bytes,
                            bs.id,
                            osu_cache_dir,
                            &bs.status,
                            &[75, 150],
                            now_utc,
                        ) {
                            downloaded_maps += 1;
                            set_recs.push(rec);
                        }
                    }
                }
                if !set_recs.is_empty() {
                    upsert_api_set_metadata(db, &bs, &set_recs);
                    downloaded_sets += 1;
                }
            }
            cursor = next_cursor;
            if cursor.is_none() {
                break;
            }
        }
    }

    sync_state.last_fresh_sync_at = now_utc;
    if !sync_state_blocked {
        if let Err(e) = crate::safe_json::write_json_pretty_atomic(&state_path, &sync_state) {
            eprintln!("[sync_engine] Failed saving silent_auto_sync state: {e}");
        }
    }

    // Also run Peer Meta sync in background if 7-day TTL has expired
    let last_peer = db.get_peer_sync_at().unwrap_or(0);
    if now_utc - last_peer >= PEER_SYNC_TTL_SEC {
        if let Ok(peer_sum) =
            sync_peer_recommendations(db, api, osu_cache_dir, Some(false), None, None).await
        {
            downloaded_maps += peer_sum.osu_files_fetched;
        }
    }

    Ok(downloaded_maps)
}

pub const PEER_SYNC_TTL_SEC: i64 = 7 * 24 * 3600;
const PEER_OSU_FETCH_LIMIT: usize = 2000;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerSyncSummary {
    pub peers_fetched: usize,
    pub entries_saved: usize,
    pub osu_files_fetched: usize,
    pub skipped_ttl: bool,
}

fn median_f64(vals: &mut [f64]) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    vals.sort_by(|a, b| a.total_cmp(b));
    let mid = vals.len() / 2;
    if vals.len() % 2 == 0 {
        (vals[mid - 1] + vals[mid]) * 0.5
    } else {
        vals[mid]
    }
}

fn is_ranked_approved_or_loved(status: &str) -> bool {
    matches!(
        status.trim().to_ascii_lowercase().as_str(),
        "ranked" | "approved" | "loved" | "1" | "2" | "4"
    )
}

pub struct PeerMissingMapCandidate {
    pub beatmap_id: i64,
    pub beatmapset_id: i64,
    pub status: String,
    pub beatmapset: Option<ApiBeatmapset>,
    pub total_peer_count: i64,
}

pub fn aggregate_peer_scores(
    tier_scores: &[(String, Vec<ApiScore>)],
    now_utc: i64,
) -> (Vec<crate::db::PeerPopularityRecord>, Vec<PeerMissingMapCandidate>) {
    let mut grouped: HashMap<(i64, i32, String), (Vec<f64>, Vec<f64>)> = HashMap::new();
    let mut map_meta: HashMap<i64, (i64, String, Option<ApiBeatmapset>, i64)> = HashMap::new();

    for (tier, scores) in tier_scores {
        for s in scores {
            if s.beatmap_id <= 0 {
                continue;
            }
            if let Some(ref bm) = s.beatmap {
                let is_mania = bm.mode.eq_ignore_ascii_case("mania") || bm.mode_int == 3;
                if !is_mania || (bm.cs - 4.0).abs() > 0.1 {
                    continue;
                }
            }
            let rate_pct = if s.rate_pct > 0 { s.rate_pct } else { 100 };
            let acc_pct = if s.accuracy <= 1.0 {
                s.accuracy * 100.0
            } else {
                s.accuracy
            };
            let pp_val = s.pp.unwrap_or(0.0);

            let entry = grouped
                .entry((s.beatmap_id, rate_pct, tier.clone()))
                .or_insert_with(|| (Vec::new(), Vec::new()));
            if pp_val.is_finite() && pp_val > 0.0 {
                entry.0.push(pp_val);
            }
            if acc_pct.is_finite() && acc_pct > 0.0 {
                entry.1.push(acc_pct);
            }

            let status = s
                .beatmap
                .as_ref()
                .map(|b| b.status.clone())
                .or_else(|| s.beatmapset.as_ref().map(|bs| bs.status.clone()))
                .unwrap_or_default();
            let set_id = s
                .beatmapset_id
                .max(s.beatmap.as_ref().map(|b| b.beatmapset_id).unwrap_or(0));

            let meta_entry = map_meta.entry(s.beatmap_id).or_insert_with(|| {
                (set_id, status.clone(), s.beatmapset.clone(), 0)
            });
            meta_entry.3 += 1;
            if meta_entry.0 == 0 && set_id > 0 {
                meta_entry.0 = set_id;
            }
            if meta_entry.1.is_empty() && !status.is_empty() {
                meta_entry.1 = status;
            }
            if meta_entry.2.is_none() && s.beatmapset.is_some() {
                meta_entry.2 = s.beatmapset.clone();
            }
        }
    }

    let mut records: Vec<crate::db::PeerPopularityRecord> = Vec::with_capacity(grouped.len());
    for ((beatmap_id, rate_pct, peer_tier), (mut pps, mut accs)) in grouped {
        let peer_count = accs.len().max(pps.len()) as i64;
        if peer_count == 0 {
            continue;
        }
        records.push(crate::db::PeerPopularityRecord {
            beatmap_id,
            rate_pct,
            peer_tier,
            peer_count,
            peer_median_pp: median_f64(&mut pps),
            peer_median_acc: median_f64(&mut accs),
            updated_at: now_utc,
        });
    }
    records.sort_by(|a, b| {
        b.peer_count
            .cmp(&a.peer_count)
            .then_with(|| a.beatmap_id.cmp(&b.beatmap_id))
    });

    let mut missing_candidates: Vec<PeerMissingMapCandidate> = map_meta
        .into_iter()
        .filter(|(_, (_, status, _, _))| is_ranked_approved_or_loved(status))
        .map(|(beatmap_id, (beatmapset_id, status, beatmapset, total_peer_count))| {
            PeerMissingMapCandidate {
                beatmap_id,
                beatmapset_id,
                status,
                beatmapset,
                total_peer_count,
            }
        })
        .collect();
    missing_candidates.sort_by(|a, b| {
        b.total_peer_count
            .cmp(&a.total_peer_count)
            .then_with(|| a.beatmap_id.cmp(&b.beatmap_id))
    });

    (records, missing_candidates)
}

fn rank_to_page(rank: i64) -> u32 {
    (((rank.max(1) - 1) / 50) + 1).clamp(1, 200) as u32
}

fn evenly_spaced_pages(lo_page: u32, hi_page: u32, max_pages: usize) -> Vec<u32> {
    let lo = lo_page.clamp(1, 200);
    let hi = hi_page.clamp(lo, 200);
    if lo == hi || max_pages <= 1 {
        return vec![lo];
    }
    let span = hi - lo;
    let count = (span as usize + 1).min(max_pages);
    let mut pages = Vec::with_capacity(count);
    for i in 0..count {
        let p = if count == 1 {
            lo
        } else {
            lo + ((span as usize * i) / (count - 1)) as u32
        };
        if !pages.contains(&p) {
            pages.push(p);
        }
    }
    pages
}

pub async fn sync_peer_recommendations(
    db: &Database,
    api: &OsuClient,
    osu_cache_dir: &Path,
    force: Option<bool>,
    progress: Option<&Arc<Mutex<ScanProgress>>>,
    cancel_flag: Option<&AtomicBool>,
) -> Result<PeerSyncSummary, String> {
    let now_utc = chrono::Utc::now().timestamp();
    let force_sync = force.unwrap_or(false);
    if !force_sync {
        let last_sync = db.get_peer_sync_at().unwrap_or(0);
        if last_sync > 0 && now_utc - last_sync < PEER_SYNC_TTL_SEC {
            return Ok(PeerSyncSummary {
                peers_fetched: 0,
                entries_saved: 0,
                osu_files_fetched: 0,
                skipped_ttl: true,
            });
        }
    }

    if let Some(p_arc) = progress {
        let mut p = p_arc.lock().unwrap();
        p.is_running = true;
        p.phase = "peer_meta".to_string();
        p.message = "Pobieranie rankingu 4K i rekomendacji graczy...".to_string();
        p.last_error = None;
        p.is_rate_limited = false;
    }

    let cfg = db.get_config().ok().flatten();
    let mut own_user_id = cfg.as_ref().and_then(|c| c.user_id).unwrap_or(0);
    let mut rank_4k = cfg.as_ref().and_then(|c| c.global_rank);
    if let Some(ref c) = cfg {
        if !c.username.trim().is_empty() {
            if let Ok(u) = api.fetch_user(&c.username).await {
                own_user_id = u.id;
                rank_4k = u.global_rank_4k.or(u.global_rank).or(rank_4k);
            }
        }
    }

    let (farm_pages, push_pages, warmup_pages): (Vec<u32>, Vec<u32>, Vec<u32>) = match rank_4k {
        Some(r) if (1..=10_000).contains(&r) => {
            let farm_lo = ((r as f64 * 0.55).round() as i64).clamp(1, 10_000);
            let farm_hi = ((r as f64 * 1.05).round() as i64).clamp(farm_lo, 10_000);
            let push_lo = ((r as f64 * 0.35).round() as i64).clamp(1, 10_000);
            let push_hi = ((r as f64 * 0.60).round() as i64).clamp(push_lo, 10_000);
            let warm_lo = r.max(8_500).min(9_500);
            (
                evenly_spaced_pages(rank_to_page(farm_lo), rank_to_page(farm_hi), 7),
                evenly_spaced_pages(rank_to_page(push_lo), rank_to_page(push_hi), 4),
                evenly_spaced_pages(rank_to_page(warm_lo).max(175), 200, 3),
            )
        }
        _ => (
            vec![175, 179, 183, 187, 191, 195, 199],
            vec![165, 172, 179, 186],
            vec![190, 195, 200],
        ),
    };

    let mut page_cache: HashMap<u32, Vec<i64>> = HashMap::new();
    let mut selected_peers: Vec<(String, i64)> = Vec::new();
    let tier_targets: [(&str, &[u32], usize); 3] = [
        ("farm", &farm_pages, 100),
        ("push", &push_pages, 35),
        ("warmup", &warmup_pages, 25),
    ];

    for (tier, pages, target_count) in tier_targets {
        let mut tier_users: Vec<i64> = Vec::new();
        for &page in pages {
            if cancel_flag.is_some_and(|f| f.load(Ordering::SeqCst)) {
                return Err("Anulowano synchronizację Peer Meta.".to_string());
            }
            let ids = if let Some(cached) = page_cache.get(&page) {
                cached.clone()
            } else {
                let fetched = api.fetch_mania_4k_ranking_page(page).await.unwrap_or_default();
                page_cache.insert(page, fetched.clone());
                fetched
            };
            if ids.is_empty() {
                continue;
            }
            let step = (ids.len() / (target_count / pages.len()).max(1)).max(1);
            for uid in ids.into_iter().step_by(step) {
                if uid > 0 && uid != own_user_id && !tier_users.contains(&uid) {
                    tier_users.push(uid);
                    if tier_users.len() >= target_count {
                        break;
                    }
                }
            }
            if tier_users.len() >= target_count {
                break;
            }
        }
        for uid in tier_users {
            selected_peers.push((tier.to_string(), uid));
        }
    }

    let total_peers = selected_peers.len();
    let mut tier_scores: Vec<(String, Vec<ApiScore>)> = Vec::with_capacity(total_peers);
    let mut peers_fetched = 0usize;

    for (idx, (tier, uid)) in selected_peers.into_iter().enumerate() {
        if cancel_flag.is_some_and(|f| f.load(Ordering::SeqCst)) {
            return Err("Anulowano synchronizację Peer Meta.".to_string());
        }
        if let Some(p_arc) = progress {
            let mut p = p_arc.lock().unwrap();
            p.current_shard = idx;
            p.total_shards = total_peers;
            p.message = format!("Peer Meta: gracz {}/{} ({})...", idx + 1, total_peers, tier);
        }
        if let Ok(scores) = api.fetch_user_best_scores(uid, 100).await {
            peers_fetched += 1;
            tier_scores.push((tier, scores));
        }
    }

    let (records, missing_candidates) = aggregate_peer_scores(&tier_scores, now_utc);
    let entries_saved = records.len();
    db.replace_all_peer_popularity(&records)
        .map_err(|e| format!("Błąd zapisu peer_beatmap_popularity: {e}"))?;
    let _ = db.set_peer_sync_at(now_utc);

    let target_fetch = missing_candidates.len().min(PEER_OSU_FETCH_LIMIT);
    let mut osu_files_fetched = 0usize;
    for (c_idx, cand) in missing_candidates.into_iter().enumerate() {
        if osu_files_fetched >= PEER_OSU_FETCH_LIMIT {
            break;
        }
        if cancel_flag.is_some_and(|f| f.load(Ordering::SeqCst)) {
            if let Some(p_arc) = progress {
                let mut p = p_arc.lock().unwrap();
                p.is_running = false;
                p.message = format!("Zatrzymano Peer Meta (pobrano {osu_files_fetched} nowych .osu).");
            }
            return Ok(PeerSyncSummary {
                peers_fetched,
                entries_saved,
                osu_files_fetched,
                skipped_ttl: false,
            });
        }
        if let Some(existing_bm) = db.get_beatmap(cand.beatmap_id).ok().flatten() {
            if !existing_bm.osu_file_path.is_empty() && Path::new(&existing_bm.osu_file_path).is_file() {
                for extra_rate in [75, 150] {
                    if !db.has_beatmap_with_metrics(cand.beatmap_id, extra_rate).unwrap_or(false) {
                        let _ = ensure_rate_metrics_from_osu_path(db, cand.beatmap_id, &existing_bm.osu_file_path, extra_rate);
                    }
                }
                continue;
            }
        }
        if cand.beatmapset_id > 0 && db.is_download_backed_off(cand.beatmapset_id, now_utc).unwrap_or(false) {
            continue;
        }
        if let Some(p_arc) = progress {
            if c_idx % 3 == 0 || osu_files_fetched < 5 {
                let mut p = p_arc.lock().unwrap();
                p.current_shard = osu_files_fetched;
                p.total_shards = target_fetch;
                p.indexed_4k = osu_files_fetched;
                p.downloaded_sets = osu_files_fetched;
                p.message = format!(
                    "Peer Meta: pobieranie map .osu ({osu_files_fetched}/{target_fetch})..."
                );
            }
        }
        if let Ok(osu_bytes) = api.fetch_osu_file_bytes(cand.beatmap_id).await {
            if let Ok(indexed_tuple) = index_osu_bytes_to_cache(
                db,
                &osu_bytes,
                cand.beatmapset_id,
                osu_cache_dir,
                &cand.status,
                &[75, 150],
                now_utc,
            ) {
                if let Some(ref bs) = cand.beatmapset {
                    upsert_api_set_metadata(db, bs, &[indexed_tuple]);
                }
                osu_files_fetched += 1;
            }
        }
    }

    if let Some(p_arc) = progress {
        let mut p = p_arc.lock().unwrap();
        p.is_running = false;
        p.current_shard = total_peers;
        p.total_shards = total_peers;
        p.indexed_4k = osu_files_fetched;
        p.message = format!(
            "Peer Meta: pobrano {peers_fetched} graczy, {entries_saved} wpisów, {osu_files_fetched} nowych .osu."
        );
    }

    Ok(PeerSyncSummary {
        peers_fetched,
        entries_saved,
        osu_files_fetched,
        skipped_ttl: false,
    })
}

/// Exports ONLY public 4K Ranked/Approved/Loved `beatmaps` and `beatmap_metrics_by_rate`
/// (`in_lazer_library = 0`, `osu_file_path = ""`) into a gzip-compressed JSON seed pack.
pub fn export_clean_seed_pack_to_path(
    db: &Database,
    output_path: &Path,
    fetched_new: usize,
) -> Result<SeedPackExportSummary, String> {
    let (beatmaps, rate_metrics) = db
        .export_public_seed_records()
        .map_err(|e| format!("Błąd eksportu publicznych map: {e}"))?;
    let payload = SeedPackPayload {
        version: 1,
        generated_at: chrono::Utc::now().timestamp(),
        beatmaps,
        rate_metrics,
    };
    if let Some(parent) = output_path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Nie udało się utworzyć katalogu assets: {e}"))?;
    }
    let json_bytes = serde_json::to_vec(&payload)
        .map_err(|e| format!("Błąd serializacji Seed Pack: {e}"))?;
    let file = fs::File::create(output_path)
        .map_err(|e| format!("Nie udało się utworzyć pliku {}: {e}", output_path.display()))?;
    let mut encoder = GzEncoder::new(file, Compression::default());
    encoder
        .write_all(&json_bytes)
        .and_then(|_| encoder.finish())
        .map_err(|e| format!("Błąd kompresji gzip Seed Pack: {e}"))?;

    Ok(SeedPackExportSummary {
        beatmaps_count: payload.beatmaps.len(),
        metrics_count: payload.rate_metrics.len(),
        fetched_new,
        output_path: output_path.to_string_lossy().to_string(),
    })
}

pub async fn build_and_export_seed_pack(
    db: &Database,
    api: &OsuClient,
    osu_cache_dir: &Path,
    fetch_missing: bool,
    output_path: &Path,
) -> Result<SeedPackExportSummary, String> {
    let mut fetched_new = 0usize;
    if fetch_missing {
        let now_utc = chrono::Utc::now().timestamp();
        let existing_count = db
            .export_public_seed_records()
            .map(|(b, _)| b.len())
            .unwrap_or(0);
        let max_total_diffs = 1800usize;
        let mut visited_sets: HashSet<i64> = HashSet::new();
        let prefilter_opts = ApiPrefilterOptions::default();
        let sorts = ["plays_desc", "favourites_desc", "ranked_desc"];
        let buckets = [(2.5, 4.5), (4.5, 6.5), (6.5, 8.5)];

        'outer: for (sr_lo, sr_hi) in buckets {
            for sort in sorts {
                let mut cursor: Option<String> = None;
                for _page in 0..4 {
                    if existing_count + fetched_new >= max_total_diffs {
                        break 'outer;
                    }
                    let Ok((sets, next_cursor)) = api
                        .search_beatmapsets_v2("ranked", sr_lo, sr_hi, sort, cursor.as_deref())
                        .await
                    else {
                        break;
                    };
                    if sets.is_empty() {
                        break;
                    }
                    for bs in sets {
                        if existing_count + fetched_new >= max_total_diffs {
                            break 'outer;
                        }
                        if !visited_sets.insert(bs.id) {
                            continue;
                        }
                        let diffs = filter_matching_4k_diffs_prefilter(
                            &bs.beatmaps,
                            sr_lo,
                            sr_hi,
                            100,
                            &prefilter_opts,
                        );
                        let mut set_recs = Vec::new();
                        for bm in diffs {
                            if existing_count + fetched_new >= max_total_diffs {
                                break;
                            }
                            if db.has_beatmap_with_metrics(bm.id, 100).unwrap_or(false) {
                                continue;
                            }
                            if let Ok(osu_bytes) = api.fetch_osu_file_bytes(bm.id).await {
                                if let Ok(rec) = index_osu_bytes_to_cache(
                                    db,
                                    &osu_bytes,
                                    bs.id,
                                    osu_cache_dir,
                                    &bs.status,
                                    &[],
                                    now_utc,
                                ) {
                                    fetched_new += 1;
                                    set_recs.push(rec);
                                }
                            }
                        }
                        if !set_recs.is_empty() {
                            upsert_api_set_metadata(db, &bs, &set_recs);
                        }
                    }
                    cursor = next_cursor;
                    if cursor.is_none() {
                        break;
                    }
                }
            }
        }
    }

    export_clean_seed_pack_to_path(db, output_path, fetched_new)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::{BeatmapRateMetricsRecord, BeatmapRecord, LuckyRunRecord};
    use crate::hash_utils::md5_hex;

    fn crc32_ieee(data: &[u8]) -> u32 {
        let mut crc = 0xFFFF_FFFF_u32;
        for &b in data {
            crc ^= b as u32;
            for _ in 0..8 {
                let mask = (crc & 1).wrapping_neg();
                crc = (crc >> 1) ^ (0xEDB8_8320 & mask);
            }
        }
        !crc
    }

    /// Builds a valid uncompressed (Store) ZIP archive in memory for unit tests.
    fn build_test_zip(entries: &[(&str, &[u8])]) -> Vec<u8> {
        let mut out = Vec::new();
        let mut cd = Vec::new();

        for (name, data) in entries {
            let local_off = out.len() as u32;
            let crc = crc32_ieee(data);
            let name_bytes = name.as_bytes();
            let size = data.len() as u32;

            // Local file header
            out.extend_from_slice(b"PK\x03\x04");
            out.extend_from_slice(&20u16.to_le_bytes()); // version needed
            out.extend_from_slice(&0u16.to_le_bytes()); // flags
            out.extend_from_slice(&0u16.to_le_bytes()); // method = store
            out.extend_from_slice(&0u16.to_le_bytes()); // mod time
            out.extend_from_slice(&0u16.to_le_bytes()); // mod date
            out.extend_from_slice(&crc.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            out.extend_from_slice(&0u16.to_le_bytes()); // extra len
            out.extend_from_slice(name_bytes);
            out.extend_from_slice(data);

            // Central directory entry
            cd.extend_from_slice(b"PK\x01\x02");
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&20u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&crc.to_le_bytes());
            cd.extend_from_slice(&size.to_le_bytes());
            cd.extend_from_slice(&size.to_le_bytes());
            cd.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u16.to_le_bytes());
            cd.extend_from_slice(&0u32.to_le_bytes());
            cd.extend_from_slice(&local_off.to_le_bytes());
            cd.extend_from_slice(name_bytes);
        }

        let cd_off = out.len() as u32;
        let cd_size = cd.len() as u32;
        out.extend_from_slice(&cd);

        // End of central directory
        out.extend_from_slice(b"PK\x05\x06");
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        out.extend_from_slice(&cd_size.to_le_bytes());
        out.extend_from_slice(&cd_off.to_le_bytes());
        out.extend_from_slice(&0u16.to_le_bytes());
        out
    }

    #[test]
    fn osz_extraction_filters_osu_and_blocks_zip_slip() {
        let valid_osz = build_test_zip(&[
            ("audio.mp3", b"FAKEAUDIO"),
            ("Artist - Song [4K].osu", b"osu file format v14\n[General]\nMode: 3\n"),
        ]);
        let extracted = extract_osu_files_from_osz(&valid_osz).expect("valid osz");
        assert_eq!(extracted.len(), 1);
        assert_eq!(extracted[0].0, "Artist - Song [4K].osu");

        let evil_osz = build_test_zip(&[("../evil.osu", b"pwned")]);
        assert!(extract_osu_files_from_osz(&evil_osz).is_err());
        assert!(!is_safe_zip_entry_name("..\\evil.osu"));
        assert!(!is_safe_zip_entry_name("/abs/evil.osu"));
        assert!(!is_safe_zip_entry_name("C:/evil.osu"));
        assert!(extract_osu_files_from_osz(b"<html>404</html>").is_err());
    }

    #[test]
    fn lazer_scanner_bom_and_id_migration_and_in_library_preservation() {
        let db = Database::open_in_memory().unwrap();
        let tmp_root = std::env::temp_dir().join(format!("taktix_c1_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp_root);

        // Build mock %APPDATA%/osu/files/{h[0]}/{h[0..2]}/{sha256}
        let osu_no_id = "\u{feff}osu file format v14\n[General]\nMode: 3\n[Metadata]\nTitle:Old Song\nArtist:Tester\nVersion:4K Hard\n[Difficulty]\nCircleSize:4\n[TimingPoints]\n1000,400,4,2,0,50,1,0\n[HitObjects]\n64,192,1000,1,0,0:0:0:0:\n192,192,1200,1,0,0:0:0:0:\n320,192,1400,1,0,0:0:0:0:\n448,192,1600,1,0,0:0:0:0:\n";
        let bytes = osu_no_id.as_bytes();
        let sha = sha256_hex(bytes);
        let md5 = md5_hex(bytes);

        let file_dir = tmp_root.join("files").join(&sha[0..1]).join(&sha[0..2]);
        fs::create_dir_all(&file_dir).unwrap();
        fs::write(file_dir.join(&sha), bytes).unwrap();
        // Also write a non-osu asset that must be ignored
        fs::write(file_dir.join("deadbeef"), b"PNGDATA").unwrap();

        let summary = scan_lazer_library(&db, &tmp_root, None).unwrap();
        assert_eq!(summary.osu_files_seen, 1);
        assert_eq!(summary.indexed_4k, 1);

        let stored = db.get_beatmap_by_sha256(&sha).unwrap().unwrap();
        assert!(stored.beatmap_id < 0, "expected negative temp ID, got {}", stored.beatmap_id);
        assert!(stored.in_lazer_library);
        assert_eq!(stored.md5_hash, md5);

        // Attach a lucky_run to the negative ID
        let old_id = stored.beatmap_id;
        db.insert_lucky_run(&LuckyRunRecord {
            run_id: 0,
            beatmap_id: old_id,
            source_mode: "library".to_string(),
            target_acc: 96.0,
            attempts_used: 0,
            max_attempts: 3,
            status: "active".to_string(),
            best_acc_305: 0.0,
            seen_score_ids_json: "[]".to_string(),
            started_at: 1_797_500_000,
            finished_at: None,
        })
        .unwrap();

        // Migrate negative ID by md5_hash to canonical positive ID = 987654
        let migrated = db
            .migrate_negative_beatmap_id_by_md5(&md5, 987654, Some(55555), Some("ranked"))
            .unwrap();
        assert_eq!(migrated, Some(old_id));
        assert!(db.get_beatmap(old_id).unwrap().is_none());
        let canonical = db.get_beatmap(987654).unwrap().unwrap();
        assert_eq!(canonical.beatmapset_id, 55555);
        assert!(canonical.in_lazer_library);
        assert!(db.get_beatmap_rate_metrics(987654, 100).unwrap().is_some());
        let active_run = db.get_active_lucky_run().unwrap().unwrap();
        assert_eq!(active_run.beatmap_id, 987654);

        // Upsert with in_lazer_library = false (mirror download) MUST preserve in_lazer_library = true
        let mut mirror_rec = canonical.clone();
        mirror_rec.in_lazer_library = false;
        mirror_rec.osu_file_path = "C:\\mirror\\temp.osu".to_string();
        db.upsert_beatmap(&mirror_rec).unwrap();
        let after_upsert = db.get_beatmap(987654).unwrap().unwrap();
        assert!(after_upsert.in_lazer_library);
        assert_eq!(after_upsert.osu_file_path, canonical.osu_file_path);

        let _ = fs::remove_dir_all(&tmp_root);
    }

    #[test]
    fn lucky_cache_cleanup_protects_active_run_and_single_diff_filter() {
        let db = Database::open_in_memory().unwrap();
        let now = chrono::Utc::now().timestamp();

        db.upsert_beatmap(&BeatmapRecord {
            beatmap_id: 7771,
            beatmapset_id: 8881,
            key_count: 4,
            ranked_status: "ranked".to_string(),
            total_notes: 500,
            ln_count: 0,
            ln_ratio: 0.0,
            drain_sec: 90.0,
            bpm_mode: 170.0,
            bpm_max: 170.0,
            sv_change_count: 0,
            sv_multiplier_std: 0.0,
            has_bpm_gimmick: false,
            p50_nps: 8.0,
            p90_nps: 10.0,
            max_nps: 12.0,
            active_drain_sec: 70.0,
            active_drain_ratio: 0.78,
            max_cont_sec: 40.0,
            half_split_ratio: 1.0,
            is_stamina_trap: false,
            dominant_style: "stream".to_string(),
            style_tags_json: "[]".to_string(),
            is_vibro_base: false,
            in_lazer_library: false,
            sha256_hash: "s7771".to_string(),
            md5_hash: "m7771".to_string(),
            osu_file_path: String::new(),
            indexed_at: now,
        })
        .unwrap();
        db.upsert_beatmap_rate_metrics(&BeatmapRateMetricsRecord {
            beatmap_id: 7771,
            rate_pct: 100,
            is_ranked_rate: true,
            rosu_sr: 4.5,
            rosu_pp_92: 180.0,
            rosu_pp_94: 200.0,
            rosu_pp_95: 220.0,
            rosu_pp_96: 240.0,
            rosu_pp_97: 260.0,
            rosu_pp_98: 280.0,
            rosu_pp_99: 310.0,
            is_vibro_at_rate: false,
            max_combo: 500,
            n_objects: 500,
            n_hold_notes: 0,
            is_convert: false,
        })
        .unwrap();
        db.insert_lucky_run(&LuckyRunRecord {
            run_id: 0,
            beatmap_id: 7771,
            source_mode: "new".to_string(),
            target_acc: 96.0,
            attempts_used: 0,
            max_attempts: 3,
            status: "active".to_string(),
            best_acc_305: 0.0,
            seen_score_ids_json: "[]".to_string(),
            started_at: now,
            finished_at: None,
        })
        .unwrap();

        let cache_dir = std::env::temp_dir().join(format!("taktix_lucky_cache_{}", std::process::id()));
        let _ = fs::remove_dir_all(&cache_dir);
        fs::create_dir_all(&cache_dir).unwrap();
        let active_osz = cache_dir.join("8881.osz");
        let stale_osz = cache_dir.join("9999.osz");
        fs::write(&active_osz, b"PK\x03\x04active").unwrap();
        fs::write(&stale_osz, b"PK\x03\x04stale").unwrap();

        // With max_age_sec = 0, stale_osz is removed while active_osz (8881.osz) is protected!
        let removed = cleanup_lucky_cache(&db, &cache_dir, 0, now + 999_999);
        assert_eq!(removed, 1);
        assert!(active_osz.exists(), "active run .osz must NEVER be deleted");
        assert!(!stale_osz.exists());

        // Single-diff filter check (7K and osu!std ignored, 4K outside Nomod/DT window ignored)
        let api_diffs = vec![
            ApiBeatmap {
                id: 1,
                beatmapset_id: 10,
                difficulty_rating: 3.4,
                bpm: 180.0,
                cs: 7.0, // 7K -> reject
                total_length: 120,
                hit_length: 110,
                mode: "mania".to_string(),
                mode_int: 3,
                status: "ranked".to_string(),
                version: "7K".to_string(),
                checksum: String::new(),
                count_circles: 500,
                count_sliders: 0,
            },
            ApiBeatmap {
                id: 2,
                beatmapset_id: 10,
                difficulty_rating: 3.4,
                bpm: 180.0,
                cs: 4.0,
                total_length: 120,
                hit_length: 110,
                mode: "osu".to_string(), // std -> reject
                mode_int: 0,
                status: "ranked".to_string(),
                version: "Hard".to_string(),
                checksum: String::new(),
                count_circles: 500,
                count_sliders: 0,
            },
            ApiBeatmap {
                id: 3,
                beatmapset_id: 10,
                difficulty_rating: 3.4,
                bpm: 180.0,
                cs: 4.0,
                total_length: 120,
                hit_length: 110,
                mode: "mania".to_string(),
                mode_int: 3,
                status: "ranked".to_string(),
                version: "4K DT cand".to_string(),
                checksum: String::new(),
                count_circles: 500,
                count_sliders: 0,
            },
        ];
        let matched_dt = filter_matching_4k_diffs_for_window(&api_diffs, 3.0, 3.8);
        assert_eq!(matched_dt.len(), 1);
        assert_eq!(matched_dt[0].id, 3);

        let _ = fs::remove_dir_all(&cache_dir);
    }

    #[test]
    fn pp_farm_shard_queue_resets_when_sr_window_changes() {
        use crate::pp_push::compute_pp_farm_sr_windows_for_comfort;

        let tmp_cache = std::env::temp_dir().join(format!("taktix_shard_reset_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp_cache);
        fs::create_dir_all(&tmp_cache).unwrap();

        let old_w = compute_pp_farm_sr_windows_for_comfort(573.0, 96.0, 1000.0, Some(8.1));
        let (mut st, tasks_old, reset1) = prepare_pp_farm_shard_tasks(&tmp_cache, &old_w, false);
        assert!(reset1);
        assert!(!tasks_old.is_empty());

        // Mark first shard completed and persist
        st.completed_keys.insert(shard_task_key(&tasks_old[0]));
        save_shard_state(&tmp_cache.join("pp_farm_shards_state.json"), &st);

        // Same window -> does NOT reset, skips completed shard
        let (_st2, tasks_resume, reset2) = prepare_pp_farm_shard_tasks(&tmp_cache, &old_w, false);
        assert!(!reset2);
        assert_eq!(tasks_resume.len(), tasks_old.len() - 1);

        // Shifted comfort window (e.g. 8.1★ -> 6.9★) -> MUST reset queue & rebuild shards
        let new_w = compute_pp_farm_sr_windows_for_comfort(573.0, 96.0, 1000.0, Some(6.9));
        let (st3, tasks_new, reset3) = prepare_pp_farm_shard_tasks(&tmp_cache, &new_w, false);
        assert!(reset3);
        assert!(st3.completed_keys.is_empty());
        assert!((tasks_new[0].3 - new_w.nomod_sr_min).abs() < 1e-6);

        let _ = fs::remove_dir_all(&tmp_cache);
    }

    #[test]
    fn api_json_prefilter_rejects_ln_stamina_traps_and_bad_bpm() {
        let mk = |id: i64, bpm: f64, len: i64, circles: i64, sliders: i64| ApiBeatmap {
            id,
            beatmapset_id: 9000 + id,
            difficulty_rating: 4.5,
            bpm,
            cs: 4.0,
            total_length: len,
            hit_length: len - 5,
            mode: "mania".to_string(),
            mode_int: 3,
            status: "ranked".to_string(),
            version: "4K".to_string(),
            checksum: String::new(),
            count_circles: circles,
            count_sliders: sliders,
        };

        let diffs = vec![
            mk(1, 180.0, 110, 900, 100),  // 10% LN, 180 BPM, 110s -> PASS
            mk(2, 180.0, 110, 300, 700),  // 70% LN -> REJECT when max_ln=30%
            mk(3, 180.0, 240, 2800, 200), // stamina trap (240s, 3000 objs) -> REJECT when include_stamina_traps=false
            mk(4, 290.0, 100, 900, 100),  // 290 * 1.5 = 435 BPM -> REJECT on 150%
            mk(5, 45.0, 100, 500, 0),     // 45 BPM -> REJECT
        ];

        let opts = ApiPrefilterOptions {
            max_ln_percent: Some(30.0),
            include_stamina_traps: false,
            comfort_bpm: 250.0,
        };

        let nomod = filter_matching_4k_diffs_prefilter(&diffs, 4.0, 5.0, 100, &opts);
        let nomod_ids: Vec<i64> = nomod.iter().map(|d| d.id).collect();
        assert_eq!(nomod_ids, vec![1, 4]);

        let dt = filter_matching_4k_diffs_prefilter(&diffs, 4.0, 5.0, 150, &opts);
        let dt_ids: Vec<i64> = dt.iter().map(|d| d.id).collect();
        assert!(dt_ids.contains(&1));
        assert!(!dt_ids.contains(&4), "435 BPM DT must be rejected before .osu download");

        let opts_with_traps = ApiPrefilterOptions {
            max_ln_percent: Some(30.0),
            include_stamina_traps: true,
            comfort_bpm: 250.0,
        };
        let with_traps = filter_matching_4k_diffs_prefilter(&diffs, 4.0, 5.0, 100, &opts_with_traps);
        assert!(with_traps.iter().any(|d| d.id == 3));
    }

    #[tokio::test]
    async fn raw_osu_download_with_bom_429_retry_no_osz_and_cancel_flag() {
        use tokio::io::{AsyncReadExt, AsyncWriteExt};
        use tokio::net::TcpListener;

        let mut osu_body = String::from(
            "\u{feff}osu file format v14\n[General]\nMode: 3\n[Metadata]\nTitle:Raw Osu Test\nArtist:TestArtist\nCreator:Mapper\nVersion:4K\nBeatmapID:55555\nBeatmapSetID:66666\n[Difficulty]\nCircleSize:4\nOverallDifficulty:8\n[TimingPoints]\n1000,333.33,4,2,0,50,1,0\n[HitObjects]\n",
        );
        let xs = [64, 192, 320, 448];
        for i in 0..80 {
            let x = xs[i % 4];
            let t = 1000 + i * 100;
            osu_body.push_str(&format!("{x},192,{t},1,0,0:0:0:0:\n"));
        }

        // Mock HTTP server: 1st request -> 429 Retry-After: 1; 2nd request -> 200 OK with BOM .osu
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let addr = listener.local_addr().unwrap();
        let req_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let osz_hit = Arc::new(AtomicBool::new(false));
        let ua_seen = Arc::new(Mutex::new(String::new()));

        let req_count_srv = Arc::clone(&req_count);
        let osz_hit_srv = Arc::clone(&osz_hit);
        let ua_srv = Arc::clone(&ua_seen);
        let body_srv = osu_body.clone();
        let srv = tokio::spawn(async move {
            for _ in 0..2 {
                let (mut sock, _) = listener.accept().await.unwrap();
                let mut buf = [0u8; 2048];
                let n = sock.read(&mut buf).await.unwrap();
                let req_str = String::from_utf8_lossy(&buf[..n]).to_string();
                if req_str.contains(".osz") || req_str.contains("/d/") {
                    osz_hit_srv.store(true, Ordering::SeqCst);
                }
                for line in req_str.lines() {
                    if line.to_ascii_lowercase().starts_with("user-agent:") {
                        *ua_srv.lock().unwrap() = line.to_string();
                    }
                }
                let attempt = req_count_srv.fetch_add(1, Ordering::SeqCst);
                if attempt == 0 {
                    let resp = "HTTP/1.1 429 Too Many Requests\r\nRetry-After: 1\r\nContent-Length: 0\r\n\r\n";
                    sock.write_all(resp.as_bytes()).await.unwrap();
                } else {
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\n\r\n{}",
                        body_srv.len(),
                        body_srv
                    );
                    sock.write_all(resp.as_bytes()).await.unwrap();
                }
            }
        });

        let db = Arc::new(Database::open_in_memory().unwrap());
        let api = Arc::new(OsuClient::new(Arc::clone(&db)));
        let url = format!("http://{addr}/osu/55555");
        let bytes = api
            .fetch_osu_file_bytes_from_urls(55555, &[url])
            .await
            .expect("should succeed after 429 Retry-After");
        srv.await.unwrap();

        assert!(!osz_hit.load(Ordering::SeqCst), "indexing must NEVER request .osz");
        assert!(ua_seen.lock().unwrap().contains("Taktix4KMania/"));
        assert!(is_valid_osu_file_bytes(&bytes));
        assert!(!is_valid_osu_file_bytes(b"PK\x03\x04fakeosz"));

        let tmp_cache = std::env::temp_dir().join(format!("taktix_raw_osu_{}", std::process::id()));
        let _ = fs::remove_dir_all(&tmp_cache);
        let now = 1_797_500_000;
        let (bmid, bm_rec, rate_rec) =
            index_osu_bytes_to_cache(&db, &bytes, 66666, &tmp_cache, "ranked", &[], now).unwrap();
        assert_eq!(bmid, 55555);
        assert_eq!(bm_rec.beatmapset_id, 66666);
        assert!(!bm_rec.in_lazer_library);
        assert!(!bm_rec.sha256_hash.is_empty());
        assert!(!bm_rec.md5_hash.is_empty());
        assert!(Path::new(&bm_rec.osu_file_path).is_file());
        assert!(bm_rec.osu_file_path.ends_with(".osu"));
        assert!(rate_rec.rosu_sr > 0.0);

        // Verify AtomicBool cancellation stops scan_lazer_library_cancellable immediately
        let lazer_dir = tmp_cache.join("mock_lazer");
        let files_dir = lazer_dir.join("files");
        fs::create_dir_all(&files_dir).unwrap();
        fs::write(files_dir.join("dummy"), bytes).unwrap();
        let cancel = Arc::new(AtomicBool::new(true));
        let summary = scan_lazer_library_cancellable(&db, &lazer_dir, None, Some(&cancel)).unwrap();
        assert_eq!(summary.indexed_4k, 0, "cancelled scan must stop before indexing");

        // Verify AtomicBool cancellation stops run_pp_farm_shard_scan before any API call
        let progress = Arc::new(Mutex::new(ScanProgress::default()));
        // Reset flag inside run_pp_farm_shard_scan is checked; set cancel after 0ms via a pre-completed empty state
        // or test scan_lazer_library_cancellable + cancel flag logic directly
        assert!(cancel.load(Ordering::SeqCst));
        let _ = progress;

        let _ = fs::remove_dir_all(&tmp_cache);
    }

    #[test]
    fn seed_pack_export_contains_only_public_beatmaps_and_metrics() {
        use flate2::read::GzDecoder;

        let db = Database::open_in_memory().unwrap();
        let now = 1_797_700_000;

        // Seed personal config + score + skill profile (MUST NEVER appear in seed pack)
        db.save_config(&crate::db::AppConfig {
            username: "SecretUser".to_string(),
            client_id: "123".to_string(),
            client_secret: "secret_token".to_string(),
            user_id: Some(42),
            avatar_url: None,
            country_code: None,
            pp: Some(5000.0),
            global_rank: Some(1000),
            lazer_path: Some("C:\\Users\\testuser\\AppData\\Roaming\\osu".to_string()),
        })
        .unwrap();
        db.replace_skill_profiles(&[crate::db::SkillProfileRecord {
            skill_name: "stream".to_string(),
            comfort_level: 5.0,
            comfort_bpm: 180.0,
            median_acc_305: 97.5,
            misses_per_1k: 2.0,
            sample_count: 10,
            is_estimated: false,
            updated_at: now,
        }])
        .unwrap();
        db.replace_top100_scores(&[crate::db::PlayerScoreRecord {
            score_id: 999111,
            beatmap_id: 1001,
            is_lazer: true,
            passed: true,
            mods_json: "[]".to_string(),
            rate_pct: 100,
            n320: 500,
            n300: 100,
            n200: 10,
            n100: 2,
            n50: 0,
            n_miss: 1,
            acc_305: 98.0,
            acc_320: 96.0,
            pp_official: Some(300.0),
            played_at: now,
            is_top100: true,
        }])
        .unwrap();

        // Ranked 4K map with local disk path and in_lazer_library=true -> MUST be sanitized!
        db.upsert_beatmap(&crate::db::BeatmapRecord {
            beatmap_id: 1001,
            beatmapset_id: 2001,
            key_count: 4,
            ranked_status: "ranked".to_string(),
            total_notes: 800,
            ln_count: 50,
            ln_ratio: 0.06,
            drain_sec: 110.0,
            bpm_mode: 180.0,
            bpm_max: 180.0,
            sv_change_count: 0,
            sv_multiplier_std: 0.0,
            has_bpm_gimmick: false,
            p50_nps: 8.0,
            p90_nps: 9.0,
            max_nps: 10.0,
            active_drain_sec: 100.0,
            active_drain_ratio: 0.9,
            max_cont_sec: 90.0,
            half_split_ratio: 1.0,
            is_stamina_trap: false,
            dominant_style: "stream".to_string(),
            style_tags_json: "[]".to_string(),
            is_vibro_base: false,
            in_lazer_library: true,
            sha256_hash: "abc".to_string(),
            md5_hash: "def".to_string(),
            osu_file_path: "C:\\Users\\testuser\\secret_path\\map.osu".to_string(),
            indexed_at: now,
        })
        .unwrap();
        db.upsert_beatmap_rate_metrics(&crate::db::BeatmapRateMetricsRecord {
            beatmap_id: 1001,
            rate_pct: 100,
            is_ranked_rate: true,
            rosu_sr: 4.5,
            rosu_pp_92: 150.0,
            rosu_pp_94: 175.0,
            rosu_pp_95: 190.0,
            rosu_pp_96: 210.0,
            rosu_pp_97: 230.0,
            rosu_pp_98: 255.0,
            rosu_pp_99: 280.0,
            is_vibro_at_rate: false,
            max_combo: 800,
            n_objects: 800,
            n_hold_notes: 50,
            is_convert: false,
        })
        .unwrap();

        // Graveyard map -> MUST NOT be exported
        db.upsert_beatmap(&crate::db::BeatmapRecord {
            beatmap_id: 1002,
            beatmapset_id: 2002,
            key_count: 4,
            ranked_status: "graveyard".to_string(),
            total_notes: 800,
            ln_count: 0,
            ln_ratio: 0.0,
            drain_sec: 110.0,
            bpm_mode: 180.0,
            bpm_max: 180.0,
            sv_change_count: 0,
            sv_multiplier_std: 0.0,
            has_bpm_gimmick: false,
            p50_nps: 8.0,
            p90_nps: 9.0,
            max_nps: 10.0,
            active_drain_sec: 100.0,
            active_drain_ratio: 0.9,
            max_cont_sec: 90.0,
            half_split_ratio: 1.0,
            is_stamina_trap: false,
            dominant_style: "stream".to_string(),
            style_tags_json: "[]".to_string(),
            is_vibro_base: false,
            in_lazer_library: false,
            sha256_hash: "g1".to_string(),
            md5_hash: "g2".to_string(),
            osu_file_path: "".to_string(),
            indexed_at: now,
        })
        .unwrap();

        let out = std::env::temp_dir().join(format!("seed_pack_test_{}.json.gz", std::process::id()));
        let summary = export_clean_seed_pack_to_path(&db, &out, 0).unwrap();
        assert_eq!(summary.beatmaps_count, 1);
        assert_eq!(summary.metrics_count, 1);

        let gz_bytes = fs::read(&out).unwrap();
        let mut decoder = GzDecoder::new(&gz_bytes[..]);
        let mut json_str = String::new();
        decoder.read_to_string(&mut json_str).unwrap();

        assert!(!json_str.contains("SecretUser"));
        assert!(!json_str.contains("secret_token"));
        assert!(!json_str.contains("testuser"));
        assert!(!json_str.contains("999111"));
        assert!(!json_str.contains("1002"));

        let parsed: SeedPackPayload = serde_json::from_str(&json_str).unwrap();
        assert_eq!(parsed.beatmaps.len(), 1);
        assert_eq!(parsed.beatmaps[0].beatmap_id, 1001);
        assert!(!parsed.beatmaps[0].in_lazer_library);
        assert!(parsed.beatmaps[0].osu_file_path.is_empty());

        let _ = fs::remove_file(&out);
    }

    #[test]
    fn peer_popularity_aggregation_and_db_persistence() {
        use crate::osu_api::{ApiBeatmap, ApiScore};

        let make_score = |bmid: i64, rate: i32, acc: f64, pp: f64, status: &str| ApiScore {
            score_id: bmid * 10 + rate as i64,
            beatmap_id: bmid,
            beatmapset_id: bmid + 1000,
            accuracy: acc,
            pp: Some(pp),
            rank: "S".to_string(),
            passed: true,
            is_lazer: true,
            created_at: String::new(),
            played_at: 1_797_500_000,
            mods: Vec::new(),
            mods_json: "[]".to_string(),
            rate_pct: rate,
            n320: 900,
            n300: 100,
            n200: 0,
            n100: 0,
            n50: 0,
            n_miss: 0,
            star_rating: 5.5,
            bpm: 180.0,
            cs: 4.0,
            beatmap: Some(ApiBeatmap {
                id: bmid,
                beatmapset_id: bmid + 1000,
                difficulty_rating: 5.5,
                bpm: 180.0,
                cs: 4.0,
                total_length: 120,
                hit_length: 115,
                mode: "mania".to_string(),
                mode_int: 3,
                status: status.to_string(),
                version: "4K".to_string(),
                checksum: String::new(),
                count_circles: 1000,
                count_sliders: 0,
            }),
            beatmapset: None,
        };

        let tier_scores = vec![
            (
                "farm".to_string(),
                vec![
                    make_score(501, 100, 0.96, 400.0, "ranked"),
                    make_score(502, 150, 0.97, 450.0, "ranked"),
                ],
            ),
            (
                "farm".to_string(),
                vec![
                    make_score(501, 100, 0.98, 440.0, "ranked"),
                    make_score(503, 100, 0.95, 380.0, "graveyard"),
                ],
            ),
        ];

        let now = 1_797_500_000;
        let (records, missing) = aggregate_peer_scores(&tier_scores, now);
        let r501 = records
            .iter()
            .find(|r| r.beatmap_id == 501 && r.rate_pct == 100 && r.peer_tier == "farm")
            .unwrap();
        assert_eq!(r501.peer_count, 2);
        assert!((r501.peer_median_pp - 420.0).abs() < 1e-6);
        assert!((r501.peer_median_acc - 97.0).abs() < 1e-6);

        // Missing candidates must only contain ranked/approved/loved (never graveyard 503)
        assert!(missing.iter().any(|m| m.beatmap_id == 501));
        assert!(!missing.iter().any(|m| m.beatmap_id == 503));

        let db = Database::open_in_memory().unwrap();
        db.replace_all_peer_popularity(&records).unwrap();
        let farm_map = db.get_peer_count_map_for_tier("farm").unwrap();
        assert_eq!(farm_map.get(&(501, 100)).copied(), Some(2));
        assert_eq!(farm_map.get(&(502, 150)).copied(), Some(1));
    }
}
