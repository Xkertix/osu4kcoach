use crate::db::{
    BeatmapCacheMeta, BeatmapRateMetricsRecord, BeatmapRecord, DailyWarmupState, Database,
    PlayerScoreRecord, SkillProfileRecord,
};
use crate::osu_api::{ApiScore, OsuClient};
use crate::player_profiler::{compute_acc_305, ensure_rate_metrics_from_osu_path};
use crate::pp_push::{compute_global_comfort, pick_weakest_style};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

pub const WARMUP_CYCLE_SECONDS: i64 = 86_400;
pub const ACTIVE_WARMUP_KEY: &str = "active";

// --- B3: 3-stage Warmup thresholds ---
pub const WARMUP_MAX_EFFECTIVE_DRAIN_SEC: f64 = 195.0;

pub const STAGE1_TARGET_COUNT: usize = 2;
pub const STAGE1_DRAIN_MIN_SEC: f64 = 90.0;
pub const STAGE1_DRAIN_MAX_SEC: f64 = 150.0;
pub const STAGE1_SR_MIN_MULT: f64 = 0.74;
pub const STAGE1_SR_MAX_MULT: f64 = 0.82;
pub const STAGE1_MIN_HIST_ACC: f64 = 96.0;
pub const STAGE1_GATE_ACC: f64 = 98.0;

pub const STAGE2_TARGET_COUNT: usize = 3;
pub const STAGE2_MIN_COUNT: usize = 2;
pub const STAGE2_DRAIN_MIN_SEC: f64 = 90.0;
pub const STAGE2_DRAIN_MAX_SEC: f64 = 180.0;
pub const STAGE2_SR_MIN_MULT: f64 = 0.83;
pub const STAGE2_SR_MAX_MULT: f64 = 0.90;
pub const STAGE2_GATE_ACC: f64 = 96.5;

