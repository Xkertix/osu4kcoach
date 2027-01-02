use crate::db::{
    BeatmapCacheMeta, BeatmapRateMetricsRecord, CachedMapAnalysis, DanEstimateRecord, Database,
    PlayerScoreRecord,
};
use crate::pp_push::{compute_global_comfort, format_unified_dan_num, pretty_dan_name};
use crate::AppState;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

const TRAINABLE_SKILLS: [&str; 7] = ["stream", "js", "hs", "cj", "speedjack", "tech", "ln"];
const CURRENT_PLAN_VERSION: u32 = 7;
const ADAPT_MAX_ABS: f64 = 0.25;
const ADAPT_HALF_LIFE_DAYS: f64 = 14.0;
const ADAPT_SCHEMA_VERSION: u32 = 2;
const MSD_WEIGHT_MIN_SHARE: f64 = 0.15;
const LN_COMPONENT_MIN_RATIO: f64 = 0.25;
const STAMINA_DROP_MIN_DRAIN_SEC: f64 = 90.0;
const FAIL_PENALTY_MIN_COUNT: usize = 3;
const FAIL_PENALTY_STEP: f64 = -0.08;
use crate::replay_diag::{
    classify_mashing_level, compute_difficulty_weight, compute_family_base_comfort_dan,
    compute_fatigue_days, compute_normalized_burst_score_weighted, exact_dan_for_family,
    is_panic_segment, replay_family_key, replay_utc_day,
    LN_ISSUE_MIN_RATIO, MASH_UNMATCHED_PCT_THRESHOLD,
};
const LN_TIMING_MED_SPLIT_MS: f64 = 12.0;

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PendingFsItem {
    beatmap_id: i64,
    beatmapset_id: i64,
    role: String,
    target_acc: f64,
    target_rate_pct: i32,
    ln_percent: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct PendingFsSettlement {
    created_at: i64,
    created_date: String,
    cutoff_at: i64,
    focus_skill: String,
    #[serde(default)]
    manual_done_ids: Vec<i64>,
    items: Vec<PendingFsItem>,
}

fn pending_from_fs(plan: &FullSessionPlan, created_at: i64, cutoff_at: i64) -> PendingFsSettlement {
    PendingFsSettlement {
        created_at,
        created_date: plan.created_date.clone(),
        cutoff_at,
        focus_skill: plan.focus_skill.clone(),
        manual_done_ids: plan.manual_done_ids.clone(),
        items: plan
            .items
            .iter()
            .map(|m| PendingFsItem {
                beatmap_id: m.beatmap_id,
                beatmapset_id: m.beatmapset_id,
                role: m.role.clone(),
                target_acc: m.target_acc,
                target_rate_pct: m.target_rate_pct,
                ln_percent: m.ln_percent,
            })
            .collect(),
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct AdaptiveState {
    #[serde(default)]
    schema_version: u32,
    #[serde(default)]
    skill_dan_offset: HashMap<String, f64>,
    #[serde(default)]
    skill_dan_updated_at: HashMap<String, i64>,
    #[serde(default)]
    applied_map_steps: HashMap<String, f64>,
    #[serde(default)]
    auto_score_ts: HashMap<String, i64>,
    #[serde(default)]
    last_fs_skills: Vec<String>,
    #[serde(default)]
    recent_fs_beatmapsets: HashMap<i64, i64>,
    #[serde(default)]
    fs_created_at: i64,
    #[serde(default)]
    fs_created_date: String,
    #[serde(default)]
    pending_fs_settlements: Vec<PendingFsSettlement>,
    #[serde(default)]
    last_updated_at: i64,
}

fn clamp_adapt(v: f64) -> f64 {
    if !v.is_finite() { 0.0 } else { v.clamp(-ADAPT_MAX_ABS, ADAPT_MAX_ABS) }
}

fn decayed_skill_offset(st: &AdaptiveState, skill: &str, now_ts: i64) -> f64 {
    let raw = match st.skill_dan_offset.get(skill).copied() {
        Some(v) if v.is_finite() => v,
        _ => return 0.0,
    };
    let clamped = clamp_adapt(raw);
    let updated_at = st.skill_dan_updated_at.get(skill).copied().unwrap_or(st.last_updated_at);
    if updated_at <= 0 || now_ts <= updated_at {
        return clamped;
    }
    let age_days = (now_ts - updated_at) as f64 / 86_400.0;
    let out = clamped * 0.5_f64.powf(age_days / ADAPT_HALF_LIFE_DAYS);
    if out.abs() < 1e-4 { 0.0 } else { clamp_adapt(out) }
}

fn apply_skill_delta(st: &mut AdaptiveState, skill: &str, delta: f64, event_ts: i64) {
    if !delta.is_finite() || delta.abs() < 1e-9 {
        return;
    }
    let prev_ts = st.skill_dan_updated_at.get(skill).copied().unwrap_or(0);
    let ref_ts = if event_ts > 0 { event_ts } else { prev_ts };
    let cur = decayed_skill_offset(st, skill, ref_ts);
    let next = clamp_adapt(cur + delta);
    st.skill_dan_offset.insert(skill.to_string(), next);
    let new_ts = prev_ts.max(event_ts);
    if new_ts > 0 {
        st.skill_dan_updated_at.insert(skill.to_string(), new_ts);
    }
}

fn adaptive_path(data_dir: &Path) -> std::path::PathBuf {
    data_dir.join("adaptive_training.json")
}

fn load_adaptive_migrated(data_dir: &Path, now_ts: i64) -> (AdaptiveState, bool) {
    let path = adaptive_path(data_dir);
    let mut st = match crate::safe_json::read_json_safe::<AdaptiveState>(&path) {
        crate::safe_json::ReadJsonResult::Loaded(loaded) => loaded,
        crate::safe_json::ReadJsonResult::Missing
        | crate::safe_json::ReadJsonResult::CorruptedBackedUp { .. }
        | crate::safe_json::ReadJsonResult::Blocked { .. } => {
            let fresh = AdaptiveState {
                schema_version: ADAPT_SCHEMA_VERSION,
                ..Default::default()
            };
            return (fresh, false);
        }
    };
    if st.schema_version < ADAPT_SCHEMA_VERSION {
        let bak_path = data_dir.join("adaptive_training.v1.bak");
        if !bak_path.exists() {
            if let Err(e) = fs::copy(&path, &bak_path) {
                eprintln!("[practice_plan] Failed backing up adaptive v1: {e}");
            }
        }
        // Preserve rotation, cooldowns and applied_map_steps; reset inflated v1 offsets
        // and auto_score_ts so sync_adaptive_from_all_scores recomputes clean v2 values.
        st.skill_dan_offset.clear();
        st.skill_dan_updated_at.clear();
        st.auto_score_ts.clear();
        st.schema_version = ADAPT_SCHEMA_VERSION;
        st.last_updated_at = now_ts;
        save_adaptive(data_dir, &st);
        (st, true)
    } else {
        for v in st.skill_dan_offset.values_mut() {
            *v = clamp_adapt(*v);
        }
        (st, false)
    }
}

#[cfg(test)]
fn load_adaptive(data_dir: &Path) -> AdaptiveState {
    load_adaptive_migrated(data_dir, chrono::Utc::now().timestamp()).0
}

fn save_adaptive(data_dir: &Path, st: &AdaptiveState) {
    let mut to_save = st.clone();
    to_save.schema_version = ADAPT_SCHEMA_VERSION;
    for v in to_save.skill_dan_offset.values_mut() {
        *v = clamp_adapt(*v);
    }
    if let Err(e) = crate::safe_json::write_json_atomic(&adaptive_path(data_dir), &to_save) {
        eprintln!("[practice_plan] Failed saving adaptive_training.json: {e}");
    }
}

fn map_msd_key_to_trainable(k: &str) -> Option<&'static str> {
    match k {
        "Stream" => Some("stream"),
        "Jumpstream" => Some("js"),
        "Handstream" => Some("hs"),
        "Chordjack" => Some("cj"),
        "JackSpeed" => Some("speedjack"),
        "Technical" => Some("tech"),
        "LN" => Some("ln"),
        _ => None,
    }
}

/// Computes normalized weights summing to 1.0 across the 7 TRAINABLE_SKILLS from msd_json.
/// Drops components with <15% share and excludes `ln` whenever `ln_ratio < 0.25`.
fn compute_msd_component_weights(msd_json: &str, ln_ratio: f64) -> Vec<(String, f64)> {
    let mut raw: Vec<(String, f64)> = Vec::new();
    for (k, v) in crate::dan_engine::parse_msd_entries(msd_json) {
        if !v.is_finite() || v <= 0.0 {
            continue;
        }
        let Some(sk) = map_msd_key_to_trainable(&k) else {
            continue;
        };
        if sk == "ln" && (!ln_ratio.is_finite() || ln_ratio < LN_COMPONENT_MIN_RATIO) {
            continue;
        }
        if let Some(ex) = raw.iter_mut().find(|(ek, _)| ek == sk) {
            if v > ex.1 {
                ex.1 = v;
            }
        } else {
            raw.push((sk.to_string(), v));
        }
    }
    let total: f64 = raw.iter().map(|(_, v)| *v).sum();
    if !total.is_finite() || total <= 0.0 {
        return Vec::new();
    }
    let mut kept: Vec<(String, f64)> = raw
        .iter()
        .filter(|(_, v)| (*v / total) >= MSD_WEIGHT_MIN_SHARE)
        .cloned()
        .collect();
    if kept.is_empty() {
        // Edge case: e.g. all 7 components almost identical (~14.3% each) -> keep max tied entries.
        let max_v = raw.iter().map(|(_, v)| *v).fold(0.0_f64, f64::max);
        kept = raw
            .into_iter()
            .filter(|(_, v)| (v - max_v).abs() <= 1e-6)
            .collect();
    }
    let kept_sum: f64 = kept.iter().map(|(_, v)| *v).sum();
    if !kept_sum.is_finite() || kept_sum <= 0.0 {
        return Vec::new();
    }
    kept.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
    kept.into_iter().map(|(k, v)| (k, v / kept_sum)).collect()
}

fn map_stamina_share(msd_json: &str) -> f64 {
    let mut stamina = 0.0_f64;
    let mut max_other = 0.0_f64;
    for (k, v) in crate::dan_engine::parse_msd_entries(msd_json) {
        if !v.is_finite() || v <= 0.0 {
            continue;
        }
        match k.as_str() {
            "Stamina" => stamina = v,
            "Overall" | "LN" => {}
            _ => max_other = max_other.max(v),
        }
    }
    if stamina <= 0.0 || max_other <= 0.0 {
        return 0.0;
    }
    (stamina / max_other).clamp(0.0, 1.5)
}

/// Separate expected accuracy curve for LN (~95% is neutral) vs RC (~95.5% acc_305 via credit_dan_pass_for_tile).
fn compute_adaptive_nudge_for_component(
    dv: f64,
    ref_dan: f64,
    acc_for_skill: f64,
    is_ln_skill: bool,
    tile_opt: Option<&str>,
) -> Option<f64> {
    let min_acc = if is_ln_skill { 91.0 } else { 90.5 };
    if !dv.is_finite() || !ref_dan.is_finite() || !acc_for_skill.is_finite() || acc_for_skill < min_acc {
        return None;
    }
    let credited = if is_ln_skill {
        let offset = if acc_for_skill >= 97.5 {
            0.50
        } else if acc_for_skill >= 95.5 {
            ((acc_for_skill - 95.5) / 2.0) * 0.50
        } else if acc_for_skill >= 94.2 {
            // Normal LN accuracy band (~94.2%..95.5%) is neutral rather than punished like weak RC.
            0.0
        } else {
            ((acc_for_skill - 94.2) / 3.2) * 0.65
        };
        (dv + offset).clamp(0.5, 17.0)
    } else {
        crate::pp_push::credit_dan_pass_for_tile(dv, acc_for_skill, false, tile_opt)?
    };
    Some(((credited - ref_dan) * 0.08).clamp(-0.06, 0.12))
}

fn apply_mashing_guard(raw_nudge: f64, is_mash: bool) -> f64 {
    if !is_mash {
        return raw_nudge;
    }
    if raw_nudge >= 0.0 {
        -0.025
    } else {
        raw_nudge.max(-0.06)
    }
}

#[derive(Debug, Clone, Default)]
struct ReplayAdaptationSignals {
    mash_flag_by_beatmap: HashSet<(i64, i32)>,
    mash_priority_boost: HashMap<String, f64>,
    pattern_priority_boost: HashMap<String, f64>,
    pattern_dan_nudge: HashMap<String, f64>,
    top_choke_patterns: Vec<String>,
    stamina_drop_by_beatmap: HashSet<(i64, i32)>,
    stamina_weakness: f64,
    stamina_drop_count: usize,
    stamina_eligible_count: usize,
    stamina_norm_median_delta_acc: f64,
    stamina_uses_normalized: bool,
    ln_release_issue: f64,
    ln_release_priority_boost: f64,
    ln_release_dan_nudge: f64,
    ln_tail_early_bad: i64,
    ln_tail_late_bad: i64,
    mashing_pressure: f64,
    mashing_hard_plays: usize,
    mashing_soft_plays: usize,
    panic_windows_total: usize,
    mashing_hard_by_skill: HashMap<String, usize>,
    panic_windows_by_skill: HashMap<String, usize>,
    pattern_bursts_per_100: HashMap<String, f64>,
}

#[allow(clippy::too_many_arguments)]
fn is_ln_release_issue_replay(
    ln_has_separate: bool,
    hold_count: i64,
    ln_ratio: f64,
    head_bad: i64,
    head_miss: i64,
    tail_bad: i64,
    tail_miss: i64,
    head_median_ms: Option<f64>,
    tail_median_ms: Option<f64>,
    head_early_bad: i64,
    head_late_bad: i64,
    tail_early_bad: i64,
    tail_late_bad: i64,
) -> bool {
    if !ln_has_separate || hold_count < 30 || ln_ratio < LN_ISSUE_MIN_RATIO {
        return false;
    }
    let head_err = (head_bad + head_miss).max(0) as f64;
    let tail_err = (tail_bad + tail_miss).max(0) as f64;
    let tail_worse = tail_err > head_err * 1.3 && (tail_err - head_err) >= 4.0;
    let head_dir = (head_early_bad + head_late_bad).max(0) as f64;
    let tail_dir = (tail_early_bad + tail_late_bad).max(0) as f64;
    let dir_worse = tail_dir > head_dir * 1.3 && (tail_dir - head_dir) >= 4.0;
    let timing_med_split = match (head_median_ms, tail_median_ms) {
        (Some(hm), Some(tm)) if hm.is_finite() && tm.is_finite() => {
            (tm - hm).abs() >= LN_TIMING_MED_SPLIT_MS && tail_err >= 4.0 && tail_err > head_err
        }
        _ => false,
    };
    tail_worse || dir_worse || timing_med_split
}

fn is_stamina_drop_replay(
    pause_count: i64,
    drain_sec: f64,
    first_half_acc: f64,
    second_half_acc: f64,
    first_half_miss: i64,
    second_half_miss: i64,
) -> bool {
    if pause_count > 0 || drain_sec < STAMINA_DROP_MIN_DRAIN_SEC {
        return false;
    }
    let acc_drop = first_half_acc.is_finite()
        && second_half_acc.is_finite()
        && (second_half_acc - first_half_acc) <= -1.5;
    let miss_spike = (second_half_miss as f64) > (first_half_miss.max(0) as f64) * 1.3
        && (second_half_miss - first_half_miss) >= 3;
    acc_drop || miss_spike
}

fn load_replay_adaptation_signals(
    db: &Database,
    bms_by_id: &HashMap<i64, crate::db::BeatmapRecord>,
    dan_map: &HashMap<(i64, i32), DanEstimateRecord>,
    min_ts: i64,
) -> ReplayAdaptationSignals {
    let mut sig = ReplayAdaptationSignals::default();
    // Compute honest base comfort Dan per family BEFORE taking db.conn lock (strict lock scope).
    let (rc_base_dan, ln_base_dan) = compute_family_base_comfort_dan(db);
    struct SigRow {
        bmid_opt: Option<i64>,
        rate_pct: i32,
        played_at: i64,
        acc_hdr: f64,
        pause_count: i64,
        h1_acc: f64,
        h2_acc: f64,
        h1_miss: i64,
        h2_miss: i64,
        u_pct: f64,
        ln_sep: bool,
        hold_cnt: i64,
        hb: i64,
        hm: i64,
        tb: i64,
        tm: i64,
        ln_ratio_row: f64,
        analyzer_version: i32,
        segments_json: Option<String>,
        miss_bursts_json: Option<String>,
        ln_detail_json: Option<String>,
        stamina_norm_delta: Option<f64>,
    }
    let rows_vec: Vec<SigRow> = {
        let Ok(conn) = db.conn.lock() else {
            return sig;
        };
        let Ok(mut stmt) = conn.prepare(
            "SELECT beatmap_id, rate_pct, played_at, acc_hdr, pause_count, first_half_acc, second_half_acc,
                    first_half_miss, second_half_miss, unmatched_tap_pct,
                    ln_has_separate, hold_count,
                    ln_head_bad, ln_head_miss, ln_tail_bad, ln_tail_miss, ln_ratio,
                    COALESCE(analyzer_version, 1), segments_json, miss_bursts_json,
                    ln_detail_json, stamina_norm_delta_acc
             FROM replay_diagnostics
             WHERE played_at >= ?1",
        ) else {
            return sig;
        };
        let Ok(iter) = stmt.query_map(rusqlite::params![min_ts], |r| {
            Ok(SigRow {
                bmid_opt: r.get(0)?,
                rate_pct: r.get(1)?,
                played_at: r.get::<_, i64>(2).unwrap_or(0),
                acc_hdr: r.get::<_, f64>(3).unwrap_or(0.0),
                pause_count: r.get::<_, i64>(4).unwrap_or(0),
                h1_acc: r.get(5)?,
                h2_acc: r.get(6)?,
                h1_miss: r.get(7)?,
                h2_miss: r.get(8)?,
                u_pct: r.get(9)?,
                ln_sep: r.get::<_, i32>(10)? != 0,
                hold_cnt: r.get(11)?,
                hb: r.get(12)?,
                hm: r.get(13)?,
                tb: r.get(14)?,
                tm: r.get(15)?,
                ln_ratio_row: r.get(16)?,
                analyzer_version: r.get::<_, i32>(17).unwrap_or(1),
                segments_json: r.get(18).ok().flatten(),
                miss_bursts_json: r.get(19).ok().flatten(),
                ln_detail_json: r.get(20).ok().flatten(),
                stamina_norm_delta: r.get(21).ok().flatten(),
            })
        }) else {
            return sig;
        };
        iter.flatten().collect()
    };

    let fatigue_input: Vec<(i64, f64, f64)> = rows_vec
        .iter()
        .map(|r| {
            let lr = r.bmid_opt.and_then(|id| bms_by_id.get(&id)).map(|b| b.ln_ratio).unwrap_or(r.ln_ratio_row);
            (r.played_at, lr, r.acc_hdr)
        })
        .collect();
    let fatigue_days = compute_fatigue_days(&fatigue_input, min_ts);

    let mut mash_sev_sum: HashMap<String, f64> = HashMap::new();
    let mut pat_burst_cnt: HashMap<String, usize> = HashMap::new();
    let mut pat_burst_w: HashMap<String, f64> = HashMap::new();
    let mut pat_miss_cnt: HashMap<String, i64> = HashMap::new();
    let mut pat_panic_cnt: HashMap<String, usize> = HashMap::new();
    let mut pat_panic_w: HashMap<String, f64> = HashMap::new();
    let mut pat_win_cnt: HashMap<String, usize> = HashMap::new();
    let mut pat_win_w: HashMap<String, f64> = HashMap::new();
    let mut mash_plays = 0usize;
    let mut total_plays = 0usize;
    let mut ln_eligible = 0usize;
    let mut ln_issues = 0usize;
    let mut norm_deltas: Vec<f64> = Vec::new();
    let mut norm_elig = 0usize;
    let mut norm_drops = 0usize;
    let mut legacy_elig = 0usize;
    let mut legacy_drops = 0usize;
    let mut legacy_deltas: Vec<f64> = Vec::new();

    for row in rows_vec {
        total_plays += 1;
        let Some(bmid) = row.bmid_opt else { continue; };
        let bm = bms_by_id.get(&bmid);
        let drain_sec = bm.map(|b| b.drain_sec).unwrap_or(0.0);
        let ln_ratio = bm.map(|b| b.ln_ratio).unwrap_or(row.ln_ratio_row);
        let fam = replay_family_key(ln_ratio);
        let base_dan = if fam == "ln" { ln_base_dan } else { rc_base_dan };
        let map_dan_exact = dan_map
            .get(&(bmid, row.rate_pct))
            .and_then(|d| exact_dan_for_family(d, ln_ratio));
        let is_fat = fatigue_days.contains(&(replay_utc_day(row.played_at), fam));
        let diff_w = compute_difficulty_weight(map_dan_exact, base_dan, is_fat).weight;

        // Stamina: v2 uses density-normalized delta only (ignores pure diffspikes).
        if row.pause_count == 0 && drain_sec >= STAMINA_DROP_MIN_DRAIN_SEC {
            if row.analyzer_version >= 2 {
                if let Some(d) = row.stamina_norm_delta.filter(|v| v.is_finite()) {
                    norm_elig += 1;
                    norm_deltas.push(d);
                    if d <= crate::replay_diag::STAMINA_NORM_DROP_ACC_THRESHOLD {
                        norm_drops += 1;
                        sig.stamina_drop_by_beatmap.insert((bmid, row.rate_pct));
                    }
                }
            } else {
                legacy_elig += 1;
                if row.h1_acc.is_finite() && row.h2_acc.is_finite() {
                    legacy_deltas.push(row.h2_acc - row.h1_acc);
                }
                if is_stamina_drop_replay(row.pause_count, drain_sec, row.h1_acc, row.h2_acc, row.h1_miss, row.h2_miss) {
                    legacy_drops += 1;
                    sig.stamina_drop_by_beatmap.insert((bmid, row.rate_pct));
                }
            }
        }

        // Mashing: >= 0.5% soft warning, >= 0.85% OR localized panic segment = hard mash.
        let mut panic_pats: Vec<String> = Vec::new();
        let mut seen_win_pats: Vec<String> = Vec::new();
        let mut has_panic_seg = false;
        if let Some(ref sj) = row.segments_json {
            if let Ok(segs) = serde_json::from_str::<Vec<crate::replay_diag::ReplaySegmentBrief>>(sj) {
                for s in segs {
                    if s.has_pause_or_break || s.judged_count < 12 { continue; }
                    let is_panic = is_panic_segment(&s);
                    if is_panic {
                        has_panic_seg = true;
                        sig.panic_windows_total += 1;
                    }
                    for p in s.dominant_patterns {
                        let k = crate::replay_diag::normalize_pattern_key(&p).to_string();
                        if k == "stamina" { continue; }
                        *pat_win_cnt.entry(k.clone()).or_insert(0) += 1;
                        *pat_win_w.entry(k.clone()).or_insert(0.0) += diff_w;
                        if !seen_win_pats.contains(&k) { seen_win_pats.push(k.clone()); }
                        if is_panic {
                            *pat_panic_cnt.entry(k.clone()).or_insert(0) += 1;
                            *pat_panic_w.entry(k.clone()).or_insert(0.0) += diff_w;
                            *sig.panic_windows_by_skill.entry(k.clone()).or_insert(0) += 1;
                            if !panic_pats.contains(&k) { panic_pats.push(k); }
                        }
                    }
                }
            }
        }
        match classify_mashing_level(row.u_pct, has_panic_seg) {
            2 => {
                mash_plays += 1;
                sig.mashing_hard_plays += 1;
                sig.mash_flag_by_beatmap.insert((bmid, row.rate_pct));
                let sev = if row.u_pct.is_finite() {
                    ((row.u_pct - 0.5) / 1.5).clamp(0.30, 1.0)
                } else {
                    0.45
                };
                if !panic_pats.is_empty() {
                    let w = 1.0 / panic_pats.len() as f64;
                    for sk in panic_pats {
                        if sk != "stamina" {
                            *mash_sev_sum.entry(sk.clone()).or_insert(0.0) += sev * w;
                            *sig.mashing_hard_by_skill.entry(sk).or_insert(0) += 1;
                        }
                    }
                } else if !seen_win_pats.is_empty() {
                    let w = 1.0 / seen_win_pats.len() as f64;
                    for sk in seen_win_pats {
                        *mash_sev_sum.entry(sk.clone()).or_insert(0.0) += sev * w;
                        *sig.mashing_hard_by_skill.entry(sk).or_insert(0) += 1;
                    }
                } else if let Some(d) = dan_map.get(&(bmid, row.rate_pct)) {
                    for (sk, w) in compute_msd_component_weights(&d.msd_json, ln_ratio) {
                        *mash_sev_sum.entry(sk.clone()).or_insert(0.0) += sev * w;
                        *sig.mashing_hard_by_skill.entry(sk).or_insert(0) += 1;
                    }
                }
            }
            1 => { sig.mashing_soft_plays += 1; }
            _ => {}
        }

        // Pattern miss bursts (ignore near_pause)
        if let Some(ref mbj) = row.miss_bursts_json {
            if let Ok(bursts) = serde_json::from_str::<Vec<crate::replay_diag::ReplayMissBurstBrief>>(mbj) {
                for b in bursts {
                    if b.near_pause { continue; }
                    for p in b.dominant_patterns {
                        let k = crate::replay_diag::normalize_pattern_key(&p).to_string();
                        if k == "stamina" { continue; }
                        *pat_burst_cnt.entry(k.clone()).or_insert(0) += 1;
                        *pat_burst_w.entry(k.clone()).or_insert(0.0) += diff_w;
                        *pat_miss_cnt.entry(k).or_insert(0) += b.miss_count;
                    }
                }
            }
        }

        // Calibrated LN release issue (strictly ln_ratio >= 0.25 + real tail errors / >=12ms median split).
        if row.ln_sep && row.hold_cnt >= 30 && ln_ratio >= LN_ISSUE_MIN_RATIO {
            ln_eligible += 1;
            let detail = row.ln_detail_json.as_deref()
                .and_then(|s| serde_json::from_str::<crate::replay_diag::ReplayLnDetailBrief>(s).ok());
            let (h_med, t_med, h_eb, h_lb, t_eb, t_lb) = if let Some(d) = detail {
                sig.ln_tail_early_bad += d.tail_early_bad;
                sig.ln_tail_late_bad += d.tail_late_bad;
                (d.head_median_ms, d.tail_median_ms, d.head_early_bad, d.head_late_bad, d.tail_early_bad, d.tail_late_bad)
            } else {
                (None, None, 0, 0, 0, 0)
            };
            if is_ln_release_issue_replay(
                row.ln_sep, row.hold_cnt, ln_ratio,
                row.hb, row.hm, row.tb, row.tm,
                h_med, t_med, h_eb, h_lb, t_eb, t_lb,
            ) {
                ln_issues += 1;
            }
        }
    }

    if norm_elig > 0 {
        sig.stamina_uses_normalized = true;
        sig.stamina_eligible_count = norm_elig;
        sig.stamina_drop_count = norm_drops;
        norm_deltas.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
        let m = norm_deltas.len() / 2;
        sig.stamina_norm_median_delta_acc = if norm_deltas.len() % 2 == 1 {
            norm_deltas[m]
        } else {
            (norm_deltas[m - 1] + norm_deltas[m]) * 0.5
        };
    } else if legacy_elig > 0 {
        sig.stamina_uses_normalized = false;
        sig.stamina_eligible_count = legacy_elig;
        sig.stamina_drop_count = legacy_drops;
        if !legacy_deltas.is_empty() {
            legacy_deltas.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            let m = legacy_deltas.len() / 2;
            sig.stamina_norm_median_delta_acc = if legacy_deltas.len() % 2 == 1 {
                legacy_deltas[m]
            } else {
                (legacy_deltas[m - 1] + legacy_deltas[m]) * 0.5
            };
        }
    }
    if sig.stamina_eligible_count > 0 && sig.stamina_drop_count > 0 {
        sig.stamina_weakness = (sig.stamina_drop_count as f64 / sig.stamina_eligible_count as f64).clamp(0.0, 1.0);
    }
    if total_plays > 0 {
        sig.mashing_pressure = (mash_plays as f64 / total_plays as f64).clamp(0.0, 1.0);
    }
    for (sk, sev) in mash_sev_sum {
        sig.mash_priority_boost.insert(sk, (sev * 5.0).clamp(0.0, 18.0));
    }

    let mut all_pat_keys: HashSet<String> = HashSet::new();
    for k in pat_burst_cnt.keys() { all_pat_keys.insert(k.clone()); }
    for k in pat_win_cnt.keys() { all_pat_keys.insert(k.clone()); }
    for k in pat_panic_cnt.keys() { all_pat_keys.insert(k.clone()); }

    let total_windows_all: usize = pat_win_cnt.values().sum();
    let total_windows_w: f64 = pat_win_w.values().sum();
    let total_bursts_w: f64 = pat_burst_w.values().sum();
    let total_panics_w: f64 = pat_panic_w.values().sum();
    let avg_burst_rate = if total_windows_w > 0.01 {
        (total_bursts_w / total_windows_w) * 100.0
    } else {
        0.0
    };
    let avg_panic_rate = if total_windows_w > 0.01 {
        (total_panics_w / total_windows_w) * 100.0
    } else {
        0.0
    };

    let mut choke_rank: Vec<(String, f64, usize, i64)> = Vec::new();
    for k in all_pat_keys {
        let bursts = pat_burst_cnt.get(&k).copied().unwrap_or(0);
        let bursts_w = pat_burst_w.get(&k).copied().unwrap_or(0.0);
        let misses = pat_miss_cnt.get(&k).copied().unwrap_or(0);
        let panics = pat_panic_cnt.get(&k).copied().unwrap_or(0);
        let panics_w = pat_panic_w.get(&k).copied().unwrap_or(0.0);
        let windows = pat_win_cnt.get(&k).copied().unwrap_or(0);
        let windows_w = pat_win_w.get(&k).copied().unwrap_or(0.0);

        let (boost, rate_100) = if total_windows_all > 0 {
            let norm = compute_normalized_burst_score_weighted(
                bursts_w,
                windows_w,
                panics_w,
                bursts,
                windows,
                avg_burst_rate,
                avg_panic_rate,
                0.0,
            );
            (norm.priority_boost, norm.bursts_per_100_windows)
        } else {
            // Fallback for legacy v1 records without 6s window data.
            let b = ((bursts as f64) * 0.8 + (misses as f64) * 0.04 + (panics as f64) * 1.5).clamp(0.0, 8.0);
            (b, 0.0)
        };
        if rate_100 > 0.0 {
            sig.pattern_bursts_per_100.insert(k.clone(), rate_100);
        }
        if boost >= 0.5 {
            sig.pattern_priority_boost.insert(k.clone(), boost);
            let nudge = -((boost / 12.0) * 0.08).clamp(0.0, 0.08);
            sig.pattern_dan_nudge.insert(k.clone(), nudge);
        }
        if bursts >= 2 && (windows == 0 || rate_100 >= avg_burst_rate.max(0.1) * 1.05) {
            choke_rank.push((k, rate_100, bursts, misses));
        }
    }
    choke_rank.sort_by(|a, b| {
        b.1.partial_cmp(&a.1)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.2.cmp(&a.2))
            .then_with(|| b.3.cmp(&a.3))
    });
    sig.top_choke_patterns = choke_rank
        .into_iter()
        .take(2)
        .map(|(k, _, _, _)| k)
        .collect();
    if ln_eligible > 0 && ln_issues > 0 {
        sig.ln_release_issue = (ln_issues as f64 / ln_eligible as f64).clamp(0.0, 1.0);
        sig.ln_release_priority_boost = (sig.ln_release_issue * 18.0).clamp(0.0, 18.0);
        sig.ln_release_dan_nudge = -(sig.ln_release_issue * 0.18).clamp(0.0, 0.20);
    }
    sig
}

fn adaptive_step_for_delta(delta_acc: f64, role: &str) -> f64 {
    let is_hard = role == "challenge" || role == "push";
    if delta_acc >= 1.8 {
        if is_hard { 0.30 } else { 0.22 }
    } else if delta_acc >= 0.4 {
        if is_hard { 0.16 } else { 0.10 }
    } else if delta_acc >= -0.4 {
        if is_hard { 0.06 } else { 0.02 }
    } else if delta_acc >= -1.8 {
        if is_hard { -0.08 } else { -0.10 }
    } else {
        -0.22
    }
}

fn compute_training_block_overload_step(accs: &[f64], target_acc: f64) -> f64 {
    let n = accs.len();
    if n == 0 {
        return 0.0;
    }
    let mut sorted = accs.to_vec();
    sorted.sort_by(|a, b| a.total_cmp(b));
    let median = if n % 2 == 1 {
        sorted[n / 2]
    } else {
        (sorted[n / 2 - 1] + sorted[n / 2]) * 0.5
    };
    let passed_target = accs.iter().filter(|&&a| a >= target_acc).count();
    if median >= target_acc || passed_target * 2 > n {
        // Progressive overload step (+0.14 Dan normally, capped at +0.12 for a single-map sample).
        if n == 1 { 0.12 } else { 0.14 }
    } else if median >= 94.5 {
        // Hold steady in the 94.5%..target band.
        0.0
    } else {
        // Gentle step back when clearly below target.
        -0.08
    }
}

#[cfg(test)]
fn apply_block_overload_step_at(
    st: &mut AdaptiveState,
    key: String,
    skill: &str,
    accs: &[f64],
    target_acc: f64,
    now_ts: i64,
) -> bool {
    let step = compute_training_block_overload_step(accs, target_acc);
    let prev = st.applied_map_steps.get(&key).copied().unwrap_or(0.0);
    let diff = step - prev;
    if diff.abs() > 1e-6 {
        apply_skill_delta(st, skill, diff, now_ts);
        st.applied_map_steps.insert(key, step);
        true
    } else {
        false
    }
}

#[cfg(test)]
fn apply_block_overload_step(
    st: &mut AdaptiveState,
    key: String,
    skill: &str,
    accs: &[f64],
    target_acc: f64,
) -> bool {
    apply_block_overload_step_at(st, key, skill, accs, target_acc, chrono::Utc::now().timestamp())
}

fn apply_weighted_block_overload_step(
    st: &mut AdaptiveState,
    key: String,
    weights: &[(String, f64)],
    accs: &[f64],
    target_acc: f64,
    now_ts: i64,
) -> bool {
    if weights.is_empty() || accs.is_empty() {
        return false;
    }
    let step = compute_training_block_overload_step(accs, target_acc);
    let prev = st.applied_map_steps.get(&key).copied().unwrap_or(0.0);
    let diff = step - prev;
    if diff.abs() > 1e-6 {
        for (sk, w) in weights {
            apply_skill_delta(st, sk, diff * *w, now_ts);
        }
        st.applied_map_steps.insert(key, step);
        true
    } else {
        false
    }
}

#[cfg(test)]
fn apply_adaptive_result_at(
    st: &mut AdaptiveState,
    key: String,
    skill: &str,
    delta_acc: f64,
    role: &str,
    now_ts: i64,
) -> bool {
    let step = adaptive_step_for_delta(delta_acc, role);
    let prev = st.applied_map_steps.get(&key).copied().unwrap_or(0.0);
    let diff = step - prev;
    if diff.abs() > 1e-6 {
        apply_skill_delta(st, skill, diff, now_ts);
        st.applied_map_steps.insert(key, step);
        true
    } else {
        false
    }
}

fn apply_weighted_adaptive_result(
    st: &mut AdaptiveState,
    key: String,
    weights: &[(String, f64)],
    delta_acc: f64,
    role: &str,
    is_mash: bool,
    is_stamina_drop: bool,
    now_ts: i64,
) -> bool {
    if weights.is_empty() {
        return false;
    }
    let mut step = adaptive_step_for_delta(delta_acc, role);
    if is_mash && step > 0.0 {
        step = -0.025;
    }
    let prev = st.applied_map_steps.get(&key).copied().unwrap_or(0.0);
    let diff = step - prev;
    if diff.abs() > 1e-6 {
        for (sk, w) in weights {
            let mut comp_diff = diff * *w;
            if is_stamina_drop && sk != "ln" && comp_diff < 0.0 {
                comp_diff *= 0.35;
            }
            apply_skill_delta(st, sk, comp_diff, now_ts);
        }
        st.applied_map_steps.insert(key, step);
        true
    } else {
        false
    }
}

fn record_adaptive_from_plan(data_dir: &Path, db: &Database, plan: &PracticePlan) {
    if plan.created_at <= 0 {
        return;
    }
    let min_ts = plan.created_at.saturating_sub(300);
    let scores = db.list_player_scores().unwrap_or_default();
    let bms_by_id: HashMap<i64, _> = db.list_beatmaps().unwrap_or_default().into_iter().map(|b| (b.beatmap_id, b)).collect();
    let mut dan_map: HashMap<(i64, i32), DanEstimateRecord> = HashMap::new();
    if let Ok(all_d) = db.list_all_dan_estimates() {
        for r in all_d { dan_map.insert((r.beatmap_id, r.rate_pct), r); }
    }
    let now = chrono::Utc::now().timestamp();
    let replay_signals = load_replay_adaptation_signals(db, &bms_by_id, &dan_map, now.saturating_sub(30 * 86_400));
    let mut st = load_adaptive_migrated(data_dir, now).0;
    let mut changed = false;
    for sess in &plan.sessions {
        for m in &sess.maps {
            if m.role != "focus" && m.role != "challenge" {
                continue;
            }
            let Some(best_score) = scores
                .iter()
                .filter(|s| {
                    s.beatmap_id == m.beatmap_id
                        && s.passed
                        && s.acc_305 > 0.0
                        && s.rate_pct >= 100
                        && s.played_at >= min_ts
                        && !crate::player_profiler::has_disqualifying_mod(&s.mods_json)
                })
                .max_by(|a, b| a.acc_305.total_cmp(&b.acc_305))
            else {
                continue;
            };
            // Require exact (beatmap_id, rate_pct) msd_json; skip if missing.
            let Some(d) = dan_map.get(&(m.beatmap_id, best_score.rate_pct)) else {
                continue;
            };
            let ln_ratio = bms_by_id.get(&m.beatmap_id).map(|b| b.ln_ratio).unwrap_or(m.ln_percent / 100.0);
            let weights = compute_msd_component_weights(&d.msd_json, ln_ratio);
            if weights.is_empty() {
                continue;
            }
            let m1k = crate::player_profiler::compute_misses_per_1k(
                best_score.n320, best_score.n300, best_score.n200,
                best_score.n100, best_score.n50, best_score.n_miss,
            );
            let is_mash = m1k > 30.0 || replay_signals.mash_flag_by_beatmap.contains(&(m.beatmap_id, best_score.rate_pct));
            let is_stam = replay_signals.stamina_drop_by_beatmap.contains(&(m.beatmap_id, best_score.rate_pct));
            let key = format!("plan:{}:{}:{}", plan.created_at, m.beatmap_id, best_score.rate_pct);
            if apply_weighted_adaptive_result(&mut st, key, &weights, best_score.acc_305 - m.target_acc, &m.role, is_mash, is_stam, best_score.played_at.max(now)) {
                changed = true;
            }
        }
    }
    if changed {
        st.last_updated_at = now;
        save_adaptive(data_dir, &st);
    }
}

fn apply_fs_settlement_to_state(
    st: &mut AdaptiveState,
    pending: &PendingFsSettlement,
    scores: &[PlayerScoreRecord],
    bms_by_id: &HashMap<i64, crate::db::BeatmapRecord>,
    dan_map: &HashMap<(i64, i32), DanEstimateRecord>,
    replay_signals: &ReplayAdaptationSignals,
    now: i64,
) -> bool {
    if pending.created_at <= 0 || pending.created_date.is_empty() {
        return false;
    }
    let min_ts = pending.created_at.saturating_sub(300);
    let max_ts = if pending.cutoff_at > 0 { Some(pending.cutoff_at) } else { None };
    let in_window = |ts: i64| ts >= min_ts && max_ts.is_none_or(|cap| ts < cap);
    let manual_done_set: HashSet<i64> = pending.manual_done_ids.iter().copied().collect();
    let mut changed = false;
    // Record 14d cooldown ONLY for maps that were actually played or manually completed in this session's window.
    for m in &pending.items {
        if m.beatmapset_id <= 0 {
            continue;
        }
        let played_hit = scores.iter().find(|s| {
            s.beatmap_id == m.beatmap_id && s.passed && in_window(s.played_at)
        });
        if manual_done_set.contains(&m.beatmap_id) || played_hit.is_some() {
            let ts = played_hit.map(|s| s.played_at.max(now)).unwrap_or(now);
            let prev = st.recent_fs_beatmapsets.get(&m.beatmapset_id).copied().unwrap_or(0);
            if ts > prev {
                st.recent_fs_beatmapsets.insert(m.beatmapset_id, ts);
                changed = true;
            }
        }
    }
    let mut focus_accs: Vec<f64> = Vec::new();
    let mut focus_weight_acc: HashMap<String, f64> = HashMap::new();
    let mut focus_target_acc: f64 = 96.0;
    for m in &pending.items {
        if m.role != "focus" && m.role != "push" {
            continue;
        }
        // 3+ distinct failed attempts on the same Training/Push map in one session lower its style by 0.08 Dan, at most once per map.
        let mut seen_fail_ids: HashSet<i64> = HashSet::new();
        let fail_scores: Vec<&PlayerScoreRecord> = scores
            .iter()
            .filter(|s| {
                s.score_id != 0
                    && !s.passed
                    && s.beatmap_id == m.beatmap_id
                    && s.rate_pct >= m.target_rate_pct
                    && in_window(s.played_at)
                    && !crate::player_profiler::has_disqualifying_mod(&s.mods_json)
                    && seen_fail_ids.insert(s.score_id)
            })
            .collect();
        if fail_scores.len() >= FAIL_PENALTY_MIN_COUNT {
            let fkey = format!("fsfail:{}:{}", pending.created_date, m.beatmap_id);
            if !st.applied_map_steps.contains_key(&fkey) {
                let latest_fail = fail_scores.iter().max_by_key(|s| s.played_at).copied();
                let dan_opt = latest_fail
                    .and_then(|s| dan_map.get(&(m.beatmap_id, s.rate_pct)))
                    .or_else(|| dan_map.get(&(m.beatmap_id, m.target_rate_pct)));
                if let Some(d) = dan_opt {
                    let ln_ratio = bms_by_id
                        .get(&m.beatmap_id)
                        .map(|b| b.ln_ratio)
                        .unwrap_or(m.ln_percent / 100.0);
                    let weights = compute_msd_component_weights(&d.msd_json, ln_ratio);
                    if !weights.is_empty() {
                        let fail_ts = latest_fail.map(|s| s.played_at.max(now)).unwrap_or(now);
                        for (sk, w) in weights {
                            apply_skill_delta(st, &sk, FAIL_PENALTY_STEP * w, fail_ts);
                        }
                        st.applied_map_steps.insert(fkey, FAIL_PENALTY_STEP);
                        changed = true;
                    }
                }
            }
        }
        let Some(best_score) = scores
            .iter()
            .filter(|s| {
                s.beatmap_id == m.beatmap_id
                    && s.passed
                    && s.acc_305 > 0.0
                    && s.rate_pct >= m.target_rate_pct
                    && in_window(s.played_at)
                    && !crate::player_profiler::has_disqualifying_mod(&s.mods_json)
            })
            .max_by(|a, b| a.acc_305.total_cmp(&b.acc_305))
        else {
            continue;
        };
        let Some(d) = dan_map.get(&(m.beatmap_id, best_score.rate_pct)) else {
            continue;
        };
        let ln_ratio = bms_by_id.get(&m.beatmap_id).map(|b| b.ln_ratio).unwrap_or(m.ln_percent / 100.0);
        let weights = compute_msd_component_weights(&d.msd_json, ln_ratio);
        if weights.is_empty() {
            continue;
        }
        if m.role == "focus" {
            focus_accs.push(best_score.acc_305);
            focus_target_acc = m.target_acc;
            for (sk, w) in weights {
                *focus_weight_acc.entry(sk).or_insert(0.0) += w;
            }
        } else {
            let m1k = crate::player_profiler::compute_misses_per_1k(
                best_score.n320, best_score.n300, best_score.n200,
                best_score.n100, best_score.n50, best_score.n_miss,
            );
            let is_mash = m1k > 30.0 || replay_signals.mash_flag_by_beatmap.contains(&(m.beatmap_id, best_score.rate_pct));
            let is_stam = replay_signals.stamina_drop_by_beatmap.contains(&(m.beatmap_id, best_score.rate_pct));
            let key = format!("fs:{}:{}:{}", pending.created_date, m.beatmap_id, best_score.rate_pct);
            if apply_weighted_adaptive_result(st, key, &weights, best_score.acc_305 - m.target_acc, &m.role, is_mash, is_stam, best_score.played_at.max(now)) {
                changed = true;
            }
        }
    }
    if !focus_accs.is_empty() && !focus_weight_acc.is_empty() {
        let wsum: f64 = focus_weight_acc.values().sum();
        if wsum > 0.0 {
            let avg_weights: Vec<(String, f64)> = focus_weight_acc
                .into_iter()
                .map(|(k, v)| (k, v / wsum))
                .collect();
            let bkey = format!("fsblock:{}:{}", pending.created_date, pending.focus_skill);
            if apply_weighted_block_overload_step(st, bkey, &avg_weights, &focus_accs, focus_target_acc, now) {
                changed = true;
            }
        }
    }
    changed
}

fn load_fs_settlement_inputs(
    db: &Database,
    now: i64,
) -> (
    Vec<PlayerScoreRecord>,
    HashMap<i64, crate::db::BeatmapRecord>,
    HashMap<(i64, i32), DanEstimateRecord>,
    ReplayAdaptationSignals,
) {
    let scores = db.list_player_scores().unwrap_or_default();
    let bms_by_id: HashMap<i64, _> = db
        .list_beatmaps()
        .unwrap_or_default()
        .into_iter()
        .map(|b| (b.beatmap_id, b))
        .collect();
    let mut dan_map: HashMap<(i64, i32), DanEstimateRecord> = HashMap::new();
    if let Ok(all_d) = db.list_all_dan_estimates() {
        for r in all_d {
            dan_map.insert((r.beatmap_id, r.rate_pct), r);
        }
    }
    let replay_signals = load_replay_adaptation_signals(db, &bms_by_id, &dan_map, now.saturating_sub(30 * 86_400));
    (scores, bms_by_id, dan_map, replay_signals)
}

fn record_adaptive_from_fs(data_dir: &Path, db: &Database, plan: &FullSessionPlan) {
    let now = chrono::Utc::now().timestamp();
    let mut st = load_adaptive_migrated(data_dir, now).0;
    if st.fs_created_at <= 0 || st.fs_created_date != plan.created_date {
        return;
    }
    let pending = pending_from_fs(plan, st.fs_created_at, 0);
    let (scores, bms_by_id, dan_map, replay_signals) = load_fs_settlement_inputs(db, now);
    if apply_fs_settlement_to_state(&mut st, &pending, &scores, &bms_by_id, &dan_map, &replay_signals, now) {
        st.last_updated_at = now;
        save_adaptive(data_dir, &st);
    }
}

fn settle_fs_with_cutoff(data_dir: &Path, db: &Database, pending: &PendingFsSettlement) -> bool {
    let now = chrono::Utc::now().timestamp();
    let mut st = load_adaptive_migrated(data_dir, now).0;
    let (scores, bms_by_id, dan_map, replay_signals) = load_fs_settlement_inputs(db, now);
    let changed = apply_fs_settlement_to_state(&mut st, pending, &scores, &bms_by_id, &dan_map, &replay_signals, now);
    if changed {
        st.last_updated_at = now;
        save_adaptive(data_dir, &st);
    }
    changed
}

pub fn settle_pending_fs_after_sync(data_dir: &Path, db: &Database) -> bool {
    let now = chrono::Utc::now().timestamp();
    let mut st = load_adaptive_migrated(data_dir, now).0;
    if st.pending_fs_settlements.is_empty() {
        return false;
    }
    let pending_list = std::mem::take(&mut st.pending_fs_settlements);
    let (scores, bms_by_id, dan_map, replay_signals) = load_fs_settlement_inputs(db, now);
    let mut any_changed = false;
    for p in &pending_list {
        if apply_fs_settlement_to_state(&mut st, p, &scores, &bms_by_id, &dan_map, &replay_signals, now) {
            any_changed = true;
        }
    }
    st.last_updated_at = now;
    save_adaptive(data_dir, &st);
    any_changed
}

fn sync_adaptive_from_all_scores(data_dir: &Path, db: &Database) {
    let now = chrono::Utc::now().timestamp();
    let cutoff_30d = now.saturating_sub(30 * 86_400);
    let cutoff_prune = now.saturating_sub(45 * 86_400);
    let scores = db.list_player_scores().unwrap_or_default();
    if scores.is_empty() { return; }
    let mut bms_by_id = HashMap::new();
    for bm in db.list_beatmaps().unwrap_or_default() { bms_by_id.insert(bm.beatmap_id, bm); }
    let mut dan_map: HashMap<(i64, i32), DanEstimateRecord> = HashMap::new();
    if let Ok(all_d) = db.list_all_dan_estimates() {
        for r in all_d { dan_map.insert((r.beatmap_id, r.rate_pct), r); }
    }
    let osu_cache_dir = data_dir.join("osu_cache");
    let Some(real_ov) = crate::pp_push::compute_cached_dan_summary_with_cache(
        db, &scores, &bms_by_id, Some(&osu_cache_dir), &mut dan_map,
    ) else { return; };
    let rc_ref = real_ov.0.as_ref().map(|x| x.0);
    let ln_ref = real_ov.1.as_ref().map(|x| x.0);
    let replay_signals = load_replay_adaptation_signals(db, &bms_by_id, &dan_map, cutoff_30d);
    let (mut st, migrated) = load_adaptive_migrated(data_dir, now);
    let existed = adaptive_path(data_dir).exists();
    st.auto_score_ts.retain(|_, &mut ts| ts >= cutoff_prune);
    st.recent_fs_beatmapsets.retain(|_, &mut ts| ts >= now.saturating_sub(14 * 86_400));
    let mut changed = migrated;
    let mut recent: Vec<&PlayerScoreRecord> = scores
        .iter()
        .filter(|s| {
            s.score_id != 0 && s.passed && s.rate_pct >= 100 && s.played_at >= cutoff_30d
                && s.acc_305 >= 90.5 && !crate::player_profiler::has_disqualifying_mod(&s.mods_json)
        })
        .collect();
    recent.sort_by(|a, b| a.played_at.cmp(&b.played_at));
    for s in recent {
        let key = format!("auto:{}", s.score_id);
        if st.auto_score_ts.contains_key(&key) { continue; }
        let Some(bm) = bms_by_id.get(&s.beatmap_id) else { continue; };
        // Strictly require EXACT (beatmap_id, rate_pct) msd_json; skip maps missing exact rate.
        let Some(d) = dan_map.get(&(s.beatmap_id, s.rate_pct)) else { continue; };
        let weights = compute_msd_component_weights(&d.msd_json, bm.ln_ratio);
        if weights.is_empty() { continue; }
        let m1k = crate::player_profiler::compute_misses_per_1k(s.n320, s.n300, s.n200, s.n100, s.n50, s.n_miss);
        let is_mash = m1k > 30.0 || replay_signals.mash_flag_by_beatmap.contains(&(s.beatmap_id, s.rate_pct));
        let is_stamina_drop = replay_signals.stamina_drop_by_beatmap.contains(&(s.beatmap_id, s.rate_pct));
        for (sk, w) in weights {
            let is_ln_sk = sk == "ln";
            let Some(ref_dan) = (if is_ln_sk { ln_ref } else { rc_ref }) else { continue; };
            let dv = if is_ln_sk {
                d.ln_raw_dan.unwrap_or(d.raw_dan)
            } else {
                d.rice_raw_dan.unwrap_or(d.raw_dan)
            };
            if !dv.is_finite() || dv < ref_dan - 0.80 || dv > ref_dan + 1.50 { continue; }
            let acc_for_skill = s.acc_305;
            let Some(raw_nudge) = compute_adaptive_nudge_for_component(
                dv, ref_dan, acc_for_skill, is_ln_sk, if is_ln_sk { None } else { Some(sk.as_str()) },
            ) else { continue; };
            let mut nudge = apply_mashing_guard(raw_nudge, is_mash);
            if is_stamina_drop && !is_ln_sk && nudge < 0.0 {
                // Keep stamina exhaustion separate instead of unfairly pulling down JS/Tech.
                nudge *= 0.35;
            }
            let weighted_delta = nudge * w;
            if weighted_delta.abs() >= 0.002 {
                apply_skill_delta(&mut st, &sk, weighted_delta, s.played_at);
            }
        }
        st.auto_score_ts.insert(key, s.played_at);
        changed = true;
    }
    if changed || !existed {
        st.last_updated_at = now;
        save_adaptive(data_dir, &st);
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillDiagnosis {
    pub skill: String, pub label: String, pub comfort_sr: f64, pub comfort_dan: f64,
    pub dan_label: String, pub avg_acc: f64, pub total_plays: usize,
    pub recent_30_plays: usize, pub priority_score: f64, pub reason: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PracticeMapItem {
    pub beatmap_id: i64, pub beatmapset_id: i64, pub role: String, pub target_acc: f64,
    pub skill: String, pub dan_label: Option<String>, pub status: String, pub rosu_sr: f64,
    pub bpm: f64, pub ln_percent: f64, pub total_length: i64,
    pub in_lazer_library: bool, pub played: bool, pub manual_done: bool, pub meta: BeatmapCacheMeta,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PracticeSession {
    pub session_num: usize, pub focus_skill: String, pub focus_label: String, pub maps: Vec<PracticeMapItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PracticePlan {
    #[serde(default)]
    pub plan_version: u32,
    pub created_at: i64, pub global_comfort_sr: f64, pub rc_dan: f64, pub rc_dan_label: String,
    pub ln_dan: f64, pub ln_dan_label: String, pub global_avg_acc: f64,
    pub focus_override: Option<String>, pub priorities: Vec<SkillDiagnosis>,
    pub sessions: Vec<PracticeSession>, pub manual_done_ids: Vec<i64>,
    pub completed_count: usize, pub total_count: usize,
}

fn skill_pretty_label(sk: &str) -> &'static str {
    match sk {
        "stream" => "Stream / Speed", "js" => "Jumpstream (JS)", "hs" => "Handstream (HS)",
        "cj" => "Chordjack (CJ)", "speedjack" => "Speedjack", "tech" => "Tech",
        "ln" => "LN (Holdy)", _ => "Hybrid",
    }
}

fn dan_label_from_num(lvl: f64, is_ln: bool) -> String {
    format_unified_dan_num(lvl, is_ln)
}

fn map_style_token(raw: &str, ln_pct: f64) -> Option<&'static str> {
    let s = raw.trim().to_ascii_lowercase();
    if s == "ln" || s.contains("long") { return Some("ln"); }
    if s == "hybrid" { return if ln_pct >= 45.0 { Some("ln") } else { Some("hybrid") }; }
    if s == "sv" || s == "dump" { return Some("sv"); }
    if s.contains("speedjack") || s == "sj" { return Some("speedjack"); }
    if s.contains("chordjack") || s == "cj" { return Some("cj"); }
    if s.contains("handstream") || s == "hs" { return Some("hs"); }
    if s.contains("jumpstream") || s == "js" { return Some("js"); }
    if s.contains("tech") { return Some("tech"); }
    if s.contains("stream") || s.contains("speed") || s.contains("stamina") { return Some("stream"); }
    None
}

fn classify_skill(c: &CachedMapAnalysis, db_style: Option<&str>) -> String {
    if c.ln_percent >= 45.0 { return "ln".to_string(); }
    if let Some(tok) = db_style.and_then(|s| map_style_token(s, c.ln_percent)) {
        if tok != "ln" || c.ln_percent >= 35.0 {
            return tok.to_string();
        }
    }
    if let Some(tok) = map_style_token(&c.style_label, c.ln_percent) {
        return tok.to_string();
    }
    "hybrid".to_string()
}

fn classify_skill_with_dan(
    c: &CachedMapAnalysis,
    db_style: Option<&str>,
    dan_opt: Option<&DanEstimateRecord>,
) -> String {
    let base = classify_skill(c, db_style);
    if let Some(d) = dan_opt {
        let disp = crate::dan_engine::resolve_display_style(
            db_style.unwrap_or(&c.style_label),
            c.ln_percent / 100.0,
            Some(d),
            false,
        );
        return match disp.as_str() {
            "speed" | "stream" => "stream".to_string(),
            "jumpstream" | "js" => "js".to_string(),
            "handstream" | "hs" => "hs".to_string(),
            "chordjack" | "cj" => "cj".to_string(),
            "speedjack" | "tech" | "ln" | "sv" => disp,
            _ => {
                if let Some(ov) = crate::dan_engine::resolve_practice_style_override(&base, c.ln_percent, Some(d)) {
                    ov.to_string()
                } else {
                    base
                }
            }
        };
    }
    base
}

fn resolve_dan_entry(d: &DanEstimateRecord, ln_pct: f64) -> (f64, bool, String) {
    let is_ln = d.family == "ln" || (ln_pct >= 45.0 && d.ln_raw_dan.is_some());
    let (raw, disp) = if is_ln && d.family != "ln" {
        (d.ln_raw_dan.unwrap_or(d.raw_dan), d.ln_display_name.as_deref().unwrap_or(&d.display_name))
    } else { (d.raw_dan, d.display_name.as_str()) };
    (raw, is_ln, pretty_dan_name(disp, is_ln))
}

fn percentile(vals: &mut [f64], p: f64) -> f64 {
    if vals.is_empty() { return 0.0; }
    vals.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    vals[((((vals.len() - 1) as f64) * p).round() as usize).min(vals.len() - 1)]
}

fn cache_to_meta(c: &CachedMapAnalysis) -> BeatmapCacheMeta {
    BeatmapCacheMeta {
        title: c.title.clone(), artist: c.artist.clone(), version: c.version.clone(), creator: c.creator.clone(),
        genre_name: c.genre_name.clone(), language_name: c.language_name.clone(), tags: c.tags.clone(),
        favourite_count: c.favourite_count, play_count: c.play_count,
        chordjack_score: c.chordjack_score, speedjack_score: c.speedjack_score, density_profile: c.density_profile.clone(),
    }
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
pub fn build_practice_plan_from_data(
    scores: &[PlayerScoreRecord], metrics_map: &HashMap<(i64, i32), BeatmapRateMetricsRecord>,
    dan_map: &HashMap<(i64, i32), DanEstimateRecord>, all_meta: &[CachedMapAnalysis],
    style_by_id: &HashMap<i64, String>, lazer_ids: &HashSet<i64>,
    vibro_or_gimmick_ids: &HashSet<i64>, focus_override: Option<String>, now_utc: i64,
) -> PracticePlan {
    build_practice_plan_with_adaptive(
        scores, metrics_map, dan_map, all_meta, style_by_id, lazer_ids,
        vibro_or_gimmick_ids, focus_override, now_utc, None, None,
    )
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn build_practice_plan_with_adaptive(
    scores: &[PlayerScoreRecord], metrics_map: &HashMap<(i64, i32), BeatmapRateMetricsRecord>,
    dan_map: &HashMap<(i64, i32), DanEstimateRecord>, all_meta: &[CachedMapAnalysis],
    style_by_id: &HashMap<i64, String>, lazer_ids: &HashSet<i64>,
    vibro_or_gimmick_ids: &HashSet<i64>, focus_override: Option<String>, now_utc: i64,
    adaptive_opt: Option<&AdaptiveState>,
    real_dan_override: Option<(Option<(f64, String)>, Option<(f64, String)>)>,
) -> PracticePlan {
    build_practice_plan_with_maps(
        scores, metrics_map, dan_map, all_meta, style_by_id, lazer_ids,
        vibro_or_gimmick_ids, focus_override, now_utc, adaptive_opt, real_dan_override,
        None, None,
    ).0
}

#[allow(clippy::too_many_arguments)]
fn build_practice_plan_with_maps(
    scores: &[PlayerScoreRecord], metrics_map: &HashMap<(i64, i32), BeatmapRateMetricsRecord>,
    dan_map: &HashMap<(i64, i32), DanEstimateRecord>, all_meta: &[CachedMapAnalysis],
    style_by_id: &HashMap<i64, String>, lazer_ids: &HashSet<i64>,
    vibro_or_gimmick_ids: &HashSet<i64>, focus_override: Option<String>, now_utc: i64,
    adaptive_opt: Option<&AdaptiveState>,
    real_dan_override: Option<(Option<(f64, String)>, Option<(f64, String)>)>,
    replay_signals_opt: Option<&ReplayAdaptationSignals>,
    stamina_trap_ids_opt: Option<&HashSet<i64>>,
) -> (PracticePlan, HashMap<String, f64>, HashMap<String, f64>) {
    build_practice_plan_with_maps_inner(
        scores, metrics_map, dan_map, all_meta, style_by_id, lazer_ids,
        vibro_or_gimmick_ids, focus_override, now_utc, adaptive_opt,
        real_dan_override, replay_signals_opt, stamina_trap_ids_opt, None,
    )
}

fn resolve_exact_score_dan(
    dan_map: &HashMap<(i64, i32), DanEstimateRecord>,
    dan_extra: &mut HashMap<(i64, i32), DanEstimateRecord>,
    lazy_ctx: Option<(&Database, Option<&Path>, &HashMap<i64, String>)>,
    budget: &mut usize,
    beatmap_id: i64,
    rate_pct: i32,
) -> Option<DanEstimateRecord> {
    if let Some(d) = dan_map.get(&(beatmap_id, rate_pct)) {
        return Some(d.clone());
    }
    if let Some(d) = dan_extra.get(&(beatmap_id, rate_pct)) {
        return Some(d.clone());
    }
    let (db, osu_cache_dir, osu_paths) = lazy_ctx?;
    if *budget == 0 {
        return None;
    }
    let osu_path = osu_paths.get(&beatmap_id).map(|s| s.as_str()).unwrap_or("");
    crate::dan_engine::get_or_compute_dan(
        db,
        beatmap_id,
        osu_path,
        osu_cache_dir,
        rate_pct,
        None,
        dan_extra,
        budget,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_practice_plan_with_maps_inner(
    scores: &[PlayerScoreRecord], metrics_map: &HashMap<(i64, i32), BeatmapRateMetricsRecord>,
    dan_map: &HashMap<(i64, i32), DanEstimateRecord>, all_meta: &[CachedMapAnalysis],
    style_by_id: &HashMap<i64, String>, lazer_ids: &HashSet<i64>,
    vibro_or_gimmick_ids: &HashSet<i64>, focus_override: Option<String>, now_utc: i64,
    adaptive_opt: Option<&AdaptiveState>,
    real_dan_override: Option<(Option<(f64, String)>, Option<(f64, String)>)>,
    replay_signals_opt: Option<&ReplayAdaptationSignals>,
    stamina_trap_ids_opt: Option<&HashSet<i64>>,
    dismissed_ids_opt: Option<&HashSet<i64>>,
) -> (PracticePlan, HashMap<String, f64>, HashMap<String, f64>) {
    build_practice_plan_with_maps_full(
        scores, metrics_map, dan_map, all_meta, style_by_id, lazer_ids,
        vibro_or_gimmick_ids, focus_override, now_utc, adaptive_opt,
        real_dan_override, replay_signals_opt, stamina_trap_ids_opt,
        dismissed_ids_opt, None, None,
    )
}

#[allow(clippy::too_many_arguments)]
fn build_practice_plan_with_maps_full(
    scores: &[PlayerScoreRecord], metrics_map: &HashMap<(i64, i32), BeatmapRateMetricsRecord>,
    dan_map: &HashMap<(i64, i32), DanEstimateRecord>, all_meta: &[CachedMapAnalysis],
    style_by_id: &HashMap<i64, String>, lazer_ids: &HashSet<i64>,
    vibro_or_gimmick_ids: &HashSet<i64>, focus_override: Option<String>, now_utc: i64,
    adaptive_opt: Option<&AdaptiveState>,
    real_dan_override: Option<(Option<(f64, String)>, Option<(f64, String)>)>,
    replay_signals_opt: Option<&ReplayAdaptationSignals>,
    stamina_trap_ids_opt: Option<&HashSet<i64>>,
    dismissed_ids_opt: Option<&HashSet<i64>>,
    lazy_dan_ctx: Option<(&Database, Option<&Path>, &HashMap<i64, String>)>,
    last_saved_dans: Option<(f64, f64)>,
) -> (PracticePlan, HashMap<String, f64>, HashMap<String, f64>) {
    let mut meta_by_id: HashMap<i64, &CachedMapAnalysis> = HashMap::with_capacity(all_meta.len());
    let mut sr100_by_id: HashMap<i64, f64> = HashMap::with_capacity(all_meta.len());
    for c in all_meta { meta_by_id.insert(c.beatmap_id, c); }
    for ((bmid, rate), m) in metrics_map { if *rate == 100 && m.rosu_sr > 0.0 { sr100_by_id.insert(*bmid, m.rosu_sr); } }
    let top100: Vec<PlayerScoreRecord> = scores
        .iter()
        .filter(|s| s.is_top100 && !crate::player_profiler::has_disqualifying_mod(&s.mods_json))
        .cloned()
        .collect();
    let global_raw = compute_global_comfort(&top100, metrics_map);
    let mut passed_sorted: Vec<&PlayerScoreRecord> = scores
        .iter()
        .filter(|s| s.passed && !crate::player_profiler::has_disqualifying_mod(&s.mods_json))
        .collect();
    passed_sorted.sort_by(|a, b| b.played_at.cmp(&a.played_at).then(b.score_id.cmp(&a.score_id)));

    let mut raw_all_srs: Vec<f64> = passed_sorted
        .iter()
        .filter_map(|s| {
            let c = meta_by_id.get(&s.beatmap_id)?;
            let sr = metrics_map.get(&(s.beatmap_id, s.rate_pct)).or_else(|| metrics_map.get(&(s.beatmap_id, 100))).map(|m| m.rosu_sr).filter(|v| *v > 0.0).unwrap_or(c.star_rating);
            if sr > 0.0 { Some(sr) } else { None }
        })
        .collect();
    let global_comfort_sr = if global_raw > 0.0 { global_raw } else if !raw_all_srs.is_empty() { percentile(&mut raw_all_srs, 0.55) } else { 2.5 };
    let warmup_floor_sr = if global_raw > 0.0 { global_raw * 0.80 } else { 0.0 };
    let cutoff_30d = now_utc.saturating_sub(30 * 86_400);

    let (mut rc_dans, mut ln_dans) = (Vec::new(), Vec::new());
    let (mut recent_rc_dans, mut recent_ln_dans) = (Vec::new(), Vec::new());
    let (mut acc_sum, mut acc_cnt) = (0.0, 0usize);
    let (mut rc_acc_sum, mut rc_acc_cnt) = (0.0, 0usize);
    let (mut ln_acc_sum, mut ln_acc_cnt) = (0.0, 0usize);
    let mut sk_srs: HashMap<String, Vec<f64>> = HashMap::new();
    let mut sk_dans: HashMap<String, HashMap<i64, f64>> = HashMap::new();
    let mut sk_acc: HashMap<String, (f64, usize)> = HashMap::new();
    let mut sk_recent_acc: HashMap<String, (f64, usize)> = HashMap::new();
    let (mut sk_recent30, mut sk_recent_30d, mut sk_top100): (HashMap<String, usize>, HashMap<String, usize>, HashMap<String, usize>) = (HashMap::new(), HashMap::new(), HashMap::new());
    let played_ids: HashSet<i64> = scores.iter().map(|s| s.beatmap_id).collect();

    let mut score_mash_sev: HashMap<String, f64> = HashMap::new();
    let mut dan_extra: HashMap<(i64, i32), DanEstimateRecord> = HashMap::new();
    let mut lazy_dan_budget = 20usize;
    let mut skipped_no_exact_dan = 0usize;
    for (idx, s) in passed_sorted.iter().enumerate() {
        let Some(c) = meta_by_id.get(&s.beatmap_id) else { continue };
        let sr = metrics_map.get(&(s.beatmap_id, s.rate_pct)).or_else(|| metrics_map.get(&(s.beatmap_id, 100))).map(|m| m.rosu_sr).filter(|v| *v > 0.0).unwrap_or(c.star_rating);
        if sr <= 0.0 { continue; }
        if crate::player_profiler::has_disqualifying_mod(&s.mods_json) { continue; }
        if !s.is_top100 && warmup_floor_sr > 0.0 && sr < warmup_floor_sr { continue; }
        let sk = classify_skill_with_dan(c, style_by_id.get(&s.beatmap_id).map(|x| x.as_str()), dan_map.get(&(s.beatmap_id, s.rate_pct)).or_else(|| dan_map.get(&(s.beatmap_id, 100))));
        if s.acc_305 > 0.0 {
            acc_sum += s.acc_305; acc_cnt += 1;
            if sk == "ln" { ln_acc_sum += s.acc_305; ln_acc_cnt += 1; } else { rc_acc_sum += s.acc_305; rc_acc_cnt += 1; }
        }
        sk_srs.entry(sk.clone()).or_default().push(sr);
        if s.acc_305 > 0.0 {
            let e = sk_acc.entry(sk.clone()).or_insert((0.0, 0));
            e.0 += s.acc_305; e.1 += 1;
            if s.played_at >= cutoff_30d {
                *sk_recent_30d.entry(sk.clone()).or_insert(0) += 1;
                let er = sk_recent_acc.entry(sk.clone()).or_insert((0.0, 0));
                er.0 += s.acc_305; er.1 += 1;
                let m1k = crate::player_profiler::compute_misses_per_1k(s.n320, s.n300, s.n200, s.n100, s.n50, s.n_miss);
                if m1k > 30.0 {
                    if let Some(d_exact) = dan_map.get(&(s.beatmap_id, s.rate_pct)) {
                        for (msk, mw) in compute_msd_component_weights(&d_exact.msd_json, c.ln_percent / 100.0) {
                            *score_mash_sev.entry(msk).or_insert(0.0) += 0.5 * mw;
                        }
                    }
                }
            }
        }
        if idx < 30 { *sk_recent30.entry(sk.clone()).or_insert(0) += 1; }
        if s.is_top100 { *sk_top100.entry(sk.clone()).or_insert(0) += 1; }
        if !vibro_or_gimmick_ids.contains(&s.beatmap_id) && sk != "sv" {
            if let Some(d) = resolve_exact_score_dan(
                dan_map,
                &mut dan_extra,
                lazy_dan_ctx,
                &mut lazy_dan_budget,
                s.beatmap_id,
                s.rate_pct,
            ) {
                let (dv, is_ln, _) = resolve_dan_entry(&d, c.ln_percent);
                if dv > 0.0 {
                    let acc_for_dan = s.acc_305;
                    let cred_opt = if acc_for_dan > 0.0 {
                        crate::pp_push::credit_dan_pass_for_tile(dv, acc_for_dan, is_ln, if is_ln { None } else { Some(sk.as_str()) })
                    } else { Some(dv) };
                    if let Some(cred) = cred_opt {
                        sk_dans.entry(sk.clone()).or_default().entry(s.beatmap_id).and_modify(|v| *v = v.max(cred)).or_insert(cred);
                        if is_ln { ln_dans.push(cred); } else { rc_dans.push(cred); }
                        if s.played_at >= cutoff_30d {
                            if is_ln { if sr >= global_comfort_sr * 0.70 { recent_ln_dans.push(cred); } }
                            else if sr >= global_comfort_sr * 0.80 { recent_rc_dans.push(cred); }
                        }
                    }
                }
            } else {
                skipped_no_exact_dan += 1;
            }
        }
    }
    if skipped_no_exact_dan > 0 {
        eprintln!("[Trening] Pominieto {skipped_no_exact_dan} wynikow bez dokladnego Dan (rate_pct) w cache.");
    }
    let base_rc_dan = if rc_dans.len() >= 5 {
        percentile(&mut rc_dans, 0.80)
    } else if !rc_dans.is_empty() {
        percentile(&mut rc_dans, 0.70)
    } else if let Some((saved_rc, _)) = last_saved_dans.filter(|(rc, _)| *rc > 0.0) {
        eprintln!("[Trening] Brak probek RC z dokladnym Dan - uzyto ostatniego zapisanego rc_dan={saved_rc:.2}.");
        saved_rc
    } else {
        let est = (global_comfort_sr * 1.4).clamp(1.5, 14.0);
        eprintln!("[Trening] Brak probek RC i zapisanego rc_dan - uzyto szacunku z SR={est:.2}.");
        est
    };
    let rc_dan = if recent_rc_dans.len() >= 4 {
        let rec_p75 = percentile(&mut recent_rc_dans, 0.75);
        if rec_p75 > base_rc_dan {
            (base_rc_dan * 0.55 + rec_p75 * 0.45).min(base_rc_dan + 0.90)
        } else if rec_p75 < base_rc_dan - 0.30 {
            (base_rc_dan * 0.75 + rec_p75 * 0.25).max(base_rc_dan - 0.50)
        } else {
            base_rc_dan
        }
    } else {
        base_rc_dan
    };
    let base_ln_dan = if ln_dans.len() >= 5 {
        percentile(&mut ln_dans, 0.75)
    } else if !ln_dans.is_empty() {
        percentile(&mut ln_dans, 0.65)
    } else if let Some((_, saved_ln)) = last_saved_dans.filter(|(_, ln)| *ln > 0.0) {
        eprintln!("[Trening] Brak probek LN z dokladnym Dan - uzyto ostatniego zapisanego ln_dan={saved_ln:.2}.");
        saved_ln
    } else {
        let est = (rc_dan - 1.5).max(1.5);
        eprintln!("[Trening] Brak probek LN i zapisanego ln_dan - uzyto szacunku z rc_dan={est:.2}.");
        est
    };
    let ln_dan = if recent_ln_dans.len() >= 3 {
        let rec_p75 = percentile(&mut recent_ln_dans, 0.75);
        if rec_p75 > base_ln_dan {
            (base_ln_dan * 0.55 + rec_p75 * 0.45).min(base_ln_dan + 0.90)
        } else if rec_p75 < base_ln_dan - 0.30 {
            (base_ln_dan * 0.75 + rec_p75 * 0.25).max(base_ln_dan - 0.50)
        } else {
            base_ln_dan
        }
    } else {
        base_ln_dan
    };
        let (rc_dan, rc_dan_label) = match real_dan_override.as_ref().and_then(|o| o.0.as_ref()) {
        Some((v, lbl)) => (*v, lbl.clone()),
        None => (rc_dan, dan_label_from_num(rc_dan, false)),
    };
    let (ln_dan, ln_dan_label) = match real_dan_override.as_ref().and_then(|o| o.1.as_ref()) {
        Some((v, lbl)) => (*v, lbl.clone()),
        None => (ln_dan, dan_label_from_num(ln_dan, true)),
    };
    let global_avg_acc = if acc_cnt > 0 { acc_sum / acc_cnt as f64 } else { 95.5 };
    let rc_avg_acc = if rc_acc_cnt > 0 { rc_acc_sum / rc_acc_cnt as f64 } else { global_avg_acc };
    let ln_avg_acc = if ln_acc_cnt > 0 { ln_acc_sum / ln_acc_cnt as f64 } else { global_avg_acc };

    // Build clean candidate pool first using REAL beatmaps.dominant_style
    struct Cand<'a> { meta: &'a CachedMapAnalysis, sr: f64, dan_raw: Option<f64>, dan_label: Option<String>, is_ln_dan: bool, skill: String, played: bool, in_lazer: bool, quality: f64 }
    let mut cands: Vec<Cand<'_>> = Vec::with_capacity(all_meta.len() / 2);
    let mut skill_pool_counts: HashMap<String, usize> = HashMap::new();
    for c in all_meta {
        if c.title.trim().is_empty() || vibro_or_gimmick_ids.contains(&c.beatmap_id) || c.title.to_ascii_lowercase().contains("vibro") || c.version.to_ascii_lowercase().contains("vibro") { continue; }
        if dismissed_ids_opt.is_some_and(|d| d.contains(&c.beatmap_id)) { continue; }
        let st = c.status.to_ascii_lowercase();
        if !matches!(st.as_str(), "ranked" | "approved" | "loved" | "1" | "2" | "4") || c.total_length < 65 || c.total_length > 290 || c.bpm > 275.0 { continue; }
        let skill = classify_skill_with_dan(c, style_by_id.get(&c.beatmap_id).map(|x| x.as_str()), dan_map.get(&(c.beatmap_id, 100)));
        if skill == "sv" { continue; }
        let sr = sr100_by_id.get(&c.beatmap_id).copied().unwrap_or(c.star_rating);
        if sr <= 0.5 { continue; }
        *skill_pool_counts.entry(skill.clone()).or_insert(0) += 1;
        let dan_info = dan_map.get(&(c.beatmap_id, 100)).map(|d| resolve_dan_entry(d, c.ln_percent));
        let (dan_raw, is_ln_dan, dan_label) = match dan_info { Some((v, lnf, lbl)) => (Some(v), lnf, Some(lbl)), None => (None, skill == "ln", None) };
        let (played, in_lazer) = (played_ids.contains(&c.beatmap_id), lazer_ids.contains(&c.beatmap_id));
        let quality = ((c.play_count.max(1) as f64).log10() * 2.2).min(14.0) + if played { -28.0 } else { 14.0 } + if in_lazer { 6.0 } else { 0.0 } + if dan_raw.is_some() { 8.0 } else { 0.0 };
        cands.push(Cand { meta: c, sr, dan_raw, dan_label, is_ln_dan, skill, played, in_lazer, quality });
    }

    let stamina_weakness = replay_signals_opt.map(|s| s.stamina_weakness).unwrap_or(0.0);
    let stamina_norm_delta = replay_signals_opt.map(|s| s.stamina_norm_median_delta_acc).unwrap_or(0.0);
    let stamina_show_tag = replay_signals_opt
        .is_some_and(|s| s.stamina_eligible_count >= 5 && s.stamina_weakness >= 0.25 && s.stamina_norm_median_delta_acc <= -0.6);
    let mut diagnoses: Vec<SkillDiagnosis> = Vec::new();
    for sk in TRAINABLE_SKILLS {
        let is_ln = sk == "ln";
        let ref_dan = if is_ln { ln_dan } else { rc_dan };
        let mut srs = sk_srs.get(sk).cloned().unwrap_or_default();
        let mut dans: Vec<f64> = sk_dans.get(sk).map(|m| m.values().copied().collect()).unwrap_or_default();
        let (total_plays, recent_30_plays, recent_30d_plays, top100_plays) = (srs.len(), sk_recent30.get(sk).copied().unwrap_or(0), sk_recent_30d.get(sk).copied().unwrap_or(0), sk_top100.get(sk).copied().unwrap_or(0));
        let fam_avg_acc = if is_ln { ln_avg_acc } else { rc_avg_acc };
        let adapt_off = adaptive_opt.map(|st| decayed_skill_offset(st, sk, now_utc)).unwrap_or(0.0);
        // LN uses a separate neutral band (~95%) so normal LN acc isn't punished like weak RC.
        let rec_ref_acc = if is_ln { fam_avg_acc.clamp(94.2, 96.5) } else { fam_avg_acc.clamp(95.0, 98.0) };
        let rec_acc_nudge = sk_recent_acc.get(sk).filter(|(_, n)| *n >= 3).map(|(s, n)| ((s / *n as f64 - rec_ref_acc) * 0.08).clamp(-0.18, 0.22)).unwrap_or(0.0);
        let ln_rel_nudge = if is_ln { replay_signals_opt.map(|s| s.ln_release_dan_nudge).unwrap_or(0.0) } else { 0.0 };
        let ln_rel_issue = if is_ln { replay_signals_opt.map(|s| s.ln_release_issue).unwrap_or(0.0) } else { 0.0 };
        let pat_nudge = replay_signals_opt.and_then(|s| s.pattern_dan_nudge.get(sk).copied()).unwrap_or(0.0);
        let mut total_adapt = clamp_adapt(adapt_off + rec_acc_nudge + ln_rel_nudge + pat_nudge);
        if is_ln && ln_rel_issue >= 0.4 {
            total_adapt = total_adapt.min(0.0);
        }
        let base_comfort_sr = if total_plays >= 3 { percentile(&mut srs, 0.72) } else if total_plays > 0 { 0.5 * percentile(&mut srs, 0.72) + 0.5 * (global_comfort_sr - 0.25) } else { (global_comfort_sr - 0.25).max(1.5) };
        let comfort_sr = (base_comfort_sr + total_adapt * 0.42).max(1.2);
        let raw_dan_est = if !dans.is_empty() {
            dans.sort_by(|a, b| b.total_cmp(a));
            let take_n = dans.len().min(5);
            let top_avg = dans[..take_n].iter().sum::<f64>() / take_n as f64;
            if dans.len() >= 3 { top_avg } else { 0.55 * top_avg + 0.45 * (ref_dan - 0.25) }
        } else { ref_dan.max(1.5) };
        let base_comfort_dan = if dans.len() < 4 { raw_dan_est.clamp((ref_dan - 0.65).max(1.5), ref_dan + 1.10) } else { raw_dan_est.clamp((ref_dan - 1.20).max(1.5), ref_dan + 1.25) };
        let comfort_dan = (base_comfort_dan + total_adapt).clamp(1.0, 20.0);
        let avg_acc = sk_acc.get(sk).filter(|(_, n)| *n > 0).map(|(s, n)| s / *n as f64).unwrap_or(fam_avg_acc);
        let effective_exposure = top100_plays.max(recent_30_plays).max(recent_30d_plays);
        // Priority uses honest base_comfort_dan so artificial offsets never hide real skill gaps.
        let dan_gap = if total_plays == 0 { 0.0 } else { (ref_dan - base_comfort_dan).clamp(-1.0, 2.0) };
        let acc_gap = if total_plays == 0 { 0.0 } else { (fam_avg_acc - avg_acc).clamp(-3.0, 6.0) };
        let neglect = if total_plays == 0 { 4.5 } else if effective_exposure <= 2 { 6.0 } else if recent_30_plays == 0 && recent_30d_plays == 0 && top100_plays < 8 { 3.5 } else { 0.0 };
        let mash_boost = (replay_signals_opt.and_then(|s| s.mash_priority_boost.get(sk).copied()).unwrap_or(0.0)
            + score_mash_sev.get(sk).copied().unwrap_or(0.0) * 4.0)
            .clamp(0.0, 18.0);
        let pat_boost = replay_signals_opt.and_then(|s| s.pattern_priority_boost.get(sk).copied()).unwrap_or(0.0);
        let ln_rel_boost = if is_ln { replay_signals_opt.map(|s| s.ln_release_priority_boost).unwrap_or(0.0) } else { 0.0 };
        let priority_score = dan_gap * 24.0 + acc_gap * 7.0 + neglect + mash_boost + pat_boost + ln_rel_boost;
        let (dan_lbl, ref_lbl) = (dan_label_from_num(comfort_dan, is_ln), dan_label_from_num(ref_dan, is_ln));
        let reason = if total_plays == 0 {
            format!("Brak ocenionych gier w tym stylu \u{2013} warto czasem sprawdzi\u{0107} (ok. {dan_lbl}), ale priorytet maj\u{0105} zmierzone luki.")
        } else if is_ln && ln_rel_issue >= 0.35 {
            format!("S\u{0142}absze puszczanie LN ({dan_lbl}, {avg_acc:.1}% acc) \u{2013} priorytet na kontrol\u{0119} release.")
        } else if mash_boost >= 6.0 {
            let hard_g = replay_signals_opt.and_then(|s| s.mashing_hard_by_skill.get(sk).copied()).unwrap_or(0);
            let pan_w = replay_signals_opt.and_then(|s| s.panic_windows_by_skill.get(sk).copied()).unwrap_or(0);
            if hard_g > 0 || pan_w > 0 {
                format!("Kontrola: {hard_g} gier \u{2265}0.85%, {pan_w} okien paniki ({dan_lbl}, {avg_acc:.1}% acc) \u{2013} l\u{017c}ejszy cel i czysto\u{015b}\u{0107}.")
            } else {
                format!("Kontrola / stabilno\u{015b}\u{0107} ({dan_lbl}, {avg_acc:.1}% acc) \u{2013} l\u{017c}ejszy cel i czysto\u{015b}\u{0107}.")
            }
        } else if dan_gap >= 0.30 {
            format!("Luka Dan: tu masz ok. {dan_lbl} vs Tw\u{00f3}j poziom {ref_lbl}.")
        } else if acc_gap >= 0.45 && total_plays >= 2 {
            let fam_tag = if is_ln { "LN" } else { "RC" };
            format!("Ni\u{017c}sza celno\u{015b}\u{0107} ({avg_acc:.1}% vs \u{015b}r. {fam_tag} {fam_avg_acc:.1}%) \u{2013} warto doszlifowa\u{0107}.")
        } else if effective_exposure <= 3 {
            format!("Ma\u{0142}o ograne ({top100_plays} Top 100, {recent_30_plays} ost. 30 gier, {recent_30d_plays} ost. 30 dni) \u{2013} dobra okazja podbi\u{0107} poziom.")
        } else if adapt_off <= -0.15 {
            format!("Mocny styl ({dan_lbl}, {avg_acc:.1}% acc) \u{2013} stabilizacja poziomu.")
        } else {
            format!("Mocny styl ({dan_lbl}, {avg_acc:.1}% acc) \u{2013} dalsze podnoszenie sufitu.")
        };
        let mut tags: Vec<String> = Vec::new();
        if adapt_off >= 0.03 {
            tags.push(format!("Adaptacja: +{adapt_off:.2} Dan"));
        } else if adapt_off <= -0.03 {
            tags.push(format!("Adaptacja: {adapt_off:.2} Dan"));
        }
        if rec_acc_nudge >= 0.03 {
            tags.push(format!("Forma 30d: +{rec_acc_nudge:.2} Dan"));
        } else if rec_acc_nudge <= -0.03 {
            tags.push(format!("Forma 30d: {rec_acc_nudge:.2} Dan"));
        }
        if mash_boost >= 2.0 {
            tags.push(format!("Kontrola: +{mash_boost:.0} prio"));
        }
        if pat_boost >= 1.5 {
            if let Some(rate) = replay_signals_opt.and_then(|s| s.pattern_bursts_per_100.get(sk).copied()) {
                tags.push(format!("Bursty: {rate:.1}/100 ok. (+{pat_boost:.0} prio)"));
            } else {
                tags.push(format!("Bursty miss\u{00f3}w: +{pat_boost:.0} prio"));
            }
        }
        if is_ln && ln_rel_boost >= 2.0 {
            tags.push(format!("LN release: +{ln_rel_boost:.0} prio"));
        }
        if !is_ln && stamina_show_tag && matches!(sk, "stream" | "js" | "hs") {
            tags.push(format!(
                "Spadek staminy w {:.0}% r\u{00f3}wnych map ({:.1}% acc)",
                stamina_weakness * 100.0,
                stamina_norm_delta
            ));
        }
        let reason = if tags.is_empty() { reason } else { format!("{reason} [{}]", tags.join(", ")) };
        diagnoses.push(SkillDiagnosis { skill: sk.to_string(), label: skill_pretty_label(sk).to_string(), comfort_sr: comfort_sr.max(1.2), comfort_dan, dan_label: dan_lbl, avg_acc, total_plays, recent_30_plays, priority_score, reason });
    }
    diagnoses.sort_by(|a, b| b.priority_score.partial_cmp(&a.priority_score).unwrap_or(std::cmp::Ordering::Equal));

    // Check playable chart pool inside the actual target Dan/SR range before assigning skills
    let warmup_target = (rc_dan - 1.25).max(1.5);
    let count_in_range = |d: &SkillDiagnosis| -> usize {
        let want_ln = d.skill == "ln";
        let focus_d = if want_ln { d.comfort_dan } else { d.comfort_dan.max(warmup_target + 0.45) };
        let chal_d = focus_d + 0.70;
        let lo_d = (focus_d - 1.35).max(1.0);
        let hi_d = chal_d + 1.45;
        let mut sets: HashSet<i64> = HashSet::new();
        for cand in &cands {
            if cand.skill != d.skill { continue; }
            if !want_ln && cand.meta.ln_percent > 35.0 { continue; }
            if let Some(dv) = cand.dan_raw {
                if want_ln && !cand.is_ln_dan && cand.meta.ln_percent < 45.0 { continue; }
                if !want_ln && cand.is_ln_dan && cand.meta.ln_percent >= 45.0 { continue; }
                if dv < lo_d || dv > hi_d { continue; }
            } else if cand.sr < d.comfort_sr - 1.60 || cand.sr > d.comfort_sr + 2.05 {
                continue;
            }
            let key = if cand.meta.beatmapset_id > 0 { cand.meta.beatmapset_id } else { -cand.meta.beatmap_id };
            sets.insert(key);
        }
        sets.len()
    };
    let mut in_range_counts: HashMap<String, usize> = HashMap::new();
    for d in &diagnoses {
        in_range_counts.insert(d.skill.clone(), count_in_range(d));
    }
    let auto_diags_3: Vec<SkillDiagnosis> = diagnoses
        .iter()
        .filter(|d| in_range_counts.get(&d.skill).copied().unwrap_or(0) >= 3 && skill_pool_counts.get(&d.skill).copied().unwrap_or(0) >= 3)
        .cloned()
        .collect();
    let auto_diags_1: Vec<SkillDiagnosis> = diagnoses
        .iter()
        .filter(|d| in_range_counts.get(&d.skill).copied().unwrap_or(0) >= 1)
        .cloned()
        .collect();
    let ranked_diags = if auto_diags_3.len() >= 3 { auto_diags_3 } else if auto_diags_1.len() >= 3 { auto_diags_1 } else { diagnoses.clone() };

    let clean_override = focus_override.as_deref().map(|s| s.trim().to_ascii_lowercase()).filter(|s| TRAINABLE_SKILLS.contains(&s.as_str()));
    let session_skills: Vec<String> = if let Some(ref ov) = clean_override {
        vec![ov.clone(); 5]
    } else {
        let p0 = ranked_diags[0].skill.clone();
        let p1 = ranked_diags.get(1).map(|d| d.skill.clone()).unwrap_or_else(|| p0.clone());
        let p2 = ranked_diags.get(2).map(|d| d.skill.clone()).unwrap_or_else(|| p0.clone());
        let p3 = ranked_diags.get(3).map(|d| d.skill.clone()).unwrap_or_else(|| p1.clone());
        let s4 = if in_range_counts.get(&p0).copied().unwrap_or(0) >= 6 {
            p0.clone()
        } else if in_range_counts.get(&p1).copied().unwrap_or(0) >= 6 {
            p1.clone()
        } else if let Some(p4) = ranked_diags.get(4) {
            p4.skill.clone()
        } else {
            ranked_diags
                .iter()
                .max_by_key(|d| in_range_counts.get(&d.skill).copied().unwrap_or(0))
                .map(|d| d.skill.clone())
                .unwrap_or_else(|| p0.clone())
        };
        vec![p0, p1, p2, s4, p3]
    };

    let mut used_sets: HashSet<i64> = HashSet::new();
    let mut used_warmup_skills: HashMap<String, usize> = HashMap::new();
    let pick_one = |target_dan: f64, dan_lo: f64, dan_hi: f64, fallback_sr: f64, req_skill: Option<&str>, want_ln: bool, used: &mut HashSet<i64>, warmup_sk: &HashMap<String, usize>, pool: &[Cand<'_>], role: &str, target_acc: f64| -> Option<PracticeMapItem> {
        let is_warmup = role == "warmup";
        for widen in [0.0_f64, 0.45, 0.90, 1.35] {
            let mut best: Option<(f64, &Cand<'_>)> = None;
            for cand in pool {
                if cand.meta.beatmapset_id > 0 && used.contains(&cand.meta.beatmapset_id) { continue; }
                let mut variety_pen = 0.0_f64;
                if is_warmup {
                    if cand.meta.total_length > (if widen < 0.8 { 165 } else { 195 }) { continue; }
                    if cand.meta.ln_percent > (if widen < 0.8 { 12.0 } else { 18.0 }) { continue; }
                    let sk_used = warmup_sk.get(&cand.skill).copied().unwrap_or(0);
                    if widen < 0.4 && sk_used >= 1 { continue; }
                    variety_pen = sk_used as f64 * 45.0;
                } else if let Some(sk) = req_skill {
                    if cand.skill != sk { continue; }
                    if !want_ln && cand.meta.ln_percent > (if widen < 0.8 { 28.0 } else { 35.0 }) { continue; }
                } else if !want_ln && cand.meta.ln_percent > 35.0 {
                    continue;
                }
                let dist_pen = if let Some(dv) = cand.dan_raw {
                    if want_ln && !cand.is_ln_dan && cand.meta.ln_percent < 45.0 { continue; }
                    if !want_ln && cand.is_ln_dan && cand.meta.ln_percent >= 45.0 { continue; }
                    if dv < dan_lo - widen || dv > dan_hi + widen { continue; }
                    (dv - target_dan).abs() * 22.0
                } else {
                    if cand.sr < fallback_sr - 0.7 - widen || cand.sr > fallback_sr + 0.7 + widen { continue; }
                    (cand.sr - fallback_sr).abs() * 20.0 + 8.0
                };
                let mut stam_bonus = 0.0_f64;
                if stamina_weakness >= 0.25 && role != "warmup" {
                    if let Some(d) = dan_map.get(&(cand.meta.beatmap_id, 100)) {
                        let sh = map_stamina_share(&d.msd_json);
                        if sh >= 0.98 { stam_bonus += 8.0 * stamina_weakness; }
                        else if sh >= 0.90 { stam_bonus += 4.5 * stamina_weakness; }
                    }
                    if stamina_trap_ids_opt.is_some_and(|s| s.contains(&cand.meta.beatmap_id)) {
                        stam_bonus += 7.0 * stamina_weakness;
                    }
                }
                let score = cand.quality + stam_bonus - dist_pen - variety_pen;
                if best.is_none_or(|(bs, _)| score > bs) { best = Some((score, cand)); }
            }
            if let Some((_, chosen)) = best {
                if chosen.meta.beatmapset_id > 0 {
                    used.insert(chosen.meta.beatmapset_id);
                }
                return Some(PracticeMapItem {
                    beatmap_id: chosen.meta.beatmap_id, beatmapset_id: chosen.meta.beatmapset_id,
                    role: role.to_string(), target_acc, skill: chosen.skill.clone(), dan_label: chosen.dan_label.clone(),
                    status: chosen.meta.status.clone(), rosu_sr: chosen.sr, bpm: chosen.meta.bpm, ln_percent: chosen.meta.ln_percent,
                    total_length: chosen.meta.total_length, in_lazer_library: chosen.in_lazer, played: chosen.played,
                    manual_done: false, meta: cache_to_meta(chosen.meta),
                });
            }
        }
        None
    };

    let diag_map: HashMap<String, &SkillDiagnosis> = diagnoses.iter().map(|d| (d.skill.clone(), d)).collect();
    let (mut sessions, mut completed_count, mut total_count) = (Vec::new(), 0usize, 0usize);
    for (i, focus_sk) in session_skills.iter().enumerate() {
        let want_ln = focus_sk == "ln";
        let sk_dan = diag_map.get(focus_sk).map(|d| d.comfort_dan).unwrap_or(rc_dan);
        let sk_sr = diag_map.get(focus_sk).map(|d| d.comfort_sr).unwrap_or(global_comfort_sr);
        let focus_adapt = adaptive_opt
            .map(|st| decayed_skill_offset(st, focus_sk.as_str(), now_utc))
            .unwrap_or(0.0);
        let focus_dan = if want_ln { sk_dan } else { sk_dan.max(warmup_target + 0.45) };
        let challenge_dan = focus_dan + (0.70 + focus_adapt * 0.25).clamp(0.45, 1.10);
        let focus_tacc = ((96.0 + focus_adapt * 0.8).clamp(95.2, 97.2) * 2.0).round() / 2.0;
        let chal_tacc = ((93.5 + focus_adapt * 1.0).clamp(92.5, 95.0) * 2.0).round() / 2.0;
        let mut maps = Vec::new();
        if let Some(m) = pick_one(warmup_target, (warmup_target - 0.55).max(1.0), warmup_target + 0.45, (global_comfort_sr - 0.7).max(1.2), None, false, &mut used_sets, &used_warmup_skills, &cands, "warmup", 98.0) {
            *used_warmup_skills.entry(m.skill.clone()).or_insert(0) += 1;
            maps.push(m);
        }
        for _ in 0..2 {
            let picked = pick_one(focus_dan, (focus_dan - 0.45).max(1.0), focus_dan + 0.45, sk_sr, Some(focus_sk.as_str()), want_ln, &mut used_sets, &used_warmup_skills, &cands, "focus", focus_tacc)
                .or_else(|| pick_one(focus_dan, (focus_dan - 0.55).max(1.0), focus_dan + 0.55, sk_sr, None, want_ln, &mut used_sets, &used_warmup_skills, &cands, "focus", focus_tacc));
            if let Some(m) = picked { maps.push(m); }
        }
        let chal_sr = sk_sr + (0.45 + focus_adapt * 0.15).clamp(0.25, 0.75);
        let chal_picked = pick_one(challenge_dan, challenge_dan - 0.35, challenge_dan + 0.55, chal_sr, Some(focus_sk.as_str()), want_ln, &mut used_sets, &used_warmup_skills, &cands, "challenge", chal_tacc)
            .or_else(|| pick_one(challenge_dan, challenge_dan - 0.45, challenge_dan + 0.65, chal_sr, None, want_ln, &mut used_sets, &used_warmup_skills, &cands, "challenge", chal_tacc));
        if let Some(m) = chal_picked { maps.push(m); }
        for m in &maps { total_count += 1; if m.played || m.manual_done { completed_count += 1; } }
        sessions.push(PracticeSession { session_num: i + 1, focus_skill: focus_sk.clone(), focus_label: skill_pretty_label(focus_sk).to_string(), maps });
    }
    let all_skill_dans: HashMap<String, f64> = diagnoses.iter().map(|d| (d.skill.clone(), d.comfort_dan)).collect();
    let all_skill_srs: HashMap<String, f64> = diagnoses.iter().map(|d| (d.skill.clone(), d.comfort_sr)).collect();
    let plan = PracticePlan {
        plan_version: CURRENT_PLAN_VERSION, created_at: now_utc, global_comfort_sr,
        rc_dan, rc_dan_label, ln_dan, ln_dan_label,
        global_avg_acc, focus_override: clean_override, priorities: ranked_diags,
        sessions, manual_done_ids: Vec::new(), completed_count, total_count,
    };
    (plan, all_skill_dans, all_skill_srs)
}

fn load_saved_plan(path: &Path) -> Option<PracticePlan> {
    match crate::safe_json::read_json_safe::<PracticePlan>(path) {
        crate::safe_json::ReadJsonResult::Loaded(p) => Some(p),
        crate::safe_json::ReadJsonResult::Missing
        | crate::safe_json::ReadJsonResult::CorruptedBackedUp { .. }
        | crate::safe_json::ReadJsonResult::Blocked { .. } => None,
    }
}
fn save_plan(path: &Path, plan: &PracticePlan) {
    if let Err(e) = crate::safe_json::write_json_atomic(path, plan) {
        eprintln!("[practice_plan] Failed saving practice_plan.json: {e}");
    }
}

fn refresh_plan_progress(db: &Database, plan: &mut PracticePlan) {
    let best_acc_map = db.get_best_acc_at_or_above_100_since(plan.created_at).unwrap_or_default();
    let manual_set: HashSet<i64> = plan.manual_done_ids.iter().copied().collect();
    let (mut done, mut total) = (0usize, 0usize);
    for sess in &mut plan.sessions {
        for m in &mut sess.maps {
            m.played = best_acc_map
                .get(&m.beatmap_id)
                .is_some_and(|&acc| acc >= m.target_acc);
            m.manual_done = manual_set.contains(&m.beatmap_id);
            if let Ok(Some(bm)) = db.get_beatmap(m.beatmap_id) { m.in_lazer_library = bm.in_lazer_library; if !bm.ranked_status.is_empty() { m.status = bm.ranked_status; } }
            total += 1;
            if m.played || m.manual_done { done += 1; }
        }
    }
    plan.completed_count = done;
    plan.total_count = total;
}

pub fn get_or_build_practice_plan(state: &AppState, focus_override: Option<String>, force_new: bool) -> Result<PracticePlan, String> {
    let path = state.data_dir.join("practice_plan.json");
    let now_utc = chrono::Utc::now().timestamp();
    let clean_ov = focus_override.as_deref().map(|s| s.trim().to_ascii_lowercase()).filter(|s| TRAINABLE_SKILLS.contains(&s.as_str()));
    if let Some(saved_prev) = load_saved_plan(&path) {
        record_adaptive_from_plan(&state.data_dir, &state.db, &saved_prev);
    }
    sync_adaptive_from_all_scores(&state.data_dir, &state.db);
    if !force_new {
        if let Some(mut saved) = load_saved_plan(&path) {
            if saved.plan_version >= CURRENT_PLAN_VERSION && saved.focus_override == clean_ov && !saved.sessions.is_empty() {
                refresh_plan_progress(&state.db, &mut saved);
                return Ok(saved);
            }
        }
    }
    let scores = state.db.list_player_scores().unwrap_or_default();
    let mut metrics_map = HashMap::new();
    for m in state.db.list_all_beatmap_rate_metrics().unwrap_or_default() { metrics_map.insert((m.beatmap_id, m.rate_pct), m); }
    let mut dan_map = HashMap::new();
    if let Ok(all_d) = state.db.list_all_dan_estimates() { for r in all_d { dan_map.insert((r.beatmap_id, r.rate_pct), r); } }
    let all_meta = state.db.list_all_cached_meta().map_err(|e| format!("Blad katalogu: {e}"))?;
    let (mut style_by_id, mut lazer_ids, mut vibro_or_gimmick_ids, mut stamina_trap_ids, mut beatmaps_by_id) =
        (HashMap::new(), HashSet::new(), HashSet::new(), HashSet::new(), HashMap::new());
    if let Ok(bms) = state.db.list_beatmaps() {
        for bm in bms {
            style_by_id.insert(bm.beatmap_id, bm.dominant_style.clone());
            if bm.in_lazer_library { lazer_ids.insert(bm.beatmap_id); }
            if bm.is_vibro_base || bm.has_bpm_gimmick || bm.dominant_style.eq_ignore_ascii_case("sv") { vibro_or_gimmick_ids.insert(bm.beatmap_id); }
            if bm.is_stamina_trap { stamina_trap_ids.insert(bm.beatmap_id); }
            beatmaps_by_id.insert(bm.beatmap_id, bm);
        }
    }
    let mut dan_map_cache = dan_map;
    let osu_cache_dir = state.data_dir.join("osu_cache");
    let real_dan_ov = crate::pp_push::compute_cached_dan_summary_with_cache(&state.db, &scores, &beatmaps_by_id, Some(&osu_cache_dir), &mut dan_map_cache);
    let dan_map = dan_map_cache;
    let adaptive = load_adaptive_migrated(&state.data_dir, now_utc).0;
    let replay_signals = load_replay_adaptation_signals(&state.db, &beatmaps_by_id, &dan_map, now_utc.saturating_sub(30 * 86_400));
    let manual_dismissed = state.db.get_manually_dismissed_beatmap_ids().unwrap_or_default();
    let osu_paths: HashMap<i64, String> = beatmaps_by_id
        .iter()
        .filter(|(_, b)| !b.osu_file_path.is_empty())
        .map(|(&id, b)| (id, b.osu_file_path.clone()))
        .collect();
    let last_saved_dans = load_saved_plan(&path).map(|p| (p.rc_dan, p.ln_dan));
    let mut plan = build_practice_plan_with_maps_full(
        &scores, &metrics_map, &dan_map, &all_meta, &style_by_id, &lazer_ids,
        &vibro_or_gimmick_ids, clean_ov, now_utc, Some(&adaptive), real_dan_ov,
        Some(&replay_signals), Some(&stamina_trap_ids), Some(&manual_dismissed),
        Some((&state.db, Some(&osu_cache_dir), &osu_paths)), last_saved_dans,
    ).0;
    refresh_plan_progress(&state.db, &mut plan);
    save_plan(&path, &plan);
    Ok(plan)
}

pub fn toggle_practice_done(state: &AppState, beatmap_id: i64) -> Result<PracticePlan, String> {
    let path = state.data_dir.join("practice_plan.json");
    let mut plan = load_saved_plan(&path).ok_or_else(|| "Brak zapisanego planu treningowego.".to_string())?;
    if let Some(pos) = plan.manual_done_ids.iter().position(|&id| id == beatmap_id) { plan.manual_done_ids.remove(pos); } else { plan.manual_done_ids.push(beatmap_id); }
    refresh_plan_progress(&state.db, &mut plan);
    save_plan(&path, &plan);
    Ok(plan)
}

pub fn reroll_practice_map(state: &AppState, session_num: usize, beatmap_id: i64) -> Result<PracticePlan, String> {
    let path = state.data_dir.join("practice_plan.json");
    let mut plan = load_saved_plan(&path).ok_or_else(|| "Brak zapisanego planu treningowego.".to_string())?;

    let mut used_sets: HashSet<i64> = HashSet::new();
    let mut used_warmup_skills: HashMap<String, usize> = HashMap::new();
    let mut target_loc: Option<(usize, usize)> = None;
    for (si, s) in plan.sessions.iter().enumerate() {
        for (mi, m) in s.maps.iter().enumerate() {
            if m.beatmapset_id > 0 {
                used_sets.insert(m.beatmapset_id);
            }
            if s.session_num == session_num && m.beatmap_id == beatmap_id {
                target_loc = Some((si, mi));
            } else if m.role == "warmup" {
                *used_warmup_skills.entry(m.skill.clone()).or_insert(0) += 1;
            }
        }
    }
    let (si, mi) = target_loc.ok_or_else(|| "Nie znaleziono tej mapy w planie treningowym.".to_string())?;
    let focus_sk = plan.sessions[si].focus_skill.clone();
    let old_item = plan.sessions[si].maps[mi].clone();
    let want_ln = focus_sk == "ln";
    let req_skill = if old_item.role == "warmup" { None } else { Some(focus_sk.as_str()) };

    let all_meta = state.db.list_all_cached_meta().map_err(|e| format!("Blad katalogu: {e}"))?;
    let dismissed = state.db.get_manually_dismissed_beatmap_ids().unwrap_or_default();
    let played_valid: HashSet<i64> = state.db.get_best_acc_at_or_above_100().unwrap_or_default().into_keys().collect();
    let mut sr100_by_id: HashMap<i64, f64> = HashMap::new();
    for m in state.db.list_all_beatmap_rate_metrics().unwrap_or_default() {
        if m.rate_pct == 100 && m.rosu_sr > 0.0 {
            sr100_by_id.insert(m.beatmap_id, m.rosu_sr);
        }
    }
    let mut dan_map: HashMap<(i64, i32), DanEstimateRecord> = HashMap::new();
    if let Ok(all_d) = state.db.list_all_dan_estimates() {
        for r in all_d {
            dan_map.insert((r.beatmap_id, r.rate_pct), r);
        }
    }
    let (mut style_by_id, mut status_by_id, mut set_by_id, mut lazer_ids, mut blocked_ids) =
        (HashMap::new(), HashMap::new(), HashMap::new(), HashSet::new(), HashSet::new());
    if let Ok(bms) = state.db.list_beatmaps() {
        for bm in bms {
            style_by_id.insert(bm.beatmap_id, bm.dominant_style.clone());
            if !bm.ranked_status.is_empty() {
                status_by_id.insert(bm.beatmap_id, bm.ranked_status.clone());
            }
            if bm.beatmapset_id > 0 {
                set_by_id.insert(bm.beatmap_id, bm.beatmapset_id);
            }
            if bm.in_lazer_library { lazer_ids.insert(bm.beatmap_id); }
            if bm.is_vibro_base || bm.has_bpm_gimmick || bm.dominant_style.eq_ignore_ascii_case("sv") {
                blocked_ids.insert(bm.beatmap_id);
            }
        }
    }
    let played_sets: HashSet<i64> = played_valid
        .iter()
        .filter_map(|id| set_by_id.get(id).copied())
        .collect();

    let old_dan: Option<f64> = dan_map
        .get(&(old_item.beatmap_id, 100))
        .map(|d| resolve_dan_entry(d, old_item.ln_percent).0);
    let target_dan = old_dan.unwrap_or_else(|| {
        if old_item.role == "warmup" {
            (plan.rc_dan - 1.25).max(1.5)
        } else if old_item.role == "challenge" {
            (if want_ln { plan.ln_dan } else { plan.rc_dan }) + 0.65
        } else if want_ln {
            plan.ln_dan
        } else {
            plan.rc_dan
        }
    });
    let fallback_sr = if old_item.rosu_sr > 0.5 { old_item.rosu_sr } else { plan.global_comfort_sr.max(1.5) };

    let mut chosen: Option<PracticeMapItem> = None;
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as usize)
        .unwrap_or(0);

    let eff_want_ln = old_item.role != "warmup" && want_ln;
    let passes: Vec<(bool, bool, f64)> = if req_skill.is_some() {
        vec![
            (true,  true,  0.0),
            (true,  true,  0.50),
            (true,  true,  1.05),
            (false, true,  0.0),
            (false, true,  0.50),
            (false, true,  1.05),
            (true,  false, 1.05),
            (false, false, 1.75),
        ]
    } else {
        vec![
            (false, true,  0.0),
            (false, true,  0.50),
            (false, true,  1.05),
            (false, false, 1.75),
        ]
    };

    for (enforce_skill, require_unplayed, widen) in passes {
        let mut pool: Vec<(f64, PracticeMapItem)> = Vec::new();
        for c in &all_meta {
            if c.beatmap_id == beatmap_id || c.title.trim().is_empty() { continue; }
            if c.beatmapset_id > 0 && used_sets.contains(&c.beatmapset_id) { continue; }
            if dismissed.contains(&c.beatmap_id) || blocked_ids.contains(&c.beatmap_id) { continue; }
            let is_played = played_valid.contains(&c.beatmap_id)
                || (c.beatmapset_id > 0 && played_sets.contains(&c.beatmapset_id));
            if require_unplayed && is_played { continue; }
            if c.title.to_ascii_lowercase().contains("vibro") || c.version.to_ascii_lowercase().contains("vibro") { continue; }
            let eff_st = status_by_id
                .get(&c.beatmap_id)
                .filter(|s| !s.is_empty())
                .map(|s| s.as_str())
                .unwrap_or(c.status.as_str());
            let st = eff_st.to_ascii_lowercase();
            if !matches!(st.as_str(), "ranked" | "approved" | "loved" | "1" | "2" | "4") { continue; }
            let max_len = if old_item.role == "warmup" { if widen < 0.8 { 165 } else { 195 } } else { 290 };
            if c.total_length < 65 || c.total_length > max_len || c.bpm > 275.0 { continue; }

            let sk = classify_skill_with_dan(c, style_by_id.get(&c.beatmap_id).map(|x| x.as_str()), dan_map.get(&(c.beatmap_id, 100)));
            if sk == "sv" { continue; }
            if enforce_skill {
                if let Some(req) = req_skill {
                    if sk != req { continue; }
                }
            }
            if eff_want_ln {
                if c.ln_percent < 35.0 { continue; }
            } else {
                let max_ln = if old_item.role == "warmup" {
                    if widen < 0.8 { 12.0 } else { 18.0 }
                } else if widen < 0.8 {
                    28.0
                } else {
                    36.0
                };
                if c.ln_percent > max_ln { continue; }
                if old_item.role == "warmup" && widen < 0.5 && used_warmup_skills.get(&sk).copied().unwrap_or(0) >= 1 {
                    continue;
                }
            }
            let sr = sr100_by_id.get(&c.beatmap_id).copied().unwrap_or(c.star_rating);
            if sr <= 0.5 { continue; }

            let dan_info = dan_map.get(&(c.beatmap_id, 100)).map(|d| resolve_dan_entry(d, c.ln_percent));
            let (dan_raw, is_ln_dan, dan_label) = match dan_info {
                Some((v, lnf, lbl)) => (Some(v), lnf, Some(lbl)),
                None => (None, sk == "ln", None),
            };
            let dist_pen = if let Some(dv) = dan_raw {
                if eff_want_ln && !is_ln_dan && c.ln_percent < 45.0 { continue; }
                if !eff_want_ln && is_ln_dan && c.ln_percent >= 45.0 { continue; }
                if (dv - target_dan).abs() > 0.65 + widen { continue; }
                (dv - target_dan).abs() * 22.0
            } else {
                if (sr - fallback_sr).abs() > 0.65 + widen { continue; }
                (sr - fallback_sr).abs() * 20.0 + 8.0
            };
            let in_lazer = lazer_ids.contains(&c.beatmap_id);
            let quality = ((c.play_count.max(1) as f64).log10() * 4.0).min(24.0)
                + if is_played { -28.0 } else { 14.0 }
                + if in_lazer { 6.0 } else { 0.0 }
                + if dan_raw.is_some() { 8.0 } else { 0.0 };
            pool.push((
                quality - dist_pen - if old_item.role == "warmup" { used_warmup_skills.get(&sk).copied().unwrap_or(0) as f64 * 45.0 } else { 0.0 },
                PracticeMapItem {
                    beatmap_id: c.beatmap_id,
                    beatmapset_id: c.beatmapset_id,
                    role: old_item.role.clone(),
                    target_acc: old_item.target_acc,
                    skill: sk,
                    dan_label,
                    status: eff_st.to_string(),
                    rosu_sr: sr,
                    bpm: c.bpm,
                    ln_percent: c.ln_percent,
                    total_length: c.total_length,
                    in_lazer_library: in_lazer,
                    played: is_played,
                    manual_done: false,
                    meta: cache_to_meta(c),
                },
            ));
        }
        if !pool.is_empty() {
            pool.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
            let top_n = pool.len().min(8);
            chosen = Some(pool.into_iter().nth(seed % top_n).unwrap().1);
            break;
        }
    }

    let replacement = chosen.ok_or_else(|| "Brak innej pasuj\u{0105}cej mapy do wymiany dla tego slotu.".to_string())?;
    plan.manual_done_ids.retain(|&id| id != beatmap_id);
    plan.sessions[si].maps[mi] = replacement;
    refresh_plan_progress(&state.db, &mut plan);
    save_plan(&path, &plan);
    Ok(plan)
}


#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FullSessionItem {
    pub block: String, pub beatmap_id: i64, pub beatmapset_id: i64, pub role: String,
    pub target_acc: f64, pub target_rate_pct: i32, pub skill: String, pub dan_label: Option<String>,
    pub status: String, pub rosu_sr: f64, pub bpm: f64, pub ln_percent: f64, pub total_length: i64,
    pub in_lazer_library: bool, pub played: bool, pub manual_done: bool, pub meta: BeatmapCacheMeta,
    #[serde(default)]
    pub display_style: Option<String>,
}
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DanSummary {
    pub rc_dan: f64,
    pub rc_dan_label: String,
    pub ln_dan: f64,
    pub ln_dan_label: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FullSessionPlan {
    pub created_date: String,
    #[serde(default)]
    pub created_at: i64,
    pub length_mode: String, pub focus_override: Option<String>,
    pub focus_skill: String, pub focus_label: String, pub rc_dan: f64, pub rc_dan_label: String,
    pub ln_dan: f64, pub ln_dan_label: String, pub est_minutes: usize, pub items: Vec<FullSessionItem>,
    pub manual_done_ids: Vec<i64>, pub completed_count: usize, pub total_count: usize,
    #[serde(default)]
    pub priorities: Vec<SkillDiagnosis>,
    #[serde(default)]
    pub rotated_reason: Option<String>,
    #[serde(default)]
    pub adaptive_active: bool,
    #[serde(default)]
    pub global_avg_acc: f64,
    #[serde(default)]
    pub replay_cue: Option<ReplayAnalyzerCue>,
    #[serde(default)]
    pub focus_backfill_note: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ReplayAnalyzerCue {
    pub sample_plays: usize,
    pub stamina_delta_acc: f64,
    pub avg_offset_ms: f64,
    pub avg_std_ms: f64,
    pub weakest_col: Option<usize>,
    pub weakest_col_acc: f64,
    pub most_miss_col: Option<usize>,
    pub most_miss_count: i64,
    pub ln_sample_plays: usize,
    pub ln_head_avg_ms: f64,
    pub ln_tail_avg_ms: f64,
    pub avg_unmatched_pct: f64,
    pub stamina_nudge_active: bool,
    pub ln_release_nudge_active: bool,
    pub mashing_nudge_active: bool,
    #[serde(default)]
    pub stamina_weakness: f64,
    #[serde(default)]
    pub ln_release_issue: f64,
    #[serde(default)]
    pub mashing_pressure: f64,
    #[serde(default)]
    pub stamina_norm_eligible: usize,
    #[serde(default)]
    pub stamina_norm_drop_pct: f64,
    #[serde(default)]
    pub top_choke_patterns: Vec<String>,
    #[serde(default)]
    pub ln_tail_early_bad: i64,
    #[serde(default)]
    pub ln_tail_late_bad: i64,
    #[serde(default)]
    pub mashing_hard_plays_count: usize,
    #[serde(default)]
    pub mashing_soft_plays: usize,
    #[serde(default)]
    pub mashing_soft_plays_count: usize,
    #[serde(default)]
    pub panic_windows_total: usize,
    #[serde(default)]
    pub stamina_uses_normalized: bool,
}

fn load_replay_analyzer_cue(db: &Database) -> Option<ReplayAnalyzerCue> {
    struct CueRow {
        off: f64, sd: f64, has_rd: bool, ca_j: String, cm_j: String,
        h1: f64, h2: f64, mash: f64, ln_sep: bool, holds: i64,
        lnh: Option<f64>, lnt: Option<f64>, acc: f64, pause_count: i64,
    }
    let min_ts = chrono::Utc::now().timestamp() - 30 * 86_400;
    let all_rows: Vec<CueRow> = {
        let conn = db.conn.lock().ok()?;
        let mut stmt = conn
            .prepare(
                "SELECT avg_offset_ms, std_offset_ms, has_rd, col_acc_json, col_miss_json,
                        first_half_acc, second_half_acc, unmatched_tap_pct,
                        ln_has_separate, hold_count, ln_head_avg_ms, ln_tail_avg_ms, acc_hdr, COALESCE(pause_count, 0)
                 FROM replay_diagnostics
                 WHERE played_at >= ?1",
            )
            .ok()?;
        let rows = stmt
            .query_map(rusqlite::params![min_ts], |r| {
                Ok(CueRow {
                    off: r.get(0)?, sd: r.get(1)?, has_rd: r.get::<_, i32>(2)? != 0,
                    ca_j: r.get(3)?, cm_j: r.get(4)?, h1: r.get(5)?, h2: r.get(6)?,
                    mash: r.get(7)?, ln_sep: r.get::<_, i32>(8)? != 0, holds: r.get(9)?,
                    lnh: r.get(10)?, lnt: r.get(11)?, acc: r.get(12)?, pause_count: r.get::<_, i64>(13).unwrap_or(0),
                })
            })
            .ok()?;
        rows.flatten().collect()
    };
    if all_rows.len() < 10 { return None; }
    let clean_unpaused: Vec<&CueRow> = all_rows.iter().filter(|r| r.acc >= 90.0 && r.pause_count == 0).collect();
    let clean_acc: Vec<&CueRow> = all_rows.iter().filter(|r| r.acc >= 90.0).collect();
    let stats_rows: Vec<&CueRow> = if clean_unpaused.len() >= 5 {
        clean_unpaused
    } else if clean_acc.len() >= 5 {
        clean_acc
    } else {
        all_rows.iter().collect()
    };

    let (mut off_sum, mut std_sum, mut mash_sum) = (0.0, 0.0, 0.0);
    let mut stam_deltas: Vec<f64> = Vec::new();
    let mut col_cnt = 0usize;
    let mut col_acc_sum = [0.0f64; 4];
    let mut col_miss_sum = [0i64; 4];
    let (mut ln_cnt, mut ln_h_sum, mut ln_t_sum) = (0usize, 0.0, 0.0);

    for r in &stats_rows {
        if r.off.is_finite() { off_sum += r.off; }
        if r.sd.is_finite() { std_sum += r.sd; }
        // stamina computed below without paused plays
        if r.mash.is_finite() { mash_sum += r.mash; }
        if !r.has_rd {
            let ca: Vec<f64> = serde_json::from_str(&r.ca_j).unwrap_or_default();
            let cm: Vec<i64> = serde_json::from_str(&r.cm_j).unwrap_or_default();
            if ca.len() == 4 && cm.len() == 4 {
                col_cnt += 1;
                for i in 0..4 {
                    if ca[i].is_finite() { col_acc_sum[i] += ca[i]; }
                    col_miss_sum[i] += cm[i];
                }
            }
        }
        if r.ln_sep && r.holds >= 30 {
            if let (Some(ho), Some(to)) = (r.lnh, r.lnt) {
                if ho.is_finite() && to.is_finite() { ln_cnt += 1; ln_h_sum += ho; ln_t_sum += to; }
            }
        }
    }
    let n = stats_rows.len();
    let nf = n.max(1) as f64;
    let unpaused: Vec<&&CueRow> = stats_rows.iter().filter(|r| r.pause_count == 0).collect();
    if unpaused.len() >= 5 { for r in unpaused { if r.h1.is_finite() && r.h2.is_finite() { stam_deltas.push(r.h2 - r.h1); } } }
    stam_deltas.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let stam_delta = if stam_deltas.is_empty() { 0.0 } else {
        let m = stam_deltas.len() / 2;
        if stam_deltas.len() % 2 == 1 { stam_deltas[m] } else { (stam_deltas[m - 1] + stam_deltas[m]) * 0.5 }
    };
    let (weakest_col, weakest_col_acc, most_miss_col, most_miss_count) = if col_cnt >= 5 {
        let avgs = [col_acc_sum[0]/col_cnt as f64, col_acc_sum[1]/col_cnt as f64, col_acc_sum[2]/col_cnt as f64, col_acc_sum[3]/col_cnt as f64];
        let (mut min_i, mut max_i, mut miss_i, mut miss_tot) = (0usize, 0usize, 0usize, 0i64);
        for i in 0..4 {
            if avgs[i] < avgs[min_i] { min_i = i; }
            if avgs[i] > avgs[max_i] { max_i = i; }
            if col_miss_sum[i] > col_miss_sum[miss_i] { miss_i = i; }
            miss_tot += col_miss_sum[i];
        }
        let wc = if avgs[max_i] - avgs[min_i] >= 0.4 { Some(min_i + 1) } else { None };
        let mc = if col_miss_sum[miss_i] >= 50 && (col_miss_sum[miss_i] as f64) >= (miss_tot as f64 / 4.0) * 1.15 { Some(miss_i + 1) } else { None };
        (wc, avgs[min_i], mc, col_miss_sum[miss_i])
    } else { (None, 0.0, None, 0) };
    let ln_h = if ln_cnt > 0 { ln_h_sum / ln_cnt as f64 } else { 0.0 };
    let ln_t = if ln_cnt > 0 { ln_t_sum / ln_cnt as f64 } else { 0.0 };

    let bms_by_id: HashMap<i64, _> = db.list_beatmaps().unwrap_or_default().into_iter().map(|b| (b.beatmap_id, b)).collect();
    let mut dan_map_cue: HashMap<(i64, i32), DanEstimateRecord> = HashMap::new();
    if let Ok(ad) = db.list_all_dan_estimates() { for r in ad { dan_map_cue.insert((r.beatmap_id, r.rate_pct), r); } }
    let sig = load_replay_adaptation_signals(db, &bms_by_id, &dan_map_cue, min_ts);
    let effective_stam_delta = if sig.stamina_uses_normalized && sig.stamina_eligible_count >= 5 {
        sig.stamina_norm_median_delta_acc
    } else {
        stam_delta
    };
    let stam_nudge_active = if sig.stamina_uses_normalized {
        sig.stamina_eligible_count >= 5 && sig.stamina_weakness >= 0.25 && sig.stamina_norm_median_delta_acc <= -0.6
    } else {
        (!stam_deltas.is_empty() && stam_delta <= -0.9) || sig.stamina_weakness >= 0.25
    };
    let ln_nudge_active = sig.ln_release_issue >= 0.28;

    Some(ReplayAnalyzerCue {
        sample_plays: n,
        stamina_delta_acc: effective_stam_delta,
        avg_offset_ms: off_sum / nf,
        avg_std_ms: std_sum / nf,
        weakest_col, weakest_col_acc, most_miss_col, most_miss_count,
        ln_sample_plays: ln_cnt, ln_head_avg_ms: ln_h, ln_tail_avg_ms: ln_t,
        avg_unmatched_pct: mash_sum / nf,
        stamina_nudge_active: stam_nudge_active,
        ln_release_nudge_active: ln_nudge_active,
        mashing_nudge_active: (mash_sum / nf) >= MASH_UNMATCHED_PCT_THRESHOLD || sig.mashing_pressure >= 0.08,
        stamina_weakness: sig.stamina_weakness,
        ln_release_issue: sig.ln_release_issue,
        mashing_pressure: sig.mashing_pressure,
        stamina_norm_eligible: sig.stamina_eligible_count,
        stamina_norm_drop_pct: sig.stamina_weakness * 100.0,
        top_choke_patterns: sig.top_choke_patterns.iter().map(|s| skill_pretty_label(s).to_string()).collect(),
        ln_tail_early_bad: sig.ln_tail_early_bad,
        ln_tail_late_bad: sig.ln_tail_late_bad,
        mashing_hard_plays_count: sig.mashing_hard_plays,
        mashing_soft_plays: sig.mashing_soft_plays,
        mashing_soft_plays_count: sig.mashing_soft_plays,
        panic_windows_total: sig.panic_windows_total,
        stamina_uses_normalized: sig.stamina_uses_normalized,
    })
}
fn load_saved_fs(p: &Path) -> Option<FullSessionPlan> {
    match crate::safe_json::read_json_safe::<FullSessionPlan>(p) {
        crate::safe_json::ReadJsonResult::Loaded(pl) => Some(pl),
        crate::safe_json::ReadJsonResult::Missing
        | crate::safe_json::ReadJsonResult::CorruptedBackedUp { .. }
        | crate::safe_json::ReadJsonResult::Blocked { .. } => None,
    }
}
fn save_fs(p: &Path, pl: &FullSessionPlan) {
    if let Err(e) = crate::safe_json::write_json_atomic(p, pl) {
        eprintln!("[practice_plan] Failed saving full_session.json: {e}");
    }
}
fn norm_len(r: Option<&str>) -> &'static str { match r.map(|s| s.trim().to_ascii_lowercase()).as_deref() { Some("short") => "short", Some("long") => "long", _ => "normal" } }
const FS_OVERHEAD_MULT: f64 = 1.35;
fn fs_est_secs(total_length: i64, rate_pct: i32) -> f64 {
    (total_length.max(30) as f64) / ((rate_pct.max(50) as f64) / 100.0) * FS_OVERHEAD_MULT
}
fn fs_target_secs(m: &str) -> f64 {
    match m { "short" => 20.0 * 60.0, "long" => 60.0 * 60.0, _ => 40.0 * 60.0 }
}
fn fs_block_limits(m: &str) -> ((usize, usize), (usize, usize), (usize, usize)) {
    match m {
        "short" => ((2, 5), (1, 3), (1, 2)),
        "long" => ((5, 9), (3, 4), (2, 3)),
        _ => ((4, 5), (2, 4), (2, 3)),
    }
}

fn dedup_fs_items(items: &mut Vec<FullSessionItem>) {
    let mut seen_ids: HashSet<i64> = HashSet::with_capacity(items.len());
    items.retain(|it| seen_ids.insert(it.beatmap_id));
}

fn related_skills_for(skill: &str) -> &'static [&'static str] {
    match skill {
        "speedjack" => &["cj", "js", "tech"],
        "cj" => &["speedjack", "hs", "js"],
        "js" => &["stream", "hs", "tech"],
        "hs" => &["js", "stream", "cj"],
        "stream" => &["js", "hs", "tech"],
        "tech" => &["js", "stream", "cj"],
        "ln" => &["tech", "js", "stream"],
        _ => &["js", "stream", "tech"],
    }
}

const WEAKNESS_NARROW_TIGHT_WIDEN: f64 = 0.00;
const WEAKNESS_NARROW_WIDEN: f64 = 0.30;
const WEAKNESS_AUTO_MIN_NARROW_MAPS: usize = 2;

#[allow(clippy::too_many_arguments)]
fn count_weakness_narrow_maps(
    sk: &str, want_ln: bool, wt: f64, sk_sr: f64,
    used_cur: &HashSet<i64>, dism: &HashSet<i64>, blocked: &HashSet<i64>,
    meta: &[CachedMapAnalysis], styles: &HashMap<i64, String>, sr100: &HashMap<i64, f64>,
    dans: &HashMap<(i64, i32), DanEstimateRecord>, statuses: &HashMap<i64, String>,
    skill_dans: &HashMap<String, f64>, skill_srs: &HashMap<String, f64>,
    max_len: i64,
) -> usize {
    let mut sets: HashSet<i64> = HashSet::new();
    let sk_c_opt = skill_dans.get(sk).copied();
    let eff_tdan = sk_c_opt.map(|sk_c| sk_c.min(wt)).unwrap_or(wt);
    let style_sr_opt = skill_srs.get(sk).copied();
    let base_sr = style_sr_opt.unwrap_or(sk_sr);

    for c in meta {
        if c.title.trim().is_empty() { continue; }
        if c.beatmapset_id > 0 && used_cur.contains(&c.beatmapset_id) { continue; }
        if dism.contains(&c.beatmap_id) || blocked.contains(&c.beatmap_id) { continue; }
        if c.title.to_ascii_lowercase().contains("vibro") || c.version.to_ascii_lowercase().contains("vibro") { continue; }
        let eff_st = statuses.get(&c.beatmap_id).filter(|s| !s.is_empty()).map(|s| s.as_str()).unwrap_or(c.status.as_str());
        let eff_st_low = eff_st.to_ascii_lowercase();
        let is_ranked = matches!(eff_st_low.as_str(), "ranked" | "approved" | "1" | "2");
        let is_loved = matches!(eff_st_low.as_str(), "loved" | "4");
        if !is_ranked && !is_loved { continue; }
        if c.total_length < 65 || c.total_length > max_len { continue; }
        if c.bpm > 275.0 { continue; }
        let map_sk = classify_skill_with_dan(c, styles.get(&c.beatmap_id).map(|x| x.as_str()), dans.get(&(c.beatmap_id, 100)));
        if map_sk != sk || (!want_ln && c.ln_percent > 28.0) { continue; }
        let sr = sr100.get(&c.beatmap_id).copied().unwrap_or(c.star_rating);
        if sr <= 0.5 || sr > base_sr + 0.95 { continue; }
        let already_rated = is_already_rated_or_marathon(&c.version, &c.title);
        let di = dans.get(&(c.beatmap_id, 100)).map(|d| resolve_dan_entry(d, c.ln_percent));
        if let Some((dv, is_ln, _)) = di {
            if let Some(sk_c) = sk_c_opt {
                if dv > sk_c + 0.30 { continue; }
                if already_rated && dv > sk_c + 0.15 { continue; }
            }
            if (want_ln && !is_ln && c.ln_percent < 45.0)
                || (!want_ln && is_ln && c.ln_percent >= 45.0)
                || (dv - eff_tdan).abs() > 0.45 + WEAKNESS_NARROW_WIDEN
            {
                continue;
            }
        } else if (sr - sk_sr).abs() > 0.65 + WEAKNESS_NARROW_WIDEN {
            continue;
        }
        let key = if c.beatmapset_id > 0 { c.beatmapset_id } else { -c.beatmap_id };
        sets.insert(key);
    }
    sets.len()
}

fn choose_auto_focus_skill(
    priorities: &[SkillDiagnosis],
    last_fs_skills: &[String],
    avoid_sk: Option<&str>,
    narrow_counts: &HashMap<String, usize>,
) -> String {
    if priorities.is_empty() {
        return "stream".to_string();
    }
    let has_measured = priorities.iter().any(|x| x.total_plays > 0);
    let any_enough = priorities
        .iter()
        .any(|p| narrow_counts.get(&p.skill).copied().unwrap_or(0) >= WEAKNESS_AUTO_MIN_NARROW_MAPS);
    priorities
        .iter()
        .enumerate()
        .min_by_key(|(idx, p)| {
            let is_empty = has_measured && p.total_plays == 0;
            let lack_narrow = any_enough
                && narrow_counts.get(&p.skill).copied().unwrap_or(0) < WEAKNESS_AUTO_MIN_NARROW_MAPS;
            let is_av = avoid_sk == Some(p.skill.as_str());
            let rec_pen = last_fs_skills
                .iter()
                .rev()
                .position(|s| s == &p.skill)
                .map(|pos| 4usize.saturating_sub(pos))
                .unwrap_or(0);
            (if lack_narrow { 10_000 } else { 0 })
                + (if is_empty { 1000 } else { 0 })
                + (if is_av { 100 } else { 0 })
                + rec_pen * 10
                + *idx
        })
        .map(|(_, p)| p.skill.clone())
        .unwrap_or_else(|| priorities[0].skill.clone())
}

#[allow(clippy::too_many_arguments)]
fn pick_weakness_with_related_ids(
    fsk: &str, wln: bool, w_tacc: f64, wt: f64, sk_sr: f64,
    used_hist: &HashSet<i64>, used_cur: &HashSet<i64>, used_ids: &HashSet<i64>,
    dism: &HashSet<i64>, blocked: &HashSet<i64>,
    meta: &[CachedMapAnalysis], styles: &HashMap<i64, String>, sr100: &HashMap<i64, f64>,
    dans: &HashMap<(i64, i32), DanEstimateRecord>, lazer: &HashSet<i64>,
    rows: &[(i64, i32, f64)], sd: usize, min_len: i64, max_len: i64,
    max_e: Option<f64>, ideal: Option<f64>, statuses: &HashMap<i64, String>,
    stamina_nudge: bool, skill_dans: &HashMap<String, f64>, skill_srs: &HashMap<String, f64>,
    stamina_trap_ids: &HashSet<i64>, recent_fs_ts: Option<&HashMap<i64, i64>>,
) -> Option<(FullSessionItem, bool)> {
    let empty_ts: HashMap<i64, i64> = HashMap::new();
    let ts_fallback = Some(recent_fs_ts.unwrap_or(&empty_ts));
    let pick_len = |sk: &str, ln_flag: bool, t_d: f64, t_sr: f64, rsd: usize, used: &HashSet<i64>, ts_opt: Option<&HashMap<i64, i64>>, widen_steps: &[f64], m_len: i64| {
        pick_fs_budget_core(
            "weakness", "focus", w_tacc, 100, Some(sk), ln_flag, t_d, t_sr, None,
            used, used_ids, dism, blocked, meta, styles, sr100, dans, lazer, rows, rsd,
            m_len, max_len, max_e, ideal, statuses, stamina_nudge, skill_dans, skill_srs,
            stamina_trap_ids, widen_steps, ts_opt,
        )
    };
    let try_narrow = |sk: &str, ln_flag: bool, t_d: f64, t_sr: f64, rsd: usize| -> Option<FullSessionItem> {
        // Priority: difficulty BEFORE 14-day cooldown, within the narrow window only.
        // a) tight window (w=0.00, ±0.45 Dan, max_ln=28%) with full cooldown
        pick_len(sk, ln_flag, t_d, t_sr, rsd, used_hist, None, &[WEAKNESS_NARROW_TIGHT_WIDEN], min_len)
            .or_else(|| if min_len > 65 { pick_len(sk, ln_flag, t_d, t_sr, rsd, used_hist, None, &[WEAKNESS_NARROW_TIGHT_WIDEN], 65) } else { None })
            // b) slightly widened window (w=0.30, ±0.75 Dan, max_ln=28%) with full cooldown
            .or_else(|| pick_len(sk, ln_flag, t_d, t_sr, rsd, used_hist, None, &[WEAKNESS_NARROW_WIDEN], min_len))
            .or_else(|| if min_len > 65 { pick_len(sk, ln_flag, t_d, t_sr, rsd, used_hist, None, &[WEAKNESS_NARROW_WIDEN], 65) } else { None })
            // c) relax 14d cooldown (keep current session excluded, oldest used first) in narrow window
            .or_else(|| pick_len(sk, ln_flag, t_d, t_sr, rsd, used_cur, ts_fallback, &[WEAKNESS_NARROW_TIGHT_WIDEN], min_len))
            .or_else(|| if min_len > 65 { pick_len(sk, ln_flag, t_d, t_sr, rsd, used_cur, ts_fallback, &[WEAKNESS_NARROW_TIGHT_WIDEN], 65) } else { None })
            .or_else(|| pick_len(sk, ln_flag, t_d, t_sr, rsd, used_cur, ts_fallback, &[WEAKNESS_NARROW_WIDEN], min_len))
            .or_else(|| if min_len > 65 { pick_len(sk, ln_flag, t_d, t_sr, rsd, used_cur, ts_fallback, &[WEAKNESS_NARROW_WIDEN], 65) } else { None })
    };
    let try_wide = |sk: &str, ln_flag: bool, t_d: f64, t_sr: f64, rsd: usize| -> Option<FullSessionItem> {
        // Wide fallback only after both exact and related skills fail in the narrow window.
        pick_len(sk, ln_flag, t_d, t_sr, rsd, used_cur, ts_fallback, &[1.05, 1.75], 65)
    };

    // 1. Exact focus skill in narrow window
    if let Some(it) = try_narrow(fsk, wln, wt, sk_sr, sd) {
        return Some((it, false));
    }
    // 2. Related-style fallback in narrow window (keeps target difficulty before widening down)
    for (ri, &rel) in related_skills_for(fsk).iter().enumerate() {
        let rel_ln = rel == "ln";
        let rel_d = skill_dans.get(rel).copied().unwrap_or(wt).min(wt + 0.10);
        let rel_sr = skill_srs.get(rel).copied().unwrap_or(sk_sr);
        let rsd = sd.wrapping_add(53 * (ri + 1));
        if let Some(it) = try_narrow(rel, rel_ln, rel_d, rel_sr, rsd) {
            return Some((it, true));
        }
    }
    // 3. Exact focus skill in wide window (last resort)
    if let Some(it) = try_wide(fsk, wln, wt, sk_sr, sd) {
        return Some((it, false));
    }
    // 4. Related-style fallback in wide window (absolute last resort)
    for (ri, &rel) in related_skills_for(fsk).iter().enumerate() {
        let rel_ln = rel == "ln";
        let rel_d = skill_dans.get(rel).copied().unwrap_or(wt).min(wt + 0.10);
        let rel_sr = skill_srs.get(rel).copied().unwrap_or(sk_sr);
        let rsd = sd.wrapping_add(53 * (ri + 1));
        if let Some(it) = try_wide(rel, rel_ln, rel_d, rel_sr, rsd) {
            return Some((it, true));
        }
    }
    None
}

#[cfg(test)]
#[allow(clippy::too_many_arguments)]
fn pick_weakness_with_related(
    fsk: &str, wln: bool, w_tacc: f64, wt: f64, sk_sr: f64,
    used_hist: &HashSet<i64>, used_cur: &HashSet<i64>,
    dism: &HashSet<i64>, blocked: &HashSet<i64>,
    meta: &[CachedMapAnalysis], styles: &HashMap<i64, String>, sr100: &HashMap<i64, f64>,
    dans: &HashMap<(i64, i32), DanEstimateRecord>, lazer: &HashSet<i64>,
    rows: &[(i64, i32, f64)], sd: usize, min_len: i64, max_len: i64,
    max_e: Option<f64>, ideal: Option<f64>, statuses: &HashMap<i64, String>,
    stamina_nudge: bool, skill_dans: &HashMap<String, f64>, skill_srs: &HashMap<String, f64>,
) -> Option<(FullSessionItem, bool)> {
    let empty_ids = HashSet::new();
    let empty_traps = HashSet::new();
    pick_weakness_with_related_ids(
        fsk, wln, w_tacc, wt, sk_sr, used_hist, used_cur, &empty_ids,
        dism, blocked, meta, styles, sr100, dans, lazer, rows, sd, min_len, max_len,
        max_e, ideal, statuses, stamina_nudge, skill_dans, skill_srs, &empty_traps, None,
    )
}

fn fs_min_played_at(plan: &FullSessionPlan) -> i64 {
    if plan.created_at > 0 {
        return plan.created_at;
    }
    chrono::NaiveDate::parse_from_str(&plan.created_date, "%Y-%m-%d")
        .ok()
        .and_then(|d| d.and_hms_opt(0, 0, 0))
        .map(|dt| dt.and_utc().timestamp())
        .unwrap_or(0)
}

fn refresh_fs(db: &Database, plan: &mut FullSessionPlan) {
    dedup_fs_items(&mut plan.items);
    let rows = db.get_passed_scores_rate_acc_since(fs_min_played_at(plan)).unwrap_or_default();
    let man: HashSet<i64> = plan.manual_done_ids.iter().copied().collect();
    let (mut done, mut tot, mut sec) = (0usize, 0usize, 0.0_f64);
    for m in &mut plan.items {
        m.played = rows.iter().any(|&(id, r, a)| id == m.beatmap_id && r >= m.target_rate_pct && a >= m.target_acc);
        m.manual_done = man.contains(&m.beatmap_id);
        if let Ok(Some(bm)) = db.get_beatmap(m.beatmap_id) {
            m.in_lazer_library = bm.in_lazer_library;
            if !bm.ranked_status.is_empty() { m.status = bm.ranked_status; }
            let dan_opt = db
                .get_dan_estimate(m.beatmap_id, m.target_rate_pct)
                .ok()
                .flatten()
                .or_else(|| {
                    if m.target_rate_pct != 100 {
                        db.get_dan_estimate(m.beatmap_id, 100).ok().flatten()
                    } else {
                        None
                    }
                });
            m.display_style = Some(crate::dan_engine::resolve_display_style(
                &bm.dominant_style,
                bm.ln_ratio,
                dan_opt.as_ref(),
                false,
            ));
        }
        sec += (m.total_length.max(30) as f64) / ((m.target_rate_pct.max(50) as f64) / 100.0);
        tot += 1; if m.played || m.manual_done { done += 1; }
    }
    plan.completed_count = done; plan.total_count = tot;
    plan.est_minutes = ((sec * FS_OVERHEAD_MULT) / 60.0).round().max(5.0) as usize;
}

#[allow(clippy::too_many_arguments)]
fn pick_fs_budget(
    blk: &str, role: &str, tacc: f64, rp: i32, req_sk: Option<&str>, want_ln: bool, tdan: f64, fb_sr: f64,
    excl: Option<i64>, used: &HashSet<i64>, dism: &HashSet<i64>, blocked: &HashSet<i64>,
    meta: &[CachedMapAnalysis], styles: &HashMap<i64, String>, sr100: &HashMap<i64, f64>,
    dans: &HashMap<(i64, i32), DanEstimateRecord>, lazer: &HashSet<i64>, rows: &[(i64, i32, f64)], seed: usize,
    min_len: i64, max_len: i64, max_est_secs: Option<f64>, ideal_est_secs: Option<f64>,
    statuses: &HashMap<i64, String>, stamina_nudge: bool,
) -> Option<FullSessionItem> {
    let empty_sd: HashMap<String, f64> = HashMap::new();
    let empty_sr: HashMap<String, f64> = HashMap::new();
    pick_fs_budget_with_skills(
        blk, role, tacc, rp, req_sk, want_ln, tdan, fb_sr, excl, used, dism, blocked,
        meta, styles, sr100, dans, lazer, rows, seed, min_len, max_len, max_est_secs, ideal_est_secs,
        statuses, stamina_nudge, &empty_sd, &empty_sr,
    )
}

fn resolve_dan_at_rate(
    dans: &HashMap<(i64, i32), DanEstimateRecord>,
    beatmap_id: i64,
    rate_pct: i32,
    ln_percent: f64,
) -> Option<(f64, bool, String)> {
    if rate_pct != 100 {
        // Strict: for rate_pct != 100 NEVER fall back to 100% + 0.055 approximation.
        let d_exact = dans.get(&(beatmap_id, rate_pct))?;
        let (v, l, _) = resolve_dan_entry(d_exact, ln_percent);
        return if v > 0.0 {
            Some((v, l, dan_label_from_num(v, l)))
        } else {
            None
        };
    }
    let d100 = dans.get(&(beatmap_id, 100))?;
    let (v, l, n) = resolve_dan_entry(d100, ln_percent);
    if v > 0.0 {
        Some((v, l, n))
    } else {
        None
    }
}

struct LazyDanCtx<'a> {
    db: &'a Database,
    osu_cache_dir: Option<&'a Path>,
    osu_paths: &'a HashMap<i64, String>,
    dans: &'a mut HashMap<(i64, i32), DanEstimateRecord>,
    budget: usize,
}

const PUSH_LAZY_DAN_BUDGET_PER_SLOT: usize = 10;

fn resolve_item_rate_sr(
    db: &Database,
    beatmap_id: i64,
    rate_pct: i32,
    fallback_sr100: f64,
) -> f64 {
    if rate_pct == 100 || rate_pct <= 0 {
        return fallback_sr100;
    }
    if let Ok(Some(m)) = db.get_beatmap_rate_metrics(beatmap_id, rate_pct) {
        if m.rosu_sr > 0.0 {
            return m.rosu_sr;
        }
    }
    if let Ok(Some(bm)) = db.get_beatmap(beatmap_id) {
        if !bm.osu_file_path.is_empty() {
            if let Ok(m) = crate::player_profiler::ensure_rate_metrics_from_osu_path(
                db,
                beatmap_id,
                &bm.osu_file_path,
                rate_pct,
            ) {
                if m.rosu_sr > 0.0 {
                    return m.rosu_sr;
                }
            }
        }
    }
    fallback_sr100
}

fn apply_rate_sr_to_fs_items(db: &Database, items: &mut [FullSessionItem]) {
    for it in items {
        if it.target_rate_pct != 100 {
            it.rosu_sr = resolve_item_rate_sr(db, it.beatmap_id, it.target_rate_pct, it.rosu_sr);
        }
    }
}

pub(crate) fn has_rate_token(text: &str) -> bool {
    const RATES: [&str; 15] = [
        "1.05", "1.10", "1.15", "1.20", "1.25",
        "1.30", "1.35", "1.40", "1.45", "1.50",
        "1.1", "1.2", "1.3", "1.4", "1.5",
    ];
    has_any_token_from(text, &RATES)
}

pub(crate) fn has_downrate_token(text: &str) -> bool {
    const DOWN_RATES: [&str; 9] = [
        "0.70", "0.75", "0.80", "0.85", "0.90", "0.95",
        "0.7", "0.8", "0.9",
    ];
    has_any_token_from(text, &DOWN_RATES)
}

fn has_any_token_from(text: &str, rates: &[&str]) -> bool {
    let is_rate_x = |c: char| matches!(c, 'x' | 'X' | '×');
    let is_blocking = |c: char| c.is_alphanumeric() || c == '.';

    for rate in rates {
        let mut search_from = 0usize;
        while let Some(rel) = text[search_from..].find(rate) {
            let start = search_from + rel;
            let end = start + rate.len();

            let prev_char = text[..start].chars().next_back();
            let before_tok = match prev_char {
                Some(c) if is_rate_x(c) => text[..start - c.len_utf8()].chars().next_back(),
                other => other,
            };

            let next_char = text[end..].chars().next();
            let after_tok = match next_char {
                Some(c) if is_rate_x(c) => text[end + c.len_utf8()..].chars().next(),
                other => other,
            };

            let left_ok = before_tok.map_or(true, |c| !is_blocking(c));
            let right_ok = after_tok.map_or(true, |c| !is_blocking(c));
            if left_ok && right_ok {
                return true;
            }
            search_from = start + 1;
        }
    }
    false
}

pub(crate) fn is_already_rated_or_marathon(version: &str, title: &str) -> bool {
    let v = version.to_ascii_lowercase();
    let t = title.to_ascii_lowercase();
    v.contains("marathon") || t.contains("marathon") || has_rate_token(&v) || has_rate_token(&t)
}

pub(crate) fn is_already_rated_any_or_marathon(version: &str, title: &str) -> bool {
    let v = version.to_ascii_lowercase();
    let t = title.to_ascii_lowercase();
    v.contains("marathon")
        || t.contains("marathon")
        || has_rate_token(&v)
        || has_rate_token(&t)
        || has_downrate_token(&v)
        || has_downrate_token(&t)
}

fn has_non_standard_od_or_rate_tag(version: &str, title: &str) -> bool {
    let v = version.to_ascii_lowercase();
    let t = title.to_ascii_lowercase();
    is_already_rated_or_marathon(&v, &t)
        || v.contains("od9")
        || v.contains("od9.5")
        || v.contains("od10")
        || v.contains("0.85x")
        || v.contains("0.9x")
        || v.contains("0.95x")
}

#[allow(clippy::too_many_arguments)]
fn pick_fs_budget_with_skills(
    blk: &str, role: &str, tacc: f64, rp: i32, req_sk: Option<&str>, want_ln: bool, tdan: f64, fb_sr: f64,
    excl: Option<i64>, used: &HashSet<i64>, dism: &HashSet<i64>, blocked: &HashSet<i64>,
    meta: &[CachedMapAnalysis], styles: &HashMap<i64, String>, sr100: &HashMap<i64, f64>,
    dans: &HashMap<(i64, i32), DanEstimateRecord>, lazer: &HashSet<i64>, rows: &[(i64, i32, f64)], seed: usize,
    min_len: i64, max_len: i64, max_est_secs: Option<f64>, ideal_est_secs: Option<f64>,
    statuses: &HashMap<i64, String>, stamina_nudge: bool, skill_dans: &HashMap<String, f64>,
    skill_srs: &HashMap<String, f64>,
) -> Option<FullSessionItem> {
    let empty_ids = HashSet::new();
    pick_fs_budget_with_ids(
        blk, role, tacc, rp, req_sk, want_ln, tdan, fb_sr, excl, used, &empty_ids, dism, blocked,
        meta, styles, sr100, dans, lazer, rows, seed, min_len, max_len, max_est_secs, ideal_est_secs,
        statuses, stamina_nudge, skill_dans, skill_srs,
    )
}

#[allow(clippy::too_many_arguments)]
fn pick_fs_budget_with_ids(
    blk: &str, role: &str, tacc: f64, rp: i32, req_sk: Option<&str>, want_ln: bool, tdan: f64, fb_sr: f64,
    excl: Option<i64>, used: &HashSet<i64>, used_ids: &HashSet<i64>, dism: &HashSet<i64>, blocked: &HashSet<i64>,
    meta: &[CachedMapAnalysis], styles: &HashMap<i64, String>, sr100: &HashMap<i64, f64>,
    dans: &HashMap<(i64, i32), DanEstimateRecord>, lazer: &HashSet<i64>, rows: &[(i64, i32, f64)], seed: usize,
    min_len: i64, max_len: i64, max_est_secs: Option<f64>, ideal_est_secs: Option<f64>,
    statuses: &HashMap<i64, String>, stamina_nudge: bool, skill_dans: &HashMap<String, f64>,
    skill_srs: &HashMap<String, f64>,
) -> Option<FullSessionItem> {
    let empty_traps = HashSet::new();
    pick_fs_budget_with_stamina(
        blk, role, tacc, rp, req_sk, want_ln, tdan, fb_sr, excl, used, used_ids, dism, blocked,
        meta, styles, sr100, dans, lazer, rows, seed, min_len, max_len, max_est_secs, ideal_est_secs,
        statuses, stamina_nudge, skill_dans, skill_srs, &empty_traps,
    )
}

#[allow(clippy::too_many_arguments)]
fn pick_fs_budget_with_stamina(
    blk: &str, role: &str, tacc: f64, rp: i32, req_sk: Option<&str>, want_ln: bool, tdan: f64, fb_sr: f64,
    excl: Option<i64>, used: &HashSet<i64>, used_ids: &HashSet<i64>, dism: &HashSet<i64>, blocked: &HashSet<i64>,
    meta: &[CachedMapAnalysis], styles: &HashMap<i64, String>, sr100: &HashMap<i64, f64>,
    dans: &HashMap<(i64, i32), DanEstimateRecord>, lazer: &HashSet<i64>, rows: &[(i64, i32, f64)], seed: usize,
    min_len: i64, max_len: i64, max_est_secs: Option<f64>, ideal_est_secs: Option<f64>,
    statuses: &HashMap<i64, String>, stamina_nudge: bool, skill_dans: &HashMap<String, f64>,
    skill_srs: &HashMap<String, f64>, stamina_trap_ids: &HashSet<i64>,
) -> Option<FullSessionItem> {
    pick_fs_budget_core(
        blk, role, tacc, rp, req_sk, want_ln, tdan, fb_sr, excl, used, used_ids, dism, blocked,
        meta, styles, sr100, dans, lazer, rows, seed, min_len, max_len, max_est_secs, ideal_est_secs,
        statuses, stamina_nudge, skill_dans, skill_srs, stamina_trap_ids,
        &[0.0_f64, 0.50, 1.05, 1.75], None,
    )
}

fn compute_push_target_dan(bdan: f64, sk_d: f64, fs_adapt: f64) -> f64 {
    let step = (0.75 + fs_adapt * 0.30).clamp(0.45, 1.35);
    // Keep the global outlier cap for balanced styles, but never clamp Push below
    // a genuinely strong focused style's own Push floor (sk_d + 0.35).
    let base_cap = bdan + 1.15;
    let style_floor = sk_d + 0.35;
    (bdan.max(sk_d) + step).min(base_cap.max(style_floor))
}

#[allow(clippy::too_many_arguments)]
fn pick_fs_budget_core(
    blk: &str, role: &str, tacc: f64, rp: i32, req_sk: Option<&str>, want_ln: bool, tdan: f64, fb_sr: f64,
    excl: Option<i64>, used: &HashSet<i64>, used_ids: &HashSet<i64>, dism: &HashSet<i64>, blocked: &HashSet<i64>,
    meta: &[CachedMapAnalysis], styles: &HashMap<i64, String>, sr100: &HashMap<i64, f64>,
    dans: &HashMap<(i64, i32), DanEstimateRecord>, lazer: &HashSet<i64>, rows: &[(i64, i32, f64)], seed: usize,
    min_len: i64, max_len: i64, max_est_secs: Option<f64>, ideal_est_secs: Option<f64>,
    statuses: &HashMap<i64, String>, stamina_nudge: bool, skill_dans: &HashMap<String, f64>,
    skill_srs: &HashMap<String, f64>, stamina_trap_ids: &HashSet<i64>,
    widen_steps: &[f64], recent_set_ts: Option<&HashMap<i64, i64>>,
) -> Option<FullSessionItem> {
    pick_fs_budget_core_inner(
        blk, role, tacc, rp, req_sk, want_ln, tdan, fb_sr,
        excl, used, used_ids, dism, blocked,
        meta, styles, sr100, dans, lazer, rows, seed,
        min_len, max_len, max_est_secs, ideal_est_secs,
        statuses, stamina_nudge, skill_dans, skill_srs, stamina_trap_ids,
        widen_steps, recent_set_ts, None,
    )
}

#[allow(clippy::too_many_arguments)]
fn pick_fs_budget_core_with_lazy(
    blk: &str, role: &str, tacc: f64, rp: i32, req_sk: Option<&str>, want_ln: bool, tdan: f64, fb_sr: f64,
    excl: Option<i64>, used: &HashSet<i64>, used_ids: &HashSet<i64>, dism: &HashSet<i64>, blocked: &HashSet<i64>,
    meta: &[CachedMapAnalysis], styles: &HashMap<i64, String>, sr100: &HashMap<i64, f64>,
    lazer: &HashSet<i64>, rows: &[(i64, i32, f64)], seed: usize,
    min_len: i64, max_len: i64, max_est_secs: Option<f64>, ideal_est_secs: Option<f64>,
    statuses: &HashMap<i64, String>, stamina_nudge: bool, skill_dans: &HashMap<String, f64>,
    skill_srs: &HashMap<String, f64>, stamina_trap_ids: &HashSet<i64>,
    widen_steps: &[f64], recent_set_ts: Option<&HashMap<i64, i64>>,
    lazy_dan: &mut LazyDanCtx<'_>,
) -> Option<FullSessionItem> {
    let empty_dans: HashMap<(i64, i32), DanEstimateRecord> = HashMap::new();
    pick_fs_budget_core_inner(
        blk, role, tacc, rp, req_sk, want_ln, tdan, fb_sr,
        excl, used, used_ids, dism, blocked,
        meta, styles, sr100, &empty_dans, lazer, rows, seed,
        min_len, max_len, max_est_secs, ideal_est_secs,
        statuses, stamina_nudge, skill_dans, skill_srs, stamina_trap_ids,
        widen_steps, recent_set_ts, Some(lazy_dan),
    )
}

#[allow(clippy::too_many_arguments)]
fn pick_fs_budget_core_inner(
    blk: &str, role: &str, tacc: f64, rp: i32, req_sk: Option<&str>, want_ln: bool, tdan: f64, fb_sr: f64,
    excl: Option<i64>, used: &HashSet<i64>, used_ids: &HashSet<i64>, dism: &HashSet<i64>, blocked: &HashSet<i64>,
    meta: &[CachedMapAnalysis], styles: &HashMap<i64, String>, sr100: &HashMap<i64, f64>,
    dans_ro: &HashMap<(i64, i32), DanEstimateRecord>, lazer: &HashSet<i64>, rows: &[(i64, i32, f64)], seed: usize,
    min_len: i64, max_len: i64, max_est_secs: Option<f64>, ideal_est_secs: Option<f64>,
    statuses: &HashMap<i64, String>, stamina_nudge: bool, skill_dans: &HashMap<String, f64>,
    skill_srs: &HashMap<String, f64>, stamina_trap_ids: &HashSet<i64>,
    widen_steps: &[f64], recent_set_ts: Option<&HashMap<i64, i64>>,
    mut lazy_dan: Option<&mut LazyDanCtx<'_>>,
) -> Option<FullSessionItem> {
    let mut pool: Vec<(i64, f64, FullSessionItem)> = Vec::new();
    let eval_candidate = |c: &CachedMapAnalysis,
                          w: f64,
                          dans: &HashMap<(i64, i32), DanEstimateRecord>|
     -> Option<(i64, f64, FullSessionItem)> {
        if Some(c.beatmap_id) == excl || used_ids.contains(&c.beatmap_id) || c.title.trim().is_empty() { return None; }
        if c.beatmapset_id > 0 && used.contains(&c.beatmapset_id) { return None; }
        if dism.contains(&c.beatmap_id) || blocked.contains(&c.beatmap_id) { return None; }
        if c.title.to_ascii_lowercase().contains("vibro") || c.version.to_ascii_lowercase().contains("vibro") { return None; }
        let eff_st = statuses.get(&c.beatmap_id).filter(|s| !s.is_empty()).map(|s| s.as_str()).unwrap_or(c.status.as_str());
        let eff_st_low = eff_st.to_ascii_lowercase();
        let is_ranked = matches!(eff_st_low.as_str(), "ranked" | "approved" | "1" | "2");
        let is_loved = matches!(eff_st_low.as_str(), "loved" | "4");
        if !is_ranked && !is_loved { return None; }
        if c.total_length < min_len || c.total_length > max_len { return None; }
        // Hard brake on uprated Push charts: no marathons, no stacking rate, no high-BPM boost.
        if rp > 100 {
            if c.total_length > 195 { return None; }
            if c.bpm > 230.0 || c.bpm * ((rp as f64) / 100.0) > 245.0 { return None; }
            if is_already_rated_or_marathon(&c.version, &c.title) { return None; }
        }
        let est = fs_est_secs(c.total_length, rp);
        if let Some(max_e) = max_est_secs {
            if est > max_e { return None; }
        }
        if c.bpm * ((rp as f64) / 100.0) > 275.0 { return None; }
        let sk = classify_skill_with_dan(c, styles.get(&c.beatmap_id).map(|x| x.as_str()), dans.get(&(c.beatmap_id, rp)).or_else(|| dans.get(&(c.beatmap_id, 100))));
        if sk == "sv" { return None; }
        if let Some(req) = req_sk {
            if sk != req || (!want_ln && c.ln_percent > (if w < 0.8 { 28.0 } else { 36.0 })) { return None; }
        } else if !want_ln && c.ln_percent > 28.0 { return None; }
        let sr = sr100.get(&c.beatmap_id).copied().unwrap_or(c.star_rating);
        if sr <= 0.5 { return None; }
        let style_sr_opt = skill_srs.get(&sk).copied();
        let already_rated = is_already_rated_or_marathon(&c.version, &c.title);
        // Very loose SR safety fuse ONLY to catch extreme dan-calc underestimates (never drives sorting/selection).
        if blk == "finisher" || blk == "weakness" {
            let base_sr = style_sr_opt.unwrap_or(fb_sr);
            if sr > base_sr + 0.95 { return None; }
        } else if blk == "push" {
            let base_sr = style_sr_opt.unwrap_or(fb_sr - 0.50);
            if sr > base_sr + 1.00 { return None; }
        }
        let di = resolve_dan_at_rate(dans, c.beatmap_id, rp, c.ln_percent);
        // For rp > 100, NEVER admit candidates without an exact real Dan estimate for rp.
        if rp > 100 && di.is_none() {
            return None;
        }
        let (dv_o, is_ln, dlbl) = match di {
            Some((v, l, lbl)) => (Some(v), l, Some(lbl)),
            None => (None, sk == "ln", None),
        };
        let sk_c_opt = skill_dans.get(&sk).copied();
        let eff_tdan = if blk == "push" {
            sk_c_opt
                .map(|sk_c| {
                    let global_ref = if req_sk == Some(sk.as_str()) {
                        tdan.max(sk_c + 0.35)
                    } else {
                        tdan
                    };
                    (sk_c + 0.65).min(global_ref)
                })
                .unwrap_or(tdan)
        } else if blk == "weakness" {
            sk_c_opt
                .map(|sk_c| sk_c.min(tdan))
                .unwrap_or(tdan)
        } else if blk == "finisher" {
            sk_c_opt
                .map(|sk_c| (sk_c - 0.35).min(tdan))
                .unwrap_or(tdan)
        } else {
            tdan
        };
        let pen = if let Some(dv) = dv_o {
            if let Some(sk_c) = sk_c_opt {
                if blk == "push" {
                    // Ceiling is bounded by BOTH the map's own style skill_dan and the global Push target (tdan).
                    let extra_cap = if sk == "cj" && req_sk != Some("cj") {
                        0.45
                    } else if req_sk.is_none() {
                        0.70
                    } else {
                        0.85
                    };
                    if dv > sk_c + extra_cap { return None; }
                    let global_ceil = if req_sk == Some(sk.as_str()) {
                        tdan.max(sk_c + 0.35) + 0.55
                    } else {
                        tdan + 0.55
                    };
                    if dv > global_ceil { return None; }
                    // Keep fallback PUSH near the global Push target so weak styles never drop below Fokus dnia.
                    if req_sk.is_none() && dv < tdan - 0.55 { return None; }
                    // Keep PUSH strictly above TRENING upper bound (sk_c + 0.30).
                    if dv < sk_c + 0.35 { return None; }
                } else if blk == "weakness" {
                    // Purely Dan-based ceiling so Training (96%) never enters Push territory (+0.30..+0.85 Dan).
                    if dv > sk_c + 0.30 { return None; }
                    if already_rated && dv > sk_c + 0.15 { return None; }
                } else if blk == "finisher" {
                    if dv > sk_c - 0.10 { return None; }
                    if dv > eff_tdan + 0.15 { return None; }
                }
            }
            if (want_ln && !is_ln && c.ln_percent < 45.0) || (!want_ln && is_ln && c.ln_percent >= 45.0) || (dv - eff_tdan).abs() > 0.45 + w { return None; }
            (dv - eff_tdan).abs() * 22.0
        } else {
            let adj = sr * ((rp as f64) / 100.0).powf(0.85);
            if (adj - fb_sr).abs() > 0.65 + w { return None; }
            (adj - fb_sr).abs() * 20.0 + 8.0
        };
        let len_pen = match ideal_est_secs {
            Some(ideal) => ((est - ideal).abs() / 60.0) * 3.5,
            None => 0.0,
        };
        let ok = rows.iter().any(|&(id, r, _)| id == c.beatmap_id && r >= rp);
        let in_l = lazer.contains(&c.beatmap_id);
        let stam_bonus = if stamina_nudge && (blk == "push" || blk == "finisher" || blk == "weakness") {
            let mut sb = if blk == "push" || blk == "finisher" {
                if c.total_length >= 180 { 8.5 }
                else if c.total_length >= 140 { 6.0 }
                else if c.total_length < 110 { -4.0 }
                else { 0.0 }
            } else {
                0.0
            };
            if let Some(d_rec) = dans.get(&(c.beatmap_id, rp)).or_else(|| dans.get(&(c.beatmap_id, 100))) {
                let sh = map_stamina_share(&d_rec.msd_json);
                if sh >= 0.98 { sb += 7.5; }
                else if sh >= 0.90 { sb += 4.0; }
            }
            if stamina_trap_ids.contains(&c.beatmap_id) {
                sb += 6.5;
            }
            sb
        } else {
            0.0
        };
        let status_bonus = if is_ranked {
            if blk == "finisher" || blk == "push" { 7.0 } else { 6.0 }
        } else if has_non_standard_od_or_rate_tag(&c.version, &c.title) {
            if blk == "weakness" { -14.0 } else { -10.0 }
        } else if blk == "weakness" {
            -8.0
        } else {
            -2.0
        };
        let rated_pen = if blk == "weakness" && already_rated && is_ranked { 8.0 } else { 0.0 };
        let style_flow_pen = if blk == "finisher" && sk == "cj" && req_sk != Some("cj") {
            25.0
        } else {
            0.0
        };
        let q = ((c.play_count.max(1) as f64).log10() * 2.2).min(14.0) + if ok { -28.0 } else { 14.0 } + if in_l { 6.0 } else { 0.0 } + if dv_o.is_some() { 8.0 } else { 0.0 } + stam_bonus + status_bonus - rated_pen - style_flow_pen;
        let last_ts = recent_set_ts
            .and_then(|m| if c.beatmapset_id > 0 { m.get(&c.beatmapset_id).copied() } else { None })
            .unwrap_or(0);
        Some((last_ts, q - pen - len_pen, FullSessionItem {
            block: blk.to_string(), beatmap_id: c.beatmap_id, beatmapset_id: c.beatmapset_id,
            role: role.to_string(), target_acc: tacc, target_rate_pct: rp, skill: sk, dan_label: dlbl,
            status: eff_st.to_string(), rosu_sr: sr, bpm: c.bpm, ln_percent: c.ln_percent,
            total_length: c.total_length, in_lazer_library: in_l, played: false, manual_done: false,
            meta: cache_to_meta(c),
            display_style: Some(crate::dan_engine::resolve_display_style(
                styles.get(&c.beatmap_id).map(|s| s.as_str()).unwrap_or(&c.style_label),
                c.ln_percent / 100.0,
                dans.get(&(c.beatmap_id, rp)).or_else(|| if rp != 100 { dans.get(&(c.beatmap_id, 100)) } else { None }),
                false,
            )),
        }))
    };

    for &w in widen_steps {
        {
            let dans_cur = match lazy_dan.as_deref() {
                Some(ctx) => &*ctx.dans,
                None => dans_ro,
            };
            for c in meta {
                if let Some(entry) = eval_candidate(c, w, dans_cur) {
                    pool.push(entry);
                }
            }
        }
        // For rp > 100, lazily compute real Dan on up to `budget` best local-.osu candidates
        // when we don't yet have enough cached exact-rate matches.
        if rp > 100 && pool.len() < 4 {
            if let Some(ctx) = lazy_dan.as_deref_mut() {
                if ctx.budget > 0 {
                    let mut deferred: Vec<(i64, f64, &CachedMapAnalysis)> = Vec::new();
                    for c in meta {
                        if ctx.dans.contains_key(&(c.beatmap_id, rp)) { continue; }
                        if Some(c.beatmap_id) == excl || used_ids.contains(&c.beatmap_id) || c.title.trim().is_empty() { continue; }
                        if c.beatmapset_id > 0 && used.contains(&c.beatmapset_id) { continue; }
                        if dism.contains(&c.beatmap_id) || blocked.contains(&c.beatmap_id) { continue; }
                        if c.title.to_ascii_lowercase().contains("vibro") || c.version.to_ascii_lowercase().contains("vibro") { continue; }
                        let eff_st = statuses.get(&c.beatmap_id).filter(|s| !s.is_empty()).map(|s| s.as_str()).unwrap_or(c.status.as_str());
                        let eff_st_low = eff_st.to_ascii_lowercase();
                        let is_ranked = matches!(eff_st_low.as_str(), "ranked" | "approved" | "1" | "2");
                        let is_loved = matches!(eff_st_low.as_str(), "loved" | "4");
                        if !is_ranked && !is_loved { continue; }
                        if c.total_length < min_len || c.total_length > max_len || c.total_length > 195 { continue; }
                        if c.bpm > 230.0 || c.bpm * ((rp as f64) / 100.0) > 245.0 { continue; }
                        if is_already_rated_or_marathon(&c.version, &c.title) { continue; }
                        let est = fs_est_secs(c.total_length, rp);
                        if let Some(max_e) = max_est_secs {
                            if est > max_e { continue; }
                        }
                        let sk = classify_skill_with_dan(c, styles.get(&c.beatmap_id).map(|x| x.as_str()), ctx.dans.get(&(c.beatmap_id, 100)));
                        if sk == "sv" { continue; }
                        if let Some(req) = req_sk {
                            if sk != req || (!want_ln && c.ln_percent > (if w < 0.8 { 28.0 } else { 36.0 })) { continue; }
                        } else if !want_ln && c.ln_percent > 28.0 { continue; }
                        let sr = sr100.get(&c.beatmap_id).copied().unwrap_or(c.star_rating);
                        if sr <= 0.5 { continue; }
                        let style_sr_opt = skill_srs.get(&sk).copied();
                        let base_sr = style_sr_opt.unwrap_or(fb_sr - 0.50);
                        if sr > base_sr + 1.00 { continue; }
                        let Some(d100) = ctx.dans.get(&(c.beatmap_id, 100)) else { continue; };
                        let (d100_v, is_ln100, _) = resolve_dan_entry(d100, c.ln_percent);
                        if d100_v <= 0.0 { continue; }
                        if (want_ln && !is_ln100 && c.ln_percent < 45.0) || (!want_ln && is_ln100 && c.ln_percent >= 45.0) { continue; }
                        let sk_c_opt = skill_dans.get(&sk).copied();
                        let eff_tdan = if blk == "push" {
                            sk_c_opt
                                .map(|sk_c| {
                                    let global_ref = if req_sk == Some(sk.as_str()) {
                                        tdan.max(sk_c + 0.35)
                                    } else {
                                        tdan
                                    };
                                    (sk_c + 0.65).min(global_ref)
                                })
                                .unwrap_or(tdan)
                        } else {
                            tdan
                        };
                        if let Some(sk_c) = sk_c_opt {
                            let extra_cap = if sk == "cj" && req_sk != Some("cj") {
                                0.45
                            } else if req_sk.is_none() {
                                0.70
                            } else {
                                0.85
                            };
                            if d100_v > sk_c + extra_cap { continue; }
                            if d100_v < sk_c - 0.85 { continue; }
                        }
                        let raw_path = ctx.osu_paths.get(&c.beatmap_id).map(|s| s.as_str()).unwrap_or("");
                        if crate::osu_parser::resolve_osu_file_path(c.beatmap_id, raw_path, ctx.osu_cache_dir).is_none() {
                            continue;
                        }
                        let expected_est = d100_v + ((rp - 100) as f64) * 0.14;
                        let prox_pen = (expected_est - eff_tdan).abs() * 20.0;
                        let ok = rows.iter().any(|&(id, r, _)| id == c.beatmap_id && r >= rp);
                        let pop = ((c.play_count.max(1) as f64).log10() * 2.2).min(14.0);
                        let score = pop + if ok { -28.0 } else { 14.0 } + if is_ranked { 7.0 } else { -2.0 } - prox_pen;
                        let last_ts = recent_set_ts
                            .and_then(|m| if c.beatmapset_id > 0 { m.get(&c.beatmapset_id).copied() } else { None })
                            .unwrap_or(0);
                        deferred.push((last_ts, score, c));
                    }
                    deferred.sort_by(|a, b| {
                        a.0.cmp(&b.0)
                            .then_with(|| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal))
                    });
                    for (_, _, c) in deferred {
                        if ctx.budget == 0 { break; }
                        let raw_path = ctx.osu_paths.get(&c.beatmap_id).map(|s| s.as_str()).unwrap_or("");
                        if crate::dan_engine::get_or_compute_dan(
                            ctx.db,
                            c.beatmap_id,
                            raw_path,
                            ctx.osu_cache_dir,
                            rp,
                            None,
                            ctx.dans,
                            &mut ctx.budget,
                        )
                        .is_some()
                        {
                            if let Some(entry) = eval_candidate(c, w, ctx.dans) {
                                pool.push(entry);
                            }
                        }
                    }
                }
            }
        }
        if !pool.is_empty() {
            let max_pick = if blk == "finisher" { 24 } else if ideal_est_secs.is_some() { 4 } else { 8 };
            if recent_set_ts.is_some() {
                pool.sort_by(|a, b| {
                    a.0.cmp(&b.0)
                        .then_with(|| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal))
                });
                let oldest_ts = pool[0].0;
                let oldest_n = pool.iter().take_while(|x| x.0 == oldest_ts).count().min(max_pick);
                return Some(pool.into_iter().nth(seed % oldest_n).unwrap().2);
            }
            pool.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
            let n = pool.len().min(max_pick);
            return Some(pool.into_iter().nth(seed % n).unwrap().2);
        }
    }
    None
}

#[allow(dead_code, clippy::too_many_arguments)]
fn pick_fs(
    blk: &str, role: &str, tacc: f64, rp: i32, req_sk: Option<&str>, want_ln: bool, tdan: f64, fb_sr: f64,
    excl: Option<i64>, used: &HashSet<i64>, dism: &HashSet<i64>, blocked: &HashSet<i64>,
    meta: &[CachedMapAnalysis], styles: &HashMap<i64, String>, sr100: &HashMap<i64, f64>,
    dans: &HashMap<(i64, i32), DanEstimateRecord>, lazer: &HashSet<i64>, rows: &[(i64, i32, f64)], seed: usize,
) -> Option<FullSessionItem> {
    let max_len = if blk == "finisher" { 210 } else { 290 };
    let empty_st: HashMap<i64, String> = HashMap::new();
    pick_fs_budget(
        blk, role, tacc, rp, req_sk, want_ln, tdan, fb_sr, excl, used, dism, blocked,
        meta, styles, sr100, dans, lazer, rows, seed, 65, max_len, None, None, &empty_st, false,
    )
}
fn load_fs_ctx_db(db: &Database) -> Result<(Vec<CachedMapAnalysis>, HashSet<i64>, Vec<(i64, i32, f64)>, HashMap<i64, f64>, HashMap<(i64, i32), DanEstimateRecord>, HashMap<i64, String>, HashSet<i64>, HashSet<i64>), String> {
    let meta = db.list_all_cached_meta().map_err(|e| format!("Blad katalogu: {e}"))?;
    let dism = db.get_manually_dismissed_beatmap_ids().unwrap_or_default();
    let rows = db.get_passed_scores_rate_acc().unwrap_or_default();
    let mut sr100 = HashMap::new();
    for m in db.list_all_beatmap_rate_metrics().unwrap_or_default() { if m.rate_pct == 100 && m.rosu_sr > 0.0 { sr100.insert(m.beatmap_id, m.rosu_sr); } }
    let mut dans = HashMap::new();
    if let Ok(ad) = db.list_all_dan_estimates() { for r in ad { dans.insert((r.beatmap_id, r.rate_pct), r); } }
    let (mut styles, mut lazer, mut blocked) = (HashMap::new(), HashSet::new(), HashSet::new());
    if let Ok(bms) = db.list_beatmaps() {
        for bm in bms {
            styles.insert(bm.beatmap_id, bm.dominant_style.clone());
            if bm.in_lazer_library { lazer.insert(bm.beatmap_id); }
            if bm.is_vibro_base || bm.has_bpm_gimmick || bm.dominant_style.eq_ignore_ascii_case("sv") { blocked.insert(bm.beatmap_id); }
        }
    }
    Ok((meta, dism, rows, sr100, dans, styles, lazer, blocked))
}

fn load_fs_ctx(state: &AppState) -> Result<(Vec<CachedMapAnalysis>, HashSet<i64>, Vec<(i64, i32, f64)>, HashMap<i64, f64>, HashMap<(i64, i32), DanEstimateRecord>, HashMap<i64, String>, HashSet<i64>, HashSet<i64>), String> {
    load_fs_ctx_db(&state.db)
}

pub fn read_full_session(state: &AppState) -> Result<Option<FullSessionPlan>, String> {
    read_full_session_inner(&state.data_dir, &state.db)
}

fn read_full_session_inner(data_dir: &Path, db: &Database) -> Result<Option<FullSessionPlan>, String> {
    let path = data_dir.join("full_session.json");
    let Some(mut s) = load_saved_fs(&path) else {
        return Ok(None);
    };
    refresh_fs(db, &mut s);
    let scores_live = db.list_player_scores().unwrap_or_default();
    let bms_live: HashMap<i64, _> = db.list_beatmaps().unwrap_or_default().into_iter().map(|b| (b.beatmap_id, b)).collect();
    let mut d_live: HashMap<(i64, i32), DanEstimateRecord> = HashMap::new();
    if let Ok(ad) = db.list_all_dan_estimates() {
        for r in ad { d_live.insert((r.beatmap_id, r.rate_pct), r); }
    }
    if let Some((rc_opt, ln_opt)) = crate::pp_push::compute_cached_dan_summary_with_cache(db, &scores_live, &bms_live, None, &mut d_live) {
        if let Some((v, lbl)) = rc_opt { s.rc_dan = v; s.rc_dan_label = lbl; }
        if let Some((v, lbl)) = ln_opt { s.ln_dan = v; s.ln_dan_label = lbl; }
    }
    s.replay_cue = load_replay_analyzer_cue(db);
    Ok(Some(s))
}

pub fn get_dan_summary(state: &AppState) -> Result<Option<DanSummary>, String> {
    get_dan_summary_inner(&state.data_dir, &state.db)
}

fn get_dan_summary_inner(data_dir: &Path, db: &Database) -> Result<Option<DanSummary>, String> {
    let scores_live = db.list_player_scores().unwrap_or_default();
    let bms_live: HashMap<i64, _> = db.list_beatmaps().unwrap_or_default().into_iter().map(|b| (b.beatmap_id, b)).collect();
    let mut d_live: HashMap<(i64, i32), DanEstimateRecord> = HashMap::new();
    if let Ok(ad) = db.list_all_dan_estimates() {
        for r in ad { d_live.insert((r.beatmap_id, r.rate_pct), r); }
    }
    let saved = load_saved_fs(&data_dir.join("full_session.json"));
    let (mut rc_dan, mut rc_dan_label, mut ln_dan, mut ln_dan_label) = match saved {
        Some(ref p) => (p.rc_dan, p.rc_dan_label.clone(), p.ln_dan, p.ln_dan_label.clone()),
        None => (0.0, String::new(), 0.0, String::new()),
    };
    if let Some((rc_opt, ln_opt)) = crate::pp_push::compute_cached_dan_summary_with_cache(db, &scores_live, &bms_live, None, &mut d_live) {
        if let Some((v, lbl)) = rc_opt { rc_dan = v; rc_dan_label = lbl; }
        if let Some((v, lbl)) = ln_opt { ln_dan = v; ln_dan_label = lbl; }
    }
    if rc_dan > 0.0 || ln_dan > 0.0 {
        Ok(Some(DanSummary { rc_dan, rc_dan_label, ln_dan, ln_dan_label }))
    } else {
        Ok(None)
    }
}

pub fn get_or_build_full_session(
    state: &AppState,
    len: Option<String>,
    ov_in: Option<String>,
    force: bool,
    sync_succeeded: bool,
) -> Result<FullSessionPlan, String> {
    get_or_build_full_session_inner(&state.data_dir, &state.db, len, ov_in, force, sync_succeeded)
}

fn get_or_build_full_session_inner(
    data_dir: &Path,
    db: &Database,
    len: Option<String>,
    ov_in: Option<String>,
    force: bool,
    sync_succeeded: bool,
) -> Result<FullSessionPlan, String> {
    let path = data_dir.join("full_session.json");
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let mode = norm_len(len.as_deref());
    let ov = ov_in.as_deref().map(|s| s.trim().to_ascii_lowercase()).filter(|s| TRAINABLE_SKILLS.contains(&s.as_str()));
    let prev_saved = load_saved_fs(&path);
    if !force {
        if let Some(mut s) = prev_saved.clone() {
            let len_ok = len.is_none() || s.length_mode == mode;
            let ov_ok = ov_in.is_none() || s.focus_override == ov;
            if s.created_date == today && len_ok && ov_ok && !s.items.is_empty() && !s.priorities.is_empty() {
                if sync_succeeded {
                    let _ = settle_pending_fs_after_sync(data_dir, db);
                }
                record_adaptive_from_fs(data_dir, db, &s);
                sync_adaptive_from_all_scores(data_dir, db);
                refresh_fs(db, &mut s);
                // Keep displayed RC/LN Dan synced with the live SQLite Dan cache (no disk I/O).
                let scores_live = db.list_player_scores().unwrap_or_default();
                let bms_live: HashMap<i64, _> = db.list_beatmaps().unwrap_or_default().into_iter().map(|b| (b.beatmap_id, b)).collect();
                let mut d_live: HashMap<(i64, i32), DanEstimateRecord> = HashMap::new();
                if let Ok(ad) = db.list_all_dan_estimates() { for r in ad { d_live.insert((r.beatmap_id, r.rate_pct), r); } }
                if let Some((rc_opt, ln_opt)) = crate::pp_push::compute_cached_dan_summary_with_cache(db, &scores_live, &bms_live, None, &mut d_live) {
                    if let Some((v, lbl)) = rc_opt { s.rc_dan = v; s.rc_dan_label = lbl; }
                    if let Some((v, lbl)) = ln_opt { s.ln_dan = v; s.ln_dan_label = lbl; }
                }
                s.replay_cue = load_replay_analyzer_cue(db);
                return Ok(s);
            }
        }
    }
    let now = chrono::Utc::now().timestamp();
    if sync_succeeded {
        let _ = settle_pending_fs_after_sync(data_dir, db);
    }
    let mut pending_to_queue: Option<PendingFsSettlement> = None;
    if let Some(ref prev_fs) = prev_saved {
        let st_before = load_adaptive_migrated(data_dir, now).0;
        let prev_created_at = if prev_fs.created_at > 0 {
            prev_fs.created_at
        } else if st_before.fs_created_at > 0 && st_before.fs_created_date == prev_fs.created_date {
            st_before.fs_created_at
        } else {
            0
        };
        if prev_created_at > 0 && !prev_fs.items.is_empty() {
            let pending = pending_from_fs(prev_fs, prev_created_at, now);
            let _ = settle_fs_with_cutoff(data_dir, db, &pending);
            if !sync_succeeded {
                pending_to_queue = Some(pending);
            }
        }
    }
    sync_adaptive_from_all_scores(data_dir, db);
    let mut adaptive = load_adaptive_migrated(data_dir, now).0;
    adaptive.recent_fs_beatmapsets.retain(|_, &mut ts| ts >= now.saturating_sub(14 * 86_400));
    let replay_cue = load_replay_analyzer_cue(db);
    let stamina_nudge = replay_cue.as_ref().is_some_and(|c| c.stamina_nudge_active || c.stamina_weakness >= 0.25);
    let scores = db.list_player_scores().unwrap_or_default();
    let mut mmap = HashMap::new();
    for m in db.list_all_beatmap_rate_metrics().unwrap_or_default() { mmap.insert((m.beatmap_id, m.rate_pct), m); }
    let (meta, dism, rows, sr100, mut dans, styles, lazer, blocked) = load_fs_ctx_db(db)?;
    let mut beatmaps_by_id = HashMap::new();
    let mut statuses: HashMap<i64, String> = HashMap::new();
    let mut stamina_trap_ids: HashSet<i64> = HashSet::new();
    if let Ok(bms) = db.list_beatmaps() {
        for bm in bms {
            if !bm.ranked_status.is_empty() { statuses.insert(bm.beatmap_id, bm.ranked_status.clone()); }
            if bm.is_stamina_trap { stamina_trap_ids.insert(bm.beatmap_id); }
            beatmaps_by_id.insert(bm.beatmap_id, bm);
        }
    }
    let osu_cache_dir = data_dir.join("osu_cache");
    let osu_paths: HashMap<i64, String> = beatmaps_by_id
        .iter()
        .filter(|(_, b)| !b.osu_file_path.is_empty())
        .map(|(&id, b)| (id, b.osu_file_path.clone()))
        .collect();
    let last_saved_dans = prev_saved.as_ref().map(|p| (p.rc_dan, p.ln_dan));
    let real_dan_ov = crate::pp_push::compute_cached_dan_summary_with_cache(db, &scores, &beatmaps_by_id, Some(&osu_cache_dir), &mut dans);
    let replay_signals = load_replay_adaptation_signals(db, &beatmaps_by_id, &dans, now.saturating_sub(30 * 86_400));
    let (dp, skill_dans, skill_srs) = build_practice_plan_with_maps_full(
        &scores, &mmap, &dans, &meta, &styles, &lazer, &blocked, ov.clone(), now,
        Some(&adaptive), real_dan_ov, Some(&replay_signals), Some(&stamina_trap_ids),
        None, Some((db, Some(&osu_cache_dir), &osu_paths)), last_saved_dans,
    );
    let base_max_len: i64 = if mode == "short" { 240 } else if mode == "long" { 360 } else { 290 };
    let base_min_len: i64 = if mode == "short" { 65 } else { 95 };
    let push_min_len: i64 = if mode == "short" { 90 } else if mode == "long" { 135 } else { 115 };
    let mut used_cur: HashSet<i64> = HashSet::new();
    // On "+ Nowa sesja", avoid repeating today's previous session immediately without poisoning the 14d cooldown.
    if force {
        if let Some(ref prev_fs) = prev_saved {
            if prev_fs.created_date == today {
                for it in &prev_fs.items {
                    if it.beatmapset_id > 0 {
                        used_cur.insert(it.beatmapset_id);
                    }
                }
            }
        }
    }
    let prev_focus = prev_saved.as_ref().map(|s| s.focus_skill.clone());
    let mut rotated_reason: Option<String> = None;
    let fsk = if let Some(ref forced) = ov {
        forced.clone()
    } else if dp.priorities.is_empty() {
        "stream".to_string()
    } else {
        let last_sk = adaptive.last_fs_skills.last().map(|s| s.as_str());
        let avoid_sk = if force { prev_focus.as_deref().or(last_sk) } else { last_sk };
        let mut narrow_counts: HashMap<String, usize> = HashMap::new();
        for p in &dp.priorities {
            let p_ln = p.skill == "ln";
            let p_bdan = if p_ln { dp.ln_dan } else { dp.rc_dan };
            let p_wt = if p_ln { p.comfort_dan } else { p.comfort_dan.max((p_bdan - 0.35).max(1.5)) };
            let cnt = count_weakness_narrow_maps(
                &p.skill, p_ln, p_wt, p.comfort_sr,
                &used_cur, &dism, &blocked, &meta, &styles, &sr100, &dans, &statuses,
                &skill_dans, &skill_srs, base_max_len,
            );
            narrow_counts.insert(p.skill.clone(), cnt);
        }
        let chosen = choose_auto_focus_skill(&dp.priorities, &adaptive.last_fs_skills, avoid_sk, &narrow_counts);
        if avoid_sk.is_some() && avoid_sk != Some(chosen.as_str()) {
            rotated_reason = Some(format!("Rotacja: dzi\u{015b} {} (bez powt\u{00f3}rki stylu i mapset\u{00f3}w z ost. 14 dni).", skill_pretty_label(&chosen)));
        }
        chosen
    };
    let wln = fsk == "ln";
    let bdan = if wln { dp.ln_dan } else { dp.rc_dan };
    let fs_adapt = decayed_skill_offset(&adaptive, &fsk, now);
    let sk_d = dp.priorities.iter().find(|p| p.skill == fsk).map(|p| p.comfort_dan).unwrap_or(bdan + fs_adapt);
    let sk_sr = dp.priorities.iter().find(|p| p.skill == fsk).map(|p| p.comfort_sr).unwrap_or((dp.global_comfort_sr + fs_adapt * 0.42).max(1.2));
    let w_tacc = ((96.0 + fs_adapt * 0.8).clamp(95.2, 97.5) * 2.0).round() / 2.0;
    let p_tacc = ((94.0 + fs_adapt * 1.0).clamp(93.0, 96.5) * 2.0).round() / 2.0;
    let p_dan = compute_push_target_dan(bdan, sk_d, fs_adapt);
    let p_sr = dp.global_comfort_sr.max(sk_sr) + (0.50 + fs_adapt * 0.20).clamp(0.25, 0.90);
    let target_total = fs_target_secs(mode);
    let ((min_w, max_w), (min_p, max_p), (min_f, max_f)) = fs_block_limits(mode);
    let (target_w, target_p) = (target_total * 0.45, target_total * 0.35);
    let mut used_hist: HashSet<i64> = adaptive.recent_fs_beatmapsets.keys().copied().collect();
    used_hist.extend(used_cur.iter().copied());
    let mut used_ids: HashSet<i64> = HashSet::new();
    let mut items: Vec<FullSessionItem> = Vec::new();
    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as usize).unwrap_or(now as usize);
    let wt = if wln { sk_d } else { sk_d.max(((if wln { dp.ln_dan } else { dp.rc_dan }) - 0.35).max(1.5)) };

    let (mut sec_w, mut cnt_w, mut related_w_cnt) = (0.0_f64, 0usize, 0usize);
    while cnt_w < max_w && (cnt_w < min_w || sec_w + 75.0 < target_w) {
        let rem = target_w - sec_w;
        let must = cnt_w < min_w;
        let max_e = if must { None } else { Some((rem + 150.0).max(90.0)) };
        let ideal = if must { Some((rem / ((min_w - cnt_w) as f64)).clamp(90.0, 270.0)) } else if rem <= 300.0 { Some(rem.max(90.0)) } else { None };
        let min_len = if must { base_min_len } else { 65 };
        let sd = seed.wrapping_add(cnt_w * 13);
        let picked = pick_weakness_with_related_ids(
            &fsk, wln, w_tacc, wt, sk_sr, &used_hist, &used_cur, &used_ids, &dism, &blocked,
            &meta, &styles, &sr100, &dans, &lazer, &rows, sd, min_len, base_max_len,
            max_e, ideal, &statuses, stamina_nudge, &skill_dans, &skill_srs, &stamina_trap_ids,
            Some(&adaptive.recent_fs_beatmapsets),
        );
        if let Some((it, is_rel)) = picked {
            if is_rel { related_w_cnt += 1; }
            sec_w += fs_est_secs(it.total_length, it.target_rate_pct);
            used_ids.insert(it.beatmap_id);
            if it.beatmapset_id > 0 { used_cur.insert(it.beatmapset_id); used_hist.insert(it.beatmapset_id); }
            items.push(it);
            cnt_w += 1;
        } else { break; }
    }
    let osu_paths: HashMap<i64, String> = beatmaps_by_id
        .iter()
        .filter(|(_, bm)| !bm.osu_file_path.is_empty())
        .map(|(&id, bm)| (id, bm.osu_file_path.clone()))
        .collect();
    let (mut sec_p, mut cnt_p, mut has_rate_push) = (0.0_f64, 0usize, false);
    while cnt_p < max_p && (cnt_p < min_p || sec_p + 75.0 < target_p) {
        let rem = target_p - sec_p;
        let must = cnt_p < min_p;
        let want_rate = !has_rate_push && (cnt_p + 1 == max_p || (cnt_p + 1 >= min_p && rem <= 280.0));
        let rp = if want_rate { if mode == "long" { 110 } else { 105 } } else { 100 };
        let ps = Some(fsk.as_str());
        let max_e = if must { None } else { Some((rem + 150.0).max(90.0)) };
        let ideal = if must { Some((rem / ((min_p - cnt_p) as f64)).clamp(115.0, 270.0)) } else if rem <= 300.0 { Some(rem.max(115.0)) } else { None };
        let (sd1, sd2) = (seed.wrapping_add(100 + cnt_p * 17), seed.wrapping_add(200 + cnt_p * 19));
        let picked = if rp > 100 {
            let mut lazy_ctx = LazyDanCtx {
                db,
                osu_cache_dir: Some(&osu_cache_dir),
                osu_paths: &osu_paths,
                dans: &mut dans,
                budget: PUSH_LAZY_DAN_BUDGET_PER_SLOT,
            };
            pick_fs_budget_core_with_lazy("push", "push", p_tacc, rp, ps, wln, p_dan, p_sr, None, &used_hist, &used_ids, &dism, &blocked, &meta, &styles, &sr100, &lazer, &rows, sd1, push_min_len, base_max_len, max_e, ideal, &statuses, stamina_nudge, &skill_dans, &skill_srs, &stamina_trap_ids, &[0.0, 0.35, 0.70, 1.05, 1.40, 1.75], None, &mut lazy_ctx)
                .or_else(|| pick_fs_budget_core_with_lazy("push", "push", p_tacc, rp, ps, wln, p_dan, p_sr, None, &used_hist, &used_ids, &dism, &blocked, &meta, &styles, &sr100, &lazer, &rows, sd1, 90, base_max_len, max_e, ideal, &statuses, stamina_nudge, &skill_dans, &skill_srs, &stamina_trap_ids, &[0.0, 0.35, 0.70, 1.05, 1.40, 1.75], None, &mut lazy_ctx))
        } else {
            None
        }
            .or_else(|| pick_fs_budget_with_stamina("push", "push", p_tacc, 100, ps, wln, p_dan, p_sr, None, &used_hist, &used_ids, &dism, &blocked, &meta, &styles, &sr100, &dans, &lazer, &rows, sd2, push_min_len, base_max_len, max_e, ideal, &statuses, stamina_nudge, &skill_dans, &skill_srs, &stamina_trap_ids))
            .or_else(|| pick_fs_budget_with_stamina("push", "push", p_tacc, 100, None, wln, p_dan, p_sr, None, &used_hist, &used_ids, &dism, &blocked, &meta, &styles, &sr100, &dans, &lazer, &rows, sd2, push_min_len, base_max_len, max_e, ideal, &statuses, stamina_nudge, &skill_dans, &skill_srs, &stamina_trap_ids))
            .or_else(|| pick_fs_budget_with_stamina("push", "push", p_tacc, 100, None, wln, p_dan, p_sr, None, &used_cur, &used_ids, &dism, &blocked, &meta, &styles, &sr100, &dans, &lazer, &rows, sd2, 65, base_max_len, max_e, ideal, &statuses, stamina_nudge, &skill_dans, &skill_srs, &stamina_trap_ids));
        if let Some(it) = picked { if it.target_rate_pct > 100 { has_rate_push = true; } sec_p += fs_est_secs(it.total_length, it.target_rate_pct); used_ids.insert(it.beatmap_id); if it.beatmapset_id > 0 { used_cur.insert(it.beatmapset_id); used_hist.insert(it.beatmapset_id); } items.push(it); cnt_p += 1; } else { break; }
    }
    let fin_tdan = ((if wln { dp.ln_dan } else { dp.rc_dan }) - 0.35).min(sk_d - 0.25).max(1.5);
    let fin_seed_salt: usize = fsk.bytes().fold(0usize, |acc, b| acc.wrapping_mul(31).wrapping_add(b as usize));
    let target_f = (target_total - (sec_w + sec_p)).max(target_total * 0.15).min(target_total * 0.30);
    let (mut sec_f, mut cnt_f, fin_max_len) = (0.0_f64, 0usize, 210_i64);
    while cnt_f < max_f && (cnt_f < min_f || sec_f + 75.0 < target_f) {
        let rem = target_f - sec_f;
        let must = cnt_f < min_f;
        let max_e = if must { None } else { Some((rem + 150.0).max(90.0)) };
        let ideal = if must { Some((rem / ((min_f - cnt_f) as f64)).clamp(90.0, 200.0)) } else if rem <= 260.0 { Some(rem.max(90.0)) } else { None };
        let min_len = if mode == "short" || !must { 65 } else { 90 };
        let sd = seed.wrapping_add(fin_seed_salt).wrapping_add(300 + cnt_f * 23);
        let picked = pick_fs_budget_with_stamina("finisher", "finisher", 97.0, 100, None, wln, fin_tdan, (dp.global_comfort_sr.min(sk_sr) - 0.25).max(1.2), None, &used_hist, &used_ids, &dism, &blocked, &meta, &styles, &sr100, &dans, &lazer, &rows, sd, min_len, fin_max_len, max_e, ideal, &statuses, stamina_nudge, &skill_dans, &skill_srs, &stamina_trap_ids)
            .or_else(|| if min_len > 65 { pick_fs_budget_with_stamina("finisher", "finisher", 97.0, 100, None, wln, fin_tdan, (dp.global_comfort_sr.min(sk_sr) - 0.25).max(1.2), None, &used_hist, &used_ids, &dism, &blocked, &meta, &styles, &sr100, &dans, &lazer, &rows, sd, 65, fin_max_len, max_e, ideal, &statuses, stamina_nudge, &skill_dans, &skill_srs, &stamina_trap_ids) } else { None })
            .or_else(|| pick_fs_budget_with_stamina("finisher", "finisher", 97.0, 100, None, wln, fin_tdan, (dp.global_comfort_sr.min(sk_sr) - 0.25).max(1.2), None, &used_cur, &used_ids, &dism, &blocked, &meta, &styles, &sr100, &dans, &lazer, &rows, sd, 65, fin_max_len, max_e, ideal, &statuses, stamina_nudge, &skill_dans, &skill_srs, &stamina_trap_ids));
        if let Some(it) = picked { sec_f += fs_est_secs(it.total_length, it.target_rate_pct); used_ids.insert(it.beatmap_id); if it.beatmapset_id > 0 { used_cur.insert(it.beatmapset_id); used_hist.insert(it.beatmapset_id); } items.push(it); cnt_f += 1; } else { break; }
    }
    // Hard caps so backfill never inflates Finisher past 3 or Push past 4 cards.
    let hard_max_p = max_p.min(4);
    let hard_max_f = max_f.min(3);
    let (mut total_est, mut bf) = (sec_w + sec_p + sec_f, 0usize);
    while bf < 4 && total_est + 150.0 < target_total {
        let rem = target_total - total_est;
        let (max_e, ideal, sd) = (Some((rem + 120.0).max(90.0)), Some(rem.max(90.0)), seed.wrapping_add(fin_seed_salt).wrapping_add(400 + bf * 29));
        let cur_w = items.iter().filter(|x| x.block == "weakness").count();
        let cur_p = items.iter().filter(|x| x.block == "push").count();
        let cur_f = items.iter().filter(|x| x.block == "finisher").count();

        let extra: Option<(FullSessionItem, bool)> = if cur_w < max_w {
            pick_weakness_with_related_ids(
                &fsk, wln, w_tacc, wt, sk_sr, &used_hist, &used_cur, &used_ids, &dism, &blocked,
                &meta, &styles, &sr100, &dans, &lazer, &rows, sd, 65, base_max_len,
                max_e, ideal, &statuses, stamina_nudge, &skill_dans, &skill_srs, &stamina_trap_ids,
                Some(&adaptive.recent_fs_beatmapsets),
            )
        } else if cur_p < hard_max_p {
            pick_fs_budget_with_stamina("push", "push", p_tacc, 100, None, wln, p_dan, p_sr, None, &used_hist, &used_ids, &dism, &blocked, &meta, &styles, &sr100, &dans, &lazer, &rows, sd.wrapping_add(5), 65, base_max_len, max_e, ideal, &statuses, stamina_nudge, &skill_dans, &skill_srs, &stamina_trap_ids)
                .map(|it| (it, false))
        } else if cur_f < hard_max_f {
            pick_fs_budget_with_stamina("finisher", "finisher", 97.0, 100, None, wln, fin_tdan, (dp.global_comfort_sr.min(sk_sr) - 0.25).max(1.2), None, &used_cur, &used_ids, &dism, &blocked, &meta, &styles, &sr100, &dans, &lazer, &rows, sd.wrapping_add(7), 65, fin_max_len, max_e, ideal, &statuses, stamina_nudge, &skill_dans, &skill_srs, &stamina_trap_ids)
                .map(|it| (it, false))
        } else {
            None
        };
        if let Some((it, is_rel)) = extra {
            if is_rel { related_w_cnt += 1; }
            total_est += fs_est_secs(it.total_length, it.target_rate_pct);
            used_ids.insert(it.beatmap_id);
            if it.beatmapset_id > 0 { used_cur.insert(it.beatmapset_id); used_hist.insert(it.beatmapset_id); }
            if it.block == "weakness" { let pos = items.iter().rposition(|x| x.block == "weakness").map(|p| p + 1).unwrap_or(0); items.insert(pos, it); }
            else if it.block == "push" { let pos = items.iter().rposition(|x| x.block == "push" || x.block == "weakness").map(|p| p + 1).unwrap_or(items.len()); items.insert(pos, it); }
            else { items.push(it); }
            bf += 1;
        } else { break; }
    }
    dedup_fs_items(&mut items);
    apply_rate_sr_to_fs_items(db, &mut items);
    let focus_backfill_note = if related_w_cnt > 0 {
        Some(format!("+{related_w_cnt} uzup. pokrewnym stylem"))
    } else {
        None
    };
    if ov.is_none() {
        adaptive.last_fs_skills.push(fsk.clone());
        if adaptive.last_fs_skills.len() > 4 { let d = adaptive.last_fs_skills.len() - 4; adaptive.last_fs_skills.drain(0..d); }
    }
    // Do not bulk-add unplayed generated maps to the 14d cooldown; played/completed maps are recorded in record_adaptive_from_fs.
    if let Some(pending) = pending_to_queue {
        let already = adaptive.pending_fs_settlements.iter().any(|p| {
            p.created_at == pending.created_at && p.created_date == pending.created_date
        });
        if !already {
            adaptive.pending_fs_settlements.push(pending);
        }
    }
    adaptive.fs_created_at = now; adaptive.fs_created_date = today.clone(); adaptive.last_updated_at = now;
    save_adaptive(data_dir, &adaptive);
    let adaptive_active = !adaptive.skill_dan_offset.is_empty() || !adaptive.auto_score_ts.is_empty();
    let mut pl = FullSessionPlan { created_date: today, created_at: now, length_mode: mode.to_string(), focus_override: ov, focus_label: skill_pretty_label(&fsk).to_string(), focus_skill: fsk, rc_dan: dp.rc_dan, rc_dan_label: dp.rc_dan_label, ln_dan: dp.ln_dan, ln_dan_label: dp.ln_dan_label, est_minutes: 0, items, manual_done_ids: Vec::new(), completed_count: 0, total_count: 0, priorities: dp.priorities, rotated_reason, adaptive_active, global_avg_acc: dp.global_avg_acc, replay_cue, focus_backfill_note };
    refresh_fs(db, &mut pl); pl.replay_cue = load_replay_analyzer_cue(db); save_fs(&path, &pl); Ok(pl)
}
pub fn toggle_full_session_done(state: &AppState, beatmap_id: i64) -> Result<FullSessionPlan, String> {
    let path = state.data_dir.join("full_session.json");
    let mut pl = load_saved_fs(&path).ok_or_else(|| "Brak zapisanej pelnej sesji.".to_string())?;
    if let Some(pos) = pl.manual_done_ids.iter().position(|&id| id == beatmap_id) { pl.manual_done_ids.remove(pos); } else { pl.manual_done_ids.push(beatmap_id); }
    refresh_fs(&state.db, &mut pl); pl.replay_cue = load_replay_analyzer_cue(&state.db); save_fs(&path, &pl); Ok(pl)
}

pub fn reroll_full_session_map(state: &AppState, beatmap_id: i64) -> Result<FullSessionPlan, String> {
    let path = state.data_dir.join("full_session.json");
    let mut pl = load_saved_fs(&path).ok_or_else(|| "Brak zapisanej pelnej sesji.".to_string())?;
    let (mut used, mut used_ids, mut tidx) = (HashSet::new(), HashSet::new(), None);
    for (i, m) in pl.items.iter().enumerate() { used_ids.insert(m.beatmap_id); if m.beatmapset_id > 0 { used.insert(m.beatmapset_id); } if m.beatmap_id == beatmap_id { tidx = Some(i); } }
    let idx = tidx.ok_or_else(|| "Nie znaleziono mapy.".to_string())?;
    let old = pl.items[idx].clone();
    let wln = pl.focus_skill == "ln";
    let rsk = if old.block == "weakness" { Some(pl.focus_skill.as_str()) } else { None };
    let (meta, dism, rows, sr100, mut dans, styles, lazer, blocked) = load_fs_ctx(state)?;
    let mut statuses: HashMap<i64, String> = HashMap::new();
    let mut stamina_trap_ids: HashSet<i64> = HashSet::new();
    let mut osu_paths: HashMap<i64, String> = HashMap::new();
    if let Ok(bms) = state.db.list_beatmaps() {
        for bm in bms {
            if !bm.ranked_status.is_empty() { statuses.insert(bm.beatmap_id, bm.ranked_status); }
            if bm.is_stamina_trap { stamina_trap_ids.insert(bm.beatmap_id); }
            if !bm.osu_file_path.is_empty() { osu_paths.insert(bm.beatmap_id, bm.osu_file_path); }
        }
    }
    let osu_cache_dir = state.data_dir.join("osu_cache");
    let bdan = if wln { pl.ln_dan } else { pl.rc_dan };
    let td = resolve_dan_at_rate(&dans, old.beatmap_id, old.target_rate_pct, old.ln_percent)
        .map(|(v, _, _)| v)
        .unwrap_or_else(|| if old.block == "push" { bdan + 0.75 } else if old.block == "finisher" { ((if old.ln_percent >= 25.0 { pl.ln_dan } else { bdan }) - 0.35).max(1.5) } else { bdan });
    let fb_sr = old.rosu_sr * ((old.target_rate_pct as f64) / 100.0).powf(0.85);
    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as usize).unwrap_or(0);
    let max_len = if old.block == "finisher" { 210 } else if pl.length_mode == "long" { 360 } else if pl.length_mode == "short" { 240 } else { 290 };
    let min_len = if old.block == "push" { if pl.length_mode == "short" { 90 } else if pl.length_mode == "long" { 135 } else { 115 } } else { 65 };
    let reroll_stamina = load_replay_analyzer_cue(&state.db).is_some_and(|c| c.stamina_nudge_active || c.stamina_weakness >= 0.25);
    let skill_dans: HashMap<String, f64> = pl.priorities.iter().map(|p| (p.skill.clone(), p.comfort_dan)).collect();
    let skill_srs: HashMap<String, f64> = pl.priorities.iter().map(|p| (p.skill.clone(), p.comfort_sr)).collect();
    let mut rep = if old.target_rate_pct > 100 {
        let mut lazy_ctx = LazyDanCtx {
            db: &state.db,
            osu_cache_dir: Some(&osu_cache_dir),
            osu_paths: &osu_paths,
            dans: &mut dans,
            budget: PUSH_LAZY_DAN_BUDGET_PER_SLOT,
        };
        pick_fs_budget_core_with_lazy(&old.block, &old.role, old.target_acc, old.target_rate_pct, rsk, wln, td, fb_sr, Some(beatmap_id), &used, &used_ids, &dism, &blocked, &meta, &styles, &sr100, &lazer, &rows, seed, min_len, max_len, None, None, &statuses, reroll_stamina, &skill_dans, &skill_srs, &stamina_trap_ids, &[0.0, 0.35, 0.70, 1.05, 1.40, 1.75], None, &mut lazy_ctx)
            .or_else(|| pick_fs_budget_core_with_lazy(&old.block, &old.role, old.target_acc, old.target_rate_pct, rsk, wln, td, fb_sr, Some(beatmap_id), &used, &used_ids, &dism, &blocked, &meta, &styles, &sr100, &lazer, &rows, seed, 65, max_len, None, None, &statuses, reroll_stamina, &skill_dans, &skill_srs, &stamina_trap_ids, &[0.0, 0.35, 0.70, 1.05, 1.40, 1.75], None, &mut lazy_ctx))
    } else {
        pick_fs_budget_with_stamina(&old.block, &old.role, old.target_acc, old.target_rate_pct, rsk, wln, td, fb_sr, Some(beatmap_id), &used, &used_ids, &dism, &blocked, &meta, &styles, &sr100, &dans, &lazer, &rows, seed, min_len, max_len, None, None, &statuses, reroll_stamina, &skill_dans, &skill_srs, &stamina_trap_ids)
            .or_else(|| pick_fs_budget_with_stamina(&old.block, &old.role, old.target_acc, old.target_rate_pct, rsk, wln, td, fb_sr, Some(beatmap_id), &used, &used_ids, &dism, &blocked, &meta, &styles, &sr100, &dans, &lazer, &rows, seed, 65, max_len, None, None, &statuses, reroll_stamina, &skill_dans, &skill_srs, &stamina_trap_ids))
    }
        .or_else(|| {
            if old.target_rate_pct > 100 {
                pick_fs_budget_with_stamina(&old.block, &old.role, old.target_acc, 100, rsk, wln, td, fb_sr, Some(beatmap_id), &used, &used_ids, &dism, &blocked, &meta, &styles, &sr100, &dans, &lazer, &rows, seed, 65, max_len, None, None, &statuses, reroll_stamina, &skill_dans, &skill_srs, &stamina_trap_ids)
            } else {
                None
            }
        })
        .ok_or_else(|| "Brak innej pasuj\u{0105}cej mapy.".to_string())?;
    if rep.target_rate_pct != 100 {
        rep.rosu_sr = resolve_item_rate_sr(&state.db, rep.beatmap_id, rep.target_rate_pct, rep.rosu_sr);
    }
    pl.manual_done_ids.retain(|&id| id != beatmap_id);
    pl.items[idx] = rep;
    refresh_fs(&state.db, &mut pl); pl.replay_cue = load_replay_analyzer_cue(&state.db); save_fs(&path, &pl); Ok(pl)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn builds_5_unique_sessions_using_dan_and_no_vibro() {
        let (mut all_meta, mut style_by_id) = (Vec::new(), HashMap::new());
        let mut id = 1_i64;
        for style in ["stream", "js", "cj", "speedjack", "tech", "ln"] {
            let ln = if style == "ln" { 65.0 } else { 8.0 };
            for step in 0..8 {
                all_meta.push(CachedMapAnalysis { beatmap_id: id, beatmapset_id: 1000 + id, title: format!("S {id}"), artist: "A".to_string(), version: "4K".to_string(), creator: "M".to_string(), status: "ranked".to_string(), star_rating: 4.0 + step as f64 * 0.25, bpm: 185.0, total_length: 120, hit_length: 110, genre_id: 0, genre_name: String::new(), language_id: 0, language_name: String::new(), tags: String::new(), favourite_count: 100, play_count: 50_000, avg_nps: 10.0, peak_nps: 15.0, ln_percent: ln, chordjack_score: 20.0, speedjack_score: 20.0, stream_score: 20.0, tech_score: 20.0, style_label: "Tech".to_string(), density_profile: Vec::new() });
                style_by_id.insert(id, style.to_string());
                id += 1;
            }
        }
        let scores = vec![PlayerScoreRecord { score_id: 1, beatmap_id: 1, is_lazer: true, passed: true, mods_json: "[]".to_string(), rate_pct: 100, n320: 700, n300: 250, n200: 10, n100: 0, n50: 0, n_miss: 2, acc_305: 96.5, acc_320: 96.5, pp_official: Some(200.0), played_at: 1_797_000_000, is_top100: true }];
        let plan = build_practice_plan_from_data(&scores, &HashMap::new(), &HashMap::new(), &all_meta, &style_by_id, &HashSet::new(), &HashSet::new(), None, 1_797_500_000);
        assert_eq!(plan.sessions.len(), 5);
        assert_eq!(plan.plan_version, CURRENT_PLAN_VERSION);
        let mut seen = HashSet::new();
        for s in &plan.sessions {
            assert!(!s.maps.is_empty());
            for m in &s.maps {
                assert!(seen.insert(m.beatmapset_id));
                if m.role == "focus" || m.role == "challenge" {
                    assert_eq!(m.skill, s.focus_skill);
                }
            }
        }
    }

    fn mk_meta(id: i64, title: &str, version: &str, status: &str, sr: f64, bpm: f64, len: i64, style: &str) -> CachedMapAnalysis {
        CachedMapAnalysis {
            beatmap_id: id, beatmapset_id: 2000 + id, title: title.to_string(), artist: "A".to_string(),
            version: version.to_string(), creator: "M".to_string(), status: status.to_string(),
            star_rating: sr, bpm, total_length: len, hit_length: (len - 5).max(1),
            genre_id: 0, genre_name: String::new(), language_id: 0, language_name: String::new(),
            tags: String::new(), favourite_count: 100, play_count: 50_000,
            avg_nps: 12.0, peak_nps: 18.0, ln_percent: 5.0,
            chordjack_score: 20.0, speedjack_score: 10.0, stream_score: 20.0, tech_score: 10.0,
            style_label: style.to_string(), density_profile: Vec::new(),
        }
    }

    fn mk_dan_rec(id: i64, raw: f64, label: &str) -> DanEstimateRecord {
        DanEstimateRecord {
            beatmap_id: id, rate_pct: 100, family: "rice".to_string(), display_name: label.to_string(),
            raw_dan: raw, confidence: 0.8, rice_raw_dan: Some(raw), rice_display_name: Some(label.to_string()),
            ln_raw_dan: None, ln_display_name: None, is_hybrid: false, primary_tile: String::new(),
            tiles_json: "[]".to_string(), msd_json: "[]".to_string(), ln_ratio: 0.05,
        }
    }

    #[test]
    fn push_uprate_blocks_marathon_high_bpm_and_updates_dan_label() {
        let meta = vec![
            mk_meta(1, "Ice Angel", "Marathon x1.4", "loved", 6.13, 247.0, 241, "js"),
            mk_meta(2, "Clean JS", "Another", "ranked", 5.60, 195.0, 130, "js"),
        ];
        let mut styles = HashMap::new();
        styles.insert(1, "js".to_string());
        styles.insert(2, "js".to_string());
        let mut dans = HashMap::new();
        dans.insert((1, 100), mk_dan_rec(1, 11.4, "alpha++"));
        let mut d1_105 = mk_dan_rec(1, 11.6, "beta--");
        d1_105.rate_pct = 105;
        dans.insert((1, 105), d1_105);
        dans.insert((2, 100), mk_dan_rec(2, 11.2, "alpha+"));
        let mut d2_105 = mk_dan_rec(2, 11.62, "beta--");
        d2_105.rate_pct = 105;
        dans.insert((2, 105), d2_105);
        let mut skill_dans = HashMap::new();
        skill_dans.insert("js".to_string(), 11.0);

        let picked = pick_fs_budget_with_skills(
            "push", "push", 94.0, 105, Some("js"), false, 11.5, 5.8,
            None, &HashSet::new(), &HashSet::new(), &HashSet::new(),
            &meta, &styles, &HashMap::new(), &dans, &HashSet::new(), &[], 0,
            90, 290, None, None, &HashMap::new(), false, &skill_dans, &HashMap::new(),
        ).expect("should pick Clean JS using real 105% Dan");

        assert_eq!(picked.beatmap_id, 2);
        // Exact 105% Dan 11.62 -> frac -0.38 <= -0.30 -> RC Beta--
        assert_eq!(picked.dan_label.as_deref(), Some("RC Beta--"));
    }

    #[test]
    fn finisher_blocks_heavy_cj_and_enforces_sr_and_style_ceiling() {
        let meta = vec![
            mk_meta(10, "Haruka", "Moment x1.4", "loved", 6.01, 200.0, 120, "cj"),
            mk_meta(11, "Attack of the Killer Queen", "Insane", "ranked", 5.20, 165.0, 120, "hs"),
        ];
        let mut styles = HashMap::new();
        styles.insert(10, "cj".to_string());
        styles.insert(11, "hs".to_string());
        let mut dans = HashMap::new();
        dans.insert((10, 100), mk_dan_rec(10, 10.65, "alpha--"));
        dans.insert((11, 100), mk_dan_rec(11, 10.35, "alpha--"));
        let mut skill_dans = HashMap::new();
        skill_dans.insert("cj".to_string(), 10.4);
        skill_dans.insert("hs".to_string(), 10.8);

        let picked = pick_fs_budget_with_skills(
            "finisher", "finisher", 97.0, 100, None, false, 10.5, 5.25,
            None, &HashSet::new(), &HashSet::new(), &HashSet::new(),
            &meta, &styles, &HashMap::new(), &dans, &HashSet::new(), &[], 0,
            65, 210, None, None, &HashMap::new(), false, &skill_dans, &HashMap::new(),
        ).expect("should pick steady HS map");

        assert_eq!(picked.beatmap_id, 11);
    }

    #[test]
    fn progressive_overload_up_hold_down_and_single_sample() {
        let mut st = AdaptiveState::default();
        // Majority / median >= 96% -> +0.14 Dan (idempotent on same key)
        assert!(apply_block_overload_step(&mut st, "fsblock:2026-12-26:js".into(), "js", &[96.4, 96.1, 95.2], 96.0));
        let v1 = st.skill_dan_offset["js"];
        assert!((v1 - 0.14).abs() < 1e-6);
        assert!(!apply_block_overload_step(&mut st, "fsblock:2026-12-26:js".into(), "js", &[96.4, 96.1, 95.2], 96.0));

        // Single-map sample >= target -> +0.12 step, clamped to ADAPT_MAX_ABS (0.25)
        assert!(apply_block_overload_step(&mut st, "fsblock:2026-12-27:js".into(), "js", &[96.8], 96.0));
        assert!((st.skill_dan_offset["js"] - ADAPT_MAX_ABS).abs() < 1e-6);

        // Borderline 94.5%..95.9% -> hold (0.0)
        assert_eq!(compute_training_block_overload_step(&[94.8, 95.4, 95.8], 96.0), 0.0);

        // Below 94.5% -> gentle -0.08 step back from clamped 0.25 -> 0.17
        assert!(apply_block_overload_step(&mut st, "fsblock:2026-12-28:js".into(), "js", &[93.8, 94.1, 94.3], 96.0));
        assert!((st.skill_dan_offset["js"] - 0.17).abs() < 1e-6);
    }

    #[test]
    fn full_session_enforces_finisher_lt_trening_lt_push() {
        let meta = vec![
            mk_meta(20, "Finisher Easy", "Adv", "ranked", 5.10, 170.0, 120, "js"),
            mk_meta(21, "Trening Border", "Exp", "ranked", 5.50, 175.0, 120, "js"),
            mk_meta(22, "Push Low Should Fail", "Exp2", "ranked", 5.55, 175.0, 120, "js"),
            mk_meta(23, "Push Proper", "Master", "ranked", 5.85, 180.0, 120, "js"),
        ];
        let mut styles = HashMap::new();
        let mut dans = HashMap::new();
        for (id, d) in [(20, 9.85), (21, 10.25), (22, 10.45), (23, 10.75)] {
            styles.insert(id, "js".to_string());
            dans.insert((id, 100), mk_dan_rec(id, d, "10"));
        }
        let mut skill_dans = HashMap::new();
        skill_dans.insert("js".to_string(), 10.20);
        let fin_tdan = (10.90_f64 - 0.35).min(10.20 - 0.25);

        let fin = pick_fs_budget_with_skills(
            "finisher", "finisher", 97.0, 100, None, false, fin_tdan, 5.2,
            None, &HashSet::new(), &HashSet::new(), &HashSet::new(),
            &meta, &styles, &HashMap::new(), &dans, &HashSet::new(), &[], 0,
            65, 210, None, None, &HashMap::new(), false, &skill_dans, &HashMap::new(),
        ).expect("finisher");
        let tr = pick_fs_budget_with_skills(
            "weakness", "focus", 96.0, 100, Some("js"), false, 10.20, 5.5,
            None, &HashSet::new(), &HashSet::new(), &HashSet::new(),
            &meta, &styles, &HashMap::new(), &dans, &HashSet::new(), &[], 0,
            65, 290, None, None, &HashMap::new(), false, &skill_dans, &HashMap::new(),
        ).expect("trening");
        let pu = pick_fs_budget_with_skills(
            "push", "push", 94.0, 100, Some("js"), false, 10.95, 5.8,
            None, &HashSet::new(), &HashSet::new(), &HashSet::new(),
            &meta, &styles, &HashMap::new(), &dans, &HashSet::new(), &[], 0,
            65, 290, None, None, &HashMap::new(), false, &skill_dans, &HashMap::new(),
        ).expect("push");

        assert_eq!(fin.beatmap_id, 20);
        assert_eq!(tr.beatmap_id, 21);
        assert_eq!(pu.beatmap_id, 23); // 22 (10.45) rejected by PUSH floor (10.20 + 0.35 = 10.55)
    }

    #[test]
    fn non_cj_push_caps_cj_below_beta_spike() {
        let meta = vec![
            mk_meta(20, "S.A.T.E.L.L.I.T.E.", "Hard", "loved", 6.24, 180.0, 120, "cj"),
        ];
        let mut styles = HashMap::new();
        styles.insert(20, "cj".to_string());
        let mut dans = HashMap::new();
        dans.insert((20, 100), mk_dan_rec(20, 11.65, "beta--"));
        let mut skill_dans = HashMap::new();
        skill_dans.insert("cj".to_string(), 10.6); // 11.65 > 10.6 + 0.45

        let picked = pick_fs_budget_with_skills(
            "push", "push", 94.0, 100, None, false, 11.7, 6.0,
            None, &HashSet::new(), &HashSet::new(), &HashSet::new(),
            &meta, &styles, &HashMap::new(), &dans, &HashSet::new(), &[], 0,
            90, 290, None, None, &HashMap::new(), false, &skill_dans, &HashMap::new(),
        );

        assert!(picked.is_none());
    }

    #[test]
    fn weakness_blocks_beta_x14_spike_and_prefers_easier_map() {
        let meta = vec![
            mk_meta(30, "Highscore", "Achievement! [x1.4]", "loved", 6.39, 240.0, 140, "speedjack"),
            mk_meta(31, "Clean Speedjack", "Insane", "ranked", 5.20, 185.0, 120, "speedjack"),
        ];
        let mut styles = HashMap::new();
        styles.insert(30, "speedjack".to_string());
        styles.insert(31, "speedjack".to_string());
        let mut dans = HashMap::new();
        dans.insert((30, 100), mk_dan_rec(30, 12.35, "beta+"));
        dans.insert((31, 100), mk_dan_rec(31, 10.25, "10+"));
        let mut skill_dans = HashMap::new();
        skill_dans.insert("speedjack".to_string(), 10.6);
        let mut skill_srs = HashMap::new();
        skill_srs.insert("speedjack".to_string(), 5.4);

        let picked = pick_fs_budget_with_skills(
            "weakness", "focus", 96.0, 100, Some("speedjack"), false, 10.6, 5.4,
            None, &HashSet::new(), &HashSet::new(), &HashSet::new(),
            &meta, &styles, &HashMap::new(), &dans, &HashSet::new(), &[], 0,
            65, 290, None, None, &HashMap::new(), false, &skill_dans, &skill_srs,
        ).expect("should pick easier clean speedjack");

        assert_eq!(picked.beatmap_id, 31);
    }

    #[test]
    fn push_blocks_underestimated_sr_outlier_relative_to_style() {
        let meta = vec![
            mk_meta(40, "DEUX EX MAXHINA", "Extreme", "ranked", 6.42, 257.0, 140, "js"),
            mk_meta(41, "On Seeking U", "Hard", "ranked", 5.50, 190.0, 130, "js"),
        ];
        let mut styles = HashMap::new();
        styles.insert(40, "js".to_string());
        styles.insert(41, "js".to_string());
        let mut dans = HashMap::new();
        // dan-calc underestimates ★6.42 as RC Alpha++
        dans.insert((40, 100), mk_dan_rec(40, 11.40, "alpha++"));
        dans.insert((41, 100), mk_dan_rec(41, 11.35, "alpha++"));
        let mut skill_dans = HashMap::new();
        skill_dans.insert("js".to_string(), 10.8);
        let mut skill_srs = HashMap::new();
        skill_srs.insert("js".to_string(), 5.3);

        let picked = pick_fs_budget_with_skills(
            "push", "push", 94.0, 100, None, false, 11.45, 5.8,
            None, &HashSet::new(), &HashSet::new(), &HashSet::new(),
            &meta, &styles, &HashMap::new(), &dans, &HashSet::new(), &[], 0,
            90, 290, None, None, &HashMap::new(), false, &skill_dans, &skill_srs,
        ).expect("should pick normal SR Push map");

        assert_eq!(picked.beatmap_id, 41);
    }

    #[test]
    fn rare_style_backfills_weakness_with_related_and_caps_finisher() {
        // Only 1 Speedjack map available, plus CJ/JS/Tech maps in the same TRENING Dan window.
        let meta = vec![
            mk_meta(100, "SJ Only", "4K", "ranked", 5.50, 175.0, 130, "speedjack"),
            mk_meta(101, "Rel CJ", "4K", "ranked", 5.55, 170.0, 130, "cj"),
            mk_meta(102, "Rel JS", "4K", "ranked", 5.52, 180.0, 130, "js"),
            mk_meta(103, "Rel Tech", "4K", "ranked", 5.48, 172.0, 130, "tech"),
        ];
        let mut styles = HashMap::new();
        let mut dans = HashMap::new();
        for (id, st) in [(100, "speedjack"), (101, "cj"), (102, "js"), (103, "tech")] {
            styles.insert(id, st.to_string());
            dans.insert((id, 100), mk_dan_rec(id, 10.60, "10++"));
        }
        let mut skill_dans = HashMap::new();
        let mut skill_srs = HashMap::new();
        for st in ["speedjack", "cj", "js", "tech"] {
            skill_dans.insert(st.to_string(), 10.60);
            skill_srs.insert(st.to_string(), 5.50);
        }

        let ((_, max_p_norm), (_, max_f_norm)) = {
            let (_w, p, f) = fs_block_limits("normal");
            (p, f)
        };
        let (_w_long, (_mp_l, max_p_long), (_mf_l, max_f_long)) = fs_block_limits("long");
        assert!(max_p_norm <= 4 && max_p_long <= 4);
        assert!(max_f_norm <= 3 && max_f_long <= 3);

        let mut used = HashSet::new();
        let mut weakness = Vec::new();
        let mut related_cnt = 0usize;
        for i in 0..4 {
            let res = pick_weakness_with_related(
                "speedjack", false, 96.0, 10.60, 5.50, &used, &used, &HashSet::new(), &HashSet::new(),
                &meta, &styles, &HashMap::new(), &dans, &HashSet::new(), &[], i * 13, 65, 290,
                None, None, &HashMap::new(), false, &skill_dans, &skill_srs,
            );
            if let Some((it, is_rel)) = res {
                used.insert(it.beatmapset_id);
                if is_rel { related_cnt += 1; }
                weakness.push(it);
            }
        }
        assert!(weakness.len() >= 3, "expected weakness >= 3, got {}", weakness.len());
        assert_eq!(weakness[0].beatmap_id, 100);
        assert!(related_cnt >= 2);
    }

    #[test]
    fn full_session_regenerated_3x_same_day_has_no_duplicates_and_matching_counts() {
        let db = Database::open_in_memory().expect("in-memory db");
        let tmp_dir = std::env::temp_dir().join(format!(
            "taktix_fs_dedup_{}_{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let _ = fs::create_dir_all(&tmp_dir);

        let now = chrono::Utc::now().timestamp();
        let insert_map = |id: i64, set_id: i64, title: &str, style: &str, sr: f64, raw_dan: f64, dan_lbl: &str, ln_pct: f64| {
            let mut m = mk_meta(id, title, "4K", "ranked", sr, 180.0, 130, style);
            m.beatmapset_id = set_id;
            m.ln_percent = ln_pct;
            db.save_cached_analysis(&m).unwrap();
            db.upsert_beatmap(&crate::db::BeatmapRecord {
                beatmap_id: id,
                beatmapset_id: set_id,
                key_count: 4,
                ranked_status: "ranked".to_string(),
                total_notes: 1200,
                ln_count: (12.0 * ln_pct) as i64,
                ln_ratio: ln_pct / 100.0,
                drain_sec: 125.0,
                bpm_mode: 180.0,
                bpm_max: 180.0,
                sv_change_count: 0,
                sv_multiplier_std: 0.0,
                has_bpm_gimmick: false,
                p50_nps: 12.0,
                p90_nps: 16.0,
                max_nps: 20.0,
                active_drain_sec: 120.0,
                active_drain_ratio: 0.96,
                max_cont_sec: 30.0,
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
            }).unwrap();
            let mut d = mk_dan_rec(id, raw_dan, dan_lbl);
            d.ln_ratio = ln_pct / 100.0;
            if ln_pct >= 45.0 {
                d.family = "ln".to_string();
                d.ln_raw_dan = Some(raw_dan);
                d.ln_display_name = Some(dan_lbl.to_string());
            }
            db.upsert_dan_estimate(&d).unwrap();
        };

        // Seed base maps across styles so 3 sessions on the same day can pick plenty of charts.
        let mut nid = 500_i64;
        for style in ["hs", "js", "stream", "tech", "ln"] {
            let ln_pct = if style == "ln" { 60.0 } else { 5.0 };
            for (sr, raw_d, lbl) in [
                (4.95, 9.8, "10-"),
                (5.20, 10.2, "10"),
                (5.30, 10.4, "10+"),
                (5.45, 10.6, "10++"),
                (5.85, 11.4, "alpha+"),
                (5.95, 11.55, "alpha++"),
                (6.05, 11.75, "beta-"),
            ] {
                insert_map(nid, 8000 + nid, &format!("{style} {nid}"), style, sr, raw_d, lbl, ln_pct);
                nid += 1;
            }
        }
        // Edge-case completed Push card with beatmapset_id == 0 (historically bypassed used_cur/used_hist).
        insert_map(999, 0, "Fukashigi no Karte", "hs", 6.00, 11.70, "beta-", 6.0);
        db.upsert_recent_scores(&[PlayerScoreRecord {
            score_id: 9001,
            beatmap_id: 999,
            is_lazer: true,
            passed: true,
            mods_json: "[]".to_string(),
            rate_pct: 100,
            n320: 800,
            n300: 350,
            n200: 40,
            n100: 5,
            n50: 0,
            n_miss: 5,
            acc_305: 96.8,
            acc_320: 96.8,
            pp_official: Some(320.0),
            played_at: now - 60,
            is_top100: true,
        }]).unwrap();

        // Check Block 1 limit in normal mode is capped at 5.
        assert_eq!(fs_block_limits("normal").0.1, 5);

        for ov in [Some("hs"), Some("ln"), Some("tech")] {
            let plan = get_or_build_full_session_inner(
                &tmp_dir,
                &db,
                Some("normal".to_string()),
                ov.map(|s| s.to_string()),
                true,
                true,
            ).expect("full_session should generate");

            let mut seen_ids = HashSet::new();
            for it in &plan.items {
                assert!(
                    seen_ids.insert(it.beatmap_id),
                    "duplicate beatmap_id {} in session {:?}",
                    it.beatmap_id,
                    ov
                );
            }
            let w_cnt = plan.items.iter().filter(|x| x.block == "weakness").count();
            let p_cnt = plan.items.iter().filter(|x| x.block == "push").count();
            let f_cnt = plan.items.iter().filter(|x| x.block == "finisher").count();
            assert!(w_cnt <= 5, "weakness block exceeded 5 cards: {w_cnt}");
            assert_eq!(w_cnt + p_cnt + f_cnt, plan.items.len());
            assert_eq!(plan.total_count, plan.items.len());
            let actual_done = plan.items.iter().filter(|m| m.played || m.manual_done).count();
            assert_eq!(plan.completed_count, actual_done);
        }

        // Verify refresh_fs deduplicates a stale saved plan containing duplicate Push beatmap_id.
        let mut stale = load_saved_fs(&tmp_dir.join("full_session.json")).expect("saved plan");
        if let Some(first_push) = stale.items.iter().find(|x| x.block == "push").cloned() {
            stale.items.push(first_push.clone());
            stale.items.push(first_push);
            let before = stale.items.len();
            refresh_fs(&db, &mut stale);
            assert_eq!(stale.items.len(), before - 2);
            assert_eq!(stale.total_count, stale.items.len());
            let mut seen = HashSet::new();
            for it in &stale.items {
                assert!(seen.insert(it.beatmap_id));
            }
        }

        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn stale_score_before_session_created_at_does_not_mark_completed() {
        let now = chrono::Utc::now().timestamp();
        let db = Database::open_in_memory().expect("in-memory db");
        let bmid = 99001;
        let old_ts = now - 5 * 86_400;
        db.upsert_recent_scores(&[PlayerScoreRecord {
            score_id: 1001,
            beatmap_id: bmid,
            is_lazer: true,
            passed: true,
            mods_json: "[]".to_string(),
            rate_pct: 100,
            n320: 500,
            n300: 100,
            n200: 5,
            n100: 0,
            n50: 0,
            n_miss: 0,
            acc_305: 98.52,
            acc_320: 98.52,
            pp_official: Some(300.0),
            played_at: old_ts,
            is_top100: true,
        }]).expect("insert old score");

        let mut plan = FullSessionPlan {
            created_date: chrono::Local::now().format("%Y-%m-%d").to_string(),
            created_at: now,
            length_mode: "normal".to_string(),
            focus_override: None,
            focus_skill: "js".to_string(),
            focus_label: "Jumpstream".to_string(),
            rc_dan: 10.0,
            rc_dan_label: "10".to_string(),
            ln_dan: 8.0,
            ln_dan_label: "8".to_string(),
            est_minutes: 10,
            items: vec![FullSessionItem {
                display_style: None,
                block: "finisher".to_string(),
                beatmap_id: bmid,
                beatmapset_id: 10,
                role: "finisher".to_string(),
                target_acc: 97.0,
                target_rate_pct: 100,
                skill: "js".to_string(),
                dan_label: Some("10".to_string()),
                status: "ranked".to_string(),
                rosu_sr: 5.0,
                bpm: 180.0,
                ln_percent: 2.0,
                total_length: 120,
                in_lazer_library: true,
                played: false,
                manual_done: false,
                meta: BeatmapCacheMeta {
                    title: "Christmas Slop".to_string(),
                    artist: "Artist".to_string(),
                    version: "Hard".to_string(),
                    creator: "Mapper".to_string(),
                    genre_name: String::new(),
                    language_name: String::new(),
                    tags: String::new(),
                    favourite_count: 0,
                    play_count: 0,
                    chordjack_score: 0.0,
                    speedjack_score: 0.0,
                    density_profile: Vec::new(),
                },
            }],
            manual_done_ids: Vec::new(),
            completed_count: 0,
            total_count: 1,
            priorities: Vec::new(),
            rotated_reason: None,
            adaptive_active: false,
            global_avg_acc: 97.0,
            replay_cue: None,
            focus_backfill_note: None,
        };

        refresh_fs(&db, &mut plan);
        assert!(!plan.items[0].played, "5-day-old score must not complete a new session");
        assert_eq!(plan.completed_count, 0);

        db.upsert_recent_scores(&[PlayerScoreRecord {
            score_id: 1002,
            beatmap_id: bmid,
            is_lazer: true,
            passed: true,
            mods_json: "[]".to_string(),
            rate_pct: 100,
            n320: 500,
            n300: 100,
            n200: 5,
            n100: 0,
            n50: 0,
            n_miss: 0,
            acc_305: 97.4,
            acc_320: 97.4,
            pp_official: Some(290.0),
            played_at: now + 10,
            is_top100: false,
        }]).expect("insert new score");

        refresh_fs(&db, &mut plan);
        assert!(plan.items[0].played, "score played after created_at must complete the session");
        assert_eq!(plan.completed_count, 1);
    }

    #[test]
    fn push_block_caps_global_gamma_outlier_even_when_style_dan_is_high() {
        let meta = vec![
            mk_meta(3909141, "You Say Run", "Gift", "ranked", 5.52, 185.0, 140, "stream"),
        ];
        let mut styles = HashMap::new();
        styles.insert(3909141, "stream".to_string());
        let mut dans = HashMap::new();
        dans.insert((3909141, 100), mk_dan_rec(3909141, 12.82, "gamma-"));
        let mut skill_dans = HashMap::new();
        skill_dans.insert("stream".to_string(), 12.18); // inflated by DT outlier

        // Global push target tdan clamped to bdan + 1.15 = 12.12 -> 12.82 > 12.12 + 0.55 = 12.67
        let picked = pick_fs_budget_with_skills(
            "push", "push", 94.0, 100, None, false, 12.12, 5.8,
            None, &HashSet::new(), &HashSet::new(), &HashSet::new(),
            &meta, &styles, &HashMap::new(), &dans, &HashSet::new(), &[], 0,
            65, 290, None, None, &HashMap::new(), false, &skill_dans, &HashMap::new(),
        );
        assert!(picked.is_none(), "RC Gamma- (12.82) must be blocked from +0.75 Dan Push block");
    }

    fn mk_bm_rec(id: i64, style: &str, drain_sec: f64, ln_ratio: f64, is_stamina_trap: bool) -> crate::db::BeatmapRecord {
        crate::db::BeatmapRecord {
            beatmap_id: id, beatmapset_id: 3000 + id, key_count: 4, ranked_status: "ranked".to_string(),
            total_notes: 1200, ln_count: (1200.0 * ln_ratio) as i64, ln_ratio,
            drain_sec, bpm_mode: 180.0, bpm_max: 180.0,
            sv_change_count: 0, sv_multiplier_std: 0.0, has_bpm_gimmick: false,
            p50_nps: 12.0, p90_nps: 16.0, max_nps: 20.0,
            active_drain_sec: drain_sec, active_drain_ratio: 0.95, max_cont_sec: 30.0,
            half_split_ratio: 1.0, is_stamina_trap,
            dominant_style: style.to_string(), style_tags_json: "[]".to_string(),
            is_vibro_base: false, in_lazer_library: true,
            sha256_hash: format!("sha_{id}"), md5_hash: format!("md5_{id}"),
            osu_file_path: String::new(), indexed_at: 1_798_000_000,
        }
    }

    #[test]
    fn adaptive_clamp_is_unified_across_all_paths() {
        let mut st = AdaptiveState { schema_version: ADAPT_SCHEMA_VERSION, ..Default::default() };
        let now = 1_798_000_000;
        // Single hard push with huge +delta clamps to +0.25 (not +0.30).
        apply_adaptive_result_at(&mut st, "plan:1:1".into(), "js", 3.0, "push", now);
        assert!((st.skill_dan_offset["js"] - ADAPT_MAX_ABS).abs() < 1e-6);

        // Multiple negative drops clamp to -0.25 (not -0.60).
        apply_adaptive_result_at(&mut st, "plan:2:1".into(), "cj", -3.0, "focus", now);
        apply_adaptive_result_at(&mut st, "plan:2:2".into(), "cj", -3.0, "focus", now);
        assert!((st.skill_dan_offset["cj"] + ADAPT_MAX_ABS).abs() < 1e-6);

        // Block overload clamps symmetrically.
        apply_block_overload_step_at(&mut st, "b1".into(), "hs", &[98.0, 98.0], 96.0, now);
        apply_block_overload_step_at(&mut st, "b2".into(), "hs", &[98.0, 98.0], 96.0, now);
        assert!((st.skill_dan_offset["hs"] - ADAPT_MAX_ABS).abs() < 1e-6);

        // total_adapt = adapt_off + rec_acc_nudge cannot exceed [-0.25, +0.25].
        let mut total_check = AdaptiveState { schema_version: ADAPT_SCHEMA_VERSION, ..Default::default() };
        total_check.skill_dan_offset.insert("js".to_string(), 0.24);
        total_check.skill_dan_updated_at.insert("js".to_string(), now);
        let mut meta = Vec::new();
        let mut styles = HashMap::new();
        let mut dans = HashMap::new();
        let mut scores = Vec::new();
        for i in 0..5 {
            let id = 700 + i;
            meta.push(mk_meta(id, &format!("JS {i}"), "4K", "ranked", 5.5, 185.0, 120, "js"));
            styles.insert(id, "js".to_string());
            dans.insert((id, 100), mk_dan_rec(id, 10.5, "10+"));
            scores.push(PlayerScoreRecord {
                score_id: 7000 + i, beatmap_id: id, is_lazer: true, passed: true,
                mods_json: "[]".to_string(), rate_pct: 100,
                n320: 900, n300: 100, n200: 0, n100: 0, n50: 0, n_miss: 0,
                acc_305: 99.0, acc_320: 99.0, pp_official: Some(300.0),
                played_at: now - 1000, is_top100: true,
            });
        }
        let (plan_hi, _, _) = build_practice_plan_with_maps(
            &scores, &HashMap::new(), &dans, &meta, &styles, &HashSet::new(), &HashSet::new(),
            None, now, Some(&total_check), Some((Some((10.5, "RC 10+".into())), None)), None, None,
        );
        let (plan_base, _, _) = build_practice_plan_with_maps(
            &scores, &HashMap::new(), &dans, &meta, &styles, &HashSet::new(), &HashSet::new(),
            None, now, None, Some((Some((10.5, "RC 10+".into())), None)), None, None,
        );
        let js_hi = plan_hi.priorities.iter().find(|p| p.skill == "js").unwrap();
        let js_base = plan_base.priorities.iter().find(|p| p.skill == "js").unwrap();
        assert!(
            js_hi.comfort_dan - js_base.comfort_dan <= ADAPT_MAX_ABS + 1e-6,
            "total_adapt exceeded ADAPT_MAX_ABS: {} vs {}",
            js_hi.comfort_dan, js_base.comfort_dan
        );
        assert!(decayed_skill_offset(&total_check, "js", now) <= ADAPT_MAX_ABS);
    }

    #[test]
    fn adaptive_exponential_decay_0_14_60_days() {
        let now = 1_798_000_000;
        let mut st = AdaptiveState { schema_version: ADAPT_SCHEMA_VERSION, ..Default::default() };
        st.skill_dan_offset.insert("js".to_string(), 0.20);
        st.skill_dan_updated_at.insert("js".to_string(), now);

        assert!((decayed_skill_offset(&st, "js", now) - 0.20).abs() < 1e-6);
        assert!((decayed_skill_offset(&st, "js", now + 14 * 86_400) - 0.10).abs() < 1e-4);
        let d60 = decayed_skill_offset(&st, "js", now + 60 * 86_400);
        let expected_60 = 0.20 * 0.5_f64.powf(60.0 / 14.0);
        assert!((d60 - expected_60).abs() < 1e-4);
        assert!(d60 < 0.015);
    }

    #[test]
    fn adaptive_migration_v1_to_v2_resets_offsets_keeps_rotation_and_writes_backup() {
        let tmp_dir = std::env::temp_dir().join(format!(
            "taktix_adapt_mig_{}_{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let _ = fs::create_dir_all(&tmp_dir);
        let v1_json = r#"{"skill_dan_offset":{"js":0.98,"ln":-0.60},"applied_map_steps":{"fs:2026-12-27:1:100":0.14},"auto_score_ts":{"auto:123":1798000000},"last_fs_skills":["ln","cj"],"recent_fs_beatmapsets":{"999":1798000000},"fs_created_at":1798000000,"fs_created_date":"2026-12-29","last_updated_at":1798000000}"#;
        fs::write(tmp_dir.join("adaptive_training.json"), v1_json).unwrap();

        let (st, migrated) = load_adaptive_migrated(&tmp_dir, 1_798_500_000);
        assert!(migrated);
        assert_eq!(st.schema_version, ADAPT_SCHEMA_VERSION);
        assert!(st.skill_dan_offset.is_empty());
        assert!(st.auto_score_ts.is_empty());
        assert_eq!(st.last_fs_skills, vec!["ln".to_string(), "cj".to_string()]);
        assert_eq!(st.recent_fs_beatmapsets.get(&999), Some(&1_798_000_000));
        assert_eq!(st.applied_map_steps.get("fs:2026-12-27:1:100"), Some(&0.14));

        let bak_path = tmp_dir.join("adaptive_training.v1.bak");
        assert!(bak_path.is_file());
        assert_eq!(fs::read_to_string(&bak_path).unwrap(), v1_json);

        // Second load must NOT re-migrate.
        let (_, migrated_again) = load_adaptive_migrated(&tmp_dir, 1_798_500_100);
        assert!(!migrated_again);

        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn msd_weighting_threshold_ln_gating_and_exact_rate_only() {
        // RC map (ln_ratio=0.05) with LN value present must still drop LN completely.
        let msd = r#"[["Stream",13.38],["Jumpstream",14.15],["Handstream",8.10],["Stamina",14.64],["JackSpeed",8.50],["Chordjack",9.94],["Technical",15.59],["Overall",15.59],["LN",16.0]]"#;
        let w_rc = compute_msd_component_weights(msd, 0.05);
        assert!(w_rc.iter().all(|(k, _)| k != "ln"));
        assert!(w_rc.iter().all(|(k, _)| k != "cj" && k != "speedjack" && k != "hs"));
        let sum_rc: f64 = w_rc.iter().map(|(_, w)| *w).sum();
        assert!((sum_rc - 1.0).abs() < 1e-6);
        assert_eq!(w_rc[0].0, "tech");
        assert_eq!(w_rc[1].0, "js");
        assert_eq!(w_rc[2].0, "stream");

        // LN map (ln_ratio=0.45) keeps LN weight.
        let w_ln = compute_msd_component_weights(msd, 0.45);
        assert!(w_ln.iter().any(|(k, _)| k == "ln"));
        let sum_ln: f64 = w_ln.iter().map(|(_, w)| *w).sum();
        assert!((sum_ln - 1.0).abs() < 1e-6);

        // Missing exact rate_pct (score at 150%, dan only at 100%) must be skipped in sync_adaptive_from_all_scores.
        let db = Database::open_in_memory().unwrap();
        let tmp_dir = std::env::temp_dir().join(format!(
            "taktix_exact_rate_{}_{}",
            std::process::id(),
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(0)
        ));
        let _ = fs::create_dir_all(&tmp_dir);
        let now = chrono::Utc::now().timestamp();
        db.upsert_beatmap(&mk_bm_rec(5001, "js", 120.0, 0.05, false)).unwrap();
        let mut d100 = mk_dan_rec(5001, 10.5, "10+");
        d100.rate_pct = 100;
        d100.msd_json = r#"[["Jumpstream",20.0],["Technical",20.0],["Overall",20.0]]"#.to_string();
        db.upsert_dan_estimate(&d100).unwrap();
        // Also seed a second map WITH exact 100% rate so real_dan_override computes cleanly.
        db.upsert_beatmap(&mk_bm_rec(5002, "stream", 120.0, 0.02, false)).unwrap();
        let mut d100_b = mk_dan_rec(5002, 10.0, "10");
        d100_b.msd_json = r#"[["Stream",20.0],["Overall",20.0]]"#.to_string();
        db.upsert_dan_estimate(&d100_b).unwrap();

        db.upsert_recent_scores(&[
            PlayerScoreRecord {
                score_id: 8001, beatmap_id: 5001, is_lazer: true, passed: true,
                mods_json: r#"["DT"]"#.to_string(), rate_pct: 150,
                n320: 900, n300: 100, n200: 0, n100: 0, n50: 0, n_miss: 0,
                acc_305: 99.0, acc_320: 99.0, pp_official: Some(300.0),
                played_at: now - 300, is_top100: true,
            },
            PlayerScoreRecord {
                score_id: 8002, beatmap_id: 5002, is_lazer: true, passed: true,
                mods_json: "[]".to_string(), rate_pct: 100,
                n320: 800, n300: 200, n200: 0, n100: 0, n50: 0, n_miss: 0,
                acc_305: 96.0, acc_320: 96.0, pp_official: Some(250.0),
                played_at: now - 200, is_top100: true,
            },
        ]).unwrap();

        sync_adaptive_from_all_scores(&tmp_dir, &db);
        let st = load_adaptive(&tmp_dir);
        assert!(st.skill_dan_offset.get("js").is_none(), "score at 150% without exact 150% MSD must be skipped");
        assert!(st.skill_dan_offset.get("tech").is_none(), "score at 150% without exact 150% MSD must be skipped");
        let _ = fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn mashing_blocks_positive_dan_bump_and_boosts_priority() {
        assert!((apply_mashing_guard(0.10, true) - (-0.025)).abs() < 1e-6);
        assert!((apply_mashing_guard(-0.04, true) - (-0.04)).abs() < 1e-6);
        assert!((apply_mashing_guard(0.08, false) - 0.08).abs() < 1e-6);

        let db = Database::open_in_memory().unwrap();
        let now = chrono::Utc::now().timestamp();
        db.upsert_beatmap(&mk_bm_rec(6001, "cj", 120.0, 0.02, false)).unwrap();
        let mut d = mk_dan_rec(6001, 10.5, "10+");
        d.msd_json = r#"[["Chordjack",22.0],["JackSpeed",18.0],["Overall",22.0]]"#.to_string();
        db.upsert_dan_estimate(&d).unwrap();
        {
            let conn = db.conn.lock().unwrap();
            conn.execute(
                "INSERT INTO replay_diagnostics (
                    sha256, beatmap_md5, beatmap_id, played_at, rate_pct, unmatched_tap_pct,
                    ln_ratio, pause_count, first_half_acc, second_half_acc, first_half_miss, second_half_miss,
                    ln_has_separate, hold_count, ln_head_bad, ln_head_miss, ln_tail_bad, ln_tail_miss, analyzed_at
                ) VALUES ('aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa','m1',6001,?1,100,4.5,0.02,0,96.0,95.5,2,2,0,0,0,0,0,0,?1)",
                rusqlite::params![now - 100],
            ).unwrap();
        }
        let bms: HashMap<i64, _> = db.list_beatmaps().unwrap().into_iter().map(|b| (b.beatmap_id, b)).collect();
        let mut dan_map = HashMap::new();
        dan_map.insert((6001, 100), d);
        let sig = load_replay_adaptation_signals(&db, &bms, &dan_map, now - 86_400);
        assert!(sig.mash_flag_by_beatmap.contains(&(6001, 100)));
        assert!(sig.mash_priority_boost.get("cj").copied().unwrap_or(0.0) > 0.0);
        assert!(sig.mash_priority_boost.get("speedjack").copied().unwrap_or(0.0) > 0.0);
    }

    #[test]
    fn stamina_drop_tracks_separately_and_favors_stamina_maps() {
        assert!(is_stamina_drop_replay(0, 120.0, 97.2, 95.1, 3, 4));
        assert!(is_stamina_drop_replay(0, 120.0, 96.0, 95.5, 5, 10));
        assert!(!is_stamina_drop_replay(1, 120.0, 97.2, 94.0, 2, 12)); // paused -> ignored
        assert!(!is_stamina_drop_replay(0, 70.0, 97.2, 94.0, 2, 12));  // < 90s -> ignored
        assert!(!is_stamina_drop_replay(0, 120.0, 96.0, 95.8, 0, 1));  // tiny miss count -> ignored

        // Check pick_fs_budget_with_stamina favors stamina map inside same Dan window when stamina_nudge=true.
        let meta = vec![
            mk_meta(6101, "Burst JS", "4K", "ranked", 5.4, 180.0, 140, "js"),
            mk_meta(6102, "Endurance JS", "4K", "ranked", 5.4, 180.0, 140, "js"),
        ];
        let mut styles = HashMap::new();
        styles.insert(6101, "js".to_string());
        styles.insert(6102, "js".to_string());
        let mut dans = HashMap::new();
        let mut d1 = mk_dan_rec(6101, 10.5, "10+");
        d1.msd_json = r#"[["Jumpstream",22.0],["Stamina",14.0],["Overall",22.0]]"#.to_string();
        let mut d2 = mk_dan_rec(6102, 10.5, "10+");
        d2.msd_json = r#"[["Jumpstream",22.0],["Stamina",22.5],["Overall",22.5]]"#.to_string();
        dans.insert((6101, 100), d1);
        dans.insert((6102, 100), d2);
        let mut traps = HashSet::new();
        traps.insert(6102);
        let mut skill_dans = HashMap::new();
        skill_dans.insert("js".to_string(), 10.5);

        let picked = pick_fs_budget_with_stamina(
            "weakness", "focus", 96.0, 100, Some("js"), false, 10.5, 5.4,
            None, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(),
            &meta, &styles, &HashMap::new(), &dans, &HashSet::new(), &[], 0,
            65, 290, None, None, &HashMap::new(), true, &skill_dans, &HashMap::new(), &traps,
        ).expect("should pick endurance map");
        assert_eq!(picked.beatmap_id, 6102);

        // Stamina drop dampens negative penalty to JS/Tech in apply_weighted_adaptive_result.
        let mut st_norm = AdaptiveState { schema_version: ADAPT_SCHEMA_VERSION, ..Default::default() };
        let mut st_stam = AdaptiveState { schema_version: ADAPT_SCHEMA_VERSION, ..Default::default() };
        let w = vec![("js".to_string(), 0.6), ("tech".to_string(), 0.4)];
        apply_weighted_adaptive_result(&mut st_norm, "k".into(), &w, -2.5, "focus", false, false, 1000);
        apply_weighted_adaptive_result(&mut st_stam, "k".into(), &w, -2.5, "focus", false, true, 1000);
        assert!(st_stam.skill_dan_offset["js"].abs() < st_norm.skill_dan_offset["js"].abs() * 0.5);
        assert!(st_stam.skill_dan_offset["tech"].abs() < st_norm.skill_dan_offset["tech"].abs() * 0.5);
    }

    #[test]
    fn ln_95_acc_is_not_penalized_like_rc() {
        let ln_nudge = compute_adaptive_nudge_for_component(10.0, 10.0, 95.0, true, None).unwrap();
        let rc_nudge = compute_adaptive_nudge_for_component(10.0, 10.0, 95.0, false, Some("js")).unwrap();
        assert!(ln_nudge.abs() < 1e-6, "95% LN should be neutral, got {ln_nudge}");
        assert!(rc_nudge < -0.02, "95% RC below 95.5% bar should be negative, got {rc_nudge}");
        // Verify new RC floor 90.50% and pass bar 95.50% work in adaptive nudge while LN keeps 91.00% floor.
        assert!(compute_adaptive_nudge_for_component(10.0, 10.0, 90.49, false, Some("js")).is_none());
        assert!(compute_adaptive_nudge_for_component(10.0, 10.0, 90.50, false, Some("js")).is_some());
        assert!(compute_adaptive_nudge_for_component(10.0, 10.0, 90.90, true, None).is_none());
        assert!(compute_adaptive_nudge_for_component(10.0, 10.0, 95.50, false, Some("js")).unwrap().abs() < 1e-6);
    }

    #[test]
    fn priority_score_ranks_weaker_skill_higher_and_ignores_artificial_offset() {
        let now = 1_798_000_000;
        let mut meta = Vec::new();
        let mut styles = HashMap::new();
        let mut dans = HashMap::new();
        let mut scores = Vec::new();
        // Strong style: js @ 10.8 Dan; Weak style: cj @ 9.6 Dan.
        for i in 0..4 {
            let js_id = 9100 + i;
            meta.push(mk_meta(js_id, &format!("JS {i}"), "4K", "ranked", 5.6, 185.0, 120, "js"));
            styles.insert(js_id, "js".to_string());
            dans.insert((js_id, 100), mk_dan_rec(js_id, 10.8, "alpha"));
            scores.push(PlayerScoreRecord {
                score_id: 91000 + i, beatmap_id: js_id, is_lazer: true, passed: true,
                mods_json: "[]".to_string(), rate_pct: 100,
                n320: 700, n300: 300, n200: 0, n100: 0, n50: 0, n_miss: 0,
                acc_305: 96.5, acc_320: 96.5, pp_official: Some(300.0),
                played_at: now - 500, is_top100: true,
            });
            let cj_id = 9200 + i;
            meta.push(mk_meta(cj_id, &format!("CJ {i}"), "4K", "ranked", 5.1, 145.0, 120, "cj"));
            styles.insert(cj_id, "cj".to_string());
            dans.insert((cj_id, 100), mk_dan_rec(cj_id, 9.6, "9+"));
            scores.push(PlayerScoreRecord {
                score_id: 92000 + i, beatmap_id: cj_id, is_lazer: true, passed: true,
                mods_json: "[]".to_string(), rate_pct: 100,
                n320: 680, n300: 300, n200: 20, n100: 0, n50: 0, n_miss: 5,
                acc_305: 95.8, acc_320: 95.8, pp_official: Some(250.0),
                played_at: now - 500, is_top100: true,
            });
        }
        let mut adapt = AdaptiveState { schema_version: ADAPT_SCHEMA_VERSION, ..Default::default() };
        adapt.skill_dan_offset.insert("cj".to_string(), 0.25); // artificial boost must NOT hide real CJ gap
        adapt.skill_dan_updated_at.insert("cj".to_string(), now);

        let (plan_plain, _, _) = build_practice_plan_with_maps(
            &scores, &HashMap::new(), &dans, &meta, &styles, &HashSet::new(), &HashSet::new(),
            None, now, None, Some((Some((10.5, "RC 10+".into())), Some((9.5, "LN 9+".into())))), None, None,
        );
        let (plan_adapt, _, _) = build_practice_plan_with_maps(
            &scores, &HashMap::new(), &dans, &meta, &styles, &HashSet::new(), &HashSet::new(),
            None, now, Some(&adapt), Some((Some((10.5, "RC 10+".into())), Some((9.5, "LN 9+".into())))), None, None,
        );
        let cj_plain = plan_plain.priorities.iter().find(|p| p.skill == "cj").unwrap();
        let cj_adapt = plan_adapt.priorities.iter().find(|p| p.skill == "cj").unwrap();
        let js_adapt = plan_adapt.priorities.iter().find(|p| p.skill == "js").unwrap();
        assert!(cj_adapt.priority_score > js_adapt.priority_score, "weaker CJ must rank above JS");
        assert!((cj_adapt.priority_score - cj_plain.priority_score).abs() < 1e-6, "offset must not alter priority_score");

        // LN release issue triggers double reaction: higher priority + lower target Dan.
        let mut sig = ReplayAdaptationSignals::default();
        sig.ln_release_issue = 0.8;
        sig.ln_release_priority_boost = 14.4;
        sig.ln_release_dan_nudge = -0.144;
        let (plan_ln_bad, _, _) = build_practice_plan_with_maps(
            &scores, &HashMap::new(), &dans, &meta, &styles, &HashSet::new(), &HashSet::new(),
            None, now, None, Some((Some((10.5, "RC 10+".into())), Some((9.5, "LN 9+".into())))), Some(&sig), None,
        );
        let ln_plain = plan_plain.priorities.iter().find(|p| p.skill == "ln").unwrap();
        let ln_bad = plan_ln_bad.priorities.iter().find(|p| p.skill == "ln").unwrap();
        assert!(ln_bad.priority_score > ln_plain.priority_score + 10.0);
        assert!(ln_bad.comfort_dan < ln_plain.comfort_dan);
    }

    #[test]
    fn load_replay_analyzer_cue_does_not_deadlock_with_rows() {
        let db = Database::open_in_memory().unwrap();
        let now = chrono::Utc::now().timestamp();
        db.upsert_beatmap(&mk_bm_rec(7701, "js", 120.0, 0.02, false)).unwrap();
        let mut d = mk_dan_rec(7701, 10.5, "10+");
        d.msd_json = r#"[["Jumpstream",21.0],["Stamina",21.5],["Overall",21.5]]"#.to_string();
        db.upsert_dan_estimate(&d).unwrap();
        {
            let conn = db.conn.lock().unwrap();
            for i in 0..12 {
                let sha = format!("{i:064x}");
                conn.execute(
                    "INSERT INTO replay_diagnostics (
                        sha256, beatmap_md5, beatmap_id, played_at, rate_pct, unmatched_tap_pct,
                        ln_ratio, pause_count, acc_hdr, first_half_acc, second_half_acc,
                        first_half_miss, second_half_miss, ln_has_separate, hold_count,
                        ln_head_bad, ln_head_miss, ln_tail_bad, ln_tail_miss, analyzed_at
                    ) VALUES (?1,'m',7701,?2,100,0.5,0.02,0,96.0,97.5,95.2,2,8,0,0,0,0,0,0,?2)",
                    rusqlite::params![sha, now - 100 - i],
                ).unwrap();
            }
        }
        let cue = load_replay_analyzer_cue(&db).expect("should return cue without deadlock");
        assert_eq!(cue.sample_plays, 12);
        assert!(cue.stamina_nudge_active);
        assert!(cue.stamina_weakness > 0.5);
    }

    #[test]
    fn calibrated_ln_release_thresholds() {
        // Low ln_ratio (0.10) with 9ms split -> FALSE
        assert!(!is_ln_release_issue_replay(true, 40, 0.10, 1, 0, 5, 0, Some(0.0), Some(-9.0), 0, 0, 4, 0));
        // Clean 98.3% run with 7ms split and no tail errors -> FALSE
        assert!(!is_ln_release_issue_replay(true, 100, 0.40, 0, 0, 1, 0, Some(0.0), Some(-7.0), 0, 0, 1, 0));
        // High ln_ratio (0.40) with 2x tail bad -> TRUE
        assert!(is_ln_release_issue_replay(true, 120, 0.40, 5, 1, 14, 2, Some(0.0), Some(-3.0), 2, 1, 8, 2));
        // Median split >= 12ms WITH real tail errors -> TRUE
        assert!(is_ln_release_issue_replay(true, 120, 0.40, 1, 0, 5, 0, Some(0.0), Some(-13.0), 0, 0, 2, 0));
    }

    #[test]
    fn calibrated_mashing_levels_and_panic_segment() {
        assert_eq!(classify_mashing_level(0.4, false), 0);
        assert_eq!(classify_mashing_level(0.6, false), 1);
        assert_eq!(classify_mashing_level(0.95, false), 2);
        assert_eq!(classify_mashing_level(0.2, true), 2);
    }

    #[test]
    fn v2_stamina_norm_and_pattern_bursts_drive_signals() {
        let db = Database::open_in_memory().unwrap();
        let now = chrono::Utc::now().timestamp();
        db.upsert_beatmap(&mk_bm_rec(8801, "cj", 120.0, 0.02, false)).unwrap();
        let mut d = mk_dan_rec(8801, 10.0, "10");
        d.msd_json = r#"[["Chordjack",20.0],["Stream",16.0],["Overall",20.0]]"#.to_string();
        db.upsert_dan_estimate(&d).unwrap();
        let mut dan_map = HashMap::new();
        dan_map.insert((8801, 100), d);
        let bms: HashMap<i64, _> = db.list_beatmaps().unwrap().into_iter().map(|b| (b.beatmap_id, b)).collect();

        let bursts = r#"[{"start_sec":12,"len_sec":1.0,"miss_count":5,"seg_idx":2,"dominant_patterns":["chordjack"],"nps":18,"near_pause":false,"ln_miss_count":0},{"start_sec":40,"len_sec":1.0,"miss_count":6,"seg_idx":6,"dominant_patterns":["tech"],"nps":18,"near_pause":true,"ln_miss_count":0}]"#;
        let segs_panic = r#"[
            {"seg_idx":0,"start_sec":0,"end_sec":6,"real_sec":6,"notes":100,"nps":16.7,"ln_ratio":0,"has_pause_or_break":false,"acc":94,"miss_count":4,"bad_count":2,"judged_count":100,"unmatched_taps":4,"dominant_patterns":["chordjack"],"pattern_weights":{}},
            {"seg_idx":1,"start_sec":6,"end_sec":12,"real_sec":6,"notes":100,"nps":16.7,"ln_ratio":0,"has_pause_or_break":false,"acc":98,"miss_count":0,"bad_count":0,"judged_count":100,"unmatched_taps":0,"dominant_patterns":["js"],"pattern_weights":{}},
            {"seg_idx":2,"start_sec":12,"end_sec":18,"real_sec":6,"notes":100,"nps":16.7,"ln_ratio":0,"has_pause_or_break":false,"acc":98,"miss_count":0,"bad_count":0,"judged_count":100,"unmatched_taps":0,"dominant_patterns":["js"],"pattern_weights":{}},
            {"seg_idx":3,"start_sec":18,"end_sec":24,"real_sec":6,"notes":100,"nps":16.7,"ln_ratio":0,"has_pause_or_break":false,"acc":98,"miss_count":0,"bad_count":0,"judged_count":100,"unmatched_taps":0,"dominant_patterns":["js"],"pattern_weights":{}},
            {"seg_idx":4,"start_sec":24,"end_sec":30,"real_sec":6,"notes":100,"nps":16.7,"ln_ratio":0,"has_pause_or_break":false,"acc":98,"miss_count":0,"bad_count":0,"judged_count":100,"unmatched_taps":0,"dominant_patterns":["js"],"pattern_weights":{}}
        ]"#;
        {
            let conn = db.conn.lock().unwrap();
            // v2 replay with diffspike (stamina_norm_delta_acc = NULL) should NOT count as stamina drop!
            conn.execute(
                "INSERT INTO replay_diagnostics (
                    sha256, beatmap_md5, beatmap_id, played_at, rate_pct, unmatched_tap_pct,
                    ln_ratio, pause_count, acc_hdr, first_half_acc, second_half_acc,
                    first_half_miss, second_half_miss, ln_has_separate, hold_count,
                    ln_head_bad, ln_head_miss, ln_tail_bad, ln_tail_miss, analyzed_at,
                    analyzer_version, segments_json, miss_bursts_json, stamina_norm_delta_acc
                ) VALUES (?1,'m',8801,?2,100,0.3,0.02,0,93.0,98.0,92.0,1,12,0,0,0,0,0,0,?2,2,?3,?4,NULL)",
                rusqlite::params![format!("{:064x}", 10), now - 50, segs_panic, bursts],
            ).unwrap();
        }
        let sig = load_replay_adaptation_signals(&db, &bms, &dan_map, now - 86_400);
        assert_eq!(sig.stamina_drop_count, 0, "diffspike must not trigger stamina drop");
        assert!(sig.mash_flag_by_beatmap.contains(&(8801, 100)), "panic segment must flag mash");
        assert!(sig.pattern_priority_boost.get("cj").copied().unwrap_or(0.0) > 0.0);
        assert!(sig.pattern_priority_boost.get("tech").is_none(), "near_pause burst must be ignored");
    }

    #[test]
    fn normalized_bursts_and_mashing_stats_stay_consistent() {
        let db = Database::open_in_memory().unwrap();
        let now = chrono::Utc::now().timestamp();
        db.upsert_beatmap(&mk_bm_rec(8901, "js", 120.0, 0.02, false)).unwrap();
        db.upsert_beatmap(&mk_bm_rec(8902, "speedjack", 120.0, 0.02, false)).unwrap();
        let mut d_js = mk_dan_rec(8901, 10.5, "10+");
        d_js.msd_json = r#"[["Jumpstream",21.0],["Overall",21.0]]"#.to_string();
        let mut d_sj = mk_dan_rec(8902, 9.5, "9+");
        d_sj.msd_json = r#"[["Jack",19.0],["Overall",19.0]]"#.to_string();
        db.upsert_dan_estimate(&d_js).unwrap();
        db.upsert_dan_estimate(&d_sj).unwrap();
        let mut dan_map = HashMap::new();
        dan_map.insert((8901, 100), d_js);
        dan_map.insert((8902, 100), d_sj);
        let bms: HashMap<i64, _> = db.list_beatmaps().unwrap().into_iter().map(|b| (b.beatmap_id, b)).collect();

        let mk_segs = |pat: &str, count: usize, panic_idx: Option<usize>| -> String {
            let v: Vec<serde_json::Value> = (0..count).map(|i| {
                let unm = if panic_idx == Some(i) { 4 } else { 0 };
                serde_json::json!({
                    "seg_idx": i, "start_sec": i as f64 * 6.0, "end_sec": (i + 1) as f64 * 6.0,
                    "real_sec": 6.0, "notes": 100, "nps": 16.7, "ln_ratio": 0.0,
                    "has_pause_or_break": false, "acc": 97.8, "miss_count": 0, "bad_count": 0,
                    "judged_count": 100, "unmatched_taps": unm, "dominant_patterns": [pat],
                    "pattern_weights": {}
                })
            }).collect();
            serde_json::to_string(&v).unwrap()
        };
        let mk_bursts = |pat: &str, count: usize| -> String {
            let v: Vec<serde_json::Value> = (0..count).map(|i| {
                serde_json::json!({
                    "start_sec": i as f64 * 3.0, "len_sec": 0.8, "miss_count": 4,
                    "seg_idx": 0, "dominant_patterns": [pat], "nps": 16.7,
                    "near_pause": false, "ln_miss_count": 0
                })
            }).collect();
            serde_json::to_string(&v).unwrap()
        };

        {
            let conn = db.conn.lock().unwrap();
            // 10 clean high-volume JS replays: 100 windows total, only 1 burst total -> 1.0/100
            for i in 0..10 {
                let bursts = if i == 0 { mk_bursts("js", 1) } else { "[]".to_string() };
                conn.execute(
                    "INSERT INTO replay_diagnostics (
                        sha256, beatmap_md5, beatmap_id, played_at, rate_pct, unmatched_tap_pct,
                        ln_ratio, pause_count, acc_hdr, first_half_acc, second_half_acc,
                        first_half_miss, second_half_miss, ln_has_separate, hold_count,
                        ln_head_bad, ln_head_miss, ln_tail_bad, ln_tail_miss, analyzed_at,
                        analyzer_version, segments_json, miss_bursts_json
                    ) VALUES (?1,'m',8901,?2,100,0.10,0.02,0,97.8,97.8,97.8,0,0,0,0,0,0,0,0,?2,2,?3,?4)",
                    rusqlite::params![format!("{:064x}", 100 + i), now - 50 - i, mk_segs("js", 10, None), bursts],
                ).unwrap();
            }
            // 1 soft-warn JS replay (0.6%)
            conn.execute(
                "INSERT INTO replay_diagnostics (
                    sha256, beatmap_md5, beatmap_id, played_at, rate_pct, unmatched_tap_pct,
                    ln_ratio, pause_count, acc_hdr, first_half_acc, second_half_acc,
                    first_half_miss, second_half_miss, ln_has_separate, hold_count,
                    ln_head_bad, ln_head_miss, ln_tail_bad, ln_tail_miss, analyzed_at,
                    analyzer_version, segments_json, miss_bursts_json
                ) VALUES (?1,'m',8901,?2,100,0.60,0.02,0,96.5,96.5,96.5,1,1,0,0,0,0,0,0,?2,2,?3,'[]')",
                rusqlite::params![format!("{:064x}", 200), now - 40, mk_segs("js", 10, None)],
            ).unwrap();
            // 1 rare Speedjack replay: 10 windows, 4 bursts (40/100!) + 1 panic window -> hard mash
            conn.execute(
                "INSERT INTO replay_diagnostics (
                    sha256, beatmap_md5, beatmap_id, played_at, rate_pct, unmatched_tap_pct,
                    ln_ratio, pause_count, acc_hdr, first_half_acc, second_half_acc,
                    first_half_miss, second_half_miss, ln_has_separate, hold_count,
                    ln_head_bad, ln_head_miss, ln_tail_bad, ln_tail_miss, analyzed_at,
                    analyzer_version, segments_json, miss_bursts_json
                ) VALUES (?1,'m',8902,?2,100,0.20,0.02,0,95.0,95.0,95.0,2,2,0,0,0,0,0,0,?2,2,?3,?4)",
                rusqlite::params![format!("{:064x}", 201), now - 30, mk_segs("speedjack", 10, Some(2)), mk_bursts("speedjack", 4)],
            ).unwrap();
        }

        let sig = load_replay_adaptation_signals(&db, &bms, &dan_map, now - 86_400);
        let js_boost = sig.pattern_priority_boost.get("js").copied().unwrap_or(0.0);
        let sj_boost = sig.pattern_priority_boost.get("speedjack").copied().unwrap_or(0.0);
        assert!(js_boost < 0.01, "clean frequent JS should not get burst boost, got {js_boost}");
        assert!(sj_boost >= 8.0, "rare choke speedjack should get strong boost, got {sj_boost}");
        assert_eq!(sig.top_choke_patterns.first().map(String::as_str), Some("speedjack"));
        assert_eq!(sig.mashing_hard_plays, 1);
        assert_eq!(sig.mashing_soft_plays, 1);
        assert_eq!(sig.panic_windows_total, 1);
        assert_eq!(sig.mashing_hard_by_skill.get("speedjack").copied().unwrap_or(0), 1);
        assert_eq!(sig.panic_windows_by_skill.get("speedjack").copied().unwrap_or(0), 1);

        let cue = load_replay_analyzer_cue(&db).expect("cue should load");
        assert_eq!(cue.mashing_hard_plays_count, sig.mashing_hard_plays);
        assert_eq!(cue.mashing_soft_plays_count, sig.mashing_soft_plays);
        assert_eq!(cue.panic_windows_total, sig.panic_windows_total);
    }

    #[test]
    fn focus_prefers_oldest_cooldown_in_tight_window_over_easy_map_and_blocks_ln34() {
        let now = 1_800_000_000_i64;
        let mut ln34 = mk_meta(104, "Stream LN34", "Hard", "ranked", 4.90, 175.0, 130, "stream");
        ln34.ln_percent = 34.0;
        let meta = vec![
            mk_meta(101, "Old Cooldown 10d", "Exp", "ranked", 5.05, 175.0, 130, "stream"),
            mk_meta(102, "Recent Cooldown 2d", "Exp", "ranked", 5.10, 175.0, 130, "stream"),
            mk_meta(103, "Too Easy Free", "Norm", "ranked", 4.40, 150.0, 130, "stream"),
            ln34,
        ];
        let mut styles = HashMap::new();
        let mut dans = HashMap::new();
        for (id, d) in [(101, 10.30), (102, 10.45), (103, 8.55), (104, 10.35)] {
            styles.insert(id, "stream".to_string());
            dans.insert((id, 100), mk_dan_rec(id, d, "10"));
        }
        let mut skill_dans = HashMap::new();
        skill_dans.insert("stream".to_string(), 10.56);
        let mut skill_srs = HashMap::new();
        skill_srs.insert("stream".to_string(), 5.80);

        let mut recent_ts = HashMap::new();
        recent_ts.insert(2101_i64, now - 10 * 86_400); // mk_meta sets beatmapset_id = 2000 + id
        recent_ts.insert(2102_i64, now - 2 * 86_400);
        let used_hist: HashSet<i64> = recent_ts.keys().copied().collect();
        let mut used_cur = HashSet::new();
        let mut used_ids = HashSet::new();

        // First pick must prefer oldest cooldown (101, 10d ago) over easy free map (103) and LN 34% (104).
        let (first, is_rel1) = pick_weakness_with_related_ids(
            "stream", false, 96.0, 10.99, 5.80,
            &used_hist, &used_cur, &used_ids,
            &HashSet::new(), &HashSet::new(),
            &meta, &styles, &HashMap::new(), &dans, &HashSet::new(), &[], 3,
            95, 290, None, None, &HashMap::new(), false,
            &skill_dans, &skill_srs, &HashSet::new(), Some(&recent_ts),
        ).expect("should pick oldest cooldown map in tight window");
        assert!(!is_rel1);
        assert_eq!(first.beatmap_id, 101);

        // After excluding 101 in current session, second pick must take 102 (2d ago), still NOT 103 or 104.
        used_cur.insert(first.beatmapset_id);
        used_ids.insert(first.beatmap_id);
        let (second, is_rel2) = pick_weakness_with_related_ids(
            "stream", false, 96.0, 10.99, 5.80,
            &used_hist, &used_cur, &used_ids,
            &HashSet::new(), &HashSet::new(),
            &meta, &styles, &HashMap::new(), &dans, &HashSet::new(), &[], 0,
            95, 290, None, None, &HashMap::new(), false,
            &skill_dans, &skill_srs, &HashSet::new(), Some(&recent_ts),
        ).expect("should pick second cooldown map in tight window");
        assert!(!is_rel2);
        assert_eq!(second.beatmap_id, 102);
    }

    #[test]
    fn recent_fs_cooldown_records_only_played_or_manual_done_maps() {
        let dir = std::env::temp_dir().join(format!("taktix_cd_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let db = Database::open_in_memory().unwrap();
        let now = chrono::Utc::now().timestamp();
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();

        let st = AdaptiveState {
            schema_version: ADAPT_SCHEMA_VERSION,
            fs_created_at: now - 600,
            fs_created_date: today.clone(),
            last_updated_at: now - 600,
            ..Default::default()
        };
        save_adaptive(&dir, &st);

        // Only 202 has a passed score after fs_created_at.
        {
            let conn = db.conn.lock().unwrap();
            conn.execute(
                "INSERT INTO player_scores (
                    score_id, beatmap_id, is_lazer, passed, mods_json, rate_pct,
                    n320, n300, n200, n100, n50, n_miss, acc_305, acc_320,
                    pp_official, played_at, is_top100
                ) VALUES (99001, 202, 1, 1, '[]', 100, 500, 200, 5, 0, 0, 2, 96.2, 96.2, 200.0, ?1, 0)",
                rusqlite::params![now - 100],
            ).unwrap();
        }

        let mk_item = |id: i64| FullSessionItem {
            block: "weakness".to_string(), beatmap_id: id, beatmapset_id: 3000 + id,
            role: "focus".to_string(), target_acc: 96.0, target_rate_pct: 100,
            skill: "stream".to_string(), dan_label: Some("RC 10+".to_string()),
            status: "ranked".to_string(), rosu_sr: 5.0, bpm: 170.0, ln_percent: 2.0,
            total_length: 120, in_lazer_library: false, played: false, manual_done: false,
            meta: cache_to_meta(&mk_meta(id, "T", "V", "ranked", 5.0, 170.0, 120, "stream")),
            display_style: Some("speed".to_string()),
        };
        let plan = FullSessionPlan {
            created_date: today, created_at: now - 600, length_mode: "normal".to_string(),
            focus_override: None, focus_skill: "stream".to_string(), focus_label: "Stream / Speed".to_string(),
            rc_dan: 11.3, rc_dan_label: "RC Alpha++".to_string(), ln_dan: 11.2, ln_dan_label: "LN Yoake+".to_string(),
            est_minutes: 30, items: vec![mk_item(201), mk_item(202), mk_item(203)],
            manual_done_ids: vec![203], completed_count: 2, total_count: 3,
            priorities: Vec::new(), rotated_reason: None, adaptive_active: true,
            global_avg_acc: 96.0, replay_cue: None, focus_backfill_note: None,
        };

        record_adaptive_from_fs(&dir, &db, &plan);
        let reloaded = load_adaptive(&dir);
        assert!(!reloaded.recent_fs_beatmapsets.contains_key(&3201), "unplayed mapset must not enter 14d cooldown");
        assert!(reloaded.recent_fs_beatmapsets.contains_key(&3202), "played mapset must enter 14d cooldown");
        assert!(reloaded.recent_fs_beatmapsets.contains_key(&3203), "manual_done mapset must enter 14d cooldown");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn push_for_strong_js_above_global_rc_dan_keeps_non_empty_window() {
        let rc_dan = 11.34;
        let js_dan = 12.70;
        let p_dan = compute_push_target_dan(rc_dan, js_dan, 0.02);
        assert!(
            p_dan >= js_dan + 0.35,
            "p_dan ({p_dan:.2}) must stay at or above JS Push floor ({:.2})",
            js_dan + 0.35
        );

        let meta = vec![
            mk_meta(501, "Too Easy JS", "V", "ranked", 6.2, 180.0, 140, "js"),
            mk_meta(502, "Valid Push JS", "V", "ranked", 6.4, 185.0, 140, "js"),
            mk_meta(503, "Too Hard JS", "V", "ranked", 6.9, 195.0, 140, "js"),
        ];
        let mut styles = HashMap::new();
        for id in [501, 502, 503] { styles.insert(id, "js".to_string()); }
        let mut dans = HashMap::new();
        dans.insert((501, 100), mk_dan_rec(501, 13.00, "js")); // < 13.05
        dans.insert((502, 100), mk_dan_rec(502, 13.20, "js")); // inside [13.05, 13.55]
        dans.insert((503, 100), mk_dan_rec(503, 13.70, "js")); // > 13.55
        let mut skill_dans = HashMap::new();
        skill_dans.insert("js".to_string(), js_dan);
        let mut skill_srs = HashMap::new();
        skill_srs.insert("js".to_string(), 6.09);

        let picked = pick_fs_budget_with_skills(
            "push", "push", 94.0, 100, Some("js"), false, p_dan, 6.59,
            None, &HashSet::new(), &HashSet::new(), &HashSet::new(),
            &meta, &styles, &HashMap::new(), &dans, &HashSet::new(), &[], 0,
            115, 290, None, None, &HashMap::new(), false, &skill_dans, &skill_srs,
        ).expect("JS Push must pick a valid map above 12.70 Dan even when rc_dan is 11.34");
        assert_eq!(picked.beatmap_id, 502);
    }

    #[test]
    fn manual_speedjack_prefers_related_cj_in_narrow_window_over_far_easier_speedjack() {
        let meta = vec![
            mk_meta(601, "Easy Speedjack", "V", "ranked", 4.8, 165.0, 120, "speedjack"),
            mk_meta(602, "On-Level CJ", "V", "ranked", 5.5, 175.0, 120, "cj"),
        ];
        let mut styles = HashMap::new();
        styles.insert(601, "speedjack".to_string());
        styles.insert(602, "cj".to_string());
        let mut dans = HashMap::new();
        dans.insert((601, 100), mk_dan_rec(601, 8.5, "speedjack"));
        dans.insert((602, 100), mk_dan_rec(602, 10.5, "cj"));
        let mut skill_dans = HashMap::new();
        skill_dans.insert("speedjack".to_string(), 10.5);
        skill_dans.insert("cj".to_string(), 10.5);
        let mut skill_srs = HashMap::new();
        skill_srs.insert("speedjack".to_string(), 5.5);
        skill_srs.insert("cj".to_string(), 5.5);

        let (picked, is_rel) = pick_weakness_with_related_ids(
            "speedjack", false, 96.0, 10.5, 5.5,
            &HashSet::new(), &HashSet::new(), &HashSet::new(),
            &HashSet::new(), &HashSet::new(),
            &meta, &styles, &HashMap::new(), &dans, &HashSet::new(), &[], 0,
            95, 290, None, None, &HashMap::new(), false,
            &skill_dans, &skill_srs, &HashSet::new(), None,
        ).expect("should fall back to related CJ 10.5 instead of speedjack 8.5");
        assert!(is_rel, "expected related-style fallback");
        assert_eq!(picked.beatmap_id, 602);
        assert_eq!(picked.skill, "cj");
    }

    #[test]
    fn auto_rotation_skips_rare_style_with_fewer_than_two_narrow_maps() {
        let meta = vec![
            mk_meta(701, "Only SJ", "V", "ranked", 5.5, 175.0, 120, "speedjack"),
            mk_meta(702, "CJ One", "V", "ranked", 5.5, 175.0, 120, "cj"),
            mk_meta(703, "CJ Two", "V", "ranked", 5.5, 175.0, 120, "cj"),
        ];
        let mut styles = HashMap::new();
        styles.insert(701, "speedjack".to_string());
        styles.insert(702, "cj".to_string());
        styles.insert(703, "cj".to_string());
        let mut dans = HashMap::new();
        dans.insert((701, 100), mk_dan_rec(701, 10.5, "speedjack"));
        dans.insert((702, 100), mk_dan_rec(702, 10.4, "cj"));
        dans.insert((703, 100), mk_dan_rec(703, 10.6, "cj"));
        let mut skill_dans = HashMap::new();
        skill_dans.insert("speedjack".to_string(), 10.5);
        skill_dans.insert("cj".to_string(), 10.5);
        let mut skill_srs = HashMap::new();
        skill_srs.insert("speedjack".to_string(), 5.5);
        skill_srs.insert("cj".to_string(), 5.5);

        let sj_cnt = count_weakness_narrow_maps(
            "speedjack", false, 10.5, 5.5,
            &HashSet::new(), &HashSet::new(), &HashSet::new(),
            &meta, &styles, &HashMap::new(), &dans, &HashMap::new(),
            &skill_dans, &skill_srs, 290,
        );
        let cj_cnt = count_weakness_narrow_maps(
            "cj", false, 10.5, 5.5,
            &HashSet::new(), &HashSet::new(), &HashSet::new(),
            &meta, &styles, &HashMap::new(), &dans, &HashMap::new(),
            &skill_dans, &skill_srs, 290,
        );
        assert_eq!(sj_cnt, 1);
        assert_eq!(cj_cnt, 2);

        let priorities = vec![
            SkillDiagnosis {
                skill: "speedjack".to_string(), label: "Speedjack".to_string(),
                comfort_sr: 5.5, comfort_dan: 10.5, dan_label: "10+".to_string(),
                avg_acc: 95.0, total_plays: 5, recent_30_plays: 2,
                priority_score: 50.0, reason: "Top priority rare style".to_string(),
            },
            SkillDiagnosis {
                skill: "cj".to_string(), label: "Chordjack".to_string(),
                comfort_sr: 5.5, comfort_dan: 10.5, dan_label: "10+".to_string(),
                avg_acc: 95.5, total_plays: 10, recent_30_plays: 4,
                priority_score: 30.0, reason: "Second priority with enough maps".to_string(),
            },
        ];
        let mut narrow_counts = HashMap::new();
        narrow_counts.insert("speedjack".to_string(), sj_cnt);
        narrow_counts.insert("cj".to_string(), cj_cnt);

        let chosen = choose_auto_focus_skill(&priorities, &[], None, &narrow_counts);
        assert_eq!(chosen, "cj");
    }

    #[test]
    fn coach_ignores_played_recent_but_blocks_manual_skip() {
        let db = Database::open_in_memory().unwrap();
        db.add_played_or_dismissed(801, 2801, "played_recent").unwrap();
        db.add_played_or_dismissed(802, 2802, "manual_skip").unwrap();

        let all_dismissed = db.get_dismissed_beatmap_ids().unwrap();
        assert!(all_dismissed.contains(&801));
        assert!(all_dismissed.contains(&802));

        let manual_dismissed = db.get_manually_dismissed_beatmap_ids().unwrap();
        assert!(!manual_dismissed.contains(&801), "played_recent must not block coach");
        assert!(manual_dismissed.contains(&802), "manual_skip must still block coach");

        let meta = vec![
            mk_meta(801, "Played Recent Stream", "V", "ranked", 5.5, 175.0, 120, "stream"),
            mk_meta(802, "Manual Skip Stream", "V", "ranked", 5.5, 175.0, 120, "stream"),
        ];
        let mut styles = HashMap::new();
        styles.insert(801, "stream".to_string());
        styles.insert(802, "stream".to_string());
        let mut dans = HashMap::new();
        dans.insert((801, 100), mk_dan_rec(801, 10.5, "stream"));
        dans.insert((802, 100), mk_dan_rec(802, 10.5, "stream"));
        let mut skill_dans = HashMap::new();
        skill_dans.insert("stream".to_string(), 10.5);
        let mut skill_srs = HashMap::new();
        skill_srs.insert("stream".to_string(), 5.5);

        let (picked, _) = pick_weakness_with_related_ids(
            "stream", false, 96.0, 10.5, 5.5,
            &HashSet::new(), &HashSet::new(), &HashSet::new(),
            &manual_dismissed, &HashSet::new(),
            &meta, &styles, &HashMap::new(), &dans, &HashSet::new(), &[], 0,
            95, 290, None, None, &HashMap::new(), false,
            &skill_dans, &skill_srs, &HashSet::new(), None,
        ).expect("played_recent map should still be eligible");
        assert_eq!(picked.beatmap_id, 801);

        // Also ensure manual_skip alone returns None when it's the only map in the pool.
        let only_skipped = vec![mk_meta(802, "Manual Skip Stream", "V", "ranked", 5.5, 175.0, 120, "stream")];
        let skipped_pick = pick_weakness_with_related_ids(
            "stream", false, 96.0, 10.5, 5.5,
            &HashSet::new(), &HashSet::new(), &HashSet::new(),
            &manual_dismissed, &HashSet::new(),
            &only_skipped, &styles, &HashMap::new(), &dans, &HashSet::new(), &[], 0,
            95, 290, None, None, &HashMap::new(), false,
            &skill_dans, &skill_srs, &HashSet::new(), None,
        );
        assert!(skipped_pick.is_none(), "manual_skip map must never be picked");
    }

    fn seed_test_beatmap_and_dan(db: &Database, id: i64, set_id: i64, style: &str, dan_val: f64, sr: f64) {
        let msd = format!(
            r#"[["Stream",{dan_val:.2}],["Jumpstream",{:.2}],["Handstream",{:.2}],["JackSpeed",{:.2}],["Chordjack",{:.2}],["Technical",{:.2}]]"#,
            dan_val - 0.8, dan_val - 1.0, dan_val - 1.2, dan_val - 1.1, dan_val - 1.0
        );
        let conn = db.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO beatmaps (
                beatmap_id, beatmapset_id, key_count, ranked_status, drain_sec, bpm_mode,
                ln_ratio, dominant_style, in_lazer_library, is_vibro_base, has_bpm_gimmick, is_stamina_trap
            ) VALUES (?1, ?2, 4, 'ranked', 120.0, 180.0, 0.05, ?3, 1, 0, 0, 0)",
            rusqlite::params![id, set_id, style],
        ).unwrap();
        conn.execute(
            "INSERT INTO beatmap_metrics_by_rate (beatmap_id, rate_pct, rosu_sr) VALUES (?1, 100, ?2)",
            rusqlite::params![id, sr],
        ).unwrap();
        conn.execute(
            "INSERT INTO dan_estimates_cache (
                beatmap_id, rate_pct, family, display_name, raw_dan, confidence,
                rice_raw_dan, rice_display_name, primary_tile, tiles_json, msd_json, ln_ratio
            ) VALUES (?1, 100, 'RC', 'RC 10+', ?2, 0.9, ?2, 'RC 10+', ?3, '[]', ?4, 0.05)",
            rusqlite::params![id, dan_val, style, msd],
        ).unwrap();
    }

    fn insert_test_score(db: &Database, score_id: i64, beatmap_id: i64, acc: f64, played_at: i64) {
        let conn = db.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO player_scores (
                score_id, beatmap_id, is_lazer, passed, mods_json, rate_pct,
                n320, n300, n200, n100, n50, n_miss, acc_305, acc_320,
                pp_official, played_at, is_top100
            ) VALUES (?1, ?2, 1, 1, '[]', 100, 600, 150, 5, 0, 0, 1, ?3, ?3, 250.0, ?4, 0)",
            rusqlite::params![score_id, beatmap_id, acc, played_at],
        ).unwrap();
    }

    fn make_saved_session(created_date: &str, created_at: i64, focus_skill: &str, item_ids: &[(i64, i64, &str)]) -> FullSessionPlan {
        let items = item_ids
            .iter()
            .map(|&(id, set_id, role)| FullSessionItem {
                block: if role == "push" { "push" } else if role == "finisher" { "finisher" } else { "weakness" }.to_string(),
                beatmap_id: id,
                beatmapset_id: set_id,
                role: role.to_string(),
                target_acc: if role == "push" { 94.0 } else { 96.0 },
                target_rate_pct: 100,
                skill: focus_skill.to_string(),
                dan_label: Some("RC 10+".to_string()),
                status: "ranked".to_string(),
                rosu_sr: 5.2,
                bpm: 180.0,
                ln_percent: 5.0,
                total_length: 130,
                in_lazer_library: true,
                played: false,
                manual_done: false,
                meta: cache_to_meta(&mk_meta(id, &format!("Map {id}"), "Diff", "ranked", 5.2, 180.0, 130, focus_skill)),
                display_style: Some(focus_skill.to_string()),
            })
            .collect();
        FullSessionPlan {
            created_date: created_date.to_string(),
            created_at,
            length_mode: "normal".to_string(),
            focus_override: None,
            focus_skill: focus_skill.to_string(),
            focus_label: "Stream / Speed".to_string(),
            rc_dan: 10.5,
            rc_dan_label: "RC 10+".to_string(),
            ln_dan: 10.0,
            ln_dan_label: "LN 10".to_string(),
            est_minutes: 30,
            items,
            manual_done_ids: Vec::new(),
            completed_count: 0,
            total_count: item_ids.len(),
            priorities: vec![SkillDiagnosis {
                skill: focus_skill.to_string(),
                label: "Stream / Speed".to_string(),
                comfort_sr: 5.2,
                comfort_dan: 10.5,
                dan_label: "RC 10+".to_string(),
                avg_acc: 96.0,
                total_plays: 10,
                recent_30_plays: 10,
                priority_score: 5.0,
                reason: "test".to_string(),
            }],
            rotated_reason: None,
            adaptive_active: true,
            global_avg_acc: 96.0,
            replay_cue: None,
            focus_backfill_note: None,
        }
    }

    #[test]
    fn after_day_change_read_only_does_not_replace_saved_session() {
        let dir = std::env::temp_dir().join(format!("taktix_daychange_ro_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let db = Database::open_in_memory().unwrap();
        let now = chrono::Utc::now().timestamp();
        let yesterday = (chrono::Local::now() - chrono::Duration::days(1)).format("%Y-%m-%d").to_string();

        seed_test_beatmap_and_dan(&db, 9101, 19101, "stream", 10.5, 5.2);
        seed_test_beatmap_and_dan(&db, 9102, 19102, "stream", 10.8, 5.4);

        let prev_plan = make_saved_session(&yesterday, now - 6 * 3600, "stream", &[(9101, 19101, "focus"), (9102, 19102, "push")]);
        save_fs(&dir.join("full_session.json"), &prev_plan);
        let st = AdaptiveState {
            schema_version: ADAPT_SCHEMA_VERSION,
            fs_created_at: now - 6 * 3600,
            fs_created_date: yesterday.clone(),
            last_updated_at: now - 6 * 3600,
            ..Default::default()
        };
        save_adaptive(&dir, &st);

        // First new score played after day change.
        insert_test_score(&db, 70001, 9101, 97.5, now);

        let read_back = read_full_session_inner(&dir, &db).unwrap().expect("saved session should be returned");
        assert_eq!(read_back.created_date, yesterday, "background read must keep yesterday's session");
        assert_eq!(
            read_back.items.iter().map(|i| i.beatmap_id).collect::<Vec<_>>(),
            vec![9101, 9102],
            "background read must not swap the session list"
        );
        assert!(read_back.items[0].played, "read-only refresh should still mark newly played map as played");

        // File on disk must remain untouched (still yesterday's session) and adaptive state unchanged.
        let on_disk = load_saved_fs(&dir.join("full_session.json")).unwrap();
        assert_eq!(on_disk.created_date, yesterday);
        let st_after = load_adaptive(&dir);
        assert_eq!(st_after.fs_created_date, yesterday);
        assert!(st_after.recent_fs_beatmapsets.is_empty(), "read-only call must not mutate adaptive cooldowns");

        // get_dan_summary_inner must also be strictly read-only.
        let dan = get_dan_summary_inner(&dir, &db).unwrap().expect("dan summary");
        assert!(dan.rc_dan > 0.0);
        assert_eq!(load_saved_fs(&dir.join("full_session.json")).unwrap().created_date, yesterday);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn scores_from_hours_ago_while_app_closed_settle_previous_session() {
        let dir = std::env::temp_dir().join(format!("taktix_closed_settle_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let db = Database::open_in_memory().unwrap();
        let now = chrono::Utc::now().timestamp();
        let yesterday = (chrono::Local::now() - chrono::Duration::days(1)).format("%Y-%m-%d").to_string();

        seed_test_beatmap_and_dan(&db, 9201, 19201, "stream", 10.5, 5.2);
        seed_test_beatmap_and_dan(&db, 9202, 19202, "stream", 10.6, 5.3);
        seed_test_beatmap_and_dan(&db, 9203, 19203, "stream", 10.9, 5.5);

        let prev_created_at = now - 6 * 3600; // within 24 h API window
        let prev_plan = make_saved_session(
            &yesterday,
            prev_created_at,
            "stream",
            &[(9201, 19201, "focus"), (9202, 19202, "focus"), (9203, 19203, "push")],
        );
        save_fs(&dir.join("full_session.json"), &prev_plan);
        let st = AdaptiveState {
            schema_version: ADAPT_SCHEMA_VERSION,
            fs_created_at: prev_created_at,
            fs_created_date: yesterday.clone(),
            last_updated_at: prev_created_at,
            ..Default::default()
        };
        save_adaptive(&dir, &st);

        // Simulate 2 focus scores played 3 hours ago while app was closed, now fetched before creating new session.
        insert_test_score(&db, 70101, 9201, 97.4, now - 3 * 3600);
        insert_test_score(&db, 70102, 9202, 97.6, now - 3 * 3600 + 180);

        let new_plan = get_or_build_full_session_inner(&dir, &db, Some("normal".to_string()), None, false, true)
            .expect("should build today's session");
        assert_eq!(new_plan.created_date, chrono::Local::now().format("%Y-%m-%d").to_string());

        let st_after = load_adaptive(&dir);
        assert!(
            st_after.recent_fs_beatmapsets.contains_key(&19201),
            "played map 9201 from 3h ago must enter 14d cooldown"
        );
        assert!(
            st_after.recent_fs_beatmapsets.contains_key(&19202),
            "played map 9202 from 3h ago must enter 14d cooldown"
        );
        assert!(
            !st_after.recent_fs_beatmapsets.contains_key(&19203),
            "unplayed map must not enter 14d cooldown"
        );
        let block_key = format!("fsblock:{yesterday}:stream");
        assert!(
            st_after.applied_map_steps.contains_key(&block_key),
            "previous session block overload step ({block_key}) must be settled"
        );
        assert!(
            st_after.pending_fs_settlements.is_empty(),
            "no pending settlements should remain when sync succeeded"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn offline_fallback_allows_entry_and_settles_only_pre_cutoff_scores_after_sync() {
        let dir = std::env::temp_dir().join(format!("taktix_offline_fb_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let db = Database::open_in_memory().unwrap();
        let now = chrono::Utc::now().timestamp();
        let yesterday = (chrono::Local::now() - chrono::Duration::days(1)).format("%Y-%m-%d").to_string();

        seed_test_beatmap_and_dan(&db, 9301, 19301, "stream", 10.5, 5.2);
        seed_test_beatmap_and_dan(&db, 9302, 19302, "stream", 10.6, 5.3);
        seed_test_beatmap_and_dan(&db, 9303, 19303, "stream", 10.7, 5.3);
        seed_test_beatmap_and_dan(&db, 9304, 19304, "stream", 10.8, 5.4);

        let prev_created_at = now - 6 * 3600;
        let prev_plan = make_saved_session(
            &yesterday,
            prev_created_at,
            "stream",
            &[
                (9301, 19301, "focus"),
                (9302, 19302, "focus"),
                (9303, 19303, "focus"),
                (9304, 19304, "push"),
            ],
        );
        save_fs(&dir.join("full_session.json"), &prev_plan);
        let st = AdaptiveState {
            schema_version: ADAPT_SCHEMA_VERSION,
            fs_created_at: prev_created_at,
            fs_created_date: yesterday.clone(),
            last_updated_at: prev_created_at,
            ..Default::default()
        };
        save_adaptive(&dir, &st);

        // Enter Training offline (sync_succeeded = false): must succeed and preserve yesterday's session as pending.
        let new_plan = get_or_build_full_session_inner(&dir, &db, Some("normal".to_string()), None, false, false)
            .expect("offline fallback must allow entering training");
        assert_eq!(new_plan.created_date, chrono::Local::now().format("%Y-%m-%d").to_string());

        let st_mid = load_adaptive(&dir);
        assert_eq!(st_mid.pending_fs_settlements.len(), 1, "previous session must be preserved for later sync");
        let cutoff = st_mid.pending_fs_settlements[0].cutoff_at;
        assert_eq!(st_mid.pending_fs_settlements[0].created_at, prev_created_at);
        assert_eq!(st_mid.pending_fs_settlements[0].created_date, yesterday);
        assert!(st_mid.recent_fs_beatmapsets.is_empty(), "offline without scores should not add cooldown yet");

        // Later successful sync delivers:
        // - maps 9301 and 9302 played BEFORE the new session was created (must count!)
        // - map 9303 played AFTER the new session was created (must NOT count toward yesterday's session!)
        insert_test_score(&db, 70201, 9301, 97.6, cutoff - 1800);
        insert_test_score(&db, 70202, 9302, 97.4, cutoff - 1500);
        insert_test_score(&db, 70203, 9303, 98.0, cutoff + 60);

        let settled = settle_pending_fs_after_sync(&dir, &db);
        assert!(settled, "pending settlement must apply after later sync");

        let st_final = load_adaptive(&dir);
        assert!(
            st_final.pending_fs_settlements.is_empty(),
            "pending queue must be cleared once settled after successful sync"
        );
        assert!(
            st_final.recent_fs_beatmapsets.contains_key(&19301),
            "pre-cutoff score (9301) must enter 14d cooldown"
        );
        assert!(
            st_final.recent_fs_beatmapsets.contains_key(&19302),
            "pre-cutoff score (9302) must enter 14d cooldown"
        );
        assert!(
            !st_final.recent_fs_beatmapsets.contains_key(&19303),
            "post-cutoff score (9303) must NOT be counted for previous session"
        );
        assert!(
            !st_final.recent_fs_beatmapsets.contains_key(&19304),
            "unplayed map (9304) must NOT enter 14d cooldown"
        );
        let block_key = format!("fsblock:{yesterday}:stream");
        assert!(
            st_final.applied_map_steps.contains_key(&block_key),
            "block overload step ({block_key}) must be settled after later sync"
        );

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn three_fails_lower_skill_once_and_resync_is_idempotent() {
        let dir = std::env::temp_dir().join(format!("taktix_fail_penalty_{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let db = Database::open_in_memory().unwrap();
        let now = chrono::Utc::now().timestamp();
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();

        // Seed pure-Stream map for focus (9401) and pure-Stream map for push (9402).
        for (id, set_id) in [(9401_i64, 19401_i64), (9402_i64, 19402_i64)] {
            let conn = db.conn.lock().unwrap();
            conn.execute(
                "INSERT INTO beatmaps (
                    beatmap_id, beatmapset_id, key_count, ranked_status, drain_sec, bpm_mode,
                    ln_ratio, dominant_style, in_lazer_library, is_vibro_base, has_bpm_gimmick, is_stamina_trap
                ) VALUES (?1, ?2, 4, 'ranked', 120.0, 180.0, 0.02, 'stream', 1, 0, 0, 0)",
                rusqlite::params![id, set_id],
            ).unwrap();
            conn.execute(
                "INSERT INTO dan_estimates_cache (
                    beatmap_id, rate_pct, family, display_name, raw_dan, confidence,
                    rice_raw_dan, rice_display_name, primary_tile, tiles_json, msd_json, ln_ratio
                ) VALUES (?1, 100, 'RC', 'RC 10+', 10.5, 0.9, 10.5, 'RC 10+', 'stream', '[]', ?2, 0.02)",
                rusqlite::params![
                    id,
                    r#"[["Stream",10.5],["Jumpstream",5.0],["Handstream",5.0],["JackSpeed",5.0],["Chordjack",5.0],["Technical",5.0]]"#
                ],
            ).unwrap();
        }

        let insert_fail = |score_id: i64, beatmap_id: i64, played_at: i64| {
            let conn = db.conn.lock().unwrap();
            conn.execute(
                "INSERT INTO player_scores (
                    score_id, beatmap_id, is_lazer, passed, mods_json, rate_pct,
                    n320, n300, n200, n100, n50, n_miss, acc_305, acc_320,
                    pp_official, played_at, is_top100
                ) VALUES (?1, ?2, 1, 0, '[]', 100, 100, 50, 10, 5, 5, 30, 62.0, 62.0, NULL, ?3, 0)",
                rusqlite::params![score_id, beatmap_id, played_at],
            ).unwrap();
        };

        let created_at = now - 3600;
        let plan = make_saved_session(
            &today,
            created_at,
            "stream",
            &[
                (9401, 19401, "focus"),
                (9402, 19402, "push"),
            ],
        );
        let st = AdaptiveState {
            schema_version: ADAPT_SCHEMA_VERSION,
            fs_created_at: created_at,
            fs_created_date: today.clone(),
            last_updated_at: created_at,
            ..Default::default()
        };
        save_adaptive(&dir, &st);

        // 1 fail on Training map -> no change.
        insert_fail(80001, 9401, now - 1000);
        record_adaptive_from_fs(&dir, &db, &plan);
        let after_one = load_adaptive(&dir);
        assert_eq!(after_one.skill_dan_offset.get("stream").copied().unwrap_or(0.0), 0.0, "1 fail must not lower skill");

        // 3 fails total on Training map -> lowers stream once by -0.08 Dan.
        insert_fail(80002, 9401, now - 900);
        insert_fail(80003, 9401, now - 800);
        record_adaptive_from_fs(&dir, &db, &plan);
        let after_three = load_adaptive(&dir);
        let off_three = after_three.skill_dan_offset.get("stream").copied().unwrap_or(0.0);
        assert!((off_three - (-0.08)).abs() < 1e-6, "3 fails must lower stream by -0.08 Dan, got {off_three}");

        // Re-sync (even with a 4th fail on the same map) -> must NOT lower it a second time.
        insert_fail(80004, 9401, now - 700);
        record_adaptive_from_fs(&dir, &db, &plan);
        let after_resync = load_adaptive(&dir);
        let off_resync = after_resync.skill_dan_offset.get("stream").copied().unwrap_or(0.0);
        assert!((off_resync - (-0.08)).abs() < 1e-6, "re-sync must not lower stream a second time, got {off_resync}");

        // 3 fails on Push map -> lowers stream by another -0.08 Dan (total -0.16), once per map.
        insert_fail(80011, 9402, now - 600);
        insert_fail(80012, 9402, now - 500);
        insert_fail(80013, 9402, now - 400);
        record_adaptive_from_fs(&dir, &db, &plan);
        let after_push = load_adaptive(&dir);
        let off_push = after_push.skill_dan_offset.get("stream").copied().unwrap_or(0.0);
        assert!((off_push - (-0.16)).abs() < 1e-6, "3 fails on Push map must lower stream once more to -0.16 Dan, got {off_push}");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn ho_and_nf_do_not_check_off_fs_or_practice_plan_maps() {
        let db = Database::open_in_memory().unwrap();
        let now = chrono::Utc::now().timestamp();
        let created_at = now - 3600;
        let today = chrono::Local::now().format("%Y-%m-%d").to_string();

        let insert_pass = |score_id: i64, beatmap_id: i64, mods_json: &str, rate_pct: i32, acc: f64| {
            let conn = db.conn.lock().unwrap();
            conn.execute(
                "INSERT INTO player_scores (
                    score_id, beatmap_id, is_lazer, passed, mods_json, rate_pct,
                    n320, n300, n200, n100, n50, n_miss, acc_305, acc_320,
                    pp_official, played_at, is_top100
                ) VALUES (?1, ?2, 1, 1, ?3, ?4, 980, 20, 0, 0, 0, 0, ?5, ?5, NULL, ?6, 0)",
                rusqlite::params![score_id, beatmap_id, mods_json, rate_pct, acc, now - 600],
            )
            .unwrap();
        };

        insert_pass(91001, 9501, r#"["HO"]"#, 100, 99.5);
        insert_pass(91002, 9502, r#"["NF"]"#, 120, 99.8);

        let mut fs_plan = make_saved_session(&today, created_at, "stream", &[(9501, 19501, "focus"), (9502, 19502, "push")]);
        fs_plan.items[0].target_acc = 96.0;
        fs_plan.items[0].target_rate_pct = 100;
        fs_plan.items[1].target_acc = 96.0;
        fs_plan.items[1].target_rate_pct = 100;

        refresh_fs(&db, &mut fs_plan);
        assert!(!fs_plan.items[0].played, "HO pass must not check off Full Session map");
        assert!(!fs_plan.items[1].played, "NF pass must not check off Full Session map");
        assert_eq!(fs_plan.completed_count, 0);

        let mut prac = PracticePlan {
            plan_version: CURRENT_PLAN_VERSION,
            created_at,
            global_comfort_sr: 5.0,
            rc_dan: 10.0,
            rc_dan_label: "10".to_string(),
            ln_dan: 10.0,
            ln_dan_label: "10".to_string(),
            global_avg_acc: 96.5,
            focus_override: None,
            priorities: Vec::new(),
            sessions: vec![PracticeSession {
                session_num: 1,
                focus_skill: "stream".to_string(),
                focus_label: "Stream".to_string(),
                maps: vec![PracticeMapItem {
                    beatmap_id: 9501,
                    beatmapset_id: 19501,
                    role: "focus".to_string(),
                    target_acc: 96.0,
                    skill: "stream".to_string(),
                    dan_label: Some("10".to_string()),
                    status: "ranked".to_string(),
                    rosu_sr: 5.0,
                    bpm: 180.0,
                    ln_percent: 5.0,
                    total_length: 120,
                    in_lazer_library: true,
                    played: false,
                    manual_done: false,
                    meta: crate::db::BeatmapCacheMeta {
                        title: "T".to_string(),
                        artist: "A".to_string(),
                        version: "V".to_string(),
                        creator: "C".to_string(),
                        genre_name: String::new(),
                        language_name: String::new(),
                        tags: String::new(),
                        favourite_count: 0,
                        play_count: 0,
                        chordjack_score: 0.0,
                        speedjack_score: 0.0,
                        density_profile: Vec::new(),
                    },
                }],
            }],
            manual_done_ids: Vec::new(),
            completed_count: 0,
            total_count: 1,
        };
        refresh_plan_progress(&db, &mut prac);
        assert!(!prac.sessions[0].maps[0].played, "HO pass must not check off PracticePlan map");
        assert_eq!(prac.completed_count, 0);

        // Clean pass checks off both.
        insert_pass(91003, 9501, r#"[]"#, 100, 96.5);
        refresh_fs(&db, &mut fs_plan);
        assert!(fs_plan.items[0].played, "clean pass must check off Full Session map");
        assert!(!fs_plan.items[1].played, "map with only NF pass must stay unchecked");
        refresh_plan_progress(&db, &mut prac);
        assert!(prac.sessions[0].maps[0].played, "clean pass must check off PracticePlan map");
    }

    #[test]
    fn push_uses_exact_cached_dan_for_rate_105_and_rejects_above_ceiling() {
        let mk_ln_dan = |beatmap_id: i64, rate_pct: i32, raw_dan: f64, disp: &str| DanEstimateRecord {
            beatmap_id,
            rate_pct,
            family: "ln".to_string(),
            display_name: disp.to_string(),
            raw_dan,
            confidence: 0.6,
            rice_raw_dan: Some(raw_dan - 0.7),
            rice_display_name: None,
            ln_raw_dan: Some(raw_dan),
            ln_display_name: Some(disp.to_string()),
            is_hybrid: false,
            primary_tile: "lnwalls".to_string(),
            tiles_json: "[]".to_string(),
            msd_json: "[]".to_string(),
            ln_ratio: 0.86,
        };

        // 1. Over-ceiling map: 100% = 11.60, exact 105% = 12.40 (above 11.506 + 0.85 = 12.356).
        // Old linear approximation (11.60 + 0.275 = 11.875) would have let it pass.
        let mut meta_over = mk_meta(4775650, "Dreamin' attraction!!", "Moe Factor", "loved", 5.90, 215.3, 128, "ln");
        meta_over.ln_percent = 86.0;
        let mut styles = HashMap::new();
        styles.insert(4775650, "ln".to_string());
        let mut dans = HashMap::new();
        dans.insert((4775650, 100), mk_ln_dan(4775650, 100, 11.60, "12--"));
        dans.insert((4775650, 105), mk_ln_dan(4775650, 105, 12.40, "12++"));
        let mut skill_dans = HashMap::new();
        skill_dans.insert("ln".to_string(), 11.506);

        let (v, is_ln, lbl) = resolve_dan_at_rate(&dans, 4775650, 105, 86.0).unwrap();
        assert!((v - 12.40).abs() < 1e-6);
        assert!(is_ln);
        assert_eq!(lbl, "LN Yuugure++");

        let rejected = pick_fs_budget_with_skills(
            "push", "push", 94.0, 105, Some("ln"), true, 12.156, 6.2,
            None, &HashSet::new(), &HashSet::new(), &HashSet::new(),
            &[meta_over], &styles, &HashMap::new(), &dans, &HashSet::new(), &[], 0,
            90, 290, None, None, &HashMap::new(), false, &skill_dans, &HashMap::new(),
        );
        assert!(rejected.is_none(), "exact 105% Dan 12.40 must exceed Push ceiling 12.356");

        // 2. Valid exact 105% map: 100% = 11.60, exact 105% = 12.10 -> picked with exact label LN Yuugure+.
        let mut meta_ok = mk_meta(4775699, "Valid LN Push", "Insane", "ranked", 5.90, 200.0, 128, "ln");
        meta_ok.ln_percent = 80.0;
        styles.insert(4775699, "ln".to_string());
        dans.insert((4775699, 100), mk_ln_dan(4775699, 100, 11.60, "12--"));
        dans.insert((4775699, 105), mk_ln_dan(4775699, 105, 12.10, "12+"));

        let picked = pick_fs_budget_with_skills(
            "push", "push", 94.0, 105, Some("ln"), true, 12.156, 6.2,
            None, &HashSet::new(), &HashSet::new(), &HashSet::new(),
            &[meta_ok], &styles, &HashMap::new(), &dans, &HashSet::new(), &[], 0,
            90, 290, None, None, &HashMap::new(), false, &skill_dans, &HashMap::new(),
        )
        .expect("exact 105% Dan 12.10 should be picked");
        assert_eq!(picked.dan_label.as_deref(), Some("LN Yuugure+"));

        // 3. No 105% row -> strictly None (NO 0.055 fallback for rp > 100).
        dans.insert((4775700, 100), mk_ln_dan(4775700, 100, 11.60, "12--"));
        assert!(resolve_dan_at_rate(&dans, 4775700, 105, 80.0).is_none());
    }

    #[test]
    fn push_105_rejects_missing_cache_without_osu_accepts_real_and_falls_back_to_100() {
        let db = Database::open_in_memory().unwrap();
        let meta_no_cache = mk_meta(9001, "No Cache No Osu", "Insane", "ranked", 5.60, 180.0, 130, "stream");
        let meta_100_ok = mk_meta(9002, "Fallback 100", "Another", "ranked", 5.40, 185.0, 130, "stream");
        let mut styles = HashMap::new();
        styles.insert(9001, "stream".to_string());
        styles.insert(9002, "stream".to_string());
        let mut dans = HashMap::new();
        dans.insert((9001, 100), mk_dan_rec(9001, 11.12, "alpha+"));
        dans.insert((9002, 100), mk_dan_rec(9002, 11.25, "alpha+"));
        let mut skill_dans = HashMap::new();
        skill_dans.insert("stream".to_string(), 10.66);
        let osu_paths: HashMap<i64, String> = HashMap::new();

        // (a) No 105% row and no local .osu -> must NOT pass via 0.055 fallback.
        {
            let mut lazy = LazyDanCtx {
                db: &db,
                osu_cache_dir: None,
                osu_paths: &osu_paths,
                dans: &mut dans,
                budget: PUSH_LAZY_DAN_BUDGET_PER_SLOT,
            };
            let res_105 = pick_fs_budget_core_with_lazy(
                "push", "push", 94.0, 105, Some("stream"), false, 11.4, 5.8,
                None, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(),
                &[meta_no_cache.clone(), meta_100_ok.clone()], &styles, &HashMap::new(), &HashSet::new(), &[], 0,
                90, 290, None, None, &HashMap::new(), false, &skill_dans, &HashMap::new(), &HashSet::new(),
                &[0.0, 0.35, 0.70, 1.05, 1.40, 1.75], None, &mut lazy,
            );
            assert!(res_105.is_none(), "rp=105 must never pass on 0.055 fallback without real 105% Dan");

            // (c) When no 105% candidate passes, selection falls back cleanly to rp=100.
            let res_fb = res_105.or_else(|| {
                pick_fs_budget_with_skills(
                    "push", "push", 94.0, 100, Some("stream"), false, 11.4, 5.8,
                    None, &HashSet::new(), &HashSet::new(), &HashSet::new(),
                    &[meta_no_cache.clone(), meta_100_ok.clone()], &styles, &HashMap::new(), lazy.dans, &HashSet::new(), &[], 0,
                    90, 290, None, None, &HashMap::new(), false, &skill_dans, &HashMap::new(),
                )
            });
            let fb_item = res_fb.expect("must fall back to rp=100 candidate");
            assert_eq!(fb_item.target_rate_pct, 100);
        }

        // (b) Map with a real 105% Dan row inside [11.01, 11.51] passes with exact Dan label.
        let mut d_real = mk_dan_rec(9003, 11.30, "alpha+");
        d_real.rate_pct = 105;
        let meta_real = mk_meta(9003, "Real 105", "Extra", "ranked", 5.65, 180.0, 130, "stream");
        styles.insert(9003, "stream".to_string());
        dans.insert((9003, 105), d_real);
        let picked = {
            let mut lazy = LazyDanCtx {
                db: &db,
                osu_cache_dir: None,
                osu_paths: &osu_paths,
                dans: &mut dans,
                budget: PUSH_LAZY_DAN_BUDGET_PER_SLOT,
            };
            pick_fs_budget_core_with_lazy(
                "push", "push", 94.0, 105, Some("stream"), false, 11.4, 5.8,
                None, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(),
                &[meta_no_cache, meta_real], &styles, &HashMap::new(), &HashSet::new(), &[], 0,
                90, 290, None, None, &HashMap::new(), false, &skill_dans, &HashMap::new(), &HashSet::new(),
                &[0.0, 0.35, 0.70, 1.05, 1.40, 1.75], None, &mut lazy,
            )
            .expect("real 105% Dan inside Push window must be selected")
        };
        assert_eq!(picked.beatmap_id, 9003);
        assert_eq!(picked.target_rate_pct, 105);
        // Exact 105% Dan 11.30 -> frac +0.30 >= 0.30 -> RC Alpha++
        assert_eq!(picked.dan_label.as_deref(), Some("RC Alpha++"));
    }

    #[test]
    fn push_105_lazy_computes_real_dan_from_temp_osu_and_persists_to_cache() {
        // Test lazy computation using a real local .osu file if available on this machine,
        // persisting ONLY into an in-memory SQLite database (never touching player DB).
        let candidate_osu = r"C:\Users\dawid\AppData\Roaming\osu\files\e\ec\ecab28c8fcae0d0f6eb7a9254384ebb9091234a23c8b42a7ee6d963453eaac6d";
        if !std::path::Path::new(candidate_osu).exists() {
            return;
        }
        let db = Database::open_in_memory().unwrap();
        let meta = mk_meta(770548, "Trickstarz", "STEPMANIA", "loved", 5.65, 177.0, 120, "stream");
        let mut styles = HashMap::new();
        styles.insert(770548, "stream".to_string());
        let mut dans = HashMap::new();
        dans.insert((770548, 100), mk_dan_rec(770548, 11.12, "alpha+"));
        let mut skill_dans = HashMap::new();
        skill_dans.insert("stream".to_string(), 10.66);
        let mut osu_paths = HashMap::new();
        osu_paths.insert(770548, candidate_osu.to_string());

        let mut lazy = LazyDanCtx {
            db: &db,
            osu_cache_dir: None,
            osu_paths: &osu_paths,
            dans: &mut dans,
            budget: PUSH_LAZY_DAN_BUDGET_PER_SLOT,
        };
        let res = pick_fs_budget_core_with_lazy(
            "push", "push", 94.0, 105, Some("stream"), false, 11.4, 5.8,
            None, &HashSet::new(), &HashSet::new(), &HashSet::new(), &HashSet::new(),
            &[meta], &styles, &HashMap::new(), &HashSet::new(), &[], 0,
            90, 290, None, None, &HashMap::new(), false, &skill_dans, &HashMap::new(), &HashSet::new(),
            &[0.0, 0.35, 0.70, 1.05, 1.40, 1.75], None, &mut lazy,
        );
        // Trickstarz computes lazily to 12.04 (beta), which EXCEEDS sk_c + 0.85 = 11.51 -> MUST be rejected!
        assert!(res.is_none(), "lazily computed real 105% Dan 12.04 must be rejected above 11.51 ceiling");
        assert_eq!(lazy.budget, PUSH_LAZY_DAN_BUDGET_PER_SLOT - 1, "lazy budget must decrement by 1");
        let cached_105 = db.get_dan_estimate(770548, 105).unwrap().expect("real 105% Dan must be cached in DB");
        assert!((cached_105.raw_dan - 12.04).abs() < 0.05, "expected ~12.04, got {}", cached_105.raw_dan);
    }

    #[test]
    fn resolve_item_rate_sr_uses_exact_target_rate_metrics_when_available() {
        let db = Database::open_in_memory().unwrap();
        let mk_m = |beatmap_id: i64, rate_pct: i32, sr: f64| crate::db::BeatmapRateMetricsRecord {
            beatmap_id,
            rate_pct,
            is_ranked_rate: matches!(rate_pct, 75 | 100 | 150),
            rosu_sr: sr,
            rosu_pp_92: 150.0,
            rosu_pp_94: 180.0,
            rosu_pp_95: 200.0,
            rosu_pp_96: 220.0,
            rosu_pp_97: 240.0,
            rosu_pp_98: 260.0,
            rosu_pp_99: 290.0,
            is_vibro_at_rate: false,
            max_combo: 1000,
            n_objects: 1000,
            n_hold_notes: 500,
            is_convert: false,
        };
        db.upsert_beatmap_rate_metrics(&mk_m(4775650, 100, 5.90)).unwrap();
        db.upsert_beatmap_rate_metrics(&mk_m(4775650, 105, 6.24)).unwrap();

        assert!((resolve_item_rate_sr(&db, 4775650, 105, 5.90) - 6.24).abs() < 1e-6);
        // Missing 110% without local .osu falls back to 100% SR
        assert!((resolve_item_rate_sr(&db, 4775650, 110, 5.90) - 5.90).abs() < 1e-6);

        let mut items = vec![FullSessionItem {
            block: "push".to_string(),
            beatmap_id: 4775650,
            beatmapset_id: 2246225,
            role: "push".to_string(),
            target_acc: 94.0,
            target_rate_pct: 105,
            skill: "ln".to_string(),
            dan_label: Some("LN Yuugure+".to_string()),
            status: "loved".to_string(),
            rosu_sr: 5.90,
            bpm: 215.3,
            ln_percent: 86.0,
            total_length: 128,
            in_lazer_library: true,
            played: false,
            manual_done: false,
            meta: cache_to_meta(&mk_meta(4775650, "Dreamin' attraction!!", "Moe Factor", "loved", 5.90, 215.3, 128, "ln")),
            display_style: Some("ln".to_string()),
        }];
        apply_rate_sr_to_fs_items(&db, &mut items);
        assert!((items[0].rosu_sr - 6.24).abs() < 1e-6);
    }

    #[test]
    fn already_rated_blocks_half_step_rate_tags() {
        // Blocked: explicit x/× rates, bare rates (1.05..1.50 step 0.05 incl. trailing zero), and marathon
        assert!(is_already_rated_or_marathon("Moe Factor [1.05x Rate]", "Dreamin' attraction!!"));
        assert!(is_already_rated_or_marathon("[dou-jack 1.05]", "Triumphal Return"));
        assert!(is_already_rated_or_marathon("[petrichor 1.1]", "ametsuchi"));
        assert!(is_already_rated_or_marathon("x1.35", "Song"));
        assert!(is_already_rated_or_marathon("1.45x", "Song"));
        assert!(is_already_rated_or_marathon("[HOMICIDE [1.35]/[1.45]]", "MURDER IN MY MIND"));
        assert!(is_already_rated_or_marathon("Marathon", "Song"));
        assert!(is_already_rated_or_marathon("Hard 1.10×", "Song"));
        assert!(is_already_rated_or_marathon("Hard ×1.50", "Song"));
        assert!(is_already_rated_or_marathon("Insane x1.05", "Song"));
        assert!(is_already_rated_or_marathon("Hard 1.15x", "Song"));
        assert!(is_already_rated_or_marathon("Hard x1.15", "Song"));
        assert!(is_already_rated_or_marathon("Hard 1.25x", "Song"));
        assert!(is_already_rated_or_marathon("Hard x1.25", "Song"));

        // Allowed: regular diffs and false positives rejected by token boundaries
        assert!(!is_already_rated_or_marathon("Insane", "Regular Song"));
        assert!(!is_already_rated_or_marathon("[11.186 km/s]", "Exit This Earth's Atomosphere"));
        assert!(!is_already_rated_or_marathon("[Cadence 1.55x]", "Rhythm of Love"));
        assert!(!is_already_rated_or_marathon("[.*1.32? EZ++.]", ".*302? ionwan2go*."));
        assert!(!is_already_rated_or_marathon("Map v1.1", "Song"));
    }

    #[test]
    fn exact_score_dan_skips_missing_rate_instead_of_0055_and_respects_budget_and_fallback() {
        let db = Database::open_in_memory().unwrap();
        let mut dan_map: HashMap<(i64, i32), DanEstimateRecord> = HashMap::new();
        let mut d100 = mk_dan_rec(9001, 10.0, "10th");
        d100.rate_pct = 100;
        dan_map.insert((9001, 100), d100);

        let mut dan_extra: HashMap<(i64, i32), DanEstimateRecord> = HashMap::new();
        let osu_paths: HashMap<i64, String> = HashMap::new();
        let mut budget = 20usize;

        // No 150% entry and no .osu file -> MUST return None (NO 0.055 fallback from 100%!).
        assert!(resolve_exact_score_dan(
            &dan_map,
            &mut dan_extra,
            Some((&db, None, &osu_paths)),
            &mut budget,
            9001,
            150,
        )
        .is_none());

        // Budget = 0 stops lazy lookup even if ctx is present.
        let mut zero_budget = 0usize;
        assert!(resolve_exact_score_dan(
            &dan_map,
            &mut dan_extra,
            Some((&db, None, &osu_paths)),
            &mut zero_budget,
            9001,
            150,
        )
        .is_none());

        // Full plan builder with only a 150% score missing exact Dan must fall back to
        // last_saved_dans (NOT 10.0 + 50 * 0.055 = 12.75).
        let scores = vec![PlayerScoreRecord {
            score_id: 1,
            beatmap_id: 9001,
            is_lazer: true,
            passed: true,
            mods_json: "[\"DT\"]".to_string(),
            rate_pct: 150,
            n320: 700,
            n300: 250,
            n200: 10,
            n100: 0,
            n50: 0,
            n_miss: 2,
            acc_305: 96.5,
            acc_320: 96.5,
            pp_official: Some(250.0),
            played_at: 1_797_000_000,
            is_top100: true,
        }];
        let mut metrics = HashMap::new();
        metrics.insert(
            (9001, 150),
            BeatmapRateMetricsRecord {
                beatmap_id: 9001,
                rate_pct: 150,
                is_ranked_rate: true,
                rosu_sr: 5.5,
                rosu_pp_92: 180.0,
                rosu_pp_94: 200.0,
                rosu_pp_95: 215.0,
                rosu_pp_96: 230.0,
                rosu_pp_97: 250.0,
                rosu_pp_98: 270.0,
                rosu_pp_99: 300.0,
                is_vibro_at_rate: false,
                max_combo: 900,
                n_objects: 900,
                n_hold_notes: 0,
                is_convert: false,
            },
        );
        let all_meta = vec![mk_meta(9001, "Song", "Insane", "ranked", 4.5, 180.0, 120, "stream")];
        let mut styles = HashMap::new();
        styles.insert(9001, "stream".to_string());
        let (plan_saved, _, _) = build_practice_plan_with_maps_full(
            &scores,
            &metrics,
            &dan_map,
            &all_meta,
            &styles,
            &HashSet::new(),
            &HashSet::new(),
            None,
            1_797_500_000,
            None,
            None,
            None,
            None,
            None,
            Some((&db, None, &osu_paths)),
            Some((9.25, 8.75)),
        );
        assert!((plan_saved.rc_dan - 9.25).abs() < 1e-6, "got rc_dan={}", plan_saved.rc_dan);
        assert!((plan_saved.ln_dan - 8.75).abs() < 1e-6, "got ln_dan={}", plan_saved.ln_dan);
    }
}