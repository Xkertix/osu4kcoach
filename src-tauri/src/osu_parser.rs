use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const PARSER_VERSION: i64 = 5;

// --- Classifier & metric thresholds (tunable constants) ---
pub const ROW_GROUP_TOLERANCE_MS: f64 = 2.0;
pub const WINDOW_MS: f64 = 500.0;
pub const CONT_GAP_BREAK_MS: f64 = 2000.0;
pub const ACTIVE_DRAIN_P90_FACTOR: f64 = 0.65;

pub const LN_RATIO_LIGHT_HYBRID: f64 = 0.08;
pub const LN_RATIO_HYBRID: f64 = 0.25;
pub const LN_RATIO_LN: f64 = 0.45;

pub const BPM_JUMP_HIGH_THRESHOLD: f64 = 350.0;
pub const BPM_JUMP_MIN_TOTAL_MS: f64 = 100.0;
pub const BPM_CHANGE_REL_THRESHOLD: f64 = 0.35;
pub const BPM_GIMMICK_MIN_CHANGES: usize = 3;

pub const SV_DEDUP_EPS: f64 = 0.01;
pub const SV_MIN_CLAMP: f64 = 0.1;
pub const SV_MAX_CLAMP: f64 = 10.0;
pub const SV_STYLE_MIN_CHANGES: usize = 24;
pub const SV_STYLE_MIN_STD: f64 = 0.30;

pub const MIN_JACK_DT_FILTER_MS: f64 = 10.0;
pub const VIBRO_WINDOW_DTS: usize = 9; // 9 dt intervals = 10 hits in one column
pub const VIBRO_MAX_MEDIAN_DT_MS: f64 = 95.0;
pub const VIBRO_MAX_STD_DT_MS: f64 = 10.0;

pub const MIN_STAMINA_P90_NPS: f64 = 10.5;
pub const STAMINA_MIN_DRAIN_SEC: f64 = 150.0;
pub const STAMINA_MIN_TOTAL_NOTES: usize = 2500;
pub const STAMINA_MIN_ACTIVE_DRAIN_SEC: f64 = 100.0;
pub const STAMINA_MIN_MAX_CONT_SEC: f64 = 75.0;
pub const STAMINA_MIN_HALF_SPLIT_RATIO: f64 = 1.15;
pub const STAMINA_MIN_ACTIVE_DRAIN_RATIO: f64 = 0.65;

pub const SNAP_TOLERANCE_MS: f64 = 3.0;
pub const ACTIVE_ROW_MAX_DT_MS: f64 = 500.0;

pub const MIN_SPEEDJACK_RUNS: usize = 3;
pub const SPEEDJACK_MIN_HITS: usize = 4;
pub const SPEEDJACK_MAX_DT_MS: f64 = 140.0;
pub const FAST_SPEEDJACK_MAX_DT_MS: f64 = 118.0;
pub const MIN_SPEEDJACK_NOTE_RATIO: f64 = 0.12;
pub const MIN_MINIJACK_RATIO: f64 = 0.15;

pub const CJ_MIN_AVG_ROW_SIZE: f64 = 2.0;
pub const CJ_MIN_OVERLAP_RATIO: f64 = 0.45;

pub const DUMP_MIN_OFF_GRID_RATIO: f64 = 0.20;
pub const DUMP_MIN_P90_NPS: f64 = 14.0;

pub const TECH_MIN_TRIPLET_RATIO: f64 = 0.12;
pub const TECH_MIN_SNAP_SWITCH_RATIO: f64 = 0.15;
pub const TECH_MIN_MASK_ENTROPY: f64 = 2.2;

pub const SPEED_MIN_LIGHT_ROW_RATIO: f64 = 0.65;
pub const SPEED_BPM_THRESHOLD: f64 = 175.0;

pub const HS_MIN_AVG_ROW_SIZE: f64 = 1.82;
pub const JS_MIN_AVG_ROW_SIZE: f64 = 1.50;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SnapFamily {
    Binary,
    Triplet,
    Eighth,
    OffGrid,
}

#[derive(Debug, Clone, Copy)]
struct HitNote {
    time_ms: f64,
    end_ms: f64,
    col: usize,
    is_ln: bool,
}

#[derive(Debug, Clone, Copy)]
struct TimingPoint {
    time_ms: f64,
    beat_length: f64,
    uninherited: bool,
}

#[derive(Debug, Clone, Copy)]
struct RedPoint {
    time_ms: f64,
    beat_length: f64,
    bpm: f64,
}

#[derive(Debug, Clone, Copy)]
struct Row {
    anchor_time_ms: f64,
    cols_mask: u8,
    note_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ParsedManiaMetrics {
    pub key_count: u8,
    pub beatmap_id: Option<i64>,
    pub beatmapset_id: Option<i64>,
    pub title: String,
    pub artist: String,
    pub version: String,
    pub creator: String,
    pub total_notes: usize,
    pub ln_count: usize,
    pub ln_ratio: f64,
    pub ln_band: String,
    pub ln_percent: f64,
    pub drain_sec: f64,
    pub bpm_mode: f64,
    pub bpm_max: f64,
    pub sv_change_count: usize,
    pub sv_multiplier_std: f64,
    pub has_bpm_gimmick: bool,
    pub p50_nps: f64,
    pub p90_nps: f64,
    pub max_nps: f64,
    pub active_drain_sec: f64,
    pub active_drain_ratio: f64,
    pub max_cont_sec: f64,
    pub half_split_ratio: f64,
    pub is_stamina_trap: bool,
    pub dominant_style: String,
    pub style_tags: Vec<String>,
    pub is_vibro_base: bool,
    pub off_grid_ratio: f64,
    pub triplet_ratio: f64,
    pub snap_switch_ratio: f64,
    pub mask_entropy: f64,
    pub speedjack_runs: usize,
    pub speedjack_note_ratio: f64,
    pub minijack_ratio: f64,
    pub effective_quarter_bpm: f64,
    pub avg_row_size: f64,
    pub head_times_by_col: [Vec<f64>; 4],
    // Legacy / UI-compatible fields preserved for existing recommender & cards
    pub avg_nps: f64,
    pub peak_nps: f64,
    pub chordjack_score: f64,
    pub speedjack_score: f64,
    pub stream_score: f64,
    pub tech_score: f64,
    pub stamina_score: f64,
    pub style_label: String,
    pub density_profile: Vec<f64>,
    pub estimated_bpm: f64,
}

fn round1(v: f64) -> f64 {
    if v.is_finite() {
        (v * 10.0).round() / 10.0
    } else {
        0.0
    }
}

fn round3(v: f64) -> f64 {
    if v.is_finite() {
        (v * 1000.0).round() / 1000.0
    } else {
        0.0
    }
}

fn median_sorted(sorted: &[f64]) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 0 {
        (sorted[mid - 1] + sorted[mid]) * 0.5
    } else {
        sorted[mid]
    }
}

fn percentile_sorted(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    if sorted.len() == 1 {
        return sorted[0];
    }
    let pos = p.clamp(0.0, 1.0) * (sorted.len() - 1) as f64;
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    if lo == hi {
        sorted[lo]
    } else {
        let frac = pos - lo as f64;
        sorted[lo] * (1.0 - frac) + sorted[hi] * frac
    }
}

fn stddev(vals: &[f64]) -> f64 {
    if vals.len() < 2 {
        return 0.0;
    }
    let n = vals.len() as f64;
    let mean = vals.iter().sum::<f64>() / n;
    let var = vals.iter().map(|&v| (v - mean).powi(2)).sum::<f64>() / n;
    var.sqrt()
}

pub fn detect_vibro_at_rate(head_times_by_col: &[Vec<f64>; 4], rate_pct: i32) -> bool {
    let rate = (rate_pct.max(1) as f64) / 100.0;
    for col_times in head_times_by_col {
        if col_times.len() < VIBRO_WINDOW_DTS + 1 {
            continue;
        }
        let mut dts: Vec<f64> = Vec::with_capacity(col_times.len());
        for w in col_times.windows(2) {
            let dt_eff = (w[1] - w[0]) / rate;
            if dt_eff >= MIN_JACK_DT_FILTER_MS && dt_eff.is_finite() {
                dts.push(dt_eff);
            }
        }
        if dts.len() < VIBRO_WINDOW_DTS {
            continue;
        }
        for win in dts.windows(VIBRO_WINDOW_DTS) {
            let mut sorted = win.to_vec();
            sorted.sort_by(|a, b| a.total_cmp(b));
            let med = median_sorted(&sorted);
            let sd = stddev(win);
            if med <= VIBRO_MAX_MEDIAN_DT_MS && sd <= VIBRO_MAX_STD_DT_MS {
                return true;
            }
        }
    }
    false
}