pub const STAGE3_TARGET_COUNT: usize = 2;
pub const STAGE3_MIN_COUNT: usize = 1;
pub const STAGE3_DRAIN_MIN_SEC: f64 = 90.0;
pub const STAGE3_DRAIN_MAX_SEC: f64 = 150.0;
pub const STAGE3_SR_MIN_MULT: f64 = 0.86;
pub const STAGE3_SR_MAX_MULT: f64 = 0.93;
pub const STAGE3_GATE_ACC: f64 = 95.0;
pub const STAGE3_ALLOWED_RATES: [i32; 6] = [90, 95, 100, 105, 110, 115];

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WarmupStageItem {
    pub stage: u8,
    pub gate_acc: f64,
    pub beatmap_id: i64,
    pub beatmapset_id: i64,
    pub dominant_style: String,
    pub rate_pct: i32,
    pub rosu_sr: f64,
    pub target_comfort: f64,
    pub effective_drain_sec: f64,
    pub effective_bpm: f64,
    pub last_played_at: Option<i64>,
    pub best_acc_305: Option<f64>,
    #[serde(default)]
    pub peer_count: i64,
    pub meta: Option<BeatmapCacheMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WarmupPlan {
    pub target_style: String,
    pub stages: Vec<WarmupStageItem>,
    pub library_too_small: bool,
    #[serde(default)]
    pub started_at: i64,
    #[serde(default)]
    pub expires_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WarmupSessionResponse {
    pub plan: WarmupPlan,
    pub progress: DailyWarmupState,
}

fn effective_drain(drain_sec: f64, rate_pct: i32) -> f64 {
    drain_sec / ((rate_pct.max(25) as f64) / 100.0)
}

fn warmup_style_matches(bm_style: &str, target: &str) -> bool {
    if target.eq_ignore_ascii_case("stream") {
        matches!(
            bm_style.trim().to_ascii_lowercase().as_str(),
            "stream" | "speed" | "stamina"
        )
    } else {
        bm_style.eq_ignore_ascii_case(target)
    }
}

fn style_comfort_for_warmup(
    style: &str,
    profiles: &[SkillProfileRecord],
    global_comfort: f64,
) -> f64 {
    if let Some(p) = profiles
        .iter()
        .find(|p| p.skill_name.eq_ignore_ascii_case(style))
    {
        if !p.is_estimated && p.comfort_level > 0.0 {
            return p.comfort_level;
        }
    }
    if style.eq_ignore_ascii_case("stream") {
        let mut sum = 0.0_f64;
        let mut w = 0_i64;
        for p in profiles {
            if warmup_style_matches(&p.skill_name, "stream") && !p.is_estimated && p.comfort_level > 0.0 {
                let pw = p.sample_count.max(1);
                sum += p.comfort_level * pw as f64;
                w += pw;
            }
        }
        if w > 0 {
            return sum / w as f64;
        }
    }
    if global_comfort > 0.0 {
        global_comfort
    } else {
        profiles
            .iter()
            .find(|p| p.skill_name.eq_ignore_ascii_case(style))
            .map(|p| p.comfort_level)
            .filter(|&c| c > 0.0)
            .unwrap_or(3.5)
    }
}

fn is_warmup_allowed_status(status: &str) -> bool {
    matches!(
        status.trim().to_ascii_lowercase().as_str(),
        "ranked" | "approved" | "loved" | "1" | "2" | "4"
    )
}

fn resolve_player_comfort_bpm(db: &Database, profiles: &[SkillProfileRecord]) -> f64 {
    let mut bpms: Vec<f64> = profiles
        .iter()
        .filter(|p| !p.is_estimated && p.comfort_bpm > 0.0)
        .map(|p| p.comfort_bpm)
        .collect();
    if bpms.is_empty() {
        bpms = profiles
            .iter()
            .filter(|p| p.comfort_bpm > 0.0)
            .map(|p| p.comfort_bpm)
            .collect();
    }
    if !bpms.is_empty() {
        bpms.sort_by(|a, b| a.total_cmp(b));
        return bpms[bpms.len() / 2];
    }
    db.get_player_snapshot()
        .ok()
        .flatten()
        .map(|p| p.comfort_bpm)
        .filter(|&b| b > 0.0)
        .unwrap_or(0.0)
}

fn passes_global_hard_locks(
    bm: &BeatmapRecord,
    metrics: &BeatmapRateMetricsRecord,
    rate_pct: i32,
    player_comfort_bpm: f64,
) -> bool {
    if bm.key_count != 4 {
        return false;
    }
    if !is_warmup_allowed_status(&bm.ranked_status) {
        return false;
    }
    if bm.has_bpm_gimmick {
        return false;
    }
    if bm.dominant_style.eq_ignore_ascii_case("sv") {
        return false;
    }
    if bm.is_vibro_base || metrics.is_vibro_at_rate {
        return false;
    }
    if player_comfort_bpm > 0.0 && bm.bpm_mode > 0.0 {
        let eff_bpm = bm.bpm_mode * (rate_pct as f64 / 100.0);
        if eff_bpm > player_comfort_bpm * 1.15 {
            return false;
        }
    }
    let eff_drain = effective_drain(bm.drain_sec, rate_pct);
    if !eff_drain.is_finite() || eff_drain <= 0.0 || eff_drain > WARMUP_MAX_EFFECTIVE_DRAIN_SEC {
        return false;
    }
    true
}

fn lookup_metrics(
    db: &Database,
    bm: &BeatmapRecord,
    rate_pct: i32,
    metrics_by_map: &mut HashMap<(i64, i32), BeatmapRateMetricsRecord>,
) -> Option<BeatmapRateMetricsRecord> {
    if let Some(m) = metrics_by_map.get(&(bm.beatmap_id, rate_pct)) {
        if m.rosu_sr > 0.0 {
            return Some(m.clone());
        }
    }
    if !bm.osu_file_path.is_empty() {
        if let Ok(m) = ensure_rate_metrics_from_osu_path(db, bm.beatmap_id, &bm.osu_file_path, rate_pct)
        {
            metrics_by_map.insert((bm.beatmap_id, rate_pct), m.clone());
            return Some(m);
        }
    }
    None
}

fn load_meta(db: &Database, beatmap_id: i64) -> Option<BeatmapCacheMeta> {
    db.get_cached_analysis(beatmap_id)
        .ok()
        .flatten()
        .map(|c| BeatmapCacheMeta {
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
        })
}

pub fn generate_warmup_plan(
    db: &Database,
    target_style: Option<&str>,
) -> Result<WarmupPlan, String> {
    generate_warmup_plan_with_options(db, target_style, &HashSet::new(), 0)
}

fn seed_jitter(beatmap_id: i64, seed: u64) -> f64 {
    if seed == 0 {
        return 0.0;
    }
    let h = (beatmap_id as u64)
        .wrapping_mul(6364136223846793005)
        .wrapping_add(seed ^ 0x9E37_79B9_7F4A_7C15);
    ((h % 1000) as f64) / 1000.0 * 0.04
}

pub fn generate_warmup_plan_with_options(
    db: &Database,
    target_style: Option<&str>,
    prefer_exclude_bmids: &HashSet<i64>,
    seed: u64,
) -> Result<WarmupPlan, String> {
    let dismissed_bmids = db.get_dismissed_beatmap_ids().unwrap_or_default();
    let beatmaps: Vec<_> = db
        .list_beatmaps()
        .map_err(|e| format!("Błąd odczytu beatmaps: {e}"))?
        .into_iter()
        .filter(|b| !dismissed_bmids.contains(&b.beatmap_id))
        .collect();
    let peer_counts = db.get_peer_count_map_any_tier().unwrap_or_default();
    let all_metrics = db
        .list_all_beatmap_rate_metrics()
        .map_err(|e| format!("Błąd odczytu beatmap_metrics_by_rate: {e}"))?;
    let profiles = db
        .list_skill_profiles()
        .map_err(|e| format!("Błąd odczytu skill_profile: {e}"))?;
    let scores: Vec<PlayerScoreRecord> = db
        .list_player_scores()
        .map_err(|e| format!("Błąd odczytu player_scores: {e}"))?;
    let last_played_map = db.get_last_played_at_by_beatmap().unwrap_or_default();
    let best_acc_map = db.get_best_acc_by_beatmap().unwrap_or_default();

    let mut metrics_by_map: HashMap<(i64, i32), BeatmapRateMetricsRecord> = HashMap::new();
    for m in all_metrics {
        metrics_by_map.insert((m.beatmap_id, m.rate_pct), m);
    }
    let mut dan_by_bmid: HashMap<(i64, i32), crate::db::DanEstimateRecord> = HashMap::new();
    if let Ok(all_dans) = db.list_all_dan_estimates() {
        for r in all_dans {
            dan_by_bmid.insert((r.beatmap_id, r.rate_pct), r);
        }
    }
    let meta_titles: HashMap<i64, (String, String)> = db
        .list_all_cached_meta()
        .unwrap_or_default()
        .into_iter()
        .map(|c| (c.beatmap_id, (c.version, c.title)))
        .collect();
    let eff_style = |bm_id: i64, bm_style: &str, ln_ratio: f64, rate_pct: i32| -> String {
        let dan_opt = dan_by_bmid
            .get(&(bm_id, rate_pct))
            .or_else(|| dan_by_bmid.get(&(bm_id, 100)));
        crate::dan_engine::resolve_display_style(bm_style, ln_ratio, dan_opt, false)
    };

    let global_comfort = compute_global_comfort(&scores, &metrics_by_map);
    let player_comfort_bpm = resolve_player_comfort_bpm(db, &profiles);
    let chosen_style = target_style
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| pick_weakest_style(&profiles));
    let stage3_ref_comfort = if chosen_style != "all" {
        style_comfort_for_warmup(&chosen_style, &profiles, global_comfort)
    } else {
        global_comfort
    };

    let mut used_bmids: HashSet<i64> = HashSet::new();
    let mut used_sets: HashSet<i64> = HashSet::new();
    let mut stages: Vec<WarmupStageItem> = Vec::new();

    // --- Stage 1: 2 maps x 90-150s, rate 100, 0.72-0.82x comfort, no cj, no stamina_trap ---
    let mut stage1_count = 0usize;
    for pass in 0..3u8 {
        if stage1_count >= STAGE1_TARGET_COUNT {
            break;
        }
        let mut cands: Vec<(f64, i64, WarmupStageItem)> = Vec::new();
        for bm in &beatmaps {
            if used_bmids.contains(&bm.beatmap_id)
                || (bm.beatmapset_id > 0 && used_sets.contains(&bm.beatmapset_id))
            {
                continue;
            }
            // Stage 1 hard locks (never relaxed): no cj, no stamina_trap, global hard locks
            let s1_style = eff_style(bm.beatmap_id, &bm.dominant_style, bm.ln_ratio, 100);
            if s1_style.eq_ignore_ascii_case("cj")
                || s1_style.eq_ignore_ascii_case("ln")
                || bm.ln_ratio >= 0.25
                || bm.is_stamina_trap {
                continue;
            }
            let Some(m) = lookup_metrics(db, bm, 100, &mut metrics_by_map) else {
                continue;
            };
            if !passes_global_hard_locks(bm, &m, 100, player_comfort_bpm) {
                continue;
            }

            let raw_comfort = style_comfort_for_warmup(&eff_style(bm.beatmap_id, &bm.dominant_style, bm.ln_ratio, 100), &profiles, global_comfort);
            let mut comfort = if global_comfort > 0.0 { raw_comfort.min(global_comfort) } else { raw_comfort };
            if stage3_ref_comfort > 0.0 { comfort = comfort.min(stage3_ref_comfort); }
            let sr_lo = comfort * if pass == 2 { STAGE1_SR_MIN_MULT - 0.08 } else { STAGE1_SR_MIN_MULT };
            let sr_hi = comfort * if pass == 2 { STAGE1_SR_MAX_MULT + 0.08 } else { STAGE1_SR_MAX_MULT };
            if m.rosu_sr < sr_lo || m.rosu_sr > sr_hi {
                continue;
            }

            let eff_drain = effective_drain(bm.drain_sec, 100);
            let drain_lo = if pass == 2 { 45.0 } else { STAGE1_DRAIN_MIN_SEC };
            if eff_drain < drain_lo || eff_drain > STAGE1_DRAIN_MAX_SEC {
                continue;
            }

            let last_played = last_played_map.get(&bm.beatmap_id).copied();
            let best_acc = best_acc_map.get(&bm.beatmap_id).copied();

            if pass == 0 {
                let Some(acc) = best_acc else {
                    continue;
                };
                if acc < STAGE1_MIN_HIST_ACC {
                    continue;
                }
            }

            let sr_mid = (sr_lo + sr_hi) * 0.5;
            let sr_dist = (m.rosu_sr - sr_mid).abs();
            let oldest_ts = last_played.unwrap_or(0);
            let acc_bonus = if best_acc.is_some_and(|a| a >= STAGE1_MIN_HIST_ACC) {
                -0.25
            } else {
                0.0
            };
            let repeat_pen = if prefer_exclude_bmids.contains(&bm.beatmap_id) {
                10.0
            } else {
                0.0
            };
            let peer_count = peer_counts.get(&bm.beatmap_id).copied().unwrap_or(0);
            let meta = load_meta(db, bm.beatmap_id);
            let pop_bonus = if peer_count > 0 {
                -0.15 - (peer_count.min(5) as f64) * 0.03
            } else if meta.as_ref().is_some_and(|mt| mt.play_count >= 25_000) {
                -0.08
            } else {
                0.0
            };

            cands.push((
                sr_dist + acc_bonus + repeat_pen + pop_bonus + seed_jitter(bm.beatmap_id, seed),
                oldest_ts,
                WarmupStageItem {
                    stage: 1,
                    gate_acc: STAGE1_GATE_ACC,
                    beatmap_id: bm.beatmap_id,
                    beatmapset_id: bm.beatmapset_id,
                    dominant_style: eff_style(bm.beatmap_id, &bm.dominant_style, bm.ln_ratio, 100),
                    rate_pct: 100,
                    rosu_sr: m.rosu_sr,
                    target_comfort: comfort,
                    effective_drain_sec: eff_drain,
                    effective_bpm: bm.bpm_mode,
                    last_played_at: last_played,
                    best_acc_305: best_acc,
                    peer_count,
                    meta,
                },
            ));
        }

        // Prefer oldest MAX(played_at), then closest SR
        cands.sort_by(|a, b| {
            a.1.cmp(&b.1)
                .then_with(|| a.0.total_cmp(&b.0))
                .then_with(|| a.2.beatmap_id.cmp(&b.2.beatmap_id))
        });

        for (_, _, item) in cands {
            if stage1_count >= STAGE1_TARGET_COUNT {
                break;
            }
            if used_bmids.contains(&item.beatmap_id)
                || (item.beatmapset_id > 0 && used_sets.contains(&item.beatmapset_id))
            {
                continue;
            }
            used_bmids.insert(item.beatmap_id);
            if item.beatmapset_id > 0 {
                used_sets.insert(item.beatmapset_id);
            }
            stages.push(item);
            stage1_count += 1;
        }
    }

    // --- Stage 2: 2-3 maps x 90-180s (different styles), rate 100, 0.83-0.92x comfort, no stamina_trap ---
    let mut stage2_count = 0usize;
    let mut stage2_styles: HashSet<String> = HashSet::new();
    for pass in 0..3u8 {
        if stage2_count >= STAGE2_TARGET_COUNT {
            break;
        }
        let mut cands: Vec<(f64, WarmupStageItem)> = Vec::new();
        for bm in &beatmaps {
            if used_bmids.contains(&bm.beatmap_id)
                || (bm.beatmapset_id > 0 && used_sets.contains(&bm.beatmapset_id))
            {
                continue;
            }
            // Stage 2 hard locks (never relaxed): no stamina_trap, global hard locks
            if bm.is_stamina_trap {
                continue;
            }
            if pass < 2 && stage2_styles.contains(&eff_style(bm.beatmap_id, &bm.dominant_style, bm.ln_ratio, 100).to_ascii_lowercase()) {
                continue;
            }
            let Some(m) = lookup_metrics(db, bm, 100, &mut metrics_by_map) else {
                continue;
            };
            if !passes_global_hard_locks(bm, &m, 100, player_comfort_bpm) {
                continue;
            }

            let raw_comfort = style_comfort_for_warmup(&eff_style(bm.beatmap_id, &bm.dominant_style, bm.ln_ratio, 100), &profiles, global_comfort);
            let mut comfort = if global_comfort > 0.0 { raw_comfort.min(global_comfort) } else { raw_comfort };
            if stage3_ref_comfort > 0.0 { comfort = comfort.min(stage3_ref_comfort); }
            let sr_lo = comfort * if pass == 2 { STAGE2_SR_MIN_MULT - 0.06 } else { STAGE2_SR_MIN_MULT };
            let sr_hi = comfort * if pass == 2 { STAGE2_SR_MAX_MULT + 0.06 } else { STAGE2_SR_MAX_MULT };
            if m.rosu_sr < sr_lo || m.rosu_sr > sr_hi {
                continue;
            }

            let eff_drain = effective_drain(bm.drain_sec, 100);
            let drain_lo = if pass == 2 { 45.0 } else { STAGE2_DRAIN_MIN_SEC };
            if eff_drain < drain_lo || eff_drain > STAGE2_DRAIN_MAX_SEC {
                continue;
            }

            let sr_mid = (sr_lo + sr_hi) * 0.5;
            let repeat_pen = if prefer_exclude_bmids.contains(&bm.beatmap_id) {
                10.0
            } else {
                0.0
            };
            let peer_count = peer_counts.get(&bm.beatmap_id).copied().unwrap_or(0);
            let meta = load_meta(db, bm.beatmap_id);
            let pop_bonus = if peer_count > 0 {
                -0.15 - (peer_count.min(5) as f64) * 0.03
            } else if meta.as_ref().is_some_and(|mt| mt.play_count >= 25_000) {
                -0.08
            } else {
                0.0
            };
            let dist = (m.rosu_sr - sr_mid).abs() + repeat_pen + pop_bonus + seed_jitter(bm.beatmap_id, seed);
            cands.push((
                dist,
                WarmupStageItem {
                    stage: 2,
                    gate_acc: STAGE2_GATE_ACC,
                    beatmap_id: bm.beatmap_id,
                    beatmapset_id: bm.beatmapset_id,
                    dominant_style: eff_style(bm.beatmap_id, &bm.dominant_style, bm.ln_ratio, 100),
                    rate_pct: 100,
                    rosu_sr: m.rosu_sr,
                    target_comfort: comfort,
                    effective_drain_sec: eff_drain,
                    effective_bpm: bm.bpm_mode,
                    last_played_at: last_played_map.get(&bm.beatmap_id).copied(),
                    best_acc_305: best_acc_map.get(&bm.beatmap_id).copied(),
                    peer_count,
                    meta,
                },
            ));
        }

        cands.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then_with(|| a.1.beatmap_id.cmp(&b.1.beatmap_id))
        });

        for (_, item) in cands {
            if stage2_count >= STAGE2_TARGET_COUNT {
                break;
            }
            if pass < 2 && stage2_styles.contains(&item.dominant_style.to_ascii_lowercase()) {
                continue;
            }
            if used_bmids.contains(&item.beatmap_id)
                || (item.beatmapset_id > 0 && used_sets.contains(&item.beatmapset_id))
            {
                continue;
            }
            used_bmids.insert(item.beatmap_id);
            if item.beatmapset_id > 0 {
                used_sets.insert(item.beatmapset_id);
            }
            stage2_styles.insert(item.dominant_style.to_ascii_lowercase());
            stages.push(item);
            stage2_count += 1;
        }
    }

    // --- Stage 3: 1-2 maps x 90-150s effective_drain_sec, target style, 0.86-0.93x comfort, rates 90..=115 ---
    let mut stage3_count = 0usize;
    for pass in 0..3u8 {
        if stage3_count >= STAGE3_TARGET_COUNT {
            break;
        }
        let mut cands: Vec<(f64, WarmupStageItem)> = Vec::new();
        for bm in &beatmaps {
            if used_bmids.contains(&bm.beatmap_id)
                || (bm.beatmapset_id > 0 && used_sets.contains(&bm.beatmapset_id))
            {
                continue;
            }
            if pass == 0 && chosen_style != "all" && !warmup_style_matches(&eff_style(bm.beatmap_id, &bm.dominant_style, bm.ln_ratio, 100), &chosen_style) {
                continue;
            }
            let raw_comfort = style_comfort_for_warmup(&eff_style(bm.beatmap_id, &bm.dominant_style, bm.ln_ratio, 100), &profiles, global_comfort);
            let comfort = if global_comfort > 0.0 { raw_comfort.min(global_comfort) } else { raw_comfort };
            let sr_lo = comfort * if pass == 2 { STAGE3_SR_MIN_MULT - 0.06 } else { STAGE3_SR_MIN_MULT };
            let sr_hi = comfort * if pass == 2 { STAGE3_SR_MAX_MULT + 0.06 } else { STAGE3_SR_MAX_MULT };
            let sr_mid = (sr_lo + sr_hi) * 0.5;
            let drain_lo = if pass == 2 { 45.0 } else { STAGE3_DRAIN_MIN_SEC };

            let is_rated_or_marathon = meta_titles
                .get(&bm.beatmap_id)
                .is_some_and(|(ver, title)| {
                    crate::practice_plan::is_already_rated_any_or_marathon(ver, title)
                });
            let mut best_for_map: Option<(f64, WarmupStageItem)> = None;
            for &rate_pct in &STAGE3_ALLOWED_RATES {
                if rate_pct != 100 && is_rated_or_marathon {
                    continue;
                }
                let Some(m) = lookup_metrics(db, bm, rate_pct, &mut metrics_by_map) else {
                    continue;
                };
                if !passes_global_hard_locks(bm, &m, rate_pct, player_comfort_bpm) {
                    continue;
                }
                let eff_drain = effective_drain(bm.drain_sec, rate_pct);
                if eff_drain < drain_lo || eff_drain > STAGE3_DRAIN_MAX_SEC {
                    continue;
                }
                if m.rosu_sr < sr_lo || m.rosu_sr > sr_hi {
                    continue;
                }
                // Non-100% rates must strictly satisfy 0.86-0.93x comfort on the rate-adjusted rosu_sr
                if rate_pct != 100
                    && (m.rosu_sr < comfort * STAGE3_SR_MIN_MULT
                        || m.rosu_sr > comfort * STAGE3_SR_MAX_MULT)
                {
                    continue;
                }
                let rate_pen = if rate_pct == 100 { 0.0 } else { 1.5 };
                let style_pen = if chosen_style != "all" && !warmup_style_matches(&eff_style(bm.beatmap_id, &bm.dominant_style, bm.ln_ratio, rate_pct), &chosen_style) {
                    0.5
                } else {
                    0.0
                };
                let repeat_pen = if prefer_exclude_bmids.contains(&bm.beatmap_id) {
                    10.0
                } else {
                    0.0
                };
                let score = (m.rosu_sr - sr_mid).abs()
                    + rate_pen
                    + style_pen
                    + repeat_pen
                    + seed_jitter(bm.beatmap_id, seed);
                let item = WarmupStageItem {
                    stage: 3,
                    gate_acc: STAGE3_GATE_ACC,
                    beatmap_id: bm.beatmap_id,
                    beatmapset_id: bm.beatmapset_id,
                    dominant_style: eff_style(bm.beatmap_id, &bm.dominant_style, bm.ln_ratio, rate_pct),
                    rate_pct,
                    rosu_sr: m.rosu_sr,
                    target_comfort: comfort,
                    effective_drain_sec: eff_drain,
                    effective_bpm: bm.bpm_mode * (rate_pct as f64 / 100.0),
                    last_played_at: last_played_map.get(&bm.beatmap_id).copied(),
                    best_acc_305: best_acc_map.get(&bm.beatmap_id).copied(),
                    peer_count: peer_counts.get(&bm.beatmap_id).copied().unwrap_or(0),
                    meta: load_meta(db, bm.beatmap_id),
                };
                match &best_for_map {
                    None => best_for_map = Some((score, item)),
                    Some((best_s, _)) if score < *best_s => best_for_map = Some((score, item)),
                    _ => {}
                }
            }
            if let Some(pair) = best_for_map {
                cands.push(pair);
            }
        }

        cands.sort_by(|a, b| {
            a.0.total_cmp(&b.0)
                .then_with(|| a.1.beatmap_id.cmp(&b.1.beatmap_id))
        });

        for (_, item) in cands {
            if stage3_count >= STAGE3_TARGET_COUNT {
                break;
            }
            if used_bmids.contains(&item.beatmap_id)
                || (item.beatmapset_id > 0 && used_sets.contains(&item.beatmapset_id))
            {
                continue;
            }
            used_bmids.insert(item.beatmap_id);
            if item.beatmapset_id > 0 {
                used_sets.insert(item.beatmapset_id);
            }
            stages.push(item);
            stage3_count += 1;
        }
    }

    let library_too_small = stage1_count < STAGE1_TARGET_COUNT
        || stage2_count < STAGE2_MIN_COUNT
        || stage3_count < STAGE3_MIN_COUNT;

    Ok(WarmupPlan {
        target_style: chosen_style,
        stages,
        library_too_small,
        started_at: 0,
        expires_at: 0,
    })
}

