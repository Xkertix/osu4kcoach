use crate::db::Database;
use crate::AppState;
use base64::{engine::general_purpose::STANDARD, Engine as _};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use tauri::State;

const MIN_REPLAY_BYTES: u64 = 80;
const MAX_REPLAY_BYTES: u64 = 1_048_576;
const DOTNET_EPOCH_TICKS: i64 = 621_355_968_000_000_000;

fn now_unix() -> i64 {
    chrono::Utc::now().timestamp()
}

fn resolve_lazer_dir(db: &Database) -> Option<PathBuf> {
    if let Ok(Some(cfg)) = db.get_config() {
        if let Some(p) = cfg.lazer_path {
            let pb = PathBuf::from(p.trim());
            if !p.trim().is_empty() && pb.join("files").is_dir() {
                return Some(pb);
            }
        }
    }
    if let Ok(appdata) = std::env::var("APPDATA") {
        let pb = PathBuf::from(appdata).join("osu");
        if pb.join("files").is_dir() {
            return Some(pb);
        }
    }
    None
}

fn is_hex(s: &str, expected_len: usize) -> bool {
    s.len() == expected_len && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn read_u8<R: Read>(r: &mut R) -> Option<u8> {
    let mut b = [0u8; 1];
    r.read_exact(&mut b).ok()?;
    Some(b[0])
}

fn read_uleb<R: Read>(r: &mut R) -> Option<usize> {
    let mut res: usize = 0;
    let mut shift = 0u32;
    loop {
        let b = read_u8(r)?;
        res |= ((b & 0x7F) as usize) << shift;
        if (b & 0x80) == 0 {
            return Some(res);
        }
        shift += 7;
        if shift >= 35 {
            return None;
        }
    }
}

fn skip_exact<R: Read>(r: &mut R, n: usize) -> Option<()> {
    let mut rem = n;
    let mut buf = [0u8; 256];
    while rem > 0 {
        let take = rem.min(buf.len());
        r.read_exact(&mut buf[..take]).ok()?;
        rem -= take;
    }
    Some(())
}

fn skip_osu_str<R: Read>(r: &mut R) -> Option<()> {
    match read_u8(r)? {
        0x00 => Some(()),
        0x0b => {
            let len = read_uleb(r)?;
            if len > 500_000 {
                return None;
            }
            skip_exact(r, len)
        }
        _ => None,
    }
}

/// Fast peek of an osu!lazer mania .osr header inside files/
/// Returns Some((md5_lower, played_at_unix)) or None if not a lazer mania .osr.
fn peek_lazer_mania_osr(path: &Path) -> Option<(String, i64)> {
    let f = File::open(path).ok()?;
    let mut r = BufReader::with_capacity(512, f);
    let mut head = [0u8; 39];
    r.read_exact(&mut head).ok()?;
    if head[0] != 3 || head[5] != 0x0b || head[6] != 0x20 {
        return None;
    }
    let ver = i32::from_le_bytes([head[1], head[2], head[3], head[4]]);
    if !(30_000_000..40_000_000).contains(&ver) {
        return None;
    }
    let md5 = std::str::from_utf8(&head[7..39]).ok()?;
    if !md5.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let md5_lower = md5.to_ascii_lowercase();
    // player name, replay md5
    skip_osu_str(&mut r)?;
    skip_osu_str(&mut r)?;
    // n300,n100,n50,n320,n200,nMiss (12) + score (4) + combo (2) + perfect (1) + mods (4) = 23 bytes
    skip_exact(&mut r, 23)?;
    // lifebar
    skip_osu_str(&mut r)?;
    let mut tbuf = [0u8; 8];
    r.read_exact(&mut tbuf).ok()?;
    let ticks = i64::from_le_bytes(tbuf);
    let played_at = if ticks > DOTNET_EPOCH_TICKS {
        (ticks - DOTNET_EPOCH_TICKS) / 10_000_000
    } else {
        0
    };
    Some((md5_lower, played_at))
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplayCandidate {
    pub sha256: String,
    pub beatmap_md5: String,
    pub played_at: i64,
    pub file_size: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplayQueueResponse {
    pub player_user_id: Option<String>,
    pub lazer_dir_found: bool,
    pub newly_scanned_files: usize,
    pub total_analyzed: usize,
    pub total_queued: usize,
    pub candidates: Vec<ReplayCandidate>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplayPayload {
    pub osr_b64: String,
    pub osu_text: String,
    pub beatmap_id: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct ReplayDiagnosticInput {
    pub sha256: String,
    pub beatmap_md5: String,
    pub beatmap_id: Option<String>,
    pub beatmapset_id: Option<i64>,
    pub title: String,
    pub artist: String,
    pub version: String,
    pub online_id: Option<String>,
    pub user_id: String,
    pub played_at: i64,
    pub file_size: i64,
    pub mods_json: String,
    pub rate_pct: i32,
    pub is_classic: bool,
    pub has_mr: bool,
    pub has_rd: bool,
    pub ln_ratio: f64,
    pub note_count: i64,
    pub hold_count: i64,
    pub n320: i64,
    pub n300: i64,
    pub n200: i64,
    pub n100: i64,
    pub n50: i64,
    pub n_miss: i64,
    pub acc_hdr: f64,
    pub sim_acc_diff: f64,
    pub avg_offset_ms: f64,
    pub median_offset_ms: f64,
    pub std_offset_ms: f64,
    pub col_acc_json: String,
    pub col_miss_json: String,
    pub first_half_acc: f64,
    pub second_half_acc: f64,
    pub first_half_miss: i64,
    pub second_half_miss: i64,
    pub unmatched_taps: i64,
    pub unmatched_tap_pct: f64,
    pub ln_has_separate: bool,
    pub ln_head_avg_ms: Option<f64>,
    pub ln_head_bad: i64,
    pub ln_head_miss: i64,
    pub ln_tail_avg_ms: Option<f64>,
    pub ln_tail_bad: i64,
    pub ln_tail_miss: i64,
    #[serde(default)]
    pub pause_count: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplayPlayRow {
    pub sha256: String,
    pub beatmap_id: Option<String>,
    pub title: String,
    pub artist: String,
    pub version: String,
    pub played_at: i64,
    pub mods_json: String,
    pub rate_pct: i32,
    pub has_mr: bool,
    pub has_rd: bool,
    pub ln_ratio: f64,
    pub hold_count: i64,
    pub acc_hdr: f64,
    pub avg_offset_ms: f64,
    pub std_offset_ms: f64,
    pub col_acc: Vec<f64>,
    pub col_miss: Vec<i64>,
    pub first_half_acc: f64,
    pub second_half_acc: f64,
    pub first_half_miss: i64,
    pub second_half_miss: i64,
    pub unmatched_taps: i64,
    pub unmatched_tap_pct: f64,
    pub ln_has_separate: bool,
    pub ln_head_avg_ms: Option<f64>,
    pub ln_tail_avg_ms: Option<f64>,
    pub ln_head_bad: i64,
    pub ln_tail_bad: i64,
    pub pause_count: i64,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplayDiagnosticsSummary {
    pub total_analyzed: usize,
    pub total_filtered: usize,
    pub pending_missing_osu: usize,
    pub skipped_retry: usize,
    pub skipped_other_user: usize,
    pub skipped_non_4k: usize,
    pub skipped_mismatch: usize,
    pub skipped_blocked_mod: usize,
    pub excluded_low_acc: usize,
    pub excluded_paused: usize,
    pub ln_rel_minus_head_ms: f64,
    pub avg_offset_ms: f64,
    pub median_offset_ms: f64,
    pub avg_std_ms: f64,
    pub col_avg_acc: [f64; 4],
    pub col_total_miss: [i64; 4],
    pub col_plays_count: usize,
    pub mr_plays_included: usize,
    pub avg_first_half_acc: f64,
    pub avg_second_half_acc: f64,
    pub total_first_half_miss: i64,
    pub total_second_half_miss: i64,
    pub stamina_delta_acc: f64,
    pub avg_unmatched_pct: f64,
    pub total_unmatched_taps: i64,
    pub high_mash_count: usize,
    pub ln_plays_count: usize,
    pub ln_head_avg_ms: f64,
    pub ln_tail_avg_ms: f64,
    pub ln_head_bad: i64,
    pub ln_head_miss: i64,
    pub ln_tail_bad: i64,
    pub ln_tail_miss: i64,
    pub recent_plays: Vec<ReplayPlayRow>,
}

fn sha_to_lazer_path(lazer_dir: &Path, sha256: &str) -> Option<PathBuf> {
    if !is_hex(sha256, 64) {
        return None;
    }
    let h = sha256.to_ascii_lowercase();
    Some(
        lazer_dir
            .join("files")
            .join(&h[0..1])
            .join(&h[0..2])
            .join(&h),
    )
}

#[tauri::command]
pub async fn prepare_replay_queue(state: State<'_, AppState>) -> Result<ReplayQueueResponse, String> {
    let db = state.db.clone();
    tokio::task::spawn_blocking(move || {
        let user_id_opt = db
            .get_config()
            .ok()
            .flatten()
            .and_then(|c| c.user_id)
            .filter(|&id| id > 0);
        let Some(lazer_dir) = resolve_lazer_dir(&db) else {
            return Ok(ReplayQueueResponse {
                player_user_id: user_id_opt.map(|u| u.to_string()),
                lazer_dir_found: false,
                newly_scanned_files: 0,
                total_analyzed: 0,
                total_queued: 0,
                candidates: vec![],
            });
        };
        let Some(player_uid) = user_id_opt else {
            let total_analyzed: i64 = db
                .conn
                .lock()
                .map_err(|_| "DB lock".to_string())?
                .query_row("SELECT COUNT(*) FROM replay_diagnostics", [], |r| r.get(0))
                .unwrap_or(0);
            return Ok(ReplayQueueResponse {
                player_user_id: None,
                lazer_dir_found: true,
                newly_scanned_files: 0,
                total_analyzed: total_analyzed as usize,
                total_queued: 0,
                candidates: vec![],
            });
        };

        // Snapshot beatmaps and checked hashes quickly
        let (bm_4k, bm_non_4k, analyzed, checked_map, missing_osu_rows): (
            HashSet<String>,
            HashSet<String>,
            HashSet<String>,
            HashMap<String, String>,
            Vec<(String, String, i64, i64)>,
        ) = {
            let conn = db.conn.lock().map_err(|_| "DB lock".to_string())?;
            let mut bm4 = HashSet::new();
            let mut bmn = HashSet::new();
            {
                let mut stmt = conn
                    .prepare("SELECT LOWER(md5_hash), osu_file_path, key_count FROM beatmaps WHERE md5_hash != ''")
                    .map_err(|e| e.to_string())?;
                let rows = stmt
                    .query_map([], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, i32>(2)?,
                        ))
                    })
                    .map_err(|e| e.to_string())?;
                for row in rows.flatten() {
                    if row.2 == 4 && !row.1.is_empty() && Path::new(&row.1).is_file() {
                        bm4.insert(row.0);
                    } else if row.2 != 4 {
                        bmn.insert(row.0);
                    }
                }
            }
            let mut an = HashSet::new();
            {
                let mut stmt = conn
                    .prepare("SELECT sha256 FROM replay_diagnostics")
                    .map_err(|e| e.to_string())?;
                let rows = stmt
                    .query_map([], |r| r.get::<_, String>(0))
                    .map_err(|e| e.to_string())?;
                for sha in rows.flatten() {
                    an.insert(sha);
                }
            }
            let mut chk = HashMap::new();
            let mut miss_rows = Vec::new();
            {
                let mut stmt = conn
                    .prepare("SELECT sha256, status, beatmap_md5, played_at, file_size FROM replay_checked_files")
                    .map_err(|e| e.to_string())?;
                let rows = stmt
                    .query_map([], |r| {
                        Ok((
                            r.get::<_, String>(0)?,
                            r.get::<_, String>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, i64>(3)?,
                            r.get::<_, i64>(4)?,
                        ))
                    })
                    .map_err(|e| e.to_string())?;
                for (sha, st, md5, pa, sz) in rows.flatten() {
                    if st == "missing_osu" && !an.contains(&sha) {
                        miss_rows.push((sha.clone(), md5, pa, sz));
                    }
                    chk.insert(sha, st);
                }
            }
            (bm4, bmn, an, chk, miss_rows)
        };

        let mut candidates: Vec<ReplayCandidate> = Vec::new();
        let mut seen_cand: HashSet<String> = HashSet::new();
        for (sha, md5, pa, sz) in missing_osu_rows {
            if bm_4k.contains(&md5) && seen_cand.insert(sha.clone()) {
                candidates.push(ReplayCandidate {
                    sha256: sha,
                    beatmap_md5: md5,
                    played_at: pa,
                    file_size: sz,
                });
            }
        }

        let files_dir = lazer_dir.join("files");
        let mut to_record: Vec<(String, i64, String, i64, &'static str)> = Vec::new();
        let mut newly_scanned = 0usize;

        if let Ok(d1) = fs::read_dir(&files_dir) {
            for e1 in d1.flatten() {
                let p1 = e1.path();
                if !p1.is_dir() {
                    continue;
                }
                if let Ok(d2) = fs::read_dir(&p1) {
                    for e2 in d2.flatten() {
                        let p2 = e2.path();
                        if !p2.is_dir() {
                            continue;
                        }
                        if let Ok(d3) = fs::read_dir(&p2) {
                            for e3 in d3.flatten() {
                                let name = e3.file_name();
                                let Some(sha_raw) = name.to_str() else { continue };
                                if !is_hex(sha_raw, 64) {
                                    continue;
                                }
                                let sha = sha_raw.to_ascii_lowercase();
                                if analyzed.contains(&sha) || checked_map.contains_key(&sha) {
                                    continue;
                                }
                                let meta = match e3.metadata() {
                                    Ok(m) if m.is_file() => m,
                                    _ => continue,
                                };
                                let fsize = meta.len();
                                if !(MIN_REPLAY_BYTES..=MAX_REPLAY_BYTES).contains(&fsize) {
                                    continue;
                                }
                                newly_scanned += 1;
                                let fpath = e3.path();
                                match peek_lazer_mania_osr(&fpath) {
                                    None => {
                                        to_record.push((sha, fsize as i64, String::new(), 0, "not_replay"));
                                    }
                                    Some((md5, played_at)) => {
                                        if bm_4k.contains(&md5) {
                                            if seen_cand.insert(sha.clone()) {
                                                candidates.push(ReplayCandidate {
                                                    sha256: sha,
                                                    beatmap_md5: md5,
                                                    played_at,
                                                    file_size: fsize as i64,
                                                });
                                            }
                                        } else if bm_non_4k.contains(&md5) {
                                            to_record.push((sha, fsize as i64, md5, played_at, "non_4k"));
                                        } else {
                                            to_record.push((sha, fsize as i64, md5, played_at, "missing_osu"));
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }

        if !to_record.is_empty() {
            let ts = now_unix();
            let mut conn = db.conn.lock().map_err(|_| "DB lock".to_string())?;
            let tx_res = conn.transaction();
            if let Ok(tx) = tx_res {
                if let Ok(mut stmt) = tx.prepare(
                    "INSERT OR REPLACE INTO replay_checked_files (sha256, file_size, beatmap_md5, played_at, status, checked_at)
                     VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
                ) {
                    for (sha, sz, md5, pa, st) in &to_record {
                        let _ = stmt.execute(params![sha, sz, md5, pa, st, ts]);
                    }
                }
                let _ = tx.commit();
            }
        }

        candidates.sort_by(|a, b| b.played_at.cmp(&a.played_at));
        let total_queued = candidates.len();
        candidates.truncate(1500);

        Ok(ReplayQueueResponse {
            player_user_id: Some(player_uid.to_string()),
            lazer_dir_found: true,
            newly_scanned_files: newly_scanned,
            total_analyzed: analyzed.len(),
            total_queued,
            candidates,
        })
    })
    .await
    .map_err(|e| format!("Join error: {e}"))?
}

#[tauri::command]
pub async fn load_replay_payload(
    state: State<'_, AppState>,
    sha256: String,
    beatmap_md5: String,
) -> Result<Option<ReplayPayload>, String> {
    let db = state.db.clone();
    tokio::task::spawn_blocking(move || {
        let Some(lazer_dir) = resolve_lazer_dir(&db) else {
            return Ok(None);
        };
        let Some(osr_path) = sha_to_lazer_path(&lazer_dir, &sha256) else {
            return Err("Invalid replay hash".to_string());
        };
        if !osr_path.is_file() {
            return Ok(None);
        }
        let md5_lower = beatmap_md5.to_ascii_lowercase();
        let bm_row: Option<(i64, String)> = {
            let conn = db.conn.lock().map_err(|_| "DB lock".to_string())?;
            conn.query_row(
                "SELECT beatmap_id, osu_file_path FROM beatmaps WHERE LOWER(md5_hash) = ?1 AND osu_file_path != '' LIMIT 1",
                params![md5_lower],
                |r| Ok((r.get(0)?, r.get(1)?)),
            )
            .ok()
        };
        let Some((beatmap_id, osu_path)) = bm_row else {
            return Ok(None);
        };
        if !Path::new(&osu_path).is_file() {
            return Ok(None);
        }
        let osr_bytes = fs::read(&osr_path).map_err(|e| format!("Read .osr: {e}"))?;
        let osu_bytes = fs::read(&osu_path).map_err(|e| format!("Read .osu: {e}"))?;
        let osu_text = String::from_utf8_lossy(&osu_bytes).into_owned();
        Ok(Some(ReplayPayload {
            osr_b64: STANDARD.encode(&osr_bytes),
            osu_text,
            beatmap_id: Some(beatmap_id.to_string()),
        }))
    })
    .await
    .map_err(|e| format!("Join error: {e}"))?
}

#[tauri::command]
pub fn mark_replay_checked(
    state: State<'_, AppState>,
    sha256: String,
    file_size: i64,
    beatmap_md5: String,
    played_at: i64,
    status: String,
) -> Result<(), String> {
    if !is_hex(&sha256, 64) {
        return Err("Invalid sha256".to_string());
    }
    let conn = state.db.conn.lock().map_err(|_| "DB lock".to_string())?;
    conn.execute(
        "INSERT OR REPLACE INTO replay_checked_files (sha256, file_size, beatmap_md5, played_at, status, checked_at)
         VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![
            sha256.to_ascii_lowercase(),
            file_size,
            beatmap_md5.to_ascii_lowercase(),
            played_at,
            status,
            now_unix()
        ],
    )
    .map_err(|e| e.to_string())?;
    Ok(())
}

#[tauri::command]
pub fn save_replay_diagnostic(
    state: State<'_, AppState>,
    diag: ReplayDiagnosticInput,
) -> Result<(), String> {
    if !is_hex(&diag.sha256, 64) {
        return Err("Invalid sha256".to_string());
    }
    let sha = diag.sha256.to_ascii_lowercase();
    let md5 = diag.beatmap_md5.to_ascii_lowercase();
    let bm_id = diag.beatmap_id.as_deref().and_then(|s| s.parse::<i64>().ok());
    let online_id = diag.online_id.as_deref().and_then(|s| s.parse::<i64>().ok());
    let uid = diag.user_id.parse::<i64>().unwrap_or(0);
    let ts = now_unix();

    let mut conn = state.db.conn.lock().map_err(|_| "DB lock".to_string())?;
    let tx = conn.transaction().map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT OR REPLACE INTO replay_diagnostics (
            sha256, beatmap_md5, beatmap_id, beatmapset_id, title, artist, version,
            online_id, user_id, played_at, file_size, mods_json, rate_pct, is_classic,
            has_mr, has_rd, ln_ratio, note_count, hold_count,
            n320, n300, n200, n100, n50, n_miss, acc_hdr, sim_acc_diff,
            avg_offset_ms, median_offset_ms, std_offset_ms, col_acc_json, col_miss_json,
            first_half_acc, second_half_acc, first_half_miss, second_half_miss,
            unmatched_taps, unmatched_tap_pct,
            ln_has_separate, ln_head_avg_ms, ln_head_bad, ln_head_miss,
            ln_tail_avg_ms, ln_tail_bad, ln_tail_miss, analyzed_at, pause_count
        ) VALUES (
            ?1,?2,?3,?4,?5,?6,?7,
            ?8,?9,?10,?11,?12,?13,?14,
            ?15,?16,?17,?18,?19,
            ?20,?21,?22,?23,?24,?25,?26,?27,
            ?28,?29,?30,?31,?32,
            ?33,?34,?35,?36,
            ?37,?38,
            ?39,?40,?41,?42,
            ?43,?44,?45,?46,?47
        )",
        params![
            sha, md5, bm_id, diag.beatmapset_id, diag.title, diag.artist, diag.version,
            online_id, uid, diag.played_at, diag.file_size, diag.mods_json, diag.rate_pct,
            diag.is_classic as i32, diag.has_mr as i32, diag.has_rd as i32,
            diag.ln_ratio, diag.note_count, diag.hold_count,
            diag.n320, diag.n300, diag.n200, diag.n100, diag.n50, diag.n_miss,
            diag.acc_hdr, diag.sim_acc_diff,
            diag.avg_offset_ms, diag.median_offset_ms, diag.std_offset_ms,
            diag.col_acc_json, diag.col_miss_json,
            diag.first_half_acc, diag.second_half_acc, diag.first_half_miss, diag.second_half_miss,
            diag.unmatched_taps, diag.unmatched_tap_pct,
            diag.ln_has_separate as i32, diag.ln_head_avg_ms, diag.ln_head_bad, diag.ln_head_miss,
            diag.ln_tail_avg_ms, diag.ln_tail_bad, diag.ln_tail_miss, ts, diag.pause_count
        ],
    )
    .map_err(|e| e.to_string())?;
    tx.execute(
        "INSERT OR REPLACE INTO replay_checked_files (sha256, file_size, beatmap_md5, played_at, status, checked_at)
         VALUES (?1, ?2, ?3, ?4, 'ok', ?5)",
        params![sha, diag.file_size, md5, diag.played_at, ts],
    )
    .map_err(|e| e.to_string())?;
    tx.commit().map_err(|e| e.to_string())?;
    Ok(())
}

fn median_f64(vals: &mut [f64]) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let m = vals.len() / 2;
    if vals.len() % 2 == 1 {
        vals[m]
    } else {
        (vals[m - 1] + vals[m]) * 0.5
    }
}

#[tauri::command]
pub fn get_replay_diagnostics_summary(
    state: State<'_, AppState>,
    days: Option<i64>,
    style: Option<String>,
) -> Result<ReplayDiagnosticsSummary, String> {
    struct RawRow {
        sha256: String,
        beatmap_id: Option<i64>,
        title: String,
        artist: String,
        version: String,
        played_at: i64,
        mods_json: String,
        rate_pct: i32,
        has_mr: bool,
        has_rd: bool,
        ln_ratio: f64,
        hold_count: i64,
        acc_hdr: f64,
        avg_off: f64,
        med_off: f64,
        std_off: f64,
        col_acc_json: String,
        col_miss_json: String,
        h1_acc: f64,
        h2_acc: f64,
        h1_miss: i64,
        h2_miss: i64,
        u_taps: i64,
        u_pct: f64,
        ln_sep: bool,
        ln_h_off: Option<f64>,
        hb: i64,
        hm: i64,
        ln_t_off: Option<f64>,
        tb: i64,
        tm: i64,
        pause_count: i64,
    }

    let conn = state.db.conn.lock().map_err(|_| "DB lock".to_string())?;

    let mut status_counts: HashMap<String, usize> = HashMap::new();
    {
        let mut stmt = conn
            .prepare("SELECT status, COUNT(*) FROM replay_checked_files GROUP BY status")
            .map_err(|e| e.to_string())?;
        let rows = stmt
            .query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?)))
            .map_err(|e| e.to_string())?;
        for (st, cnt) in rows.flatten() {
            status_counts.insert(st, cnt.max(0) as usize);
        }
    }

    let total_analyzed: usize = conn
        .query_row("SELECT COUNT(*) FROM replay_diagnostics", [], |r| r.get::<_, i64>(0))
        .unwrap_or(0)
        .max(0) as usize;

    let min_ts = days.filter(|&d| d > 0).map(|d| now_unix() - d * 86_400).unwrap_or(0);
    let style_norm = style.unwrap_or_else(|| "all".to_string()).to_ascii_lowercase();

    let mut stmt = conn
        .prepare(
            "SELECT sha256, beatmap_id, title, artist, version, played_at, mods_json, rate_pct,
                    has_mr, has_rd, ln_ratio, hold_count, acc_hdr,
                    avg_offset_ms, median_offset_ms, std_offset_ms, col_acc_json, col_miss_json,
                    first_half_acc, second_half_acc, first_half_miss, second_half_miss,
                    unmatched_taps, unmatched_tap_pct,
                    ln_has_separate, ln_head_avg_ms, ln_head_bad, ln_head_miss,
                    ln_tail_avg_ms, ln_tail_bad, ln_tail_miss, pause_count
             FROM replay_diagnostics
             WHERE played_at >= ?1
             ORDER BY played_at DESC",
        )
        .map_err(|e| e.to_string())?;

    let mut all_rows: Vec<RawRow> = Vec::new();
    let rows = stmt
        .query_map(params![min_ts], |r| {
            Ok(RawRow {
                sha256: r.get(0)?,
                beatmap_id: r.get(1)?,
                title: r.get(2)?,
                artist: r.get(3)?,
                version: r.get(4)?,
                played_at: r.get(5)?,
                mods_json: r.get(6)?,
                rate_pct: r.get(7)?,
                has_mr: r.get::<_, i32>(8)? != 0,
                has_rd: r.get::<_, i32>(9)? != 0,
                ln_ratio: r.get(10)?,
                hold_count: r.get(11)?,
                acc_hdr: r.get(12)?,
                avg_off: r.get(13)?,
                med_off: r.get(14)?,
                std_off: r.get(15)?,
                col_acc_json: r.get(16)?,
                col_miss_json: r.get(17)?,
                h1_acc: r.get(18)?,
                h2_acc: r.get(19)?,
                h1_miss: r.get(20)?,
                h2_miss: r.get(21)?,
                u_taps: r.get(22)?,
                u_pct: r.get(23)?,
                ln_sep: r.get::<_, i32>(24)? != 0,
                ln_h_off: r.get(25)?,
                hb: r.get(26)?,
                hm: r.get(27)?,
                ln_t_off: r.get(28)?,
                tb: r.get(29)?,
                tm: r.get(30)?,
                pause_count: r.get::<_, i64>(31).unwrap_or(0),
            })
        })
        .map_err(|e| e.to_string())?;

    for row in rows.flatten() {
        if style_norm == "ln" && row.ln_ratio < 0.25 { continue; }
        if style_norm == "rc" && row.ln_ratio >= 0.25 { continue; }
        all_rows.push(row);
    }

    let mut recent_plays: Vec<ReplayPlayRow> = Vec::new();
    for row in all_rows.iter().take(20) {
        let col_acc: Vec<f64> = serde_json::from_str(&row.col_acc_json).unwrap_or_default();
        let col_miss: Vec<i64> = serde_json::from_str(&row.col_miss_json).unwrap_or_default();
        recent_plays.push(ReplayPlayRow {
            sha256: row.sha256.clone(),
            beatmap_id: row.beatmap_id.map(|id| id.to_string()),
            title: row.title.clone(),
            artist: row.artist.clone(),
            version: row.version.clone(),
            played_at: row.played_at,
            mods_json: row.mods_json.clone(),
            rate_pct: row.rate_pct,
            has_mr: row.has_mr,
            has_rd: row.has_rd,
            ln_ratio: row.ln_ratio,
            hold_count: row.hold_count,
            acc_hdr: row.acc_hdr,
            avg_offset_ms: row.avg_off,
            std_offset_ms: row.std_off,
            col_acc,
            col_miss,
            first_half_acc: row.h1_acc,
            second_half_acc: row.h2_acc,
            first_half_miss: row.h1_miss,
            second_half_miss: row.h2_miss,
            unmatched_taps: row.u_taps,
            unmatched_tap_pct: row.u_pct,
            ln_has_separate: row.ln_sep && row.hold_count >= 30,
            ln_head_avg_ms: row.ln_h_off,
            ln_tail_avg_ms: row.ln_t_off,
            ln_head_bad: row.hb,
            ln_tail_bad: row.tb,
            pause_count: row.pause_count,
        });
    }

    let clean_candidates: Vec<&RawRow> = all_rows.iter().filter(|r| r.acc_hdr >= 90.0).collect();
    let use_clean = clean_candidates.len() >= 5;
    let stats_rows: Vec<&RawRow> = if use_clean { clean_candidates } else { all_rows.iter().collect() };
    let excluded_low_acc = if use_clean { all_rows.len().saturating_sub(stats_rows.len()) } else { 0 };

    let mut off_sum = 0.0;
    let mut std_sum = 0.0;
    let mut medians: Vec<f64> = Vec::new();
    let mut stamina_deltas: Vec<f64> = Vec::new();
    let mut col_acc_sum = [0.0f64; 4];
    let mut col_miss_sum = [0i64; 4];
    let mut col_cnt = 0usize;
    let mut mr_cnt = 0usize;
    let mut h1_acc_sum = 0.0;
    let mut h2_acc_sum = 0.0;
    let mut h1_miss_sum = 0i64;
    let mut h2_miss_sum = 0i64;
    let mut mash_pct_sum = 0.0;
    let mut mash_taps_sum = 0i64;
    let mut high_mash = 0usize;
    let mut ln_cnt = 0usize;
    let mut ln_h_off_sum = 0.0;
    let mut ln_t_off_sum = 0.0;
    let mut ln_h_bad = 0i64;
    let mut ln_h_miss = 0i64;
    let mut ln_t_bad = 0i64;
    let mut ln_t_miss = 0i64;

    for row in &stats_rows {
        if row.avg_off.is_finite() { off_sum += row.avg_off; }
        if row.med_off.is_finite() { medians.push(row.med_off); }
        if row.std_off.is_finite() { std_sum += row.std_off; }
        // stamina computed below from unpaused rows

        let col_acc: Vec<f64> = serde_json::from_str(&row.col_acc_json).unwrap_or_default();
        let col_miss: Vec<i64> = serde_json::from_str(&row.col_miss_json).unwrap_or_default();
        if !row.has_rd && col_acc.len() == 4 && col_miss.len() == 4 {
            col_cnt += 1;
            if row.has_mr { mr_cnt += 1; }
            for i in 0..4 {
                if col_acc[i].is_finite() { col_acc_sum[i] += col_acc[i]; }
                col_miss_sum[i] += col_miss[i];
            }
        }
        if row.u_pct.is_finite() {
            mash_pct_sum += row.u_pct;
            if row.u_pct >= 2.0 { high_mash += 1; }
        }
        mash_taps_sum += row.u_taps;
        if row.ln_sep && row.hold_count >= 30 {
            if let (Some(ho), Some(to)) = (row.ln_h_off, row.ln_t_off) {
                if ho.is_finite() && to.is_finite() {
                    ln_cnt += 1;
                    ln_h_off_sum += ho;
                    ln_t_off_sum += to;
                    ln_h_bad += row.hb;
                    ln_h_miss += row.hm;
                    ln_t_bad += row.tb;
                    ln_t_miss += row.tm;
                }
            }
        }
    }

    let n_stats = stats_rows.len();
    let nf = n_stats.max(1) as f64;
    let unpaused: Vec<&&RawRow> = stats_rows.iter().filter(|r| r.pause_count == 0).collect();
    let use_unpaused = unpaused.len() >= 5;
    let excluded_paused = if use_unpaused { stats_rows.len().saturating_sub(unpaused.len()) } else { 0 };
    let stam_rows: Vec<&RawRow> = if use_unpaused { unpaused.into_iter().copied().collect() } else { stats_rows.clone() };
    for row in &stam_rows {
        if row.h1_acc.is_finite() && row.h2_acc.is_finite() {
            h1_acc_sum += row.h1_acc;
            h2_acc_sum += row.h2_acc;
            stamina_deltas.push(row.h2_acc - row.h1_acc);
        }
        h1_miss_sum += row.h1_miss;
        h2_miss_sum += row.h2_miss;
    }
    let nf_stam = stam_rows.len().max(1) as f64;
    let avg_h1 = if !stam_rows.is_empty() { h1_acc_sum / nf_stam } else { 0.0 };
    let avg_h2 = if !stam_rows.is_empty() { h2_acc_sum / nf_stam } else { 0.0 };
    let col_avg_acc = if col_cnt > 0 {
        [col_acc_sum[0] / col_cnt as f64, col_acc_sum[1] / col_cnt as f64, col_acc_sum[2] / col_cnt as f64, col_acc_sum[3] / col_cnt as f64]
    } else {
        [0.0; 4]
    };
    let ln_h_avg = if ln_cnt > 0 { ln_h_off_sum / ln_cnt as f64 } else { 0.0 };
    let ln_t_avg = if ln_cnt > 0 { ln_t_off_sum / ln_cnt as f64 } else { 0.0 };

    Ok(ReplayDiagnosticsSummary {
        total_analyzed,
        total_filtered: all_rows.len(),
        pending_missing_osu: *status_counts.get("missing_osu").unwrap_or(&0),
        skipped_retry: *status_counts.get("retry").unwrap_or(&0),
        skipped_other_user: *status_counts.get("other_user").unwrap_or(&0),
        skipped_non_4k: *status_counts.get("non_4k").unwrap_or(&0),
        skipped_mismatch: *status_counts.get("sim_mismatch").unwrap_or(&0),
        skipped_blocked_mod: *status_counts.get("blocked_mod").unwrap_or(&0),
        excluded_low_acc,
        excluded_paused,
        ln_rel_minus_head_ms: if ln_cnt > 0 { ln_t_avg - ln_h_avg } else { 0.0 },
        avg_offset_ms: if n_stats > 0 { off_sum / nf } else { 0.0 },
        median_offset_ms: median_f64(&mut medians),
        avg_std_ms: if n_stats > 0 { std_sum / nf } else { 0.0 },
        col_avg_acc,
        col_total_miss: col_miss_sum,
        col_plays_count: col_cnt,
        mr_plays_included: mr_cnt,
        avg_first_half_acc: avg_h1,
        avg_second_half_acc: avg_h2,
        total_first_half_miss: h1_miss_sum,
        total_second_half_miss: h2_miss_sum,
        stamina_delta_acc: median_f64(&mut stamina_deltas),
        avg_unmatched_pct: if n_stats > 0 { mash_pct_sum / nf } else { 0.0 },
        total_unmatched_taps: mash_taps_sum,
        high_mash_count: high_mash,
        ln_plays_count: ln_cnt,
        ln_head_avg_ms: ln_h_avg,
        ln_tail_avg_ms: ln_t_avg,
        ln_head_bad: ln_h_bad,
        ln_head_miss: ln_h_miss,
        ln_tail_bad: ln_t_bad,
        ln_tail_miss: ln_t_miss,
        recent_plays,
    })
}