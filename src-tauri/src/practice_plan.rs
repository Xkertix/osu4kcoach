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

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct AdaptiveState {
    #[serde(default)]
    skill_dan_offset: HashMap<String, f64>,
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
    last_updated_at: i64,
}

fn adaptive_path(data_dir: &Path) -> std::path::PathBuf {
    data_dir.join("adaptive_training.json")
}

fn load_adaptive(data_dir: &Path) -> AdaptiveState {
    fs::read_to_string(adaptive_path(data_dir))
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

fn save_adaptive(data_dir: &Path, st: &AdaptiveState) {
    if let Ok(j) = serde_json::to_string(st) {
        let _ = fs::write(adaptive_path(data_dir), j);
    }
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

fn apply_block_overload_step(
    st: &mut AdaptiveState,
    key: String,
    skill: &str,
    accs: &[f64],
    target_acc: f64,
) -> bool {
    let step = compute_training_block_overload_step(accs, target_acc);
    let prev = st.applied_map_steps.get(&key).copied().unwrap_or(0.0);
    let diff = step - prev;
    if diff.abs() > 1e-6 {
        let cur = st.skill_dan_offset.get(skill).copied().unwrap_or(0.0);
        let next = (cur + diff).clamp(-0.60, 1.50);
        st.skill_dan_offset.insert(skill.to_string(), next);
        st.applied_map_steps.insert(key, step);
        true
    } else {
        false
    }
}

fn apply_adaptive_result(
    st: &mut AdaptiveState,
    key: String,
    skill: &str,
    delta_acc: f64,
    role: &str,
) -> bool {
    let step = adaptive_step_for_delta(delta_acc, role);
    let prev = st.applied_map_steps.get(&key).copied().unwrap_or(0.0);
    let diff = step - prev;
    if diff.abs() > 1e-6 {
        let cur = st.skill_dan_offset.get(skill).copied().unwrap_or(0.0);
        let next = (cur + diff).clamp(-0.60, 1.50);
        st.skill_dan_offset.insert(skill.to_string(), next);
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
    let mut st = load_adaptive(data_dir);
    let mut changed = false;
    for sess in &plan.sessions {
        for m in &sess.maps {
            if m.role != "focus" && m.role != "challenge" {
                continue;
            }
            let Some(best_acc) = scores
                .iter()
                .filter(|s| {
                    s.beatmap_id == m.beatmap_id
                        && s.passed
                        && s.acc_305 > 0.0
                        && s.rate_pct >= 100
                        && s.played_at >= min_ts
                        && !crate::player_profiler::has_disqualifying_mod(&s.mods_json)
                })
                .map(|s| s.acc_305)
                .reduce(f64::max)
            else {
                continue;
            };
            let key = format!("plan:{}:{}", plan.created_at, m.beatmap_id);
            if apply_adaptive_result(&mut st, key, &m.skill, best_acc - m.target_acc, &m.role) {
                changed = true;
            }
        }
    }
    if changed {
        st.last_updated_at = chrono::Utc::now().timestamp();
        save_adaptive(data_dir, &st);
    }
}

fn record_adaptive_from_fs(data_dir: &Path, db: &Database, plan: &FullSessionPlan) {
    let mut st = load_adaptive(data_dir);
    if st.fs_created_at <= 0 || st.fs_created_date != plan.created_date {
        return;
    }
    let min_ts = st.fs_created_at.saturating_sub(300);
    let scores = db.list_player_scores().unwrap_or_default();
    let mut changed = false;
    let mut focus_accs: Vec<f64> = Vec::new();
    let mut focus_target_acc: f64 = 96.0;
    for m in &plan.items {
        if m.role != "focus" && m.role != "push" {
            continue;
        }
        let Some(best_acc) = scores
            .iter()
            .filter(|s| {
                s.beatmap_id == m.beatmap_id
                    && s.passed
                    && s.acc_305 > 0.0
                    && s.rate_pct >= m.target_rate_pct
                    && s.played_at >= min_ts
                    && !crate::player_profiler::has_disqualifying_mod(&s.mods_json)
            })
            .map(|s| s.acc_305)
            .reduce(f64::max)
        else {
            continue;
        };
        if m.role == "focus" {
            focus_accs.push(best_acc);
            focus_target_acc = m.target_acc;
        } else {
            let key = format!("fs:{}:{}:{}", plan.created_date, m.beatmap_id, m.target_rate_pct);
            if apply_adaptive_result(&mut st, key, &m.skill, best_acc - m.target_acc, &m.role) {
                changed = true;
            }
        }
    }
    if !focus_accs.is_empty() {
        let bkey = format!("fsblock:{}:{}", plan.created_date, plan.focus_skill);
        if apply_block_overload_step(&mut st, bkey, &plan.focus_skill, &focus_accs, focus_target_acc) {
            changed = true;
        }
    }
    if changed {
        st.last_updated_at = chrono::Utc::now().timestamp();
        save_adaptive(data_dir, &st);
    }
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
    let mut st = load_adaptive(data_dir);
    let existed = adaptive_path(data_dir).exists();
    st.auto_score_ts.retain(|_, &mut ts| ts >= cutoff_prune);
    st.recent_fs_beatmapsets.retain(|_, &mut ts| ts >= now.saturating_sub(14 * 86_400));
    let mut changed = false;
    let mut recent: Vec<&PlayerScoreRecord> = scores
        .iter()
        .filter(|s| {
            s.score_id != 0 && s.passed && s.rate_pct >= 100 && s.played_at >= cutoff_30d
                && s.acc_305 >= 91.0 && !crate::player_profiler::has_disqualifying_mod(&s.mods_json)
        })
        .collect();
    recent.sort_by(|a, b| a.played_at.cmp(&b.played_at));
    for s in recent {
        let key = format!("auto:{}", s.score_id);
        if st.auto_score_ts.contains_key(&key) { continue; }
        let Some(bm) = bms_by_id.get(&s.beatmap_id) else { continue; };
        let Some(d) = dan_map.get(&(s.beatmap_id, s.rate_pct)).or_else(|| dan_map.get(&(s.beatmap_id, 100))) else { continue; };
        let (mut dv, is_ln, _) = resolve_dan_entry(d, bm.ln_ratio * 100.0);
        if d.rate_pct != s.rate_pct && s.rate_pct > 0 && d.rate_pct > 0 {
            dv = (dv + ((s.rate_pct - d.rate_pct) as f64) * 0.055).clamp(1.0, 20.0);
        }
        let Some(ref_dan) = (if is_ln { ln_ref } else { rc_ref }) else { continue; };
        if dv < ref_dan - 0.80 || dv > ref_dan + 1.50 { continue; }
        let sk = if is_ln {
            "ln".to_string()
        } else {
            let base = map_style_token(&bm.dominant_style, bm.ln_ratio * 100.0).unwrap_or("hybrid");
            crate::dan_engine::resolve_practice_style_override(base, bm.ln_ratio * 100.0, Some(d)).unwrap_or(base).to_string()
        };
        if !TRAINABLE_SKILLS.contains(&sk.as_str()) { continue; }
        let acc_for_dan = if is_ln {
            s.acc_305
        } else {
            let tot = s.n320 + s.n300 + s.n200 + s.n100 + s.n50 + s.n_miss;
            if tot > 0 {
                crate::player_profiler::compute_classic_acc_from_counts(s.n320, s.n300, s.n200, s.n100, s.n50, s.n_miss)
            } else { s.acc_305 }
        };
        let Some(credited) = crate::pp_push::credit_dan_pass_for_tile(dv, acc_for_dan, is_ln, if is_ln { None } else { Some(sk.as_str()) }) else { continue; };
        let m1k = crate::player_profiler::compute_misses_per_1k(s.n320, s.n300, s.n200, s.n100, s.n50, s.n_miss);
        let raw_nudge = ((credited - ref_dan) * 0.08).clamp(-0.06, 0.12);
        let nudge = if raw_nudge > 0.0 && m1k > 30.0 { 0.0 } else { raw_nudge };
        if nudge.abs() >= 0.005 {
            let cur = st.skill_dan_offset.get(&sk).copied().unwrap_or(0.0);
            st.skill_dan_offset.insert(sk, (cur + nudge).clamp(-0.60, 1.20));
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
) -> (PracticePlan, HashMap<String, f64>, HashMap<String, f64>) {
    let mut meta_by_id: HashMap<i64, &CachedMapAnalysis> = HashMap::with_capacity(all_meta.len());
    let mut sr100_by_id: HashMap<i64, f64> = HashMap::with_capacity(all_meta.len());
    for c in all_meta { meta_by_id.insert(c.beatmap_id, c); }
    for ((bmid, rate), m) in metrics_map { if *rate == 100 && m.rosu_sr > 0.0 { sr100_by_id.insert(*bmid, m.rosu_sr); } }
    let top100: Vec<PlayerScoreRecord> = scores.iter().filter(|s| s.is_top100).cloned().collect();
    let global_raw = compute_global_comfort(&top100, metrics_map);
    let mut passed_sorted: Vec<&PlayerScoreRecord> = scores.iter().filter(|s| s.passed).collect();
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
            }
        }
        if idx < 30 { *sk_recent30.entry(sk.clone()).or_insert(0) += 1; }
        if s.is_top100 { *sk_top100.entry(sk.clone()).or_insert(0) += 1; }
        if !vibro_or_gimmick_ids.contains(&s.beatmap_id) && sk != "sv" {
            if let Some(d) = dan_map.get(&(s.beatmap_id, s.rate_pct)).or_else(|| dan_map.get(&(s.beatmap_id, 100))) {
                let (mut dv, is_ln, _) = resolve_dan_entry(d, c.ln_percent);
                if dv > 0.0 {
                    if d.rate_pct != s.rate_pct && s.rate_pct > 0 && d.rate_pct > 0 {
                        dv = (dv + ((s.rate_pct - d.rate_pct) as f64) * 0.055).clamp(1.0, 20.0);
                    }
                    let acc_for_dan = if is_ln {
                        s.acc_305
                    } else {
                        let tot = s.n320 + s.n300 + s.n200 + s.n100 + s.n50 + s.n_miss;
                        if tot > 0 { crate::player_profiler::compute_classic_acc_from_counts(s.n320, s.n300, s.n200, s.n100, s.n50, s.n_miss) } else { s.acc_305 }
                    };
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
            }
        }
    }
    let base_rc_dan = if rc_dans.len() >= 5 { percentile(&mut rc_dans, 0.80) } else if !rc_dans.is_empty() { percentile(&mut rc_dans, 0.70) } else { (global_comfort_sr * 1.4).clamp(1.5, 14.0) };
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
    let base_ln_dan = if ln_dans.len() >= 5 { percentile(&mut ln_dans, 0.75) } else if !ln_dans.is_empty() { percentile(&mut ln_dans, 0.65) } else { (rc_dan - 1.5).max(1.5) };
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

    let mut diagnoses: Vec<SkillDiagnosis> = Vec::new();
    for sk in TRAINABLE_SKILLS {
        let is_ln = sk == "ln";
        let ref_dan = if is_ln { ln_dan } else { rc_dan };
        let mut srs = sk_srs.get(sk).cloned().unwrap_or_default();
        let mut dans: Vec<f64> = sk_dans.get(sk).map(|m| m.values().copied().collect()).unwrap_or_default();
        let (total_plays, recent_30_plays, recent_30d_plays, top100_plays) = (srs.len(), sk_recent30.get(sk).copied().unwrap_or(0), sk_recent_30d.get(sk).copied().unwrap_or(0), sk_top100.get(sk).copied().unwrap_or(0));
        let fam_avg_acc = if is_ln { ln_avg_acc } else { rc_avg_acc };
        let adapt_off = adaptive_opt.and_then(|st| st.skill_dan_offset.get(sk).copied()).unwrap_or(0.0).clamp(-0.60, 1.50);
        let rec_ref_acc = if is_ln { fam_avg_acc.clamp(94.5, 97.5) } else { fam_avg_acc.clamp(95.0, 98.0) };
        let rec_acc_nudge = sk_recent_acc.get(sk).filter(|(_, n)| *n >= 3).map(|(s, n)| ((s / *n as f64 - rec_ref_acc) * 0.08).clamp(-0.18, 0.22)).unwrap_or(0.0);
        let total_adapt = (adapt_off + rec_acc_nudge).clamp(-0.65, 1.55);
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
        let dan_gap = if total_plays == 0 { 0.0 } else { (ref_dan - comfort_dan).clamp(-1.0, 2.0) };
        let acc_gap = if total_plays == 0 { 0.0 } else { (fam_avg_acc - avg_acc).clamp(-3.0, 6.0) };
        let neglect = if total_plays == 0 { 4.5 } else if effective_exposure <= 2 { 6.0 } else if recent_30_plays == 0 && recent_30d_plays == 0 && top100_plays < 8 { 3.5 } else { 0.0 };
        let priority_score = dan_gap * 24.0 + acc_gap * 7.0 + neglect;
        let (dan_lbl, ref_lbl) = (dan_label_from_num(comfort_dan, is_ln), dan_label_from_num(ref_dan, is_ln));
        let reason = if total_plays == 0 {
            format!("Brak ocenionych gier w tym stylu \u{2013} warto czasem sprawdzi\u{0107} (ok. {dan_lbl}), ale priorytet maj\u{0105} zmierzone luki.")
        } else if dan_gap >= 0.30 {
            format!("Luka Dan: tu masz ok. {dan_lbl} vs Tw\u{00f3}j poziom {ref_lbl}.")
        } else if acc_gap >= 0.45 && total_plays >= 2 {
            let fam_tag = if is_ln { "LN" } else { "RC" };
            format!("Ni\u{017c}sza celno\u{015b}\u{0107} ({avg_acc:.1}% vs \u{015b}r. {fam_tag} {fam_avg_acc:.1}%) \u{2013} warto doszlifowa\u{0107}.")
        } else if effective_exposure <= 3 {
            format!("Ma\u{0142}o ograne ({top100_plays} Top 100, {recent_30_plays} ost. 30 gier, {recent_30d_plays} ost. 30 dni) \u{2013} dobra okazja podbi\u{0107} poziom.")
        } else if adapt_off <= -0.25 {
            format!("Mocny styl ({dan_lbl}, {avg_acc:.1}% acc) \u{2013} stabilizacja poziomu.")
        } else {
            format!("Mocny styl ({dan_lbl}, {avg_acc:.1}% acc) \u{2013} dalsze podnoszenie sufitu.")
        };
        let mut tags: Vec<String> = Vec::new();
        if adapt_off >= 0.05 {
            tags.push(format!("Adaptacja: +{adapt_off:.2} Dan"));
        } else if adapt_off <= -0.05 {
            tags.push(format!("Adaptacja: {adapt_off:.2} Dan"));
        }
        if rec_acc_nudge >= 0.05 {
            tags.push(format!("Forma 30d: +{rec_acc_nudge:.2} Dan"));
        } else if rec_acc_nudge <= -0.05 {
            tags.push(format!("Forma 30d: {rec_acc_nudge:.2} Dan"));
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
                let score = cand.quality - dist_pen - variety_pen;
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
            .and_then(|st| st.skill_dan_offset.get(focus_sk.as_str()).copied())
            .unwrap_or(0.0)
            .clamp(-0.60, 1.20);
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

fn load_saved_plan(path: &Path) -> Option<PracticePlan> { serde_json::from_str(&fs::read_to_string(path).ok()?).ok() }
fn save_plan(path: &Path, plan: &PracticePlan) { if let Ok(j) = serde_json::to_string(plan) { let _ = fs::write(path, j); } }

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
    let (mut style_by_id, mut lazer_ids, mut vibro_or_gimmick_ids, mut beatmaps_by_id) = (HashMap::new(), HashSet::new(), HashSet::new(), HashMap::new());
    if let Ok(bms) = state.db.list_beatmaps() {
        for bm in bms {
            style_by_id.insert(bm.beatmap_id, bm.dominant_style.clone());
            if bm.in_lazer_library { lazer_ids.insert(bm.beatmap_id); }
            if bm.is_vibro_base || bm.has_bpm_gimmick || bm.dominant_style.eq_ignore_ascii_case("sv") { vibro_or_gimmick_ids.insert(bm.beatmap_id); }
            beatmaps_by_id.insert(bm.beatmap_id, bm);
        }
    }
    let mut dan_map_cache = dan_map;
    let osu_cache_dir = state.data_dir.join("osu_cache");
    let real_dan_ov = crate::pp_push::compute_cached_dan_summary_with_cache(&state.db, &scores, &beatmaps_by_id, Some(&osu_cache_dir), &mut dan_map_cache);
    let dan_map = dan_map_cache;
    let adaptive = load_adaptive(&state.data_dir);
    let mut plan = build_practice_plan_with_adaptive(&scores, &metrics_map, &dan_map, &all_meta, &style_by_id, &lazer_ids, &vibro_or_gimmick_ids, clean_ov, now_utc, Some(&adaptive), real_dan_ov);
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
    let dismissed = state.db.get_dismissed_beatmap_ids().unwrap_or_default();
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
}

fn load_replay_analyzer_cue(db: &Database) -> Option<ReplayAnalyzerCue> {
    struct CueRow {
        off: f64, sd: f64, has_rd: bool, ca_j: String, cm_j: String,
        h1: f64, h2: f64, mash: f64, ln_sep: bool, holds: i64,
        lnh: Option<f64>, lnt: Option<f64>, acc: f64, pause_count: i64,
    }
    let conn = db.conn.lock().ok()?;
    let min_ts = chrono::Utc::now().timestamp() - 30 * 86_400;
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
    let all_rows: Vec<CueRow> = rows.flatten().collect();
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

    Some(ReplayAnalyzerCue {
        sample_plays: n,
        stamina_delta_acc: stam_delta,
        avg_offset_ms: off_sum / nf,
        avg_std_ms: std_sum / nf,
        weakest_col, weakest_col_acc, most_miss_col, most_miss_count,
        ln_sample_plays: ln_cnt, ln_head_avg_ms: ln_h, ln_tail_avg_ms: ln_t,
        avg_unmatched_pct: mash_sum / nf,
        stamina_nudge_active: !stam_deltas.is_empty() && stam_delta <= -0.9,
        ln_release_nudge_active: ln_cnt >= 10 && ln_t <= -5.0 && (ln_t - ln_h) <= -4.0,
        mashing_nudge_active: (mash_sum / nf) >= 1.5,
    })
}
fn load_saved_fs(p: &Path) -> Option<FullSessionPlan> { serde_json::from_str(&fs::read_to_string(p).ok()?).ok() }
fn save_fs(p: &Path, pl: &FullSessionPlan) { if let Ok(j) = serde_json::to_string(pl) { let _ = fs::write(p, j); } }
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
) -> Option<(FullSessionItem, bool)> {
    // 1. Exact focus skill (respecting 14d history, then relaxing length, then relaxing 14d history)
    if let Some(it) = pick_fs_budget_with_ids("weakness", "focus", w_tacc, 100, Some(fsk), wln, wt, sk_sr, None, used_hist, used_ids, dism, blocked, meta, styles, sr100, dans, lazer, rows, sd, min_len, max_len, max_e, ideal, statuses, stamina_nudge, skill_dans, skill_srs)
        .or_else(|| if min_len > 65 { pick_fs_budget_with_ids("weakness", "focus", w_tacc, 100, Some(fsk), wln, wt, sk_sr, None, used_hist, used_ids, dism, blocked, meta, styles, sr100, dans, lazer, rows, sd, 65, max_len, max_e, ideal, statuses, stamina_nudge, skill_dans, skill_srs) } else { None })
        .or_else(|| pick_fs_budget_with_ids("weakness", "focus", w_tacc, 100, Some(fsk), wln, (wt - 0.35).max(1.0), (sk_sr - 0.20).max(1.2), None, used_cur, used_ids, dism, blocked, meta, styles, sr100, dans, lazer, rows, sd, 65, max_len, max_e, ideal, statuses, stamina_nudge, skill_dans, skill_srs))
    {
        return Some((it, false));
    }
    // 2. Related-style fallback within the same TRENING Dan window (avoids dumping rare styles into Finisher)
    for (ri, &rel) in related_skills_for(fsk).iter().enumerate() {
        let rel_ln = rel == "ln";
        let rel_d = skill_dans.get(rel).copied().unwrap_or(wt).min(wt + 0.10);
        let rel_sr = skill_srs.get(rel).copied().unwrap_or(sk_sr);
        let rsd = sd.wrapping_add(53 * (ri + 1));
        if let Some(it) = pick_fs_budget_with_ids("weakness", "focus", w_tacc, 100, Some(rel), rel_ln, rel_d, rel_sr, None, used_hist, used_ids, dism, blocked, meta, styles, sr100, dans, lazer, rows, rsd, 65, max_len, max_e, ideal, statuses, stamina_nudge, skill_dans, skill_srs)
            .or_else(|| pick_fs_budget_with_ids("weakness", "focus", w_tacc, 100, Some(rel), rel_ln, rel_d, rel_sr, None, used_cur, used_ids, dism, blocked, meta, styles, sr100, dans, lazer, rows, rsd, 65, max_len, max_e, ideal, statuses, stamina_nudge, skill_dans, skill_srs))
        {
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
    pick_weakness_with_related_ids(
        fsk, wln, w_tacc, wt, sk_sr, used_hist, used_cur, &empty_ids,
        dism, blocked, meta, styles, sr100, dans, lazer, rows, sd, min_len, max_len,
        max_e, ideal, statuses, stamina_nudge, skill_dans, skill_srs,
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

fn is_already_rated_or_marathon(version: &str, title: &str) -> bool {
    let v = version.to_ascii_lowercase();
    let t = title.to_ascii_lowercase();
    for pat in [
        "marathon", "x1.1", "x1.2", "x1.3", "x1.4", "x1.5",
        "1.1x", "1.2x", "1.3x", "1.4x", "1.5x",
    ] {
        if v.contains(pat) || t.contains(pat) {
            return true;
        }
    }
    false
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
    let mut pool: Vec<(f64, FullSessionItem)> = Vec::new();
    for w in [0.0_f64, 0.50, 1.05, 1.75] {
        for c in meta {
            if Some(c.beatmap_id) == excl || used_ids.contains(&c.beatmap_id) || c.title.trim().is_empty() { continue; }
            if c.beatmapset_id > 0 && used.contains(&c.beatmapset_id) { continue; }
            if dism.contains(&c.beatmap_id) || blocked.contains(&c.beatmap_id) { continue; }
            if c.title.to_ascii_lowercase().contains("vibro") || c.version.to_ascii_lowercase().contains("vibro") { continue; }
            let eff_st = statuses.get(&c.beatmap_id).filter(|s| !s.is_empty()).map(|s| s.as_str()).unwrap_or(c.status.as_str());
            let eff_st_low = eff_st.to_ascii_lowercase();
            let is_ranked = matches!(eff_st_low.as_str(), "ranked" | "approved" | "1" | "2");
            let is_loved = matches!(eff_st_low.as_str(), "loved" | "4");
            if !is_ranked && !is_loved { continue; }
            if c.total_length < min_len || c.total_length > max_len { continue; }
            // Hard brake on uprated Push charts: no marathons, no stacking rate, no high-BPM boost.
            if rp > 100 {
                if c.total_length > 195 { continue; }
                if c.bpm > 230.0 || c.bpm * ((rp as f64) / 100.0) > 245.0 { continue; }
                if is_already_rated_or_marathon(&c.version, &c.title) { continue; }
            }
            let est = fs_est_secs(c.total_length, rp);
            if let Some(max_e) = max_est_secs {
                if est > max_e { continue; }
            }
            if c.bpm * ((rp as f64) / 100.0) > 275.0 { continue; }
            let sk = classify_skill_with_dan(c, styles.get(&c.beatmap_id).map(|x| x.as_str()), dans.get(&(c.beatmap_id, rp)).or_else(|| dans.get(&(c.beatmap_id, 100))));
            if sk == "sv" { continue; }
            if let Some(req) = req_sk {
                if sk != req || (!want_ln && c.ln_percent > (if w < 0.8 { 28.0 } else { 36.0 })) { continue; }
            } else if !want_ln && c.ln_percent > 28.0 { continue; }
            let sr = sr100.get(&c.beatmap_id).copied().unwrap_or(c.star_rating);
            if sr <= 0.5 { continue; }
            let style_sr_opt = skill_srs.get(&sk).copied();
            let already_rated = is_already_rated_or_marathon(&c.version, &c.title);
            // Very loose SR safety fuse ONLY to catch extreme dan-calc underestimates (never drives sorting/selection).
            if blk == "finisher" {
                let base_sr = style_sr_opt.unwrap_or(fb_sr);
                if sr > base_sr + 0.95 { continue; }
            } else if blk == "weakness" {
                let base_sr = style_sr_opt.unwrap_or(fb_sr);
                if sr > base_sr + 0.95 { continue; }
            } else if blk == "push" {
                let base_sr = style_sr_opt.unwrap_or(fb_sr - 0.50);
                if sr > base_sr + 1.00 { continue; }
            }
            let rsh = if rp > 100 { ((rp - 100) as f64) * 0.055 } else { 0.0 };
            let di = dans.get(&(c.beatmap_id, 100)).map(|d| resolve_dan_entry(d, c.ln_percent));
            let (dv_o, is_ln, dlbl) = match di {
                Some((v, l, n)) => {
                    let lbl = if rp > 100 { dan_label_from_num(v + rsh, l) } else { n };
                    (Some(v + rsh), l, Some(lbl))
                }
                None => (None, sk == "ln", None),
            };
            let sk_c_opt = skill_dans.get(&sk).copied();
            let eff_tdan = if blk == "push" {
                sk_c_opt
                    .map(|sk_c| (sk_c + 0.65).min(tdan))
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
                        if dv > sk_c + extra_cap { continue; }
                        if dv > tdan + 0.55 { continue; }
                        // Keep PUSH strictly above TRENING upper bound (sk_c + 0.30).
                        if dv < sk_c + 0.35 { continue; }
                    } else if blk == "weakness" {
                        // Purely Dan-based ceiling so Training (96%) never enters Push territory (+0.30..+0.85 Dan).
                        if dv > sk_c + 0.30 { continue; }
                        if already_rated && dv > sk_c + 0.15 { continue; }
                    } else if blk == "finisher" {
                        if dv > sk_c - 0.10 { continue; }
                        if dv > eff_tdan + 0.15 { continue; }
                    }
                }
                if (want_ln && !is_ln && c.ln_percent < 45.0) || (!want_ln && is_ln && c.ln_percent >= 45.0) || (dv - eff_tdan).abs() > 0.45 + w { continue; }
                (dv - eff_tdan).abs() * 22.0
            } else {
                let adj = sr * ((rp as f64) / 100.0).powf(0.85);
                if (adj - fb_sr).abs() > 0.65 + w { continue; }
                (adj - fb_sr).abs() * 20.0 + 8.0
            };
            let len_pen = match ideal_est_secs {
                Some(ideal) => ((est - ideal).abs() / 60.0) * 3.5,
                None => 0.0,
            };
            let ok = rows.iter().any(|&(id, r, _)| id == c.beatmap_id && r >= rp);
            let in_l = lazer.contains(&c.beatmap_id);
            let stam_bonus = if stamina_nudge && (blk == "push" || blk == "finisher") {
                if c.total_length >= 180 { 8.5 }
                else if c.total_length >= 140 { 6.0 }
                else if c.total_length < 110 { -4.0 }
                else { 0.0 }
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
            pool.push((q - pen - len_pen, FullSessionItem {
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
            }));
        }
        if !pool.is_empty() {
            pool.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
            let n = pool.len().min(if blk == "finisher" { 24 } else if ideal_est_secs.is_some() { 4 } else { 8 });
            return Some(pool.into_iter().nth(seed % n).unwrap().1);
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
    let dism = db.get_dismissed_beatmap_ids().unwrap_or_default();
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

pub fn get_or_build_full_session(state: &AppState, len: Option<String>, ov_in: Option<String>, force: bool) -> Result<FullSessionPlan, String> {
    get_or_build_full_session_inner(&state.data_dir, &state.db, len, ov_in, force)
}

fn get_or_build_full_session_inner(data_dir: &Path, db: &Database, len: Option<String>, ov_in: Option<String>, force: bool) -> Result<FullSessionPlan, String> {
    let path = data_dir.join("full_session.json");
    let today = chrono::Local::now().format("%Y-%m-%d").to_string();
    let mode = norm_len(len.as_deref());
    let ov = ov_in.as_deref().map(|s| s.trim().to_ascii_lowercase()).filter(|s| TRAINABLE_SKILLS.contains(&s.as_str()));
    let prev_saved = load_saved_fs(&path);
    if let Some(ref prev_fs) = prev_saved { record_adaptive_from_fs(data_dir, db, prev_fs); }
    sync_adaptive_from_all_scores(data_dir, db);
    if !force {
        if let Some(mut s) = prev_saved.clone() {
            if s.created_date == today && s.length_mode == mode && s.focus_override == ov && !s.items.is_empty() && !s.priorities.is_empty() {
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
    let mut adaptive = load_adaptive(data_dir);
    adaptive.recent_fs_beatmapsets.retain(|_, &mut ts| ts >= now.saturating_sub(14 * 86_400));
    let replay_cue = load_replay_analyzer_cue(db);
    let stamina_nudge = replay_cue.as_ref().is_some_and(|c| c.stamina_nudge_active);
    let scores = db.list_player_scores().unwrap_or_default();
    let mut mmap = HashMap::new();
    for m in db.list_all_beatmap_rate_metrics().unwrap_or_default() { mmap.insert((m.beatmap_id, m.rate_pct), m); }
    let (meta, dism, rows, sr100, mut dans, styles, lazer, blocked) = load_fs_ctx_db(db)?;
    let mut beatmaps_by_id = HashMap::new();
    let mut statuses: HashMap<i64, String> = HashMap::new();
    if let Ok(bms) = db.list_beatmaps() {
        for bm in bms {
            if !bm.ranked_status.is_empty() { statuses.insert(bm.beatmap_id, bm.ranked_status.clone()); }
            beatmaps_by_id.insert(bm.beatmap_id, bm);
        }
    }
    let osu_cache_dir = data_dir.join("osu_cache");
    let real_dan_ov = crate::pp_push::compute_cached_dan_summary_with_cache(db, &scores, &beatmaps_by_id, Some(&osu_cache_dir), &mut dans);
    let (dp, skill_dans, skill_srs) = build_practice_plan_with_maps(&scores, &mmap, &dans, &meta, &styles, &lazer, &blocked, ov.clone(), now, Some(&adaptive), real_dan_ov);
    let prev_focus = prev_saved.as_ref().map(|s| s.focus_skill.clone());
    let mut rotated_reason: Option<String> = None;
    let fsk = if let Some(ref forced) = ov {
        forced.clone()
    } else if dp.priorities.is_empty() {
        "stream".to_string()
    } else {
        let last_sk = adaptive.last_fs_skills.last().map(|s| s.as_str());
        let avoid_sk = if force { prev_focus.as_deref().or(last_sk) } else { last_sk };
        let has_measured = dp.priorities.iter().any(|x| x.total_plays > 0);
        let chosen = dp.priorities.iter().enumerate().min_by_key(|(idx, p)| {
            let is_empty = has_measured && p.total_plays == 0;
            let is_av = avoid_sk == Some(p.skill.as_str());
            let rec_pen = adaptive.last_fs_skills.iter().rev().position(|s| s == &p.skill).map(|pos| 4usize.saturating_sub(pos)).unwrap_or(0);
            (if is_empty { 1000 } else { 0 }) + (if is_av { 100 } else { 0 }) + rec_pen * 10 + *idx
        }).map(|(_, p)| p.skill.clone()).unwrap_or_else(|| dp.priorities[0].skill.clone());
        if avoid_sk.is_some() && avoid_sk != Some(chosen.as_str()) {
            rotated_reason = Some(format!("Rotacja: dzi\u{015b} {} (bez powt\u{00f3}rki stylu i mapset\u{00f3}w z ost. 14 dni).", skill_pretty_label(&chosen)));
        }
        chosen
    };
    let wln = fsk == "ln";
    let bdan = if wln { dp.ln_dan } else { dp.rc_dan };
    let fs_adapt = adaptive.skill_dan_offset.get(&fsk).copied().unwrap_or(0.0).clamp(-0.60, 1.20);
    let sk_d = dp.priorities.iter().find(|p| p.skill == fsk).map(|p| p.comfort_dan).unwrap_or(bdan + fs_adapt);
    let sk_sr = dp.priorities.iter().find(|p| p.skill == fsk).map(|p| p.comfort_sr).unwrap_or((dp.global_comfort_sr + fs_adapt * 0.42).max(1.2));
    let w_tacc = ((96.0 + fs_adapt * 0.8).clamp(95.2, 97.5) * 2.0).round() / 2.0;
    let p_tacc = ((94.0 + fs_adapt * 1.0).clamp(93.0, 96.5) * 2.0).round() / 2.0;
    let p_dan = (bdan.max(sk_d) + (0.75 + fs_adapt * 0.30).clamp(0.45, 1.35)).min(bdan + 1.15);
    let p_sr = dp.global_comfort_sr.max(sk_sr) + (0.50 + fs_adapt * 0.20).clamp(0.25, 0.90);
    let target_total = fs_target_secs(mode);
    let ((min_w, max_w), (min_p, max_p), (min_f, max_f)) = fs_block_limits(mode);
    let (target_w, target_p) = (target_total * 0.45, target_total * 0.35);
    let base_max_len: i64 = if mode == "short" { 240 } else if mode == "long" { 360 } else { 290 };
    let base_min_len: i64 = if mode == "short" { 65 } else { 95 };
    let push_min_len: i64 = if mode == "short" { 90 } else if mode == "long" { 135 } else { 115 };
    let mut used_cur: HashSet<i64> = HashSet::new();
    let mut used_hist: HashSet<i64> = adaptive.recent_fs_beatmapsets.keys().copied().collect();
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
            max_e, ideal, &statuses, stamina_nudge, &skill_dans, &skill_srs,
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
        let picked = pick_fs_budget_with_ids("push", "push", p_tacc, rp, ps, wln, p_dan, p_sr, None, &used_hist, &used_ids, &dism, &blocked, &meta, &styles, &sr100, &dans, &lazer, &rows, sd1, push_min_len, base_max_len, max_e, ideal, &statuses, stamina_nudge, &skill_dans, &skill_srs)
            .or_else(|| pick_fs_budget_with_ids("push", "push", p_tacc, rp, ps, wln, p_dan, p_sr, None, &used_hist, &used_ids, &dism, &blocked, &meta, &styles, &sr100, &dans, &lazer, &rows, sd1, 90, base_max_len, max_e, ideal, &statuses, stamina_nudge, &skill_dans, &skill_srs))
            .or_else(|| pick_fs_budget_with_ids("push", "push", p_tacc, 100, None, wln, p_dan, p_sr, None, &used_hist, &used_ids, &dism, &blocked, &meta, &styles, &sr100, &dans, &lazer, &rows, sd2, push_min_len, base_max_len, max_e, ideal, &statuses, stamina_nudge, &skill_dans, &skill_srs))
            .or_else(|| pick_fs_budget_with_ids("push", "push", p_tacc, 100, None, wln, p_dan, p_sr, None, &used_cur, &used_ids, &dism, &blocked, &meta, &styles, &sr100, &dans, &lazer, &rows, sd2, 65, base_max_len, max_e, ideal, &statuses, stamina_nudge, &skill_dans, &skill_srs));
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
        let picked = pick_fs_budget_with_ids("finisher", "finisher", 97.0, 100, None, wln, fin_tdan, (dp.global_comfort_sr.min(sk_sr) - 0.25).max(1.2), None, &used_hist, &used_ids, &dism, &blocked, &meta, &styles, &sr100, &dans, &lazer, &rows, sd, min_len, fin_max_len, max_e, ideal, &statuses, stamina_nudge, &skill_dans, &skill_srs)
            .or_else(|| if min_len > 65 { pick_fs_budget_with_ids("finisher", "finisher", 97.0, 100, None, wln, fin_tdan, (dp.global_comfort_sr.min(sk_sr) - 0.25).max(1.2), None, &used_hist, &used_ids, &dism, &blocked, &meta, &styles, &sr100, &dans, &lazer, &rows, sd, 65, fin_max_len, max_e, ideal, &statuses, stamina_nudge, &skill_dans, &skill_srs) } else { None })
            .or_else(|| pick_fs_budget_with_ids("finisher", "finisher", 97.0, 100, None, wln, fin_tdan, (dp.global_comfort_sr.min(sk_sr) - 0.25).max(1.2), None, &used_cur, &used_ids, &dism, &blocked, &meta, &styles, &sr100, &dans, &lazer, &rows, sd, 65, fin_max_len, max_e, ideal, &statuses, stamina_nudge, &skill_dans, &skill_srs));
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
                max_e, ideal, &statuses, stamina_nudge, &skill_dans, &skill_srs,
            )
        } else if cur_p < hard_max_p {
            pick_fs_budget_with_ids("push", "push", p_tacc, 100, None, wln, p_dan, p_sr, None, &used_hist, &used_ids, &dism, &blocked, &meta, &styles, &sr100, &dans, &lazer, &rows, sd.wrapping_add(5), 65, base_max_len, max_e, ideal, &statuses, stamina_nudge, &skill_dans, &skill_srs)
                .map(|it| (it, false))
        } else if cur_f < hard_max_f {
            pick_fs_budget_with_ids("finisher", "finisher", 97.0, 100, None, wln, fin_tdan, (dp.global_comfort_sr.min(sk_sr) - 0.25).max(1.2), None, &used_cur, &used_ids, &dism, &blocked, &meta, &styles, &sr100, &dans, &lazer, &rows, sd.wrapping_add(7), 65, fin_max_len, max_e, ideal, &statuses, stamina_nudge, &skill_dans, &skill_srs)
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
    let focus_backfill_note = if related_w_cnt > 0 {
        Some(format!("+{related_w_cnt} uzup. pokrewnym stylem"))
    } else {
        None
    };
    if ov.is_none() {
        adaptive.last_fs_skills.push(fsk.clone());
        if adaptive.last_fs_skills.len() > 4 { let d = adaptive.last_fs_skills.len() - 4; adaptive.last_fs_skills.drain(0..d); }
    }
    for it in &items { if it.beatmapset_id > 0 { adaptive.recent_fs_beatmapsets.insert(it.beatmapset_id, now); } }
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
    let (meta, dism, rows, sr100, dans, styles, lazer, blocked) = load_fs_ctx(state)?;
    let mut statuses: HashMap<i64, String> = HashMap::new();
    if let Ok(bms) = state.db.list_beatmaps() { for bm in bms { if !bm.ranked_status.is_empty() { statuses.insert(bm.beatmap_id, bm.ranked_status); } } }
    let bdan = if wln { pl.ln_dan } else { pl.rc_dan };
    let td = dans.get(&(old.beatmap_id, 100)).map(|d| resolve_dan_entry(d, old.ln_percent).0 + if old.target_rate_pct > 100 { ((old.target_rate_pct - 100) as f64) * 0.055 } else { 0.0 }).unwrap_or_else(|| if old.block == "push" { bdan + 0.75 } else if old.block == "finisher" { ((if old.ln_percent >= 25.0 { pl.ln_dan } else { bdan }) - 0.35).max(1.5) } else { bdan });
    let fb_sr = old.rosu_sr * ((old.target_rate_pct as f64) / 100.0).powf(0.85);
    let seed = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos() as usize).unwrap_or(0);
    let max_len = if old.block == "finisher" { 210 } else if pl.length_mode == "long" { 360 } else if pl.length_mode == "short" { 240 } else { 290 };
    let min_len = if old.block == "push" { if pl.length_mode == "short" { 90 } else if pl.length_mode == "long" { 135 } else { 115 } } else { 65 };
    let reroll_stamina = load_replay_analyzer_cue(&state.db).is_some_and(|c| c.stamina_nudge_active);
    let skill_dans: HashMap<String, f64> = pl.priorities.iter().map(|p| (p.skill.clone(), p.comfort_dan)).collect();
    let skill_srs: HashMap<String, f64> = pl.priorities.iter().map(|p| (p.skill.clone(), p.comfort_sr)).collect();
    let rep = pick_fs_budget_with_ids(&old.block, &old.role, old.target_acc, old.target_rate_pct, rsk, wln, td, fb_sr, Some(beatmap_id), &used, &used_ids, &dism, &blocked, &meta, &styles, &sr100, &dans, &lazer, &rows, seed, min_len, max_len, None, None, &statuses, reroll_stamina, &skill_dans, &skill_srs)
        .or_else(|| pick_fs_budget_with_ids(&old.block, &old.role, old.target_acc, old.target_rate_pct, rsk, wln, td, fb_sr, Some(beatmap_id), &used, &used_ids, &dism, &blocked, &meta, &styles, &sr100, &dans, &lazer, &rows, seed, 65, max_len, None, None, &statuses, reroll_stamina, &skill_dans, &skill_srs))
        .ok_or_else(|| "Brak innej pasuj\u{0105}cej mapy.".to_string())?;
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
        dans.insert((2, 100), mk_dan_rec(2, 11.2, "alpha+"));
        let mut skill_dans = HashMap::new();
        skill_dans.insert("js".to_string(), 11.0);

        let picked = pick_fs_budget_with_skills(
            "push", "push", 94.0, 105, Some("js"), false, 11.5, 5.8,
            None, &HashSet::new(), &HashSet::new(), &HashSet::new(),
            &meta, &styles, &HashMap::new(), &dans, &HashSet::new(), &[], 0,
            90, 290, None, None, &HashMap::new(), false, &skill_dans, &HashMap::new(),
        ).expect("should pick Clean JS");

        assert_eq!(picked.beatmap_id, 2);
        // 11.2 + (5 * 0.055) = 11.475 -> RC Alpha++
        assert_eq!(picked.dan_label.as_deref(), Some("RC Alpha++"));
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

        // Single-map sample >= target -> capped +0.12 step
        assert!(apply_block_overload_step(&mut st, "fsblock:2026-12-27:js".into(), "js", &[96.8], 96.0));
        assert!((st.skill_dan_offset["js"] - 0.26).abs() < 1e-6);

        // Borderline 94.5%..95.9% -> hold (0.0)
        assert_eq!(compute_training_block_overload_step(&[94.8, 95.4, 95.8], 96.0), 0.0);

        // Below 94.5% -> gentle -0.08 step back
        assert!(apply_block_overload_step(&mut st, "fsblock:2026-12-28:js".into(), "js", &[93.8, 94.1, 94.3], 96.0));
        assert!((st.skill_dan_offset["js"] - 0.18).abs() < 1e-6);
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
}