fn sync_stage_bmids_from_plan(plan: &WarmupPlan, state: &mut DailyWarmupState) {
    state.stage1_bmid = plan.stages.iter().find(|s| s.stage == 1).map(|s| s.beatmap_id);
    state.stage2_bmid = plan.stages.iter().find(|s| s.stage == 2).map(|s| s.beatmap_id);
    state.stage3_bmid = plan.stages.iter().find(|s| s.stage == 3).map(|s| s.beatmap_id);
}

fn recompute_stage_flags(plan: &WarmupPlan, state: &mut DailyWarmupState) {
    let completed: HashSet<i64> = state.completed_map_ids.iter().copied().collect();
    let s1_ids: Vec<i64> = plan.stages.iter().filter(|s| s.stage == 1).map(|s| s.beatmap_id).collect();
    let s2_ids: Vec<i64> = plan.stages.iter().filter(|s| s.stage == 2).map(|s| s.beatmap_id).collect();
    let s3_ids: Vec<i64> = plan.stages.iter().filter(|s| s.stage == 3).map(|s| s.beatmap_id).collect();

    state.stage1_done = !s1_ids.is_empty() && s1_ids.iter().all(|id| completed.contains(id));
    state.stage2_done =
        state.stage1_done && !s2_ids.is_empty() && s2_ids.iter().all(|id| completed.contains(id));
    state.stage3_done =
        state.stage2_done && !s3_ids.is_empty() && s3_ids.iter().all(|id| completed.contains(id));
}

