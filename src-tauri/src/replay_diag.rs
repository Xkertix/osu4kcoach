use crate::db::{DanEstimateRecord, Database};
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
pub const CURRENT_ANALYZER_VERSION: i32 = 3;
pub const STAMINA_NORM_NPS_TOL: f64 = 0.15;
pub const STAMINA_NORM_MIN_ELAPSED_RATIO: f64 = 0.55;
pub const STAMINA_NORM_DROP_ACC_THRESHOLD: f64 = -1.2;
pub const MASH_SOFT_WARN_PCT: f64 = 0.5;
pub const MASH_UNMATCHED_PCT_THRESHOLD: f64 = 0.85;
pub const MASH_PANIC_SEG_MIN_TAPS: i64 = 3;
pub const MASH_PANIC_SEG_RATIO: f64 = 0.025;
pub const LN_ISSUE_MIN_RATIO: f64 = 0.25;

/// 0 = clean, 1 = soft warning (>=0.5%), 2 = hard mash (>=0.85% or panic segment).
pub fn classify_mashing_level(unmatched_tap_pct: f64, has_panic_seg: bool) -> u8 {
    if has_panic_seg
        || (unmatched_tap_pct.is_finite() && unmatched_tap_pct >= MASH_UNMATCHED_PCT_THRESHOLD)
    {
        2
    } else if unmatched_tap_pct.is_finite() && unmatched_tap_pct >= MASH_SOFT_WARN_PCT {
        1
    } else {
        0
    }
}

pub fn is_panic_segment(seg: &ReplaySegmentBrief) -> bool {
    !seg.has_pause_or_break
        && seg.notes > 0
        && seg.unmatched_taps >= MASH_PANIC_SEG_MIN_TAPS
        && (seg.unmatched_taps as f64 / seg.notes as f64) >= MASH_PANIC_SEG_RATIO
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ReplayDifficultyContext {
    pub weight: f64,
    /// `None` when no exact `(beatmap_id, rate_pct)` dan estimate is cached.
    pub dan_gap: Option<f64>,
    /// `"in_range" | "push" | "easy" | "fatigue_day" | "unknown"`
    pub label: &'static str,
}

/// Smooth difficulty & fatigue-day weight for miss bursts / panic windows.
/// - No exact `(beatmap_id, rate_pct)` dan estimate: neutral `1.0` (`"unknown"`).
/// - In range (`-0.5 <= gap <= +0.5`): `1.0` (`"in_range"`).
/// - Push (`gap > +0.5`): linear down from `1.0` at `+0.5` to `0.35` at `+1.3`+ (`"push"`).
/// - Easy (`gap < -0.5`): `0.40` on fatigue day (`"fatigue_day"`), else `0.90` (`"easy"`).
pub fn compute_difficulty_weight(
    map_dan_exact: Option<f64>,
    base_comfort_dan: Option<f64>,
    is_fatigue_day: bool,
) -> ReplayDifficultyContext {
    let (Some(map_dan), Some(base_dan)) = (map_dan_exact, base_comfort_dan) else {
        return ReplayDifficultyContext { weight: 1.0, dan_gap: None, label: "unknown" };
    };
    if !map_dan.is_finite() || map_dan <= 0.0 || !base_dan.is_finite() || base_dan <= 0.0 {
        return ReplayDifficultyContext { weight: 1.0, dan_gap: None, label: "unknown" };
    }
    let gap = map_dan - base_dan;
    if gap > 0.5 {
        let t = ((gap - 0.5) / 0.8).clamp(0.0, 1.0);
        let weight = ((1.0 - t * 0.65) * 1000.0).round() / 1000.0;
        ReplayDifficultyContext { weight, dan_gap: Some(gap), label: "push" }
    } else if gap < -0.5 {
        if is_fatigue_day {
            ReplayDifficultyContext { weight: 0.40, dan_gap: Some(gap), label: "fatigue_day" }
        } else {
            ReplayDifficultyContext { weight: 0.90, dan_gap: Some(gap), label: "easy" }
        }
    } else {
        ReplayDifficultyContext { weight: 1.0, dan_gap: Some(gap), label: "in_range" }
    }
}

pub fn replay_family_key(ln_ratio: f64) -> &'static str {
    if ln_ratio >= LN_ISSUE_MIN_RATIO { "ln" } else { "rc" }
}

pub fn replay_utc_day(played_at: i64) -> String {
    chrono::DateTime::from_timestamp(played_at, 0)
        .map(|dt| dt.format("%Y-%m-%d").to_string())
        .unwrap_or_default()
}

/// Identifies `(YYYY-MM-DD, "rc"|"ln")` fatigue days where `>= 3` analyzed plays
/// had an average accuracy at least `1.0%` below the player's 30-day family average.
/// Input tuples: `(played_at_unix, ln_ratio, acc_hdr)`.
pub fn compute_fatigue_days(rows: &[(i64, f64, f64)], cutoff_30d: i64) -> HashSet<(String, &'static str)> {
    let mut rc_30: Vec<f64> = Vec::new();
    let mut ln_30: Vec<f64> = Vec::new();
    let mut rc_all: Vec<f64> = Vec::new();
    let mut ln_all: Vec<f64> = Vec::new();
    let mut by_day: HashMap<(String, &'static str), (f64, usize)> = HashMap::new();

    for &(played_at, ln_ratio, acc_hdr) in rows {
        if !acc_hdr.is_finite() || acc_hdr < 90.0 {
            continue;
        }
        let fam = replay_family_key(ln_ratio);
        if fam == "ln" {
            ln_all.push(acc_hdr);
            if played_at >= cutoff_30d { ln_30.push(acc_hdr); }
        } else {
            rc_all.push(acc_hdr);
            if played_at >= cutoff_30d { rc_30.push(acc_hdr); }
        }
        let day = replay_utc_day(played_at);
        if !day.is_empty() {
            let e = by_day.entry((day, fam)).or_insert((0.0, 0));
            e.0 += acc_hdr;
            e.1 += 1;
        }
    }

    let avg_of = |v: &[f64]| -> Option<f64> {
        if v.is_empty() { None } else { Some(v.iter().sum::<f64>() / v.len() as f64) }
    };
    let rc_ref = if rc_30.len() >= 3 { avg_of(&rc_30) } else { avg_of(&rc_all) };
    let ln_ref = if ln_30.len() >= 3 { avg_of(&ln_30) } else { avg_of(&ln_all) };

    let mut out = HashSet::new();
    for ((day, fam), (sum, cnt)) in by_day {
        if cnt < 3 {
            continue;
        }
        let ref_opt = if fam == "ln" { ln_ref } else { rc_ref };
        if let Some(fam_avg) = ref_opt {
            if sum / cnt as f64 <= fam_avg - 1.0 {
                out.insert((day, fam));
            }
        }
    }
    out
}

/// Extracts exact `dan_value` for the given family (`ln_ratio >= 0.25` => LN, else RC).
pub fn exact_dan_for_family(d: &DanEstimateRecord, ln_ratio: f64) -> Option<f64> {
    let val = if ln_ratio >= LN_ISSUE_MIN_RATIO {
        d.ln_raw_dan.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(d.raw_dan)
    } else {
        d.rice_raw_dan.filter(|v| v.is_finite() && *v > 0.0).unwrap_or(d.raw_dan)
    };
    if val.is_finite() && val > 0.0 { Some(val) } else { None }
}

fn percentile_sorted(vals: &mut [f64], p: f64) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let idx = ((vals.len() - 1) as f64 * p.clamp(0.0, 1.0)).round() as usize;
    vals[idx.min(vals.len() - 1)]
}