fn classify_snap(row_time: f64, active_red: &RedPoint) -> SnapFamily {
    let beat_len = active_red.beat_length;
    if !beat_len.is_finite() || beat_len <= 0.0 {
        return SnapFamily::OffGrid;
    }
    let beat_pos = (row_time - active_red.time_ms) / beat_len;
    let frac = beat_pos - beat_pos.floor();

    const SNAPS: [(usize, SnapFamily); 6] = [
        (1, SnapFamily::Binary),
        (2, SnapFamily::Binary),
        (3, SnapFamily::Triplet),
        (4, SnapFamily::Binary),
        (6, SnapFamily::Triplet),
        (8, SnapFamily::Eighth),
    ];

    for (denom, family) in SNAPS {
        let d = denom as f64;
        let k = (frac * d).round();
        let err_ms = (frac - (k / d)).abs() * beat_len;
        if err_ms <= SNAP_TOLERANCE_MS {
            return family;
        }
    }
    SnapFamily::OffGrid
}

fn dominant_style_to_legacy_label(dominant_style: &str, is_stamina_trap: bool) -> &'static str {
    match dominant_style {
        "cj" => "Chordjack",
        "speedjack" => "Speedjack",
        "tech" => "Tech",
        "ln" => "LN",
        "hybrid" => "Hybrid",
        "sv" => "SV",
        "dump" => "Dump",
        "stamina" => "Stamina",
        "speed" => "Speed",
        "hs" | "js" | "stream" => {
            if is_stamina_trap {
                "Stamina"
            } else {
                "Speed"
            }
        }
        _ => "Stamina",
    }
}

