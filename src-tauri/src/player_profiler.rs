use crate::db::{
    BeatmapRateMetricsRecord, BeatmapRecord, CachedMapAnalysis, Database, PlayerScoreRecord,
    SkillProfileRecord,
};
use crate::hash_utils::{md5_hex, resolve_local_beatmap_id, sha256_hex};
use crate::osu_api::{ApiScore, OsuClient};
use crate::osu_parser::{detect_vibro_at_rate, parse_osu_4k};
use rosu_pp::any::hitresult_generator::Fast;
use rosu_pp::any::DifficultyAttributes;
use rosu_pp::mania::ManiaDifficultyAttributes;
use rosu_pp::model::beatmap::Beatmap;
use rosu_pp::{Difficulty, Performance};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::Arc;

pub const SKILL_STYLES: [&str; 12] = [
    "stream",
    "js",
    "hs",
    "tech",
    "cj",
    "speedjack",
    "speed",
    "ln",
    "hybrid",
    "sv",
    "dump",
    "stamina",
];

pub const RECENT_WINDOW_DAYS: i64 = 90;
pub const SECONDS_PER_DAY: i64 = 86_400;
pub const MIN_RECENT_STYLE_SAMPLES: usize = 5;
pub const TOP_STYLE_SAMPLES: usize = 8;
pub const MIN_STYLE_ACC_305: f64 = 96.0;
pub const MAX_STYLE_MISSES_PER_1K: f64 = 20.0;
pub const WARMUP_SR_GATE_FACTOR: f64 = 0.80;
pub const ESTIMATED_STYLE_FALLBACK_FACTOR: f64 = 0.85;
pub const TOP100_WEIGHT_DECAY: f64 = 0.95;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Top100PpSummary {
    pub top1_pp: f64,
    pub weighted_pp_sum: f64,
    pub top100_count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerSkillSummary {
    pub global_comfort: f64,
    pub global_comfort_bpm: f64,
    pub top1_pp: f64,
    pub weighted_pp_sum: f64,
    pub profiles: Vec<SkillProfileRecord>,
}

pub fn compute_acc_305(
    n320: i64,
    n300: i64,
    n200: i64,
    n100: i64,
    n50: i64,
    n_miss: i64,
) -> f64 {
    let total = n320 + n300 + n200 + n100 + n50 + n_miss;
    if total <= 0 {
        return 0.0;
    }
    let num = 305.0 * n320 as f64
        + 300.0 * n300 as f64
        + 200.0 * n200 as f64
        + 100.0 * n100 as f64
        + 50.0 * n50 as f64;
    (num / (305.0 * total as f64)) * 100.0
}

pub fn compute_acc_320(
    n320: i64,
    n300: i64,
    n200: i64,
    n100: i64,
    n50: i64,
    n_miss: i64,
) -> f64 {
    let total = n320 + n300 + n200 + n100 + n50 + n_miss;
    if total <= 0 {
        return 0.0;
    }
    let num = 320.0 * n320 as f64
        + 300.0 * n300 as f64
        + 200.0 * n200 as f64
        + 100.0 * n100 as f64
        + 50.0 * n50 as f64;
    (num / (320.0 * total as f64)) * 100.0
}

pub fn compute_misses_per_1k(
    n320: i64,
    n300: i64,
    n200: i64,
    n100: i64,
    n50: i64,
    n_miss: i64,
) -> f64 {
    let total = n320 + n300 + n200 + n100 + n50 + n_miss;
    if total <= 0 {
        return 0.0;
    }
    (n_miss as f64 / total as f64) * 1000.0
}

pub fn api_score_to_record(s: &ApiScore, is_top100: bool) -> PlayerScoreRecord {
    let acc_305 = compute_acc_305(s.n320, s.n300, s.n200, s.n100, s.n50, s.n_miss);
    let acc_320 = compute_acc_320(s.n320, s.n300, s.n200, s.n100, s.n50, s.n_miss);
    PlayerScoreRecord {
        score_id: s.score_id,
        beatmap_id: s.beatmap_id,
        is_lazer: s.is_lazer,
        passed: s.passed,
        mods_json: s.mods_json.clone(),
        rate_pct: s.rate_pct,
        n320: s.n320,
        n300: s.n300,
        n200: s.n200,
        n100: s.n100,
        n50: s.n50,
        n_miss: s.n_miss,
        acc_305,
        acc_320,
        pp_official: s.pp,
        played_at: s.played_at,
        is_top100,
    }
}

pub const MOD_NONE: u32 = 0;
pub const MOD_DT: u32 = 64;
pub const MOD_HT: u32 = 256;

pub fn mods_for_rate_pct(rate_pct: i32) -> u32 {
    if rate_pct < 100 {
        MOD_HT
    } else if rate_pct > 100 {
        MOD_DT
    } else {
        MOD_NONE
    }
}

pub fn compute_beatmap_rate_metrics_with_mode(
    osu_bytes: &[u8],
    beatmap_id: i64,
    rate_pct: i32,
    head_times_by_col: &[Vec<f64>; 4],
    is_lazer: bool,
) -> Result<BeatmapRateMetricsRecord, String> {
    let map = Beatmap::from_bytes(osu_bytes).map_err(|e| format!("rosu-pp Beatmap parse error: {e}"))?;
    map.check_suspicion()
        .map_err(|e| format!("Mapa odrzucona przez check_suspicion: {e:?}"))?;

    let rate = (rate_pct.max(25) as f64) / 100.0;
    let mods = mods_for_rate_pct(rate_pct);

    let diff_attrs = Difficulty::new()
        .mods(mods)
        .clock_rate(rate)
        .lazer(is_lazer)
        .calculate(&map);

    let DifficultyAttributes::Mania(mania_attrs) = &diff_attrs else {
        return Err("Mapa nie jest w trybie osu!mania".to_string());
    };

    let rosu_sr = mania_attrs.stars;
    let max_combo = mania_attrs.max_combo as i64;
    let n_objects = mania_attrs.n_objects as i64;
    let n_hold_notes = mania_attrs.n_hold_notes as i64;
    let is_convert = mania_attrs.is_convert;

    let calc_pp = |acc: f64| -> f64 {
        let rosu_acc = if is_lazer {
            realistic_acc_320_from_acc_305(acc, None)
        } else {
            acc
        };
        Performance::new(diff_attrs.clone())
            .mods(mods)
            .clock_rate(rate)
            .lazer(is_lazer)
            .accuracy(rosu_acc)
            .hitresult_generator::<Fast>()
            .calculate()
            .pp()
    };

    Ok(BeatmapRateMetricsRecord {
        beatmap_id,
        rate_pct,
        is_ranked_rate: matches!(rate_pct, 75 | 100 | 150),
        rosu_sr,
        rosu_pp_92: calc_pp(92.0),
        rosu_pp_94: calc_pp(94.0),
        rosu_pp_95: calc_pp(95.0),
        rosu_pp_96: calc_pp(96.0),
        rosu_pp_97: calc_pp(97.0),
        rosu_pp_98: calc_pp(98.0),
        rosu_pp_99: calc_pp(99.0),
        is_vibro_at_rate: detect_vibro_at_rate(head_times_by_col, rate_pct),
        max_combo,
        n_objects,
        n_hold_notes,
        is_convert,
    })
}

pub fn compute_beatmap_rate_metrics(
    osu_bytes: &[u8],
    beatmap_id: i64,
    rate_pct: i32,
    head_times_by_col: &[Vec<f64>; 4],
) -> Result<BeatmapRateMetricsRecord, String> {
    compute_beatmap_rate_metrics_with_mode(osu_bytes, beatmap_id, rate_pct, head_times_by_col, true)
}

pub fn interpolate_pp_from_cached(metrics: &BeatmapRateMetricsRecord, acc: f64) -> f64 {
    let pts = [
        (92.0, metrics.rosu_pp_92),
        (94.0, metrics.rosu_pp_94),
        (95.0, metrics.rosu_pp_95),
        (96.0, metrics.rosu_pp_96),
        (97.0, metrics.rosu_pp_97),
        (98.0, metrics.rosu_pp_98),
        (99.0, metrics.rosu_pp_99),
    ];
    if acc <= pts[0].0 {
        let slope = (pts[1].1 - pts[0].1) / (pts[1].0 - pts[0].0);
        return (pts[0].1 + slope * (acc - pts[0].0)).max(0.0);
    }
    for w in pts.windows(2) {
        if acc <= w[1].0 {
            let t = (acc - w[0].0) / (w[1].0 - w[0].0);
            return (w[0].1 + t * (w[1].1 - w[0].1)).max(0.0);
        }
    }
    let last = pts.len() - 1;
    let slope = (pts[last].1 - pts[last - 1].1) / (pts[last].0 - pts[last - 1].0);
    (pts[last].1 + slope * (acc - pts[last].0)).max(0.0)
}

pub fn reconstruct_mania_attrs(metrics: &BeatmapRateMetricsRecord) -> Option<ManiaDifficultyAttributes> {
    if metrics.n_objects > 0 && metrics.rosu_sr > 0.0 {
        Some(ManiaDifficultyAttributes {
            stars: metrics.rosu_sr,
            n_objects: metrics.n_objects as u32,
            n_hold_notes: metrics.n_hold_notes.max(0) as u32,
            max_combo: metrics.max_combo.max(0) as u32,
            is_convert: metrics.is_convert,
        })
    } else {
        None
    }
}

/// Converts osu!lazer `acc_305` into a realistic `acc_320` equivalent so `rosu-pp`
/// `Fast` (`BestCase`, which maximizes `n320` and assumes `n300 ≈ 0`) does not
/// overestimate PP at lower accuracy.
pub fn realistic_acc_320_from_acc_305(acc_305: f64, player_acc_gap: Option<f64>) -> f64 {
    let default_gap = ((100.0 - acc_305).clamp(0.0, 12.0) * 0.25 + 0.35).min(2.2);
    let gap = match player_acc_gap {
        Some(g) if g.is_finite() && g > 0.0 => {
            (0.5 * default_gap + 0.5 * g.clamp(0.2, 2.8)).clamp(0.2, 2.6)
        }
        _ => default_gap,
    };
    let max_physical_gap = ((100.0 - acc_305).max(0.0) * 2.5).max(0.0);
    let effective_gap = gap.min(max_physical_gap);
    (acc_305 - effective_gap).clamp(75.0, 100.0)
}

pub fn estimate_pp_from_cache_or_file(
    metrics: &BeatmapRateMetricsRecord,
    expected_acc: f64,
    is_lazer: bool,
    osu_file_path: Option<&str>,
) -> f64 {
    estimate_pp_from_cache_or_file_with_gap(metrics, expected_acc, is_lazer, osu_file_path, None)
}

pub fn estimate_pp_from_cache_or_file_with_gap(
    metrics: &BeatmapRateMetricsRecord,
    expected_acc: f64,
    is_lazer: bool,
    osu_file_path: Option<&str>,
    player_acc_gap: Option<f64>,
) -> f64 {
    let rosu_acc = if is_lazer {
        realistic_acc_320_from_acc_305(expected_acc, player_acc_gap)
    } else {
        expected_acc
    };
    if let Some(mania_attrs) = reconstruct_mania_attrs(metrics) {
        let rate = (metrics.rate_pct.max(25) as f64) / 100.0;
        let mods = mods_for_rate_pct(metrics.rate_pct);
        return Performance::new(DifficultyAttributes::Mania(mania_attrs))
            .mods(mods)
            .clock_rate(rate)
            .lazer(is_lazer)
            .accuracy(rosu_acc)
            .hitresult_generator::<Fast>()
            .calculate()
            .pp();
    }
    if expected_acc >= 92.0 {
        return interpolate_pp_from_cached(metrics, expected_acc);
    }
    if let Some(path) = osu_file_path {
        if !path.is_empty() {
            if let Ok(bytes) = std::fs::read(path) {
                if let Ok(map) = Beatmap::from_bytes(&bytes) {
                    if map.check_suspicion().is_ok() {
                        let rate = (metrics.rate_pct.max(25) as f64) / 100.0;
                        let mods = mods_for_rate_pct(metrics.rate_pct);
                        let diff_attrs = Difficulty::new()
                            .mods(mods)
                            .clock_rate(rate)
                            .lazer(is_lazer)
                            .calculate(&map);
                        if matches!(diff_attrs, DifficultyAttributes::Mania(_)) {
                            return Performance::new(diff_attrs)
                                .mods(mods)
                                .clock_rate(rate)
                                .lazer(is_lazer)
                                .accuracy(rosu_acc)
                                .hitresult_generator::<Fast>()
                                .calculate()
                                .pp();
                        }
                    }
                }
            }
        }
    }
    interpolate_pp_from_cached(metrics, expected_acc)
}

pub fn ensure_rate_metrics_from_osu_path(
    db: &Database,
    beatmap_id: i64,
    osu_file_path: &str,
    rate_pct: i32,
) -> Result<BeatmapRateMetricsRecord, String> {
    if let Ok(Some(cached)) = db.get_beatmap_rate_metrics(beatmap_id, rate_pct) {
        if cached.rosu_sr > 0.0 {
            return Ok(cached);
        }
    }
    if osu_file_path.is_empty() {
        return Err("Brak ścieżki pliku .osu do wyliczenia metryk rate".to_string());
    }
    let content = std::fs::read_to_string(osu_file_path)
        .map_err(|e| format!("Nie udało się otworzyć pliku .osu ({osu_file_path}): {e}"))?;
    let parsed = parse_osu_4k(&content)?;
    let metrics = compute_beatmap_rate_metrics(
        content.as_bytes(),
        beatmap_id,
        rate_pct,
        &parsed.head_times_by_col,
    )?;
    db.upsert_beatmap_rate_metrics(&metrics)
        .map_err(|e| format!("Błąd zapisu metryk rate do SQLite: {e}"))?;
    Ok(metrics)
}

pub fn compute_score_rosu_sr_and_pp(
    osu_bytes: &[u8],
    score: &PlayerScoreRecord,
) -> Result<(f64, f64), String> {
    let map = Beatmap::from_bytes(osu_bytes).map_err(|e| format!("rosu-pp Beatmap parse error: {e}"))?;
    map.check_suspicion()
        .map_err(|e| format!("Mapa odrzucona przez check_suspicion: {e:?}"))?;
    let rate = (score.rate_pct.max(25) as f64) / 100.0;
    let mods = mods_for_rate_pct(score.rate_pct);
    let diff = Difficulty::new()
        .mods(mods)
        .clock_rate(rate)
        .lazer(score.is_lazer)
        .calculate(&map);
    let DifficultyAttributes::Mania(mania_attrs) = diff else {
        return Err("Mapa nie jest w trybie osu!mania".to_string());
    };
    let sr = mania_attrs.stars;
    let perf = mania_attrs
        .performance()
        .mods(mods)
        .lazer(score.is_lazer)
        .clock_rate(rate)
        .n320(score.n320.max(0) as u32)
        .n300(score.n300.max(0) as u32)
        .n200(score.n200.max(0) as u32)
        .n100(score.n100.max(0) as u32)
        .n50(score.n50.max(0) as u32)
        .misses(score.n_miss.max(0) as u32)
        .calculate()
        .map_err(|e| format!("rosu-pp calculate error: {e}"))?;
    Ok((sr, perf.pp))
}

pub fn has_disqualifying_mod(mods_json: &str) -> bool {
    let Ok(val) = serde_json::from_str::<Value>(mods_json) else {
        return false;
    };
    let Some(arr) = val.as_array() else {
        return false;
    };
    for m in arr {
        let acr = m
            .as_str()
            .or_else(|| m.get("acronym").and_then(|x| x.as_str()))
            .unwrap_or("");
        if matches!(
            acr.to_ascii_uppercase().as_str(),
            "NF" | "EZ" | "NR" | "HO" | "DA" | "AT" | "CN" | "RX" | "AP" | "WD" | "WU"
        ) {
            return true;
        }
    }
    false
}

fn median(vals: &mut [f64]) -> f64 {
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

pub fn compute_top100_pp_summary(scores: &[PlayerScoreRecord]) -> Top100PpSummary {
    let mut pps: Vec<f64> = scores
        .iter()
        .filter(|s| s.is_top100)
        .filter_map(|s| s.pp_official)
        .filter(|pp| pp.is_finite() && *pp > 0.0)
        .collect();
    pps.sort_by(|a, b| b.total_cmp(a));
    pps.truncate(100);

    let top1_pp = pps.first().copied().unwrap_or(0.0);
    let weighted_pp_sum = pps
        .iter()
        .enumerate()
        .map(|(idx, &pp)| pp * TOP100_WEIGHT_DECAY.powi(idx as i32))
        .sum();

    Top100PpSummary {
        top1_pp,
        weighted_pp_sum,
        top100_count: pps.len(),
    }
}

pub fn recompute_skill_profiles(
    db: &Database,
    now_utc: i64,
) -> Result<PlayerSkillSummary, String> {
    let scores = db
        .list_player_scores()
        .map_err(|e| format!("Błąd odczytu wyników gracza: {e}"))?;
    let beatmaps = db
        .list_beatmaps()
        .map_err(|e| format!("Błąd odczytu map: {e}"))?;

    let beatmap_map: HashMap<i64, BeatmapRecord> =
        beatmaps.into_iter().map(|b| (b.beatmap_id, b)).collect();

    let mut prev_profiles: HashMap<String, SkillProfileRecord> = db
        .list_skill_profiles()
        .unwrap_or_default()
        .into_iter()
        .map(|p| (p.skill_name.to_ascii_lowercase(), p))
        .collect();

    // Resolve SR for each (beatmap_id, rate_pct, is_lazer) from exact beatmap_metrics_by_rate or local .osu.
    // NEVER fall back to rate_pct = 100 for rate_pct != 100 (would mix 1.00x SR with scaled BPM).
    let mut sr_cache: HashMap<(i64, i32, bool), f64> = HashMap::new();
    let mut skipped_missing_rate_sr = 0usize;
    let mut resolve_sr = |s: &PlayerScoreRecord| -> Option<f64> {
        let bm = beatmap_map.get(&s.beatmap_id)?;
        if bm.key_count != 4 {
            return None;
        }
        let key = (s.beatmap_id, s.rate_pct, s.is_lazer);
        if let Some(&cached) = sr_cache.get(&key) {
            return Some(cached);
        }
        if s.is_lazer {
            if let Ok(Some(m)) = db.get_beatmap_rate_metrics(s.beatmap_id, s.rate_pct) {
                if m.rosu_sr > 0.0 {
                    sr_cache.insert(key, m.rosu_sr);
                    return Some(m.rosu_sr);
                }
            }
        }
        if !bm.osu_file_path.is_empty() {
            if let Ok(bytes) = std::fs::read(&bm.osu_file_path) {
                if let Ok((sr, _)) = compute_score_rosu_sr_and_pp(&bytes, s) {
                    sr_cache.insert(key, sr);
                    return Some(sr);
                }
            }
        }
        if s.rate_pct == 100 {
            if let Ok(Some(m)) = db.get_beatmap_rate_metrics(s.beatmap_id, 100) {
                if m.rosu_sr > 0.0 {
                    sr_cache.insert(key, m.rosu_sr);
                    return Some(m.rosu_sr);
                }
            }
        } else {
            skipped_missing_rate_sr += 1;
        }
        None
    };

    // global_comfort exclusively from is_top100 = 1 scores
    let mut top100_srs: Vec<f64> = Vec::new();
    let mut top100_bpms: Vec<f64> = Vec::new();
    for s in &scores {
        if !s.is_top100 || has_disqualifying_mod(&s.mods_json) {
            continue;
        }
        if let Some(sr) = resolve_sr(s) {
            if sr > 0.0 {
                top100_srs.push(sr);
                if let Some(bm) = beatmap_map.get(&s.beatmap_id) {
                    top100_bpms.push(bm.bpm_mode * (s.rate_pct as f64 / 100.0));
                }
            }
        }
    }

    let global_comfort = median(&mut top100_srs);
    let global_comfort_bpm = if top100_bpms.is_empty() {
        160.0
    } else {
        median(&mut top100_bpms)
    };
    let top100_pp = compute_top100_pp_summary(&scores);

    #[derive(Clone)]
    struct StyleSample {
        beatmap_id: i64,
        rate_pct: i32,
        rosu_sr: f64,
        eff_bpm: f64,
        acc_305: f64,
        misses_per_1k: f64,
        played_at: i64,
    }

    let cutoff_90d = now_utc - RECENT_WINDOW_DAYS * SECONDS_PER_DAY;
    let warmup_floor_sr = WARMUP_SR_GATE_FACTOR * global_comfort;

    let mut samples_by_style: HashMap<&str, Vec<StyleSample>> = HashMap::new();
    for s in &scores {
        let Some(bm) = beatmap_map.get(&s.beatmap_id) else {
            // Safely skip maps without local .osu / beatmaps record
            continue;
        };
        if bm.key_count != 4 || !s.passed || has_disqualifying_mod(&s.mods_json) {
            continue;
        }
        if s.acc_305 < MIN_STYLE_ACC_305 {
            continue;
        }
        let m1k = compute_misses_per_1k(s.n320, s.n300, s.n200, s.n100, s.n50, s.n_miss);
        if m1k > MAX_STYLE_MISSES_PER_1K {
            continue;
        }
        let Some(rosu_sr) = resolve_sr(s) else {
            continue;
        };
        if !s.is_top100 && global_comfort > 0.0 && rosu_sr < warmup_floor_sr {
            // Reject warmups below 0.80 * global_comfort
            continue;
        }
        let eff_bpm = bm.bpm_mode * (s.rate_pct as f64 / 100.0);
        samples_by_style
            .entry(bm.dominant_style.as_str())
            .or_default()
            .push(StyleSample {
                beatmap_id: s.beatmap_id,
                rate_pct: s.rate_pct,
                rosu_sr,
                eff_bpm,
                acc_305: s.acc_305,
                misses_per_1k: m1k,
                played_at: s.played_at,
            });
    }

    let dedup_and_top8 = |items: Vec<&StyleSample>| -> Vec<StyleSample> {
        let mut by_key: HashMap<(i64, i32), StyleSample> = HashMap::new();
        for item in items {
            let k = (item.beatmap_id, item.rate_pct);
            by_key
                .entry(k)
                .and_modify(|cur| {
                    if item.rosu_sr > cur.rosu_sr
                        || ((item.rosu_sr - cur.rosu_sr).abs() < 1e-6 && item.acc_305 > cur.acc_305)
                    {
                        *cur = item.clone();
                    }
                })
                .or_insert_with(|| item.clone());
        }
        let mut list: Vec<StyleSample> = by_key.into_values().collect();
        list.sort_by(|a, b| {
            b.rosu_sr
                .total_cmp(&a.rosu_sr)
                .then_with(|| b.acc_305.total_cmp(&a.acc_305))
        });
        list.truncate(TOP_STYLE_SAMPLES);
        list
    };

    let mut records = Vec::with_capacity(SKILL_STYLES.len());
    for &style in &SKILL_STYLES {
        let all_for_style = samples_by_style.get(style).map(|v| v.as_slice()).unwrap_or(&[]);
        let recent_top = dedup_and_top8(
            all_for_style
                .iter()
                .filter(|x| x.played_at >= cutoff_90d)
                .collect(),
        );
        let chosen = if recent_top.len() >= MIN_RECENT_STYLE_SAMPLES {
            recent_top
        } else {
            dedup_and_top8(all_for_style.iter().collect())
        };

        let rec = if chosen.is_empty() {
            if let Some(prev) = prev_profiles.remove(style) {
                if prev.comfort_level > 0.0 {
                    prev
                } else if global_comfort > 0.0 {
                    SkillProfileRecord {
                        skill_name: style.to_string(),
                        comfort_level: global_comfort * ESTIMATED_STYLE_FALLBACK_FACTOR,
                        comfort_bpm: global_comfort_bpm,
                        median_acc_305: 0.0,
                        misses_per_1k: 0.0,
                        sample_count: 0,
                        is_estimated: true,
                        updated_at: now_utc,
                    }
                } else {
                    continue;
                }
            } else if global_comfort > 0.0 {
                SkillProfileRecord {
                    skill_name: style.to_string(),
                    comfort_level: global_comfort * ESTIMATED_STYLE_FALLBACK_FACTOR,
                    comfort_bpm: global_comfort_bpm,
                    median_acc_305: 0.0,
                    misses_per_1k: 0.0,
                    sample_count: 0,
                    is_estimated: true,
                    updated_at: now_utc,
                }
            } else {
                continue;
            }
        } else {
            let mut srs: Vec<f64> = chosen.iter().map(|x| x.rosu_sr).collect();
            let mut bpms: Vec<f64> = chosen.iter().map(|x| x.eff_bpm).collect();
            let mut accs: Vec<f64> = chosen.iter().map(|x| x.acc_305).collect();
            let mut m1ks: Vec<f64> = chosen.iter().map(|x| x.misses_per_1k).collect();
            SkillProfileRecord {
                skill_name: style.to_string(),
                comfort_level: median(&mut srs),
                comfort_bpm: median(&mut bpms),
                median_acc_305: median(&mut accs),
                misses_per_1k: median(&mut m1ks),
                sample_count: chosen.len() as i64,
                is_estimated: false,
                updated_at: now_utc,
            }
        };
        records.push(rec);
    }

    if skipped_missing_rate_sr > 0 {
        eprintln!(
            "[player_profiler] Pominieto {skipped_missing_rate_sr} wynikow rate_pct != 100 bez dokladnego SR."
        );
    }
    if records.is_empty() {
        eprintln!(
            "[player_profiler] Brak probek z dokladnym SR - zachowano poprzednie profile bez nadpisania zerami."
        );
        let kept = db.list_skill_profiles().unwrap_or_default();
        return Ok(PlayerSkillSummary {
            global_comfort,
            global_comfort_bpm,
            top1_pp: top100_pp.top1_pp,
            weighted_pp_sum: top100_pp.weighted_pp_sum,
            profiles: kept,
        });
    }

    db.replace_skill_profiles(&records)
        .map_err(|e| format!("Błąd zapisu skill_profile: {e}"))?;

    Ok(PlayerSkillSummary {
        global_comfort,
        global_comfort_bpm,
        top1_pp: top100_pp.top1_pp,
        weighted_pp_sum: top100_pp.weighted_pp_sum,
        profiles: records,
    })
}

pub async fn sync_player_scores(
    db: &Arc<Database>,
    api: &Arc<OsuClient>,
    user_id: i64,
) -> Result<(Vec<ApiScore>, Vec<ApiScore>), String> {
    let best = api.fetch_user_best_scores(user_id, 100).await?;
    let recent = api.fetch_user_recent_scores(user_id, 100).await?;
    let extra_best = if best.len() >= 100 {
        api.fetch_user_best_offset(user_id, 100, 100).await.unwrap_or_default()
    } else {
        Vec::new()
    };
    let recent_passes = api.fetch_user_recent_passes(user_id, 100).await.unwrap_or_default();

    let mut top_ids: std::collections::HashSet<i64> = std::collections::HashSet::new();
    let top_records: Vec<PlayerScoreRecord> = best
        .iter()
        .filter(|s| s.score_id != 0)
        .map(|s| {
            top_ids.insert(s.score_id);
            api_score_to_record(s, true)
        })
        .collect();

    let mut extra_scores: Vec<&ApiScore> = Vec::new();
    let mut seen_extra: std::collections::HashSet<i64> = std::collections::HashSet::new();
    for s in recent.iter().chain(recent_passes.iter()).chain(extra_best.iter()) {
        if s.score_id != 0 && !top_ids.contains(&s.score_id) && seen_extra.insert(s.score_id) {
            extra_scores.push(s);
        }
    }
    let recent_records: Vec<PlayerScoreRecord> = extra_scores
        .iter()
        .map(|s| api_score_to_record(s, false))
        .collect();

    if !top_records.is_empty() {
        db.replace_top100_scores(&top_records)
            .map_err(|e| format!("Błąd zapisu Top 100 wyników: {e}"))?;
        let pairs: Vec<(i64, i64)> = best.iter().map(|s| (s.score_id, s.beatmapset_id)).collect();
        let _ = db.update_player_score_beatmapset_ids(&pairs);
    }
    if !recent_records.is_empty() {
        db.upsert_recent_scores(&recent_records)
            .map_err(|e| format!("Błąd zapisu ostatnich wyników: {e}"))?;
        let pairs: Vec<(i64, i64)> = extra_scores.iter().map(|s| (s.score_id, s.beatmapset_id)).collect();
        let _ = db.update_player_score_beatmapset_ids(&pairs);
    }

    let mut status_ids: Vec<i64> = Vec::new();
    let mut seen_bm: std::collections::HashSet<i64> = std::collections::HashSet::new();
    for s in recent.iter().chain(recent_passes.iter()).chain(best.iter()).chain(extra_best.iter()) {
        let mut got_status = false;
        if let Some(ref bm) = s.beatmap {
            if bm.id > 0 && !bm.status.trim().is_empty() {
                let _ = db.update_beatmap_status_and_set(bm.id, s.beatmapset_id, &bm.status.trim().to_ascii_lowercase());
                got_status = true;
            }
        }
        if !got_status && s.beatmap_id > 0 && seen_bm.insert(s.beatmap_id) && status_ids.len() < 500 {
            status_ids.push(s.beatmap_id);
        }
    }
    if !status_ids.is_empty() {
        if let Ok(statuses) = api.fetch_beatmap_statuses(&status_ids).await {
            for (bmid, set_id, status) in statuses {
                let _ = db.update_beatmap_status_and_set(bmid, set_id, &status);
            }
        }
    }

    Ok((best, recent))
}

pub async fn sync_recent_scores_only(
    db: &Arc<Database>,
    api: &Arc<OsuClient>,
    user_id: i64,
) -> Result<usize, String> {
    let recent = api.fetch_user_recent_scores(user_id, 100).await?;
    let recent_records: Vec<PlayerScoreRecord> = recent
        .iter()
        .filter(|s| s.score_id != 0)
        .map(|s| api_score_to_record(s, false))
        .collect();
    if !recent_records.is_empty() {
        db.upsert_recent_scores(&recent_records)
            .map_err(|e| format!("Błąd zapisu ostatnich wyników: {e}"))?;
        let pairs: Vec<(i64, i64)> = recent.iter().map(|s| (s.score_id, s.beatmapset_id)).collect();
        let _ = db.update_player_score_beatmapset_ids(&pairs);
    }
    Ok(recent_records.len())
}

pub fn index_local_osu_content(
    db: &Database,
    osu_content: &str,
    osu_file_path: &str,
    ranked_status: &str,
    in_lazer_library: bool,
    now_utc: i64,
) -> Result<(BeatmapRecord, BeatmapRateMetricsRecord), String> {
    let clean_content = osu_content.trim_start_matches('\u{feff}');
    let parsed = parse_osu_4k(clean_content)?;
    let bytes = osu_content.as_bytes();
    let sha256_hash = sha256_hex(bytes);
    let md5_hash = md5_hex(bytes);
    let beatmap_id = resolve_local_beatmap_id(parsed.beatmap_id, &sha256_hash);
    let beatmapset_id = parsed.beatmapset_id.unwrap_or(0);
    let style_tags_json =
        serde_json::to_string(&parsed.style_tags).unwrap_or_else(|_| "[]".to_string());

    let bm_rec = BeatmapRecord {
        beatmap_id,
        beatmapset_id,
        key_count: parsed.key_count as i32,
        ranked_status: ranked_status.to_string(),
        total_notes: parsed.total_notes as i64,
        ln_count: parsed.ln_count as i64,
        ln_ratio: parsed.ln_ratio,
        drain_sec: parsed.drain_sec,
        bpm_mode: parsed.bpm_mode,
        bpm_max: parsed.bpm_max,
        sv_change_count: parsed.sv_change_count as i64,
        sv_multiplier_std: parsed.sv_multiplier_std,
        has_bpm_gimmick: parsed.has_bpm_gimmick,
        p50_nps: parsed.p50_nps,
        p90_nps: parsed.p90_nps,
        max_nps: parsed.max_nps,
        active_drain_sec: parsed.active_drain_sec,
        active_drain_ratio: parsed.active_drain_ratio,
        max_cont_sec: parsed.max_cont_sec,
        half_split_ratio: parsed.half_split_ratio,
        is_stamina_trap: parsed.is_stamina_trap,
        dominant_style: parsed.dominant_style.clone(),
        style_tags_json,
        is_vibro_base: parsed.is_vibro_base,
        in_lazer_library,
        sha256_hash,
        md5_hash,
        osu_file_path: osu_file_path.to_string(),
        indexed_at: now_utc,
    };

    let rate_rec =
        compute_beatmap_rate_metrics(clean_content.as_bytes(), beatmap_id, 100, &parsed.head_times_by_col)?;

    db.upsert_beatmap(&bm_rec)
        .map_err(|e| format!("Błąd zapisu mapy do SQLite: {e}"))?;
    db.upsert_beatmap_rate_metrics(&rate_rec)
        .map_err(|e| format!("Błąd zapisu metryk mapy do SQLite: {e}"))?;

    let light_meta = CachedMapAnalysis {
        beatmap_id,
        beatmapset_id,
        title: parsed.title,
        artist: parsed.artist,
        version: parsed.version,
        creator: parsed.creator,
        status: ranked_status.to_string(),
        star_rating: rate_rec.rosu_sr,
        bpm: parsed.bpm_mode,
        total_length: parsed.drain_sec.round() as i64,
        hit_length: parsed.drain_sec.round() as i64,
        genre_id: 0,
        genre_name: String::new(),
        language_id: 0,
        language_name: String::new(),
        tags: String::new(),
        favourite_count: 0,
        play_count: 0,
        avg_nps: parsed.avg_nps,
        peak_nps: parsed.peak_nps,
        ln_percent: parsed.ln_percent,
        chordjack_score: parsed.chordjack_score,
        speedjack_score: parsed.speedjack_score,
        stream_score: parsed.stream_score,
        tech_score: parsed.tech_score,
        style_label: parsed.style_label,
        density_profile: parsed.density_profile,
    };
    let _ = db.upsert_light_cache_meta(&light_meta);

    Ok((bm_rec, rate_rec))
}

pub fn compute_classic_acc_from_counts(
    n320: i64,
    n300: i64,
    n200: i64,
    n100: i64,
    n50: i64,
    n_miss: i64,
) -> f64 {
    let total = n320 + n300 + n200 + n100 + n50 + n_miss;
    if total <= 0 {
        return 0.0;
    }
    let num = 300.0 * (n320 + n300) as f64
        + 200.0 * n200 as f64
        + 100.0 * n100 as f64
        + 50.0 * n50 as f64;
    (num / (300.0 * total as f64)) * 100.0
}

pub fn erf_approx(x: f64) -> f64 {
    let sign = if x < 0.0 { -1.0 } else { 1.0 };
    let ax = x.abs();
    let t = 1.0 / (1.0 + 0.3275911 * ax);
    let y = 1.0
        - (((((1.061405429 * t - 1.453152027) * t) + 1.421413741) * t - 0.284496736) * t
            + 0.254829592)
            * t
            * (-ax * ax).exp();
    sign * y
}

/// Returns `(acc_305_or_classic_pct, acc_320_pct)` for Gaussian timing spread `sigma_ms` and `od`.
pub fn acc_gauss_from_sigma(sigma_ms: f64, od: f64, is_lazer: bool) -> (f64, f64) {
    let denom = sigma_ms.max(1e-3) * std::f64::consts::SQRT_2;
    let p = |w: f64| erf_approx(w / denom);
    let w_max = 16.5;
    let w_300 = (64.0 - 3.0 * od).max(1.0);
    let w_200 = (97.0 - 3.0 * od).max(1.0);
    let w_100 = (127.0 - 3.0 * od).max(1.0);
    let w_50 = (151.0 - 3.0 * od).max(1.0);
    let p_max = p(w_max);
    let base = 100.0 * p(w_300) + 100.0 * p(w_200) + 50.0 * p(w_100) + 50.0 * p(w_50);
    let acc_main = if is_lazer {
        ((5.0 * p_max + base) / 305.0) * 100.0
    } else {
        (base / 300.0) * 100.0
    };
    let acc_320 = ((20.0 * p_max + base) / 320.0) * 100.0;
    (acc_main, acc_320)
}

pub fn invert_acc_to_sigma_ms(acc_pct: f64, od: f64, is_lazer: bool) -> Option<f64> {
    if !acc_pct.is_finite() || acc_pct <= 50.0 || acc_pct >= 99.95 {
        return None;
    }
    let mut lo = 1.0_f64;
    let mut hi = 200.0_f64;
    for _ in 0..40 {
        let mid = 0.5 * (lo + hi);
        let (a, _) = acc_gauss_from_sigma(mid, od, is_lazer);
        if a > acc_pct {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Some(0.5 * (lo + hi))
}

pub fn estimate_pp_from_acc_320(
    metrics: &BeatmapRateMetricsRecord,
    acc_320: f64,
    is_lazer: bool,
    osu_file_path: Option<&str>,
) -> f64 {
    let rosu_acc = acc_320.clamp(75.0, 100.0);
    if let Some(mania_attrs) = reconstruct_mania_attrs(metrics) {
        let rate = (metrics.rate_pct.max(25) as f64) / 100.0;
        let mods = mods_for_rate_pct(metrics.rate_pct);
        return Performance::new(DifficultyAttributes::Mania(mania_attrs))
            .mods(mods)
            .clock_rate(rate)
            .lazer(is_lazer)
            .accuracy(rosu_acc)
            .hitresult_generator::<Fast>()
            .calculate()
            .pp();
    }
    if let Some(path) = osu_file_path {
        if !path.is_empty() {
            if let Ok(bytes) = std::fs::read(path) {
                if let Ok(map) = Beatmap::from_bytes(&bytes) {
                    if map.check_suspicion().is_ok() {
                        let rate = (metrics.rate_pct.max(25) as f64) / 100.0;
                        let mods = mods_for_rate_pct(metrics.rate_pct);
                        let diff_attrs = Difficulty::new()
                            .mods(mods)
                            .clock_rate(rate)
                            .lazer(is_lazer)
                            .calculate(&map);
                        if matches!(diff_attrs, DifficultyAttributes::Mania(_)) {
                            return Performance::new(diff_attrs)
                                .mods(mods)
                                .clock_rate(rate)
                                .lazer(is_lazer)
                                .accuracy(rosu_acc)
                                .hitresult_generator::<Fast>()
                                .calculate()
                                .pp();
                        }
                    }
                }
            }
        }
    }
    interpolate_pp_from_cached(metrics, rosu_acc)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::osu_api::parse_scores_array;

    #[test]
    fn accuracy_zero_and_canonical_formulas() {
        assert_eq!(compute_acc_305(0, 0, 0, 0, 0, 0), 0.0);
        assert_eq!(compute_acc_320(0, 0, 0, 0, 0, 0), 0.0);

        // 100 geki, 100 great, 0 others
        let a305 = compute_acc_305(100, 100, 0, 0, 0, 0);
        let a320 = compute_acc_320(100, 100, 0, 0, 0, 0);
        let expected_305 = (305.0 * 100.0 + 300.0 * 100.0) / (305.0 * 200.0) * 100.0;
        let expected_320 = (320.0 * 100.0 + 300.0 * 100.0) / (320.0 * 200.0) * 100.0;
        assert!((a305 - expected_305).abs() < 1e-9);
        assert!((a320 - expected_320).abs() < 1e-9);
        assert!(a305 > a320);
    }

    #[test]
    fn parses_mods_statistics_both_formats_and_is_lazer() {
        let payload = serde_json::json!([
            {
                "id": 5_000_000_001_i64,
                "beatmap": { "id": 111, "beatmapset_id": 222, "difficulty_rating": 5.0, "bpm": 180.0, "cs": 4.0 },
                "build_id": 202612,
                "ended_at": "2026-12-10T12:00:00Z",
                "passed": true,
                "mods": [
                    { "acronym": "DT", "settings": { "speed_change": 1.10 } }
                ],
                "statistics": {
                    "perfect": 500,
                    "great": 100,
                    "good": 10,
                    "ok": 2,
                    "meh": 1,
                    "miss": 3
                },
                "pp": 320.5
            },
            {
                "id": 5_000_000_002_i64,
                "beatmap_id": 333,
                "build_id": 202612,
                "created_at": "2026-12-11T12:00:00Z",
                "rank": "S",
                "mods": ["CL", "DT"],
                "statistics": {
                    "count_geki": 400,
                    "count_300": 50,
                    "count_katu": 5,
                    "count_100": 1,
                    "count_50": 0,
                    "count_miss": 0
                },
                "pp": 280.0
            }
        ]);

        let parsed = parse_scores_array(&payload);
        assert_eq!(parsed.len(), 2);

        let s1 = &parsed[0];
        assert_eq!(s1.score_id, 5_000_000_001_i64);
        assert_eq!(s1.beatmap_id, 111);
        assert_eq!(s1.rate_pct, 110);
        assert!(s1.is_lazer);
        assert_eq!(s1.n320, 500);
        assert_eq!(s1.n300, 100);
        assert_eq!(s1.n200, 10);
        assert_eq!(s1.n100, 2);
        assert_eq!(s1.n50, 1);
        assert_eq!(s1.n_miss, 3);
        assert!(s1.played_at > 1_700_000_000);

        let s2 = &parsed[1];
        assert_eq!(s2.beatmap_id, 333);
        assert_eq!(s2.rate_pct, 150);
        assert!(!s2.is_lazer); // has CL mod
        assert_eq!(s2.n320, 400);
        assert_eq!(s2.n300, 50);
        assert_eq!(s2.n200, 5);
    }

    #[test]
    fn recent_upsert_preserves_is_top100_and_gating_works() {
        let db = Database::open_in_memory().expect("mem db");
        let now = 1_797_500_000_i64;

        // Seed two 4K beatmaps
        let make_bm = |id: i64, style: &str, status: &str, bpm: f64| BeatmapRecord {
            beatmap_id: id,
            beatmapset_id: id + 1000,
            key_count: 4,
            ranked_status: status.to_string(),
            total_notes: 1000,
            ln_count: 50,
            ln_ratio: 0.05,
            drain_sec: 120.0,
            bpm_mode: bpm,
            bpm_max: bpm,
            sv_change_count: 0,
            sv_multiplier_std: 0.0,
            has_bpm_gimmick: false,
            p50_nps: 10.0,
            p90_nps: 14.0,
            max_nps: 18.0,
            active_drain_sec: 90.0,
            active_drain_ratio: 0.75,
            max_cont_sec: 60.0,
            half_split_ratio: 1.0,
            is_stamina_trap: false,
            dominant_style: style.to_string(),
            style_tags_json: "[]".to_string(),
            is_vibro_base: false,
            in_lazer_library: true,
            sha256_hash: format!("sha_{id}"),
            md5_hash: format!("md5_{id}"),
            osu_file_path: String::new(),
            indexed_at: now,
        };
        db.upsert_beatmap(&make_bm(101, "js", "ranked", 180.0)).unwrap();
        db.upsert_beatmap(&make_bm(102, "tech", "loved", 170.0)).unwrap();

        let make_rate = |bmid: i64, rate_pct: i32, sr: f64| BeatmapRateMetricsRecord {
            beatmap_id: bmid,
            rate_pct,
            is_ranked_rate: matches!(rate_pct, 75 | 100 | 150),
            rosu_sr: sr,
            rosu_pp_92: 200.0,
            rosu_pp_94: 240.0,
            rosu_pp_95: 260.0,
            rosu_pp_96: 280.0,
            rosu_pp_97: 300.0,
            rosu_pp_98: 330.0,
            rosu_pp_99: 370.0,
            is_vibro_at_rate: false,
            max_combo: 1000,
            n_objects: 1000,
            n_hold_notes: 50,
            is_convert: false,
        };
        db.upsert_beatmap_rate_metrics(&make_rate(101, 100, 5.0)).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate(101, 75, 3.5)).unwrap(); // < 0.80 * 5.0 = 4.0 warmup
        db.upsert_beatmap_rate_metrics(&make_rate(102, 110, 6.2)).unwrap(); // Loved 1.10x above 4.0
        db.upsert_beatmap_rate_metrics(&make_rate(102, 100, 5.5)).unwrap();

        let make_score = |score_id: i64, bmid: i64, rate: i32, passed: bool, mods: &str, acc: f64, pp: Option<f64>, top: bool| PlayerScoreRecord {
            score_id,
            beatmap_id: bmid,
            is_lazer: true,
            passed,
            mods_json: mods.to_string(),
            rate_pct: rate,
            n320: 900,
            n300: 90,
            n200: 5,
            n100: 3,
            n50: 1,
            n_miss: 1,
            acc_305: acc,
            acc_320: acc - 0.3,
            pp_official: pp,
            played_at: now - 3600,
            is_top100: top,
        };

        // Insert top100 score -> global_comfort = 5.0
        db.replace_top100_scores(&[make_score(9001, 101, 100, true, "[]", 97.5, Some(350.0), true)])
            .unwrap();
        // Upsert SAME score_id from recent with is_top100 = false -> must preserve is_top100 == true!
        db.upsert_recent_scores(&[
            make_score(9001, 101, 100, true, "[]", 97.5, None, false),
            // Warmup < 0.80 * 5.0 (3.5 < 4.0) -> rejected
            make_score(9002, 101, 75, true, r#"["HT"]"#, 99.0, None, false),
            // Fail -> rejected
            make_score(9003, 102, 100, false, "[]", 98.0, None, false),
            // < 96% -> rejected
            make_score(9004, 102, 100, true, "[]", 95.5, None, false),
            // NF -> rejected
            make_score(9005, 102, 100, true, r#"["NF"]"#, 98.5, None, false),
            // Valid Loved 1.10x >= 96% above 0.80 * 5.0 -> accepted!
            make_score(9006, 102, 110, true, r#"[{"acronym":"DT","settings":{"speed_change":1.1}}]"#, 97.0, None, false),
        ])
        .unwrap();

        let all_scores = db.list_player_scores().unwrap();
        let top_score = all_scores.iter().find(|s| s.score_id == 9001).unwrap();
        assert!(top_score.is_top100, "upsert_recent_scores must never clobber is_top100=1");
        assert_eq!(top_score.pp_official, Some(350.0));

        let summary = recompute_skill_profiles(&db, now).unwrap();
        assert!((summary.global_comfort - 5.0).abs() < 1e-6);
        assert!((summary.top1_pp - 350.0).abs() < 1e-6);

        let js_prof = summary.profiles.iter().find(|p| p.skill_name == "js").unwrap();
        assert!((js_prof.comfort_level - 5.0).abs() < 1e-6);
        assert_eq!(js_prof.sample_count, 1);

        let tech_prof = summary.profiles.iter().find(|p| p.skill_name == "tech").unwrap();
        assert!((tech_prof.comfort_level - 6.2).abs() < 1e-6);
        assert_eq!(tech_prof.sample_count, 1);
        assert!(!tech_prof.is_estimated);

        let cj_prof = summary.profiles.iter().find(|p| p.skill_name == "cj").unwrap();
        assert!(cj_prof.is_estimated);
        assert_eq!(cj_prof.sample_count, 0);
        assert!((cj_prof.comfort_level - 5.0 * 0.85).abs() < 1e-6);
    }

    #[test]
    fn rosu_pp_4k_computes_sr_and_pp_lazer_and_cl() {
        let mut osu = String::from(
            "osu file format v14\n[General]\nMode: 3\n[Difficulty]\nHPDrainRate:8\nCircleSize:4\nOverallDifficulty:8\nApproachRate:5\nSliderMultiplier:1.4\nSliderTickRate:1\n[TimingPoints]\n1000,333.3333,4,2,0,50,1,0\n[HitObjects]\n",
        );
        let xs = [64, 192, 320, 448];
        for i in 0..120 {
            let x = xs[i % 4];
            let t = 1000 + i * 83;
            osu.push_str(&format!("{x},192,{t},1,0,0:0:0:0:\n"));
        }
        let metrics = compute_beatmap_rate_metrics(
            osu.as_bytes(),
            777,
            100,
            &[vec![], vec![], vec![], vec![]],
        )
        .expect("rosu-pp metrics");
        assert!(metrics.rosu_sr > 0.5);
        assert!(metrics.rosu_pp_96 > 0.0);
        assert!(metrics.rosu_pp_99 > metrics.rosu_pp_92);
        assert!(metrics.is_ranked_rate);

        let mut osu_ln = osu.clone();
        for i in 0..20 {
            let x = xs[i % 4];
            let t = 11000 + i * 200;
            osu_ln.push_str(&format!("{x},192,{t},128,0,{}:0:0:0:0:\n", t + 120));
        }
        let map = Beatmap::from_bytes(osu_ln.as_bytes()).unwrap();
        let DifficultyAttributes::Mania(d_lazer) = Difficulty::new().lazer(true).calculate(&map) else {
            panic!("expected mania");
        };
        let DifficultyAttributes::Mania(d_cl) = Difficulty::new().lazer(false).calculate(&map) else {
            panic!("expected mania");
        };
        let pp_acc_lazer = d_lazer.performance().lazer(true).accuracy(96.0).calculate().unwrap().pp;
        let pp_acc_cl = d_cl.performance().lazer(false).accuracy(96.0).calculate().unwrap().pp;
        assert_ne!(pp_acc_lazer, pp_acc_cl);

        let score_lazer = PlayerScoreRecord {
            score_id: 1,
            beatmap_id: 777,
            is_lazer: true,
            passed: true,
            mods_json: "[]".to_string(),
            rate_pct: 100,
            n320: 90,
            n300: 25,
            n200: 4,
            n100: 1,
            n50: 0,
            n_miss: 0,
            acc_305: 98.0,
            acc_320: 97.5,
            pp_official: None,
            played_at: 0,
            is_top100: false,
        };
        let mut score_cl = score_lazer.clone();
        score_cl.is_lazer = false;
        let (sr_lazer, pp_lazer) = compute_score_rosu_sr_and_pp(osu.as_bytes(), &score_lazer).unwrap();
        let (sr_cl, pp_cl) = compute_score_rosu_sr_and_pp(osu.as_bytes(), &score_cl).unwrap();
        assert!(sr_lazer > 0.5 && sr_cl > 0.5);
        assert!(pp_lazer > 0.0 && pp_cl > 0.0);

        // Two old maps without positive BeatmapID get distinct deterministic negative i64 IDs in DB
        let db = Database::open_in_memory().unwrap();
        let old1 = "osu file format v14\n[General]\nMode: 3\n[Metadata]\nBeatmapID: 0\n[Difficulty]\nCircleSize:4\n[TimingPoints]\n1000,400,4,2,0,50,1,0\n[HitObjects]\n64,192,1000,1,0,0:0:0:0:\n192,192,1200,1,0,0:0:0:0:\n";
        let old2 = "osu file format v14\n[General]\nMode: 3\n[Metadata]\nBeatmapID: -1\n[Difficulty]\nCircleSize:4\n[TimingPoints]\n1000,400,4,2,0,50,1,0\n[HitObjects]\n320,192,1000,1,0,0:0:0:0:\n448,192,1200,1,0,0:0:0:0:\n";
        let (r1, m1) = index_local_osu_content(&db, old1, "old1.osu", "unranked", true, 1000).unwrap();
        let (r2, m2) = index_local_osu_content(&db, old2, "old2.osu", "unranked", true, 1000).unwrap();
        assert!(r1.beatmap_id < 0 && r2.beatmap_id < 0);
        assert_ne!(r1.beatmap_id, r2.beatmap_id);
        assert_eq!(r1.beatmap_id, m1.beatmap_id);
        assert_eq!(r2.beatmap_id, m2.beatmap_id);
        assert!(db.get_beatmap_rate_metrics(r1.beatmap_id, 100).unwrap().is_some());
        assert!(db.get_beatmap_rate_metrics(r2.beatmap_id, 100).unwrap().is_some());
    }

    #[test]
    fn recompute_skill_profiles_skips_missing_rate_sr_and_preserves_previous_profile() {
        let db = Database::open_in_memory().unwrap();
        let prev = SkillProfileRecord {
            skill_name: "stream".to_string(),
            comfort_level: 5.25,
            comfort_bpm: 185.0,
            median_acc_305: 97.2,
            misses_per_1k: 3.1,
            sample_count: 6,
            is_estimated: false,
            updated_at: 1_700_000_000,
        };
        db.replace_skill_profiles(&[prev.clone()]).unwrap();

        // Map 501 has ONLY rate_pct = 100 metrics and NO local .osu path.
        let mut bm = BeatmapRecord {
            beatmap_id: 501,
            beatmapset_id: 501,
            key_count: 4,
            ranked_status: "ranked".to_string(),
            total_notes: 800,
            ln_count: 0,
            ln_ratio: 0.0,
            drain_sec: 120.0,
            bpm_mode: 180.0,
            bpm_max: 180.0,
            sv_change_count: 0,
            sv_multiplier_std: 0.0,
            has_bpm_gimmick: false,
            p50_nps: 10.0,
            p90_nps: 12.0,
            max_nps: 14.0,
            active_drain_sec: 100.0,
            active_drain_ratio: 0.85,
            max_cont_sec: 30.0,
            half_split_ratio: 1.0,
            is_stamina_trap: false,
            dominant_style: "stream".to_string(),
            style_tags_json: "[]".to_string(),
            is_vibro_base: false,
            in_lazer_library: true,
            sha256_hash: "sha_501".to_string(),
            md5_hash: "md5_501".to_string(),
            osu_file_path: String::new(),
            indexed_at: 1_700_000_000,
        };
        db.upsert_beatmap(&bm).unwrap();
        db.upsert_beatmap_rate_metrics(&BeatmapRateMetricsRecord {
            beatmap_id: 501,
            rate_pct: 100,
            is_ranked_rate: true,
            rosu_sr: 4.5,
            rosu_pp_92: 100.0, rosu_pp_94: 110.0, rosu_pp_95: 120.0, rosu_pp_96: 130.0,
            rosu_pp_97: 140.0, rosu_pp_98: 150.0, rosu_pp_99: 160.0,
            is_vibro_at_rate: false, max_combo: 800, n_objects: 800, n_hold_notes: 0, is_convert: false,
        })
        .unwrap();

        // Score is DT 1.50x -> must NOT fall back to 100% SR (4.5) and mix with scaled BPM (270).
        let s_dt = PlayerScoreRecord {
            score_id: 7001,
            beatmap_id: 501,
            is_lazer: true,
            passed: true,
            mods_json: r#"["DT"]"#.to_string(),
            rate_pct: 150,
            n320: 700,
            n300: 90,
            n200: 5,
            n100: 5,
            n50: 0,
            n_miss: 0,
            acc_305: 97.5,
            acc_320: 97.0,
            pp_official: Some(220.0),
            played_at: 1_700_000_100,
            is_top100: true,
        };
        db.replace_top100_scores(&[s_dt]).unwrap();
        bm.beatmap_id = 501; // keep explicit

        let summary = recompute_skill_profiles(&db, 1_700_000_500).unwrap();
        assert_eq!(summary.global_comfort, 0.0, "missing 150% SR must be skipped");
        let after = db.list_skill_profiles().unwrap();
        let stream_after = after
            .iter()
            .find(|p| p.skill_name == "stream")
            .expect("previous stream profile must be preserved, not overwritten with zeros");
        assert!((stream_after.comfort_level - prev.comfort_level).abs() < 1e-6);
        assert_eq!(stream_after.sample_count, prev.sample_count);
        assert!(!stream_after.is_estimated);
    }
}