/// Computes honest `base_comfort_dan` per family (RC, LN) strictly from passed non-disqualified
/// scores with exact `(beatmap_id, rate_pct)` entries in `dan_estimates_cache` — without any
/// adaptive/temporary offsets. Holds `db.conn.lock()` strictly for the snapshot query.
pub fn compute_family_base_comfort_dan(db: &Database) -> (Option<f64>, Option<f64>) {
    let (scores, dan_exact, ln_by_bm): (
        Vec<(i64, i32, f64, String, i64, i64, i64, i64, i64, i64, i64)>,
        HashMap<(i64, i32), DanEstimateRecord>,
        HashMap<i64, f64>,
    ) = {
        let Ok(conn) = db.conn.lock() else {
            return (None, None);
        };
        let mut sc = Vec::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT beatmap_id, rate_pct, acc_305, mods_json, played_at,
                    n320, n300, n200, n100, n50, n_miss
             FROM player_scores WHERE passed = 1",
        ) {
            if let Ok(rows) = stmt.query_map([], |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, i32>(1)?,
                    r.get::<_, f64>(2)?,
                    r.get::<_, String>(3)?,
                    r.get::<_, i64>(4)?,
                    r.get::<_, i64>(5)?,
                    r.get::<_, i64>(6)?,
                    r.get::<_, i64>(7)?,
                    r.get::<_, i64>(8)?,
                    r.get::<_, i64>(9)?,
                    r.get::<_, i64>(10)?,
                ))
            }) {
                sc.extend(rows.flatten());
            }
        }
        let mut dm = HashMap::new();
        if let Ok(mut stmt) = conn.prepare(
            "SELECT beatmap_id, rate_pct, family, display_name, raw_dan, confidence,
                    rice_raw_dan, rice_display_name, ln_raw_dan, ln_display_name,
                    is_hybrid, primary_tile, tiles_json, msd_json, ln_ratio
             FROM dan_estimates_cache",
        ) {
            if let Ok(rows) = stmt.query_map([], |r| {
                Ok(DanEstimateRecord {
                    beatmap_id: r.get(0)?,
                    rate_pct: r.get(1)?,
                    family: r.get(2)?,
                    display_name: r.get(3)?,
                    raw_dan: r.get(4)?,
                    confidence: r.get(5)?,
                    rice_raw_dan: r.get(6)?,
                    rice_display_name: r.get(7)?,
                    ln_raw_dan: r.get(8)?,
                    ln_display_name: r.get(9)?,
                    is_hybrid: r.get::<_, i32>(10)? != 0,
                    primary_tile: r.get(11)?,
                    tiles_json: r.get(12)?,
                    msd_json: r.get(13)?,
                    ln_ratio: r.get(14)?,
                })
            }) {
                for rec in rows.flatten() {
                    dm.insert((rec.beatmap_id, rec.rate_pct), rec);
                }
            }
        }
        let mut lm = HashMap::new();
        if let Ok(mut stmt) = conn.prepare("SELECT beatmap_id, ln_ratio FROM beatmaps") {
            if let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?))) {
                for (id, lr) in rows.flatten() {
                    lm.insert(id, lr);
                }
            }
        }
        (sc, dm, lm)
    };

    let cutoff_30d = now_unix().saturating_sub(30 * 86_400);
    let mut rc_all: Vec<f64> = Vec::new();
    let mut ln_all: Vec<f64> = Vec::new();
    let mut rc_rec: Vec<f64> = Vec::new();
    let mut ln_rec: Vec<f64> = Vec::new();

    for (bmid, rate_pct, acc_305, mods_json, played_at, n320, n300, n200, n100, n50, n_miss) in scores {
        if crate::player_profiler::has_disqualifying_mod(&mods_json) {
            continue;
        }
        let Some(d) = dan_exact.get(&(bmid, rate_pct)) else {
            continue;
        };
        let ln_ratio = ln_by_bm.get(&bmid).copied().unwrap_or(d.ln_ratio);
        let is_ln = ln_ratio >= LN_ISSUE_MIN_RATIO;
        let Some(dv) = exact_dan_for_family(d, ln_ratio) else {
            continue;
        };
        let acc_for_dan = if is_ln {
            acc_305
        } else {
            let tot = n320 + n300 + n200 + n100 + n50 + n_miss;
            if tot > 0 {
                crate::player_profiler::compute_classic_acc_from_counts(n320, n300, n200, n100, n50, n_miss)
            } else {
                acc_305
            }
        };
        let cred_opt = if acc_for_dan > 0.0 {
            crate::pp_push::credit_dan_pass_for_tile(dv, acc_for_dan, is_ln, None)
        } else {
            Some(dv)
        };
        if let Some(cred) = cred_opt {
            if is_ln {
                ln_all.push(cred);
                if played_at >= cutoff_30d { ln_rec.push(cred); }
            } else {
                rc_all.push(cred);
                if played_at >= cutoff_30d { rc_rec.push(cred); }
            }
        }
    }

    let rc_base = if rc_all.is_empty() {
        None
    } else {
        let b = if rc_all.len() >= 5 { percentile_sorted(&mut rc_all, 0.80) } else { percentile_sorted(&mut rc_all, 0.70) };
        let v = if rc_rec.len() >= 4 {
            let p75 = percentile_sorted(&mut rc_rec, 0.75);
            if p75 > b { (b * 0.55 + p75 * 0.45).min(b + 0.90) }
            else if p75 < b - 0.30 { (b * 0.75 + p75 * 0.25).max(b - 0.50) }
            else { b }
        } else {
            b
        };
        Some(v)
    };
    let ln_base = if ln_all.is_empty() {
        None
    } else {
        let b = if ln_all.len() >= 5 { percentile_sorted(&mut ln_all, 0.75) } else { percentile_sorted(&mut ln_all, 0.65) };
        let v = if ln_rec.len() >= 3 {
            let p75 = percentile_sorted(&mut ln_rec, 0.75);
            if p75 > b { (b * 0.55 + p75 * 0.45).min(b + 0.90) }
            else if p75 < b - 0.30 { (b * 0.75 + p75 * 0.25).max(b - 0.50) }
            else { b }
        } else {
            b
        };
        Some(v)
    };
    (rc_base, ln_base)
}

#[derive(Debug, Clone)]
pub struct NormalizedBurstScore {
    pub bursts_per_100_windows: f64,
    pub rel_ratio: f64,
    pub priority_boost: f64,
    pub status: &'static str,
}