pub fn parse_osu_4k(content: &str) -> Result<ParsedManiaMetrics, String> {
    let content = content.trim_start_matches('\u{feff}');
    let mut section = String::new();
    let mut mode: Option<i32> = None;
    let mut circle_size: Option<f64> = None;
    let mut beatmap_id: Option<i64> = None;
    let mut beatmapset_id: Option<i64> = None;
    let mut title = String::new();
    let mut artist = String::new();
    let mut version = String::new();
    let mut creator = String::new();
    let mut notes: Vec<HitNote> = Vec::with_capacity(2048);
    let mut timing_points: Vec<TimingPoint> = Vec::new();

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_string();
            continue;
        }
        match section.as_str() {
            "General" => {
                if let Some((k, v)) = line.split_once(':') {
                    if k.trim() == "Mode" {
                        mode = v.trim().parse::<i32>().ok();
                    }
                }
            }
            "Metadata" => {
                if let Some((k, v)) = line.split_once(':') {
                    match k.trim() {
                        "BeatmapID" => beatmap_id = v.trim().parse::<i64>().ok(),
                        "BeatmapSetID" => beatmapset_id = v.trim().parse::<i64>().ok(),
                        "Title" => title = v.trim().to_string(),
                        "Artist" => artist = v.trim().to_string(),
                        "Version" => version = v.trim().to_string(),
                        "Creator" => creator = v.trim().to_string(),
                        _ => {}
                    }
                }
            }
            "Difficulty" => {
                if let Some((k, v)) = line.split_once(':') {
                    if k.trim() == "CircleSize" {
                        circle_size = v.trim().parse::<f64>().ok();
                    }
                }
            }
            "TimingPoints" => {
                let parts: Vec<&str> = line.split(',').collect();
                if parts.len() >= 2 {
                    let Ok(time_ms) = parts[0].trim().parse::<f64>() else { continue };
                    let Ok(beat_length) = parts[1].trim().parse::<f64>() else { continue };
                    if !time_ms.is_finite() || !beat_length.is_finite() {
                        continue;
                    }
                    let uninherited = if parts.len() >= 7 {
                        match parts[6].trim().parse::<i32>() {
                            Ok(flag) => flag == 1,
                            Err(_) => beat_length > 0.0,
                        }
                    } else {
                        beat_length > 0.0
                    };
                    timing_points.push(TimingPoint {
                        time_ms,
                        beat_length,
                        uninherited,
                    });
                }
            }
            "HitObjects" => {
                let parts: Vec<&str> = line.split(',').collect();
                if parts.len() < 4 {
                    continue;
                }
                let Ok(x) = parts[0].trim().parse::<f64>() else { continue };
                let Ok(time_ms) = parts[2].trim().parse::<f64>() else { continue };
                let Ok(obj_type) = parts[3].trim().parse::<u32>() else { continue };
                if !x.is_finite() || !time_ms.is_finite() {
                    continue;
                }
                let col = ((x * 4.0 / 512.0).floor() as i32).clamp(0, 3) as usize;
                let has_ln_flag = (obj_type & 128) != 0;
                let end_ms = if has_ln_flag {
                    parts
                        .get(5)
                        .and_then(|s| s.split(':').next())
                        .and_then(|v| v.trim().parse::<f64>().ok())
                        .filter(|v| v.is_finite())
                        .unwrap_or(time_ms)
                        .max(time_ms)
                } else {
                    time_ms
                };
                let is_ln = has_ln_flag && end_ms > time_ms;
                notes.push(HitNote {
                    time_ms,
                    end_ms,
                    col,
                    is_ln,
                });
            }
            _ => {}
        }
    }

    if mode.unwrap_or(0) != 3 {
        return Err("Mapa nie jest w trybie osu!mania".to_string());
    }
    let Some(cs) = circle_size else {
        return Err("Brak CircleSize w pliku .osu".to_string());
    };
    if !cs.is_finite() || (cs - 4.0).abs() >= 1e-3 {
        return Err(format!("Mapa nie jest 4K (CS={cs})"));
    }
    if notes.len() < 2 {
        return Err("Za mało obiektów w pliku .osu (< 2 nut)".to_string());
    }

    // 3. Sort heads strictly by (start_time, col)
    notes.sort_by(|a, b| a.time_ms.total_cmp(&b.time_ms).then_with(|| a.col.cmp(&b.col)));

    let total_notes = notes.len();
    let ln_count = notes.iter().filter(|n| n.is_ln).count();
    let ln_ratio = ln_count as f64 / (total_notes.max(1)) as f64;
    let ln_percent = ln_ratio * 100.0;
    let ln_band = if ln_ratio < LN_RATIO_LIGHT_HYBRID {
        "rice"
    } else if ln_ratio < LN_RATIO_HYBRID {
        "light_hybrid"
    } else if ln_ratio < LN_RATIO_LN {
        "hybrid"
    } else {
        "ln"
    }
    .to_string();

    // 2. Heads vs tails
    let first_start_time = notes.first().unwrap().time_ms;
    let last_start_time = notes.last().unwrap().time_ms;
    let last_end_time = notes
        .iter()
        .map(|n| n.end_ms.max(n.time_ms))
        .fold(first_start_time, f64::max);
    let drain_sec = (last_end_time - first_start_time).max(0.0) / 1000.0;

    // Head times per column
    let mut head_times_by_col: [Vec<f64>; 4] = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
    for n in &notes {
        head_times_by_col[n.col].push(n.time_ms);
    }

    // 3. Group into rows anchored by the first note's time in each row (no chaining)
    let mut rows: Vec<Row> = Vec::with_capacity(notes.len());
    for n in &notes {
        if let Some(last) = rows.last_mut() {
            if n.time_ms - last.anchor_time_ms <= ROW_GROUP_TOLERANCE_MS {
                let bit = 1u8 << n.col;
                if (last.cols_mask & bit) == 0 {
                    last.cols_mask |= bit;
                    last.note_count += 1;
                }
                continue;
            }
        }
        rows.push(Row {
            anchor_time_ms: n.time_ms,
            cols_mask: 1u8 << n.col,
            note_count: 1,
        });
    }

    // 5. Timing points: sort stably by time, red before green at equal time
    timing_points.sort_by(|a, b| {
        a.time_ms
            .total_cmp(&b.time_ms)
            .then_with(|| b.uninherited.cmp(&a.uninherited))
    });

    let mut valid_reds: Vec<RedPoint> = Vec::new();
    let mut invalid_red_in_playfield = false;
    for tp in &timing_points {
        if tp.uninherited {
            if tp.beat_length <= 0.0 {
                if tp.time_ms <= last_end_time {
                    invalid_red_in_playfield = true;
                }
                continue;
            }
            valid_reds.push(RedPoint {
                time_ms: tp.time_ms,
                beat_length: tp.beat_length,
                bpm: 60000.0 / tp.beat_length,
            });
        }
    }

    // Duration weighting & >350 BPM jump measurement restricted to [first_start_time, last_end_time]
    let mut bpm_durations: HashMap<i64, f64> = HashMap::new();
    let mut active_red_segments: Vec<(f64, f64)> = Vec::new(); // (bpm, dur_ms)
    let mut bpm_max = 0.0f64;

    if !valid_reds.is_empty() {
        for i in 0..valid_reds.len() {
            let rp = valid_reds[i];
            let raw_start = if i == 0 && rp.time_ms > first_start_time {
                first_start_time
            } else {
                rp.time_ms
            };
            let raw_end = if i + 1 < valid_reds.len() {
                valid_reds[i + 1].time_ms
            } else {
                last_end_time
            };
            let seg_start = raw_start.max(first_start_time);
            let seg_end = raw_end.min(last_end_time);
            let dur_ms = (seg_end - seg_start).max(0.0);
            if dur_ms > 0.0 {
                let key = (rp.bpm * 10.0).round() as i64;
                *bpm_durations.entry(key).or_insert(0.0) += dur_ms;
                active_red_segments.push((rp.bpm, dur_ms));
                if rp.bpm > bpm_max {
                    bpm_max = rp.bpm;
                }
            }
        }
    }

    let bpm_mode = if !bpm_durations.is_empty() {
        let best_key = bpm_durations
            .into_iter()
            .max_by(|a, b| a.1.total_cmp(&b.1).then_with(|| b.0.cmp(&a.0)))
            .map(|(k, _)| k)
            .unwrap_or(1200);
        best_key as f64 / 10.0
    } else if let Some(first_rp) = valid_reds.first() {
        bpm_max = first_rp.bpm;
        first_rp.bpm
    } else {
        bpm_max = 120.0;
        120.0
    };
    if bpm_max <= 0.0 {
        bpm_max = bpm_mode;
    }

    let mut bpm_changes_over_35_pct = 0usize;
    let mut high_bpm_total_ms = 0.0f64;
    let mut prev_seg_bpm: Option<f64> = None;
    for (seg_bpm, dur_ms) in &active_red_segments {
        if *seg_bpm > BPM_JUMP_HIGH_THRESHOLD {
            high_bpm_total_ms += *dur_ms;
        }
        let rel_diff = (*seg_bpm - bpm_mode).abs() / bpm_mode.max(1.0);
        if rel_diff > BPM_CHANGE_REL_THRESHOLD {
            if prev_seg_bpm.map_or(true, |p| (p - *seg_bpm).abs() > 0.1) {
                bpm_changes_over_35_pct += 1;
            }
        }
        prev_seg_bpm = Some(*seg_bpm);
    }

    let has_bpm_gimmick = invalid_red_in_playfield
        || bpm_changes_over_35_pct >= BPM_GIMMICK_MIN_CHANGES
        || high_bpm_total_ms >= BPM_JUMP_MIN_TOTAL_MS;

    // Green timing points: red line resets active_sv and prev_sv to 1.0
    let mut _active_sv = 1.0f64;
    let mut prev_sv = 1.0f64;
    let mut sv_values: Vec<f64> = Vec::new();
    for tp in &timing_points {
        if tp.uninherited {
            _active_sv = 1.0;
            prev_sv = 1.0;
        } else {
            if tp.beat_length >= 0.0 {
                continue;
            }
            let sv = (-100.0 / tp.beat_length).clamp(SV_MIN_CLAMP, SV_MAX_CLAMP);
            if (sv - prev_sv).abs() >= SV_DEDUP_EPS {
                sv_values.push(sv);
                prev_sv = sv;
            }
            _active_sv = sv;
        }
    }
    let sv_change_count = sv_values.len();
    let sv_multiplier_std = stddev(&sv_values);
    let sv_style =
        (sv_change_count >= SV_STYLE_MIN_CHANGES && sv_multiplier_std >= SV_STYLE_MIN_STD)
            || has_bpm_gimmick;

    // 6. 500 ms windows over [first_start_time, last_start_time] (heads only)
    let span_heads_ms = (last_start_time - first_start_time).max(0.0);
    let num_windows = (span_heads_ms / WINDOW_MS).ceil().max(1.0) as usize;
    let mut win_counts = vec![0usize; num_windows];
    for n in &notes {
        let idx = (((n.time_ms - first_start_time) / WINDOW_MS).floor() as usize).min(num_windows - 1);
        win_counts[idx] += 1;
    }
    let win_nps: Vec<f64> = win_counts.iter().map(|&c| (c as f64) * 2.0).collect();
    let mut sorted_nps = win_nps.clone();
    sorted_nps.sort_by(|a, b| a.total_cmp(b));

    let p50_nps = percentile_sorted(&sorted_nps, 0.50);
    let p90_nps = percentile_sorted(&sorted_nps, 0.90);
    let max_nps = sorted_nps.last().copied().unwrap_or(0.0);
    let active_threshold = ACTIVE_DRAIN_P90_FACTOR * p90_nps;
    let active_drain_sec = win_nps
        .iter()
        .filter(|&&nps| nps >= active_threshold && nps > 0.0)
        .count() as f64
        * 0.5;
    let active_drain_ratio = active_drain_sec / drain_sec.max(1.0);

    let mut max_cont_ms = 0.0f64;
    let mut cont_start = notes[0].time_ms;
    for w in notes.windows(2) {
        if w[1].time_ms - w[0].time_ms >= CONT_GAP_BREAK_MS {
            max_cont_ms = max_cont_ms.max(w[0].time_ms - cont_start);
            cont_start = w[1].time_ms;
        }
    }
    max_cont_ms = max_cont_ms.max(last_start_time - cont_start);
    let max_cont_sec = max_cont_ms / 1000.0;

    let half_split_ratio = if win_nps.len() < 2 {
        1.0
    } else {
        let mid = win_nps.len() / 2;
        let mut h1 = win_nps[..mid].to_vec();
        let mut h2 = win_nps[mid..].to_vec();
        h1.sort_by(|a, b| a.total_cmp(b));
        h2.sort_by(|a, b| a.total_cmp(b));
        let p90_h1 = percentile_sorted(&h1, 0.90);
        let p90_h2 = percentile_sorted(&h2, 0.90);
        p90_h2 / p90_h1.max(0.1)
    };

    // 7. Vibro detection at base rate 100%
    let is_vibro_base = detect_vibro_at_rate(&head_times_by_col, 100);

    // 8. Independent is_stamina_trap
    let is_stamina_trap = p90_nps >= MIN_STAMINA_P90_NPS
        && (drain_sec >= STAMINA_MIN_DRAIN_SEC || total_notes >= STAMINA_MIN_TOTAL_NOTES)
        && (active_drain_sec >= STAMINA_MIN_ACTIVE_DRAIN_SEC || max_cont_sec >= STAMINA_MIN_MAX_CONT_SEC)
        && (half_split_ratio >= STAMINA_MIN_HALF_SPLIT_RATIO
            || active_drain_ratio >= STAMINA_MIN_ACTIVE_DRAIN_RATIO);

    // 9. Snaps, off_grid_ratio, triplet_ratio, snap_switch_ratio, mask_entropy
    let default_red = RedPoint {
        time_ms: 0.0,
        beat_length: 500.0,
        bpm: 120.0,
    };
    let mut red_idx = 0usize;
    let mut off_grid_rows = 0usize;
    let mut triplet_rows = 0usize;
    let mut snap_switches = 0usize;
    let mut active_row_transitions = 0usize;
    let mut prev_family: Option<SnapFamily> = None;
    let mut prev_row_time: Option<f64> = None;
    let mut mask_counts: [usize; 16] = [0; 16];
    let mut active_row_dts: Vec<f64> = Vec::with_capacity(rows.len());
    let mut overlap_transitions = 0usize;

    for (idx, row) in rows.iter().enumerate() {
        while red_idx + 1 < valid_reds.len() && valid_reds[red_idx + 1].time_ms <= row.anchor_time_ms {
            red_idx += 1;
        }
        let active_red = valid_reds.get(red_idx).unwrap_or(&default_red);
        let family = classify_snap(row.anchor_time_ms, active_red);
        match family {
            SnapFamily::OffGrid => off_grid_rows += 1,
            SnapFamily::Triplet => triplet_rows += 1,
            _ => {}
        }
        mask_counts[(row.cols_mask & 0x0F) as usize] += 1;

        if let (Some(pf), Some(pt)) = (prev_family, prev_row_time) {
            let dt_row = row.anchor_time_ms - pt;
            if dt_row > 0.0 && dt_row < ACTIVE_ROW_MAX_DT_MS {
                active_row_transitions += 1;
                active_row_dts.push(dt_row);
                if family != pf {
                    snap_switches += 1;
                }
            }
        }
        if idx > 0 && (row.cols_mask & rows[idx - 1].cols_mask) != 0 {
            overlap_transitions += 1;
        }
        prev_family = Some(family);
        prev_row_time = Some(row.anchor_time_ms);
    }

    let row_count_f = rows.len().max(1) as f64;
    let off_grid_ratio = off_grid_rows as f64 / row_count_f;
    let triplet_ratio = triplet_rows as f64 / row_count_f;
    let snap_switch_ratio = if active_row_transitions > 0 {
        snap_switches as f64 / active_row_transitions as f64
    } else {
        0.0
    };

    let mask_entropy = {
        let total_r = rows.len().max(1) as f64;
        let mut h = 0.0;
        for &c in &mask_counts[1..] {
            if c > 0 {
                let p = c as f64 / total_r;
                h -= p * p.log2();
            }
        }
        h
    };

    let avg_row_size = rows.iter().map(|r| r.note_count as f64).sum::<f64>() / row_count_f;
    let overlap_ratio = if rows.len() >= 2 {
        overlap_transitions as f64 / (rows.len() - 1) as f64
    } else {
        0.0
    };
    let light_row_ratio = rows.iter().filter(|r| r.note_count <= 2).count() as f64 / row_count_f;

    active_row_dts.sort_by(|a, b| a.total_cmp(b));
    let median_active_row_dt_ms = median_sorted(&active_row_dts);
    let effective_quarter_bpm = if median_active_row_dt_ms > 1.0 {
        15000.0 / median_active_row_dt_ms
    } else {
        0.0
    };

    // 10. Speedjack & Minijack runs per column (for rate_pct = 100)
    let mut speedjack_runs = 0usize;
    let mut notes_in_speedjack_runs = 0usize;
    let mut notes_in_minijack_runs = 0usize;
    for col_times in &head_times_by_col {
        if col_times.len() < 2 {
            continue;
        }
        let mut run_hits = 1usize;
        for w in col_times.windows(2) {
            let dt = w[1] - w[0];
            if dt < MIN_JACK_DT_FILTER_MS {
                continue;
            }
            if dt <= SPEEDJACK_MAX_DT_MS {
                run_hits += 1;
            } else {
                if run_hits >= SPEEDJACK_MIN_HITS {
                    speedjack_runs += 1;
                    notes_in_speedjack_runs += run_hits;
                } else if run_hits >= 2 {
                    notes_in_minijack_runs += run_hits;
                }
                run_hits = 1;
            }
        }
        if run_hits >= SPEEDJACK_MIN_HITS {
            speedjack_runs += 1;
            notes_in_speedjack_runs += run_hits;
        } else if run_hits >= 2 {
            notes_in_minijack_runs += run_hits;
        }
    }
    let mut fast_speedjack_runs = 0usize;
    let mut notes_in_fast_speedjack_runs = 0usize;
    for col_times in &head_times_by_col {
        if col_times.len() < 2 {
            continue;
        }
        let mut run_hits = 1usize;
        for w in col_times.windows(2) {
            let dt = w[1] - w[0];
            if dt < MIN_JACK_DT_FILTER_MS {
                continue;
            }
            if dt <= FAST_SPEEDJACK_MAX_DT_MS {
                run_hits += 1;
            } else {
                if run_hits >= SPEEDJACK_MIN_HITS {
                    fast_speedjack_runs += 1;
                    notes_in_fast_speedjack_runs += run_hits;
                }
                run_hits = 1;
            }
        }
        if run_hits >= SPEEDJACK_MIN_HITS {
            fast_speedjack_runs += 1;
            notes_in_fast_speedjack_runs += run_hits;
        }
    }
    let fast_speedjack_note_ratio =
        notes_in_fast_speedjack_runs as f64 / total_notes.max(1) as f64;
    let speedjack_note_ratio = notes_in_speedjack_runs as f64 / total_notes.max(1) as f64;
    let minijack_ratio = notes_in_minijack_runs as f64 / total_notes.max(1) as f64;

    let mut style_tags: Vec<String> = Vec::new();
    if is_stamina_trap {
        style_tags.push("stamina".to_string());
    }
    if minijack_ratio >= MIN_MINIJACK_RATIO {
        style_tags.push("minijack".to_string());
    }
    if sv_style {
        style_tags.push("sv".to_string());
    }

    // Dominant style priority chain (for rate_pct = 100)
    // LN takes priority over SV so LN charts with minor SV stay "ln" (with tag "sv").
    let dominant_style = if ln_ratio >= LN_RATIO_LN {
        "ln"
    } else if sv_style && ln_ratio < LN_RATIO_HYBRID {
        "sv"
    } else if ln_ratio >= LN_RATIO_HYBRID {
        "hybrid"
    } else if avg_row_size >= CJ_MIN_AVG_ROW_SIZE && overlap_ratio >= CJ_MIN_OVERLAP_RATIO {
        "cj"
    } else if fast_speedjack_runs >= MIN_SPEEDJACK_RUNS
        && fast_speedjack_note_ratio >= MIN_SPEEDJACK_NOTE_RATIO
        && avg_row_size < 1.90
    {
        "speedjack"
    } else if off_grid_ratio >= DUMP_MIN_OFF_GRID_RATIO && p90_nps >= DUMP_MIN_P90_NPS {
        "dump"
    } else if triplet_ratio >= TECH_MIN_TRIPLET_RATIO
        || (snap_switch_ratio >= TECH_MIN_SNAP_SWITCH_RATIO && mask_entropy >= TECH_MIN_MASK_ENTROPY)
    {
        "tech"
    } else if is_stamina_trap {
        "stamina"
    } else if light_row_ratio >= SPEED_MIN_LIGHT_ROW_RATIO
        && effective_quarter_bpm >= SPEED_BPM_THRESHOLD
        && !is_stamina_trap
    {
        "speed"
    } else if avg_row_size >= HS_MIN_AVG_ROW_SIZE {
        "hs"
    } else if avg_row_size >= JS_MIN_AVG_ROW_SIZE {
        "js"
    } else {
        "stream"
    }
    .to_string();

    // 40-point density profile for UI wave preview
    const BUCKETS: usize = 40;
    let span_ms = (last_end_time - first_start_time).max(1000.0);
    let bucket_ms = span_ms / BUCKETS as f64;
    let mut bucket_counts = vec![0usize; BUCKETS];
    for n in &notes {
        let idx = (((n.time_ms - first_start_time) / bucket_ms).floor() as usize).min(BUCKETS - 1);
        bucket_counts[idx] += 1;
    }
    let bucket_sec = (bucket_ms / 1000.0).max(0.25);
    let density_profile: Vec<f64> = bucket_counts
        .iter()
        .map(|&c| round1(c as f64 / bucket_sec))
        .collect();

    let avg_nps = total_notes as f64 / (span_ms / 1000.0);
    let chordjack_score = ((overlap_ratio * 65.0 + (avg_row_size - 1.0).max(0.0) * 28.0)
        * if avg_row_size >= 1.8 { 1.0 } else { 0.45 })
    .clamp(0.0, 100.0);
    let speedjack_score = ((speedjack_note_ratio + minijack_ratio) * 165.0).clamp(0.0, 100.0);
    let stream_score = ((effective_quarter_bpm / 2.6).min(75.0)
        + ((p90_nps - 10.0).max(0.0) * 1.5)
        - (ln_percent - 25.0).max(0.0) * 0.65)
        .clamp(0.0, 100.0);
    let tech_score = (triplet_ratio * 120.0
        + snap_switch_ratio * 90.0
        + ln_percent * 0.55
        + off_grid_ratio * 45.0)
        .clamp(0.0, 100.0);
    let stamina_score = (active_drain_ratio * 55.0 + (drain_sec / 3.0).min(45.0)).clamp(0.0, 100.0);

    let style_label = dominant_style_to_legacy_label(&dominant_style, is_stamina_trap).to_string();

    Ok(ParsedManiaMetrics {
        key_count: 4,
        beatmap_id,
        beatmapset_id,
        title,
        artist,
        version,
        creator,
        total_notes,
        ln_count,
        ln_ratio: round3(ln_ratio),
        ln_band,
        ln_percent: round1(ln_percent),
        drain_sec: round1(drain_sec),
        bpm_mode: round1(bpm_mode),
        bpm_max: round1(bpm_max),
        sv_change_count,
        sv_multiplier_std: round3(sv_multiplier_std),
        has_bpm_gimmick,
        p50_nps: round1(p50_nps),
        p90_nps: round1(p90_nps),
        max_nps: round1(max_nps),
        active_drain_sec: round1(active_drain_sec),
        active_drain_ratio: round3(active_drain_ratio),
        max_cont_sec: round1(max_cont_sec),
        half_split_ratio: round3(half_split_ratio),
        is_stamina_trap,
        dominant_style,
        style_tags,
        is_vibro_base,
        off_grid_ratio: round3(off_grid_ratio),
        triplet_ratio: round3(triplet_ratio),
        snap_switch_ratio: round3(snap_switch_ratio),
        mask_entropy: round3(mask_entropy),
        speedjack_runs,
        speedjack_note_ratio: round3(speedjack_note_ratio),
        minijack_ratio: round3(minijack_ratio),
        effective_quarter_bpm: round1(effective_quarter_bpm),
        avg_row_size: round3(avg_row_size),
        head_times_by_col,
        avg_nps: round1(avg_nps),
        peak_nps: round1(max_nps.max(avg_nps)),
        chordjack_score: round1(chordjack_score),
        speedjack_score: round1(speedjack_score),
        stream_score: round1(stream_score),
        tech_score: round1(tech_score),
        stamina_score: round1(stamina_score),
        style_label,
        density_profile,
        estimated_bpm: round1(bpm_mode),
    })
}