pub fn get_or_create_warmup_session(
    db: &Database,
    target_style: Option<&str>,
    now_utc: i64,
) -> Result<(WarmupPlan, DailyWarmupState), String> {
    let mut state = db
        .get_or_create_daily_warmup(ACTIVE_WARMUP_KEY)
        .map_err(|e| format!("Błąd odczytu rozgrzewki: {e}"))?;

    let req_style = target_style
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());

    let is_brand_new = state.plan_json.trim().is_empty() && state.completed_map_ids.is_empty();
    let expired = state.expires_at <= now_utc || state.started_at <= 0;
    let saved_plan: Option<WarmupPlan> = if !state.plan_json.trim().is_empty() {
        serde_json::from_str(&state.plan_json).ok()
    } else {
        None
    };

    if is_brand_new || expired || saved_plan.as_ref().is_none_or(|p| p.stages.is_empty()) {
        let prev_bmids: HashSet<i64> = saved_plan
            .as_ref()
            .map(|p| p.stages.iter().map(|s| s.beatmap_id).collect())
            .unwrap_or_default();
        let effective_style = req_style.as_deref();
        let mut plan = generate_warmup_plan_with_options(
            db,
            effective_style,
            &prev_bmids,
            if expired { now_utc as u64 } else { 0 },
        )?;
        let reset_cycle = is_brand_new || expired;
        let started_at = if reset_cycle { now_utc } else { state.started_at };
        let expires_at = started_at + WARMUP_CYCLE_SECONDS;
        plan.started_at = started_at;
        plan.expires_at = expires_at;

        if reset_cycle {
            state.started_at = started_at;
            state.expires_at = expires_at;
            state.stage1_done = false;
            state.stage2_done = false;
            state.stage3_done = false;
            state.completed_map_ids.clear();
            state.card_achieved_acc.clear();
        }
        state.target_style = plan.target_style.clone();
        sync_stage_bmids_from_plan(&plan, &mut state);
        recompute_stage_flags(&plan, &mut state);
        state.plan_json = serde_json::to_string(&plan).unwrap_or_default();
        let _ = db.save_daily_warmup(&state);
        return Ok((plan, state));
    }

    let mut plan = saved_plan.unwrap();
    if let Some(ref style) = req_style {
        if !style.eq_ignore_ascii_case(&plan.target_style) {
            let mut next_plan = generate_warmup_plan(db, Some(style))?;
            next_plan.started_at = state.started_at;
            next_plan.expires_at = state.expires_at;
            state.target_style = next_plan.target_style.clone();
            sync_stage_bmids_from_plan(&next_plan, &mut state);
            recompute_stage_flags(&next_plan, &mut state);
            state.plan_json = serde_json::to_string(&next_plan).unwrap_or_default();
            let _ = db.save_daily_warmup(&state);
            return Ok((next_plan, state));
        }
    }

    plan.started_at = state.started_at;
    plan.expires_at = state.expires_at;
    let mut style_updated = false;
    for item in &mut plan.stages {
        if let Ok(Some(bm)) = db.get_beatmap(item.beatmap_id) {
            let dan_opt = db
                .get_dan_estimate(item.beatmap_id, item.rate_pct)
                .ok()
                .flatten()
                .or_else(|| db.get_dan_estimate(item.beatmap_id, 100).ok().flatten());
            let resolved = crate::dan_engine::resolve_display_style(
                &bm.dominant_style,
                bm.ln_ratio,
                dan_opt.as_ref(),
                false,
            );
            if !resolved.is_empty() && resolved != item.dominant_style {
                item.dominant_style = resolved;
                style_updated = true;
            }
        }
    }
    if style_updated {
        state.plan_json = serde_json::to_string(&plan).unwrap_or_default();
        let _ = db.save_daily_warmup(&state);
    }
    recompute_stage_flags(&plan, &mut state);
    Ok((plan, state))
}

pub fn reset_warmup_session(
    db: &Database,
    target_style: Option<&str>,
    now_utc: i64,
) -> Result<(WarmupPlan, DailyWarmupState), String> {
    let mut state = db
        .get_or_create_daily_warmup(ACTIVE_WARMUP_KEY)
        .map_err(|e| format!("Błąd odczytu rozgrzewki: {e}"))?;

    let prev_bmids: HashSet<i64> = serde_json::from_str::<WarmupPlan>(&state.plan_json)
        .map(|p| p.stages.iter().map(|s| s.beatmap_id).collect())
        .unwrap_or_default();

    let req_style = target_style
        .map(|s| s.trim().to_ascii_lowercase())
        .filter(|s| !s.is_empty());
    let effective_style = req_style.as_deref();

    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(now_utc as u64)
        ^ 0x9E37_79B9_7F4A_7C15;

    let mut plan =
        generate_warmup_plan_with_options(db, effective_style, &prev_bmids, seed)?;
    let expires_at = now_utc + WARMUP_CYCLE_SECONDS;
    plan.started_at = now_utc;
    plan.expires_at = expires_at;

    state.started_at = now_utc;
    state.expires_at = expires_at;
    state.stage1_done = false;
    state.stage2_done = false;
    state.stage3_done = false;
    state.completed_map_ids.clear();
    state.card_achieved_acc.clear();
    state.target_style = plan.target_style.clone();
    sync_stage_bmids_from_plan(&plan, &mut state);
    state.plan_json = serde_json::to_string(&plan).unwrap_or_default();
    db.save_daily_warmup(&state)
        .map_err(|e| format!("Błąd zapisu rozgrzewki: {e}"))?;
    Ok((plan, state))
}

fn score_acc_305_percent(s: &ApiScore) -> f64 {
    let total_hits = s.n320 + s.n300 + s.n200 + s.n100 + s.n50 + s.n_miss;
    if total_hits > 0 {
        compute_acc_305(s.n320, s.n300, s.n200, s.n100, s.n50, s.n_miss)
    } else if s.accuracy <= 1.0 {
        (s.accuracy * 100.0).clamp(0.0, 100.0)
    } else {
        s.accuracy.clamp(0.0, 100.0)
    }
}

/// Evaluates `scores/recent` strictly per card (`beatmap_id`), requiring:
/// `beatmap_id` match, `played_at >= state.started_at`, `passed == true`, `acc_305 >= gate_acc` (0..=100),
/// and sequential stage unlocking (`Stage 1 -> Stage 2 -> Stage 3`).
pub fn evaluate_warmup_scores(
    plan: &WarmupPlan,
    state: &mut DailyWarmupState,
    scores: &[ApiScore],
) {
    recompute_stage_flags(plan, state);

    let mut stage_and_gate: HashMap<i64, (u8, f64, i32)> = HashMap::new();
    for item in &plan.stages {
        stage_and_gate.insert(item.beatmap_id, (item.stage, item.gate_acc, item.rate_pct));
    }

    let mut sorted_scores: Vec<&ApiScore> = scores.iter().collect();
    sorted_scores.sort_by_key(|s| (s.played_at, s.score_id));

    for s in sorted_scores {
        if !s.passed || s.rank == "F" || crate::player_profiler::has_disqualifying_mod(&s.mods_json) {
            continue;
        }
        if s.played_at < state.started_at {
            continue;
        }
        let Some(&(stage, gate_acc, req_rate)) = stage_and_gate.get(&s.beatmap_id) else {
            continue;
        };
        if s.rate_pct < req_rate {
            continue;
        }
        if stage == 2 && !state.stage1_done {
            continue;
        }
        if stage == 3 && (!state.stage1_done || !state.stage2_done) {
            continue;
        }
        let acc_305 = score_acc_305_percent(s);
        if acc_305 < gate_acc {
            continue;
        }
        if !state.completed_map_ids.contains(&s.beatmap_id) {
            state.completed_map_ids.push(s.beatmap_id);
        }
        state
            .card_achieved_acc
            .entry(s.beatmap_id)
            .and_modify(|prev| {
                if acc_305 > *prev {
                    *prev = acc_305;
                }
            })
            .or_insert(acc_305);
        recompute_stage_flags(plan, state);
    }
}

