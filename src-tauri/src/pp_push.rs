use crate::db::{
    BeatmapCacheMeta, BeatmapRateMetricsRecord, BeatmapRecord, BeatmapWithMetrics, Database,
    PlayerScoreRecord, SkillProfileRecord,
};
use crate::player_profiler::{
    compute_top100_pp_summary, ensure_rate_metrics_from_osu_path, estimate_pp_from_cache_or_file,
    estimate_pp_from_cache_or_file_with_gap, TOP100_WEIGHT_DECAY,
};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};

// --- B1: PP Farm thresholds ---
pub const PP_FARM_ALLOWED_RATES: [i32; 3] = [75, 100, 150];
pub const PP_FARM_MIN_RATIO: f64 = 0.82;
pub const PP_FARM_MAX_RATIO: f64 = 1.12;
pub const PP_FARM_COMFORT_SR_BELOW: f64 = 0.60;
pub const PP_FARM_COMFORT_SR_ABOVE: f64 = 0.25;
pub const PP_FARM_MIN_EXPECTED_ACC: f64 = 95.0;
pub const PP_FARM_MAX_DELTA_SR: f64 = 0.35;
pub const PP_FARM_MAX_EFFECTIVE_BPM: f64 = 260.0;
pub const PP_FARM_MAX_BPM_RATIO: f64 = 1.15;
pub const PP_FARM_DT_MAX_LN_RATIO: f64 = 0.12;
pub const DEFAULT_MAX_DURATION_SEC: i32 = 195;
pub const PP_FARM_DEFAULT_TOP1_PP: f64 = 200.0;
pub const PP_FARM_DEFAULT_ACC_320: f64 = 96.0;
pub const PP_FARM_DEFAULT_NOTES_HINT: f64 = 1000.0;

pub const DT_SEARCH_SR_MIN_FACTOR: f64 = 0.65;
pub const DT_SEARCH_SR_MAX_FACTOR: f64 = 0.74;
pub const HT_SEARCH_SR_MIN_FACTOR: f64 = 1.15;
pub const HT_SEARCH_SR_MAX_FACTOR: f64 = 1.45;

pub const EXPECTED_ACC_MIN: f64 = 75.0;
pub const EXPECTED_ACC_MAX: f64 = 99.8;
pub const EXPECTED_ACC_FALLBACK: f64 = 96.0;
pub const EXPECTED_ACC_HARD_PENALTY_SLOPE: f64 = 3.8;
pub const EXPECTED_ACC_EASY_BONUS_SLOPE: f64 = 1.0;

pub const RISK_ACC_CENTER: f64 = 96.5;
pub const RISK_ACC_SLOPE: f64 = 0.08;
pub const RISK_ACC_PENALTY_MAX: f64 = 0.40;
pub const RISK_SR_OFFSET: f64 = 0.10;
pub const RISK_SR_SLOPE: f64 = 0.35;
pub const RISK_SR_PENALTY_MAX: f64 = 0.35;
pub const RISK_MULT_FLOOR: f64 = 0.25;

// --- B2: Push & Rate Adjust thresholds ---
pub const PUSH_RATE_MIN: i32 = 75;
pub const PUSH_RATE_MAX: i32 = 130;
pub const PUSH_RATE_STEP: i32 = 5;

pub const PUSH_STD_ACC_MIN: f64 = 92.0;
pub const PUSH_STD_ACC_MAX: f64 = 95.0;
pub const PUSH_STAMINA_ACC_MIN: f64 = 93.5;
pub const PUSH_STAMINA_ACC_MAX: f64 = 95.5;
pub const PUSH_STAMINA_WARNING_ACC: f64 = 93.0;

pub const DOWNRATE_TRIGGER_ACC: f64 = 92.0;
pub const DOWNRATE_PROMOTE_ACC: f64 = 96.0;
pub const UPRATE_TRIGGER_ACC: f64 = 98.0;
pub const CJ_PROMOTE_ACC: f64 = 97.0;