#[allow(dead_code)]
#[derive(Debug, Clone, Copy)]
pub struct DeepManiaFeatures {
    pub od: f64,
    pub w_300: f64,
    pub p10_dt_col_ms: f64,
    pub p10_dt_row_ms: f64,
    pub overlap_idx: f64,
    pub total_notes: usize,
    pub ln_count: usize,
    pub ln_count_ratio: f64,
    pub ln_time_ratio: f64,
    pub short_ln_ratio_100ms: f64,
    pub ln_dur_p10_ms: f64,
    pub hybrid_overlap_ratio: f64,
    pub release_on_press_ratio: f64,
    pub stop_sv_share: f64,
    pub sv_changes_per_min: f64,
    pub sv_ratio: f64,
    pub p90_nps: f64,
    pub max_nps: f64,
    pub peak_ratio: f64,
    pub active_drain_s: f64,
    pub max_cont_s: f64,
    pub drain_s: f64,
}

#[derive(Debug, Clone, Copy)]
struct DeepManiaBase {
    od: f64,
    p10_dt_col_base_ms: f64,
    p10_dt_row_base_ms: f64,
    total_notes: usize,
    ln_count: usize,
    ln_count_ratio: f64,
    ln_time_ratio: f64,
    ln_dur_p10_base_ms: f64,
    short_ln_ratio_by_rate: [f64; 3], // [75, 100, 150]
    hybrid_overlap_ratio: f64,
    release_on_press_by_rate: [f64; 3], // [75, 100, 150]
    stop_sv_share: f64,
    sv_change_count: usize,
    sv_ratio: f64,
    p90_nps_base: f64,
    max_nps_base: f64,
    active_drain_base_s: f64,
    max_cont_base_s: f64,
    drain_base_s: f64,
}