/// Computes normalized burst rate (per 100 6s exposure windows), relative ratio
/// against the player's own weighted average rate, and a diversified priority boost in [0, 12].
/// Prevents high-volume strong patterns (e.g. JS 97.8%) from saturating +12 prio.
#[cfg(test)]
pub fn compute_normalized_burst_score(
    bursts: usize,
    windows: usize,
    panic_windows: usize,
    avg_burst_rate_per_100: f64,
    avg_panic_rate_per_100: f64,
    avg_acc_delta_vs_player: f64,
) -> NormalizedBurstScore {
    compute_normalized_burst_score_weighted(
        bursts as f64,
        windows as f64,
        panic_windows as f64,
        bursts,
        windows,
        avg_burst_rate_per_100,
        avg_panic_rate_per_100,
        avg_acc_delta_vs_player,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn compute_normalized_burst_score_weighted(
    bursts_weighted: f64,
    windows_weighted: f64,
    panic_windows_weighted: f64,
    raw_bursts_count: usize,
    raw_windows_count: usize,
    avg_burst_rate_per_100: f64,
    avg_panic_rate_per_100: f64,
    avg_acc_delta_vs_player: f64,
) -> NormalizedBurstScore {
    let bursts_per_100 = if windows_weighted > 0.01 {
        (bursts_weighted / windows_weighted) * 100.0
    } else {
        0.0
    };
    let panic_per_100 = if windows_weighted > 0.01 {
        (panic_windows_weighted / windows_weighted) * 100.0
    } else {
        0.0
    };
    let rel_ratio = if avg_burst_rate_per_100 > 0.05 && windows_weighted > 0.01 {
        bursts_per_100 / avg_burst_rate_per_100
    } else {
        0.0
    };
    // Confidence ramp for very rare patterns (avoid noise spikes on 1-2 windows).
    let conf = if raw_windows_count >= 6 {
        1.0
    } else {
        (raw_windows_count as f64 / 6.0).clamp(0.25, 1.0)
    };
    let burst_boost = if bursts_weighted <= 0.0 || rel_ratio <= 0.85 {
        0.0
    } else {
        // 0.85 -> 0, 1.50 -> ~3.4, 2.00 -> ~6.0, 3.15+ -> 12.0 (before cap)
        ((rel_ratio - 0.85) * 5.2).clamp(0.0, 10.5) * conf
    };
    let panic_boost = if panic_windows_weighted <= 0.0 || panic_per_100 <= avg_panic_rate_per_100 {
        0.0
    } else {
        ((panic_per_100 - avg_panic_rate_per_100) * 0.9).clamp(0.0, 2.5) * conf
    };
    let priority_boost = (burst_boost + panic_boost).clamp(0.0, 12.0);

    let status = if (rel_ratio >= 1.45 && raw_bursts_count >= 2 && raw_windows_count >= 4)
        || (panic_windows_weighted >= 1.5 && panic_per_100 >= (avg_panic_rate_per_100 * 1.6).max(3.0))
    {
        "priority"
    } else if (rel_ratio >= 1.05 && raw_bursts_count >= 1) || avg_acc_delta_vs_player <= -0.8 {
        "polish"
    } else if raw_windows_count >= 8 && rel_ratio <= 0.72 && panic_windows_weighted < 0.5 {
        "strong"
    } else {
        "stable"
    };

    NormalizedBurstScore {
        bursts_per_100_windows: (bursts_per_100 * 100.0).round() / 100.0,
        rel_ratio: (rel_ratio * 100.0).round() / 100.0,
        priority_boost,
        status,
    }
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ReplaySegmentBrief {
    pub seg_idx: usize,
    pub start_sec: f64,
    pub end_sec: f64,
    #[serde(default)]
    pub real_sec: f64,
    #[serde(default)]
    pub notes: i64,
    #[serde(default)]
    pub nps: f64,
    #[serde(default)]
    pub ln_ratio: f64,
    #[serde(default)]
    pub has_pause_or_break: bool,
    #[serde(default)]
    pub acc: f64,
    #[serde(default)]
    pub miss_count: i64,
    #[serde(default)]
    pub bad_count: i64,
    #[serde(default)]
    pub judged_count: i64,
    #[serde(default)]
    pub unmatched_taps: i64,
    #[serde(default)]
    pub dominant_patterns: Vec<String>,
    #[serde(default)]
    pub pattern_weights: HashMap<String, f64>,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ReplayMissBurstBrief {
    pub start_sec: f64,
    #[serde(default)]
    pub len_sec: f64,
    pub miss_count: i64,
    #[serde(default)]
    pub seg_idx: usize,
    #[serde(default)]
    pub dominant_patterns: Vec<String>,
    #[serde(default)]
    pub nps: f64,
    #[serde(default)]
    pub near_pause: bool,
    #[serde(default)]
    pub ln_miss_count: i64,
}

#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct ReplayColumnStatBrief {
    pub col: usize,
    #[serde(default)]
    pub avg_ms: f64,
    #[serde(default)]
    pub median_ms: f64,
    #[serde(default)]
    pub std_ms: f64,
    #[serde(default)]
    pub unmatched_taps: i64,
    #[serde(default)]
    pub unmatched_pct: f64,
    #[serde(default)]
    pub miss_count: i64,
    #[serde(default)]
    pub acc: f64,
}

#[derive(Debug, Clone, Deserialize, Serialize, Default)]
pub struct ReplayLnDetailBrief {
    #[serde(default)]
    pub head_median_ms: Option<f64>,
    #[serde(default)]
    pub head_std_ms: f64,
    #[serde(default)]
    pub tail_median_ms: Option<f64>,
    #[serde(default)]
    pub tail_std_ms: f64,
    #[serde(default)]
    pub tail_early_bad: i64,
    #[serde(default)]
    pub tail_late_bad: i64,
    #[serde(default)]
    pub head_early_bad: i64,
    #[serde(default)]
    pub head_late_bad: i64,
    #[serde(default)]
    pub short_ln_count: i64,
    #[serde(default)]
    pub short_ln_tail_err: i64,
    #[serde(default)]
    pub short_ln_tail_err_rate: f64,
    #[serde(default)]
    pub long_ln_count: i64,
    #[serde(default)]
    pub long_ln_tail_err: i64,
    #[serde(default)]
    pub long_ln_tail_err_rate: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct PatternWeaknessSummary {
    pub pattern: String,
    pub miss_bursts: usize,
    #[serde(default)]
    pub bursts_count: usize,
    pub total_burst_misses: i64,
    pub segment_count: usize,
    #[serde(default)]
    pub windows_count: usize,
    pub avg_acc: f64,
    pub avg_error_rate: f64,
    pub panic_segments: usize,
    #[serde(default)]
    pub panic_windows: usize,
    #[serde(default)]
    pub bursts_per_100_windows: f64,
    #[serde(default)]
    pub rel_weakness_score: f64,
    #[serde(default)]
    pub mash_hard_plays: usize,
    #[serde(default)]
    pub mash_soft_plays: usize,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub weighted_bursts: f64,
    #[serde(default)]
    pub weighted_windows: f64,
    #[serde(default)]
    pub weighted_panic_windows: f64,
}

pub fn normalize_pattern_key(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "stream" => "stream",
        "js" | "jumpstream" => "js",
        "hs" | "handstream" => "hs",
        "cj" | "chordjack" => "cj",
        "jack" | "speedjack" => "speedjack",
        "tech" | "sv" => "tech",
        "ln" => "ln",
        "stamina" => "stamina",
        _ => "stream",
    }
}

/// Computes density-normalized stamina delta (late_acc - matched_early_acc) from 6s windows.
/// Compares windows starting at >= 55% of chart span against early windows (<= 50%)
/// with similar NPS (|early_nps - late_nps| / early_nps <= 0.15).
/// Returns None if there are no pauses-free matched windows (e.g. pure 2nd-half diffspike).
pub fn compute_stamina_norm_delta_acc(segments_json: Option<&str>) -> Option<f64> {
    let raw = segments_json?.trim();
    if raw.is_empty() {
        return None;
    }
    let segs: Vec<ReplaySegmentBrief> = serde_json::from_str(raw).ok()?;
    let valid: Vec<&ReplaySegmentBrief> = segs
        .iter()
        .filter(|s| !s.has_pause_or_break && s.judged_count >= 12 && s.nps > 0.1 && s.acc.is_finite())
        .collect();
    if valid.len() < 4 {
        return None;
    }
    let max_end = valid.iter().map(|s| s.end_sec).fold(0.0_f64, f64::max);
    if max_end < 45.0 {
        return None;
    }
    let early: Vec<&&ReplaySegmentBrief> = valid.iter().filter(|s| s.end_sec <= max_end * 0.50).collect();
    let late: Vec<&&ReplaySegmentBrief> = valid
        .iter()
        .filter(|s| s.start_sec >= max_end * STAMINA_NORM_MIN_ELAPSED_RATIO)
        .collect();
    if early.is_empty() || late.is_empty() {
        return None;
    }

    let mut deltas: Vec<f64> = Vec::new();
    for l in late {
        let mut matched_sum = 0.0;
        let mut matched_cnt = 0usize;
        for e in &early {
            let rel = (e.nps - l.nps).abs() / e.nps;
            if rel <= STAMINA_NORM_NPS_TOL {
                matched_sum += e.acc;
                matched_cnt += 1;
            }
        }
        if matched_cnt > 0 {
            let base_acc = matched_sum / matched_cnt as f64;
            deltas.push(l.acc - base_acc);
        }
    }
    if deltas.len() < 2 {
        return None;
    }
    Some((median_f64(&mut deltas) * 100.0).round() / 100.0)
}

/// Collects outdated replay rows (`analyzer_version < CURRENT_ANALYZER_VERSION`) that can be
/// re-queued automatically without deleting existing records before overwrite.
pub fn list_outdated_replay_candidates(
    db: &Database,
    bm_4k: &HashSet<String>,
) -> Vec<ReplayCandidate> {
    let Ok(conn) = db.conn.lock() else {
        return vec![];
    };
    let Ok(mut stmt) = conn.prepare(
        "SELECT sha256, LOWER(beatmap_md5), played_at, file_size
         FROM replay_diagnostics
         WHERE COALESCE(analyzer_version, 1) < ?1",
    ) else {
        return vec![];
    };
    let Ok(rows) = stmt.query_map(params![CURRENT_ANALYZER_VERSION], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, i64>(2)?,
            r.get::<_, i64>(3)?,
        ))
    }) else {
        return vec![];
    };
    rows.flatten()
        .filter(|(_, md5, _, _)| bm_4k.contains(md5))
        .map(|(sha256, beatmap_md5, played_at, file_size)| ReplayCandidate {
            sha256,
            beatmap_md5,
            played_at,
            file_size,
            is_reanalyze: true,
        })
        .collect()
}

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
    #[serde(default)]
    pub is_reanalyze: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplayQueueResponse {
    pub player_user_id: Option<String>,
    pub lazer_dir_found: bool,
    pub newly_scanned_files: usize,
    pub total_analyzed: usize,
    pub total_queued: usize,
    #[serde(default)]
    pub outdated_queued: usize,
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
    #[serde(default)]
    pub analyzer_version: Option<i32>,
    #[serde(default)]
    pub segments_json: Option<String>,
    #[serde(default)]
    pub miss_bursts_json: Option<String>,
    #[serde(default)]
    pub col_stats_json: Option<String>,
    #[serde(default)]
    pub ln_detail_json: Option<String>,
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
    #[serde(default)]
    pub analyzer_version: i32,
    #[serde(default)]
    pub stamina_norm_delta_acc: Option<f64>,
    #[serde(default)]
    pub dominant_patterns: Vec<String>,
    #[serde(default)]
    pub miss_bursts_count: usize,
    #[serde(default)]
    pub burst_patterns: Vec<String>,
    #[serde(default)]
    pub panic_windows_count: usize,
    #[serde(default)]
    pub ln_head_median_ms: Option<f64>,
    #[serde(default)]
    pub ln_tail_median_ms: Option<f64>,
    #[serde(default)]
    pub drain_sec: Option<f64>,
    pub difficulty_weight: f64,
    pub difficulty_label: String,
    pub dan_gap: Option<f64>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ReplayDetail {
    pub sha256: String,
    pub analyzer_version: i32,
    pub segments_json: Option<String>,
    pub miss_bursts_json: Option<String>,
    pub col_stats_json: Option<String>,
    pub ln_detail_json: Option<String>,
    pub stamina_norm_delta_acc: Option<f64>,
    pub unmatched_tap_pct: f64,
    pub ln_ratio: f64,
    pub rate_pct: i32,
    pub drain_sec: f64,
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
    #[serde(default)]
    pub outdated_replays: usize,
    #[serde(default)]
    pub v2_analyzed: usize,
    #[serde(default)]
    pub pattern_weaknesses: Vec<PatternWeaknessSummary>,
    #[serde(default)]
    pub stamina_norm_eligible: usize,
    #[serde(default)]
    pub stamina_norm_drop_count: usize,
    #[serde(default)]
    pub stamina_norm_drop_pct: f64,
    #[serde(default)]
    pub stamina_norm_median_delta_acc: f64,
    #[serde(default)]
    pub ln_short_tail_err_rate: f64,
    #[serde(default)]
    pub ln_long_tail_err_rate: f64,
    #[serde(default)]
    pub ln_tail_early_bad: i64,
    #[serde(default)]
    pub ln_tail_late_bad: i64,
    #[serde(default)]
    pub col_avg_std_ms: [f64; 4],
    #[serde(default)]
    pub col_avg_unmatched_pct: [f64; 4],
    #[serde(default)]
    pub col_avg_offset_ms: [f64; 4],
    #[serde(default)]
    pub col_avg_median_ms: [f64; 4],
    #[serde(default)]
    pub timing_early_plays: usize,
    #[serde(default)]
    pub timing_exact_plays: usize,
    #[serde(default)]
    pub timing_late_plays: usize,
    #[serde(default)]
    pub mashing_hard_plays_count: usize,
    #[serde(default)]
    pub mashing_soft_plays_count: usize,
    #[serde(default)]
    pub panic_windows_total: usize,
    #[serde(default)]
    pub ln_head_median_ms: f64,
    #[serde(default)]
    pub ln_tail_median_ms: f64,
    #[serde(default)]
    pub ln_head_std_ms: f64,
    #[serde(default)]
    pub ln_tail_std_ms: f64,
    #[serde(default)]
    pub ln_head_early_bad: i64,
    #[serde(default)]
    pub ln_head_late_bad: i64,
    #[serde(default)]
    pub ln_short_count: i64,
    #[serde(default)]
    pub ln_long_count: i64,
    #[serde(default)]
    pub ln_ratio_eligible_plays: usize,
    #[serde(default)]
    pub avg_windows_acc: f64,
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
                outdated_queued: 0,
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
                outdated_queued: 0,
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
        let mut outdated_queued = 0usize;
        for cand in list_outdated_replay_candidates(&db, &bm_4k) {
            if seen_cand.insert(cand.sha256.clone()) {
                outdated_queued += 1;
                candidates.push(cand);
            }
        }
        for (sha, md5, pa, sz) in missing_osu_rows {
            if bm_4k.contains(&md5) && seen_cand.insert(sha.clone()) {
                candidates.push(ReplayCandidate {
                    sha256: sha,
                    beatmap_md5: md5,
                    played_at: pa,
                    file_size: sz,
                    is_reanalyze: false,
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
                                                    is_reanalyze: false,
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
            outdated_queued,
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
    let analyzer_ver = diag.analyzer_version.unwrap_or_else(|| {
        if diag.segments_json.is_some() { CURRENT_ANALYZER_VERSION } else { 1 }
    });
    let stamina_norm_delta = if diag.pause_count == 0 {
        compute_stamina_norm_delta_acc(diag.segments_json.as_deref())
    } else {
        None
    };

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
            ln_tail_avg_ms, ln_tail_bad, ln_tail_miss, analyzed_at, pause_count,
            analyzer_version, segments_json, miss_bursts_json, col_stats_json,
            ln_detail_json, stamina_norm_delta_acc
        ) VALUES (
            ?1,?2,?3,?4,?5,?6,?7,
            ?8,?9,?10,?11,?12,?13,?14,
            ?15,?16,?17,?18,?19,
            ?20,?21,?22,?23,?24,?25,?26,?27,
            ?28,?29,?30,?31,?32,
            ?33,?34,?35,?36,
            ?37,?38,
            ?39,?40,?41,?42,
            ?43,?44,?45,?46,?47,
            ?48,?49,?50,?51,?52,?53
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
            diag.ln_tail_avg_ms, diag.ln_tail_bad, diag.ln_tail_miss, ts, diag.pause_count,
            analyzer_ver, diag.segments_json, diag.miss_bursts_json, diag.col_stats_json,
            diag.ln_detail_json, stamina_norm_delta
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

pub fn fetch_replay_detail(db: &Database, sha256: &str) -> Result<Option<ReplayDetail>, String> {
    if !is_hex(sha256, 64) {
        return Err("Invalid sha256".to_string());
    }
    let sha = sha256.to_ascii_lowercase();
    let conn = db.conn.lock().map_err(|_| "DB lock".to_string())?;
    let mut stmt = conn
        .prepare(
            "SELECT r.sha256, COALESCE(r.analyzer_version, 1),
                    r.segments_json, r.miss_bursts_json, r.col_stats_json, r.ln_detail_json,
                    r.stamina_norm_delta_acc, r.unmatched_tap_pct, r.ln_ratio, r.rate_pct,
                    COALESCE(b.drain_sec, 0.0)
             FROM replay_diagnostics r
             LEFT JOIN beatmaps b ON b.beatmap_id = r.beatmap_id
             WHERE r.sha256 = ?1
             LIMIT 1",
        )
        .map_err(|e| e.to_string())?;
    let res = stmt.query_row(params![sha], |r| {
        Ok(ReplayDetail {
            sha256: r.get(0)?,
            analyzer_version: r.get(1)?,
            segments_json: r.get(2).ok().flatten(),
            miss_bursts_json: r.get(3).ok().flatten(),
            col_stats_json: r.get(4).ok().flatten(),
            ln_detail_json: r.get(5).ok().flatten(),
            stamina_norm_delta_acc: r.get(6).ok().flatten(),
            unmatched_tap_pct: r.get::<_, f64>(7).unwrap_or(0.0),
            ln_ratio: r.get::<_, f64>(8).unwrap_or(0.0),
            rate_pct: r.get::<_, i32>(9).unwrap_or(100),
            drain_sec: r.get::<_, f64>(10).unwrap_or(0.0),
        })
    });
    match res {
        Ok(detail) => Ok(Some(detail)),
        Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
        Err(e) => Err(e.to_string()),
    }
}

#[tauri::command]
pub fn get_replay_detail(
    state: State<'_, AppState>,
    sha256: String,
) -> Result<Option<ReplayDetail>, String> {
    fetch_replay_detail(&state.db, &sha256)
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
        analyzer_version: i32,
        segments_json: Option<String>,
        miss_bursts_json: Option<String>,
        col_stats_json: Option<String>,
        ln_detail_json: Option<String>,
        stamina_norm_delta_acc: Option<f64>,
        drain_sec: f64,
    }

    // Compute honest base comfort Dan per family BEFORE locking db.conn (strict lock scope).
    let (rc_base_dan, ln_base_dan) = compute_family_base_comfort_dan(&state.db);
    let cutoff_30d = now_unix().saturating_sub(30 * 86_400);

    let (conn_status, total_analyzed, dan_exact_map, all_rows): (
        HashMap<String, usize>,
        usize,
        HashMap<(i64, i32), DanEstimateRecord>,
        Vec<RawRow>,
    ) = {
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

    let mut dan_exact_map: HashMap<(i64, i32), DanEstimateRecord> = HashMap::new();
    if let Ok(mut dstmt) = conn.prepare(
        "SELECT beatmap_id, rate_pct, family, display_name, raw_dan, confidence,
                rice_raw_dan, rice_display_name, ln_raw_dan, ln_display_name,
                is_hybrid, primary_tile, tiles_json, msd_json, ln_ratio
         FROM dan_estimates_cache",
    ) {
        if let Ok(drows) = dstmt.query_map([], |r| {
            Ok(DanEstimateRecord {
                beatmap_id: r.get(0)?,
                rate_pct: r.get(1)?,
                family: r.get(2)?,
                display_name: r.get(3)?,
                raw_dan: r.get(4)?,
                confidence: r.get(5)?,
                rice_raw_dan: r.get(6)?,
                rice_display_name: r.get(7)?,
                ln_raw_dan: r.get(8)?,
                ln_display_name: r.get(9)?,
                is_hybrid: r.get::<_, i32>(10)? != 0,
                primary_tile: r.get(11)?,
                tiles_json: r.get(12)?,
                msd_json: r.get(13)?,
                ln_ratio: r.get(14)?,
            })
        }) {
            for rec in drows.flatten() {
                dan_exact_map.insert((rec.beatmap_id, rec.rate_pct), rec);
            }
        }
    }

    let min_ts = days.filter(|&d| d > 0).map(|d| now_unix() - d * 86_400).unwrap_or(0);
    let style_norm = style.unwrap_or_else(|| "all".to_string()).to_ascii_lowercase();

    let mut stmt = conn
        .prepare(
            "SELECT r.sha256, r.beatmap_id, r.title, r.artist, r.version, r.played_at, r.mods_json, r.rate_pct,
                    r.has_mr, r.has_rd, r.ln_ratio, r.hold_count, r.acc_hdr,
                    r.avg_offset_ms, r.median_offset_ms, r.std_offset_ms, r.col_acc_json, r.col_miss_json,
                    r.first_half_acc, r.second_half_acc, r.first_half_miss, r.second_half_miss,
                    r.unmatched_taps, r.unmatched_tap_pct,
                    r.ln_has_separate, r.ln_head_avg_ms, r.ln_head_bad, r.ln_head_miss,
                    r.ln_tail_avg_ms, r.ln_tail_bad, r.ln_tail_miss, r.pause_count,
                    COALESCE(r.analyzer_version, 1), r.segments_json, r.miss_bursts_json,
                    r.col_stats_json, r.ln_detail_json, r.stamina_norm_delta_acc,
                    COALESCE(b.drain_sec, 0.0)
             FROM replay_diagnostics r
             LEFT JOIN beatmaps b ON b.beatmap_id = r.beatmap_id
             WHERE r.played_at >= ?1
             ORDER BY r.played_at DESC",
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
                analyzer_version: r.get::<_, i32>(32).unwrap_or(1),
                segments_json: r.get(33).ok().flatten(),
                miss_bursts_json: r.get(34).ok().flatten(),
                col_stats_json: r.get(35).ok().flatten(),
                ln_detail_json: r.get(36).ok().flatten(),
                stamina_norm_delta_acc: r.get(37).ok().flatten(),
                drain_sec: r.get::<_, f64>(38).unwrap_or(0.0),
            })
        })
        .map_err(|e| e.to_string())?;

    for row in rows.flatten() {
        if style_norm == "ln" && row.ln_ratio < LN_ISSUE_MIN_RATIO { continue; }
        if style_norm == "rc" && row.ln_ratio >= LN_ISSUE_MIN_RATIO { continue; }
        all_rows.push(row);
    }
    (status_counts, total_analyzed, dan_exact_map, all_rows)
    };
    let status_counts = conn_status;

    let fatigue_input: Vec<(i64, f64, f64)> = all_rows
        .iter()
        .map(|r| (r.played_at, r.ln_ratio, r.acc_hdr))
        .collect();
    let fatigue_days = compute_fatigue_days(&fatigue_input, cutoff_30d);
    let diff_ctx_for = |row: &RawRow| -> ReplayDifficultyContext {
        let fam = replay_family_key(row.ln_ratio);
        let base_dan = if fam == "ln" { ln_base_dan } else { rc_base_dan };
        let map_dan_exact = row
            .beatmap_id
            .and_then(|id| dan_exact_map.get(&(id, row.rate_pct)))
            .and_then(|d| exact_dan_for_family(d, row.ln_ratio));
        let is_fat = fatigue_days.contains(&(replay_utc_day(row.played_at), fam));
        compute_difficulty_weight(map_dan_exact, base_dan, is_fat)
    };

    let mut recent_plays: Vec<ReplayPlayRow> = Vec::new();
    for row in all_rows.iter().take(40) {
        let col_acc: Vec<f64> = serde_json::from_str(&row.col_acc_json).unwrap_or_default();
        let col_miss: Vec<i64> = serde_json::from_str(&row.col_miss_json).unwrap_or_default();
        let mut pat_counts: HashMap<String, usize> = HashMap::new();
        let mut panic_windows_count = 0usize;
        if let Some(ref sj) = row.segments_json {
            if let Ok(segs) = serde_json::from_str::<Vec<ReplaySegmentBrief>>(sj) {
                for s in segs {
                    if is_panic_segment(&s) { panic_windows_count += 1; }
                    if s.has_pause_or_break || s.judged_count < 8 { continue; }
                    for p in s.dominant_patterns {
                        *pat_counts.entry(normalize_pattern_key(&p).to_string()).or_insert(0) += 1;
                    }
                }
            }
        }
        let mut pat_rank: Vec<(String, usize)> = pat_counts.into_iter().collect();
        pat_rank.sort_by(|a, b| b.1.cmp(&a.1));
        let dominant_patterns: Vec<String> = pat_rank.into_iter().take(2).map(|(k, _)| k).collect();

        let mut miss_bursts_count = 0usize;
        let mut burst_pat_set: HashSet<String> = HashSet::new();
        if let Some(ref mbj) = row.miss_bursts_json {
            if let Ok(bursts) = serde_json::from_str::<Vec<ReplayMissBurstBrief>>(mbj) {
                for b in bursts {
                    if b.near_pause { continue; }
                    miss_bursts_count += 1;
                    for p in b.dominant_patterns {
                        burst_pat_set.insert(normalize_pattern_key(&p).to_string());
                    }
                }
            }
        }
        let mut burst_patterns: Vec<String> = burst_pat_set.into_iter().collect();
        burst_patterns.sort();
        let (ln_head_median_ms, ln_tail_median_ms) = row
            .ln_detail_json
            .as_deref()
            .and_then(|s| serde_json::from_str::<ReplayLnDetailBrief>(s).ok())
            .map(|d| (d.head_median_ms, d.tail_median_ms))
            .unwrap_or((None, None));

        let dctx = diff_ctx_for(row);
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
            analyzer_version: row.analyzer_version,
            stamina_norm_delta_acc: row.stamina_norm_delta_acc,
            dominant_patterns,
            miss_bursts_count,
            burst_patterns,
            panic_windows_count,
            ln_head_median_ms,
            ln_tail_median_ms,
            drain_sec: if row.drain_sec > 0.0 { Some(row.drain_sec) } else { None },
            difficulty_weight: dctx.weight,
            difficulty_label: dctx.label.to_string(),
            dan_gap: dctx.dan_gap.map(|g| (g * 100.0).round() / 100.0),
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
    let mut outdated_replays = 0usize;
    let mut v2_analyzed = 0usize;
    let mut col_std_sum = [0.0f64; 4];
    let mut col_unm_sum = [0.0f64; 4];
    let mut col_off_sum = [0.0f64; 4];
    let mut col_med_sum = [0.0f64; 4];
    let mut col_stats_cnt = 0usize;
    let mut timing_early_plays = 0usize;
    let mut timing_exact_plays = 0usize;
    let mut timing_late_plays = 0usize;
    let mut mashing_hard_plays_count = 0usize;
    let mut mashing_soft_plays_count = 0usize;
    let mut panic_windows_total = 0usize;
    let mut ln_short_cnt = 0i64;
    let mut ln_short_err = 0i64;
    let mut ln_long_cnt = 0i64;
    let mut ln_long_err = 0i64;
    let mut ln_tail_early_bad = 0i64;
    let mut ln_tail_late_bad = 0i64;
    let mut ln_head_early_bad = 0i64;
    let mut ln_head_late_bad = 0i64;
    let mut ln_head_meds: Vec<f64> = Vec::new();
    let mut ln_tail_meds: Vec<f64> = Vec::new();
    let mut ln_head_std_sum = 0.0;
    let mut ln_tail_std_sum = 0.0;
    let mut ln_detail_cnt = 0usize;
    let mut ln_ratio_eligible_plays = 0usize;
    let mut pat_bursts: HashMap<String, (usize, i64, f64)> = HashMap::new();
    let mut pat_segs: HashMap<String, (usize, f64, f64, usize, f64, f64)> = HashMap::new();
    let mut pat_mash_hard: HashMap<String, usize> = HashMap::new();
    let mut pat_mash_soft: HashMap<String, usize> = HashMap::new();
    let mut all_win_count = 0usize;
    let mut all_win_acc_sum = 0.0;

    for row in &stats_rows {
        let row_diff_w = diff_ctx_for(row).weight;
        if row.analyzer_version >= CURRENT_ANALYZER_VERSION {
            v2_analyzed += 1;
        } else {
            outdated_replays += 1;
        }
        if row.avg_off.is_finite() {
            off_sum += row.avg_off;
            if row.avg_off < -3.5 {
                timing_early_plays += 1;
            } else if row.avg_off > 3.5 {
                timing_late_plays += 1;
            } else {
                timing_exact_plays += 1;
            }
        }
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
        if !row.has_rd {
            if let Some(ref csj) = row.col_stats_json {
                if let Ok(cs) = serde_json::from_str::<Vec<ReplayColumnStatBrief>>(csj) {
                    if cs.len() == 4 {
                        col_stats_cnt += 1;
                        for (i, c) in cs.iter().enumerate() {
                            if c.std_ms.is_finite() { col_std_sum[i] += c.std_ms; }
                            if c.unmatched_pct.is_finite() { col_unm_sum[i] += c.unmatched_pct; }
                            if c.avg_ms.is_finite() { col_off_sum[i] += c.avg_ms; }
                            if c.median_ms.is_finite() { col_med_sum[i] += c.median_ms; }
                        }
                    }
                }
            }
        }

        let mut row_has_panic = false;
        let mut row_pats_seen: HashSet<String> = HashSet::new();
        let mut row_panic_pats: HashSet<String> = HashSet::new();
        if let Some(ref sj) = row.segments_json {
            if let Ok(segs) = serde_json::from_str::<Vec<ReplaySegmentBrief>>(sj) {
                for s in segs {
                    if s.has_pause_or_break || s.judged_count < 12 { continue; }
                    let err_rate = (s.bad_count + s.miss_count) as f64 / s.judged_count.max(1) as f64;
                    let is_panic = is_panic_segment(&s);
                    if is_panic {
                        row_has_panic = true;
                        panic_windows_total += 1;
                    }
                    all_win_count += 1;
                    if s.acc.is_finite() { all_win_acc_sum += s.acc; }
                    for p in s.dominant_patterns {
                        let k = normalize_pattern_key(&p).to_string();
                        row_pats_seen.insert(k.clone());
                        if is_panic { row_panic_pats.insert(k.clone()); }
                        let e = pat_segs.entry(k).or_insert((0, 0.0, 0.0, 0, 0.0, 0.0));
                        e.0 += 1;
                        e.1 += s.acc;
                        e.2 += err_rate;
                        e.4 += row_diff_w;
                        if is_panic {
                            e.3 += 1;
                            e.5 += row_diff_w;
                        }
                    }
                }
            }
        }

        if row.u_pct.is_finite() {
            mash_pct_sum += row.u_pct;
            if row.u_pct >= MASH_UNMATCHED_PCT_THRESHOLD { high_mash += 1; }
        }
        mash_taps_sum += row.u_taps;
        match classify_mashing_level(row.u_pct, row_has_panic) {
            2 => {
                mashing_hard_plays_count += 1;
                let targets = if !row_panic_pats.is_empty() { &row_panic_pats } else { &row_pats_seen };
                for p in targets {
                    *pat_mash_hard.entry(p.clone()).or_insert(0) += 1;
                }
            }
            1 => {
                mashing_soft_plays_count += 1;
                for p in &row_pats_seen {
                    *pat_mash_soft.entry(p.clone()).or_insert(0) += 1;
                }
            }
            _ => {}
        }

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
            if row.ln_ratio >= LN_ISSUE_MIN_RATIO {
                ln_ratio_eligible_plays += 1;
                if let Some(ref ldj) = row.ln_detail_json {
                    if let Ok(ld) = serde_json::from_str::<ReplayLnDetailBrief>(ldj) {
                        ln_short_cnt += ld.short_ln_count;
                        ln_short_err += ld.short_ln_tail_err;
                        ln_long_cnt += ld.long_ln_count;
                        ln_long_err += ld.long_ln_tail_err;
                        ln_tail_early_bad += ld.tail_early_bad;
                        ln_tail_late_bad += ld.tail_late_bad;
                        ln_head_early_bad += ld.head_early_bad;
                        ln_head_late_bad += ld.head_late_bad;
                        if let Some(hm) = ld.head_median_ms.filter(|v| v.is_finite()) { ln_head_meds.push(hm); }
                        if let Some(tm) = ld.tail_median_ms.filter(|v| v.is_finite()) { ln_tail_meds.push(tm); }
                        if ld.head_std_ms.is_finite() && ld.tail_std_ms.is_finite() && (ld.head_std_ms > 0.0 || ld.tail_std_ms > 0.0) {
                            ln_detail_cnt += 1;
                            ln_head_std_sum += ld.head_std_ms;
                            ln_tail_std_sum += ld.tail_std_ms;
                        }
                    }
                }
            }
        }
        if let Some(ref mbj) = row.miss_bursts_json {
            if let Ok(bursts) = serde_json::from_str::<Vec<ReplayMissBurstBrief>>(mbj) {
                for b in bursts {
                    if b.near_pause { continue; }
                    for p in b.dominant_patterns {
                        let k = normalize_pattern_key(&p).to_string();
                        let e = pat_bursts.entry(k).or_insert((0, 0, 0.0));
                        e.0 += 1;
                        e.1 += b.miss_count;
                        e.2 += row_diff_w;
                    }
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
    let mut stam_norm_deltas: Vec<f64> = Vec::new();
    let mut stam_norm_drop_count = 0usize;
    for row in &stam_rows {
        if row.h1_acc.is_finite() && row.h2_acc.is_finite() {
            h1_acc_sum += row.h1_acc;
            h2_acc_sum += row.h2_acc;
            stamina_deltas.push(row.h2_acc - row.h1_acc);
        }
        if let Some(d) = row.stamina_norm_delta_acc.filter(|v| v.is_finite()) {
            stam_norm_deltas.push(d);
            if d <= STAMINA_NORM_DROP_ACC_THRESHOLD {
                stam_norm_drop_count += 1;
            }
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
    let col_avg_std_ms = if col_stats_cnt > 0 {
        [col_std_sum[0] / col_stats_cnt as f64, col_std_sum[1] / col_stats_cnt as f64, col_std_sum[2] / col_stats_cnt as f64, col_std_sum[3] / col_stats_cnt as f64]
    } else {
        [0.0; 4]
    };
    let col_avg_unmatched_pct = if col_stats_cnt > 0 {
        [col_unm_sum[0] / col_stats_cnt as f64, col_unm_sum[1] / col_stats_cnt as f64, col_unm_sum[2] / col_stats_cnt as f64, col_unm_sum[3] / col_stats_cnt as f64]
    } else {
        [0.0; 4]
    };
    let col_avg_offset_ms = if col_stats_cnt > 0 {
        [col_off_sum[0] / col_stats_cnt as f64, col_off_sum[1] / col_stats_cnt as f64, col_off_sum[2] / col_stats_cnt as f64, col_off_sum[3] / col_stats_cnt as f64]
    } else {
        [0.0; 4]
    };
    let col_avg_median_ms = if col_stats_cnt > 0 {
        [col_med_sum[0] / col_stats_cnt as f64, col_med_sum[1] / col_stats_cnt as f64, col_med_sum[2] / col_stats_cnt as f64, col_med_sum[3] / col_stats_cnt as f64]
    } else {
        [0.0; 4]
    };

    let avg_windows_acc = if all_win_count > 0 {
        all_win_acc_sum / all_win_count as f64
    } else {
        0.0
    };
    let mut pattern_weaknesses: Vec<PatternWeaknessSummary> = Vec::new();
    let mut all_pats: HashSet<String> = HashSet::new();
    for k in pat_bursts.keys() { all_pats.insert(k.clone()); }
    for k in pat_segs.keys() { all_pats.insert(k.clone()); }
    let mut total_pat_windows_w = 0.0;
    let mut total_pat_bursts_w = 0.0;
    let mut total_pat_panics_w = 0.0;
    for p in &all_pats {
        total_pat_bursts_w += pat_bursts.get(p).map(|x| x.2).unwrap_or(0.0);
        if let Some((_, _, _, _, sc_w, pn_w)) = pat_segs.get(p) {
            total_pat_windows_w += *sc_w;
            total_pat_panics_w += *pn_w;
        }
    }
    let avg_burst_rate = if total_pat_windows_w > 0.01 {
        (total_pat_bursts_w / total_pat_windows_w) * 100.0
    } else {
        0.0
    };
    let avg_panic_rate = if total_pat_windows_w > 0.01 {
        (total_pat_panics_w / total_pat_windows_w) * 100.0
    } else {
        0.0
    };

    for p in all_pats {
        let (mb, bm, mb_w) = pat_bursts.get(&p).copied().unwrap_or((0, 0, 0.0));
        let (sc, acc_s, err_s, panic, sc_w, panic_w) = pat_segs.get(&p).copied().unwrap_or((0, 0.0, 0.0, 0, 0.0, 0.0));
        let avg_acc = if sc > 0 { acc_s / sc as f64 } else { 0.0 };
        let acc_delta = if sc > 0 && avg_windows_acc > 0.0 { avg_acc - avg_windows_acc } else { 0.0 };
        let norm = compute_normalized_burst_score_weighted(
            mb_w,
            sc_w,
            panic_w,
            mb,
            sc,
            avg_burst_rate,
            avg_panic_rate,
            acc_delta,
        );
        pattern_weaknesses.push(PatternWeaknessSummary {
            pattern: p.clone(),
            miss_bursts: mb,
            bursts_count: mb,
            total_burst_misses: bm,
            segment_count: sc,
            windows_count: sc,
            avg_acc,
            avg_error_rate: if sc > 0 { err_s / sc as f64 } else { 0.0 },
            panic_segments: panic,
            panic_windows: panic_w.round() as usize,
            bursts_per_100_windows: norm.bursts_per_100_windows,
            rel_weakness_score: norm.rel_ratio,
            mash_hard_plays: pat_mash_hard.get(&p).copied().unwrap_or(0),
            mash_soft_plays: pat_mash_soft.get(&p).copied().unwrap_or(0),
            status: norm.status.to_string(),
            weighted_bursts: (mb_w * 100.0).round() / 100.0,
            weighted_windows: (sc_w * 100.0).round() / 100.0,
            weighted_panic_windows: (panic_w * 100.0).round() / 100.0,
        });
    }
    pattern_weaknesses.sort_by(|a, b| {
        b.bursts_per_100_windows
            .partial_cmp(&a.bursts_per_100_windows)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.rel_weakness_score.partial_cmp(&a.rel_weakness_score).unwrap_or(std::cmp::Ordering::Equal))
            .then_with(|| b.miss_bursts.cmp(&a.miss_bursts))
    });
    let stam_norm_elig = stam_norm_deltas.len();
    let stam_norm_drop_pct = if stam_norm_elig > 0 { (stam_norm_drop_count as f64 / stam_norm_elig as f64) * 100.0 } else { 0.0 };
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
        outdated_replays,
        v2_analyzed,
        pattern_weaknesses,
        stamina_norm_eligible: stam_norm_elig,
        stamina_norm_drop_count: stam_norm_drop_count,
        stamina_norm_drop_pct: stam_norm_drop_pct,
        stamina_norm_median_delta_acc: median_f64(&mut stam_norm_deltas),
        ln_short_tail_err_rate: if ln_short_cnt > 0 { ln_short_err as f64 / ln_short_cnt as f64 } else { 0.0 },
        ln_long_tail_err_rate: if ln_long_cnt > 0 { ln_long_err as f64 / ln_long_cnt as f64 } else { 0.0 },
        ln_tail_early_bad,
        ln_tail_late_bad,
        col_avg_std_ms,
        col_avg_unmatched_pct,
        col_avg_offset_ms,
        col_avg_median_ms,
        timing_early_plays,
        timing_exact_plays,
        timing_late_plays,
        mashing_hard_plays_count,
        mashing_soft_plays_count,
        panic_windows_total,
        ln_head_median_ms: median_f64(&mut ln_head_meds),
        ln_tail_median_ms: median_f64(&mut ln_tail_meds),
        ln_head_std_ms: if ln_detail_cnt > 0 { ln_head_std_sum / ln_detail_cnt as f64 } else { 0.0 },
        ln_tail_std_ms: if ln_detail_cnt > 0 { ln_tail_std_sum / ln_detail_cnt as f64 } else { 0.0 },
        ln_head_early_bad,
        ln_head_late_bad,
        ln_short_count: ln_short_cnt,
        ln_long_count: ln_long_cnt,
        ln_ratio_eligible_plays,
        avg_windows_acc,
    })
}

#[derive(Debug, Clone, Default)]
pub struct ReplayPersonalFitProfile {
    pub rc_base_dan: Option<f64>,
    pub ln_base_dan: Option<f64>,
    pub avg_burst_rate_per_100: f64,
    pub avg_windows_acc: f64,
    pub pattern_bursts_per_100: HashMap<String, f64>,
    pub pattern_rel_ratio: HashMap<String, f64>,
    pub pattern_windows: HashMap<String, usize>,
    pub pattern_avg_acc: HashMap<String, f64>,
    pub ln_release_issue: bool,
    pub ln_release_severity: f64,
    pub analyzed_plays: usize,
}

/// Read-only 30d (or custom window) replay profile for `PP Farm -> Pode mnie`.
/// Reuses `compute_family_base_comfort_dan`, `compute_fatigue_days`, `compute_difficulty_weight`,
/// and `compute_normalized_burst_score_weighted` with strict `db.conn.lock()` scoping.
pub fn load_personal_fit_profile(
    db: &Database,
    dan_cache: &HashMap<(i64, i32), DanEstimateRecord>,
    bms_ln_ratio: &HashMap<i64, f64>,
    now_ts: i64,
    days: i64,
) -> ReplayPersonalFitProfile {
    let mut out = ReplayPersonalFitProfile::default();
    let (rc_base_dan, ln_base_dan) = compute_family_base_comfort_dan(db);
    out.rc_base_dan = rc_base_dan;
    out.ln_base_dan = ln_base_dan;

    let min_ts = now_ts.saturating_sub(days.max(1) * 86_400);
    struct FitRow {
        bmid_opt: Option<i64>,
        rate_pct: i32,
        played_at: i64,
        acc_hdr: f64,
        ln_sep: bool,
        hold_count: i64,
        hb: i64,
        hm: i64,
        tb: i64,
        tm: i64,
        ln_ratio_row: f64,
        segments_json: Option<String>,
        miss_bursts_json: Option<String>,
        ln_detail_json: Option<String>,
    }

    let raw_rows: Vec<FitRow> = {
        let Ok(conn) = db.conn.lock() else {
            return out;
        };
        let Ok(mut stmt) = conn.prepare(
            "SELECT beatmap_id, rate_pct, played_at, acc_hdr,
                    ln_has_separate, hold_count,
                    ln_head_bad, ln_head_miss, ln_tail_bad, ln_tail_miss, ln_ratio,
                    segments_json, miss_bursts_json, ln_detail_json
             FROM replay_diagnostics
             WHERE played_at >= ?1",
        ) else {
            return out;
        };
        let Ok(iter) = stmt.query_map(rusqlite::params![min_ts], |r| {
            Ok(FitRow {
                bmid_opt: r.get(0)?,
                rate_pct: r.get(1)?,
                played_at: r.get::<_, i64>(2).unwrap_or(0),
                acc_hdr: r.get::<_, f64>(3).unwrap_or(0.0),
                ln_sep: r.get::<_, i32>(4).unwrap_or(0) != 0,
                hold_count: r.get::<_, i64>(5).unwrap_or(0),
                hb: r.get::<_, i64>(6).unwrap_or(0),
                hm: r.get::<_, i64>(7).unwrap_or(0),
                tb: r.get::<_, i64>(8).unwrap_or(0),
                tm: r.get::<_, i64>(9).unwrap_or(0),
                ln_ratio_row: r.get::<_, f64>(10).unwrap_or(0.0),
                segments_json: r.get(11).ok().flatten(),
                miss_bursts_json: r.get(12).ok().flatten(),
                ln_detail_json: r.get(13).ok().flatten(),
            })
        }) else {
            return out;
        };
        iter.flatten().collect()
    };

    if raw_rows.is_empty() {
        return out;
    }

    let clean_rows: Vec<&FitRow> = raw_rows.iter().filter(|r| r.acc_hdr >= 90.0).collect();
    let stats_rows: Vec<&FitRow> = if clean_rows.len() >= 5 {
        clean_rows
    } else {
        raw_rows.iter().collect()
    };
    out.analyzed_plays = stats_rows.len();

    let fatigue_input: Vec<(i64, f64, f64)> = stats_rows
        .iter()
        .map(|r| {
            let lr = r
                .bmid_opt
                .and_then(|id| bms_ln_ratio.get(&id).copied())
                .unwrap_or(r.ln_ratio_row);
            (r.played_at, lr, r.acc_hdr)
        })
        .collect();
    let fatigue_days = compute_fatigue_days(&fatigue_input, min_ts);

    let mut pat_bursts: HashMap<String, (usize, f64)> = HashMap::new();
    let mut pat_segs: HashMap<String, (usize, f64, f64, f64)> = HashMap::new();
    let mut all_win_count = 0usize;
    let mut all_win_acc_sum = 0.0;

    let mut ln_eligible = 0usize;
    let mut ln_h_err_sum = 0i64;
    let mut ln_t_err_sum = 0i64;
    let mut ln_h_dir_sum = 0i64;
    let mut ln_t_dir_sum = 0i64;
    let mut ln_h_meds: Vec<f64> = Vec::new();
    let mut ln_t_meds: Vec<f64> = Vec::new();

    for row in &stats_rows {
        let lr = row
            .bmid_opt
            .and_then(|id| bms_ln_ratio.get(&id).copied())
            .unwrap_or(row.ln_ratio_row);
        let fam = replay_family_key(lr);
        let base_dan = if fam == "ln" { ln_base_dan } else { rc_base_dan };
        let map_dan_exact = row
            .bmid_opt
            .and_then(|bmid| dan_cache.get(&(bmid, row.rate_pct)))
            .and_then(|d| exact_dan_for_family(d, lr));
        let is_fatigue_day = fatigue_days.contains(&(replay_utc_day(row.played_at), fam));
        let diff_w = compute_difficulty_weight(map_dan_exact, base_dan, is_fatigue_day).weight;

        if let Some(ref sj) = row.segments_json {
            if let Ok(segs) = serde_json::from_str::<Vec<ReplaySegmentBrief>>(sj) {
                for s in segs {
                    if s.has_pause_or_break || s.judged_count < 12 {
                        continue;
                    }
                    let is_panic = is_panic_segment(&s);
                    all_win_count += 1;
                    if s.acc.is_finite() {
                        all_win_acc_sum += s.acc;
                    }
                    for p in s.dominant_patterns {
                        let k = normalize_pattern_key(&p).to_string();
                        let e = pat_segs.entry(k).or_insert((0, 0.0, 0.0, 0.0));
                        e.0 += 1;
                        e.1 += if s.acc.is_finite() { s.acc } else { 0.0 };
                        e.2 += diff_w;
                        if is_panic {
                            e.3 += diff_w;
                        }
                    }
                }
            }
        }

        if let Some(ref mbj) = row.miss_bursts_json {
            if let Ok(bursts) = serde_json::from_str::<Vec<ReplayMissBurstBrief>>(mbj) {
                for b in bursts {
                    if b.near_pause {
                        continue;
                    }
                    for p in b.dominant_patterns {
                        let k = normalize_pattern_key(&p).to_string();
                        let e = pat_bursts.entry(k).or_insert((0, 0.0));
                        e.0 += 1;
                        e.1 += diff_w;
                    }
                }
            }
        }

        if row.ln_sep && row.hold_count >= 30 && lr >= LN_ISSUE_MIN_RATIO {
            ln_eligible += 1;
            ln_h_err_sum += (row.hb + row.hm).max(0);
            ln_t_err_sum += (row.tb + row.tm).max(0);
            if let Some(ref ldj) = row.ln_detail_json {
                if let Ok(ld) = serde_json::from_str::<ReplayLnDetailBrief>(ldj) {
                    ln_h_dir_sum += (ld.head_early_bad + ld.head_late_bad).max(0);
                    ln_t_dir_sum += (ld.tail_early_bad + ld.tail_late_bad).max(0);
                    if let Some(hm) = ld.head_median_ms.filter(|v| v.is_finite()) {
                        ln_h_meds.push(hm);
                    }
                    if let Some(tm) = ld.tail_median_ms.filter(|v| v.is_finite()) {
                        ln_t_meds.push(tm);
                    }
                }
            }
        }
    }

    let avg_windows_acc = if all_win_count > 0 {
        all_win_acc_sum / all_win_count as f64
    } else {
        0.0
    };
    out.avg_windows_acc = avg_windows_acc;

    let mut all_pats: HashSet<String> = HashSet::new();
    for k in pat_bursts.keys() {
        all_pats.insert(k.clone());
    }
    for k in pat_segs.keys() {
        all_pats.insert(k.clone());
    }
    let mut total_pat_windows_w = 0.0;
    let mut total_pat_bursts_w = 0.0;
    let mut total_pat_panics_w = 0.0;
    for p in &all_pats {
        total_pat_bursts_w += pat_bursts.get(p).map(|x| x.1).unwrap_or(0.0);
        if let Some((_, _, sc_w, pn_w)) = pat_segs.get(p) {
            total_pat_windows_w += *sc_w;
            total_pat_panics_w += *pn_w;
        }
    }
    let avg_burst_rate = if total_pat_windows_w > 0.01 {
        (total_pat_bursts_w / total_pat_windows_w) * 100.0
    } else {
        0.0
    };
    let avg_panic_rate = if total_pat_windows_w > 0.01 {
        (total_pat_panics_w / total_pat_windows_w) * 100.0
    } else {
        0.0
    };
    out.avg_burst_rate_per_100 = avg_burst_rate;

    for p in all_pats {
        let (mb, mb_w) = pat_bursts.get(&p).copied().unwrap_or((0, 0.0));
        let (sc, acc_s, sc_w, panic_w) = pat_segs.get(&p).copied().unwrap_or((0, 0.0, 0.0, 0.0));
        let avg_acc = if sc > 0 { acc_s / sc as f64 } else { 0.0 };
        let acc_delta = if sc > 0 && avg_windows_acc > 0.0 {
            avg_acc - avg_windows_acc
        } else {
            0.0
        };
        let norm = compute_normalized_burst_score_weighted(
            mb_w,
            sc_w,
            panic_w,
            mb,
            sc,
            avg_burst_rate,
            avg_panic_rate,
            acc_delta,
        );
        out.pattern_bursts_per_100
            .insert(p.clone(), norm.bursts_per_100_windows);
        out.pattern_rel_ratio.insert(p.clone(), norm.rel_ratio);
        out.pattern_windows.insert(p.clone(), sc);
        out.pattern_avg_acc.insert(p, avg_acc);
    }

    if ln_eligible >= 2 {
        let h_err = ln_h_err_sum as f64;
        let t_err = ln_t_err_sum as f64;
        let tail_worse = t_err > h_err * 1.3 && (t_err - h_err) >= 4.0 * ln_eligible.min(3) as f64;
        let dir_worse = (ln_t_dir_sum as f64) > (ln_h_dir_sum as f64) * 1.3
            && (ln_t_dir_sum - ln_h_dir_sum) >= 4 * ln_eligible.min(3) as i64;
        let h_med = if ln_h_meds.is_empty() {
            None
        } else {
            Some(median_f64(&mut ln_h_meds))
        };
        let t_med = if ln_t_meds.is_empty() {
            None
        } else {
            Some(median_f64(&mut ln_t_meds))
        };
        let med_split = match (h_med, t_med) {
            (Some(hm), Some(tm)) => (tm - hm).abs() >= 6.0 && t_err > h_err,
            _ => false,
        };
        if tail_worse || dir_worse || med_split {
            out.ln_release_issue = true;
            let ratio_sev = if h_err > 0.0 {
                ((t_err / h_err) - 1.3).clamp(0.0, 1.5) / 1.5
            } else if t_err > 0.0 {
                0.7
            } else {
                0.35
            };
            out.ln_release_severity = ratio_sev.max(if med_split { 0.4 } else { 0.0 }).clamp(0.25, 1.0);
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_seg(idx: usize, start: f64, end: f64, nps: f64, acc: f64, pause: bool) -> ReplaySegmentBrief {
        ReplaySegmentBrief {
            seg_idx: idx,
            start_sec: start,
            end_sec: end,
            real_sec: end - start,
            notes: (nps * (end - start)) as i64,
            nps,
            ln_ratio: 0.0,
            has_pause_or_break: pause,
            acc,
            miss_count: 0,
            bad_count: 0,
            judged_count: 60,
            unmatched_taps: 0,
            dominant_patterns: vec!["stream".to_string()],
            pattern_weights: HashMap::new(),
        }
    }

    #[test]
    fn stamina_norm_ignores_diffspike_and_flags_flat_drop() {
        // Pure diffspike in 2nd half: early NPS=12, late NPS=20 (no window within +/-15%)
        let diffspike = vec![
            mk_seg(0, 0.0, 6.0, 12.0, 98.0, false),
            mk_seg(1, 6.0, 12.0, 12.5, 98.2, false),
            mk_seg(2, 12.0, 18.0, 11.8, 97.9, false),
            mk_seg(3, 36.0, 42.0, 20.0, 93.0, false),
            mk_seg(4, 42.0, 48.0, 21.0, 92.5, false),
            mk_seg(5, 48.0, 54.0, 20.5, 92.0, false),
        ];
        assert!(compute_stamina_norm_delta_acc(Some(&serde_json::to_string(&diffspike).unwrap())).is_none());

        // Flat density with real fatigue drop
        let flat_drop = vec![
            mk_seg(0, 0.0, 6.0, 16.0, 97.8, false),
            mk_seg(1, 6.0, 12.0, 16.5, 97.6, false),
            mk_seg(2, 12.0, 18.0, 15.8, 98.0, false),
            mk_seg(3, 36.0, 42.0, 16.2, 95.8, false),
            mk_seg(4, 42.0, 48.0, 16.0, 95.5, false),
            mk_seg(5, 48.0, 54.0, 16.3, 95.3, false),
        ];
        let d = compute_stamina_norm_delta_acc(Some(&serde_json::to_string(&flat_drop).unwrap()))
            .expect("should match flat density windows");
        assert!(d <= STAMINA_NORM_DROP_ACC_THRESHOLD, "delta={d}");
    }

    #[test]
    fn outdated_v1_replays_are_requeued_without_deletion() {
        let db = Database::open_in_memory().unwrap();
        let sha_v1 = format!("{:064x}", 1);
        let sha_v2 = format!("{:064x}", 2);
        let sha_v3 = format!("{:064x}", 3);
        {
            let conn = db.conn.lock().unwrap();
            conn.execute(
                "INSERT INTO replay_diagnostics (sha256, beatmap_md5, played_at, analyzed_at, analyzer_version)
                 VALUES (?1, 'md5_ok', 1000, 1000, 1)",
                params![sha_v1],
            ).unwrap();
            conn.execute(
                "INSERT INTO replay_diagnostics (sha256, beatmap_md5, played_at, analyzed_at, analyzer_version)
                 VALUES (?1, 'md5_ok', 1001, 1001, 2)",
                params![sha_v2],
            ).unwrap();
            conn.execute(
                "INSERT INTO replay_diagnostics (sha256, beatmap_md5, played_at, analyzed_at, analyzer_version)
                 VALUES (?1, 'md5_ok', 1002, 1002, ?2)",
                params![sha_v3, CURRENT_ANALYZER_VERSION],
            ).unwrap();
        }
        let mut bm4k = HashSet::new();
        bm4k.insert("md5_ok".to_string());
        let q = list_outdated_replay_candidates(&db, &bm4k);
        assert_eq!(q.len(), 2);
        assert!(q.iter().any(|c| c.sha256 == sha_v1 && c.is_reanalyze));
        assert!(q.iter().any(|c| c.sha256 == sha_v2 && c.is_reanalyze));
        assert!(!q.iter().any(|c| c.sha256 == sha_v3));
        // Existing outdated rows must still be present before overwrite
        let cnt: i64 = db.conn.lock().unwrap()
            .query_row("SELECT COUNT(*) FROM replay_diagnostics", [], |r| r.get(0)).unwrap();
        assert_eq!(cnt, 3);
    }

    #[test]
    fn normalized_burst_rate_ranks_rare_choke_above_frequent_clean_js() {
        // Player average: 10 bursts / 200 windows = 5.0 per 100 windows
        let avg_rate = 5.0;
        let avg_panic = 1.0;

        // Frequent strong JS: 8 bursts across 250 windows = 3.2/100 (below avg!)
        let js = compute_normalized_burst_score(8, 250, 0, avg_rate, avg_panic, 0.8);
        // Rare choke Speedjack: 4 bursts across 20 windows = 20.0/100 (4x avg!)
        let sj = compute_normalized_burst_score(4, 20, 2, avg_rate, avg_panic, -1.2);
        // Moderate Stream: 3 bursts across 50 windows = 6.0/100 (1.2x avg)
        let st = compute_normalized_burst_score(3, 50, 0, avg_rate, avg_panic, -0.2);

        assert!(js.priority_boost < 0.01, "clean high-volume JS should get ~0 boost, got {}", js.priority_boost);
        assert_eq!(js.status, "strong");
        assert!(sj.bursts_per_100_windows > st.bursts_per_100_windows);
        assert!(st.bursts_per_100_windows > js.bursts_per_100_windows);
        assert!(sj.priority_boost > st.priority_boost + 4.0, "rare choke SJ must rank far above stream");
        assert!(st.priority_boost > js.priority_boost + 1.0, "stream should get moderate non-saturated boost");
        assert!(st.priority_boost < 6.0, "moderate pattern must not saturate +12");
        assert_eq!(sj.status, "priority");
        assert_eq!(st.status, "polish");
    }

    #[test]
    fn fetch_replay_detail_returns_v2_payload_and_rejects_invalid_hash() {
        let db = Database::open_in_memory().unwrap();
        let sha = format!("{:064x}", 42);
        let segs = r#"[{"seg_idx":0,"start_sec":0,"end_sec":6,"real_sec":6,"notes":90,"nps":15,"ln_ratio":0.3,"has_pause_or_break":false,"acc":97.1,"miss_count":1,"bad_count":1,"judged_count":90,"unmatched_taps":0,"dominant_patterns":["ln"],"pattern_weights":{}}]"#;
        let bursts = r#"[{"start_sec":2,"len_sec":0.8,"miss_count":3,"seg_idx":0,"dominant_patterns":["ln"],"nps":15,"near_pause":false,"ln_miss_count":2}]"#;
        let cols = r#"[{"col":0,"avg_ms":-1.2,"median_ms":-1.0,"std_ms":18.0,"unmatched_taps":0,"unmatched_pct":0.0,"miss_count":1,"acc":97.0}]"#;
        let lnd = r#"{"head_median_ms":-1.0,"head_std_ms":15.0,"tail_median_ms":-12.0,"tail_std_ms":22.0,"tail_early_bad":10,"tail_late_bad":3,"head_early_bad":2,"head_late_bad":1,"short_ln_count":20,"short_ln_tail_err":4,"short_ln_tail_err_rate":0.2,"long_ln_count":30,"long_ln_tail_err":3,"long_ln_tail_err_rate":0.1}"#;
        {
            let conn = db.conn.lock().unwrap();
            conn.execute(
                "INSERT INTO beatmaps (beatmap_id, drain_sec) VALUES (9001, 132.5)",
                [],
            ).unwrap();
            conn.execute(
                "INSERT INTO replay_diagnostics (
                    sha256, beatmap_md5, beatmap_id, played_at, analyzed_at,
                    rate_pct, ln_ratio, unmatched_tap_pct, analyzer_version,
                    segments_json, miss_bursts_json, col_stats_json, ln_detail_json,
                    stamina_norm_delta_acc
                ) VALUES (?1, 'md5_det', 9001, 1000, 1000, 110, 0.35, 0.42, 2, ?2, ?3, ?4, ?5, -1.45)",
                params![sha, segs, bursts, cols, lnd],
            ).unwrap();
        }
        assert!(fetch_replay_detail(&db, "not-a-sha").is_err());
        let missing = fetch_replay_detail(&db, &format!("{:064x}", 999)).unwrap();
        assert!(missing.is_none());

        let detail = fetch_replay_detail(&db, &sha).unwrap().expect("detail should exist");
        assert_eq!(detail.sha256, sha);
        assert_eq!(detail.analyzer_version, 2);
        assert_eq!(detail.rate_pct, 110);
        assert!((detail.ln_ratio - 0.35).abs() < 1e-6);
        assert!((detail.unmatched_tap_pct - 0.42).abs() < 1e-6);
        assert!((detail.drain_sec - 132.5).abs() < 1e-6);
        assert_eq!(detail.stamina_norm_delta_acc, Some(-1.45));
        assert_eq!(detail.segments_json.as_deref(), Some(segs));
        assert_eq!(detail.miss_bursts_json.as_deref(), Some(bursts));
        assert_eq!(detail.col_stats_json.as_deref(), Some(cols));
        assert_eq!(detail.ln_detail_json.as_deref(), Some(lnd));
    }

    #[test]
    fn difficulty_weight_curve_and_missing_rate() {
        let base = Some(11.0);
        // Missing exact rate -> neutral 1.0
        let unk = compute_difficulty_weight(None, base, false);
        assert_eq!(unk.weight, 1.0);
        assert_eq!(unk.label, "unknown");
        assert!(unk.dan_gap.is_none());

        // In range [-0.5, +0.5] -> 1.0
        for d in [10.5, 11.0, 11.5] {
            let ctx = compute_difficulty_weight(Some(d), base, false);
            assert!((ctx.weight - 1.0).abs() < 1e-6, "d={d} got {}", ctx.weight);
            assert_eq!(ctx.label, "in_range");
        }

        // Push +0.9 -> midpoint between 1.0 (+0.5) and 0.35 (+1.3) = 0.675
        let push_mid = compute_difficulty_weight(Some(11.9), base, false);
        assert!((push_mid.weight - 0.675).abs() < 1e-3, "got {}", push_mid.weight);
        assert_eq!(push_mid.label, "push");

        // Push +1.5 -> clamped at 0.35
        let push_high = compute_difficulty_weight(Some(12.5), base, false);
        assert!((push_high.weight - 0.35).abs() < 1e-6, "got {}", push_high.weight);
        assert_eq!(push_high.label, "push");

        // Easy normal day -> 0.90
        let easy = compute_difficulty_weight(Some(10.0), base, false);
        assert!((easy.weight - 0.90).abs() < 1e-6, "got {}", easy.weight);
        assert_eq!(easy.label, "easy");

        // Easy fatigue day -> 0.40
        let fat = compute_difficulty_weight(Some(10.0), base, true);
        assert!((fat.weight - 0.40).abs() < 1e-6, "got {}", fat.weight);
        assert_eq!(fat.label, "fatigue_day");

        // Fatigue day helper: >=3 games averaging >=1.0% below 30d family average
        let t_base = 1_798_000_000_i64;
        let rows = vec![
            (t_base, 0.0, 98.0),
            (t_base + 10, 0.0, 98.0),
            (t_base + 20, 0.0, 98.0),
            (t_base + 30, 0.0, 98.0),
            (t_base + 86_400, 0.0, 95.5),
            (t_base + 86_410, 0.0, 95.8),
            (t_base + 86_420, 0.0, 95.6),
        ];
        let fd = compute_fatigue_days(&rows, t_base - 100);
        assert!(fd.contains(&(replay_utc_day(t_base + 86_400), "rc")));
        assert!(!fd.contains(&(replay_utc_day(t_base), "rc")));
    }

    #[test]
    fn pattern_weaknesses_weights_push_bursts_lower_than_in_range() {
        let base = Some(11.0);
        let w_push = compute_difficulty_weight(Some(12.5), base, false).weight; // 0.35
        let w_range = compute_difficulty_weight(Some(11.0), base, false).weight; // 1.00
        assert!(w_push < w_range);

        // Two patterns with identical raw burst counts (4 bursts in 20 windows),
        // one played on a thick push map (+1.5 Dan) and one in range (0.0 Dan).
        // Effective weighted burst volume on push must be strictly lower.
        let raw_bursts = 4usize;
        let raw_windows = 20usize;
        let wb_push = raw_bursts as f64 * w_push;
        let ww_push = raw_windows as f64 * w_push;
        let wb_range = raw_bursts as f64 * w_range;
        let ww_range = raw_windows as f64 * w_range;
        assert!(wb_push < wb_range * 0.5);

        // When mixed with a clean baseline (10 windows, 0 bursts in range),
        // push bursts contribute far less to the weighted burst rate and priority boost.
        let base_w = 10.0 * w_range;
        let avg_b = ((wb_push + wb_range) / (ww_push + ww_range + base_w)) * 100.0;
        let s_push = compute_normalized_burst_score_weighted(
            wb_push, ww_push + base_w, 0.0, raw_bursts, raw_windows + 10, avg_b, 0.0, 0.0,
        );
        let s_range = compute_normalized_burst_score_weighted(
            wb_range, ww_range + base_w, 0.0, raw_bursts, raw_windows + 10, avg_b, 0.0, 0.0,
        );
        assert!(s_push.bursts_per_100_windows < s_range.bursts_per_100_windows);
        assert!(s_push.rel_ratio < s_range.rel_ratio);
        assert!(s_push.priority_boost < s_range.priority_boost);
    }
}