pub async fn check_warmup_progress_live(
    db: &Arc<Database>,
    api: &Arc<OsuClient>,
    user_id: i64,
) -> Result<DailyWarmupState, String> {
    let now_utc = chrono::Utc::now().timestamp();
    let (plan, mut state) = get_or_create_warmup_session(db, None, now_utc)?;
    let recent = api.fetch_user_recent_scores(user_id, 100).await?;
    let _ = crate::persist_recent_scores(db, &recent);
    evaluate_warmup_scores(&plan, &mut state, &recent);
    let _ = db.save_daily_warmup(&state);
    Ok(state)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn seed_bm(
        db: &Database,
        id: i64,
        style: &str,
        drain_sec: f64,
        sr: f64,
        gimmick: bool,
        vibro: bool,
        stamina_trap: bool,
    ) {
        let bm = BeatmapRecord {
            beatmap_id: id,
            beatmapset_id: id + 5000,
            key_count: 4,
            ranked_status: "ranked".to_string(),
            total_notes: 900,
            ln_count: 50,
            ln_ratio: 0.05,
            drain_sec,
            bpm_mode: 180.0,
            bpm_max: 180.0,
            sv_change_count: 0,
            sv_multiplier_std: 0.0,
            has_bpm_gimmick: gimmick,
            p50_nps: 9.0,
            p90_nps: 12.0,
            max_nps: 15.0,
            active_drain_sec: drain_sec * 0.75,
            active_drain_ratio: 0.75,
            max_cont_sec: 45.0,
            half_split_ratio: 1.0,
            is_stamina_trap: stamina_trap,
            dominant_style: style.to_string(),
            style_tags_json: "[]".to_string(),
            is_vibro_base: vibro,
            in_lazer_library: true,
            sha256_hash: format!("wsha_{id}"),
            md5_hash: format!("wmd5_{id}"),
            osu_file_path: String::new(),
            indexed_at: 1_797_500_000,
        };
        db.upsert_beatmap(&bm).unwrap();
        let m = BeatmapRateMetricsRecord {
            beatmap_id: id,
            rate_pct: 100,
            is_ranked_rate: true,
            rosu_sr: sr,
            rosu_pp_92: 180.0,
            rosu_pp_94: 200.0,
            rosu_pp_95: 220.0,
            rosu_pp_96: 240.0,
            rosu_pp_97: 260.0,
            rosu_pp_98: 280.0,
            rosu_pp_99: 310.0,
            is_vibro_at_rate: vibro,
            max_combo: 900,
            n_objects: 0,
            n_hold_notes: 0,
            is_convert: false,
        };
        db.upsert_beatmap_rate_metrics(&m).unwrap();
    }

    #[test]
    fn warmup_hard_locks_never_relaxed_and_stages_respect_gates() {
        let db = Database::open_in_memory().unwrap();
        let now = 1_797_500_000;

        // Global comfort = 5.0 via top100 map 1
        seed_bm(&db, 1, "stream", 120.0, 5.0, false, false, false);
        db.replace_top100_scores(&[PlayerScoreRecord {
            score_id: 1,
            beatmap_id: 1,
            is_lazer: true,
            passed: true,
            mods_json: "[]".to_string(),
            rate_pct: 100,
            n320: 850,
            n300: 45,
            n200: 5,
            n100: 0,
            n50: 0,
            n_miss: 0,
            acc_305: 99.0,
            acc_320: 98.5,
            pp_official: Some(300.0),
            played_at: now - 86_400,
            is_top100: true,
        }])
        .unwrap();

        db.replace_skill_profiles(&[
            SkillProfileRecord {
                skill_name: "stream".to_string(),
                comfort_level: 5.0,
                comfort_bpm: 180.0,
                median_acc_305: 97.5,
                misses_per_1k: 3.0,
                sample_count: 5,
                is_estimated: false,
                updated_at: now,
            },
            SkillProfileRecord {
                skill_name: "tech".to_string(),
                comfort_level: 5.0,
                comfort_bpm: 170.0,
                median_acc_305: 97.0,
                misses_per_1k: 4.0,
                sample_count: 5,
                is_estimated: false,
                updated_at: now,
            },
            SkillProfileRecord {
                skill_name: "js".to_string(),
                comfort_level: 5.0,
                comfort_bpm: 185.0,
                median_acc_305: 97.0,
                misses_per_1k: 4.0,
                sample_count: 5,
                is_estimated: false,
                updated_at: now,
            },
        ])
        .unwrap();

        // ONLY blocked maps in DB -> must ALL be rejected, returning library_too_small = true
        seed_bm(&db, 201, "sv", 120.0, 3.8, false, false, false); // sv blocked
        seed_bm(&db, 202, "stream", 120.0, 3.8, true, false, false); // bpm_gimmick blocked
        seed_bm(&db, 203, "stream", 120.0, 4.4, false, true, false); // vibro blocked
        seed_bm(&db, 204, "stream", 196.0, 4.8, false, false, false); // effective_drain_sec > 195.0 blocked
        seed_bm(&db, 205, "stream", 120.0, 3.8, false, false, true); // stamina_trap blocked in 1-2
        seed_bm(&db, 206, "cj", 120.0, 3.8, false, false, false); // cj blocked in Stage 1

        let blocked_plan = generate_warmup_plan(&db, Some("stream")).unwrap();
        assert!(blocked_plan.library_too_small);
        for s in &blocked_plan.stages {
            assert_ne!(s.beatmap_id, 201);
            assert_ne!(s.beatmap_id, 202);
            assert_ne!(s.beatmap_id, 203);
            assert_ne!(s.beatmap_id, 204);
            if s.stage == 1 || s.stage == 2 {
                assert_ne!(s.beatmap_id, 205);
            }
            if s.stage == 1 {
                assert_ne!(s.beatmap_id, 206);
            }
        }

        // Now add valid maps for all 3 stages
        // Stage 1: 0.72..0.82 * 5.0 = 3.6..4.1
        seed_bm(&db, 301, "stream", 110.0, 3.8, false, false, false);
        seed_bm(&db, 302, "js", 120.0, 3.9, false, false, false);
        // Stage 2: 0.83..0.92 * 5.0 = 4.15..4.60 (distinct styles)
        seed_bm(&db, 303, "stream", 130.0, 4.35, false, false, false);
        seed_bm(&db, 304, "tech", 140.0, 4.45, false, false, false);
        seed_bm(&db, 305, "js", 125.0, 4.50, false, false, false);
        // Stage 3: 0.93..0.98 * 5.0 = 4.65..4.90 (target style "stream")
        seed_bm(&db, 306, "stream", 115.0, 4.75, false, false, false);

        let valid_plan = generate_warmup_plan(&db, Some("stream")).unwrap();
        assert!(!valid_plan.library_too_small);
        assert_eq!(valid_plan.stages.iter().filter(|s| s.stage == 1).count(), 2);
        assert!(valid_plan.stages.iter().filter(|s| s.stage == 2).count() >= 2);
        assert!(valid_plan.stages.iter().filter(|s| s.stage == 3).count() >= 1);
    }

    #[test]
    fn warmup_stage3_computes_real_rosu_sr_for_115x_rate() {
        use crate::player_profiler::compute_beatmap_rate_metrics;

        let db = Database::open_in_memory().unwrap();
        let now = 1_797_500_000;

        // Build a real 4K stream .osu file (~95s drain) on disk
        let mut osu = String::from(
            "osu file format v14\n[General]\nMode: 3\n[Metadata]\nTitle:Rate Test\nArtist:Tester\nVersion:4K\nBeatmapID:8001\nBeatmapSetID:9001\n[Difficulty]\nHPDrainRate:8\nCircleSize:4\nOverallDifficulty:8\nApproachRate:5\nSliderMultiplier:1.4\nSliderTickRate:1\n[TimingPoints]\n1000,333.3333,4,2,0,50,1,0\n[HitObjects]\n",
        );
        let xs = [64, 192, 320, 448];
        for i in 0..950 {
            let x = xs[i % 4];
            let t = 1000 + i * 105;
            osu.push_str(&format!("{x},192,{t},1,0,0:0:0:0:\n"));
        }
        let tmp_osu = std::env::temp_dir().join(format!("taktix_warmup_rate_{}.osu", std::process::id()));
        std::fs::write(&tmp_osu, osu.as_bytes()).unwrap();

        let m100 = compute_beatmap_rate_metrics(osu.as_bytes(), 8001, 100, &[vec![], vec![], vec![], vec![]]).unwrap();
        let m115 = compute_beatmap_rate_metrics(osu.as_bytes(), 8001, 115, &[vec![], vec![], vec![], vec![]]).unwrap();
        assert!(m115.rosu_sr > m100.rosu_sr + 0.05, "1.15x SR ({}) must exceed 1.00x SR ({})", m115.rosu_sr, m100.rosu_sr);

        // Set stream comfort so m115.rosu_sr sits right at 0.895 * comfort (inside 0.86..0.93)
        // while m100.rosu_sr is BELOW 0.86 * comfort (so Nomod cannot match!).
        let comfort = m115.rosu_sr / 0.895;
        assert!(m100.rosu_sr < comfort * 0.86);

        // Seed distinct Stage 1 and Stage 2 maps so they don't consume beatmap 8001
        seed_bm(&db, 7001, "stream", 110.0, comfort * 0.77, false, false, false);
        seed_bm(&db, 7002, "js", 115.0, comfort * 0.78, false, false, false);
        seed_bm(&db, 7003, "stream", 120.0, comfort * 0.86, false, false, false);
        seed_bm(&db, 7004, "tech", 125.0, comfort * 0.88, false, false, false);
        seed_bm(&db, 7005, "js", 130.0, comfort * 0.90, false, false, false);

        // Only store beatmap + rate_pct=100 in DB so Stage 3 MUST invoke rosu-pp on osu_file_path for 115%!
        db.upsert_beatmap(&BeatmapRecord {
            beatmap_id: 8001,
            beatmapset_id: 9001,
            key_count: 4,
            ranked_status: "ranked".to_string(),
            total_notes: 950,
            ln_count: 0,
            ln_ratio: 0.0,
            drain_sec: 110.0, // at 115%, effective_drain = 95.6s (inside 90..150s)
            bpm_mode: 180.0,
            bpm_max: 180.0,
            sv_change_count: 0,
            sv_multiplier_std: 0.0,
            has_bpm_gimmick: false,
            p50_nps: 9.5,
            p90_nps: 10.0,
            max_nps: 11.0,
            active_drain_sec: 95.0,
            active_drain_ratio: 0.86,
            max_cont_sec: 95.0,
            half_split_ratio: 1.0,
            is_stamina_trap: false,
            dominant_style: "stream".to_string(),
            style_tags_json: "[]".to_string(),
            is_vibro_base: false,
            in_lazer_library: true,
            sha256_hash: "sha8001".to_string(),
            md5_hash: "md58001".to_string(),
            osu_file_path: tmp_osu.to_string_lossy().to_string(),
            indexed_at: now,
        })
        .unwrap();
        db.upsert_beatmap_rate_metrics(&m100).unwrap();

        db.replace_skill_profiles(&[
            SkillProfileRecord {
                skill_name: "stream".to_string(),
                comfort_level: comfort,
                comfort_bpm: 180.0,
                median_acc_305: 97.5,
                misses_per_1k: 2.0,
                sample_count: 6,
                is_estimated: false,
                updated_at: now,
            },
            SkillProfileRecord {
                skill_name: "tech".to_string(),
                comfort_level: comfort,
                comfort_bpm: 180.0,
                median_acc_305: 97.5,
                misses_per_1k: 2.0,
                sample_count: 6,
                is_estimated: false,
                updated_at: now,
            },
            SkillProfileRecord {
                skill_name: "js".to_string(),
                comfort_level: comfort,
                comfort_bpm: 180.0,
                median_acc_305: 97.5,
                misses_per_1k: 2.0,
                sample_count: 6,
                is_estimated: false,
                updated_at: now,
            },
        ])
        .unwrap();

        let plan = generate_warmup_plan(&db, Some("stream")).unwrap();
        let stage3: Vec<_> = plan.stages.iter().filter(|s| s.stage == 3).collect();
        assert_eq!(stage3.len(), 1);
        assert_eq!(stage3[0].beatmap_id, 8001);
        assert_ne!(stage3[0].rate_pct, 100);
        assert!((stage3[0].rosu_sr - m115.rosu_sr).abs() < 1e-4 || (stage3[0].rosu_sr >= comfort * 0.86 && stage3[0].rosu_sr <= comfort * 0.93));
        assert!(stage3[0].rosu_sr >= comfort * 0.86 && stage3[0].rosu_sr <= comfort * 0.93);

        let _ = std::fs::remove_file(&tmp_osu);
    }

    fn mk_recent_score(score_id: i64, beatmap_id: i64, passed: bool, acc_pct: f64, played_at: i64) -> ApiScore {
        // Construct hit counts yielding exact acc_305 = acc_pct over 1000 notes when possible,
        // or fallback with zero counts and accuracy = acc_pct / 100.0
        let total = 10_000_i64;
        let n_miss = if passed { 0 } else { 500 };
        // acc_305 = (305*n320 + 100*n100) / (305*total) * 100
        // Using accuracy field directly with total_hits=0 exercises the fallback path;
        // let's test real hit counts for 89.38% and 98.5%!
        let target_num = (acc_pct / 100.0) * (305.0 * total as f64);
        // Solve 305*n320 + 100*(total - n320) ≈ target_num -> 205*n320 ≈ target_num - 100*total
        let n320 = (((target_num - 100.0 * total as f64) / 205.0).round() as i64).clamp(0, total - n_miss);
        let n100 = (total - n320 - n_miss).max(0);
        ApiScore {
            score_id,
            beatmap_id,
            beatmapset_id: beatmap_id + 5000,
            accuracy: acc_pct / 100.0,
            pp: None,
            rank: if passed { "S".to_string() } else { "F".to_string() },
            passed,
            is_lazer: true,
            created_at: String::new(),
            played_at,
            mods: Vec::new(),
            mods_json: "[]".to_string(),
            rate_pct: 100,
            n320,
            n300: 0,
            n200: 0,
            n100,
            n50: 0,
            n_miss,
            star_rating: 4.5,
            bpm: 180.0,
            cs: 4.0,
            beatmap: None,
            beatmapset: None,
        }
    }

    #[test]
    fn warmup_gate_per_card_sequential_unlock_24h_cycle_and_reset() {
        let db = Database::open_in_memory().unwrap();
        let t0 = 1_797_500_000_i64;

        // Global comfort = 5.0
        seed_bm(&db, 1, "stream", 120.0, 5.0, false, false, false);
        db.replace_top100_scores(&[PlayerScoreRecord {
            score_id: 1,
            beatmap_id: 1,
            is_lazer: true,
            passed: true,
            mods_json: "[]".to_string(),
            rate_pct: 100,
            n320: 900,
            n300: 90,
            n200: 10,
            n100: 0,
            n50: 0,
            n_miss: 0,
            acc_305: 99.0,
            acc_320: 98.5,
            pp_official: Some(300.0),
            played_at: t0 - 86_400,
            is_top100: true,
        }])
        .unwrap();
        db.replace_skill_profiles(&[
            SkillProfileRecord {
                skill_name: "stream".to_string(),
                comfort_level: 5.0,
                comfort_bpm: 180.0,
                median_acc_305: 97.5,
                misses_per_1k: 2.0,
                sample_count: 5,
                is_estimated: false,
                updated_at: t0,
            },
            SkillProfileRecord {
                skill_name: "tech".to_string(),
                comfort_level: 5.0,
                comfort_bpm: 170.0,
                median_acc_305: 97.0,
                misses_per_1k: 3.0,
                sample_count: 5,
                is_estimated: false,
                updated_at: t0,
            },
            SkillProfileRecord {
                skill_name: "js".to_string(),
                comfort_level: 5.0,
                comfort_bpm: 180.0,
                median_acc_305: 97.0,
                misses_per_1k: 3.0,
                sample_count: 5,
                is_estimated: false,
                updated_at: t0,
            },
        ])
        .unwrap();

        // Seed 2x Stage 1, 2x Stage 2, 2x Stage 3 (+ extra maps for reset)
        seed_bm(&db, 301, "stream", 110.0, 3.80, false, false, false);
        seed_bm(&db, 302, "js", 120.0, 3.90, false, false, false);
        seed_bm(&db, 311, "stream", 115.0, 3.82, false, false, false);
        seed_bm(&db, 312, "js", 125.0, 3.88, false, false, false);

        seed_bm(&db, 303, "stream", 130.0, 4.35, false, false, false);
        seed_bm(&db, 304, "tech", 140.0, 4.45, false, false, false);
        seed_bm(&db, 313, "js", 135.0, 4.40, false, false, false);

        seed_bm(&db, 306, "stream", 115.0, 4.75, false, false, false);
        seed_bm(&db, 316, "stream", 120.0, 4.78, false, false, false);

        let (plan, mut state) = get_or_create_warmup_session(&db, Some("stream"), t0).unwrap();
        assert_eq!(state.started_at, t0);
        assert_eq!(state.expires_at, t0 + 86_400);
        assert!(!state.stage1_done && !state.stage2_done && !state.stage3_done);

        let s1_cards: Vec<i64> = plan.stages.iter().filter(|s| s.stage == 1).map(|s| s.beatmap_id).collect();
        let s2_cards: Vec<i64> = plan.stages.iter().filter(|s| s.stage == 2).map(|s| s.beatmap_id).collect();
        let s3_cards: Vec<i64> = plan.stages.iter().filter(|s| s.stage == 3).map(|s| s.beatmap_id).collect();
        assert_eq!(s1_cards.len(), 2);
        assert!(s2_cards.len() >= 2);
        assert!(!s3_cards.is_empty());

        // 1. Old score before started_at -> ignored
        // 2. Stage 2 score played BEFORE Stage 1 is cleared -> ignored (locked!)
        // 3. 89.38% pass on Stage 1 -> rejected (< 98.0%)
        // 4. Only 1st card of Stage 1 cleared at 98.5% -> per-card tracking, stage1_done still false!
        evaluate_warmup_scores(
            &plan,
            &mut state,
            &[
                mk_recent_score(101, s1_cards[1], true, 99.5, t0 - 60),
                mk_recent_score(102, s2_cards[0], true, 98.0, t0 + 5),
                mk_recent_score(103, s1_cards[0], true, 89.38, t0 + 10),
                mk_recent_score(104, s1_cards[0], true, 98.50, t0 + 20),
            ],
        );
        assert_eq!(state.completed_map_ids, vec![s1_cards[0]]);
        assert!(state.card_achieved_acc.contains_key(&s1_cards[0]));
        assert!(!state.card_achieved_acc.contains_key(&s1_cards[1]));
        assert!(!state.card_achieved_acc.contains_key(&s2_cards[0]));
        assert!(!state.stage1_done);
        assert!(!state.stage2_done);

        // Clear 2nd card of Stage 1 -> unlocks Stage 2; Stage 3 still locked!
        evaluate_warmup_scores(
            &plan,
            &mut state,
            &[
                mk_recent_score(105, s3_cards[0], true, 97.0, t0 + 25), // Stage 3 locked at t0+25
                mk_recent_score(106, s1_cards[1], true, 98.2, t0 + 30),
            ],
        );
        assert!(state.stage1_done);
        assert!(!state.stage2_done);
        assert!(!state.completed_map_ids.contains(&s3_cards[0]));

        // Clear all Stage 2 cards -> unlocks Stage 3; then 89.38% fails 95.0% gate, 95.5% clears!
        let mut s2_and_s3 = Vec::new();
        for (i, &id) in s2_cards.iter().enumerate() {
            s2_and_s3.push(mk_recent_score(200 + i as i64, id, true, 97.0, t0 + 40 + i as i64));
        }
        s2_and_s3.push(mk_recent_score(300, s3_cards[0], true, 89.38, t0 + 70));
        evaluate_warmup_scores(&plan, &mut state, &s2_and_s3);
        assert!(state.stage2_done);
        assert!(!state.stage3_done, "89.38% must NEVER clear 95.0% Stage 3 gate");

        // Now pass Stage 3 with 95.5% (and if Stage 3 has 2 cards, pass all of them)
        let mut s3_pass = Vec::new();
        for (i, &id) in s3_cards.iter().enumerate() {
            s3_pass.push(mk_recent_score(400 + i as i64, id, true, 95.5, t0 + 80 + i as i64));
        }
        evaluate_warmup_scores(&plan, &mut state, &s3_pass);
        assert!(state.stage3_done);
        db.save_daily_warmup(&state).unwrap();

        // Within 24h cycle -> session is preserved (still 3/3)
        let (_, same_cycle) = get_or_create_warmup_session(&db, None, t0 + 3600).unwrap();
        assert!(same_cycle.stage3_done);

        // After 24h (expires_at <= now) -> auto-generates fresh 0/3 warmup!
        let (expired_plan, expired_state) =
            get_or_create_warmup_session(&db, None, t0 + 86_400).unwrap();
        assert!(!expired_state.stage1_done && !expired_state.stage2_done && !expired_state.stage3_done);
        assert!(expired_state.completed_map_ids.is_empty());
        assert_eq!(expired_state.started_at, t0 + 86_400);
        assert_eq!(expired_state.expires_at, t0 + 2 * 86_400);
        assert!(!expired_plan.stages.is_empty());

        // Manual reset clears progress to 0/3 and draws fresh maps
        evaluate_warmup_scores(
            &expired_plan,
            &mut expired_state.clone(),
            &[mk_recent_score(500, expired_plan.stages[0].beatmap_id, true, 99.0, t0 + 86_500)],
        );
        let (reset_plan, reset_state) =
            reset_warmup_session(&db, Some("stream"), t0 + 86_600).unwrap();
        assert!(!reset_state.stage1_done);
        assert!(reset_state.completed_map_ids.is_empty());
        assert_eq!(reset_state.started_at, t0 + 86_600);
        assert_eq!(reset_state.expires_at, t0 + 86_600 + 86_400);
        let old_ids: HashSet<i64> = expired_plan.stages.iter().map(|s| s.beatmap_id).collect();
        let new_ids: HashSet<i64> = reset_plan.stages.iter().map(|s| s.beatmap_id).collect();
        assert_ne!(old_ids, new_ids, "reset_warmup_session should draw fresh maps when alternatives exist");
    }

    #[test]
    fn warmup_rejects_graveyard_excessive_bpm_and_prefers_nomod_stage3() {
        let db = Database::open_in_memory().unwrap();
        let now = 1_797_600_000;

        // Player comfort_bpm = 170.0 -> max allowed effective BPM = 170 * 1.15 = 195.5
        db.replace_skill_profiles(&[
            SkillProfileRecord {
                skill_name: "stream".to_string(),
                comfort_level: 5.0,
                comfort_bpm: 170.0,
                median_acc_305: 97.5,
                misses_per_1k: 2.0,
                sample_count: 8,
                is_estimated: false,
                updated_at: now,
            },
            SkillProfileRecord {
                skill_name: "js".to_string(),
                comfort_level: 5.0,
                comfort_bpm: 170.0,
                median_acc_305: 97.5,
                misses_per_1k: 2.0,
                sample_count: 8,
                is_estimated: false,
                updated_at: now,
            },
            SkillProfileRecord {
                skill_name: "tech".to_string(),
                comfort_level: 5.0,
                comfort_bpm: 170.0,
                median_acc_305: 97.5,
                misses_per_1k: 2.0,
                sample_count: 8,
                is_estimated: false,
                updated_at: now,
            },
        ])
        .unwrap();

        // Seed Stage 1 and Stage 2 maps so they don't consume Stage 3 candidates
        seed_bm(&db, 91001, "stream", 110.0, 3.85, false, false, false);
        seed_bm(&db, 91002, "js", 115.0, 3.90, false, false, false);
        seed_bm(&db, 91003, "stream", 120.0, 4.30, false, false, false);
        seed_bm(&db, 91004, "tech", 125.0, 4.40, false, false, false);
        seed_bm(&db, 91005, "js", 130.0, 4.50, false, false, false);

        // Graveyard Dan pack in ideal SR/drain -> must be REJECTED
        seed_bm(&db, 9101, "stream", 110.0, 4.45, false, false, false);
        db.update_beatmap_status_and_set(9101, 19101, "graveyard").unwrap();

        // Excessive BPM ranked map (220 > 195.5) -> must be REJECTED
        seed_bm(&db, 9102, "stream", 110.0, 4.45, false, false, false);
        let mut bm_fast = db.get_beatmap(9102).unwrap().unwrap();
        bm_fast.bpm_mode = 220.0;
        bm_fast.bpm_max = 220.0;
        db.upsert_beatmap(&bm_fast).unwrap();

        // Valid Loved Stage 3 Nomod map (0.86..0.93 * 5.0 = 4.30..4.65)
        seed_bm(&db, 9103, "stream", 110.0, 4.48, false, false, false);
        db.update_beatmap_status_and_set(9103, 19103, "loved").unwrap();
        let mut bm_loved = db.get_beatmap(9103).unwrap().unwrap();
        bm_loved.bpm_mode = 180.0;
        db.upsert_beatmap(&bm_loved).unwrap();

        // Valid Ranked Stage 3 map that only hits 0.895*5.0 at 110% rate (4.475)
        seed_bm(&db, 9104, "stream", 120.0, 4.05, false, false, false);
        let mut bm_rate = db.get_beatmap(9104).unwrap().unwrap();
        bm_rate.bpm_mode = 170.0;
        db.upsert_beatmap(&bm_rate).unwrap();
        db.upsert_beatmap_rate_metrics(&BeatmapRateMetricsRecord {
            beatmap_id: 9104,
            rate_pct: 110,
            is_ranked_rate: true,
            rosu_sr: 4.475,
            is_vibro_at_rate: false,
            rosu_pp_92: 160.0,
            rosu_pp_94: 185.0,
            rosu_pp_95: 200.0,
            rosu_pp_96: 215.0,
            rosu_pp_97: 230.0,
            rosu_pp_98: 250.0,
            rosu_pp_99: 275.0,
            max_combo: 800,
            n_objects: 800,
            n_hold_notes: 0,
            is_convert: false,
        })
        .unwrap();

        let plan = generate_warmup_plan(&db, Some("stream")).unwrap();
        assert!(
            plan.stages.iter().all(|s| s.beatmap_id != 9101 && s.beatmap_id != 9102),
            "graveyard and >1.15x comfort BPM maps must never be selected"
        );
        let s3: Vec<_> = plan.stages.iter().filter(|s| s.stage == 3).collect();
        assert!(!s3.is_empty());
        assert_eq!(s3[0].beatmap_id, 9103, "Nomod (rate_pct=100) must be preferred first");
        assert_eq!(s3[0].rate_pct, 100);
    }

    #[test]
    fn warmup_rejects_ho_and_nf_passes() {
        let t0 = 1_797_500_000_i64;
        let plan = WarmupPlan {
            target_style: "stream".to_string(),
            stages: vec![WarmupStageItem {
                stage: 1,
                gate_acc: STAGE1_GATE_ACC,
                beatmap_id: 7001,
                beatmapset_id: 17001,
                dominant_style: "stream".to_string(),
                rate_pct: 100,
                rosu_sr: 3.8,
                target_comfort: 5.0,
                effective_drain_sec: 120.0,
                effective_bpm: 180.0,
                last_played_at: None,
                best_acc_305: None,
                peer_count: 10,
                meta: None,
            }],
            library_too_small: false,
            started_at: t0,
            expires_at: t0 + 86_400,
        };
        let mut state = DailyWarmupState {
            date: "2027-01-02".to_string(),
            started_at: t0,
            expires_at: t0 + 86_400,
            stage1_done: false,
            stage2_done: false,
            stage3_done: false,
            stage1_bmid: Some(7001),
            stage2_bmid: None,
            stage3_bmid: None,
            completed_map_ids: Vec::new(),
            card_achieved_acc: HashMap::new(),
            target_style: "stream".to_string(),
            plan_json: String::new(),
        };
        let mut s_ho = mk_recent_score(1, 7001, true, 99.0, t0 + 10);
        s_ho.mods = vec!["HO".to_string()];
        s_ho.mods_json = r#"["HO"]"#.to_string();
        let mut s_nf = mk_recent_score(2, 7001, true, 99.5, t0 + 20);
        s_nf.mods = vec!["NF".to_string()];
        s_nf.mods_json = r#"[{"acronym":"NF"}]"#.to_string();

        evaluate_warmup_scores(&plan, &mut state, &[s_ho, s_nf]);
        assert!(!state.completed_map_ids.contains(&7001));
        assert!(!state.card_achieved_acc.contains_key(&7001));
        assert!(!state.stage1_done);

        let s_clean = mk_recent_score(3, 7001, true, 98.2, t0 + 30);
        evaluate_warmup_scores(&plan, &mut state, &[s_clean]);
        assert!(state.completed_map_ids.contains(&7001));
        assert!(state.stage1_done);
    }

    #[test]
    fn stage3_blocks_non_100_rates_on_already_rated_titles_and_allows_normal_names() {
        assert!(crate::practice_plan::is_already_rated_any_or_marathon("[1.10x]", "Song"));
        assert!(crate::practice_plan::is_already_rated_any_or_marathon("[dou-jack 1.05]", "Song"));
        assert!(crate::practice_plan::is_already_rated_any_or_marathon("1.15x", "Song"));
        assert!(crate::practice_plan::is_already_rated_any_or_marathon("Reality 0.9x", "Song"));
        assert!(crate::practice_plan::is_already_rated_any_or_marathon("Extra 0.85x", "Song"));
        assert!(crate::practice_plan::is_already_rated_any_or_marathon("42 [0.9]", "Song"));
        assert!(crate::practice_plan::is_already_rated_any_or_marathon("Marathon", "Song"));
        assert!(!crate::practice_plan::is_already_rated_any_or_marathon("[11.186 km/s]", "Exit"));
        assert!(!crate::practice_plan::is_already_rated_any_or_marathon("Map v1.1", "Song"));
        assert!(!crate::practice_plan::is_already_rated_any_or_marathon("Insane", "Regular Song"));

        let db = Database::open_in_memory().unwrap();
        let prof = SkillProfileRecord {
            skill_name: "stream".to_string(),
            comfort_level: 5.0,
            comfort_bpm: 180.0,
            median_acc_305: 97.5,
            misses_per_1k: 2.0,
            sample_count: 10,
            is_estimated: false,
            updated_at: 1_700_000_000,
        };
        db.replace_skill_profiles(&[prof.clone()]).unwrap();
        db.replace_top100_scores(&[PlayerScoreRecord {
            score_id: 1,
            beatmap_id: 8000,
            is_lazer: true,
            passed: true,
            mods_json: "[]".to_string(),
            rate_pct: 100,
            n320: 900,
            n300: 100,
            n200: 0,
            n100: 0,
            n50: 0,
            n_miss: 0,
            acc_305: 99.0,
            acc_320: 98.5,
            pp_official: Some(250.0),
            played_at: 1_700_000_000,
            is_top100: true,
        }])
        .unwrap();
        seed_bm(&db, 8000, "stream", 120.0, 5.0, false, false, false);
        db.upsert_beatmap_rate_metrics(&BeatmapRateMetricsRecord {
            beatmap_id: 8000,
            rate_pct: 100,
            is_ranked_rate: true,
            rosu_sr: 5.0,
            rosu_pp_92: 100.0, rosu_pp_94: 110.0, rosu_pp_95: 120.0, rosu_pp_96: 130.0,
            rosu_pp_97: 140.0, rosu_pp_98: 150.0, rosu_pp_99: 160.0,
            is_vibro_at_rate: false,
            max_combo: 500, n_objects: 500, n_hold_notes: 0, is_convert: false,
        })
        .unwrap();

        // Already-rated map [1.10x]: rate 100% is too hard (5.2), ONLY 95% (4.5) fits Stage 3 (0.86-0.93 * 5.0 = 4.30..4.65).
        // It must NOT be picked on 95% because it's already rated!
        seed_bm(&db, 8001, "stream", 120.0, 5.2, false, false, false);
        db.upsert_light_cache_meta(&crate::db::CachedMapAnalysis {
            beatmap_id: 8001,
            beatmapset_id: 8001,
            title: "Rated Song".to_string(),
            artist: "Art".to_string(),
            version: "Hard [1.10x]".to_string(),
            creator: "M".to_string(),
            status: "ranked".to_string(),
            star_rating: 5.2,
            bpm: 160.0,
            total_length: 120,
            hit_length: 115,
            genre_id: 0, genre_name: String::new(), language_id: 0, language_name: String::new(),
            tags: String::new(), favourite_count: 0, play_count: 0,
            avg_nps: 10.0, peak_nps: 15.0, ln_percent: 0.0,
            chordjack_score: 0.0, speedjack_score: 0.0, stream_score: 80.0, tech_score: 0.0,
            style_label: "stream".to_string(), density_profile: Vec::new(),
        })
        .unwrap();
        db.upsert_beatmap_rate_metrics(&BeatmapRateMetricsRecord {
            beatmap_id: 8001, rate_pct: 100, is_ranked_rate: true, rosu_sr: 5.2,
            rosu_pp_92: 100.0, rosu_pp_94: 110.0, rosu_pp_95: 120.0, rosu_pp_96: 130.0,
            rosu_pp_97: 140.0, rosu_pp_98: 150.0, rosu_pp_99: 160.0,
            is_vibro_at_rate: false, max_combo: 500, n_objects: 500, n_hold_notes: 0, is_convert: false,
        })
        .unwrap();
        db.upsert_beatmap_rate_metrics(&BeatmapRateMetricsRecord {
            beatmap_id: 8001, rate_pct: 95, is_ranked_rate: false, rosu_sr: 4.5,
            rosu_pp_92: 100.0, rosu_pp_94: 110.0, rosu_pp_95: 120.0, rosu_pp_96: 130.0,
            rosu_pp_97: 140.0, rosu_pp_98: 150.0, rosu_pp_99: 160.0,
            is_vibro_at_rate: false, max_combo: 500, n_objects: 500, n_hold_notes: 0, is_convert: false,
        })
        .unwrap();

        // Normal-named map [11.186 km/s]: same SRs -> SHOULD be allowed on 95%.
        seed_bm(&db, 8002, "stream", 120.0, 5.2, false, false, false);
        db.upsert_light_cache_meta(&crate::db::CachedMapAnalysis {
            beatmap_id: 8002,
            beatmapset_id: 8002,
            title: "Exit".to_string(),
            artist: "Camellia".to_string(),
            version: "[11.186 km/s]".to_string(),
            creator: "M".to_string(),
            status: "ranked".to_string(),
            star_rating: 5.2,
            bpm: 160.0,
            total_length: 120,
            hit_length: 115,
            genre_id: 0, genre_name: String::new(), language_id: 0, language_name: String::new(),
            tags: String::new(), favourite_count: 0, play_count: 0,
            avg_nps: 10.0, peak_nps: 15.0, ln_percent: 0.0,
            chordjack_score: 0.0, speedjack_score: 0.0, stream_score: 80.0, tech_score: 0.0,
            style_label: "stream".to_string(), density_profile: Vec::new(),
        })
        .unwrap();
        db.upsert_beatmap_rate_metrics(&BeatmapRateMetricsRecord {
            beatmap_id: 8002, rate_pct: 100, is_ranked_rate: true, rosu_sr: 5.2,
            rosu_pp_92: 100.0, rosu_pp_94: 110.0, rosu_pp_95: 120.0, rosu_pp_96: 130.0,
            rosu_pp_97: 140.0, rosu_pp_98: 150.0, rosu_pp_99: 160.0,
            is_vibro_at_rate: false, max_combo: 500, n_objects: 500, n_hold_notes: 0, is_convert: false,
        })
        .unwrap();
        db.upsert_beatmap_rate_metrics(&BeatmapRateMetricsRecord {
            beatmap_id: 8002, rate_pct: 95, is_ranked_rate: false, rosu_sr: 4.5,
            rosu_pp_92: 100.0, rosu_pp_94: 110.0, rosu_pp_95: 120.0, rosu_pp_96: 130.0,
            rosu_pp_97: 140.0, rosu_pp_98: 150.0, rosu_pp_99: 160.0,
            is_vibro_at_rate: false, max_combo: 500, n_objects: 500, n_hold_notes: 0, is_convert: false,
        })
        .unwrap();

        let plan = generate_warmup_plan(&db, Some("stream")).unwrap();
        let s3: Vec<_> = plan.stages.iter().filter(|s| s.stage == 3).collect();
        assert!(!s3.iter().any(|s| s.beatmap_id == 8001), "already-rated [1.10x] must not get rate-adjusted in Stage 3");
        assert!(s3.iter().any(|s| s.beatmap_id == 8002 && s.rate_pct == 95), "normal [11.186 km/s] must be allowed at 95%");

        // Also verify end-to-end Stage 3 behavior for [dou-jack 1.05], 1.15x, 0.9x (blocked) and Map v1.1 (allowed).
        let check_case = |version: &str, expect_allowed_at_95: bool| {
            let db2 = Database::open_in_memory().unwrap();
            db2.replace_skill_profiles(&[prof.clone()]).unwrap();
            db2.replace_top100_scores(&[PlayerScoreRecord {
                score_id: 1, beatmap_id: 8100, is_lazer: true, passed: true,
                mods_json: "[]".to_string(), rate_pct: 100,
                n320: 900, n300: 100, n200: 0, n100: 0, n50: 0, n_miss: 0,
                acc_305: 99.0, acc_320: 98.5, pp_official: Some(250.0),
                played_at: 1_700_000_000, is_top100: true,
            }]).unwrap();
            seed_bm(&db2, 8100, "stream", 120.0, 5.0, false, false, false);
            seed_bm(&db2, 8101, "stream", 120.0, 5.2, false, false, false);
            db2.upsert_light_cache_meta(&crate::db::CachedMapAnalysis {
                beatmap_id: 8101, beatmapset_id: 8101,
                title: "Song".to_string(), artist: "Art".to_string(),
                version: version.to_string(), creator: "M".to_string(),
                status: "ranked".to_string(), star_rating: 5.2, bpm: 160.0,
                total_length: 120, hit_length: 115,
                genre_id: 0, genre_name: String::new(), language_id: 0, language_name: String::new(),
                tags: String::new(), favourite_count: 0, play_count: 0,
                avg_nps: 10.0, peak_nps: 15.0, ln_percent: 0.0,
                chordjack_score: 0.0, speedjack_score: 0.0, stream_score: 80.0, tech_score: 0.0,
                style_label: "stream".to_string(), density_profile: Vec::new(),
            }).unwrap();
            db2.upsert_beatmap_rate_metrics(&BeatmapRateMetricsRecord {
                beatmap_id: 8101, rate_pct: 95, is_ranked_rate: false, rosu_sr: 4.5,
                rosu_pp_92: 100.0, rosu_pp_94: 110.0, rosu_pp_95: 120.0, rosu_pp_96: 130.0,
                rosu_pp_97: 140.0, rosu_pp_98: 150.0, rosu_pp_99: 160.0,
                is_vibro_at_rate: false, max_combo: 500, n_objects: 500, n_hold_notes: 0, is_convert: false,
            }).unwrap();
            let p2 = generate_warmup_plan(&db2, Some("stream")).unwrap();
            let found = p2.stages.iter().any(|s| s.stage == 3 && s.beatmap_id == 8101 && s.rate_pct == 95);
            assert_eq!(found, expect_allowed_at_95, "case '{version}' expected allowed={expect_allowed_at_95}, got {found}");
        };
        check_case("[dou-jack 1.05]", false);
        check_case("1.15x", false);
        check_case("0.9x", false);
        check_case("Map v1.1", true);
    }
}