impl DeepManiaBase {
    fn rate_slot(rate_pct: i32) -> usize {
        if rate_pct <= 85 {
            0
        } else if rate_pct >= 125 {
            2
        } else {
            1
        }
    }

    fn at_rate(&self, rate_pct: i32) -> DeepManiaFeatures {
        let rate = (rate_pct.max(25) as f64) / 100.0;
        let slot = Self::rate_slot(rate_pct);
        let w_300 = (64.0 - 3.0 * self.od).max(1.0);
        let p10_dt_col_ms = if self.p10_dt_col_base_ms > 0.0 {
            self.p10_dt_col_base_ms / rate
        } else {
            0.0
        };
        let p10_dt_row_ms = if self.p10_dt_row_base_ms > 0.0 {
            self.p10_dt_row_base_ms / rate
        } else {
            0.0
        };
        let overlap_idx = if p10_dt_row_ms > 0.0 {
            (2.0 * w_300) / p10_dt_row_ms
        } else {
            0.0
        };
        let ln_dur_p10_ms = if self.ln_dur_p10_base_ms > 0.0 {
            self.ln_dur_p10_base_ms / rate
        } else {
            0.0
        };
        let p90_nps = self.p90_nps_base * rate;
        let max_nps = self.max_nps_base * rate;
        let peak_ratio = if p90_nps > 0.0 {
            max_nps / p90_nps.max(1.0)
        } else {
            1.0
        };
        let drain_s = self.drain_base_s / rate;
        let active_drain_s = self.active_drain_base_s / rate;
        let max_cont_s = self.max_cont_base_s / rate;
        let sv_changes_per_min = if drain_s > 1.0 {
            (self.sv_change_count as f64) / (drain_s / 60.0)
        } else {
            0.0
        };
        DeepManiaFeatures {
            od: self.od,
            w_300,
            p10_dt_col_ms,
            p10_dt_row_ms,
            overlap_idx,
            total_notes: self.total_notes,
            ln_count: self.ln_count,
            ln_count_ratio: self.ln_count_ratio,
            ln_time_ratio: self.ln_time_ratio,
            short_ln_ratio_100ms: self.short_ln_ratio_by_rate[slot],
            ln_dur_p10_ms,
            hybrid_overlap_ratio: self.hybrid_overlap_ratio,
            release_on_press_ratio: self.release_on_press_by_rate[slot],
            stop_sv_share: self.stop_sv_share,
            sv_changes_per_min,
            sv_ratio: self.sv_ratio,
            p90_nps,
            max_nps,
            peak_ratio,
            active_drain_s,
            max_cont_s,
            drain_s,
        }
    }
}