pub const UPRATE_CAP_STREAM_JS_STAMINA: i32 = 125;
pub const UPRATE_CAP_NO_TRAP_BONUS: i32 = 130;
pub const UPRATE_CAP_SPEED_TECH: i32 = 120;
pub const UPRATE_CAP_CJ_SPEEDJACK: i32 = 115;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PpFarmSrWindows {
    pub top1_pp: f64,
    pub target_pp_min: f64,
    pub target_pp_max: f64,
    pub median_acc_320: f64,
    pub eff_sr_min: f64,
    pub eff_sr_max: f64,
    pub nomod_sr_min: f64,
    pub nomod_sr_max: f64,
    pub dt_sr_min: f64,
    pub dt_sr_max: f64,
    pub ht_sr_min: f64,
    pub ht_sr_max: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PpFarmItem {
    pub beatmap_id: i64,
    pub beatmapset_id: i64,
    pub ranked_status: String,
    pub dominant_style: String,
    pub rate_pct: i32,
    pub rosu_sr: f64,
    pub expected_acc: f64,
    pub potential_pp: f64,
    pub delta_pp: f64,
    pub risk_mult: f64,
    pub rank_score: f64,
    pub drain_sec: f64,
    pub effective_bpm: f64,
    pub ln_ratio: f64,
    pub is_stamina_trap: bool,
    pub in_lazer_library: bool,
    pub is_new_unplayed: bool,
    #[serde(default)]
    pub peer_count: i64,
    #[serde(default)]
    pub dan_label: Option<String>,
    #[serde(default = "default_one_f64")]
    pub replay_fit_mult: f64,
    #[serde(default = "default_one_f64")]
    pub smoothness_mult: f64,
    #[serde(default)]
    pub personal_badge: Option<String>,
    pub meta: Option<BeatmapCacheMeta>,
}

fn default_one_f64() -> f64 {
    1.0
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PpFarmResult {
    pub items: Vec<PpFarmItem>,
    pub windows: PpFarmSrWindows,
    pub needs_scan: bool,
    #[serde(default)]
    pub empty_reason: Option<String>,
    #[serde(default)]
    pub player_dan_regular: Option<String>,
    #[serde(default)]
    pub player_dan_ln: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PushItem {
    pub beatmap_id: i64,
    pub beatmapset_id: i64,
    pub ranked_status: String,
    pub dominant_style: String,
    pub rate_pct: i32,
    pub is_ranked_pp: bool,
    pub push_direction: String, // "downrate" | "native" | "uprate"
    pub rosu_sr: f64,
    pub expected_acc: f64,
    pub ln_ratio: f64,
    pub is_new_unplayed: bool,
    pub dan_label: Option<String>,
    pub potential_pp: f64,
    pub drain_sec: f64,
    pub effective_bpm: f64,
    pub stamina_warning: bool,
    pub is_stamina_trap: bool,
    pub in_lazer_library: bool,
    #[serde(default)]
    pub peer_count: i64,
    pub meta: Option<BeatmapCacheMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PushResult {
    pub target_style: String,
    pub items: Vec<PushItem>,
    pub needs_scan: bool,
}

pub fn is_ranked_or_approved_status(status: &str) -> bool {
    matches!(
        status.trim().to_ascii_lowercase().as_str(),
        "ranked" | "approved" | "1" | "2"
    )
}

pub fn is_ranked_pp(ranked_status: &str, rate_pct: i32) -> bool {
    is_ranked_or_approved_status(ranked_status) && PP_FARM_ALLOWED_RATES.contains(&rate_pct)
}

pub fn max_uprate_for_style(dominant_style: &str, is_stamina_trap: bool) -> i32 {
    match dominant_style.trim().to_ascii_lowercase().as_str() {
        "cj" | "speedjack" => UPRATE_CAP_CJ_SPEEDJACK,
        "speed" | "tech" | "dump" => UPRATE_CAP_SPEED_TECH,
        "stream" | "js" | "hs" | "stamina" | "ln" | "hybrid" => {
            if is_stamina_trap {
                UPRATE_CAP_STREAM_JS_STAMINA
            } else {
                UPRATE_CAP_NO_TRAP_BONUS
            }
        }
        _ => UPRATE_CAP_STREAM_JS_STAMINA,
    }
}

fn percentile_sorted(vals: &mut [f64], q: f64) -> f64 {
    if vals.is_empty() {
        return 0.0;
    }
    vals.sort_by(|a, b| a.total_cmp(b));
    let idx = (((vals.len() - 1) as f64) * q.clamp(0.0, 1.0)).round() as usize;
    vals[idx.min(vals.len() - 1)]
}

fn ln_bucket_simple(ln_ratio: f64) -> u8 {
    if ln_ratio >= 0.45 {
        2 // LN
    } else if ln_ratio >= 0.08 {
        1 // HYBRID
    } else {
        0 // RICE
    }
}

fn ln_bucket_deep(f: &crate::osu_parser::DeepManiaFeatures) -> u8 {
    if f.ln_count_ratio >= 0.45 {
        2 // LN
    } else if f.ln_count_ratio >= 0.25
        || (f.ln_count_ratio >= 0.08
            && (f.hybrid_overlap_ratio >= 0.25 || f.release_on_press_ratio >= 0.30))
    {
        1 // HYBRID
    } else {
        0 // RICE
    }
}

#[allow(dead_code)]
struct PlayerPhysicsBaseline {
    global_p90_nps: f64,
    global_max_nps: f64,
    global_max_cont_s: f64,
    bucket_p90_nps: [f64; 3],
    bucket_count: [usize; 3],
    physics_samples: usize,
    jack_samples: usize,
    fastest_p10_jack_ms: f64,
    cnt_faster_83ms: usize,
    hybrid_count: usize,
    global_sigma_ms: f64,
    global_sigma_count: usize,
    bucket_sigma_ms: [f64; 3],
    bucket_sigma_count: [usize; 3],
}

fn compute_player_physics_baseline(
    top100_scores: &[PlayerScoreRecord],
    beatmaps_by_id: &HashMap<i64, BeatmapRecord>,
    osu_cache_dir: Option<&std::path::Path>,
) -> PlayerPhysicsBaseline {
    let mut g_p90: Vec<f64> = Vec::new();
    let mut g_max: Vec<f64> = Vec::new();
    let mut g_cont: Vec<f64> = Vec::new();
    let mut b_p90: [Vec<f64>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    let mut g_jack: Vec<f64> = Vec::new();
    let mut cnt_faster_83ms = 0usize;
    let mut hybrid_count = 0usize;
    let mut g_sig: Vec<f64> = Vec::new();
    let mut b_sig: [Vec<f64>; 3] = [Vec::new(), Vec::new(), Vec::new()];

    for s in top100_scores {
        if !s.is_top100
            || !s.passed
            || crate::player_profiler::has_disqualifying_mod(&s.mods_json)
        {
            continue;
        }
        let rate_mult = if s.rate_pct > 0 {
            s.rate_pct as f64 / 100.0
        } else {
            1.0
        };
        let bm_opt = beatmaps_by_id.get(&s.beatmap_id);
        let osu_path = bm_opt.map(|b| b.osu_file_path.as_str()).unwrap_or("");
        let deep_opt =
            crate::osu_parser::get_deep_mania_features(s.beatmap_id, osu_path, osu_cache_dir, s.rate_pct);

        if let Some(f) = deep_opt {
            let b_idx = ln_bucket_deep(&f) as usize;
            if b_idx == 1 {
                hybrid_count += 1;
            }
            if f.p90_nps.is_finite() && f.p90_nps > 0.0 {
                g_p90.push(f.p90_nps);
                b_p90[b_idx].push(f.p90_nps);
            }
            if f.max_nps.is_finite() && f.max_nps > 0.0 {
                g_max.push(f.max_nps);
            }
            if f.active_drain_s >= 45.0 && f.max_cont_s.is_finite() && f.max_cont_s > 0.0 {
                g_cont.push(f.max_cont_s);
            }
            if f.p10_dt_col_ms.is_finite() && f.p10_dt_col_ms > 0.0 {
                g_jack.push(f.p10_dt_col_ms);
                if f.p10_dt_col_ms < 83.3 {
                    cnt_faster_83ms += 1;
                }
            }
            let score_acc = if s.is_lazer {
                s.acc_305
            } else {
                crate::player_profiler::compute_classic_acc_from_counts(
                    s.n320, s.n300, s.n200, s.n100, s.n50, s.n_miss,
                )
            };
            if score_acc >= 85.0 && score_acc < 99.95 {
                if let Some(sig) =
                    crate::player_profiler::invert_acc_to_sigma_ms(score_acc, f.od, s.is_lazer)
                {
                    g_sig.push(sig);
                    b_sig[b_idx].push(sig);
                }
            }
        } else if let Some(bm) = bm_opt {
            let b_idx = ln_bucket_simple(bm.ln_ratio) as usize;
            if b_idx == 1 {
                hybrid_count += 1;
            }
            if bm.p90_nps.is_finite() && bm.p90_nps > 0.0 {
                let eff_p90 = bm.p90_nps * rate_mult;
                g_p90.push(eff_p90);
                b_p90[b_idx].push(eff_p90);
            }
            if bm.max_nps.is_finite() && bm.max_nps > 0.0 {
                g_max.push(bm.max_nps * rate_mult);
            }
            let eff_active_drain = if bm.active_drain_sec > 0.0 {
                bm.active_drain_sec / rate_mult
            } else {
                bm.drain_sec / rate_mult
            };
            if eff_active_drain >= 45.0 && bm.max_cont_sec.is_finite() && bm.max_cont_sec > 0.0 {
                g_cont.push(bm.max_cont_sec / rate_mult);
            }
        }
    }

    let mut out = PlayerPhysicsBaseline {
        physics_samples: g_p90.len(),
        jack_samples: g_jack.len(),
        global_p90_nps: percentile_sorted(&mut g_p90, 0.95),
        global_max_nps: percentile_sorted(&mut g_max, 0.95),
        global_max_cont_s: percentile_sorted(&mut g_cont, 0.95),
        bucket_p90_nps: [0.0; 3],
        bucket_count: [0; 3],
        fastest_p10_jack_ms: percentile_sorted(&mut g_jack, 0.05),
        cnt_faster_83ms,
        hybrid_count,
        global_sigma_count: g_sig.len(),
        global_sigma_ms: percentile_sorted(&mut g_sig, 0.50),
        bucket_sigma_ms: [0.0; 3],
        bucket_sigma_count: [0; 3],
    };
    for i in 0..3 {
        out.bucket_count[i] = b_p90[i].len();
        out.bucket_p90_nps[i] = percentile_sorted(&mut b_p90[i], 0.95);
        out.bucket_sigma_count[i] = b_sig[i].len();
        out.bucket_sigma_ms[i] = percentile_sorted(&mut b_sig[i], 0.50);
    }
    out
}

// --- mania-tracker style 4K Regular vs 4K LN Dan estimator ---
// Anchors from Reform 1st/2nd Pack & 4K LN Dan Courses v2 marathon SRs.
const RC_DAN_ANCHORS: [(f64, f64); 20] = [
    (1.0, 3.22), (2.0, 3.64), (3.0, 3.85), (4.0, 4.24), (5.0, 4.53),
    (6.0, 4.57), (7.0, 4.82), (8.0, 5.06), (9.0, 5.33), (10.0, 5.59),
    (11.0, 5.87), (12.0, 6.41), (13.0, 6.52), (14.0, 7.12), (15.0, 7.88),
    (16.0, 8.60), (17.0, 9.30), (18.0, 10.00), (19.0, 10.70), (20.0, 11.40),
];
const LN_DAN_ANCHORS: [(f64, f64); 17] = [
    (1.0, 2.93), (2.0, 3.24), (3.0, 3.85), (4.0, 4.01), (5.0, 4.29),
    (6.0, 4.51), (7.0, 5.22), (8.0, 5.55), (9.0, 6.13), (10.0, 6.71),
    (11.0, 7.27), (12.0, 7.55), (13.0, 7.95), (14.0, 8.43), (15.0, 8.69),
    (16.0, 9.20), (17.0, 9.80),
];

fn sr_to_dan_level(sr: f64, is_ln_ladder: bool) -> f64 {
    if !sr.is_finite() || sr <= 0.0 {
        return 0.0;
    }
    let anchors: &[(f64, f64)] = if is_ln_ladder { &LN_DAN_ANCHORS } else { &RC_DAN_ANCHORS };
    if sr <= anchors[0].1 {
        return (sr / anchors[0].1).clamp(0.1, 1.0);
    }
    for w in anchors.windows(2) {
        if sr <= w[1].1 {
            let span = (w[1].1 - w[0].1).max(0.01);
            return w[0].0 + ((sr - w[0].1) / span) * (w[1].0 - w[0].0);
        }
    }
    let last = anchors[anchors.len() - 1];
    let prev = anchors[anchors.len() - 2];
    let slope = (last.1 - prev.1).max(0.2);
    (last.0 + (sr - last.1) / slope).min(last.0 + 2.0)
}

fn format_dan_level(level: f64, is_ln_ladder: bool) -> String {
    let max_lvl = if is_ln_ladder { 17.0 } else { 20.0 };
    let clamped = level.clamp(1.0, max_lvl);
    let rounded = clamped.round() as i32;
    let diff = clamped - rounded as f64;
    let suffix = if diff <= -0.30 {
        "--"
    } else if diff <= -0.10 {
        "-"
    } else if diff < 0.10 {
        ""
    } else if diff < 0.30 {
        "+"
    } else {
        "++"
    };
    let name = if is_ln_ladder {
        match rounded {
            1 => "1", 2 => "2", 3 => "3", 4 => "4", 5 => "5",
            6 => "6", 7 => "7", 8 => "8", 9 => "9", 10 => "10",
            11 => "Yoake", 12 => "Yuugure", 13 => "Yoru", 14 => "Yami",
            15 => "Yume", 16 => "Yokaze", _ => "Yeehee",
        }
    } else {
        match rounded {
            1 => "1", 2 => "2", 3 => "3", 4 => "4", 5 => "5",
            6 => "6", 7 => "7", 8 => "8", 9 => "9", 10 => "10",
            11 => "Alpha", 12 => "Beta", 13 => "Gamma", 14 => "Delta",
            15 => "Epsilon", 16 => "Zeta", 17 => "Eta", 18 => "Theta",
            19 => "Iota", _ => "Kappa",
        }
    };
    let prefix = if is_ln_ladder { "LN" } else { "RC" };
    format!("{prefix} ~{name}{suffix}")
}

fn interp_dan_anchors(anchors: &[(f64, f64)], at: f64) -> f64 {
    if anchors.is_empty() { return 0.0; }
    if at <= anchors[0].0 { return anchors[0].1; }
    for w in anchors.windows(2) {
        if at <= w[1].0 {
            let span = w[1].0 - w[0].0;
            let t = if span > 0.0 { (at - w[0].0) / span } else { 1.0 };
            return w[0].1 + (w[1].1 - w[0].1) * t;
        }
    }
    anchors[anchors.len() - 1].1
}

/// Exact 4K curve ported from vendor/mania-tracker/algorithms/player/dan-credit.ts
pub(crate) const RC_DAN_PASS_BAR_ACC_305: f64 = 95.5;
pub(crate) const LN_DAN_PASS_BAR_ACC_305: f64 = 97.0;

pub(crate) fn credit_dan_pass_for_tile(
    base_level: f64,
    acc_pct: f64,
    is_ln_ladder: bool,
    primary_tile: Option<&str>,
) -> Option<f64> {
    const RC_ABOVE: [(f64, f64); 6] = [(0.0, 0.0), (0.25, 0.0), (0.675, 0.2), (0.75, 0.7), (0.875, 1.1), (1.0, 1.5)];
    const RC_BELOW: [(f64, f64); 4] = [(0.0, 0.0), (0.2, -0.5075), (0.8, -1.25), (1.0, -1.5)];
    const LN_4K_ABOVE: [(f64, f64); 6] = [(0.0, 0.0), (0.01, 0.0), (0.015, 0.15), (0.02, 0.3), (0.025, 0.5), (0.027, 0.7)];
    const LN_4K_BELOW: [(f64, f64); 5] = [(0.0, 0.0), (1.0 / 6.0, -0.5075), (4.0 / 6.0, -1.25), (5.0 / 6.0, -1.5), (1.0, -1.75)];
    let pass_bar = if is_ln_ladder { LN_DAN_PASS_BAR_ACC_305 } else { RC_DAN_PASS_BAR_ACC_305 };
    let below_window = if is_ln_ladder { 6.0 } else { 5.0 };
    let delta = acc_pct - pass_bar;
    if delta < -below_window - 1e-6 { return None; }
    let offset = if delta < -1e-6 {
        let s = (-delta / below_window).clamp(0.0, 1.0);
        if is_ln_ladder { interp_dan_anchors(&LN_4K_BELOW, s) } else { interp_dan_anchors(&RC_BELOW, s) }
    } else if is_ln_ladder {
        interp_dan_anchors(&LN_4K_ABOVE, (delta / 100.0).max(0.0))
    } else {
        // Uniform -0.50 pp shift for acc_305: 90.50% floor, 95.50% pass bar, 96.50% plateau end, 99.50% cap.
        let t = (delta / 4.0).clamp(0.0, 1.0);
        let is_jack = primary_tile.map(|tk| matches!(tk.trim().to_ascii_lowercase().as_str(), "jack" | "cj" | "speedjack")).unwrap_or(false);
        interp_dan_anchors(&RC_ABOVE, t) * if is_jack { 0.5 } else { 1.0 }
    };
    let ceiling = if is_ln_ladder { 17.0 } else { 20.0 };
    Some((base_level + offset).clamp(0.5, ceiling))
}

fn credit_dan_pass(base_level: f64, acc_pct: f64, is_ln_ladder: bool) -> Option<f64> {
    credit_dan_pass_for_tile(base_level, acc_pct, is_ln_ladder, None)
}

fn aggregate_top20_dan(mut passes: Vec<f64>) -> Option<f64> {
    if passes.len() < 4 {
        return None;
    }
    passes.sort_by(|a, b| b.total_cmp(a));
    let top5_n = passes.len().min(5);
    let top5_avg = passes[..top5_n].iter().sum::<f64>() / top5_n as f64;
    let mut filtered: Vec<f64> = passes
        .iter()
        .copied()
        .filter(|&v| v >= top5_avg - 5.0)
        .collect();
    if filtered.len() < 4 {
        filtered = passes;
    }
    filtered.truncate(20);
    Some(filtered.iter().sum::<f64>() / filtered.len() as f64)
}

fn dan_skill_bucket(style: &str) -> &'static str {
    match style.trim().to_ascii_lowercase().as_str() {
        "cj" | "speedjack" => "jack",
        "tech" | "sv" | "dump" | "hybrid" | "ln" => "tech",
        "stamina" => "stamina",
        _ => "speed",
    }
}

fn compute_player_dans(
    top100_scores: &[PlayerScoreRecord],
    beatmaps_by_id: &HashMap<i64, BeatmapRecord>,
    metrics_map: &HashMap<(i64, i32), BeatmapRateMetricsRecord>,
    osu_cache_dir: Option<&std::path::Path>,
) -> (Option<String>, Option<String>, Option<f64>, Option<f64>) {
    let mut best_rc_by_map: HashMap<i64, (f64, &'static str)> = HashMap::new();
    let mut best_ln_by_map: HashMap<i64, f64> = HashMap::new();

    for s in top100_scores {
        if !s.passed || crate::player_profiler::has_disqualifying_mod(&s.mods_json) {
            continue;
        }
        let Some(bm) = beatmaps_by_id.get(&s.beatmap_id) else {
            continue;
        };
        let Some(mr) = metrics_map
            .get(&(s.beatmap_id, s.rate_pct))
            .or_else(|| if s.rate_pct == 100 { metrics_map.get(&(s.beatmap_id, 100)) } else { None })
        else {
            continue;
        };
        if mr.rosu_sr <= 0.0 {
            continue;
        }
        let deep_opt = crate::osu_parser::get_deep_mania_features(
            s.beatmap_id,
            &bm.osu_file_path,
            osu_cache_dir,
            s.rate_pct,
        );
        let is_ln_ladder = deep_opt
            .map(|f| f.ln_count_ratio * (1.0 - f.short_ln_ratio_100ms) >= 0.45)
            .unwrap_or(bm.ln_ratio >= 0.45);
        let base_lvl = sr_to_dan_level(mr.rosu_sr, is_ln_ladder);
        let acc_for_dan = s.acc_305;
        let Some(credited) = credit_dan_pass(base_lvl, acc_for_dan, is_ln_ladder) else {
            continue;
        };
        if is_ln_ladder {
            best_ln_by_map
                .entry(s.beatmap_id)
                .and_modify(|v| *v = v.max(credited))
                .or_insert(credited);
        } else {
            let sk = dan_skill_bucket(&bm.dominant_style);
            best_rc_by_map
                .entry(s.beatmap_id)
                .and_modify(|v| {
                    if credited > v.0 {
                        *v = (credited, sk);
                    }
                })
                .or_insert((credited, sk));
        }
    }

    let ln_lvl = aggregate_top20_dan(best_ln_by_map.into_values().collect());
    let ln_dan = ln_lvl.map(|lvl| format_dan_level(lvl, true));

    let mut by_skill: HashMap<&'static str, Vec<f64>> = HashMap::new();
    let mut all_rc: Vec<f64> = Vec::new();
    for (lvl, sk) in best_rc_by_map.into_values() {
        all_rc.push(lvl);
        by_skill.entry(sk).or_default().push(lvl);
    }
    let mut skill_dans: Vec<f64> = Vec::new();
    for vals in by_skill.into_values() {
        if let Some(d) = aggregate_top20_dan(vals) {
            skill_dans.push(d);
        }
    }
    let rc_lvl = if skill_dans.len() >= 2 {
        Some(skill_dans.iter().sum::<f64>() / skill_dans.len() as f64)
    } else {
        aggregate_top20_dan(all_rc)
    };
    let rc_dan = rc_lvl.map(|lvl| format_dan_level(lvl, false));

    (rc_dan, ln_dan, rc_lvl, ln_lvl)
}


struct RealDanProfile {
    rc_label: Option<String>,
    ln_label: Option<String>,
    rc_top100: Option<f64>,
    ln_top100: Option<f64>,
    rc_recent: Option<f64>,
    ln_recent: Option<f64>,
    rc_by_tile: HashMap<String, f64>,
    using_real_engine: bool,
}

fn capitalize_first(s: &str) -> String {
    let mut chars = s.chars();
    match chars.next() {
        None => String::new(),
        Some(c) => c.to_uppercase().collect::<String>() + chars.as_str(),
    }
}

fn strip_ordinal_tier(s: &str) -> String {
    let (tilde, rest) = match s.strip_prefix('~') {
        Some(r) => ("~", r),
        None => ("", s),
    };
    for (ord, num) in [
        ("10th", "10"),
        ("1st", "1"),
        ("2nd", "2"),
        ("3rd", "3"),
        ("4th", "4"),
        ("5th", "5"),
        ("6th", "6"),
        ("7th", "7"),
        ("8th", "8"),
        ("9th", "9"),
    ] {
        if let Some(suf) = rest.strip_prefix(ord) {
            if suf.is_empty() || suf.starts_with(['+', '-']) {
                return format!("{tilde}{num}{suf}");
            }
        }
    }
    s.to_string()
}

pub fn pretty_dan_name(raw_name: &str, is_ln: bool) -> String {
    let mut trimmed = raw_name.trim();
    if let Some(rest) = trimmed.strip_prefix("RC ") {
        trimmed = rest.trim();
    } else if let Some(rest) = trimmed.strip_prefix("LN ") {
        trimmed = rest.trim();
    }
    let cleaned = strip_ordinal_tier(trimmed);
    let trimmed = cleaned.as_str();
    let mapped = if is_ln {
        let prefixes = [
            ("11", "Yoake"),
            ("12", "Yuugure"),
            ("13", "Yoru"),
            ("14", "Yami"),
            ("15", "Yume"),
            ("16", "Yokaze"),
        ];
        let mut out = None;
        for (num, name) in prefixes {
            if let Some(suf) = trimmed.strip_prefix(num) {
                if suf.is_empty() || suf.starts_with(['+', '-']) {
                    out = Some(format!("{name}{suf}"));
                    break;
                }
            }
        }
        out.unwrap_or_else(|| capitalize_first(trimmed))
    } else {
        capitalize_first(trimmed)
    };
    if is_ln {
        format!("LN {mapped}")
    } else {
        format!("RC {mapped}")
    }
}

pub fn format_unified_dan_num(lvl: f64, is_ln: bool) -> String {
    let max_tier = if is_ln { 16.0 } else { 20.0 };
    let clamped = lvl.clamp(1.0, max_tier);
    let tier = clamped.round() as i32;
    let frac = clamped - tier as f64;
    let suf = if frac >= 0.30 {
        "++"
    } else if frac >= 0.09 {
        "+"
    } else if frac <= -0.30 {
        "--"
    } else if frac <= -0.09 {
        "-"
    } else {
        ""
    };
    let base = if is_ln {
        match tier {
            1..=10 => tier.to_string(),
            11 => "Yoake".to_string(),
            12 => "Yuugure".to_string(),
            13 => "Yoru".to_string(),
            14 => "Yami".to_string(),
            15 => "Yume".to_string(),
            _ => "Yokaze".to_string(),
        }
    } else {
        match tier {
            1..=10 => tier.to_string(),
            11 => "Alpha".to_string(),
            12 => "Beta".to_string(),
            13 => "Gamma".to_string(),
            14 => "Delta".to_string(),
            15 => "Epsilon".to_string(),
            16 => "Zeta".to_string(),
            17 => "Eta".to_string(),
            18 => "Theta".to_string(),
            19 => "Iota".to_string(),
            _ => "Kappa".to_string(),
        }
    };
    format!("{} {base}{suf}", if is_ln { "LN" } else { "RC" })
}

fn nearest_dan_label(lvl: f64, is_ln: bool, _samples: &[(f64, String)]) -> String {
    format!("{} ({:.2})", format_unified_dan_num(lvl, is_ln), lvl)
}

pub(crate) fn compute_cached_dan_summary_with_cache(
    db: &Database,
    all_scores: &[PlayerScoreRecord],
    beatmaps_by_id: &HashMap<i64, BeatmapRecord>,
    osu_cache_dir: Option<&std::path::Path>,
    dan_cache: &mut HashMap<(i64, i32), crate::db::DanEstimateRecord>,
) -> Option<(Option<(f64, String)>, Option<(f64, String)>)> {
    let p = compute_real_dan_profile(db, all_scores, beatmaps_by_id, osu_cache_dir, dan_cache);
    if !p.using_real_engine { return None; }
    let rc = p.rc_top100.map(|v| (v, format_unified_dan_num(v, false)));
    let ln = p.ln_top100.map(|v| (v, format_unified_dan_num(v, true)));
    Some((rc, ln))
}

#[allow(dead_code)]
pub(crate) fn compute_cached_dan_summary(
    db: &Database,
    all_scores: &[PlayerScoreRecord],
    beatmaps_by_id: &HashMap<i64, BeatmapRecord>,
    dan_cache: &mut HashMap<(i64, i32), crate::db::DanEstimateRecord>,
) -> Option<(Option<(f64, String)>, Option<(f64, String)>)> {
    compute_cached_dan_summary_with_cache(db, all_scores, beatmaps_by_id, None, dan_cache)
}

fn compute_real_dan_profile(
    db: &Database,
    all_scores: &[PlayerScoreRecord],
    beatmaps_by_id: &HashMap<i64, BeatmapRecord>,
    osu_cache_dir: Option<&std::path::Path>,
    dan_cache: &mut HashMap<(i64, i32), crate::db::DanEstimateRecord>,
) -> RealDanProfile {
    let mut best_rc_by_map: HashMap<i64, (f64, String)> = HashMap::new();
    let mut best_ln_by_map: HashMap<i64, f64> = HashMap::new();
    let mut rc_samples: Vec<(f64, String)> = Vec::new();
    let mut ln_samples: Vec<(f64, String)> = Vec::new();
    let mut recent_rc_vals: Vec<(i64, f64)> = Vec::new();
    let mut recent_ln_vals: Vec<(i64, f64)> = Vec::new();
    let mut real_count = 0usize;
    let mut score_budget = 220usize;

    let now_ts = chrono::Utc::now().timestamp();
    let cutoff_21d = now_ts - 21 * 86_400;

    // Include ALL valid passed scores (no Top 100 ceiling)
    let mut ordered: Vec<&PlayerScoreRecord> = all_scores
        .iter()
        .filter(|s| s.passed && !crate::player_profiler::has_disqualifying_mod(&s.mods_json))
        .collect();
    ordered.sort_by(|a, b| b.is_top100.cmp(&a.is_top100).then_with(|| b.played_at.cmp(&a.played_at)));
    ordered.truncate(1000);

    for s in ordered {
        let Some(bm) = beatmaps_by_id.get(&s.beatmap_id) else { continue; };
        let od = crate::dan_engine::parse_played_od_from_mods(&s.mods_json);
        let Some(d) = crate::dan_engine::get_or_compute_dan(
            db, s.beatmap_id, &bm.osu_file_path, osu_cache_dir, s.rate_pct, od, dan_cache, &mut score_budget,
        ) else { continue; };
        real_count += 1;
        let is_ln = d.family == "ln" || (bm.ln_ratio >= 0.45 && d.ln_raw_dan.is_some());
        let (eff_raw_dan, eff_disp_name) = if is_ln && d.family != "ln" {
            (d.ln_raw_dan.unwrap_or(d.raw_dan), d.ln_display_name.as_deref().unwrap_or(&d.display_name))
        } else {
            (d.raw_dan, d.display_name.as_str())
        };
        if is_ln { ln_samples.push((eff_raw_dan, eff_disp_name.to_string())); }
        else { rc_samples.push((eff_raw_dan, eff_disp_name.to_string())); }
        let acc_for_dan = s.acc_305;
        let tile = if is_ln {
            String::new()
        } else if d.primary_tile.is_empty() {
            dan_skill_bucket(&bm.dominant_style).to_string()
        } else {
            d.primary_tile.to_ascii_lowercase()
        };
        let Some(credited) = credit_dan_pass_for_tile(eff_raw_dan, acc_for_dan, is_ln, if is_ln { None } else { Some(tile.as_str()) }) else { continue; };
        if is_ln {
            best_ln_by_map.entry(s.beatmap_id).and_modify(|v| *v = v.max(credited)).or_insert(credited);
            recent_ln_vals.push((s.played_at, credited));
        } else {
            best_rc_by_map.entry(s.beatmap_id).and_modify(|v| { if credited > v.0 { *v = (credited, tile.clone()); } }).or_insert((credited, tile));
            recent_rc_vals.push((s.played_at, credited));
        }
    }

    if real_count < 4 {
        return RealDanProfile {
            rc_label: None,
            ln_label: None,
            rc_top100: None,
            ln_top100: None,
            rc_recent: None,
            ln_recent: None,
            rc_by_tile: HashMap::new(),
            using_real_engine: false,
        };
    }

    let ln_top100 = aggregate_top20_dan(best_ln_by_map.into_values().collect());
    let mut by_tile: HashMap<String, Vec<f64>> = HashMap::new();
    let mut all_rc: Vec<f64> = Vec::new();
    for (lvl, tile) in best_rc_by_map.into_values() {
        all_rc.push(lvl);
        by_tile.entry(tile).or_default().push(lvl);
    }
    let mut rc_by_tile: HashMap<String, f64> = HashMap::new();
    let mut tile_dans: Vec<f64> = Vec::new();
    for (tile, vals) in by_tile {
        if let Some(d) = aggregate_top20_dan(vals) {
            rc_by_tile.insert(tile, d);
            tile_dans.push(d);
        }
    }
    let rc_top100 = if tile_dans.len() >= 2 {
        Some(tile_dans.iter().sum::<f64>() / tile_dans.len() as f64)
    } else {
        aggregate_top20_dan(all_rc)
    };

    let recent_median = |vals: &[(i64, f64)]| -> Option<f64> {
        let mut r21: Vec<f64> = vals
            .iter()
            .filter(|(ts, _)| *ts >= cutoff_21d)
            .map(|(_, v)| *v)
            .collect();
        if r21.len() >= 4 {
            return Some(median_sorted(&mut r21));
        }
        let mut by_ts: Vec<(i64, f64)> = vals.to_vec();
        by_ts.sort_by(|a, b| b.0.cmp(&a.0));
        let mut fallback: Vec<f64> = by_ts.into_iter().take(25).map(|(_, v)| v).collect();
        if fallback.len() >= 4 {
            Some(median_sorted(&mut fallback))
        } else {
            None
        }
    };

    let rc_recent = recent_median(&recent_rc_vals);
    let ln_recent = recent_median(&recent_ln_vals);

    let rc_label = rc_top100.map(|lvl| nearest_dan_label(lvl, false, &rc_samples));
    let ln_label = ln_top100.map(|lvl| nearest_dan_label(lvl, true, &ln_samples));

    RealDanProfile {
        rc_label,
        ln_label,
        rc_top100,
        ln_top100,
        rc_recent,
        ln_recent,
        rc_by_tile,
        using_real_engine: true,
    }
}
fn median_sorted(vals: &mut [f64]) -> f64 {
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

pub fn compute_top100_median_acc_320(scores: &[PlayerScoreRecord]) -> f64 {
    let mut accs: Vec<f64> = scores
        .iter()
        .filter(|s| s.is_top100 && s.acc_320.is_finite() && s.acc_320 > 0.0)
        .map(|s| s.acc_320)
        .collect();
    if accs.is_empty() {
        PP_FARM_DEFAULT_ACC_320
    } else {
        median_sorted(&mut accs)
    }
}

pub fn compute_top100_median_acc_305(scores: &[PlayerScoreRecord]) -> f64 {
    let mut accs: Vec<f64> = scores
        .iter()
        .filter(|s| s.is_top100 && s.acc_305.is_finite() && s.acc_305 > 0.0)
        .map(|s| s.acc_305)
        .collect();
    if accs.is_empty() {
        EXPECTED_ACC_FALLBACK
    } else {
        median_sorted(&mut accs)
    }
}

pub fn invert_pp_to_sr(target_pp: f64, acc_320: f64, notes: f64, mod_mult: f64) -> f64 {
    let acc_term = (5.0 * (acc_320 / 100.0) - 4.0).max(0.05);
    let notes_term = 1.0 + 0.1 * (notes.max(0.0) / 1500.0).min(1.0);
    let denom = (8.0 * acc_term * notes_term * mod_mult.max(0.1)).max(1e-6);
    let base = (target_pp.max(0.0) / denom).powf(1.0 / 2.2).max(0.05);
    0.15 + base
}

pub fn compute_effective_player_comfort(
    global_comfort: f64,
    profiles: &[SkillProfileRecord],
) -> Option<f64> {
    let mut weighted_sum = 0.0;
    let mut weight_total = 0.0;
    for p in profiles {
        if p.is_estimated || p.sample_count <= 0 || p.comfort_level <= 0.0 {
            continue;
        }
        let lower = p.skill_name.to_ascii_lowercase();
        if lower == "sv" || lower == "dump" {
            continue;
        }
        let w = p.sample_count as f64;
        weighted_sum += p.comfort_level * w;
        weight_total += w;
    }
    let weighted_skill = if weight_total > 0.0 {
        weighted_sum / weight_total
    } else {
        0.0
    };

    if global_comfort > 0.0 && weighted_skill > 0.0 {
        Some(0.6 * global_comfort + 0.4 * weighted_skill)
    } else if global_comfort > 0.0 {
        Some(global_comfort)
    } else if weighted_skill > 0.0 {
        Some(weighted_skill)
    } else {
        None
    }
}

pub fn compute_pp_farm_sr_windows_for_comfort(
    top1_pp: f64,
    median_acc_320: f64,
    notes_hint: f64,
    comfort_sr: Option<f64>,
) -> PpFarmSrWindows {
    let base_top1 = if top1_pp.is_finite() && top1_pp > 0.0 {
        top1_pp
    } else {
        PP_FARM_DEFAULT_TOP1_PP
    };
    let target_pp_min = base_top1 * PP_FARM_MIN_RATIO;
    let target_pp_max = base_top1 * PP_FARM_MAX_RATIO;

    let (eff_sr_min, eff_sr_max) = match comfort_sr {
        Some(c) if c.is_finite() && c > 0.0 => {
            let lo = (c - PP_FARM_COMFORT_SR_BELOW).max(0.5);
            let hi = (c + PP_FARM_COMFORT_SR_ABOVE).max(lo + 0.25);
            (lo, hi)
        }
        _ => {
            let safe_acc = median_acc_320.clamp(PP_FARM_MIN_EXPECTED_ACC, 99.0);
            let lo = invert_pp_to_sr(target_pp_min, safe_acc, notes_hint, 1.0);
            let hi = invert_pp_to_sr(target_pp_max, safe_acc, notes_hint, 1.0).max(lo + 0.25);
            (lo, hi)
        }
    };

    PpFarmSrWindows {
        top1_pp: base_top1,
        target_pp_min,
        target_pp_max,
        median_acc_320,
        eff_sr_min,
        eff_sr_max,
        nomod_sr_min: eff_sr_min,
        nomod_sr_max: eff_sr_max,
        dt_sr_min: eff_sr_min * DT_SEARCH_SR_MIN_FACTOR,
        dt_sr_max: eff_sr_max * DT_SEARCH_SR_MAX_FACTOR,
        ht_sr_min: eff_sr_min * HT_SEARCH_SR_MIN_FACTOR,
        ht_sr_max: eff_sr_max * HT_SEARCH_SR_MAX_FACTOR,
    }
}

#[allow(dead_code)]
pub fn compute_pp_farm_sr_windows(
    top1_pp: f64,
    median_acc_320: f64,
    notes_hint: f64,
) -> PpFarmSrWindows {
    compute_pp_farm_sr_windows_for_comfort(top1_pp, median_acc_320, notes_hint, None)
}

pub fn compute_global_comfort(
    scores: &[PlayerScoreRecord],
    metrics_by_map: &HashMap<(i64, i32), BeatmapRateMetricsRecord>,
) -> f64 {
    let mut srs: Vec<f64> = scores
        .iter()
        .filter(|s| s.is_top100 && !crate::player_profiler::has_disqualifying_mod(&s.mods_json))
        .filter_map(|s| {
            metrics_by_map
                .get(&(s.beatmap_id, s.rate_pct))
                .or_else(|| if s.rate_pct == 100 { metrics_by_map.get(&(s.beatmap_id, 100)) } else { None })
                .map(|m| m.rosu_sr)
        })
        .filter(|sr| sr.is_finite() && *sr > 0.0)
        .collect();
    median_sorted(&mut srs)
}

pub fn resolve_style_comfort_and_base_acc(
    dominant_style: &str,
    profiles: &[SkillProfileRecord],
    global_comfort: f64,
    top100_acc_305_fallback: f64,
) -> (f64, f64) {
    let prof = profiles
        .iter()
        .find(|p| p.skill_name.eq_ignore_ascii_case(dominant_style));

    let style_comfort = match prof {
        Some(p) if !p.is_estimated && p.comfort_level > 0.0 => p.comfort_level,
        Some(p) if p.comfort_level > 0.0 => p.comfort_level,
        Some(_p) if global_comfort > 0.0 => global_comfort,
        _ if global_comfort > 0.0 => global_comfort,
        _ => 3.5,
    };

    let base_acc = match prof {
        Some(p) if p.sample_count > 0 && p.median_acc_305 > 0.0 => p.median_acc_305,
        _ if top100_acc_305_fallback > 0.0 => top100_acc_305_fallback,
        _ => EXPECTED_ACC_FALLBACK,
    };

    (style_comfort, base_acc)
}

pub fn compute_expected_acc(base_acc: f64, rosu_sr: f64, style_comfort: f64) -> f64 {
    let delta_sr = rosu_sr - style_comfort;
    (base_acc
        - delta_sr.max(0.0) * EXPECTED_ACC_HARD_PENALTY_SLOPE
        + (-delta_sr).max(0.0) * EXPECTED_ACC_EASY_BONUS_SLOPE)
        .clamp(EXPECTED_ACC_MIN, EXPECTED_ACC_MAX)
}

pub fn compute_risk_mult(expected_acc: f64, rosu_sr: f64, style_comfort: f64) -> f64 {
    let acc_pen = ((RISK_ACC_CENTER - expected_acc) * RISK_ACC_SLOPE).clamp(0.0, RISK_ACC_PENALTY_MAX);
    let sr_pen = ((rosu_sr - style_comfort - RISK_SR_OFFSET) * RISK_SR_SLOPE)
        .clamp(0.0, RISK_SR_PENALTY_MAX);
    (1.0 - acc_pen - sr_pen).max(RISK_MULT_FLOOR)
}

pub fn compute_pp_farm_rank_score(
    delta_pp: f64,
    potential_pp: f64,
    expected_acc: f64,
    risk_mult: f64,
) -> f64 {
    // Smooth curve aligned with real record accuracy (top plays at ~93.5–95%+ acc):
    // no steep cliff at 96.0%, gentle slope between 93.5–96.0%, steeper drop below 93.5%.
    let s_rank_mult = if expected_acc >= 96.0 {
        1.0 + ((expected_acc - 96.0).min(3.0) * 0.05)
    } else if expected_acc >= 93.5 {
        0.90 + (expected_acc - 93.5) * 0.04
    } else {
        (0.90 - (93.5 - expected_acc) * 0.14).clamp(0.45, 0.90)
    };
    delta_pp * risk_mult * s_rank_mult + potential_pp * 1e-4 * s_rank_mult
}

pub const REPLAY_FIT_MIN: f64 = 0.60;
pub const REPLAY_FIT_MAX: f64 = 1.30;
pub const PERSONAL_BADGE_THRESHOLD: f64 = 1.12;
pub const SMOOTHNESS_SPIKE_RATIO_THRESHOLD: f64 = 2.20;
pub const SMOOTHNESS_MISSING_EXACT_DAN_MULT: f64 = 0.85;

pub fn compute_candidate_style_weights(
    resolved_style: &str,
    msd_json: Option<&str>,
    ln_ratio: f64,
) -> Vec<(String, f64)> {
    let mix = crate::dan_engine::compute_style_mix(msd_json, None, ln_ratio, 4);
    if !mix.is_empty() {
        let mut weights: Vec<(String, f64)> = mix
            .into_iter()
            .map(|e| (crate::replay_diag::normalize_pattern_key(&e.key).to_string(), e.pct / 100.0))
            .collect();
        if ln_ratio >= 0.45 {
            let ln_target = ln_ratio.clamp(0.50, 0.85);
            let rem = (1.0 - ln_target).max(0.0);
            let mut other_sum = 0.0;
            for (k, w) in &weights {
                if k != "ln" {
                    other_sum += *w;
                }
            }
            let mut blended = vec![("ln".to_string(), ln_target)];
            if other_sum > 0.0 && rem > 0.0 {
                for (k, w) in weights {
                    if k != "ln" {
                        blended.push((k, (w / other_sum) * rem));
                    }
                }
            }
            return blended;
        }
        let sum: f64 = weights.iter().map(|(_, w)| *w).sum();
        if sum > 0.0 {
            for (_, w) in &mut weights {
                *w /= sum;
            }
            return weights;
        }
    }
    let key = if ln_ratio >= 0.45 {
        "ln"
    } else {
        crate::replay_diag::normalize_pattern_key(resolved_style)
    };
    vec![(key.to_string(), 1.0)]
}

/// Computes bounded personal replay-fit multiplier in `[0.60, 1.30]`.
/// - Bonuses apply for strong/clean styles (low weighted `bursts_per_100_windows` + high comfort/acc).
/// - Penalties (high bursts/100 and active `ln_release_issue` on `ln_ratio >= 0.25`) apply ONLY when
///   `allow_style_penalty` is true (i.e. `style_filter == "all"`).
pub fn compute_replay_fit_mult(
    fit: &crate::replay_diag::ReplayPersonalFitProfile,
    style_weights: &[(String, f64)],
    ln_ratio: f64,
    profiles: &[SkillProfileRecord],
    global_acc_ref: f64,
    allow_style_penalty: bool,
) -> f64 {
    if fit.analyzed_plays < 3 || style_weights.is_empty() {
        return 1.0;
    }
    let mut weighted_delta = 0.0_f64;
    let mut total_w = 0.0_f64;
    for (skill_key, w) in style_weights {
        if !w.is_finite() || *w <= 0.0 {
            continue;
        }
        total_w += *w;
        let rel_opt = fit.pattern_rel_ratio.get(skill_key).copied();
        let win_cnt = fit.pattern_windows.get(skill_key).copied().unwrap_or(0);
        let pat_acc = fit.pattern_avg_acc.get(skill_key).copied().unwrap_or(0.0);
        let prof_acc = profiles
            .iter()
            .find(|p| crate::replay_diag::normalize_pattern_key(&p.skill_name) == skill_key.as_str())
            .filter(|p| p.sample_count > 0 && p.median_acc_305 > 0.0)
            .map(|p| p.median_acc_305)
            .unwrap_or(global_acc_ref);

        let conf = if win_cnt >= 6 {
            1.0
        } else if win_cnt > 0 {
            (win_cnt as f64 / 6.0).clamp(0.25, 1.0)
        } else {
            0.35
        };

        let mut delta = 0.0_f64;
        if let Some(rel) = rel_opt {
            if rel <= 0.85 {
                let clean = ((0.95 - rel) / 0.95).clamp(0.0, 1.0);
                let acc_bonus = ((prof_acc - global_acc_ref) * 0.03).clamp(-0.01, 0.07);
                let pat_acc_bonus = if fit.avg_windows_acc > 0.0 && pat_acc > 0.0 {
                    ((pat_acc - fit.avg_windows_acc) * 0.03).clamp(0.0, 0.06)
                } else {
                    0.0
                };
                delta += (clean * 0.22 + acc_bonus + pat_acc_bonus) * conf;
            } else if allow_style_penalty && rel > 1.05 {
                delta -= ((rel - 1.05) * 0.16).clamp(0.0, 0.28) * conf;
            }
        } else if prof_acc > global_acc_ref + 0.3 {
            delta += ((prof_acc - global_acc_ref) * 0.03).clamp(0.0, 0.06);
        }
        weighted_delta += delta * *w;
    }

    let base_mult = if total_w > 0.0 {
        1.0 + (weighted_delta / total_w)
    } else {
        1.0
    };

    let ln_pen = if allow_style_penalty
        && ln_ratio >= crate::replay_diag::LN_ISSUE_MIN_RATIO
        && fit.ln_release_issue
    {
        let ratio_scale = ((ln_ratio - 0.20) / 0.60).clamp(0.35, 1.0);
        let sev = (0.08 + 0.08 * fit.ln_release_severity.clamp(0.0, 1.0)) * ratio_scale;
        (1.0 - sev).clamp(0.80, 1.0)
    } else {
        1.0
    };

    (base_mult.clamp(REPLAY_FIT_MIN, REPLAY_FIT_MAX) * ln_pen).clamp(REPLAY_FIT_MIN, REPLAY_FIT_MAX)
}

/// Computes smoothness & confidence multiplier for `PP Farm -> Pode mnie`:
/// - Penalizes extreme density spikes (`max_nps / p50_nps > 2.2`, e.g. 2.58x -> ~0.78).
/// - Slightly penalizes candidates missing exact `dan_estimates_cache` for the target `rate_pct` (`×0.85`).
pub fn compute_comfort_smoothness_mult(
    p50_nps: f64,
    max_nps: f64,
    has_exact_dan: bool,
) -> f64 {
    let spike_mult = if p50_nps.is_finite() && p50_nps > 0.5 && max_nps.is_finite() && max_nps > 0.0 {
        let ratio = max_nps / p50_nps;
        if ratio > SMOOTHNESS_SPIKE_RATIO_THRESHOLD {
            let pen = ((ratio - SMOOTHNESS_SPIKE_RATIO_THRESHOLD) * 0.45 + 0.05).clamp(0.08, 0.30);
            1.0 - pen
        } else {
            1.0
        }
    } else {
        1.0
    };
    let dan_conf_mult = if has_exact_dan {
        1.0
    } else {
        SMOOTHNESS_MISSING_EXACT_DAN_MULT
    };
    (spike_mult * dan_conf_mult).clamp(0.55, 1.0)
}

fn resolve_style_comfort_bpm(
    dominant_style: &str,
    profiles: &[SkillProfileRecord],
    fallback_bpm: f64,
) -> f64 {
    let prof = profiles
        .iter()
        .find(|p| p.skill_name.eq_ignore_ascii_case(dominant_style));
    match prof {
        Some(p) if !p.is_estimated && p.comfort_bpm > 0.0 => p.comfort_bpm,
        Some(_p) if fallback_bpm > 0.0 => fallback_bpm,
        Some(p) if p.comfort_bpm > 0.0 => p.comfort_bpm,
        _ if fallback_bpm > 0.0 => fallback_bpm,
        _ => 160.0,
    }
}

fn weighted_top100_sum(mut pps: Vec<f64>) -> f64 {
    pps.sort_by(|a, b| b.total_cmp(a));
    pps.truncate(100);
    pps.iter()
        .enumerate()
        .map(|(i, &pp)| pp * TOP100_WEIGHT_DECAY.powi(i as i32))
        .sum()
}

pub fn compute_delta_pp(
    top100_scores: &[PlayerScoreRecord],
    beatmap_id: i64,
    candidate_pp: f64,
) -> f64 {
    if !candidate_pp.is_finite() || candidate_pp <= 0.0 {
        return 0.0;
    }
    let old_pps: Vec<f64> = top100_scores
        .iter()
        .filter(|s| s.is_top100)
        .filter_map(|s| s.pp_official)
        .filter(|pp| pp.is_finite() && *pp > 0.0)
        .collect();
    let old_sum = weighted_top100_sum(old_pps);

    let mut new_pps: Vec<f64> = top100_scores
        .iter()
        .filter(|s| s.is_top100 && s.beatmap_id != beatmap_id)
        .filter_map(|s| s.pp_official)
        .filter(|pp| pp.is_finite() && *pp > 0.0)
        .collect();
    new_pps.push(candidate_pp);
    let new_sum = weighted_top100_sum(new_pps);

    (new_sum - old_sum).max(0.0)
}

#[allow(dead_code)]
pub fn recommend_pp_farm(
    db: &Database,
    only_new_unplayed: bool,
    include_stamina_traps: bool,
    style_filter: Option<&str>,
    limit: usize,
) -> Result<PpFarmResult, String> {
    recommend_pp_farm_filtered(
        db,
        only_new_unplayed,
        include_stamina_traps,
        style_filter,
        None,
        limit,
    )
}

pub fn recommend_pp_farm_filtered(
    db: &Database,
    only_new_unplayed: bool,
    include_stamina_traps: bool,
    style_filter: Option<&str>,
    max_ln_percent: Option<f64>,
    limit: usize,
) -> Result<PpFarmResult, String> {
    recommend_pp_farm_with_options(
        db,
        only_new_unplayed,
        include_stamina_traps,
        style_filter,
        max_ln_percent,
        None,
        None,
        Some(DEFAULT_MAX_DURATION_SEC),
        limit,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn recommend_pp_farm_with_options(
    db: &Database,
    only_new_unplayed: bool,
    include_stamina_traps: bool,
    style_filter: Option<&str>,
    max_ln_percent: Option<f64>,
    min_pp: Option<f64>,
    max_pp: Option<f64>,
    max_duration_sec: Option<i32>,
    limit: usize,
) -> Result<PpFarmResult, String> {
    recommend_pp_farm_with_cache(
        db,
        only_new_unplayed,
        include_stamina_traps,
        style_filter,
        max_ln_percent,
        min_pp,
        max_pp,
        max_duration_sec,
        None,
        limit,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn recommend_pp_farm_with_cache(
    db: &Database,
    only_new_unplayed: bool,
    include_stamina_traps: bool,
    style_filter: Option<&str>,
    max_ln_percent: Option<f64>,
    min_pp: Option<f64>,
    max_pp: Option<f64>,
    max_duration_sec: Option<i32>,
    osu_cache_dir: Option<&std::path::Path>,
    limit: usize,
) -> Result<PpFarmResult, String> {
    recommend_pp_farm_with_mode(
        db,
        only_new_unplayed,
        include_stamina_traps,
        style_filter,
        max_ln_percent,
        min_pp,
        max_pp,
        max_duration_sec,
        osu_cache_dir,
        limit,
        Some("top100"),
        Some(0.0),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn recommend_pp_farm_with_mode(
    db: &Database,
    only_new_unplayed: bool,
    include_stamina_traps: bool,
    style_filter: Option<&str>,
    max_ln_percent: Option<f64>,
    min_pp: Option<f64>,
    max_pp: Option<f64>,
    max_duration_sec: Option<i32>,
    osu_cache_dir: Option<&std::path::Path>,
    limit: usize,
    form_mode: Option<&str>,
    mood_sr_offset: Option<f64>,
) -> Result<PpFarmResult, String> {
    recommend_pp_farm_with_rank_mode(
        db,
        only_new_unplayed,
        include_stamina_traps,
        style_filter,
        max_ln_percent,
        min_pp,
        max_pp,
        max_duration_sec,
        osu_cache_dir,
        limit,
        form_mode,
        mood_sr_offset,
        Some("max_pp"),
    )
}

#[allow(clippy::too_many_arguments)]
pub fn recommend_pp_farm_with_rank_mode(
    db: &Database,
    only_new_unplayed: bool,
    include_stamina_traps: bool,
    style_filter: Option<&str>,
    max_ln_percent: Option<f64>,
    min_pp: Option<f64>,
    max_pp: Option<f64>,
    max_duration_sec: Option<i32>,
    osu_cache_dir: Option<&std::path::Path>,
    limit: usize,
    form_mode: Option<&str>,
    mood_sr_offset: Option<f64>,
    rank_mode: Option<&str>,
) -> Result<PpFarmResult, String> {
    let is_personal_rank = !matches!(
        rank_mode.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("max_pp") | Some("raw") | Some("legacy")
    );
    let total_4k = db.count_beatmaps().unwrap_or(0);
    let scores = db
        .list_player_scores()
        .map_err(|e| format!("Błąd odczytu player_scores: {e}"))?;
    let profiles = db
        .list_skill_profiles()
        .map_err(|e| format!("Błąd odczytu skill_profile: {e}"))?;
    let all_metrics = db
        .list_all_beatmap_rate_metrics()
        .map_err(|e| format!("Błąd odczytu beatmap_metrics_by_rate: {e}"))?;

    let mut metrics_map: HashMap<(i64, i32), BeatmapRateMetricsRecord> = HashMap::new();
    for m in all_metrics {
        metrics_map.insert((m.beatmap_id, m.rate_pct), m);
    }

    let top100_scores: Vec<PlayerScoreRecord> = scores
        .iter()
        .filter(|s| s.is_top100 && !crate::player_profiler::has_disqualifying_mod(&s.mods_json))
        .cloned()
        .collect();
    let top1_pp = compute_top100_pp_summary(&top100_scores).top1_pp;
    let median_acc_320 = compute_top100_median_acc_320(&top100_scores);
    let top100_acc_305 = compute_top100_median_acc_305(&top100_scores);

    let global_comfort = compute_global_comfort(&top100_scores, &metrics_map);
    // Anchor PP Farm on global_comfort (Top 100 median) rather than Top-8 peak skill profiles,
    // so easy farm maps are not dragged upward by a few peak scores.
    let base_top100_comfort = match (global_comfort > 0.0, compute_effective_player_comfort(global_comfort, &profiles)) {
        (true, Some(eff)) => Some(eff),
        (true, None) => Some(global_comfort),
        (false, eff) => eff,
    };
    let is_records_mode = matches!(
        form_mode.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("records")
    );
    let use_recent_form = !matches!(
        form_mode.map(|s| s.trim().to_ascii_lowercase()).as_deref(),
        Some("top100") | Some("peak") | Some("records")
    );
    let mood_delta = mood_sr_offset.unwrap_or(0.0).clamp(-0.80, 0.50);
    let mood_dan_delta = if mood_delta <= -0.20 {
        -0.70
    } else if mood_delta >= 0.15 {
        0.40
    } else {
        0.0
    };
    let effective_bpm_cap_mult = if mood_delta < -0.15 {
        1.05
    } else {
        PP_FARM_MAX_BPM_RATIO
    };
    let form_comfort_sr = if use_recent_form {
        let now_ts = chrono::Utc::now().timestamp();
        let cutoff_ts = now_ts - 21 * 86_400;
        let floor_sr = base_top100_comfort.map(|c| c * 0.84).unwrap_or(0.0);
        let mut recent_srs: Vec<f64> = scores
            .iter()
            .filter(|s| {
                s.passed
                    && s.played_at >= cutoff_ts
                    && s.acc_305 >= 93.0
                    && !crate::player_profiler::has_disqualifying_mod(&s.mods_json)
                    && crate::player_profiler::compute_misses_per_1k(s.n320, s.n300, s.n200, s.n100, s.n50, s.n_miss) <= 35.0
            })
            .filter_map(|s| {
                let m = metrics_map.get(&(s.beatmap_id, s.rate_pct))?;
                if !m.rosu_sr.is_finite() || m.rosu_sr < floor_sr {
                    return None;
                }
                let acc_adj = ((s.acc_305 - 96.0) * 0.06).clamp(-0.25, 0.25);
                Some((m.rosu_sr + acc_adj).max(0.5))
            })
            .collect();
        if recent_srs.len() < 5 {
            let mut recent_candidates: Vec<&PlayerScoreRecord> = scores
                .iter()
                .filter(|s| {
                    s.passed
                        && s.acc_305 >= 93.0
                        && !crate::player_profiler::has_disqualifying_mod(&s.mods_json)
                        && crate::player_profiler::compute_misses_per_1k(s.n320, s.n300, s.n200, s.n100, s.n50, s.n_miss) <= 35.0
                })
                .collect();
            recent_candidates.sort_by(|a, b| {
                b.played_at.cmp(&a.played_at).then(b.score_id.cmp(&a.score_id))
            });
            recent_srs = recent_candidates
                .into_iter()
                .take(30)
                .filter_map(|s| {
                    let m = metrics_map.get(&(s.beatmap_id, s.rate_pct))?;
                    if !m.rosu_sr.is_finite() || m.rosu_sr < floor_sr {
                        return None;
                    }
                    let acc_adj = ((s.acc_305 - 96.0) * 0.06).clamp(-0.25, 0.25);
                    Some((m.rosu_sr + acc_adj).max(0.5))
                })
                .collect();
        }
        match (base_top100_comfort, recent_srs.len() >= 5) {
            (Some(top_c), true) => {
                let rec_med = median_sorted(&mut recent_srs);
                let blended = 0.70 * rec_med + 0.30 * top_c;
                Some(blended.clamp((top_c - 0.55).max(0.5), top_c + 0.65))
            }
            (Some(top_c), false) => Some(top_c),
            (None, true) => Some(median_sorted(&mut recent_srs)),
            (None, false) => None,
        }
    } else if is_records_mode {
        let mut top_pp_pairs: Vec<(f64, f64)> = top100_scores
            .iter()
            .filter_map(|s| {
                let pp = s.pp_official?;
                let sr = metrics_map.get(&(s.beatmap_id, s.rate_pct)).map(|m| m.rosu_sr)?;
                if pp.is_finite() && pp > 0.0 && sr.is_finite() && sr > 0.0 {
                    Some((pp, sr))
                } else {
                    None
                }
            })
            .collect();
        top_pp_pairs.sort_by(|a, b| b.0.total_cmp(&a.0));
        top_pp_pairs.truncate(35);
        let mut srs: Vec<f64> = top_pp_pairs.into_iter().map(|(_, sr)| sr).collect();
        if srs.len() >= 5 {
            Some(percentile_sorted(&mut srs, 0.55))
        } else {
            base_top100_comfort
        }
    } else {
        base_top100_comfort
    };
    let comfort_sr = form_comfort_sr.map(|c| (c + mood_delta).max(0.5));
    let base_style_form_shift = match (base_top100_comfort, form_comfort_sr) {
        (Some(top_c), Some(cur_c)) => (cur_c - top_c).clamp(-1.20, 0.75),
        _ => 0.0,
    };
    let style_form_shift = match (base_top100_comfort, comfort_sr) {
        (Some(top_c), Some(cur_c)) => (cur_c - top_c).clamp(-1.20, 0.75),
        _ => mood_delta,
    };
    let mut windows = compute_pp_farm_sr_windows_for_comfort(
        top1_pp,
        median_acc_320,
        PP_FARM_DEFAULT_NOTES_HINT,
        comfort_sr,
    );
    if is_records_mode {
        if let Some(c) = comfort_sr {
            let lo = (c - 0.90).max(0.5);
            let hi = (c + 0.95).max(lo + 0.30);
            windows.eff_sr_min = lo;
            windows.eff_sr_max = hi;
            windows.nomod_sr_min = lo;
            windows.nomod_sr_max = hi;
            windows.dt_sr_min = lo * DT_SEARCH_SR_MIN_FACTOR;
            windows.dt_sr_max = hi * DT_SEARCH_SR_MAX_FACTOR;
            windows.ht_sr_min = lo * HT_SEARCH_SR_MIN_FACTOR;
            windows.ht_sr_max = hi * HT_SEARCH_SR_MAX_FACTOR;
        }
        if top1_pp.is_finite() && top1_pp > 0.0 {
            windows.target_pp_max = top1_pp * 1.20;
        }
    }
    let played_bmids: HashSet<i64> = scores.iter().map(|s| s.beatmap_id).collect();
    let mut profile_bpms: Vec<f64> = profiles
        .iter()
        .filter(|p| !p.is_estimated && p.comfort_bpm > 0.0)
        .map(|p| p.comfort_bpm)
        .collect();
    let fallback_comfort_bpm = if profile_bpms.is_empty() {
        160.0
    } else {
        median_sorted(&mut profile_bpms)
    };
    let player_acc_gap = if top100_acc_305 > 0.0
        && median_acc_320 > 0.0
        && top100_acc_305 > median_acc_320
    {
        Some(top100_acc_305 - median_acc_320)
    } else {
        None
    };

    if total_4k == 0 {
        return Ok(PpFarmResult {
            items: Vec::new(),
            windows,
            needs_scan: true,
            empty_reason: None,
            player_dan_regular: None,
            player_dan_ln: None,
        });
    }

    let farm_peers = db.get_peer_count_map_for_tier("farm").unwrap_or_default();
    let top100_ids: HashSet<i64> = top100_scores.iter().map(|s| s.beatmap_id).collect();
    let mut top100_beatmaps: HashMap<i64, BeatmapRecord> = HashMap::new();
    let mut all_beatmaps_by_id: HashMap<i64, BeatmapRecord> = HashMap::new();
    for bm in db.list_beatmaps().unwrap_or_default() {
        if top100_ids.contains(&bm.beatmap_id) {
            top100_beatmaps.insert(bm.beatmap_id, bm.clone());
        }
        all_beatmaps_by_id.insert(bm.beatmap_id, bm);
    }
    let phys = compute_player_physics_baseline(&top100_scores, &top100_beatmaps, osu_cache_dir);
    let mut dan_cache_map: HashMap<(i64, i32), crate::db::DanEstimateRecord> = HashMap::new();
    if let Ok(rows_d) = db.list_all_dan_estimates() {
        for r in rows_d {
            dan_cache_map.insert((r.beatmap_id, r.rate_pct), r);
        }
    }
    let replay_fit_profile = if is_personal_rank {
        let ln_by_bm: HashMap<i64, f64> = all_beatmaps_by_id
            .iter()
            .map(|(&id, b)| (id, b.ln_ratio))
            .collect();
        crate::replay_diag::load_personal_fit_profile(
            db,
            &dan_cache_map,
            &ln_by_bm,
            chrono::Utc::now().timestamp(),
            30,
        )
    } else {
        crate::replay_diag::ReplayPersonalFitProfile::default()
    };
    let real_dan = compute_real_dan_profile(
        db,
        &scores,
        &all_beatmaps_by_id,
        osu_cache_dir,
        &mut dan_cache_map,
    );
    let (fallback_rc_label, fallback_ln_label, fallback_rc_lvl, fallback_ln_lvl) =
        compute_player_dans(&top100_scores, &top100_beatmaps, &metrics_map, osu_cache_dir);
    let player_dan_regular = if real_dan.using_real_engine {
        real_dan.rc_label.clone().or(fallback_rc_label)
    } else {
        fallback_rc_label
    };
    let player_dan_ln = if real_dan.using_real_engine {
        real_dan.ln_label.clone().or(fallback_ln_label)
    } else {
        fallback_ln_label
    };
    let player_rc_dan_lvl = if real_dan.using_real_engine { real_dan.rc_top100 } else { fallback_rc_lvl };
    let player_ln_dan_lvl = if real_dan.using_real_engine { real_dan.ln_top100 } else { fallback_ln_lvl };
    let mut post_dan_budget = 60usize;
    let mut dt_est_dan_budget = 20usize;

    let mut top100_style_srs: HashMap<(String, u8, bool), Vec<f64>> = HashMap::new();
    let mut top100_style_accs: HashMap<(String, u8, bool), Vec<f64>> = HashMap::new();
    let mut top100_style_bpms: HashMap<(String, u8, bool), Vec<f64>> = HashMap::new();
    let mut rate_top100_count: HashMap<i32, usize> = HashMap::new();
    let mut ht_ln_top100_count = 0usize;
    let mut sv_fast_top100_count = 0usize;
    for s in &top100_scores {
        if crate::player_profiler::has_disqualifying_mod(&s.mods_json) {
            continue;
        }
        *rate_top100_count.entry(s.rate_pct).or_insert(0) += 1;
        let Some(bm_t) = top100_beatmaps.get(&s.beatmap_id) else {
            continue;
        };
        let st_k = bm_t.dominant_style.to_ascii_lowercase();
        let b_t = ln_bucket_simple(bm_t.ln_ratio);
        let is_ht_t = s.rate_pct < 100;
        let grp_key = (st_k.clone(), b_t, is_ht_t);
        if st_k == "sv" && !is_ht_t && bm_t.ln_ratio < 0.25 {
            sv_fast_top100_count += 1;
        }
        if s.rate_pct == 75 && bm_t.ln_ratio >= 0.45 {
            ht_ln_top100_count += 1;
        }
        if let Some(mr) = metrics_map.get(&(s.beatmap_id, s.rate_pct)) {
            if mr.rosu_sr > 0.0 && s.acc_305 >= if is_records_mode { 91.5 } else { 95.5 } {
                top100_style_srs.entry(grp_key.clone()).or_default().push(mr.rosu_sr);
            }
        }
        if s.acc_305 > 0.0 {
            top100_style_accs.entry(grp_key.clone()).or_default().push(s.acc_305);
        }
        if bm_t.bpm_mode > 0.0 && s.acc_305 >= if is_records_mode { 92.5 } else { 95.5 } {
            let eff_b = bm_t.bpm_mode * (s.rate_pct.max(25) as f64 / 100.0);
            if eff_b <= 320.0 {
                top100_style_bpms.entry(grp_key).or_default().push(eff_b);
            }
        }
    }
    let mut top100_style_comfort: HashMap<(String, u8, bool), f64> = HashMap::new();
    let mut top100_style_acc: HashMap<(String, u8, bool), f64> = HashMap::new();
    let mut top100_style_bpm: HashMap<(String, u8, bool), f64> = HashMap::new();
    for (k, mut v) in top100_style_srs {
        if v.len() >= 3 {
            top100_style_comfort.insert(k, percentile_sorted(&mut v, if is_records_mode { 0.70 } else { 0.50 }));
        }
    }
    for (k, mut v) in top100_style_accs {
        if v.len() >= 3 {
            top100_style_acc.insert(k, percentile_sorted(&mut v, 0.50));
        }
    }
    for (k, mut v) in top100_style_bpms {
        if v.len() >= 3 {
            top100_style_bpm.insert(k, percentile_sorted(&mut v, 0.65));
        }
    }

    // Fetch a generous SQL batch within the player's SR window where `only_new_unplayed` is applied BEFORE LIMIT.
    let sql_limit = (limit.max(1) * 50).max(10_000);
    let has_custom_pp = min_pp.is_some() || max_pp.is_some();
    let sql_sr_min = if has_custom_pp {
        None
    } else {
        comfort_sr.map(|_| (windows.eff_sr_min - 0.5).max(0.5))
    };
    let sql_sr_max = if has_custom_pp {
        None
    } else {
        comfort_sr.map(|_| windows.eff_sr_max + 0.85)
    };
    let sql_include_stamina = include_stamina_traps || is_records_mode;
    let rows = db
        .query_pp_farm_candidates_in_window(
            only_new_unplayed,
            sql_include_stamina,
            max_ln_percent,
            sql_sr_min,
            sql_sr_max,
            sql_limit,
        )
        .map_err(|e| format!("Błąd zapytania PP Farm: {e}"))?;

    let style_req = style_filter
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty() && s != "all");
    let blocked_new_sets: HashSet<i64> = if only_new_unplayed {
        db.get_owned_or_played_beatmapset_ids().unwrap_or_default()
    } else {
        HashSet::new()
    };

    let mut items: Vec<PpFarmItem> = Vec::new();
    let mut pre_pp_filter_count = 0usize;
    for row in rows {
        let bm = &row.beatmap;
        let m = &row.metrics;

        // Hard safety & separation checks
        if bm.key_count != 4
            || !is_ranked_or_approved_status(&bm.ranked_status)
            || bm.dominant_style.eq_ignore_ascii_case("sv")
            || !PP_FARM_ALLOWED_RATES.contains(&m.rate_pct)
            || bm.is_vibro_base
            || m.is_vibro_at_rate
            || bm.has_bpm_gimmick
            || (!include_stamina_traps && !is_records_mode && bm.is_stamina_trap)
        {
            continue;
        }
        if only_new_unplayed
            && (bm.in_lazer_library
                || played_bmids.contains(&bm.beatmap_id)
                || (bm.beatmapset_id > 0 && blocked_new_sets.contains(&bm.beatmapset_id)))
        {
            continue;
        }
        // rosu-pp 4.0 severely underestimates SR on LN + DT (e.g. 6.80* vs 7.94* in osu!lazer).
        if m.rate_pct == 150 && bm.ln_ratio >= PP_FARM_DT_MAX_LN_RATIO {
            continue;
        }
        if let Some(ref st) = style_req {
            let filter_dan = dan_cache_map
                .get(&(bm.beatmap_id, m.rate_pct))
                .or_else(|| {
                    if m.rate_pct != 100 {
                        dan_cache_map.get(&(bm.beatmap_id, 100))
                    } else {
                        None
                    }
                });
            let resolved_for_filter = if filter_dan
                .map(|d| d.family == "ln" || (bm.ln_ratio >= 0.45 && d.ln_raw_dan.is_some()))
                .unwrap_or(bm.ln_ratio >= 0.45)
            {
                "ln".to_string()
            } else {
                crate::dan_engine::resolve_display_style(
                    &bm.dominant_style,
                    bm.ln_ratio,
                    filter_dan,
                    false,
                )
            };
            let ok = if st == "stream" {
                matches!(
                    resolved_for_filter.to_ascii_lowercase().as_str(),
                    "stream" | "speed" | "stamina"
                )
            } else {
                resolved_for_filter.eq_ignore_ascii_case(st)
            };
            if !ok {
                continue;
            }
        }

        let (mut style_comfort, mut base_acc) = resolve_style_comfort_and_base_acc(
            &bm.dominant_style,
            &profiles,
            global_comfort,
            top100_acc_305,
        );
        let mut style_comfort_bpm =
            resolve_style_comfort_bpm(&bm.dominant_style, &profiles, fallback_comfort_bpm);
        let st_key = bm.dominant_style.to_ascii_lowercase();
        let mut acc_style_comfort = style_comfort;
        let cand_key = (st_key.clone(), ln_bucket_simple(bm.ln_ratio), m.rate_pct < 100);
        if let Some(&t_sr) = top100_style_comfort.get(&cand_key) {
            acc_style_comfort = match form_comfort_sr {
                Some(fc) if fc > 0.0 => t_sr.min(fc + if is_records_mode { 0.95 } else { 0.35 }),
                _ => t_sr,
            };
            style_comfort = match comfort_sr {
                Some(c) if c > 0.0 => t_sr.min(c + if is_records_mode { 0.95 } else { 0.35 }),
                _ => t_sr,
            };
        } else if st_key == "sv" && m.rate_pct == 150 {
            if let Some(fc) = form_comfort_sr {
                acc_style_comfort = acc_style_comfort.min(fc);
            }
            if let Some(c) = comfort_sr {
                style_comfort = style_comfort.min(c);
            }
        }
        if let Some(&t_acc) = top100_style_acc.get(&cand_key) {
            base_acc = t_acc;
        }
        if let Some(&t_bpm) = top100_style_bpm.get(&cand_key) {
            style_comfort_bpm = t_bpm;
        }
        acc_style_comfort = (acc_style_comfort + base_style_form_shift).max(0.5);
        style_comfort = (style_comfort + style_form_shift).max(0.5);
        let rate_mult = m.rate_pct as f64 / 100.0;
        let eff_drain = bm.drain_sec / rate_mult;
        if let Some(max_d) = max_duration_sec {
            if max_d > 0 && eff_drain > max_d as f64 {
                continue;
            }
        }
        let effective_bpm = bm.bpm_mode * rate_mult;

        if !has_custom_pp
            && (effective_bpm > style_comfort_bpm * effective_bpm_cap_mult
                || (effective_bpm > PP_FARM_MAX_EFFECTIVE_BPM && style_comfort_bpm < 0.85 * effective_bpm))
        {
            continue;
        }
        let eff_osu_path =
            crate::osu_parser::resolve_osu_file_path(bm.beatmap_id, &bm.osu_file_path, osu_cache_dir)
                .unwrap_or_default();
        let deep_feat = crate::osu_parser::get_deep_mania_features(
            bm.beatmap_id,
            &bm.osu_file_path,
            osu_cache_dir,
            m.rate_pct,
        );

        let eff_p90_nps = deep_feat.map(|f| f.p90_nps).unwrap_or(bm.p90_nps * rate_mult);
        let eff_max_nps = deep_feat.map(|f| f.max_nps).unwrap_or(bm.max_nps * rate_mult);
        let eff_active_drain = deep_feat
            .map(|f| f.active_drain_s)
            .filter(|&v| v > 0.0)
            .unwrap_or_else(|| {
                if bm.active_drain_sec > 0.0 {
                    bm.active_drain_sec / rate_mult
                } else {
                    eff_drain
                }
            });
        let eff_max_cont_s = deep_feat
            .map(|f| f.max_cont_s)
            .unwrap_or(bm.max_cont_sec / rate_mult);
        let peak_ratio = deep_feat.map(|f| f.peak_ratio).unwrap_or_else(|| {
            if eff_p90_nps > 0.0 {
                eff_max_nps / eff_p90_nps.max(1.0)
            } else {
                1.0
            }
        });
        let sv_changes_per_min = deep_feat.map(|f| f.sv_changes_per_min).unwrap_or_else(|| {
            if eff_drain > 1.0 {
                (bm.sv_change_count as f64) / (eff_drain / 60.0)
            } else {
                0.0
            }
        });

        let b_idx = deep_feat
            .map(|f| ln_bucket_deep(&f) as usize)
            .unwrap_or_else(|| ln_bucket_simple(bm.ln_ratio) as usize);

        let mut acc_physics_penalty = 0.0_f64;
        let mut sigma_mult = 1.0_f64;
        let mut physics_risk_mult = 1.0_f64;

        let has_enough_phys = !has_custom_pp && phys.physics_samples >= 8;
        let (ref_p90_nps, hard_p90_mult) =
            if phys.bucket_count[b_idx] >= 5 && phys.bucket_p90_nps[b_idx] > 0.0 {
                (phys.bucket_p90_nps[b_idx], 1.45)
            } else {
                (phys.global_p90_nps, 1.55)
            };
        if has_enough_phys && ref_p90_nps > 0.0 && eff_p90_nps > 0.0 {
            let density_ratio = eff_p90_nps / ref_p90_nps;
            if density_ratio > hard_p90_mult {
                continue;
            }
            if density_ratio > 1.18 {
                let over = density_ratio - 1.18;
                acc_physics_penalty += (over * 2.5).min(1.2);
                sigma_mult += (over * 0.14).min(0.06);
            }
        }
        if has_enough_phys && phys.global_max_nps > 0.0 && eff_max_nps > phys.global_max_nps * 1.55 {
            continue;
        }

        if has_enough_phys && phys.global_max_cont_s > 0.0 && eff_max_cont_s > 0.0 {
            let cont_ratio = eff_max_cont_s / phys.global_max_cont_s;
            if cont_ratio > 2.20 {
                continue;
            }
            if cont_ratio > 1.45 {
                let over = cont_ratio - 1.45;
                acc_physics_penalty += (over * 0.8).min(1.0);
                sigma_mult += (over * 0.06).min(0.05);
            }
        }

        if let Some(f) = deep_feat {
            if !has_custom_pp && phys.jack_samples >= 10 && phys.fastest_p10_jack_ms > 0.0 && f.p10_dt_col_ms > 0.0 {
                if f.p10_dt_col_ms < 0.68 * phys.fastest_p10_jack_ms {
                    continue;
                }
                if f.p10_dt_col_ms < 0.82 * phys.fastest_p10_jack_ms
                    || (phys.jack_samples >= 15 && f.p10_dt_col_ms < 75.0 && phys.cnt_faster_83ms < 3)
                {
                    sigma_mult += 0.06;
                    physics_risk_mult *= 0.78;
                    acc_physics_penalty += 0.8;
                }
            }
            if f.ln_count >= 10 && (f.short_ln_ratio_100ms > 0.25 || f.ln_dur_p10_ms < 2.0 * f.w_300) {
                sigma_mult += 0.04;
                physics_risk_mult *= 0.85;
                acc_physics_penalty += 0.5;
            }
            if b_idx == 1 && phys.hybrid_count < 3 {
                physics_risk_mult *= 0.90;
            }
            if f.overlap_idx >= 1.0 {
                physics_risk_mult *= 0.94;
            }
            if f.stop_sv_share > 0.15 || ((sv_fast_top100_count < 5 || m.rate_pct == 150) && (f.stop_sv_share > 0.05 || f.sv_ratio > 3.5)) {
                sigma_mult += 0.04;
                physics_risk_mult *= 0.80;
                acc_physics_penalty += 0.5;
            }
        }

        if peak_ratio > 1.65 {
            acc_physics_penalty += 0.3;
            sigma_mult += 0.03;
            physics_risk_mult *= 0.82;
        }
        if (sv_fast_top100_count < 5 || m.rate_pct == 150) && (sv_changes_per_min > 30.0 || bm.sv_multiplier_std > 0.60) {
            acc_physics_penalty += 0.4;
            sigma_mult += 0.04;
            physics_risk_mult *= 0.80;
        }
        let ln_inflated = deep_feat
            .map(|f| f.ln_time_ratio >= 0.25)
            .unwrap_or(bm.ln_ratio >= 0.25);
        if m.rate_pct == 75 && ln_inflated && ht_ln_top100_count < 3 {
            acc_physics_penalty += 0.3;
            sigma_mult += 0.03;
            physics_risk_mult *= 0.88;
        }

        sigma_mult = sigma_mult.clamp(1.0, 1.12);
        acc_physics_penalty = acc_physics_penalty.min(1.5);

        let dan_rec = if real_dan.using_real_engine
            && (has_custom_pp || m.rosu_sr <= style_comfort + if is_records_mode { 1.15 } else { 0.85 })
        {
            dan_cache_map.get(&(bm.beatmap_id, m.rate_pct)).cloned()
        } else {
            None
        };

        let mut cand_is_ln_map = deep_feat
            .map(|f| f.ln_count_ratio * (1.0 - f.short_ln_ratio_100ms) >= 0.45)
            .unwrap_or(bm.ln_ratio >= 0.45);
        let cand_dan_label: String;
        let mut cand_dan_acc_override: Option<f64> = None;
        let mut cand_display_style = bm.dominant_style.clone();

        if let Some(ref d) = dan_rec {
            let force_ln = bm.ln_ratio >= 0.45 && d.ln_raw_dan.is_some();
            cand_is_ln_map = d.family == "ln" || force_ln;
            let (eff_raw_dan, eff_disp_name) = if force_ln && d.family != "ln" {
                (d.ln_raw_dan.unwrap_or(d.raw_dan), d.ln_display_name.as_deref().unwrap_or(&d.display_name))
            } else {
                (d.raw_dan, d.display_name.as_str())
            };
            cand_dan_label = pretty_dan_name(eff_disp_name, cand_is_ln_map);
            if cand_is_ln_map && !cand_display_style.to_ascii_lowercase().starts_with("ln") {
                cand_display_style = "ln".to_string();
            } else if !cand_is_ln_map {
                cand_display_style = crate::dan_engine::resolve_display_style(
                    &bm.dominant_style,
                    bm.ln_ratio,
                    Some(d),
                    false,
                );
            }
            let real_target_dan = if cand_is_ln_map {
                let b_top = real_dan.ln_top100.or(real_dan.rc_top100);
                if use_recent_form {
                    match (b_top, real_dan.ln_recent) {
                        (Some(t), Some(r)) => Some((0.70 * r + 0.30 * t).min(t)),
                        (Some(t), None) => Some(t - 0.35),
                        (None, Some(r)) => Some(r),
                        (None, None) => None,
                    }
                } else { b_top }
            } else {
                let t_key = d.primary_tile.to_ascii_lowercase();
                let b_top = real_dan.rc_by_tile.get(&t_key).copied().or(real_dan.rc_top100);
                if use_recent_form {
                    match (b_top, real_dan.rc_recent, real_dan.rc_top100) {
                        (Some(t), Some(r), Some(gt)) => Some(t + 0.70 * (r - gt).min(0.0)),
                        (Some(t), None, _) => Some(t - 0.35),
                        (None, Some(r), _) => Some(r),
                        _ => None,
                    }
                } else { b_top }
            };
            if let Some(real_td) = real_target_dan {
                let filter_td = real_td + mood_dan_delta;
                if !has_custom_pp && (eff_raw_dan > filter_td + (if is_records_mode { 1.50 } else { 0.50 }) || eff_raw_dan < filter_td - (if is_records_mode { 1.80 } else { 2.50 })) {
                    continue;
                }
                let pass_bar = if cand_is_ln_map { LN_DAN_PASS_BAR_ACC_305 } else { RC_DAN_PASS_BAR_ACC_305 };
                let dd = eff_raw_dan - real_td;
                cand_dan_acc_override = Some(
                    (pass_bar - dd.max(0.0) * 2.8 + (-dd).max(0.0) * 1.1)
                        .clamp(EXPECTED_ACC_MIN, EXPECTED_ACC_MAX),
                );
            }
        } else if is_records_mode
            && m.rate_pct == 150
            && real_dan.using_real_engine
            && dan_cache_map.contains_key(&(bm.beatmap_id, 100))
        {
            // Try exact/lazy DT 1.50x Dan from cache or local .osu (budget 20) before falling back to ~extrapolation.
            let d100 = dan_cache_map.get(&(bm.beatmap_id, 100)).cloned().unwrap();
            let lazy_150 = crate::dan_engine::get_or_compute_dan(
                db,
                bm.beatmap_id,
                &bm.osu_file_path,
                osu_cache_dir,
                150,
                None,
                &mut dan_cache_map,
                &mut dt_est_dan_budget,
            );
            let (raw_150, disp_150_opt, is_estimated_150, d_ref) = if let Some(d150) = lazy_150 {
                let force_ln = bm.ln_ratio >= 0.45 && d150.ln_raw_dan.is_some();
                cand_is_ln_map = d150.family == "ln" || force_ln;
                let (rv, dn) = if force_ln && d150.family != "ln" {
                    (d150.ln_raw_dan.unwrap_or(d150.raw_dan), d150.ln_display_name.as_deref().unwrap_or(&d150.display_name).to_string())
                } else {
                    (d150.raw_dan, d150.display_name.clone())
                };
                (rv, Some(dn), false, d150)
            } else {
                let force_ln = bm.ln_ratio >= 0.45 && d100.ln_raw_dan.is_some();
                cand_is_ln_map = d100.family == "ln" || force_ln;
                let base_raw_100 = if force_ln && d100.family != "ln" {
                    d100.ln_raw_dan.unwrap_or(d100.raw_dan)
                } else {
                    d100.raw_dan
                };
                if !cand_is_ln_map && is_high_chordjack_msd(&d100) {
                    continue;
                }
                (estimate_dan_from_base_rate(base_raw_100, 150), None, true, d100)
            };
            let real_target_dan = if cand_is_ln_map {
                real_dan.ln_top100.or(real_dan.rc_top100)
            } else {
                let t_key = d_ref.primary_tile.to_ascii_lowercase();
                real_dan.rc_by_tile.get(&t_key).copied().or(real_dan.rc_top100)
            };
            if let Some(real_td) = real_target_dan {
                let filter_td = real_td + mood_dan_delta;
                let max_over = if is_estimated_150 { 1.00 } else { 1.50 };
                if !has_custom_pp
                    && (raw_150 > filter_td + max_over || raw_150 < filter_td - 1.80)
                {
                    continue;
                }
                let pass_bar = if cand_is_ln_map { LN_DAN_PASS_BAR_ACC_305 } else { RC_DAN_PASS_BAR_ACC_305 };
                let dd = raw_150 - real_td;
                cand_dan_acc_override = Some(
                    (pass_bar - dd.max(0.0) * 2.8 + (-dd).max(0.0) * 1.1)
                        .clamp(EXPECTED_ACC_MIN, EXPECTED_ACC_MAX),
                );
            }
            cand_display_style = crate::dan_engine::resolve_display_style(
                &bm.dominant_style,
                bm.ln_ratio,
                Some(&d_ref),
                false,
            );
            cand_dan_label = if is_estimated_150 {
                format_estimated_rate_dan_label(
                    if cand_is_ln_map && d_ref.family != "ln" {
                        d_ref.ln_raw_dan.unwrap_or(d_ref.raw_dan)
                    } else {
                        d_ref.raw_dan
                    },
                    150,
                    cand_is_ln_map,
                )
                .1
            } else {
                pretty_dan_name(disp_150_opt.as_deref().unwrap_or(&d_ref.display_name), cand_is_ln_map)
            };
        } else {
            if !has_custom_pp && m.rosu_sr > style_comfort + (if is_records_mode { 1.15 } else { PP_FARM_MAX_DELTA_SR }) {
                continue;
            }
            let cand_dan_lvl = sr_to_dan_level(m.rosu_sr, cand_is_ln_map);
            let dan_shift = (style_form_shift * 1.5).clamp(-1.5, 0.5);
            if !has_custom_pp {
                if cand_is_ln_map {
                    if let Some(p_ln) = player_ln_dan_lvl {
                        if cand_dan_lvl > p_ln + (if is_records_mode { 1.80 } else { 1.0 + dan_shift }) {
                            continue;
                        }
                    }
                } else if let Some(p_rc) = player_rc_dan_lvl {
                    if cand_dan_lvl > p_rc + (if is_records_mode { 1.80 } else { 1.0 + dan_shift }) {
                        continue;
                    }
                }
            }
            if m.rate_pct == 150 {
                if let Some(d100) = dan_cache_map.get(&(bm.beatmap_id, 100)) {
                    cand_display_style = crate::dan_engine::resolve_display_style(
                        &bm.dominant_style,
                        bm.ln_ratio,
                        Some(d100),
                        false,
                    );
                }
            }
            cand_dan_label = format_dan_level(cand_dan_lvl, cand_is_ln_map);
        }

        let raw_sr_exp = if is_records_mode {
            let d = m.rosu_sr - acc_style_comfort;
            (base_acc - d.max(0.0) * 2.4 + (-d).max(0.0) * 1.0)
                .clamp(EXPECTED_ACC_MIN, EXPECTED_ACC_MAX)
        } else {
            compute_expected_acc(base_acc, m.rosu_sr, acc_style_comfort)
        };
        let sr_expected_acc = match cand_dan_acc_override {
            Some(da) => 0.65 * da + 0.35 * raw_sr_exp,
            None => raw_sr_exp,
        };
        let sigma_ref = if phys.bucket_sigma_count[b_idx] >= 3 && phys.bucket_sigma_ms[b_idx] > 0.0 {
            Some(phys.bucket_sigma_ms[b_idx])
        } else {
            None
        };
        let (expected_acc, direct_acc320) = match (deep_feat, sigma_ref) {
            (Some(f), Some(sig_base)) => {
                let sr_diff = m.rosu_sr - acc_style_comfort;
                let sr_sig_mult = (1.0 + sr_diff.max(0.0) * 0.14 - (-sr_diff).max(0.0) * 0.03)
                    .clamp(0.75, 1.85);
                let sigma_hat = (sig_base * sr_sig_mult * sigma_mult).clamp(5.0, 120.0);
                let (g305, g320) = crate::player_profiler::acc_gauss_from_sigma(sigma_hat, f.od, true);
                let blended_305 = (0.60 * g305 + 0.40 * sr_expected_acc)
                    .clamp(EXPECTED_ACC_MIN, EXPECTED_ACC_MAX);
                let shifted_320 = (g320 + (blended_305 - g305)).clamp(75.0, blended_305);
                (blended_305, Some(shifted_320))
            }
            _ => (
                (sr_expected_acc - acc_physics_penalty).clamp(EXPECTED_ACC_MIN, EXPECTED_ACC_MAX),
                None,
            ),
        };
        if !has_custom_pp && expected_acc < (if is_records_mode { 92.0 } else { PP_FARM_MIN_EXPECTED_ACC }) {
            continue;
        }
        let use_ref_95 = has_custom_pp && expected_acc < 95.0;
        let pp_calc_acc = if use_ref_95 { 95.0 } else { expected_acc };
        let potential_pp = match direct_acc320 {
            Some(acc320) if !use_ref_95 => crate::player_profiler::estimate_pp_from_acc_320(
                m,
                acc320,
                true,
                Some(&eff_osu_path),
            ),
            _ => estimate_pp_from_cache_or_file_with_gap(
                m,
                pp_calc_acc,
                true,
                Some(&eff_osu_path),
                player_acc_gap,
            ),
        };
        pre_pp_filter_count += 1;
        if let Some(min_p) = min_pp {
            if min_p.is_finite() && potential_pp < min_p {
                continue;
            }
        }
        if let Some(max_p) = max_pp {
            if max_p.is_finite() && potential_pp > max_p {
                continue;
            }
        } else if min_pp.is_none()
            && top1_pp.is_finite()
            && top1_pp > 0.0
            && potential_pp > top1_pp * (if is_records_mode { 1.20 } else { PP_FARM_MAX_RATIO })
        {
            continue;
        }
        let delta_pp = compute_delta_pp(&top100_scores, bm.beatmap_id, potential_pp);
        let risk_mult = (compute_risk_mult(expected_acc, m.rosu_sr, style_comfort)
            * physics_risk_mult)
            .max(RISK_MULT_FLOOR);
        let rate_pref = match m.rate_pct {
            100 => 1.0,
            150 => if rate_top100_count.get(&150).copied().unwrap_or(0) >= 8 { 0.94 } else { 0.85 },
            75 => if rate_top100_count.get(&75).copied().unwrap_or(0) >= 5 { 0.98 } else { 0.88 },
            _ => 0.88,
        };
        let ev_mult = (120.0 / eff_active_drain.max(45.0))
            .powf(0.08)
            .clamp(0.92, 1.08);
        let peer_count = farm_peers.get(&(bm.beatmap_id, m.rate_pct)).copied().unwrap_or(0);
        let peer_mult = if peer_count >= 2 {
            1.0 + (peer_count.min(10) as f64) * 0.03
        } else {
            1.0
        };
        let peer_flat = if delta_pp >= 0.05 && peer_count >= 2 {
            (peer_count.min(10) as f64) * 0.05
        } else {
            0.0
        };
        let stamina_trap_mult = if is_records_mode && !include_stamina_traps && bm.is_stamina_trap {
            0.86
        } else {
            1.0
        };
        let base_rank_score =
            compute_pp_farm_rank_score(delta_pp, potential_pp, expected_acc, risk_mult)
                * rate_pref
                * ev_mult
                * peer_mult
                * stamina_trap_mult
                + peer_flat;
        let has_exact_dan = dan_cache_map.contains_key(&(bm.beatmap_id, m.rate_pct));
        let (replay_fit_mult, smoothness_mult, rank_score, personal_badge) = if is_personal_rank {
            let msd_ref = dan_cache_map
                .get(&(bm.beatmap_id, m.rate_pct))
                .or_else(|| {
                    if m.rate_pct != 100 {
                        dan_cache_map.get(&(bm.beatmap_id, 100))
                    } else {
                        None
                    }
                })
                .map(|d| d.msd_json.as_str());
            let style_weights =
                compute_candidate_style_weights(&cand_display_style, msd_ref, bm.ln_ratio);
            let allow_style_penalty = style_req.is_none();
            let rfit = compute_replay_fit_mult(
                &replay_fit_profile,
                &style_weights,
                bm.ln_ratio,
                &profiles,
                top100_acc_305,
                allow_style_penalty,
            );
            let eff_p50 = bm.p50_nps * rate_mult;
            let smooth = compute_comfort_smoothness_mult(eff_p50, eff_max_nps, has_exact_dan);
            let badge = if rfit >= PERSONAL_BADGE_THRESHOLD {
                Some("Pod Twój skill".to_string())
            } else {
                None
            };
            (rfit, smooth, base_rank_score * rfit * smooth, badge)
        } else {
            (1.0, 1.0, base_rank_score, None)
        };
        let is_new_unplayed = !bm.in_lazer_library && !played_bmids.contains(&bm.beatmap_id);

        items.push(PpFarmItem {
            beatmap_id: bm.beatmap_id,
            beatmapset_id: bm.beatmapset_id,
            ranked_status: bm.ranked_status.clone(),
            dominant_style: cand_display_style,
            rate_pct: m.rate_pct,
            rosu_sr: m.rosu_sr,
            expected_acc,
            potential_pp,
            delta_pp,
            risk_mult,
            rank_score,
            drain_sec: eff_drain,
            effective_bpm,
            ln_ratio: bm.ln_ratio,
            is_stamina_trap: bm.is_stamina_trap,
            in_lazer_library: bm.in_lazer_library,
            is_new_unplayed,
            peer_count,
            dan_label: Some(cand_dan_label),
            replay_fit_mult,
            smoothness_mult,
            personal_badge,
            meta: row.meta,
        });
    }

    items.sort_by(|a, b| {
        b.rank_score
            .total_cmp(&a.rank_score)
            .then_with(|| b.delta_pp.total_cmp(&a.delta_pp))
            .then_with(|| a.beatmap_id.cmp(&b.beatmap_id))
    });
    if is_records_mode && !has_custom_pp {
        let pos_cnt = items.iter().filter(|x| x.delta_pp >= 0.5).count();
        if pos_cnt >= 6 {
            items.retain(|x| x.delta_pp >= 0.5);
        }
    }
    let max_out = limit.max(1);
    // In `personal` (`Pode mnie`) mode, keep strict `rank_score` order so the forced RC/LN
    // diversity interleaver never pushes penalized LN/DT maps above cleaner RC picks.
    if !is_personal_rank && style_req.is_none() && items.len() > 1 {
        let allow_fam_balance = max_ln_percent.unwrap_or(100.0) >= 45.0;
        let is_ln_item = |it: &PpFarmItem| -> bool {
            it.ln_ratio >= 0.45 || it.dominant_style.eq_ignore_ascii_case("ln")
        };
        let mut remaining = items;
        let mut picked: Vec<PpFarmItem> = Vec::with_capacity(max_out.min(remaining.len()));
        let mut seen_rate: HashMap<i32, usize> = HashMap::new();
        let mut seen_fam: HashMap<bool, usize> = HashMap::new();
        let mut consec_ln = 0usize;
        while !remaining.is_empty() && picked.len() < max_out {
            let min_rc_delta = if !use_recent_form { 0.0 } else { 1.0 };
            let force_rc_break = allow_fam_balance
                && consec_ln >= 2
                && remaining.iter().any(|x| !is_ln_item(x) && x.delta_pp >= min_rc_delta);
            let mut best_idx = 0usize;
            let mut best_eff = f64::NEG_INFINITY;
            for (idx, it) in remaining.iter().enumerate() {
                let ln_flag = is_ln_item(it);
                if force_rc_break && (ln_flag || it.delta_pp < min_rc_delta) {
                    continue;
                }
                let r_cnt = seen_rate.get(&it.rate_pct).copied().unwrap_or(0);
                let rate_decay = if it.rate_pct == 150 { 0.35 } else { 0.12 };
                let f_cnt = if allow_fam_balance {
                    seen_fam.get(&ln_flag).copied().unwrap_or(0)
                } else {
                    0
                };
                let eff = it.rank_score
                    / ((1.0 + rate_decay * r_cnt as f64) * (1.0 + 0.45 * f_cnt as f64));
                if eff > best_eff {
                    best_eff = eff;
                    best_idx = idx;
                }
            }
            let chosen = remaining.remove(best_idx);
            let chosen_ln = is_ln_item(&chosen);
            if chosen_ln {
                consec_ln += 1;
            } else {
                consec_ln = 0;
            }
            *seen_rate.entry(chosen.rate_pct).or_insert(0) += 1;
            *seen_fam.entry(chosen_ln).or_insert(0) += 1;
            picked.push(chosen);
        }
        items = picked;
    } else {
        items.truncate(max_out);
    }

    for it in &mut items {
        if it.meta.is_none() {
            it.meta = recover_meta_from_osu_file(
                db,
                it.beatmap_id,
                it.beatmapset_id,
                &it.ranked_status,
                it.rosu_sr,
                osu_cache_dir,
            );
        }
        if real_dan.using_real_engine
            && it.dan_label.as_deref().map(|s| s.contains('~')).unwrap_or(true)
        {
            let stored_bm = db.get_beatmap(it.beatmap_id).ok().flatten();
            let stored_path = stored_bm
                .as_ref()
                .map(|b| b.osu_file_path.as_str())
                .unwrap_or("");
            if let Some(d) = crate::dan_engine::get_or_compute_dan(
                db,
                it.beatmap_id,
                stored_path,
                osu_cache_dir,
                it.rate_pct,
                None,
                &mut dan_cache_map,
                &mut post_dan_budget,
            ) {
                let is_ln = d.family == "ln";
                it.dan_label = Some(pretty_dan_name(&d.display_name, is_ln));
                let bm_style = stored_bm
                    .as_ref()
                    .map(|b| b.dominant_style.as_str())
                    .unwrap_or(it.dominant_style.as_str());
                let bm_ln = stored_bm.as_ref().map(|b| b.ln_ratio).unwrap_or(it.ln_ratio);
                it.dominant_style =
                    crate::dan_engine::resolve_display_style(bm_style, bm_ln, Some(&d), false);
            }
        }
    }

    if !items.is_empty() {
        let min_pp = items
            .iter()
            .map(|x| x.potential_pp)
            .fold(f64::INFINITY, f64::min);
        let max_pp = items
            .iter()
            .map(|x| x.potential_pp)
            .fold(0.0_f64, f64::max);
        if min_pp.is_finite() && max_pp >= min_pp {
            windows.target_pp_min = min_pp;
            windows.target_pp_max = max_pp;
        }
    }

    let empty_reason = if items.is_empty() {
        if min_pp.is_some() && pre_pp_filter_count > 0 {
            Some("Brak map spełniających wybrane Min/Max PP przy zachowaniu >= 95.0% oczekiwanej celności.".to_string())
        } else {
            Some("Brak map spełniających aktualne filtry (spróbuj zwiększyć limit długości lub zmienić styl).".to_string())
        }
    } else {
        None
    };

    Ok(PpFarmResult {
        needs_scan: items.is_empty(),
        items,
        windows,
        empty_reason,
        player_dan_regular,
        player_dan_ln,
    })
}

#[allow(dead_code)]
pub fn query_discover_cached(
    db: &Database,
    only_new_unplayed: bool,
    status_filter: &str,
    style_filter: &str,
    sr_min: f64,
    sr_max: f64,
    bpm_min: f64,
    bpm_max: f64,
    length_min: i64,
    length_max: i64,
    limit: usize,
) -> Result<Vec<BeatmapWithMetrics>, String> {
    query_discover_cached_filtered(
        db,
        only_new_unplayed,
        status_filter,
        style_filter,
        sr_min,
        sr_max,
        bpm_min,
        bpm_max,
        length_min,
        length_max,
        None,
        limit,
    )
}

#[allow(dead_code, clippy::too_many_arguments)]
pub fn query_discover_cached_filtered(
    db: &Database,
    only_new_unplayed: bool,
    status_filter: &str,
    style_filter: &str,
    sr_min: f64,
    sr_max: f64,
    bpm_min: f64,
    bpm_max: f64,
    length_min: i64,
    length_max: i64,
    max_ln_percent: Option<f64>,
    limit: usize,
) -> Result<Vec<BeatmapWithMetrics>, String> {
    query_discover_cached_with_duration(
        db,
        only_new_unplayed,
        status_filter,
        style_filter,
        sr_min,
        sr_max,
        bpm_min,
        bpm_max,
        length_min,
        length_max,
        max_ln_percent,
        None,
        limit,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn query_discover_cached_with_duration(
    db: &Database,
    only_new_unplayed: bool,
    status_filter: &str,
    style_filter: &str,
    sr_min: f64,
    sr_max: f64,
    bpm_min: f64,
    bpm_max: f64,
    length_min: i64,
    length_max: i64,
    max_ln_percent: Option<f64>,
    max_duration_sec: Option<i32>,
    limit: usize,
) -> Result<Vec<BeatmapWithMetrics>, String> {
    let eff_len_max = match max_duration_sec {
        Some(d) if d > 0 => d as i64,
        _ => length_max.max(length_min),
    };
    db.query_discover_candidates_filtered(
        only_new_unplayed,
        status_filter,
        style_filter,
        sr_min,
        sr_max,
        bpm_min,
        bpm_max,
        length_min,
        eff_len_max,
        max_ln_percent,
        limit,
    )
    .map_err(|e| format!("Błąd zapytania Odkrywaj: {e}"))
}

#[allow(clippy::too_many_arguments)]
pub fn query_discover_cached_advanced(
    db: &Database,
    only_new_unplayed: bool,
    status_filter: &str,
    style_filter: &str,
    jack_type: Option<&str>,
    sr_min: f64,
    sr_max: f64,
    bpm_min: f64,
    bpm_max: f64,
    length_min: i64,
    length_max: i64,
    min_ln_percent: Option<f64>,
    max_ln_percent: Option<f64>,
    min_chordjack: Option<f64>,
    max_chordjack: Option<f64>,
    only_popular: bool,
    max_duration_sec: Option<i32>,
    limit: usize,
) -> Result<Vec<BeatmapWithMetrics>, String> {
    let eff_len_max = match max_duration_sec {
        Some(d) if d > 0 => d as i64,
        _ => length_max.max(length_min),
    };
    db.query_discover_candidates_advanced(
        only_new_unplayed,
        status_filter,
        style_filter,
        jack_type,
        sr_min,
        sr_max,
        bpm_min,
        bpm_max,
        length_min,
        eff_len_max,
        min_ln_percent,
        max_ln_percent,
        min_chordjack,
        max_chordjack,
        only_popular,
        limit,
    )
    .map_err(|e| format!("Błąd zapytania Odkrywaj: {e}"))
}

fn push_skill_bucket(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "stream" | "speed" | "stamina" => Some("stream"),
        "js" | "jumpstream" => Some("js"),
        "hs" | "handstream" => Some("hs"),
        "cj" | "chordjack" => Some("cj"),
        "speedjack" | "sj" => Some("speedjack"),
        "tech" => Some("tech"),
        "ln" => Some("ln"),
        _ => None,
    }
}

pub fn pick_weakest_style(profiles: &[SkillProfileRecord]) -> String {
    let mut played_buckets: HashMap<&'static str, (f64, usize)> = HashMap::new();
    let mut all_buckets: HashMap<&'static str, (f64, usize)> = HashMap::new();
    for p in profiles {
        let Some(bucket) = push_skill_bucket(&p.skill_name) else {
            continue;
        };
        if p.comfort_level <= 0.0 {
            continue;
        }
        let w = p.sample_count.max(1) as usize;
        let ae = all_buckets.entry(bucket).or_insert((0.0, 0));
        ae.0 += p.comfort_level * w as f64;
        ae.1 += w;
        if !p.is_estimated && p.sample_count > 0 {
            let pe = played_buckets.entry(bucket).or_insert((0.0, 0));
            pe.0 += p.comfort_level * w as f64;
            pe.1 += w;
        }
    }
    let src = if !played_buckets.is_empty() {
        played_buckets
    } else {
        all_buckets
    };
    src.into_iter()
        .filter(|(_, (_, w))| *w > 0)
        .map(|(b, (sum, w))| (b, sum / w as f64))
        .min_by(|a, b| a.1.total_cmp(&b.1).then_with(|| a.0.cmp(b.0)))
        .map(|(b, _)| b.to_string())
        .unwrap_or_else(|| "stream".to_string())
}

fn push_allowed_rates(min_rate: i32, max_rate: i32) -> Vec<i32> {
    let mut out = Vec::new();
    let mut r = PUSH_RATE_MIN;
    while r <= PUSH_RATE_MAX {
        if r >= min_rate && r <= max_rate {
            out.push(r);
        }
        r += PUSH_RATE_STEP;
    }
    out
}

#[allow(dead_code)]
pub fn recommend_push_and_rate_adjust(
    db: &Database,
    target_style: Option<&str>,
    only_new_unplayed: bool,
    limit: usize,
) -> Result<PushResult, String> {
    recommend_push_with_options(db, target_style, only_new_unplayed, None, limit)
}

pub fn recommend_push_with_options(
    db: &Database,
    target_style: Option<&str>,
    only_new_unplayed: bool,
    max_duration_sec: Option<i32>,
    limit: usize,
) -> Result<PushResult, String> {
    recommend_push_with_mode(db, target_style, only_new_unplayed, max_duration_sec, limit, None)
}

const PUSH_MAX_DAN_OVER: f64 = 1.50;
const PUSH_MAX_DAN_OVER_ESTIMATED: f64 = 1.00;
const PUSH_MIN_DAN_UNDER: f64 = 0.90;
const PUSH_EST_SLOPE_UP: f64 = 14.0;
const PUSH_EST_SLOPE_DOWN: f64 = 12.0;

fn estimate_dan_from_base_rate(base_raw: f64, rate_pct: i32) -> f64 {
    let rate_mult = rate_pct as f64 / 100.0;
    if rate_pct > 100 {
        base_raw + (rate_mult - 1.0) * PUSH_EST_SLOPE_UP
    } else if rate_pct < 100 {
        (base_raw - (1.0 - rate_mult) * PUSH_EST_SLOPE_DOWN).max(0.5)
    } else {
        base_raw
    }
}

pub(crate) fn format_estimated_rate_dan_label(base_raw: f64, rate_pct: i32, is_ln: bool) -> (f64, String) {
    let est_raw = estimate_dan_from_base_rate(base_raw, rate_pct);
    let label = format!(
        "~{}",
        pretty_dan_name(&format_unified_dan_num(est_raw, is_ln), is_ln)
    );
    (est_raw, label)
}

fn is_high_chordjack_msd(d: &crate::db::DanEstimateRecord) -> bool {
    let entries = crate::dan_engine::parse_msd_entries(&d.msd_json);
    if entries.is_empty() {
        return false;
    }
    let mut cj = 0.0_f64;
    let mut sj = 0.0_f64;
    let mut best_non_jack = 0.0_f64;
    for (k, v) in entries {
        if !v.is_finite() || v <= 0.0 {
            continue;
        }
        match k.as_str() {
            "Chordjack" => cj = cj.max(v),
            "JackSpeed" => sj = sj.max(v),
            "Stream" | "Jumpstream" | "Handstream" | "Technical" => {
                best_non_jack = best_non_jack.max(v);
            }
            _ => {}
        }
    }
    if cj <= 0.0 {
        return false;
    }
    cj >= 19.0
        || (best_non_jack > 0.0 && cj >= best_non_jack - 2.2)
        || (d.primary_tile.eq_ignore_ascii_case("jack") && cj >= sj)
}

fn cache_style_conflicts_with_push(
    chosen_style: &str,
    cache: Option<&crate::db::CachedMapAnalysis>,
    ln_ratio: f64,
) -> bool {
    let Some(c) = cache else {
        return false;
    };
    let req = chosen_style.trim().to_ascii_lowercase();
    if req.is_empty() || req == "all" {
        return false;
    }
    let mix = crate::dan_engine::compute_style_mix(
        None,
        Some((
            c.chordjack_score,
            c.speedjack_score,
            c.stream_score,
            c.tech_score,
            c.ln_percent,
        )),
        ln_ratio,
        4,
    );
    if mix.is_empty() {
        return false;
    }
    let matches_req = |k: &str| -> bool {
        match req.as_str() {
            "stream" => matches!(k, "stream" | "speed" | "stamina"),
            "cj" => k == "cj",
            "speedjack" => k == "speedjack",
            "tech" => k == "tech",
            "ln" => k == "ln",
            // analysis_cache lacks dedicated js/hs columns, so foreign keys like stream/cj/speedjack never match js/hs
            "js" | "hs" => false,
            _ => k == req,
        }
    };
    let in_top2 = mix.iter().take(2).any(|e| matches_req(&e.key));
    mix[0].pct > 45.0 && !matches_req(&mix[0].key) && !in_top2
}

fn estimate_rate_metrics_from_100(
    m100: &BeatmapRateMetricsRecord,
    rate_pct: i32,
) -> BeatmapRateMetricsRecord {
    let rm = (rate_pct.max(25) as f64) / 100.0;
    let pp_mult = rm.powf(2.0);
    BeatmapRateMetricsRecord {
        beatmap_id: m100.beatmap_id,
        rate_pct,
        is_ranked_rate: false,
        rosu_sr: m100.rosu_sr * rm.powf(0.85),
        rosu_pp_92: m100.rosu_pp_92 * pp_mult,
        rosu_pp_94: m100.rosu_pp_94 * pp_mult,
        rosu_pp_95: m100.rosu_pp_95 * pp_mult,
        rosu_pp_96: m100.rosu_pp_96 * pp_mult,
        rosu_pp_97: m100.rosu_pp_97 * pp_mult,
        rosu_pp_98: m100.rosu_pp_98 * pp_mult,
        rosu_pp_99: m100.rosu_pp_99 * pp_mult,
        is_vibro_at_rate: m100.is_vibro_at_rate,
        max_combo: m100.max_combo,
        n_objects: m100.n_objects,
        n_hold_notes: m100.n_hold_notes,
        is_convert: m100.is_convert,
    }
}

fn push_style_compatible_at_rate(requested_style: &str, resolved_style: &str) -> bool {
    let req = requested_style.trim().to_ascii_lowercase();
    let res = resolved_style.trim().to_ascii_lowercase();
    if req.is_empty() || req == "all" {
        return true;
    }
    match req.as_str() {
        "cj" | "speedjack" => matches!(res.as_str(), "cj" | "speedjack" | "jack" | "hybrid"),
        "stream" => matches!(res.as_str(), "stream" | "speed" | "stamina" | "hybrid" | "js" | "hs"),
        "js" | "hs" | "tech" | "ln" => res == req || res == "hybrid",
        _ => res != "cj",
    }
}

pub fn recommend_push_with_mode(
    db: &Database,
    target_style: Option<&str>,
    only_new_unplayed: bool,
    max_duration_sec: Option<i32>,
    limit: usize,
    nomod_only: Option<bool>,
) -> Result<PushResult, String> {
    recommend_push_with_mode_and_cache(
        db,
        target_style,
        only_new_unplayed,
        max_duration_sec,
        limit,
        nomod_only,
        None,
    )
}

pub fn recommend_push_with_mode_and_cache(
    db: &Database,
    target_style: Option<&str>,
    only_new_unplayed: bool,
    max_duration_sec: Option<i32>,
    limit: usize,
    nomod_only: Option<bool>,
    osu_cache_dir: Option<&std::path::Path>,
) -> Result<PushResult, String> {
    let total_4k = db.count_beatmaps().unwrap_or(0);
    let profiles = db
        .list_skill_profiles()
        .map_err(|e| format!("Błąd odczytu skill_profile: {e}"))?;
    let explicit_style = target_style
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty() && s != "all");
    let _auto_style = explicit_style.is_none();
    let chosen_style = explicit_style.unwrap_or_else(|| pick_weakest_style(&profiles));

    if total_4k == 0 {
        return Ok(PushResult {
            target_style: chosen_style,
            items: Vec::new(),
            needs_scan: true,
        });
    }

    let scores = db
        .list_player_scores()
        .map_err(|e| format!("Błąd odczytu player_scores: {e}"))?;
    let beatmaps = db
        .list_beatmaps()
        .map_err(|e| format!("Błąd odczytu beatmaps: {e}"))?;
    let all_metrics = db
        .list_all_beatmap_rate_metrics()
        .map_err(|e| format!("Błąd odczytu beatmap_metrics_by_rate: {e}"))?;

    let mut metrics_by_map: HashMap<i64, HashMap<i32, BeatmapRateMetricsRecord>> = HashMap::new();
    let mut flat_metrics: HashMap<(i64, i32), BeatmapRateMetricsRecord> = HashMap::new();
    for m in all_metrics {
        flat_metrics.insert((m.beatmap_id, m.rate_pct), m.clone());
        metrics_by_map
            .entry(m.beatmap_id)
            .or_default()
            .insert(m.rate_pct, m);
    }

    let top100_scores: Vec<PlayerScoreRecord> = scores
        .iter()
        .filter(|s| s.is_top100 && !crate::player_profiler::has_disqualifying_mod(&s.mods_json))
        .cloned()
        .collect();
    let global_comfort = compute_global_comfort(&top100_scores, &flat_metrics);
    let top100_acc_305 = compute_top100_median_acc_305(&top100_scores);
    let mut push_profile_bpms: Vec<f64> = profiles
        .iter()
        .filter(|p| !p.is_estimated && p.comfort_bpm > 0.0)
        .map(|p| p.comfort_bpm)
        .collect();
    let push_fallback_bpm = if push_profile_bpms.is_empty() {
        160.0
    } else {
        median_sorted(&mut push_profile_bpms)
    };

    let mut scores_by_bmid: HashMap<i64, Vec<&PlayerScoreRecord>> = HashMap::new();
    for s in &scores {
        scores_by_bmid.entry(s.beatmap_id).or_default().push(s);
    }
    let played_bmids: HashSet<i64> = scores.iter().map(|s| s.beatmap_id).collect();
    let blocked_new_sets: HashSet<i64> = if only_new_unplayed {
        db.get_owned_or_played_beatmapset_ids().unwrap_or_default()
    } else {
        HashSet::new()
    };
    let dismissed_bmids = db.get_dismissed_beatmap_ids().unwrap_or_default();
    let push_peers = db.get_peer_count_map_for_tier("push").unwrap_or_default();

    let mut bm_ln_by_id: HashMap<i64, f64> = HashMap::with_capacity(beatmaps.len());
    let mut bm_path_by_id: HashMap<i64, String> = HashMap::with_capacity(beatmaps.len());
    for bm in &beatmaps {
        bm_ln_by_id.insert(bm.beatmap_id, bm.ln_ratio);
        bm_path_by_id.insert(bm.beatmap_id, bm.osu_file_path.clone());
    }
    let mut push_dan_map: HashMap<(i64, i32), crate::db::DanEstimateRecord> = HashMap::new();
    if let Ok(all_d) = db.list_all_dan_estimates() {
        for r in all_d {
            push_dan_map.insert((r.beatmap_id, r.rate_pct), r);
        }
    }
    let mut rc_top_dans: Vec<f64> = Vec::new();
    let mut ln_top_dans: Vec<f64> = Vec::new();
    for s in &top100_scores {
        if let Some(d) = push_dan_map
            .get(&(s.beatmap_id, s.rate_pct))
            .or_else(|| if s.rate_pct == 100 { push_dan_map.get(&(s.beatmap_id, 100)) } else { None })
        {
            let bm_ln = bm_ln_by_id.get(&s.beatmap_id).copied().unwrap_or(d.ln_ratio);
            let is_ln = d.family == "ln" || (bm_ln >= 0.45 && d.ln_raw_dan.is_some());
            let dv = if is_ln && d.family != "ln" {
                d.ln_raw_dan.unwrap_or(d.raw_dan)
            } else {
                d.raw_dan
            };
            if dv.is_finite() && dv > 0.0 {
                if is_ln {
                    ln_top_dans.push(dv);
                } else {
                    rc_top_dans.push(dv);
                }
            }
        }
    }
    let score_bm_ids: HashSet<i64> = scores.iter().map(|s| s.beatmap_id).collect();
    let push_bm_map: HashMap<i64, BeatmapRecord> = beatmaps.iter().filter(|b| score_bm_ids.contains(&b.beatmap_id)).map(|b| (b.beatmap_id, b.clone())).collect();
    let real_push_dan = compute_real_dan_profile(db, &scores, &push_bm_map, None, &mut push_dan_map);
    let fb_rc_push = if rc_top_dans.len() >= 3 { Some(percentile_sorted(&mut rc_top_dans, 0.55)) } else { None };
    let fb_ln_push = if ln_top_dans.len() >= 3 { Some(percentile_sorted(&mut ln_top_dans, 0.55)) } else { None };
    let player_rc_dan_push = if real_push_dan.using_real_engine { real_push_dan.rc_top100.or(fb_rc_push) } else { fb_rc_push };
    let player_ln_dan_push = if real_push_dan.using_real_engine { real_push_dan.ln_top100.or(fb_ln_push) } else { fb_ln_push };

    let mut candidates: Vec<(f64, bool, PushItem)> = Vec::new();
    for bm in beatmaps {
        if bm.key_count != 4
            || bm.has_bpm_gimmick
            || bm.dominant_style.eq_ignore_ascii_case("sv")
            || dismissed_bmids.contains(&bm.beatmap_id)
        {
            continue;
        }
        let eff_style_100 = crate::dan_engine::resolve_display_style(
            &bm.dominant_style,
            bm.ln_ratio,
            push_dan_map.get(&(bm.beatmap_id, 100)),
            false,
        );
        let style_ok = if chosen_style == "stream" {
            matches!(
                eff_style_100.as_str(),
                "stream" | "speed" | "stamina"
            )
        } else {
            eff_style_100.eq_ignore_ascii_case(&chosen_style)
        };
        if !style_ok {
            continue;
        }
        if only_new_unplayed
            && (bm.in_lazer_library
                || played_bmids.contains(&bm.beatmap_id)
                || (bm.beatmapset_id > 0 && blocked_new_sets.contains(&bm.beatmapset_id)))
        {
            continue;
        }

        let (style_comfort, base_acc) = resolve_style_comfort_and_base_acc(
            &bm.dominant_style,
            &profiles,
            global_comfort,
            top100_acc_305,
        );
        let is_stamina =
            bm.dominant_style.eq_ignore_ascii_case("stamina") || bm.is_stamina_trap;
        let (win_min, win_max) = if is_stamina {
            (PUSH_STAMINA_ACC_MIN, PUSH_STAMINA_ACC_MAX)
        } else {
            (PUSH_STD_ACC_MIN, PUSH_STD_ACC_MAX)
        };
        let target_acc = (win_min + win_max) * 0.5;
        let max_cap = max_uprate_for_style(&bm.dominant_style, bm.is_stamina_trap);
        let promote_acc = if bm.dominant_style.eq_ignore_ascii_case("cj") {
            CJ_PROMOTE_ACC
        } else {
            UPRATE_TRIGGER_ACC
        };

        let map_scores = scores_by_bmid
            .get(&bm.beatmap_id)
            .map(|v| v.as_slice())
            .unwrap_or(&[]);

        // Inspect player_scores for 100%, downrates, and uprates
        let score_100 = map_scores
            .iter()
            .filter(|s| s.rate_pct == 100)
            .max_by(|a, b| a.passed.cmp(&b.passed).then_with(|| a.acc_305.total_cmp(&b.acc_305)));
        let cleared_downrate = map_scores
            .iter()
            .filter(|s| s.rate_pct < 100 && s.passed && s.acc_305 >= DOWNRATE_PROMOTE_ACC)
            .map(|s| s.rate_pct)
            .max();
        let cleared_uprate = map_scores
            .iter()
            .filter(|s| s.rate_pct >= 100 && s.passed && s.acc_305 >= promote_acc)
            .map(|s| s.rate_pct)
            .max();

        // Determine candidate rate window [r_min, r_max]
        let metrics_100 = get_or_compute_rate_metrics(db, &bm, 100, &mut metrics_by_map);
        let exp_acc_100 = metrics_100
            .as_ref()
            .map(|m| compute_expected_acc(base_acc, m.rosu_sr, style_comfort))
            .unwrap_or(base_acc);

        let (r_min, r_max, preferred_exact): (i32, i32, Option<i32>) = if let Some(down_r) = cleared_downrate {
            let next_r = (down_r + PUSH_RATE_STEP).min(100);
            (next_r, 100, Some(next_r))
        } else if let Some(up_r) = cleared_uprate {
            let next_r = (up_r + PUSH_RATE_STEP).min(max_cap);
            (105.min(max_cap), max_cap, Some(next_r))
        } else if let Some(s100) = score_100 {
            if !s100.passed || s100.acc_305 < DOWNRATE_TRIGGER_ACC {
                (PUSH_RATE_MIN, 95, None)
            } else if s100.passed && s100.acc_305 >= promote_acc {
                (105.min(max_cap), max_cap, None)
            } else {
                (PUSH_RATE_MIN, max_cap, Some(100))
            }
        } else if exp_acc_100 < DOWNRATE_TRIGGER_ACC {
            (PUSH_RATE_MIN, 95, None)
        } else if exp_acc_100 >= UPRATE_TRIGGER_ACC {
            (105.min(max_cap), max_cap, None)
        } else if exp_acc_100 >= win_min - 0.5 && exp_acc_100 <= win_max + 0.5 {
            (100, 100, Some(100))
        } else {
            (PUSH_RATE_MIN, max_cap, None)
        };

        let mut best_choice: Option<(f64, i32, BeatmapRateMetricsRecord, f64)> = None;
        let push_rates: Vec<i32> = match nomod_only {
            Some(true) => vec![100],
            Some(false) => push_allowed_rates(r_min, r_max)
                .into_iter()
                .filter(|&r| r != 100)
                .collect(),
            None => push_allowed_rates(r_min, r_max),
        };
        for &rate_pct in &push_rates {
            // Never allow 135..=145 (already impossible due to PUSH_RATE_MAX = 130, explicit guard too)
            if (135..=145).contains(&rate_pct) {
                continue;
            }
            let Some(m) = get_or_compute_rate_metrics(db, &bm, rate_pct, &mut metrics_by_map) else {
                continue;
            };
            if bm.is_vibro_base || m.is_vibro_at_rate {
                continue;
            }
            let rate_mult = rate_pct as f64 / 100.0;
            let eff_drain = bm.drain_sec / rate_mult;
            if let Some(max_d) = max_duration_sec {
                if max_d > 0 && eff_drain > max_d as f64 {
                    continue;
                }
            }
            let style_bpm_ref = resolve_style_comfort_bpm(&bm.dominant_style, &profiles, push_fallback_bpm);
            let eff_bpm = bm.bpm_mode * rate_mult;
            if (eff_bpm > 275.0 && style_bpm_ref < 0.90 * eff_bpm)
                || (eff_bpm > 210.0 && eff_bpm > style_bpm_ref * 1.45)
                || (rate_pct > 100
                    && eff_bpm > 265.0
                    && !matches!(chosen_style.as_str(), "speed" | "stream"))
                || (rate_pct > 100 && eff_bpm > 270.0 && style_bpm_ref < eff_bpm)
            {
                continue;
            }
            // Fast pre-filter against player Dan using cached rate Dan or conservative d100 extrapolation.
            let is_ln_cand = bm.ln_ratio >= 0.45
                || bm.dominant_style.eq_ignore_ascii_case("ln");
            let ref_dan_cand = if is_ln_cand {
                player_ln_dan_push.or(player_rc_dan_push)
            } else {
                player_rc_dan_push.or(player_ln_dan_push)
            };
            if let Some(pd) = ref_dan_cand {
                let est_opt = if let Some(d_exact) = push_dan_map.get(&(bm.beatmap_id, rate_pct)) {
                    Some(if is_ln_cand && d_exact.family != "ln" {
                        d_exact.ln_raw_dan.unwrap_or(d_exact.raw_dan)
                    } else {
                        d_exact.raw_dan
                    })
                } else if rate_pct != 100 {
                    push_dan_map.get(&(bm.beatmap_id, 100)).map(|d100| {
                        let base_raw = if is_ln_cand && d100.family != "ln" {
                            d100.ln_raw_dan.unwrap_or(d100.raw_dan)
                        } else {
                            d100.raw_dan
                        };
                        estimate_dan_from_base_rate(base_raw, rate_pct)
                    })
                } else {
                    None
                };
                if let Some(est_raw) = est_opt {
                    let margin = if push_dan_map.contains_key(&(bm.beatmap_id, rate_pct)) {
                        0.0
                    } else {
                        0.60
                    };
                    if est_raw > pd + PUSH_MAX_DAN_OVER + margin
                        || est_raw < pd - PUSH_MIN_DAN_UNDER - margin
                    {
                        continue;
                    }
                }
            }
            let bpm_penalty = if eff_bpm > style_bpm_ref * 1.25 {
                5.0
            } else if eff_bpm > style_bpm_ref * 1.15 {
                1.0
            } else {
                0.0
            };
            let exp_acc = compute_expected_acc(base_acc, m.rosu_sr, style_comfort);
            if nomod_only == Some(true) && !(90.0..=98.2).contains(&exp_acc) {
                continue;
            }
            if exp_acc < 85.0 {
                continue;
            }
            let dist_window = if exp_acc < win_min {
                win_min - exp_acc
            } else if exp_acc > win_max {
                exp_acc - win_max
            } else {
                0.0
            };
            let exact_bonus = if preferred_exact == Some(rate_pct) {
                -1.5
            } else {
                0.0
            };
            let ranked_bonus = if is_ranked_pp(&bm.ranked_status, rate_pct) {
                -0.05
            } else {
                0.0
            };
            let peer_cnt = push_peers.get(&(bm.beatmap_id, rate_pct)).copied().unwrap_or(0);
            let peer_bonus = -(peer_cnt.min(10) as f64) * 0.15;
            let penalty = dist_window
                + (exp_acc - target_acc).abs() * 0.15
                + exact_bonus
                + ranked_bonus
                + peer_bonus
                + bpm_penalty;

            match &best_choice {
                None => best_choice = Some((penalty, rate_pct, m, exp_acc)),
                Some((best_p, _, _, _)) if penalty < *best_p => {
                    best_choice = Some((penalty, rate_pct, m, exp_acc));
                }
                _ => {}
            }
        }

        let mut is_estimated_rate = false;
        let Some((penalty, rate_pct, m, exp_acc)) = best_choice.or_else(|| {
            // Careful fallback for unowned maps without cached 105..=130% metrics,
            // gated by dan_estimates_cache @ 100%, tighter Dan ceiling, and chordjack guard.
            if nomod_only == Some(true) || bm.is_vibro_base {
                return None;
            }
            let m100 = metrics_100.as_ref()?;
            if m100.rosu_sr <= 0.0 {
                return None;
            }
            let d100 = push_dan_map.get(&(bm.beatmap_id, 100))?;
            let is_ln_cand = d100.family == "ln" || bm.ln_ratio >= 0.45 || bm.dominant_style.eq_ignore_ascii_case("ln");
            let is_jack_req = matches!(chosen_style.as_str(), "cj" | "speedjack");
            if !is_jack_req && !is_ln_cand && is_high_chordjack_msd(d100) {
                return None;
            }
            let resolved_100 = crate::dan_engine::resolve_display_style(
                &bm.dominant_style,
                bm.ln_ratio,
                Some(d100),
                false,
            );
            if !push_style_compatible_at_rate(&chosen_style, &resolved_100) {
                return None;
            }
            let ref_dan_cand = if is_ln_cand {
                player_ln_dan_push.or(player_rc_dan_push)
            } else {
                player_rc_dan_push.or(player_ln_dan_push)
            }?;
            let base_raw = if is_ln_cand && d100.family != "ln" {
                d100.ln_raw_dan.unwrap_or(d100.raw_dan)
            } else {
                d100.raw_dan
            };
            let style_bpm_ref = resolve_style_comfort_bpm(&bm.dominant_style, &profiles, push_fallback_bpm);
            let mut best_fb: Option<(f64, i32, BeatmapRateMetricsRecord, f64)> = None;
            for &rate_pct in &push_rates {
                if !(105..=130).contains(&rate_pct) || rate_pct > max_cap {
                    continue;
                }
                let rate_mult = rate_pct as f64 / 100.0;
                let eff_drain = bm.drain_sec / rate_mult;
                if let Some(max_d) = max_duration_sec {
                    if max_d > 0 && eff_drain > max_d as f64 {
                        continue;
                    }
                }
                let eff_bpm = bm.bpm_mode * rate_mult;
                if (eff_bpm > 275.0 && style_bpm_ref < 0.90 * eff_bpm)
                    || (eff_bpm > 210.0 && eff_bpm > style_bpm_ref * 1.45)
                    || (eff_bpm > 265.0 && !matches!(chosen_style.as_str(), "speed" | "stream"))
                    || (eff_bpm > 270.0 && style_bpm_ref < eff_bpm)
                {
                    continue;
                }
                let est_raw = estimate_dan_from_base_rate(base_raw, rate_pct);
                if est_raw > ref_dan_cand + PUSH_MAX_DAN_OVER_ESTIMATED
                    || est_raw < ref_dan_cand - PUSH_MIN_DAN_UNDER
                {
                    continue;
                }
                let m_est = estimate_rate_metrics_from_100(m100, rate_pct);
                let exp_acc = compute_expected_acc(base_acc, m_est.rosu_sr, style_comfort);
                if exp_acc < 85.0 {
                    continue;
                }
                let dist_window = if exp_acc < win_min {
                    win_min - exp_acc
                } else if exp_acc > win_max {
                    exp_acc - win_max
                } else {
                    0.0
                };
                let target_dan = ref_dan_cand + 0.35;
                let pen = dist_window + (est_raw - target_dan).abs() * 0.8 + (exp_acc - target_acc).abs() * 0.15;
                match &best_fb {
                    None => best_fb = Some((pen, rate_pct, m_est, exp_acc)),
                    Some((bp, _, _, _)) if pen < *bp => best_fb = Some((pen, rate_pct, m_est, exp_acc)),
                    _ => {}
                }
            }
            if best_fb.is_some() {
                is_estimated_rate = true;
            }
            best_fb
        }) else {
            continue;
        };

        let peer_count = push_peers.get(&(bm.beatmap_id, rate_pct)).copied().unwrap_or(0);

        let potential_pp = estimate_pp_from_cache_or_file(
            &m,
            exp_acc,
            true,
            Some(&bm.osu_file_path),
        );
        let push_direction = if rate_pct < 100 {
            "downrate"
        } else if rate_pct == 100 {
            "native"
        } else {
            "uprate"
        }
        .to_string();
        let stamina_warning = is_stamina && exp_acc < PUSH_STAMINA_WARNING_ACC;
        let rate_mult = rate_pct as f64 / 100.0;
        let cache_full = db.get_cached_analysis(bm.beatmap_id).ok().flatten();
        let meta = cache_full.as_ref().map(|c| BeatmapCacheMeta {
            title: c.title.clone(),
            artist: c.artist.clone(),
            version: c.version.clone(),
            creator: c.creator.clone(),
            genre_name: c.genre_name.clone(),
            language_name: c.language_name.clone(),
            tags: c.tags.clone(),
            favourite_count: c.favourite_count,
            play_count: c.play_count,
            chordjack_score: c.chordjack_score,
            speedjack_score: c.speedjack_score,
            density_profile: c.density_profile.clone(),
        });

        candidates.push((
            penalty,
            is_estimated_rate,
            PushItem {
                beatmap_id: bm.beatmap_id,
                beatmapset_id: bm.beatmapset_id,
                ranked_status: bm.ranked_status.clone(),
                dominant_style: bm.dominant_style.clone(),
                rate_pct,
                is_ranked_pp: is_ranked_pp(&bm.ranked_status, rate_pct),
                push_direction,
                rosu_sr: m.rosu_sr,
                expected_acc: exp_acc,
                ln_ratio: bm.ln_ratio,
                is_new_unplayed: false,
                dan_label: None,
                potential_pp,
                drain_sec: bm.drain_sec / rate_mult,
                effective_bpm: bm.bpm_mode * rate_mult,
                stamina_warning,
                is_stamina_trap: bm.is_stamina_trap,
                in_lazer_library: bm.in_lazer_library,
                peer_count,
                meta,
            },
        ));
    }

    candidates.sort_by(|a, b| {
        a.1.cmp(&b.1)
            .then_with(|| a.0.total_cmp(&b.0))
            .then_with(|| a.2.beatmap_id.cmp(&b.2.beatmap_id))
    });
    let mut tier1: Vec<PushItem> = Vec::new();
    let mut tier2: Vec<PushItem> = Vec::new();
    let mut tier3_estimated: Vec<PushItem> = Vec::new();
    let mut seen_verify_sets: HashSet<i64> = HashSet::new();
    let mut dan_budget = 48usize;
    let max_items = limit.max(1);
    for (_, is_estimated_rate, mut it) in candidates {
        if let Some(ref m) = it.meta {
            if m.title.to_ascii_lowercase().contains("vibro")
                || m.version.to_ascii_lowercase().contains("vibro")
            {
                continue;
            }
        }
        if tier1.len() >= max_items.saturating_mul(2)
            || (it.beatmapset_id > 0 && seen_verify_sets.contains(&it.beatmapset_id))
        {
            continue;
        }
        it.is_new_unplayed = !played_bmids.contains(&it.beatmap_id);

        if is_estimated_rate {
            let exact_or_lazy = if let Some(d) = push_dan_map.get(&(it.beatmap_id, it.rate_pct)) {
                Some(d.clone())
            } else if it.rate_pct != 100 && dan_budget > 0 {
                let osu_path = bm_path_by_id
                    .get(&it.beatmap_id)
                    .map(|s| s.as_str())
                    .unwrap_or("");
                crate::dan_engine::get_or_compute_dan(
                    db,
                    it.beatmap_id,
                    osu_path,
                    osu_cache_dir,
                    it.rate_pct,
                    None,
                    &mut push_dan_map,
                    &mut dan_budget,
                )
            } else {
                None
            };
            if let Some(d) = exact_or_lazy {
                let is_ln = d.family == "ln" || (it.ln_ratio >= 0.45 && d.ln_raw_dan.is_some());
                let (eff_raw, disp) = if is_ln && d.family != "ln" {
                    (
                        d.ln_raw_dan.unwrap_or(d.raw_dan),
                        d.ln_display_name.as_deref().unwrap_or(&d.display_name),
                    )
                } else {
                    (d.raw_dan, d.display_name.as_str())
                };
                it.dominant_style = crate::dan_engine::resolve_display_style(
                    &it.dominant_style,
                    it.ln_ratio,
                    Some(&d),
                    false,
                );
                if !push_style_compatible_at_rate(&chosen_style, &it.dominant_style) {
                    continue;
                }
                it.dan_label = Some(pretty_dan_name(disp, is_ln));
                let ref_dan = if is_ln {
                    player_ln_dan_push.or(player_rc_dan_push)
                } else {
                    player_rc_dan_push.or(player_ln_dan_push)
                };
                if let Some(pd) = ref_dan {
                    if eff_raw > pd + PUSH_MAX_DAN_OVER || eff_raw < pd - PUSH_MIN_DAN_UNDER {
                        continue;
                    }
                    let pass_bar = if is_ln { LN_DAN_PASS_BAR_ACC_305 } else { RC_DAN_PASS_BAR_ACC_305 };
                    let dd = eff_raw - pd;
                    let dan_acc = (pass_bar - dd.max(0.0) * 2.5 + (-dd).max(0.0) * 1.1).clamp(86.0, 98.2);
                    it.expected_acc = (0.65 * dan_acc + 0.35 * it.expected_acc).clamp(86.0, 98.2);
                }
                if it.beatmapset_id > 0 {
                    seen_verify_sets.insert(it.beatmapset_id);
                }
                tier2.push(it);
                continue;
            }
            if let Some(d100) = push_dan_map.get(&(it.beatmap_id, 100)) {
                let is_ln = d100.family == "ln" || (it.ln_ratio >= 0.45 && d100.ln_raw_dan.is_some());
                let base_raw = if is_ln && d100.family != "ln" {
                    d100.ln_raw_dan.unwrap_or(d100.raw_dan)
                } else {
                    d100.raw_dan
                };
                let (_, est_label) = format_estimated_rate_dan_label(base_raw, it.rate_pct, is_ln);
                it.dominant_style = crate::dan_engine::resolve_display_style(
                    &it.dominant_style,
                    it.ln_ratio,
                    Some(d100),
                    false,
                );
                if !push_style_compatible_at_rate(&chosen_style, &it.dominant_style) {
                    continue;
                }
                it.dan_label = Some(est_label);
                if it.beatmapset_id > 0 {
                    seen_verify_sets.insert(it.beatmapset_id);
                }
                tier3_estimated.push(it);
            }
            continue;
        }

        // Compute real Dan/MSD on-demand for uncached rate-adjusted candidates when local .osu exists.
        let dan_rec_opt = if let Some(d) = push_dan_map.get(&(it.beatmap_id, it.rate_pct)) {
            Some(d.clone())
        } else if it.rate_pct != 100 && dan_budget > 0 {
            let osu_path = bm_path_by_id
                .get(&it.beatmap_id)
                .map(|s| s.as_str())
                .unwrap_or("");
            crate::dan_engine::get_or_compute_dan(
                db,
                it.beatmap_id,
                osu_path,
                osu_cache_dir,
                it.rate_pct,
                None,
                &mut push_dan_map,
                &mut dan_budget,
            )
        } else {
            None
        };

        if let Some(d) = dan_rec_opt {
            let is_ln = d.family == "ln" || (it.ln_ratio >= 0.45 && d.ln_raw_dan.is_some());
            let (eff_raw, disp) = if is_ln && d.family != "ln" {
                (
                    d.ln_raw_dan.unwrap_or(d.raw_dan),
                    d.ln_display_name.as_deref().unwrap_or(&d.display_name),
                )
            } else {
                (d.raw_dan, d.display_name.as_str())
            };
            it.dan_label = Some(pretty_dan_name(disp, is_ln));

            let resolved_style = crate::dan_engine::resolve_display_style(
                &it.dominant_style,
                it.ln_ratio,
                Some(&d),
                false,
            );
            if !push_style_compatible_at_rate(&chosen_style, &resolved_style) {
                continue;
            }
            it.dominant_style = resolved_style;

            let ref_dan = if is_ln {
                player_ln_dan_push.or(player_rc_dan_push)
            } else {
                player_rc_dan_push.or(player_ln_dan_push)
            };
            if let Some(pd) = ref_dan {
                if eff_raw > pd + PUSH_MAX_DAN_OVER || eff_raw < pd - PUSH_MIN_DAN_UNDER {
                    continue;
                }
                let pass_bar = if is_ln { LN_DAN_PASS_BAR_ACC_305 } else { RC_DAN_PASS_BAR_ACC_305 };
                let dd = eff_raw - pd;
                let dan_acc = (pass_bar - dd.max(0.0) * 2.5 + (-dd).max(0.0) * 1.1).clamp(86.0, 98.2);
                it.expected_acc = (0.65 * dan_acc + 0.35 * it.expected_acc).clamp(86.0, 98.2);
                if it.beatmapset_id > 0 {
                    seen_verify_sets.insert(it.beatmapset_id);
                }
                if eff_raw <= pd + 1.25 && eff_raw >= pd - 0.35 {
                    tier1.push(it);
                } else {
                    tier2.push(it);
                }
                continue;
            }
        } else if let Some(d100) = push_dan_map.get(&(it.beatmap_id, 100)).cloned() {
            // Keep badge style synced with StyleMixBar's 100% fallback when exact rate Dan is missing.
            let resolved_100 = crate::dan_engine::resolve_display_style(
                &it.dominant_style,
                it.ln_ratio,
                Some(&d100),
                false,
            );
            if !push_style_compatible_at_rate(&chosen_style, &resolved_100) {
                continue;
            }
            it.dominant_style = resolved_100;
            if it.rate_pct != 100 {
                let is_ln = it.ln_ratio >= 0.45 || it.dominant_style.eq_ignore_ascii_case("ln");
                let ref_dan = if is_ln {
                    player_ln_dan_push.or(player_rc_dan_push)
                } else {
                    player_rc_dan_push.or(player_ln_dan_push)
                };
                if let Some(pd) = ref_dan {
                    let base_raw = if is_ln && d100.family != "ln" {
                        d100.ln_raw_dan.unwrap_or(d100.raw_dan)
                    } else {
                        d100.raw_dan
                    };
                    let (est_raw, est_label) = format_estimated_rate_dan_label(base_raw, it.rate_pct, is_ln);
                    if est_raw > pd + PUSH_MAX_DAN_OVER || est_raw < pd - PUSH_MIN_DAN_UNDER {
                        continue;
                    }
                    it.dan_label = Some(est_label);
                }
            }
        } else {
            // No dan_estimates_cache at all: reject clear conflicts against beatmap_analysis_cache.
            let cache_opt = db.get_cached_analysis(it.beatmap_id).ok().flatten();
            if cache_style_conflicts_with_push(&chosen_style, cache_opt.as_ref(), it.ln_ratio) {
                continue;
            }
        }
        if it.beatmapset_id > 0 {
            seen_verify_sets.insert(it.beatmapset_id);
        }
        tier2.push(it);
    }

    let mut seen_push_sets: HashSet<i64> = HashSet::new();
    let mut items: Vec<PushItem> = Vec::new();
    for it in tier1
        .into_iter()
        .chain(tier2.into_iter())
        .chain(tier3_estimated.into_iter())
    {
        if it.beatmapset_id > 0 && !seen_push_sets.insert(it.beatmapset_id) {
            continue;
        }
        items.push(it);
        if items.len() >= max_items {
            break;
        }
    }

    Ok(PushResult {
        target_style: chosen_style,
        items,
        needs_scan: false,
    })
}

fn get_or_compute_rate_metrics(
    db: &Database,
    bm: &BeatmapRecord,
    rate_pct: i32,
    metrics_by_map: &mut HashMap<i64, HashMap<i32, BeatmapRateMetricsRecord>>,
) -> Option<BeatmapRateMetricsRecord> {
    if let Some(m) = metrics_by_map
        .get(&bm.beatmap_id)
        .and_then(|by_r| by_r.get(&rate_pct))
    {
        if m.rosu_sr > 0.0 {
            return Some(m.clone());
        }
    }
    if !bm.osu_file_path.is_empty() {
        if let Ok(m) = ensure_rate_metrics_from_osu_path(db, bm.beatmap_id, &bm.osu_file_path, rate_pct)
        {
            metrics_by_map
                .entry(bm.beatmap_id)
                .or_default()
                .insert(rate_pct, m.clone());
            return Some(m);
        }
    }
    None
}

pub fn recover_meta_from_osu_file(
    db: &Database,
    beatmap_id: i64,
    beatmapset_id: i64,
    ranked_status: &str,
    rosu_sr: f64,
    osu_cache_dir: Option<&std::path::Path>,
) -> Option<BeatmapCacheMeta> {
    let stored_path = db
        .get_beatmap(beatmap_id)
        .ok()
        .flatten()
        .map(|b| b.osu_file_path)
        .unwrap_or_default();
    let resolved =
        crate::osu_parser::resolve_osu_file_path(beatmap_id, &stored_path, osu_cache_dir)?;
    let raw_bytes = std::fs::read(&resolved).ok()?;
    let content = String::from_utf8_lossy(&raw_bytes);
    let parsed = crate::osu_parser::parse_osu_4k(&content).ok()?;
    if parsed.title.trim().is_empty() {
        return None;
    }
    let cache_rec = crate::db::CachedMapAnalysis {
        beatmap_id,
        beatmapset_id,
        title: parsed.title.clone(),
        artist: parsed.artist.clone(),
        version: parsed.version.clone(),
        creator: parsed.creator.clone(),
        status: ranked_status.to_string(),
        star_rating: rosu_sr,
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
        style_label: parsed.style_label.clone(),
        density_profile: parsed.density_profile.clone(),
    };
    let _ = db.upsert_light_cache_meta(&cache_rec);
    Some(BeatmapCacheMeta {
        title: parsed.title,
        artist: parsed.artist,
        version: parsed.version,
        creator: parsed.creator,
        genre_name: String::new(),
        language_name: String::new(),
        tags: String::new(),
        favourite_count: 0,
        play_count: 0,
        chordjack_score: parsed.chordjack_score,
        speedjack_score: parsed.speedjack_score,
        density_profile: parsed.density_profile,
    })
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DanBrowserItem {
    pub beatmap_id: i64,
    pub beatmapset_id: i64,
    pub ranked_status: String,
    pub rate_pct: i32,
    pub family: String,
    pub dan_label: String,
    pub raw_dan: f64,
    pub primary_tile: String,
    pub all_tiles: Vec<String>,
    pub rosu_sr: f64,
    pub effective_bpm: f64,
    pub drain_sec: f64,
    pub ln_ratio: f64,
    pub is_new_unplayed: bool,
    pub in_lazer_library: bool,
    pub peer_count: i64,
    pub meta: Option<BeatmapCacheMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DanBrowserResult {
    pub items: Vec<DanBrowserItem>,
    #[serde(default)]
    pub total_matched: usize,
    pub total_analyzed: usize,
    pub total_with_osu: usize,
    pub newly_analyzed: usize,
    pub player_dan_regular: Option<String>,
    pub player_dan_ln: Option<String>,
    pub suggested_dan_lvl: Option<f64>,
}

#[allow(clippy::too_many_arguments)]
pub fn query_dan_browser(
    db: &Database,
    osu_cache_dir: Option<&std::path::Path>,
    family: &str,
    target_dan: f64,
    wide_range: bool,
    skill_tile: Option<&str>,
    rate_filter: Option<i32>,
    only_new_unplayed: bool,
    analyze_budget: usize,
    limit: usize,
) -> Result<DanBrowserResult, String> {
    let want_ln = family.trim().eq_ignore_ascii_case("ln");
    let target_family = if want_ln { "ln" } else { "rice" };
    let target_rate_for_scan = rate_filter.unwrap_or(100);
    let skill_req = skill_tile
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty() && s != "all");

    let beatmaps = db
        .list_beatmaps()
        .map_err(|e| format!("Błąd odczytu beatmaps: {e}"))?;
    let mut bms_by_id: HashMap<i64, BeatmapRecord> = HashMap::new();
    for bm in beatmaps {
        if bm.key_count == 4 {
            bms_by_id.insert(bm.beatmap_id, bm);
        }
    }

    let mut metrics_map: HashMap<(i64, i32), BeatmapRateMetricsRecord> = HashMap::new();
    if let Ok(all_m) = db.list_all_beatmap_rate_metrics() {
        for m in all_m {
            metrics_map.insert((m.beatmap_id, m.rate_pct), m);
        }
    }

    let scores = db.list_player_scores().unwrap_or_default();
    let played_bmids: HashSet<i64> = scores.iter().map(|s| s.beatmap_id).collect();
    let blocked_new_sets: HashSet<i64> = if only_new_unplayed {
        db.get_owned_or_played_beatmapset_ids().unwrap_or_default()
    } else {
        HashSet::new()
    };
    let dismissed = db.get_dismissed_beatmap_ids().unwrap_or_default();
    let peers = db.get_peer_count_map_any_tier().unwrap_or_default();

    let mut dan_cache: HashMap<(i64, i32), crate::db::DanEstimateRecord> = HashMap::new();
    if let Ok(rows_d) = db.list_all_dan_estimates() {
        for r in rows_d {
            dan_cache.insert((r.beatmap_id, r.rate_pct), r);
        }
    }

    // Calculate real player Dan profile (uses SQLite cache — fast after first PP Farm load)
    let real_dan = compute_real_dan_profile(db, &scores, &bms_by_id, osu_cache_dir, &mut dan_cache);

    // Count local 4K maps with .osu files and prioritize uncached ones closest to requested Dan
    let mut total_with_osu = 0usize;
    let mut scan_candidates: Vec<(i32, f64, i64)> = Vec::new();
    for bm in bms_by_id.values() {
        let has_osu = !bm.osu_file_path.is_empty() && std::path::Path::new(&bm.osu_file_path).is_file()
            || osu_cache_dir
                .map(|d| d.join(format!("{}.osu", bm.beatmap_id)).is_file())
                .unwrap_or(false);
        if !has_osu {
            continue;
        }
        total_with_osu += 1;
        if analyze_budget == 0 || dismissed.contains(&bm.beatmap_id) {
            continue;
        }
        if only_new_unplayed
            && (bm.in_lazer_library
                || played_bmids.contains(&bm.beatmap_id)
                || (bm.beatmapset_id > 0 && blocked_new_sets.contains(&bm.beatmapset_id)))
        {
            continue;
        }
        if dan_cache.contains_key(&(bm.beatmap_id, target_rate_for_scan)) {
            continue;
        }
        let approx_sr = metrics_map
            .get(&(bm.beatmap_id, target_rate_for_scan))
            .or_else(|| metrics_map.get(&(bm.beatmap_id, 100)))
            .map(|m| m.rosu_sr)
            .unwrap_or(0.0);
        let fam_mismatch = if want_ln {
            if bm.ln_ratio >= 0.45 { 0 } else if bm.ln_ratio >= 0.25 { 1 } else { 2 }
        } else if bm.ln_ratio < 0.45 {
            0
        } else {
            2
        };
        let sr_dist = if approx_sr > 0.0 {
            (sr_to_dan_level(approx_sr, want_ln) - target_dan).abs()
        } else {
            50.0
        };
        scan_candidates.push((fam_mismatch, sr_dist, bm.beatmap_id));
    }
    scan_candidates.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.total_cmp(&b.1))
            .then_with(|| a.2.cmp(&b.2))
    });

    let mut budget = analyze_budget;
    let mut newly_analyzed = 0usize;
    for (_, _, bmid) in scan_candidates {
        if budget == 0 {
            break;
        }
        let Some(bm) = bms_by_id.get(&bmid) else {
            continue;
        };
        if crate::dan_engine::get_or_compute_dan(
            db,
            bm.beatmap_id,
            &bm.osu_file_path,
            osu_cache_dir,
            target_rate_for_scan,
            None,
            &mut dan_cache,
            &mut budget,
        )
        .is_some()
        {
            newly_analyzed += 1;
        }
    }

    let half_span = if wide_range { 1.0 } else { 0.5 };
    let total_analyzed = dan_cache
        .values()
        .filter(|d| {
            let eff_ln = bms_by_id
                .get(&d.beatmap_id)
                .map(|bm| bm.ln_ratio.max(d.ln_ratio))
                .unwrap_or(d.ln_ratio);
            if want_ln { eff_ln >= 0.45 } else { eff_ln < 0.45 }
        })
        .count();

    let mut matches: Vec<(u8, u8, f64, i64, DanBrowserItem)> = Vec::new();
    for d in dan_cache.values() {
        if dismissed.contains(&d.beatmap_id) {
            continue;
        }
        if let Some(rf) = rate_filter {
            if d.rate_pct != rf {
                continue;
            }
        }
        let Some(bm) = bms_by_id.get(&d.beatmap_id) else {
            continue;
        };
        if only_new_unplayed
            && (bm.in_lazer_library
                || played_bmids.contains(&d.beatmap_id)
                || (bm.beatmapset_id > 0 && blocked_new_sets.contains(&bm.beatmapset_id)))
        {
            continue;
        }

        let eff_ln = bm.ln_ratio.max(d.ln_ratio);
        let is_ln_chart = eff_ln >= 0.45;
        if want_ln != is_ln_chart { continue; }
        let (matched_raw, matched_disp) = if want_ln {
            if let (Some(r), Some(n)) = (d.ln_raw_dan, d.ln_display_name.clone()) {
                (r, n)
            } else if d.family == "ln" {
                (d.raw_dan, d.display_name.clone())
            } else {
                continue;
            }
        } else if let (Some(r), Some(n)) = (d.rice_raw_dan, d.rice_display_name.clone()) {
            (r, n)
        } else if d.family == "rice" {
            (d.raw_dan, d.display_name.clone())
        } else {
            continue;
        };

        if matched_raw < target_dan - half_span || matched_raw >= target_dan + half_span {
            continue;
        }

        let all_tiles: Vec<String> = serde_json::from_str(&d.tiles_json).unwrap_or_default();
        let tile_prio: u8 = match &skill_req {
            None => 0,
            Some(sk) => {
                if d.primary_tile.eq_ignore_ascii_case(sk) {
                    0
                } else if all_tiles.iter().any(|t| t.eq_ignore_ascii_case(sk)) {
                    1
                } else {
                    continue;
                }
            }
        };

        let rosu_sr = metrics_map
            .get(&(d.beatmap_id, d.rate_pct))
            .or_else(|| metrics_map.get(&(d.beatmap_id, 100)))
            .map(|m| m.rosu_sr)
            .unwrap_or(0.0);
        let rate_mult = d.rate_pct.max(25) as f64 / 100.0;
        let peer_count = peers.get(&d.beatmap_id).copied().unwrap_or(0);
        let is_new_unplayed = !bm.in_lazer_library && !played_bmids.contains(&d.beatmap_id);
        let item = DanBrowserItem {
            beatmap_id: d.beatmap_id,
            beatmapset_id: bm.beatmapset_id,
            ranked_status: bm.ranked_status.clone(),
            rate_pct: d.rate_pct,
            family: target_family.to_string(),
            dan_label: pretty_dan_name(&matched_disp, want_ln),
            raw_dan: matched_raw,
            primary_tile: crate::dan_engine::resolve_display_style(
                &bm.dominant_style,
                bm.ln_ratio.max(d.ln_ratio),
                Some(d),
                want_ln,
            ),
            all_tiles,
            rosu_sr,
            effective_bpm: bm.bpm_mode * rate_mult,
            drain_sec: bm.drain_sec / rate_mult,
            ln_ratio: d.ln_ratio.max(bm.ln_ratio),
            is_new_unplayed,
            in_lazer_library: bm.in_lazer_library,
            peer_count,
            meta: None,
        };
        let rate_prio: u8 = if d.rate_pct == 100 { 0 } else { 1 };
        matches.push((tile_prio, rate_prio, (matched_raw - target_dan).abs(), peer_count, item));
    }
    matches.sort_by(|a, b| {
        a.0.cmp(&b.0).then_with(|| a.1.cmp(&b.1)).then_with(|| a.2.total_cmp(&b.2))
            .then_with(|| b.3.cmp(&a.3)).then_with(|| a.4.beatmap_id.cmp(&b.4.beatmap_id))
    });
    let mut seen_dan_sets: HashSet<i64> = HashSet::new();
    let mut all_deduped: Vec<DanBrowserItem> = Vec::new();
    for (_, _, _, _, it) in matches {
        if rate_filter.is_none() && it.beatmapset_id > 0 && !seen_dan_sets.insert(it.beatmapset_id) { continue; }
        all_deduped.push(it);
    }
    let total_matched = all_deduped.len();
    let mut items: Vec<DanBrowserItem> = all_deduped.into_iter().take(limit.max(1)).collect();

    for it in &mut items {
        let cached = db.get_cached_analysis(it.beatmap_id).ok().flatten().map(|c| BeatmapCacheMeta {
            title: c.title,
            artist: c.artist,
            version: c.version,
            creator: c.creator,
            genre_name: c.genre_name,
            language_name: c.language_name,
            tags: c.tags,
            favourite_count: c.favourite_count,
            play_count: c.play_count,
            chordjack_score: c.chordjack_score,
            speedjack_score: c.speedjack_score,
            density_profile: c.density_profile,
        });
        it.meta = cached.or_else(|| {
            recover_meta_from_osu_file(
                db,
                it.beatmap_id,
                it.beatmapset_id,
                &it.ranked_status,
                it.rosu_sr,
                osu_cache_dir,
            )
        });
    }

    let suggested_dan_lvl = if want_ln { real_dan.ln_top100 } else { real_dan.rc_top100 };
    Ok(DanBrowserResult {
        items,
        total_matched,
        total_analyzed,
        total_with_osu,
        newly_analyzed,
        player_dan_regular: real_dan.rc_label,
        player_dan_ln: real_dan.ln_label,
        suggested_dan_lvl,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::player_profiler::{
        compute_beatmap_rate_metrics_with_mode, interpolate_pp_from_cached,
    };

    fn make_bm(
        id: i64,
        status: &str,
        style: &str,
        stamina_trap: bool,
        in_lib: bool,
    ) -> BeatmapRecord {
        BeatmapRecord {
            beatmap_id: id,
            beatmapset_id: id + 10_000,
            key_count: 4,
            ranked_status: status.to_string(),
            total_notes: 1000,
            ln_count: 100,
            ln_ratio: 0.10,
            drain_sec: 120.0,
            bpm_mode: 180.0,
            bpm_max: 180.0,
            sv_change_count: 0,
            sv_multiplier_std: 0.0,
            has_bpm_gimmick: false,
            p50_nps: 10.0,
            p90_nps: 13.0,
            max_nps: 16.0,
            active_drain_sec: 90.0,
            active_drain_ratio: 0.75,
            max_cont_sec: 60.0,
            half_split_ratio: 1.0,
            is_stamina_trap: stamina_trap,
            dominant_style: style.to_string(),
            style_tags_json: "[]".to_string(),
            is_vibro_base: false,
            in_lazer_library: in_lib,
            sha256_hash: format!("sha_{id}"),
            md5_hash: format!("md5_{id}"),
            osu_file_path: String::new(),
            indexed_at: 1_797_500_000,
        }
    }

    fn make_rate_metrics(id: i64, rate_pct: i32, sr: f64, pp96: f64) -> BeatmapRateMetricsRecord {
        BeatmapRateMetricsRecord {
            beatmap_id: id,
            rate_pct,
            is_ranked_rate: matches!(rate_pct, 75 | 100 | 150),
            rosu_sr: sr,
            rosu_pp_92: pp96 * 0.72,
            rosu_pp_94: pp96 * 0.86,
            rosu_pp_95: pp96 * 0.93,
            rosu_pp_96: pp96,
            rosu_pp_97: pp96 * 1.08,
            rosu_pp_98: pp96 * 1.18,
            rosu_pp_99: pp96 * 1.30,
            is_vibro_at_rate: false,
            max_combo: 1000,
            n_objects: 0, // force piecewise interpolation test unless overridden
            n_hold_notes: 0,
            is_convert: false,
        }
    }

    fn make_score(score_id: i64, bmid: i64, acc_305: f64, pp: Option<f64>, is_top100: bool) -> PlayerScoreRecord {
        PlayerScoreRecord {
            score_id,
            beatmap_id: bmid,
            is_lazer: true,
            passed: true,
            mods_json: "[]".to_string(),
            rate_pct: 100,
            n320: 900,
            n300: 90,
            n200: 5,
            n100: 3,
            n50: 1,
            n_miss: 1,
            acc_305,
            acc_320: acc_305 - 0.3,
            pp_official: pp,
            played_at: 1_797_400_000,
            is_top100,
        }
    }

    #[test]
    fn rosu_pp_lazer_vs_legacy_rice_and_ln_under_1500() {
        let mut osu_rice = String::from(
            "osu file format v14\n[General]\nMode: 3\n[Difficulty]\nHPDrainRate:8\nCircleSize:4\nOverallDifficulty:8\nApproachRate:5\nSliderMultiplier:1.4\nSliderTickRate:1\n[TimingPoints]\n1000,333.3333,4,2,0,50,1,0\n[HitObjects]\n",
        );
        let xs = [64, 192, 320, 448];
        for i in 0..300 {
            let x = xs[i % 4];
            let t = 1000 + i * 90;
            osu_rice.push_str(&format!("{x},192,{t},1,0,0:0:0:0:\n"));
        }
        let m_lazer_rice = compute_beatmap_rate_metrics_with_mode(
            osu_rice.as_bytes(),
            1,
            100,
            &[vec![], vec![], vec![], vec![]],
            true,
        )
        .unwrap();
        let m_cl_rice = compute_beatmap_rate_metrics_with_mode(
            osu_rice.as_bytes(),
            1,
            100,
            &[vec![], vec![], vec![], vec![]],
            false,
        )
        .unwrap();
        assert!(m_lazer_rice.n_objects < 1500);
        assert!(m_lazer_rice.rosu_pp_99 > m_lazer_rice.rosu_pp_96);
        assert!(m_lazer_rice.rosu_pp_96 > m_lazer_rice.rosu_pp_92);
        assert!(m_cl_rice.rosu_pp_99 > m_cl_rice.rosu_pp_92);

        // Add LNs (< 1500 total objects) and verify real difference between lazer and legacy/CL
        let mut osu_ln = osu_rice;
        for i in 0..120 {
            let x = xs[i % 4];
            let t = 30000 + i * 180;
            osu_ln.push_str(&format!("{x},192,{t},128,0,{}:0:0:0:0:\n", t + 110));
        }
        let m_lazer_ln = compute_beatmap_rate_metrics_with_mode(
            osu_ln.as_bytes(),
            2,
            100,
            &[vec![], vec![], vec![], vec![]],
            true,
        )
        .unwrap();
        let m_cl_ln = compute_beatmap_rate_metrics_with_mode(
            osu_ln.as_bytes(),
            2,
            100,
            &[vec![], vec![], vec![], vec![]],
            false,
        )
        .unwrap();
        assert!(m_lazer_ln.n_objects < 1500);
        assert!(m_lazer_ln.rosu_pp_99 > m_lazer_ln.rosu_pp_96);
        assert!(m_lazer_ln.rosu_pp_96 > m_lazer_ln.rosu_pp_92);
        assert!(
            (m_lazer_ln.rosu_pp_96 - m_cl_ln.rosu_pp_96).abs() > 0.01,
            "expected real PP difference between lazer and legacy at 96.0% on LN map"
        );
    }

    #[test]
    fn pp_farm_vs_push_separation_and_only_new_before_limit() {
        let db = Database::open_in_memory().unwrap();
        let now = 1_797_500_000;

        // Seed skill profile: weakest is "stream" (4.5)
        db.replace_skill_profiles(&[
            SkillProfileRecord {
                skill_name: "stream".to_string(),
                comfort_level: 4.5,
                comfort_bpm: 180.0,
                median_acc_305: 96.0,
                misses_per_1k: 5.0,
                sample_count: 5,
                is_estimated: false,
                updated_at: now,
            },
            SkillProfileRecord {
                skill_name: "tech".to_string(),
                comfort_level: 5.2,
                comfort_bpm: 170.0,
                median_acc_305: 96.5,
                misses_per_1k: 4.0,
                sample_count: 5,
                is_estimated: false,
                updated_at: now,
            },
        ])
        .unwrap();

        // Top100 score on map 10
        db.upsert_beatmap(&make_bm(10, "ranked", "stream", false, true)).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(10, 100, 4.5, 250.0)).unwrap();
        db.replace_top100_scores(&[make_score(5001, 10, 96.0, Some(250.0), true)]).unwrap();

        // Ranked map 11: has rates 100, 110 (custom uprate), 140 (forbidden 135..=145), 150 (DT)
        db.upsert_beatmap(&make_bm(11, "ranked", "stream", false, false)).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(11, 100, 4.7, 290.0)).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(11, 110, 5.1, 330.0)).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(11, 140, 5.9, 410.0)).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(11, 150, 6.2, 450.0)).unwrap();

        // Ranked stamina_trap map 12 -> must NEVER appear in PP Farm by default
        db.upsert_beatmap(&make_bm(12, "ranked", "stream", true, false)).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(12, 100, 4.8, 500.0)).unwrap();

        // Loved map 13 -> valid in Push (is_ranked_pp = false), forbidden in PP Farm
        db.upsert_beatmap(&make_bm(13, "loved", "stream", false, false)).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(13, 100, 4.9, 310.0)).unwrap();

        let pp_res = recommend_pp_farm(&db, false, false, None, 20).unwrap();
        assert!(!pp_res.needs_scan);
        assert!(pp_res.items.iter().all(|x| matches!(x.rate_pct, 75 | 100 | 150)));
        assert!(pp_res.items.iter().all(|x| !x.is_stamina_trap));
        assert!(pp_res.items.iter().all(|x| x.beatmap_id != 12 && x.beatmap_id != 13));

        // Push: should include native 100 with correct is_ranked_pp, and NEVER 135..=145
        let push_res = recommend_push_and_rate_adjust(&db, Some("stream"), false, 20).unwrap();
        assert!(!push_res.items.is_empty());
        for it in &push_res.items {
            assert!(!(135..=145).contains(&it.rate_pct));
            assert!(it.rate_pct >= 75 && it.rate_pct <= 130 && it.rate_pct % 5 == 0);
            if it.beatmap_id == 11 && it.rate_pct == 100 {
                assert!(it.is_ranked_pp);
            }
            if it.beatmap_id == 13 && it.rate_pct == 100 {
                assert!(!it.is_ranked_pp);
            }
        }
        // Check native 100 specifically appears for map 13 (loved, SR 4.9 -> expected_acc ~94.6 in 92..95)
        let loved_100 = push_res.items.iter().find(|x| x.beatmap_id == 13).unwrap();
        assert_eq!(loved_100.rate_pct, 100);
        assert!(!loved_100.is_ranked_pp);

        // Test `only_new_unplayed = true` BEFORE LIMIT:
        // Create 15 played/in-library maps with higher PP than a deeper unplayed map (id 999),
        // then query with small limit = 2!
        let db2 = Database::open_in_memory().unwrap();
        let mut played_scores = Vec::new();
        for i in 1..=15_i64 {
            // Alternate in_lazer_library=true and player_scores existence
            let in_lib = i % 2 == 0;
            db2.upsert_beatmap(&make_bm(i, "ranked", "stream", false, in_lib)).unwrap();
            db2.upsert_beatmap_rate_metrics(&make_rate_metrics(i, 100, 5.0, 900.0 - i as f64)).unwrap();
            if !in_lib {
                played_scores.push(make_score(7000 + i, i, 96.0, Some(200.0), i <= 1));
            }
        }
        db2.replace_top100_scores(&played_scores).unwrap();
        // Deeper unplayed map with lower PP (180.0), behind the 15 played/library maps
        db2.upsert_beatmap(&make_bm(999, "ranked", "stream", false, false)).unwrap();
        db2.upsert_beatmap_rate_metrics(&make_rate_metrics(999, 100, 4.2, 180.0)).unwrap();

        // With limit=2 and only_new_unplayed=true, SQL must filter BEFORE LIMIT=2 and return 999!
        let only_new_pp = recommend_pp_farm(&db2, true, false, None, 2).unwrap();
        assert_eq!(only_new_pp.items.len(), 1);
        assert_eq!(only_new_pp.items[0].beatmap_id, 999);

        // Same check for Discover SQL query BEFORE LIMIT=2
        let only_new_disc = query_discover_cached(
            &db2,
            true,
            "ranked",
            "all",
            1.0,
            10.0,
            100.0,
            250.0,
            30,
            300,
            2,
        )
        .unwrap();
        assert_eq!(only_new_disc.len(), 1);
        assert_eq!(only_new_disc[0].beatmap.beatmap_id, 999);
        assert!(!only_new_disc[0].beatmap.in_lazer_library);
    }

    #[test]
    fn delta_pp_replacement_risk_mult_and_interpolation_93() {
        let top100 = vec![
            make_score(1, 101, 97.0, Some(400.0), true),
            make_score(2, 102, 96.0, Some(300.0), true),
        ];

        // Replacing old 300 PP score on 102 with 350 PP must NOT double-count 300 + 350!
        // Old weighted sum = 400 * 1.0 + 300 * 0.95 = 685.0
        // New weighted sum = 400 * 1.0 + 350 * 0.95 = 732.5 -> delta = 47.5
        let d_replace = compute_delta_pp(&top100, 102, 350.0);
        assert!((d_replace - 47.5).abs() < 1e-6);

        // Lower candidate on existing top map 101 -> clamped to 0.0
        let d_lower = compute_delta_pp(&top100, 101, 350.0);
        assert_eq!(d_lower, 0.0);

        // risk_mult bounds & formula check
        let rm_safe = compute_risk_mult(97.5, 4.5, 4.5);
        assert!((rm_safe - 1.0).abs() < 1e-9);
        let rm_mid = compute_risk_mult(85.0, 5.2, 4.5);
        assert!((rm_mid - 0.39).abs() < 1e-9);
        let rm_floor = compute_risk_mult(85.0, 7.4, 4.5);
        assert_eq!(rm_floor, 0.25);

        // Piecewise interpolation at expected_acc = 93.0 (between 92 and 94, never clamped to 95!)
        let mut metrics = make_rate_metrics(55, 100, 5.0, 300.0);
        metrics.rosu_pp_92 = 200.0;
        metrics.rosu_pp_94 = 240.0;
        metrics.rosu_pp_95 = 280.0;
        metrics.n_objects = 0;

        let interp_93 = interpolate_pp_from_cached(&metrics, 93.0);
        assert!((interp_93 - 220.0).abs() < 1e-6);
        assert!(interp_93 > metrics.rosu_pp_92 && interp_93 < metrics.rosu_pp_94);
        assert_ne!(interp_93, metrics.rosu_pp_95);

        let via_cache = estimate_pp_from_cache_or_file(&metrics, 93.0, true, None);
        assert!((via_cache - 220.0).abs() < 1e-6);
    }

    #[test]
    fn pp_farm_sr_windows_and_push_rate_caps_and_promotions() {
        let w = compute_pp_farm_sr_windows(500.0, 96.0, 1500.0);
        assert!((w.target_pp_min - 410.0).abs() < 1e-6);
        assert!((w.target_pp_max - 560.0).abs() < 1e-6);
        assert!(w.nomod_sr_max > w.nomod_sr_min);
        assert!((w.dt_sr_min - w.eff_sr_min * 0.65).abs() < 1e-6);
        assert!((w.dt_sr_max - w.eff_sr_max * 0.74).abs() < 1e-6);
        assert!((w.ht_sr_min - w.eff_sr_min * 1.15).abs() < 1e-6);
        assert!((w.ht_sr_max - w.eff_sr_max * 1.45).abs() < 1e-6);

        // Style caps
        assert_eq!(max_uprate_for_style("cj", false), 115);
        assert_eq!(max_uprate_for_style("speedjack", false), 115);
        assert_eq!(max_uprate_for_style("speed", false), 120);
        assert_eq!(max_uprate_for_style("tech", false), 120);
        assert_eq!(max_uprate_for_style("stream", false), 130);
        assert_eq!(max_uprate_for_style("stream", true), 125);
        assert_eq!(max_uprate_for_style("stamina", true), 125);

        // Push downrate promotion & stamina warning
        let db = Database::open_in_memory().unwrap();
        let now = 1_797_500_000;
        db.replace_skill_profiles(&[
            SkillProfileRecord {
                skill_name: "cj".to_string(),
                comfort_level: 5.0,
                comfort_bpm: 140.0,
                median_acc_305: 96.5,
                misses_per_1k: 5.0,
                sample_count: 5,
                is_estimated: false,
                updated_at: now,
            },
            SkillProfileRecord {
                skill_name: "stamina".to_string(),
                comfort_level: 5.0,
                comfort_bpm: 175.0,
                median_acc_305: 96.0,
                misses_per_1k: 5.0,
                sample_count: 5,
                is_estimated: false,
                updated_at: now,
            },
        ])
        .unwrap();

        // CJ map cleared at 100 with 97.2% -> promotes to 105 (cap 115)
        db.upsert_beatmap(&make_bm(71, "ranked", "cj", false, true)).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(71, 100, 4.9, 250.0)).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(71, 105, 5.4, 280.0)).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(71, 110, 5.8, 310.0)).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(71, 115, 6.2, 340.0)).unwrap();
        db.replace_top100_scores(&[make_score(7101, 71, 97.2, Some(250.0), true)]).unwrap();

        let cj_push = recommend_push_and_rate_adjust(&db, Some("cj"), false, 10).unwrap();
        assert_eq!(cj_push.items[0].rate_pct, 105);
        assert_eq!(cj_push.items[0].push_direction, "uprate");

        // Stamina map with SR 6.2 at 100 -> expected_acc < 93.0 -> stamina_warning = true & downrate
        db.upsert_beatmap(&make_bm(72, "ranked", "stamina", true, true)).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(72, 100, 6.3, 360.0)).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(72, 85, 5.3, 270.0)).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(72, 90, 5.6, 300.0)).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(72, 95, 5.9, 330.0)).unwrap();
        let stam_push = recommend_push_and_rate_adjust(&db, Some("stamina"), false, 10).unwrap();
        assert_eq!(stam_push.items[0].push_direction, "downrate");
        assert!(stam_push.items[0].rate_pct < 100);
        // Test stamina warning when SR forces expected_acc < 93.0 even at lowest available rate
        let db3 = Database::open_in_memory().unwrap();
        db3.replace_skill_profiles(&[SkillProfileRecord {
            skill_name: "stamina".to_string(),
            comfort_level: 5.0,
            comfort_bpm: 175.0,
            median_acc_305: 96.0,
            misses_per_1k: 5.0,
            sample_count: 5,
            is_estimated: false,
            updated_at: now,
        }]).unwrap();
        db3.upsert_beatmap(&make_bm(73, "ranked", "stamina", true, true)).unwrap();
        db3.upsert_beatmap_rate_metrics(&make_rate_metrics(73, 100, 6.1, 350.0)).unwrap();
        db3.upsert_beatmap_rate_metrics(&make_rate_metrics(73, 95, 5.95, 330.0)).unwrap();
        let stam_warn = recommend_push_and_rate_adjust(&db3, Some("stamina"), false, 10).unwrap();
        assert!(stam_warn.items[0].stamina_warning);
    }

    #[test]
    fn pp_farm_comfort_window_filters_low_acc_450bpm_dt_and_prefers_s_rank() {
        let db = Database::open_in_memory().unwrap();
        let now = 1_797_500_000;

        db.replace_skill_profiles(&[SkillProfileRecord {
            skill_name: "stream".to_string(),
            comfort_level: 6.90,
            comfort_bpm: 195.0,
            median_acc_305: 96.6,
            misses_per_1k: 5.0,
            sample_count: 8,
            is_estimated: false,
            updated_at: now,
        }])
        .unwrap();

        // Top100 score with high peak PP (573 PP) and low acc_320 (91.5%) at 6.90★
        db.upsert_beatmap(&make_bm(200, "ranked", "stream", false, true))
            .unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(200, 100, 6.90, 500.0))
            .unwrap();
        let mut top_score = make_score(8001, 200, 95.0, Some(573.0), true);
        top_score.acc_320 = 91.5;
        db.replace_top100_scores(&[top_score]).unwrap();

        // Candidate 201: sure S-rank Nomod (6.95★ -> expected_acc ~96.3%)
        db.upsert_beatmap(&make_bm(201, "ranked", "stream", false, false))
            .unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(201, 100, 6.95, 470.0))
            .unwrap();

        // Candidate 202: borderline Nomod (7.05★ -> expected_acc ~95.6%, higher raw PP)
        db.upsert_beatmap(&make_bm(202, "ranked", "stream", false, false))
            .unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(202, 100, 7.05, 515.0))
            .unwrap();

        // Candidate 203: too hard (+0.65★ above comfort, e.g. 7.55★) -> REJECT
        db.upsert_beatmap(&make_bm(203, "ranked", "stream", false, false))
            .unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(203, 100, 7.55, 680.0))
            .unwrap();

        // Candidate 204: 315 BPM DT (210 BPM * 1.5 > 195 * 1.15) -> REJECT
        let mut bm_315 = make_bm(204, "ranked", "stream", false, false);
        bm_315.bpm_mode = 210.0;
        bm_315.bpm_max = 210.0;
        db.upsert_beatmap(&bm_315).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(204, 150, 6.95, 520.0))
            .unwrap();

        // Candidate 205: DT with rosu_sr above target eff_sr_max (7.30★ > 7.05★) -> REJECT
        let mut bm_dt_high = make_bm(205, "ranked", "stream", false, false);
        bm_dt_high.bpm_mode = 140.0;
        db.upsert_beatmap(&bm_dt_high).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(205, 150, 7.30, 620.0))
            .unwrap();

        // Candidate 206: safe DT inside eff_sr window & BPM cap (7.00★, 210 BPM, rice) -> ACCEPT
        let mut bm_dt_ok = make_bm(206, "ranked", "stream", false, false);
        bm_dt_ok.bpm_mode = 140.0;
        db.upsert_beatmap(&bm_dt_ok).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(206, 150, 7.00, 485.0))
            .unwrap();

        // Candidate 207: LN + DT (47% LN, 1.50x) -> REJECT (rosu-pp 4.0 underestimates LN+DT SR)
        let mut bm_ln_dt = make_bm(207, "ranked", "hybrid", false, false);
        bm_ln_dt.bpm_mode = 105.0;
        bm_ln_dt.ln_ratio = 0.47;
        db.upsert_beatmap(&bm_ln_dt).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(207, 150, 6.80, 520.0))
            .unwrap();

        let res = recommend_pp_farm(&db, true, false, None, 20).unwrap();

        // Realistic Nomod comfort window (~6.30..7.05★), anchored on global_comfort
        assert!(res.windows.nomod_sr_min >= 6.2 && res.windows.nomod_sr_min <= 6.45);
        assert!(res.windows.nomod_sr_max >= 6.95 && res.windows.nomod_sr_max <= 7.15);
        assert!((res.windows.dt_sr_min - res.windows.eff_sr_min * 0.65).abs() < 1e-6);
        assert!((res.windows.dt_sr_max - res.windows.eff_sr_max * 0.74).abs() < 1e-6);

        let ids: Vec<i64> = res.items.iter().map(|x| x.beatmap_id).collect();
        assert!(ids.contains(&201));
        assert!(ids.contains(&202));
        assert!(ids.contains(&206));
        assert!(!ids.contains(&203), "must reject +0.65★ over-comfort map");
        assert!(!ids.contains(&204), "must reject 315 BPM DT over comfort BPM * 1.15");
        assert!(!ids.contains(&205), "must reject DT outside eff_sr window");
        assert!(!ids.contains(&207), "must reject LN >= 20% with DT 1.50x");

        // Sure S-rank (>=96%) must rank higher than borderline ~95.2% map
        let pos_s_rank = ids.iter().position(|&id| id == 201).unwrap();
        let pos_borderline = ids.iter().position(|&id| id == 202).unwrap();
        assert!(
            pos_s_rank < pos_borderline,
            "expected S-rank 201 to outrank borderline 202: {ids:?}"
        );

        // Cel PP banner must match actual recommended card PP bounds
        let min_card = res.items.iter().map(|x| x.potential_pp).fold(f64::INFINITY, f64::min);
        let max_card = res.items.iter().map(|x| x.potential_pp).fold(0.0_f64, f64::max);
        assert!((res.windows.target_pp_min - min_card).abs() < 1e-6);
        assert!((res.windows.target_pp_max - max_card).abs() < 1e-6);
    }

    #[test]
    fn fast_acc305_calibration_avoids_overestimating_lower_acc_pp() {
        use crate::player_profiler::{
            estimate_pp_from_cache_or_file_with_gap, realistic_acc_320_from_acc_305,
        };

        let acc320_at_92 = realistic_acc_320_from_acc_305(92.0, Some(2.2));
        let acc320_at_97 = realistic_acc_320_from_acc_305(97.0, Some(1.2));
        assert!(acc320_at_92 < 91.0, "expected lower realistic acc_320 at 92%: {acc320_at_92}");
        assert!(acc320_at_97 > acc320_at_92);

        let metrics = BeatmapRateMetricsRecord {
            beatmap_id: 300,
            rate_pct: 100,
            is_ranked_rate: true,
            rosu_sr: 6.9,
            rosu_pp_92: 0.0,
            rosu_pp_94: 0.0,
            rosu_pp_95: 0.0,
            rosu_pp_96: 0.0,
            rosu_pp_97: 0.0,
            rosu_pp_98: 0.0,
            rosu_pp_99: 0.0,
            is_vibro_at_rate: false,
            max_combo: 1500,
            n_objects: 1500,
            n_hold_notes: 0,
            is_convert: false,
        };

        let pp_92_realistic =
            estimate_pp_from_cache_or_file_with_gap(&metrics, 92.0, true, None, Some(2.2));
        let pp_92_classic_raw = estimate_pp_from_cache_or_file_with_gap(&metrics, 92.0, false, None, None);
        let pp_965_realistic =
            estimate_pp_from_cache_or_file_with_gap(&metrics, 96.5, true, None, Some(1.5));
        assert!(
            pp_92_realistic < pp_92_classic_raw,
            "lazer calibrated PP at 92% ({pp_92_realistic}) should be lower than raw Fast ({pp_92_classic_raw})"
        );
        assert!(pp_965_realistic > pp_92_realistic);
    }

    #[test]
    fn peer_bonus_pp_filters_duration_cutoff_and_dismiss_across_modes() {
        use crate::db::PeerPopularityRecord;
        use crate::lucky_map::draw_lucky_run;
        use crate::warmup_generator::generate_warmup_plan;

        let db = Database::open_in_memory().unwrap();
        let now = 1_797_500_000;

        db.replace_skill_profiles(&[
            SkillProfileRecord {
                skill_name: "stream".to_string(),
                comfort_level: 5.0,
                comfort_bpm: 180.0,
                median_acc_305: 96.5,
                misses_per_1k: 5.0,
                sample_count: 5,
                is_estimated: false,
                updated_at: now,
            },
            SkillProfileRecord {
                skill_name: "tech".to_string(),
                comfort_level: 5.0,
                comfort_bpm: 175.0,
                median_acc_305: 96.5,
                misses_per_1k: 5.0,
                sample_count: 5,
                is_estimated: false,
                updated_at: now,
            },
        ])
        .unwrap();

        // Anchor Top100 score
        db.upsert_beatmap(&make_bm(900, "ranked", "stream", false, true))
            .unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(900, 100, 5.0, 300.0))
            .unwrap();
        db.replace_top100_scores(&[make_score(9001, 900, 96.5, Some(300.0), true)])
            .unwrap();

        // Map 901: normal length (120s), slightly lower raw PP (295) but confirmed by 4 peers
        db.upsert_beatmap(&make_bm(901, "ranked", "stream", false, false))
            .unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(901, 100, 5.0, 295.0))
            .unwrap();

        // Map 902: normal length (120s), slightly higher raw PP (310) but 0 peers
        db.upsert_beatmap(&make_bm(902, "ranked", "stream", false, false))
            .unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(902, 100, 5.0, 310.0))
            .unwrap();

        // Map 903: marathon 343s (5:43) -> must be cut off when max_duration_sec = Some(195)
        let mut bm_marathon = make_bm(903, "ranked", "stream", false, false);
        bm_marathon.drain_sec = 343.0;
        db.upsert_beatmap(&bm_marathon).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(903, 100, 5.0, 320.0))
            .unwrap();

        db.replace_all_peer_popularity(&[PeerPopularityRecord {
            beatmap_id: 901,
            rate_pct: 100,
            peer_tier: "farm".to_string(),
            peer_count: 4,
            peer_median_pp: 300.0,
            peer_median_acc: 96.5,
            updated_at: now,
        }])
        .unwrap();

        // 1. Duration cutoff 195s & peer bonus
        let res = recommend_pp_farm_with_options(
            &db,
            true,
            false,
            None,
            None,
            None,
            None,
            Some(DEFAULT_MAX_DURATION_SEC),
            10,
        )
        .unwrap();
        let ids: Vec<i64> = res.items.iter().map(|x| x.beatmap_id).collect();
        assert!(ids.contains(&901));
        assert!(ids.contains(&902));
        assert!(!ids.contains(&903), "marathon 343s must be excluded at 195s limit");
        assert_eq!(res.items[0].beatmap_id, 901, "peer_count=4 map should outrank unconfirmed map");
        assert_eq!(res.items[0].peer_count, 4);

        // Marathon appears when max_duration_sec = None
        let res_nolimit = recommend_pp_farm_with_options(
            &db, true, false, None, None, None, None, None, 10,
        )
        .unwrap();
        assert!(res_nolimit.items.iter().any(|x| x.beatmap_id == 903));

        // 2. min_pp / max_pp filter + empty_reason
        let res_min_pp = recommend_pp_farm_with_options(
            &db,
            true,
            false,
            None,
            None,
            Some(312.0),
            Some(350.0),
            Some(195),
            10,
        )
        .unwrap();
        assert_eq!(res_min_pp.items.len(), 1);
        assert_eq!(res_min_pp.items[0].beatmap_id, 902);

        let res_empty = recommend_pp_farm_with_options(
            &db,
            true,
            false,
            None,
            None,
            Some(999.0),
            None,
            Some(195),
            10,
        )
        .unwrap();
        assert!(res_empty.items.is_empty());
        assert!(res_empty.empty_reason.is_some());

        // 3. dismiss_beatmap_by_id hides from PP Farm, Push, Discover, Warmup, Lucky Map; clear_all_dismissed restores
        db.dismiss_beatmap_by_id(901, "manual_skip").unwrap();
        let res_after_dismiss = recommend_pp_farm_with_options(
            &db, true, false, None, None, None, None, Some(195), 10,
        )
        .unwrap();
        assert!(!res_after_dismiss.items.iter().any(|x| x.beatmap_id == 901));

        let push_after = recommend_push_with_options(&db, Some("stream"), true, None, 10).unwrap();
        assert!(!push_after.items.iter().any(|x| x.beatmap_id == 901));

        let disc_after = query_discover_cached_with_duration(
            &db, true, "ranked", "all", 1.0, 10.0, 100.0, 250.0, 30, 400, None, None, 20,
        )
        .unwrap();
        assert!(!disc_after.iter().any(|x| x.beatmap.beatmap_id == 901));

        let warmup_after = generate_warmup_plan(&db, Some("stream")).unwrap();
        assert!(!warmup_after.stages.iter().any(|s| s.beatmap_id == 901));

        // Only 901 & 902 & 903 are "new", dismiss 902 and 903 too -> Lucky Map "new" has 0 eligible
        db.dismiss_beatmap_by_id(902, "manual_skip").unwrap();
        db.dismiss_beatmap_by_id(903, "manual_skip").unwrap();
        assert!(draw_lucky_run(&db, "new", false, true, now, Some(1)).is_err());

        let cleared = db.clear_all_dismissed().unwrap();
        assert_eq!(cleared, 3);
        let res_restored = recommend_pp_farm_with_options(
            &db, true, false, None, None, None, None, Some(195), 10,
        )
        .unwrap();
        assert!(res_restored.items.iter().any(|x| x.beatmap_id == 901));
    }

    #[test]
    fn discover_only_new_filters_library_and_whole_beatmapset() {
        let db = Database::open_in_memory().unwrap();
        let insert_bm = |id: i64, set_id: i64, in_lib: bool| {
            let mut bm = make_bm(id, "ranked", "stream", false, in_lib);
            bm.beatmapset_id = set_id;
            db.upsert_beatmap(&bm).unwrap();
            db.upsert_beatmap_rate_metrics(&make_rate_metrics(id, 100, 4.5, 250.0))
                .unwrap();
        };

        // 1. Direct in_lazer_library=true (never played) -> hidden when only_new=true
        insert_bm(1001, 5001, true);
        // 2. Sibling diff in beatmapset 5002 where another diff is in_lazer_library=true -> whole set hidden
        insert_bm(1002, 5002, true);
        insert_bm(1003, 5002, false);
        // 3. Sibling diff in beatmapset 5003 where another diff has a score with beatmapset_id=0 (joined via beatmaps)
        insert_bm(1004, 5003, false);
        insert_bm(1005, 5003, false);
        let mut fail_ht = make_score(8001, 1004, 88.0, None, false);
        fail_ht.passed = false;
        fail_ht.rate_pct = 75;
        db.upsert_recent_scores(&[fail_ht]).unwrap();
        // 4. Sibling diff in beatmapset 5004 where player_scores has beatmapset_id=5004 directly (even without bm row)
        insert_bm(1006, 5004, false);
        let ext_score = make_score(8002, 99999, 95.0, None, false);
        db.upsert_recent_scores(&[ext_score]).unwrap();
        db.update_player_score_beatmapset_ids(&[(8002, 5004)]).unwrap();
        // 5. Sibling diff in beatmapset 5005 where another diff is in played_or_dismissed as played_recent -> whole set hidden
        insert_bm(1007, 5005, false);
        insert_bm(1008, 5005, false);
        db.add_played_or_dismissed(1007, 5005, "played_recent").unwrap();
        // 6. Sibling diff in beatmapset 5006 where another diff was only manual_skip -> sibling 1010 stays visible
        insert_bm(1009, 5006, false);
        insert_bm(1010, 5006, false);
        db.add_played_or_dismissed(1009, 5006, "manual_skip").unwrap();
        // 7. Unknown beatmapset_id=0 must NOT collide with another beatmapset_id=0 in library
        insert_bm(1011, 0, true);
        insert_bm(1012, 0, false);
        // 8. Completely new beatmapset
        insert_bm(1013, 5007, false);

        let only_new = query_discover_cached_with_duration(
            &db, true, "ranked", "all", 1.0, 10.0, 100.0, 250.0, 30, 300, None, None, 20,
        )
        .unwrap();
        let ids: Vec<i64> = only_new.iter().map(|x| x.beatmap.beatmap_id).collect();
        assert_eq!(ids, vec![1010, 1012, 1013]);
        assert!(only_new.iter().all(|x| !x.beatmap.in_lazer_library));

        // When only_new=false, downloaded/played sets (except explicitly dismissed ids 1007/1009) come back
        let all_maps = query_discover_cached_with_duration(
            &db, false, "ranked", "all", 1.0, 10.0, 100.0, 250.0, 30, 300, None, None, 20,
        )
        .unwrap();
        let all_ids: std::collections::HashSet<i64> =
            all_maps.iter().map(|x| x.beatmap.beatmap_id).collect();
        for expected in [1001, 1002, 1003, 1004, 1005, 1006, 1008, 1010, 1011, 1012, 1013] {
            assert!(all_ids.contains(&expected), "missing {expected} when only_new=false");
        }
        assert!(!all_ids.contains(&1007));
        assert!(!all_ids.contains(&1009));

        // Filtering happens BEFORE LIMIT: even with limit=1 and blocked maps sorted before 1013,
        // we still get an unplayed/un-downloaded map.
        let limited = query_discover_cached_with_duration(
            &db, true, "ranked", "all", 1.0, 10.0, 100.0, 250.0, 30, 300, None, None, 1,
        )
        .unwrap();
        assert_eq!(limited.len(), 1);
        assert_eq!(limited[0].beatmap.beatmap_id, 1010);
    }

    #[test]
    fn discover_advanced_filters_max_chordjack_and_jack_subtypes() {
        let db = Database::open_in_memory().unwrap();
        let insert_cached = |id: i64, style: &str, cj_score: f64, favs: i64, plays: i64| {
            let mut bm = make_bm(id, "ranked", style, false, false);
            bm.beatmapset_id = 7000 + id;
            db.upsert_beatmap(&bm).unwrap();
            db.upsert_beatmap_rate_metrics(&make_rate_metrics(id, 100, 4.5, 250.0))
                .unwrap();
            let meta = crate::db::CachedMapAnalysis {
                beatmap_id: id,
                beatmapset_id: 7000 + id,
                title: format!("Map {id}"),
                artist: "A".to_string(),
                version: "4K".to_string(),
                creator: "C".to_string(),
                status: "ranked".to_string(),
                star_rating: 4.5,
                bpm: 180.0,
                total_length: 120,
                hit_length: 115,
                genre_id: 0,
                genre_name: String::new(),
                language_id: 0,
                language_name: String::new(),
                tags: String::new(),
                favourite_count: favs,
                play_count: plays,
                avg_nps: 12.0,
                peak_nps: 16.0,
                ln_percent: 10.0,
                chordjack_score: cj_score,
                speedjack_score: 20.0,
                stream_score: 10.0,
                tech_score: 10.0,
                style_label: style.to_string(),
                density_profile: Vec::new(),
            };
            db.upsert_light_cache_meta(&meta).unwrap();
        };

        insert_cached(2001, "cj", 80.0, 100, 60_000);
        insert_cached(2002, "cj", 35.0, 10, 5_000);
        insert_cached(2003, "speedjack", 25.0, 50, 50_000);
        // Catalog-style entry with missing popularity stats must not be excluded by only_popular.
        insert_cached(2004, "speedjack", 20.0, 0, 0);

        let cj_capped = query_discover_cached_advanced(
            &db, false, "ranked", "all", None, 1.0, 10.0, 100.0, 250.0, 30, 300,
            None, None, None, Some(40.0), false, None, 20,
        ).unwrap();
        let ids_cap: Vec<i64> = cj_capped.iter().map(|x| x.beatmap.beatmap_id).collect();
        assert!(ids_cap.contains(&2002) && ids_cap.contains(&2003) && ids_cap.contains(&2004));
        assert!(!ids_cap.contains(&2001));

        let only_cj = query_discover_cached_advanced(
            &db, false, "ranked", "all", Some("chordjack"), 1.0, 10.0, 100.0, 250.0, 30, 300,
            None, None, None, None, false, None, 20,
        ).unwrap();
        assert_eq!(only_cj.len(), 2);
        assert!(only_cj.iter().all(|x| x.beatmap.dominant_style == "cj"));

        let only_sj_pop = query_discover_cached_advanced(
            &db, false, "ranked", "all", Some("speedjack"), 1.0, 10.0, 100.0, 250.0, 30, 300,
            None, None, None, None, true, None, 20,
        ).unwrap();
        assert_eq!(only_sj_pop.len(), 2);
        assert_eq!(only_sj_pop[0].beatmap.beatmap_id, 2003);
        assert_eq!(only_sj_pop[1].beatmap.beatmap_id, 2004);
    }

    #[test]
    fn rate_adjust_blocks_delta_spike_and_style_morph_for_alpha_player() {
        let db = Database::open_in_memory().unwrap();
        let now = chrono::Utc::now().timestamp();
        let insert_bm = |id: i64, style: &str, bpm: f64| {
            let mut bm = make_bm(id, "ranked", style, false, true);
            bm.bpm_mode = bpm;
            bm.bpm_max = bpm;
            db.upsert_beatmap(&bm).unwrap();
        };
        let insert_dan = |id: i64, rate: i32, raw: f64, label: &str, tile: &str, msd: &str| {
            db.upsert_dan_estimate(&crate::db::DanEstimateRecord {
                beatmap_id: id, rate_pct: rate, family: "rice".to_string(),
                display_name: label.to_string(), raw_dan: raw, confidence: 0.9,
                rice_raw_dan: Some(raw), rice_display_name: Some(label.to_string()),
                ln_raw_dan: None, ln_display_name: None, is_hybrid: false,
                primary_tile: tile.to_string(), tiles_json: "[]".to_string(),
                msd_json: msd.to_string(), ln_ratio: 0.02,
            }).unwrap();
        };

        // Player RC Alpha (11.0) built from 3 top100 scores.
        let mut top_scores = Vec::new();
        for i in 0..3_i64 {
            let bid = 5000 + i;
            insert_bm(bid, "js", 190.0);
            db.upsert_beatmap_rate_metrics(&make_rate_metrics(bid, 100, 5.65, 350.0)).unwrap();
            insert_dan(bid, 100, 11.0, "alpha", "js", r#"[["Jumpstream",23.5],["Chordjack",18.0]]"#);
            top_scores.push(make_score(bid, bid, 97.3, Some(350.0), true));
        }
        db.replace_top100_scores(&top_scores).unwrap();
        db.replace_skill_profiles(&[SkillProfileRecord {
            skill_name: "js".to_string(), comfort_level: 5.65, comfort_bpm: 270.0,
            median_acc_305: 97.3, misses_per_1k: 2.0, sample_count: 5,
            is_estimated: false, updated_at: now,
        }]).unwrap();

        // Map 5100: Essence-like JS map that turns into delta- (13.71) + Chordjack at 1.25x.
        insert_bm(5100, "js", 195.0);
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(5100, 100, 5.56, 300.0)).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(5100, 125, 6.66, 420.0)).unwrap();
        insert_dan(5100, 100, 9.83, "10-", "js", r#"[["Jumpstream",21.8],["Chordjack",19.7]]"#);
        insert_dan(5100, 125, 13.71, "delta-", "jack", r#"[["Chordjack",26.32],["Jumpstream",24.1]]"#);

        // Map 5200: uncached at 1.25x (only 100% = 9.83) -> conservative est 9.83 + 3.5 = 13.33 > 12.50.
        insert_bm(5200, "js", 195.0);
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(5200, 100, 5.56, 300.0)).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(5200, 125, 6.66, 420.0)).unwrap();
        insert_dan(5200, 100, 9.83, "10-", "js", r#"[["Jumpstream",21.8],["Chordjack",19.7]]"#);

        // Map 5300: valid JS uprate (alpha+ 11.8 at 1.05x).
        insert_bm(5300, "js", 190.0);
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(5300, 100, 5.30, 290.0)).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(5300, 105, 5.95, 340.0)).unwrap();
        insert_dan(5300, 100, 11.0, "alpha", "js", r#"[["Jumpstream",23.5],["Chordjack",17.0]]"#);
        insert_dan(5300, 105, 11.8, "alpha+", "js", r#"[["Jumpstream",24.8],["Chordjack",17.8]]"#);

        db.upsert_recent_scores(&[
            make_score(5100, 5100, 97.9, Some(340.0), false),
            make_score(5200, 5200, 97.9, Some(340.0), false),
            make_score(5300, 5300, 98.4, Some(350.0), false),
        ]).unwrap();

        let res = recommend_push_with_mode(&db, Some("js"), false, None, 10, Some(false)).unwrap();
        let ids: Vec<i64> = res.items.iter().map(|x| x.beatmap_id).collect();
        assert!(!ids.contains(&5100), "delta- (13.71) chordjack morph must be blocked");
        assert!(!ids.contains(&5200), "uncached 9.83@1.25x (est 13.33) must be blocked");
        assert!(ids.contains(&5300), "valid alpha+ (11.8) js uprate must pass");

        // Verify exact Essence 5281623-like map blocked in BOTH cached & unowned fallback paths:
        let mut bm_fb_block = make_bm(5400, "ranked", "js", false, false);
        bm_fb_block.bpm_mode = 195.0;
        bm_fb_block.bpm_max = 195.0;
        bm_fb_block.osu_file_path = String::new();
        db.upsert_beatmap(&bm_fb_block).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(5400, 100, 5.56, 300.0)).unwrap();
        insert_dan(
            5400,
            100,
            9.83,
            "10-",
            "tech",
            r#"[["Stream",17.28],["Jumpstream",21.84],["Handstream",19.59],["Chordjack",19.67],["Technical",22.60]]"#,
        );

        // Unowned valid JS map (no 105..=130 metrics, low CJ) must pass into fallback with ~ label.
        let mut bm_fb_ok = make_bm(5500, "ranked", "js", false, false);
        bm_fb_ok.bpm_mode = 185.0;
        bm_fb_ok.bpm_max = 185.0;
        bm_fb_ok.osu_file_path = String::new();
        db.upsert_beatmap(&bm_fb_ok).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(5500, 100, 5.30, 290.0)).unwrap();
        insert_dan(
            5500,
            100,
            10.2,
            "10+",
            "js",
            r#"[["Stream",16.0],["Jumpstream",22.5],["Chordjack",14.0],["Technical",19.0]]"#,
        );

        // Peer count must use EXACT (beatmap_id, rate_pct) — not leak 100% count onto 105%.
        db.replace_all_peer_popularity(&[
            crate::db::PeerPopularityRecord {
                beatmap_id: 5300, rate_pct: 100, peer_tier: "push".to_string(),
                peer_count: 17, peer_median_pp: 300.0, peer_median_acc: 97.0, updated_at: now,
            },
            crate::db::PeerPopularityRecord {
                beatmap_id: 5500, rate_pct: 100, peer_tier: "farm".to_string(),
                peer_count: 12, peer_median_pp: 310.0, peer_median_acc: 97.0, updated_at: now,
            },
            crate::db::PeerPopularityRecord {
                beatmap_id: 5500, rate_pct: 150, peer_tier: "farm".to_string(),
                peer_count: 5, peer_median_pp: 350.0, peer_median_acc: 96.0, updated_at: now,
            },
        ]).unwrap();

        let res2 = recommend_push_with_mode(&db, Some("js"), false, None, 10, Some(false)).unwrap();
        let ids2: Vec<i64> = res2.items.iter().map(|x| x.beatmap_id).collect();
        assert!(!ids2.contains(&5400), "5281623-like map (CJ=19.67) must be blocked in fallback path");
        assert!(ids2.contains(&5500), "valid unowned JS map should appear via fallback");
        let it5300 = res2.items.iter().find(|x| x.beatmap_id == 5300).unwrap();
        let it5500 = res2.items.iter().find(|x| x.beatmap_id == 5500).unwrap();
        assert_eq!(it5300.peer_count, 0, "must not inherit peer_count from rate 100 onto uprate");
        assert!(res2.items.iter().position(|x| x.beatmap_id == 5300).unwrap()
            < res2.items.iter().position(|x| x.beatmap_id == 5500).unwrap(),
            "verified map must rank before estimated fallback");
        assert!(it5500.dan_label.as_deref().unwrap_or("").starts_with('~'));

        // get_peer_count_map_any_tier must use MAX (12), not SUM (17).
        let any_peers = db.get_peer_count_map_any_tier().unwrap();
        assert_eq!(any_peers.get(&5500).copied(), Some(12));
    }

    #[test]
    fn pp_farm_rank_score_is_smooth_around_96_acc() {
        let s94 = compute_pp_farm_rank_score(20.0, 450.0, 94.0, 1.0);
        let s959 = compute_pp_farm_rank_score(20.0, 450.0, 95.9, 1.0);
        let s96 = compute_pp_farm_rank_score(20.0, 450.0, 96.0, 1.0);
        let s92 = compute_pp_farm_rank_score(20.0, 450.0, 92.0, 1.0);
        assert!(s96 >= s959 && (s96 / s959) < 1.02, "no cliff at 96%: {s959} vs {s96}");
        assert!((s96 / s94) < 1.15, "94% must not get harsh 2-3x penalty vs 96%: {s94} vs {s96}");
        assert!(s92 < s94, "acc below 93.5% should drop smoothly");
    }

    #[test]
    fn push_style_cache_conflict_blocks_intel_core_pack_like_js() {
        let conflict = crate::db::CachedMapAnalysis {
            beatmap_id: 933982, beatmapset_id: 433249,
            title: "intel 4K Core Pack Vol.2".to_string(), artist: "Various".to_string(),
            version: "XeoN // Dream of Winds (SC)".to_string(), creator: "m".to_string(),
            status: String::new(), star_rating: 6.13, bpm: 180.0,
            total_length: 120, hit_length: 120, genre_id: 0, genre_name: String::new(),
            language_id: 0, language_name: String::new(), tags: String::new(),
            favourite_count: 0, play_count: 0, avg_nps: 15.0, peak_nps: 25.0,
            ln_percent: 0.0, chordjack_score: 17.8, speedjack_score: 57.5,
            stream_score: 78.7, tech_score: 1.6, style_label: "Speed".to_string(),
            density_profile: Vec::new(),
        };
        assert!(cache_style_conflicts_with_push("js", Some(&conflict), 0.0));
        assert!(!cache_style_conflicts_with_push("stream", Some(&conflict), 0.0));
    }

    #[test]
    fn discover_honors_length_max_and_push_js_blocks_tech_hs_and_dan_has_2_decimals() {
        assert_eq!(nearest_dan_label(10.9678, false, &[]), "RC Alpha (10.97)");
        assert_eq!(nearest_dan_label(11.2518, true, &[]), "LN Yoake+ (11.25)");

        assert!(push_style_compatible_at_rate("js", "js"));
        assert!(push_style_compatible_at_rate("js", "hybrid"));
        assert!(!push_style_compatible_at_rate("js", "tech"));
        assert!(!push_style_compatible_at_rate("js", "hs"));
        assert!(!push_style_compatible_at_rate("js", "cj"));

        let db = Database::open_in_memory().unwrap();
        let mut short_bm = make_bm(6101, "ranked", "js", false, false);
        short_bm.drain_sec = 180.0;
        let mut long_bm = make_bm(6102, "ranked", "js", false, false);
        long_bm.drain_sec = 378.0;
        db.upsert_beatmap(&short_bm).unwrap();
        db.upsert_beatmap(&long_bm).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(6101, 100, 5.5, 300.0)).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(6102, 100, 5.5, 300.0)).unwrap();

        let capped = query_discover_cached_advanced(
            &db, false, "ranked", "all", None, 1.0, 10.0, 100.0, 250.0, 45, 260,
            None, None, None, None, false, None, 20,
        ).unwrap();
        let ids: Vec<i64> = capped.iter().map(|x| x.beatmap.beatmap_id).collect();
        assert!(ids.contains(&6101));
        assert!(!ids.contains(&6102), "length_max=260 must NOT be overridden to 600 when max_duration_sec is None");
    }

    #[test]
    fn pp_farm_personal_mode_ranks_clean_js_above_bursty_ln_tech_and_spiky_dt() {
        let db = Database::open_in_memory().unwrap();
        let now_ts = chrono::Utc::now().timestamp();

        // Seed Top100 anchor scores so player comfort ~5.5*, top1_pp ~300
        let mut seed_scores = Vec::new();
        for i in 0..8 {
            let bmid = 7000 + i;
            let mut bm = make_bm(bmid, "ranked", if i < 4 { "js" } else { "tech" }, false, false);
            bm.in_lazer_library = true;
            bm.p50_nps = 14.0;
            bm.max_nps = 19.0;
            db.upsert_beatmap(&bm).unwrap();
            db.upsert_beatmap_rate_metrics(&make_rate_metrics(bmid, 100, 5.5, 290.0)).unwrap();
            seed_scores.push(make_score(70000 + i, bmid, 97.2, Some(285.0 - i as f64), true));
        }
        db.replace_top100_scores(&seed_scores).unwrap();
        // Skill profiles: JS strongest & cleanest
        db.replace_skill_profiles(&[
            ("js", 98.1),
            ("tech", 96.4),
            ("ln", 95.8),
        ]
        .into_iter()
        .map(|(sk, acc)| SkillProfileRecord {
            skill_name: sk.to_string(),
            comfort_level: 5.5,
            comfort_bpm: 185.0,
            median_acc_305: acc,
            misses_per_1k: 3.0,
            sample_count: 8,
            is_estimated: false,
            updated_at: now_ts,
        })
        .collect::<Vec<_>>())
        .unwrap();

        // Candidate 1: clean JS 1.00x with exact MSD and no density spike (1.35x)
        let mut bm_js = make_bm(7101, "ranked", "js", false, false);
        bm_js.p50_nps = 14.0;
        bm_js.max_nps = 18.9;
        db.upsert_beatmap(&bm_js).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(7101, 100, 5.5, 300.0)).unwrap();
        db.upsert_dan_estimate(&crate::db::DanEstimateRecord {
            beatmap_id: 7101,
            rate_pct: 100,
            family: "rice".to_string(),
            display_name: "Alpha".to_string(),
            raw_dan: 10.8,
            confidence: 0.72,
            rice_raw_dan: Some(10.8),
            rice_display_name: Some("Alpha".to_string()),
            ln_raw_dan: None,
            ln_display_name: None,
            is_hybrid: false,
            primary_tile: "js".to_string(),
            tiles_json: r#"["js"]"#.to_string(),
            msd_json: r#"[["Jumpstream",25.5],["Stream",21.0],["Technical",19.5],["Chordjack",18.0]]"#.to_string(),
            ln_ratio: 0.0,
        })
        .unwrap();

        // Candidate 2: Tech 1.00x slightly higher raw PP (304), exact MSD, normal spike
        let mut bm_tech = make_bm(7102, "ranked", "tech", false, false);
        bm_tech.p50_nps = 14.0;
        bm_tech.max_nps = 19.0;
        db.upsert_beatmap(&bm_tech).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(7102, 100, 5.5, 304.0)).unwrap();
        db.upsert_dan_estimate(&crate::db::DanEstimateRecord {
            beatmap_id: 7102,
            rate_pct: 100,
            family: "rice".to_string(),
            display_name: "Alpha".to_string(),
            raw_dan: 10.8,
            confidence: 0.72,
            rice_raw_dan: Some(10.8),
            rice_display_name: Some("Alpha".to_string()),
            ln_raw_dan: None,
            ln_display_name: None,
            is_hybrid: false,
            primary_tile: "tech".to_string(),
            tiles_json: r#"["tech"]"#.to_string(),
            msd_json: r#"[["Technical",25.8],["Stream",20.0],["Jumpstream",18.0],["Chordjack",17.0]]"#.to_string(),
            ln_ratio: 0.0,
        })
        .unwrap();

        // Candidate 3: LN 1.00x slightly higher raw PP (305), ln_ratio = 0.65, exact MSD
        let mut bm_ln = make_bm(7103, "ranked", "ln", false, false);
        bm_ln.ln_ratio = 0.65;
        bm_ln.p50_nps = 14.0;
        bm_ln.max_nps = 18.5;
        db.upsert_beatmap(&bm_ln).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(7103, 100, 5.5, 305.0)).unwrap();
        db.upsert_dan_estimate(&crate::db::DanEstimateRecord {
            beatmap_id: 7103,
            rate_pct: 100,
            family: "ln".to_string(),
            display_name: "9".to_string(),
            raw_dan: 9.0,
            confidence: 0.65,
            rice_raw_dan: None,
            rice_display_name: None,
            ln_raw_dan: Some(9.0),
            ln_display_name: Some("9".to_string()),
            is_hybrid: false,
            primary_tile: "lntechnical".to_string(),
            tiles_json: r#"["lntechnical"]"#.to_string(),
            msd_json: r#"[["LN",27.0],["Technical",21.0],["Jumpstream",17.0]]"#.to_string(),
            ln_ratio: 0.65,
        })
        .unwrap();

        // Candidate 4: DT 1.50x without exact MSD and extreme density spike (2.6x)
        let mut bm_dt = make_bm(7104, "ranked", "js", false, false);
        bm_dt.p50_nps = 10.0;
        bm_dt.max_nps = 26.0;
        bm_dt.bpm_mode = 130.0;
        db.upsert_beatmap(&bm_dt).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(7104, 150, 5.5, 308.0)).unwrap();

        // Candidate 5: mislabeled "cj" in beatmaps whose dan_estimates_cache resolves to "js"
        let mut bm_mis = make_bm(7105, "ranked", "cj", false, false);
        bm_mis.p50_nps = 14.0;
        bm_mis.max_nps = 18.0;
        db.upsert_beatmap(&bm_mis).unwrap();
        db.upsert_beatmap_rate_metrics(&make_rate_metrics(7105, 100, 5.5, 299.0)).unwrap();
        db.upsert_dan_estimate(&crate::db::DanEstimateRecord {
            beatmap_id: 7105,
            rate_pct: 100,
            family: "rice".to_string(),
            display_name: "Alpha".to_string(),
            raw_dan: 10.8,
            confidence: 0.72,
            rice_raw_dan: Some(10.8),
            rice_display_name: Some("Alpha".to_string()),
            ln_raw_dan: None,
            ln_display_name: None,
            is_hybrid: false,
            primary_tile: "jack".to_string(),
            tiles_json: r#"["jack"]"#.to_string(),
            msd_json: r#"[["Jumpstream",25.5],["Stream",24.0],["Technical",23.5],["Chordjack",20.0],["JackSpeed",19.0]]"#.to_string(),
            ln_ratio: 0.0,
        })
        .unwrap();

        // Inject 30d replay diagnostics: JS very clean (0 bursts / 12 windows, 98.2%),
        // Tech & LN bursty (4 bursts / 10 windows each, 94.5%), plus LN release issue.
        {
            let conn = db.conn.lock().unwrap();
            let mk_segs = |pat: &str, acc: f64, n: usize| -> String {
                let v: Vec<serde_json::Value> = (0..n)
                    .map(|i| serde_json::json!({
                        "seg_idx": i, "start_sec": i as f64 * 6.0, "end_sec": (i + 1) as f64 * 6.0,
                        "real_sec": 6.0, "notes": 80, "nps": 13.3, "ln_ratio": if pat == "ln" { 0.65 } else { 0.0 },
                        "has_pause_or_break": false, "acc": acc, "miss_count": 0, "bad_count": 0,
                        "judged_count": 80, "unmatched_taps": 0, "dominant_patterns": [pat], "pattern_weights": {}
                    }))
                    .collect();
                serde_json::to_string(&v).unwrap()
            };
            let mk_bursts = |pat: &str, count: usize| -> String {
                let v: Vec<serde_json::Value> = (0..count)
                    .map(|i| serde_json::json!({
                        "start_sec": i as f64 * 10.0, "end_sec": i as f64 * 10.0 + 1.0,
                        "miss_count": 3, "bad_count": 1, "unmatched_taps": 0, "near_pause": false,
                        "dominant_patterns": [pat], "col_misses": [1, 1, 1, 0]
                    }))
                    .collect();
                serde_json::to_string(&v).unwrap()
            };
            for (idx, pat, acc, b_cnt, ln_r, ln_sep, hb, tb) in [
                (1, "js", 98.2, 0, 0.0, 0, 0, 0),
                (2, "js", 98.0, 0, 0.0, 0, 0, 0),
                (3, "tech", 94.5, 4, 0.0, 0, 0, 0),
                (4, "ln", 94.8, 4, 0.65, 1, 2, 16),
                (5, "ln", 94.6, 4, 0.65, 1, 2, 18),
            ] {
                conn.execute(
                    "INSERT INTO replay_diagnostics (
                        sha256, beatmap_md5, beatmap_id, rate_pct, played_at, acc_hdr,
                        ln_has_separate, hold_count, ln_head_bad, ln_head_miss, ln_tail_bad, ln_tail_miss,
                        ln_ratio, segments_json, miss_bursts_json, analyzed_at, analyzer_version
                     ) VALUES (?1, ?2, ?3, 100, ?4, ?5, ?6, 200, ?7, 0, ?8, 0, ?9, ?10, ?11, ?4, 3)",
                    rusqlite::params![
                        format!("sha_{idx}"),
                        format!("md5_{idx}"),
                        7101,
                        now_ts - idx as i64 * 3600,
                        acc,
                        ln_sep,
                        hb,
                        tb,
                        ln_r,
                        mk_segs(pat, acc, 6),
                        mk_bursts(pat, b_cnt),
                    ],
                )
                .unwrap();
            }
        }

        // Verify direct smoothness multiplier for spiky DT without exact MSD
        let smooth_clean = compute_comfort_smoothness_mult(14.0, 18.9, true);
        let smooth_spiky_dt = compute_comfort_smoothness_mult(15.0, 39.0, false); // 2.6x + no exact MSD
        assert!((smooth_clean - 1.0).abs() < 1e-6);
        assert!(smooth_spiky_dt < 0.70, "expected ~0.65 for 2.6x spike without exact MSD, got {smooth_spiky_dt}");

        // 1. Personal mode (style_filter = None): clean JS (7101) MUST beat Tech (7102), LN (7103), and spiky DT (7104)
        let personal = recommend_pp_farm_with_rank_mode(
            &db, false, false, None, None, None, None, None, None, 20, Some("records"), Some(0.0), Some("personal"),
        )
        .unwrap();
        let p_ids: Vec<i64> = personal.items.iter().map(|x| x.beatmap_id).collect();
        let pos_js = p_ids.iter().position(|&id| id == 7101).expect("clean JS must be present");
        let pos_tech = p_ids.iter().position(|&id| id == 7102).expect("Tech must be present");
        let pos_ln = p_ids.iter().position(|&id| id == 7103).expect("LN must be present");
        assert!(pos_js < pos_tech, "personal: clean JS ({pos_js}) should beat bursty Tech ({pos_tech})");
        assert!(pos_js < pos_ln, "personal: clean JS ({pos_js}) should beat bursty LN ({pos_ln})");
        if let Some(pos_dt) = p_ids.iter().position(|&id| id == 7104) {
            assert!(pos_js < pos_dt, "personal: clean JS ({pos_js}) should beat spiky DT ({pos_dt})");
        }
        let js_item = personal.items.iter().find(|x| x.beatmap_id == 7101).unwrap();
        assert!(js_item.replay_fit_mult >= 1.12, "clean JS should earn strong fit mult, got {}", js_item.replay_fit_mult);
        assert!(js_item.personal_badge.is_some(), "clean JS should carry personal badge");
        let ln_item_all = personal.items.iter().find(|x| x.beatmap_id == 7103).unwrap();
        assert!(ln_item_all.replay_fit_mult < 1.0, "LN should be penalized when style_filter is all");

        // 2. Explicit style_filter = "ln": LN map MUST NOT receive style or LN release penalty
        let ln_only = recommend_pp_farm_with_rank_mode(
            &db, false, false, Some("ln"), None, None, None, None, None, 20, Some("records"), Some(0.0), Some("personal"),
        )
        .unwrap();
        let ln_item_filtered = ln_only.items.iter().find(|x| x.beatmap_id == 7103).expect("LN map must appear under LN filter");
        assert!(ln_item_filtered.replay_fit_mult >= 1.0, "explicit LN filter must disable penalties, got {}", ln_item_filtered.replay_fit_mult);

        // 3. Explicit style_filter uses resolve_display_style: mislabeled CJ (7105) appears under "js", not "cj"
        let js_only = recommend_pp_farm_with_rank_mode(
            &db, false, false, Some("js"), None, None, None, None, None, 20, Some("records"), Some(0.0), Some("personal"),
        )
        .unwrap();
        assert!(js_only.items.iter().any(|x| x.beatmap_id == 7105), "resolved JS map must match style_filter=js");
        let cj_only = recommend_pp_farm_with_rank_mode(
            &db, false, false, Some("cj"), None, None, None, None, None, 20, Some("records"), Some(0.0), Some("personal"),
        )
        .unwrap();
        assert!(!cj_only.items.iter().any(|x| x.beatmap_id == 7105), "resolved JS map must NOT match style_filter=cj");

        // 4. Max PP mode: matches legacy rank_score (neutral multipliers, no badge, higher PP beats JS)
        let max_pp = recommend_pp_farm_with_rank_mode(
            &db, false, false, None, None, None, None, None, None, 20, Some("records"), Some(0.0), Some("max_pp"),
        )
        .unwrap();
        let legacy = recommend_pp_farm_with_mode(
            &db, false, false, None, None, None, None, None, None, 20, Some("records"), Some(0.0),
        )
        .unwrap();
        let max_ids: Vec<i64> = max_pp.items.iter().map(|x| x.beatmap_id).collect();
        let leg_ids: Vec<i64> = legacy.items.iter().map(|x| x.beatmap_id).collect();
        assert_eq!(max_ids, leg_ids, "max_pp order must match legacy recommend_pp_farm_with_mode");
        for it in &max_pp.items {
            assert!((it.replay_fit_mult - 1.0).abs() < 1e-6);
            assert!((it.smoothness_mult - 1.0).abs() < 1e-6);
            assert!(it.personal_badge.is_none());
        }
    }

    #[test]
    fn rc_dan_credit_shifted_minus_0_50_pp_and_fallback_uses_acc_305_and_mod_filter() {
        let base = 10.0;
        // RC shifted uniformly by -0.50 pp: floor 90.50%, pass bar 95.50%, plateau end 96.50%, cap 99.50%.
        assert!(credit_dan_pass_for_tile(base, 90.49, false, Some("js")).is_none());
        assert!((credit_dan_pass_for_tile(base, 90.50, false, Some("js")).unwrap() - 8.50).abs() < 1e-6);
        assert!((credit_dan_pass_for_tile(base, 95.50, false, Some("js")).unwrap() - 10.00).abs() < 1e-6);
        assert!((credit_dan_pass_for_tile(base, 96.50, false, Some("js")).unwrap() - 10.00).abs() < 1e-6);
        assert!(credit_dan_pass_for_tile(base, 96.51, false, Some("js")).unwrap() > 10.00);
        assert!((credit_dan_pass_for_tile(base, 99.50, false, Some("js")).unwrap() - 11.50).abs() < 1e-6);
        assert!((credit_dan_pass_for_tile(base, 100.00, false, Some("js")).unwrap() - 11.50).abs() < 1e-6);
        assert!((credit_dan_pass_for_tile(base, 99.50, false, Some("jack")).unwrap() - 10.75).abs() < 1e-6);

        // LN ladder remains untouched (91.00% floor, 97.00% pass bar).
        assert!(credit_dan_pass_for_tile(base, 90.99, true, None).is_none());
        assert!(credit_dan_pass_for_tile(base, 96.99, true, None).unwrap() < 10.00);
        assert!((credit_dan_pass_for_tile(base, 97.00, true, None).unwrap() - 10.00).abs() < 1e-6);

        // Fallback compute_player_dans must ignore HO/NF scores and use acc_305 (not classic acc).
        let mut bms = HashMap::new();
        let mut metrics = HashMap::new();
        for id in 8101..=8104 {
            bms.insert(id, make_bm(id, "ranked", "stream", false, true));
            metrics.insert((id, 100), make_rate_metrics(id, 100, 5.0, 250.0));
        }
        // High SR map passed only with HO/NF must be rejected and not raise fallback Dan.
        bms.insert(8199, make_bm(8199, "ranked", "stream", false, true));
        metrics.insert((8199, 100), make_rate_metrics(8199, 100, 9.0, 500.0));

        // Hit counts: classic = 90.60% (above old 90.50 floor), acc_305 < 90.50% (below new floor!) -> must NOT pass!
        let n320 = 200_i64;
        let n300 = 706_i64;
        let n_miss = 94_i64;
        let classic = crate::player_profiler::compute_classic_acc_from_counts(n320, n300, 0, 0, 0, n_miss);
        let acc_305 = crate::player_profiler::compute_acc_305(n320, n300, 0, 0, 0, n_miss);
        assert!(classic > 90.55 && acc_305 < 90.50, "sanity: classic={classic}, acc_305={acc_305}");

        let mut scores_rejected = Vec::new();
        for (idx, id) in (8101..=8104).enumerate() {
            let mut sc = make_score(idx as i64 + 1, id, acc_305, Some(200.0), true);
            sc.n320 = n320;
            sc.n300 = n300;
            sc.n200 = 0;
            sc.n100 = 0;
            sc.n50 = 0;
            sc.n_miss = n_miss;
            scores_rejected.push(sc);
        }
        let (_, _, rc_low, _) = compute_player_dans(&scores_rejected, &bms, &metrics, None);
        assert!(rc_low.is_none(), "acc_305 < 90.50% must not count even when classic > 90.55%");

        // Now pass 4 clean maps at 95.50% acc_305 + 2 high-SR maps with HO and NF.
        let mut scores_clean = Vec::new();
        for (idx, id) in (8101..=8104).enumerate() {
            scores_clean.push(make_score(10 + idx as i64, id, 95.50, Some(250.0), true));
        }
        let mut s_ho = make_score(20, 8199, 99.5, Some(500.0), true);
        s_ho.mods_json = r#"["HO"]"#.to_string();
        let mut s_nf = make_score(21, 8199, 99.5, Some(500.0), true);
        s_nf.mods_json = r#"[{"acronym":"NF"}]"#.to_string();
        scores_clean.push(s_ho);
        scores_clean.push(s_nf);

        let expected = sr_to_dan_level(5.0, false);
        let (_, _, rc_clean, _) = compute_player_dans(&scores_clean, &bms, &metrics, None);
        assert!(
            (rc_clean.expect("4 clean 95.50% maps must yield fallback Dan") - expected).abs() < 1e-6,
            "HO/NF maps must be ignored by compute_player_dans"
        );
    }

    #[test]
    fn shared_pass_bar_constants_and_estimated_rate_label_prefix() {
        assert!((RC_DAN_PASS_BAR_ACC_305 - 95.5).abs() < 1e-6);
        assert!((LN_DAN_PASS_BAR_ACC_305 - 97.0).abs() < 1e-6);
        // At exactly 95.5% RC acc_305, credit equals base level (delta = 0).
        let rc_cred = credit_dan_pass_for_tile(10.0, RC_DAN_PASS_BAR_ACC_305, false, Some("js")).unwrap();
        assert!((rc_cred - 10.0).abs() < 1e-6);
        // At exactly 97.0% LN acc_305, credit equals base level (delta = 0).
        let ln_cred = credit_dan_pass_for_tile(10.0, LN_DAN_PASS_BAR_ACC_305, true, None).unwrap();
        assert!((ln_cred - 10.0).abs() < 1e-6);

        // Fallback +14/-12 extrapolation must always carry '~' prefix.
        let (est_up, lbl_up) = format_estimated_rate_dan_label(10.0, 110, false);
        assert!((est_up - 11.4).abs() < 1e-6, "got {est_up}");
        assert!(lbl_up.starts_with('~'), "expected '~' prefix, got {lbl_up}");
        let (est_dn, lbl_dn) = format_estimated_rate_dan_label(10.0, 90, false);
        assert!((est_dn - 8.8).abs() < 1e-6, "got {est_dn}");
        assert!(lbl_dn.starts_with('~'), "expected '~' prefix, got {lbl_dn}");
    }
}