fn parse_deep_features_base(content: &str) -> Option<DeepManiaBase> {
    let content = content.trim_start_matches('\u{feff}');
    let mut section = String::new();
    let mut mode: Option<i32> = None;
    let mut circle_size: Option<f64> = None;
    let mut od: f64 = 5.0;
    let mut notes: Vec<HitNote> = Vec::with_capacity(1024);
    let mut timing_points: Vec<TimingPoint> = Vec::new();

    for raw_line in content.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with("//") {
            continue;
        }
        if line.starts_with('[') && line.ends_with(']') {
            section = line[1..line.len() - 1].trim().to_string();
            continue;
        }
        match section.as_str() {
            "General" => {
                if let Some((k, v)) = line.split_once(':') {
                    if k.trim() == "Mode" {
                        mode = v.trim().parse::<i32>().ok();
                    }
                }
            }
            "Difficulty" => {
                if let Some((k, v)) = line.split_once(':') {
                    match k.trim() {
                        "CircleSize" => circle_size = v.trim().parse::<f64>().ok(),
                        "OverallDifficulty" => {
                            if let Ok(val) = v.trim().parse::<f64>() {
                                if val.is_finite() {
                                    od = val.clamp(0.0, 10.0);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
            "TimingPoints" => {
                let parts: Vec<&str> = line.split(',').collect();
                if parts.len() >= 2 {
                    let Ok(time_ms) = parts[0].trim().parse::<f64>() else { continue };
                    let Ok(beat_length) = parts[1].trim().parse::<f64>() else { continue };
                    if !time_ms.is_finite() || !beat_length.is_finite() {
                        continue;
                    }
                    let uninherited = if parts.len() >= 7 {
                        match parts[6].trim().parse::<i32>() {
                            Ok(flag) => flag == 1,
                            Err(_) => beat_length > 0.0,
                        }
                    } else {
                        beat_length > 0.0
                    };
                    timing_points.push(TimingPoint {
                        time_ms,
                        beat_length,
                        uninherited,
                    });
                }
            }
            "HitObjects" => {
                let parts: Vec<&str> = line.split(',').collect();
                if parts.len() < 4 {
                    continue;
                }
                let Ok(x) = parts[0].trim().parse::<f64>() else { continue };
                let Ok(time_ms) = parts[2].trim().parse::<f64>() else { continue };
                let Ok(obj_type) = parts[3].trim().parse::<u32>() else { continue };
                if !x.is_finite() || !time_ms.is_finite() {
                    continue;
                }
                let col = ((x * 4.0 / 512.0).floor() as i32).clamp(0, 3) as usize;
                let has_ln_flag = (obj_type & 128) != 0;
                let end_ms = if has_ln_flag {
                    parts
                        .get(5)
                        .and_then(|s| s.split(':').next())
                        .and_then(|v| v.trim().parse::<f64>().ok())
                        .filter(|v| v.is_finite())
                        .unwrap_or(time_ms)
                        .max(time_ms)
                } else {
                    time_ms
                };
                let is_ln = has_ln_flag && end_ms > time_ms;
                notes.push(HitNote {
                    time_ms,
                    end_ms,
                    col,
                    is_ln,
                });
            }
            _ => {}
        }
    }

    if mode.unwrap_or(0) != 3 {
        return None;
    }
    let cs = circle_size?;
    if !cs.is_finite() || (cs - 4.0).abs() >= 1e-3 || notes.len() < 2 {
        return None;
    }

    notes.sort_by(|a, b| a.time_ms.total_cmp(&b.time_ms).then_with(|| a.col.cmp(&b.col)));
    let total_notes = notes.len();
    let first_start = notes[0].time_ms;
    let last_start = notes[total_notes - 1].time_ms;
    let last_end = notes
        .iter()
        .map(|n| n.end_ms.max(n.time_ms))
        .fold(first_start, f64::max);
    let drain_base_s = (last_end - first_start).max(0.0) / 1000.0;

    let mut heads_by_col: [Vec<f64>; 4] = [Vec::new(), Vec::new(), Vec::new(), Vec::new()];
    let mut row_anchors: Vec<f64> = Vec::with_capacity(total_notes);
    let mut ln_durs: Vec<f64> = Vec::new();
    let mut ln_tails: Vec<(usize, f64)> = Vec::new();
    let mut sum_ln_dur_s = 0.0_f64;

    for n in &notes {
        heads_by_col[n.col].push(n.time_ms);
        if let Some(&last_r) = row_anchors.last() {
            if n.time_ms - last_r > ROW_GROUP_TOLERANCE_MS {
                row_anchors.push(n.time_ms);
            }
        } else {
            row_anchors.push(n.time_ms);
        }
        if n.is_ln {
            let dur = n.end_ms - n.time_ms;
            if dur > 0.0 {
                ln_durs.push(dur);
                sum_ln_dur_s += dur / 1000.0;
                ln_tails.push((n.col, n.end_ms));
            }
        }
    }

    let mut dt_cols: Vec<f64> = Vec::new();
    for col_t in &heads_by_col {
        for w in col_t.windows(2) {
            let dt = w[1] - w[0];
            if dt >= MIN_JACK_DT_FILTER_MS && dt.is_finite() {
                dt_cols.push(dt);
            }
        }
    }
    dt_cols.sort_by(|a, b| a.total_cmp(b));
    let p10_dt_col_base_ms = percentile_sorted(&dt_cols, 0.10);

    let mut dt_rows: Vec<f64> = Vec::new();
    for w in row_anchors.windows(2) {
        let dt = w[1] - w[0];
        if dt > 0.0 && dt.is_finite() {
            dt_rows.push(dt);
        }
    }
    dt_rows.sort_by(|a, b| a.total_cmp(b));
    let p10_dt_row_base_ms = percentile_sorted(&dt_rows, 0.10);

    // Hybrid overlap: % of rice notes falling inside an active LN in another column
    let mut active_ln_end: [f64; 4] = [f64::NEG_INFINITY; 4];
    let mut rice_count = 0usize;
    let mut rice_in_ln = 0usize;
    let mut i = 0usize;
    while i < total_notes {
        let t_row = notes[i].time_ms;
        let mut j = i;
        while j < total_notes && (notes[j].time_ms - t_row).abs() <= ROW_GROUP_TOLERANCE_MS {
            if notes[j].is_ln {
                let c = notes[j].col;
                active_ln_end[c] = active_ln_end[c].max(notes[j].end_ms);
            }
            j += 1;
        }
        for k in i..j {
            if !notes[k].is_ln {
                rice_count += 1;
                let nc = notes[k].col;
                let nt = notes[k].time_ms;
                let overlapped = (0..4).any(|c| c != nc && active_ln_end[c] > nt);
                if overlapped {
                    rice_in_ln += 1;
                }
            }
        }
        i = j;
    }
    let hybrid_overlap_ratio = if rice_count > 0 {
        rice_in_ln as f64 / rice_count as f64
    } else {
        0.0
    };

    let ln_count = ln_durs.len();
    let ln_count_ratio = ln_count as f64 / total_notes.max(1) as f64;
    ln_durs.sort_by(|a, b| a.total_cmp(b));
    let ln_dur_p10_base_ms = percentile_sorted(&ln_durs, 0.10);

    let rates = [0.75_f64, 1.0_f64, 1.5_f64];
    let mut short_ln_ratio_by_rate = [0.0_f64; 3];
    let mut release_on_press_by_rate = [0.0_f64; 3];
    if ln_count > 0 {
        for (slot, &r) in rates.iter().enumerate() {
            let short_thresh = 100.0 * r;
            let short_cnt = ln_durs.iter().filter(|&&d| d > 0.0 && d < short_thresh).count();
            short_ln_ratio_by_rate[slot] = short_cnt as f64 / ln_count as f64;

            let tol = 15.0 * r;
            let mut rop_cnt = 0usize;
            for &(tc, te) in &ln_tails {
                let lo = te - tol;
                let hi = te + tol;
                let hit = (0..4).any(|c| {
                    if c == tc {
                        return false;
                    }
                    let ht = &heads_by_col[c];
                    let idx = ht.partition_point(|&x| x < lo);
                    idx < ht.len() && ht[idx] <= hi
                });
                if hit {
                    rop_cnt += 1;
                }
            }
            release_on_press_by_rate[slot] = rop_cnt as f64 / ln_count as f64;
        }
    }

    let span_heads_ms = (last_start - first_start).max(0.0);
    let num_win = (span_heads_ms / WINDOW_MS).ceil().max(1.0) as usize;
    let mut win_counts = vec![0usize; num_win];
    for n in &notes {
        let idx = (((n.time_ms - first_start) / WINDOW_MS).floor() as usize).min(num_win - 1);
        win_counts[idx] += 1;
    }
    let mut win_nps: Vec<f64> = win_counts.iter().map(|&c| (c as f64) * 2.0).collect();
    win_nps.sort_by(|a, b| a.total_cmp(b));
    let p90_nps_base = percentile_sorted(&win_nps, 0.90);
    let max_nps_base = win_nps.last().copied().unwrap_or(0.0);
    let active_thr = ACTIVE_DRAIN_P90_FACTOR * p90_nps_base;
    let active_drain_base_s = win_nps
        .iter()
        .filter(|&&nps| nps >= active_thr && nps > 0.0)
        .count() as f64
        * 0.5;
    let ln_time_ratio = sum_ln_dur_s / (4.0 * active_drain_base_s.max(1.0));

    let mut max_cont_ms = 0.0_f64;
    let mut cont_start = notes[0].time_ms;
    for w in notes.windows(2) {
        if w[1].time_ms - w[0].time_ms >= CONT_GAP_BREAK_MS {
            max_cont_ms = max_cont_ms.max(w[0].time_ms - cont_start);
            cont_start = w[1].time_ms;
        }
    }
    max_cont_ms = max_cont_ms.max(last_start - cont_start);
    let max_cont_base_s = max_cont_ms / 1000.0;

    timing_points.sort_by(|a, b| {
        a.time_ms
            .total_cmp(&b.time_ms)
            .then_with(|| b.uninherited.cmp(&a.uninherited))
    });
    let mut sv_events: Vec<(f64, f64)> = Vec::new();
    let mut sv_values: Vec<f64> = Vec::new();
    let mut prev_sv = 1.0_f64;
    for tp in &timing_points {
        if tp.uninherited {
            prev_sv = 1.0;
            sv_events.push((tp.time_ms, 1.0));
        } else if tp.beat_length < 0.0 {
            let sv = (-100.0 / tp.beat_length).clamp(SV_MIN_CLAMP, SV_MAX_CLAMP);
            if (sv - prev_sv).abs() >= SV_DEDUP_EPS {
                sv_values.push(sv);
                prev_sv = sv;
            }
            sv_events.push((tp.time_ms, sv));
        }
    }
    let sv_change_count = sv_values.len();
    let mut stop_ms = 0.0_f64;
    let total_pf_ms = (last_end - first_start).max(1.0);
    if !sv_events.is_empty() {
        for idx in 0..sv_events.len() {
            let (ts, sv) = sv_events[idx];
            let te = if idx + 1 < sv_events.len() {
                sv_events[idx + 1].0
            } else {
                last_end
            };
            let s0 = ts.max(first_start);
            let s1 = te.min(last_end);
            if s1 > s0 && sv < 0.2 {
                stop_ms += s1 - s0;
            }
        }
    }
    let stop_sv_share = (stop_ms / total_pf_ms).clamp(0.0, 1.0);
    let sv_ratio = if sv_values.len() >= 2 {
        sv_values.sort_by(|a, b| a.total_cmp(b));
        let p05 = percentile_sorted(&sv_values, 0.05).max(0.05);
        let p95 = percentile_sorted(&sv_values, 0.95);
        p95 / p05
    } else {
        1.0
    };

    Some(DeepManiaBase {
        od,
        p10_dt_col_base_ms,
        p10_dt_row_base_ms,
        total_notes,
        ln_count,
        ln_count_ratio,
        ln_time_ratio,
        ln_dur_p10_base_ms,
        short_ln_ratio_by_rate,
        hybrid_overlap_ratio,
        release_on_press_by_rate,
        stop_sv_share,
        sv_change_count,
        sv_ratio,
        p90_nps_base,
        max_nps_base,
        active_drain_base_s,
        max_cont_base_s,
        drain_base_s,
    })
}

pub fn resolve_osu_file_path(
    beatmap_id: i64,
    osu_file_path: &str,
    osu_cache_dir: Option<&std::path::Path>,
) -> Option<String> {
    if !osu_file_path.is_empty() && std::path::Path::new(osu_file_path).is_file() {
        return Some(osu_file_path.to_string());
    }
    if beatmap_id > 0 {
        if let Some(dir) = osu_cache_dir {
            let cand = dir.join(format!("{beatmap_id}.osu"));
            if cand.is_file() {
                return Some(cand.to_string_lossy().to_string());
            }
        }
    }
    None
}

pub fn get_deep_mania_features(
    beatmap_id: i64,
    osu_file_path: &str,
    osu_cache_dir: Option<&std::path::Path>,
    rate_pct: i32,
) -> Option<DeepManiaFeatures> {
    static CACHE: std::sync::OnceLock<std::sync::Mutex<HashMap<String, Option<DeepManiaBase>>>> =
        std::sync::OnceLock::new();
    let path = resolve_osu_file_path(beatmap_id, osu_file_path, osu_cache_dir)?;
    let cache = CACHE.get_or_init(|| std::sync::Mutex::new(HashMap::new()));
    if let Ok(guard) = cache.lock() {
        if let Some(entry) = guard.get(&path) {
            return entry.as_ref().map(|b| b.at_rate(rate_pct));
        }
    }
    let bytes = std::fs::read(&path).ok()?;
    let content = String::from_utf8_lossy(&bytes);
    let parsed = parse_deep_features_base(&content);
    if let Ok(mut guard) = cache.lock() {
        if guard.len() > 20_000 {
            guard.clear();
        }
        guard.insert(path, parsed);
    }
    parsed.map(|b| b.at_rate(rate_pct))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header_4k(tp: &str) -> String {
        format!(
            "osu file format v14\n[General]\nMode: 3\n[Metadata]\nBeatmapID: 12345\nBeatmapSetID: 6789\n[Difficulty]\nCircleSize:4\n[TimingPoints]\n{tp}\n[HitObjects]\n"
        )
    }

    #[test]
    fn classifies_stamina_trap_gone_vs_slow_and_js_vs_tech() {
        let xs = [64, 192, 320, 448];

        // 1. Long 165 BPM 1/4 stream/JS stamina trap (~3:33, >=10.5 p90 NPS, >=150s, active drain >=100s)
        // 165 BPM 1/4 -> beat_length = 363.636 ms, 1/4 = 90.909 ms -> 11.0 NPS (with light JS > 12 NPS)
        let mut gone = header_4k("1000,363.636363,4,2,0,50,1,0");
        let step_ms = 363.636363 / 4.0;
        let mut t = 1000.0_f64;
        for i in 0..2350 {
            let tm = t.round() as i64;
            let c1 = xs[i % 4];
            gone.push_str(&format!("{c1},192,{tm},1,0,0:0:0:0:\n"));
            if i % 4 == 0 {
                let c2 = xs[(i + 2) % 4];
                gone.push_str(&format!("{c2},192,{tm},1,0,0:0:0:0:\n"));
            }
            t += step_ms;
        }
        let m_gone = parse_osu_4k(&gone).expect("gone-like stamina");
        assert!(m_gone.is_stamina_trap, "expected is_stamina_trap=true, got {m_gone:?}");
        assert!(m_gone.style_tags.contains(&"stamina".to_string()));
        assert_eq!(m_gone.dominant_style, "stamina");
        assert_ne!(m_gone.dominant_style, "tech");

        // 2. Slow 3:30 map (< 10.5 p90 NPS) -> is_stamina_trap = false
        let mut slow = header_4k("1000,500.0,4,2,0,50,1,0");
        for i in 0..840 {
            let tm = 1000 + i * 250; // 4 NPS for 210s (3:30)
            let x = xs[i % 4];
            slow.push_str(&format!("{x},192,{tm},1,0,0:0:0:0:\n"));
        }
        let m_slow = parse_osu_4k(&slow).expect("slow 3:30");
        assert!(!m_slow.is_stamina_trap);
        assert!(!m_slow.style_tags.contains(&"stamina".to_string()));

        // 3. Dense 1/4 JS (all Binary 1/4, avg_row_size ~ 1.67, ~150 BPM so < 175 speed threshold) -> js, not tech
        let mut dense_js = header_4k("1000,400.0,4,2,0,50,1,0");
        for i in 0..240 {
            let tm = 1000 + i * 100; // exact 1/4 of 150 BPM
            let c1 = xs[i % 4];
            dense_js.push_str(&format!("{c1},192,{tm},1,0,0:0:0:0:\n"));
            if i % 3 != 0 {
                let c2 = xs[(i + 2) % 4];
                dense_js.push_str(&format!("{c2},192,{tm},1,0,0:0:0:0:\n"));
            }
        }
        let m_js = parse_osu_4k(&dense_js).expect("dense 1/4 js");
        assert_eq!(m_js.dominant_style, "js", "got {:?}", m_js.dominant_style);
        assert_ne!(m_js.dominant_style, "tech");
    }

    #[test]
    fn classifies_speedjack_cj_minijack_and_195bpm_half_beat() {
        let xs = [64, 192, 320, 448];

        // 1. Chord speedjack (>= 3 runs of >= 4 hits <= 140 ms AND >= 12% notes in runs) -> speedjack
        let mut csj = header_4k("1000,400.0,4,2,0,50,1,0");
        let mut t = 1000;
        for block in 0..6 {
            let col = xs[block % 4];
            let other = xs[(block + 2) % 4];
            // 5-hit chorded speedjack run at 100 ms (not 10-hit vibro)
            for k in 0..5 {
                let tm = t + k * 100;
                csj.push_str(&format!("{col},192,{tm},1,0,0:0:0:0:\n"));
                if k % 2 == 0 {
                    csj.push_str(&format!("{other},192,{tm},1,0,0:0:0:0:\n"));
                }
            }
            t += 700;
            // Filler alternating stream (non-jack)
            for k in 0..4 {
                let tm = t + k * 150;
                let fc = xs[(block + k + 1) % 4];
                csj.push_str(&format!("{fc},192,{tm},1,0,0:0:0:0:\n"));
            }
            t += 700;
        }
        let m_csj = parse_osu_4k(&csj).expect("chord speedjack");
        assert!(m_csj.speedjack_runs >= MIN_SPEEDJACK_RUNS);
        assert!(m_csj.speedjack_note_ratio >= MIN_SPEEDJACK_NOTE_RATIO);
        assert_eq!(m_csj.dominant_style, "speedjack");

        // 2. Dense CJ with 3 short 4-hit anchors (< 12% of total notes) -> cj
        let mut cj = header_4k("1000,400.0,4,2,0,50,1,0");
        // 3 short 4-hit anchors = 12 notes (plus partner notes), surrounded by many 200ms 2-note chordjacks (>140ms)
        let mut tm = 1000;
        for a in 0..3 {
            let col = xs[a % 4];
            for _ in 0..4 {
                cj.push_str(&format!("{col},192,{tm},1,0,0:0:0:0:\n"));
                tm += 120;
            }
            tm += 200;
        }
        for i in 0..120 {
            let c1 = xs[i % 2];
            let c2 = xs[(i % 2) + 1];
            cj.push_str(&format!("{c1},192,{tm},1,0,0:0:0:0:\n{c2},192,{tm},1,0,0:0:0:0:\n"));
            if i % 4 == 0 {
                let c3 = xs[3];
                cj.push_str(&format!("{c3},192,{tm},1,0,0:0:0:0:\n"));
            }
            tm += 180; // > 140ms, overlaps on col 1 (192) -> CJ without inflating speedjack
        }
        let m_cj = parse_osu_4k(&cj).expect("dense cj with 3 short anchors");
        assert!(m_cj.speedjack_note_ratio < MIN_SPEEDJACK_NOTE_RATIO);
        assert_eq!(m_cj.dominant_style, "cj");

        // 3. Slow double-tap (> 140 ms) does NOT inflate minijack_ratio
        let mut slow_dt = header_4k("1000,400.0,4,2,0,50,1,0");
        for i in 0..40 {
            let x = xs[(i / 2) % 4];
            let tt = 1000 + i * 160; // 160 ms > 140 ms
            slow_dt.push_str(&format!("{x},192,{tt},1,0,0:0:0:0:\n"));
        }
        let m_slow_dt = parse_osu_4k(&slow_dt).expect("slow double tap");
        assert_eq!(m_slow_dt.minijack_ratio, 0.0);
        assert!(!m_slow_dt.style_tags.contains(&"minijack".to_string()));

        // 4. Calm 195 BPM in 1/2 (beat_length = 307.69 ms, 1/2 = 153.85 ms -> effective 1/4 BPM = 97.5 < 175) -> NOT speed
        let mut calm_195 = header_4k("1000,307.6923,4,2,0,50,1,0");
        for i in 0..100 {
            let tt = 1000.0 + i as f64 * 153.846;
            let x = xs[i % 4];
            calm_195.push_str(&format!("{x},192,{:.0},1,0,0:0:0:0:\n", tt));
        }
        let m_calm = parse_osu_4k(&calm_195).expect("calm 195 1/2");
        assert!(m_calm.effective_quarter_bpm < SPEED_BPM_THRESHOLD);
        assert_ne!(m_calm.dominant_style, "speed");
    }

    #[test]
    fn handles_edge_cases_timing_sv_reset_and_row_anchor() {
        // 1. Empty file & missing Mode & non-4K -> Err without panic
        assert!(parse_osu_4k("").is_err());
        assert!(parse_osu_4k("[Difficulty]\nCircleSize:4\n[HitObjects]\n64,192,1000,1\n192,192,1100,1\n").is_err());
        assert!(parse_osu_4k("[General]\nMode:3\n[Difficulty]\nCircleSize:7\n[HitObjects]\n64,192,1000,1\n192,192,1100,1\n").is_err());

        // 2. beat_length <= 0 -> safe, sets has_bpm_gimmick without panic or NaN/Inf
        let bad_bl = header_4k("1000,-100,4,2,0,50,1,0\n1000,0,4,2,0,50,1,0")
            + "64,192,1000,1,0,0:0:0:0:\n192,192,1200,1,0,0:0:0:0:\n";
        let m_bad = parse_osu_4k(&bad_bl).expect("beat_length <= 0 safe");
        assert!(m_bad.has_bpm_gimmick);
        assert!(m_bad.bpm_mode.is_finite() && m_bad.bpm_mode > 0.0);

        // 3. 1 ms > 300 BPM spike + intro/outro BPM points do NOT corrupt bpm_mode / has_bpm_gimmick
        let mut spike = String::from(
            "osu file format v14\n[General]\nMode: 3\n[Difficulty]\nCircleSize:4\n[TimingPoints]\n\
             -2000,100,4,2,0,50,1,0\n\
             1000,333.3333,4,2,0,50,1,0\n\
             5000,150.0,4,2,0,50,1,0\n\
             5001,333.3333,4,2,0,50,1,0\n\
             30000,120.0,4,2,0,50,1,0\n\
             [HitObjects]\n",
        );
        for i in 0..80 {
            let tm = 1000 + i * 250; // 1000..20750 (outro at 30000 is outside [1000, 20750])
            spike.push_str(&format!("{},192,{tm},1,0,0:0:0:0:\n", [64, 192, 320, 448][i % 4]));
        }
        let m_spike = parse_osu_4k(&spike).expect("1ms spike + intro/outro");
        assert!((m_spike.bpm_mode - 180.0).abs() < 0.5, "bpm_mode={}", m_spike.bpm_mode);
        assert!(!m_spike.has_bpm_gimmick);

        // 4. SV reset + prev_sv reset on red line + kiai dedup
        let sv_reset = String::from(
            "osu file format v14\n[General]\nMode: 3\n[Difficulty]\nCircleSize:4\n[TimingPoints]\n\
             1000,333.3333,4,2,0,50,1,0\n\
             1000,-200,4,2,0,50,0,0\n\
             2000,-200,4,2,0,50,0,1\n\
             3000,333.3333,4,2,0,50,1,0\n\
             4000,-200,4,2,0,50,0,0\n\
             [HitObjects]\n\
             64,192,1000,1,0,0:0:0:0:\n\
             192,192,4500,1,0,0:0:0:0:\n",
        );
        let m_sv = parse_osu_4k(&sv_reset).expect("sv reset");
        // At 1000: green -200 => sv=0.5 (counted, prev=1.0->0.5). At 2000: kiai -200 => sv=0.5 (deduped).
        // At 3000: red resets sv & prev_sv to 1.0. At 4000: green -200 => sv=0.5 != 1.0 (counted!).
        assert_eq!(m_sv.sv_change_count, 2);

        // 5. Row anchor without chaining: 1000, 1001.5, 1003.0 -> 1001.5 joins 1000 (diff 1.5<=2), 1003.0 starts new row (diff from anchor 1000 is 3.0 > 2.0)
        let row_test = header_4k("1000,400,4,2,0,50,1,0")
            + "320,192,1003,1,0,0:0:0:0:\n64,192,1000,1,0,0:0:0:0:\n192,192,1001.5,1,0,0:0:0:0:\n";
        let m_row = parse_osu_4k(&row_test).expect("row anchor test");
        assert_eq!(m_row.total_notes, 3);
        // 2 rows (size 2 and size 1) => avg_row_size = 1.5
        assert!((m_row.avg_row_size - 1.5).abs() < 0.01, "avg_row_size={}", m_row.avg_row_size);

        // 6. Vibro 10 hits (9 dt <= 95ms, low std)
        let mut vib = header_4k("1000,400,4,2,0,50,1,0");
        for i in 0..10 {
            vib.push_str(&format!("64,192,{},1,0,0:0:0:0:\n", 1000 + i * 75));
        }
        let m_vib = parse_osu_4k(&vib).expect("vibro");
        assert!(m_vib.is_vibro_base);
        assert!(!detect_vibro_at_rate(&m_vib.head_times_by_col, 75)); // 75 / 0.75 = 100ms > 95ms
    }
}
