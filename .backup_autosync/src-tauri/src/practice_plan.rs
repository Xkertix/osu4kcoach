use crate::db::{
    BeatmapCacheMeta, BeatmapRateMetricsRecord, CachedMapAnalysis, DanEstimateRecord, Database,
    PlayerScoreRecord,
};
use crate::pp_push::{compute_global_comfort, pretty_dan_name};
use crate::AppState;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

const TRAINABLE_SKILLS: [&str; 7] = ["stream", "js", "hs", "cj", "speedjack", "tech", "ln"];
const CURRENT_PLAN_VERSION: u32 = 2;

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
    let tier = lvl.round().clamp(1.0, if is_ln { 16.0 } else { 20.0 }) as i32;
    let base = if is_ln {
        match tier {
            1 => "1st", 2 => "2nd", 3 => "3rd", 4 => "4th", 5 => "5th", 6 => "6th", 7 => "7th",
            8 => "8th", 9 => "9th", 10 => "10th", 11 => "Yoake", 12 => "Yuugure",
            13 => "Yoru", 14 => "Yami", 15 => "Yume", _ => "Yokaze",
        }
    } else {
        match tier {
            1 => "1st", 2 => "2nd", 3 => "3rd", 4 => "4th", 5 => "5th", 6 => "6th", 7 => "7th",
            8 => "8th", 9 => "9th", 10 => "10th", 11 => "Alpha", 12 => "Beta", 13 => "Gamma",
            14 => "Delta", 15 => "Epsilon", 16 => "Zeta", 17 => "Eta", 18 => "Theta", 19 => "Iota", _ => "Kappa",
        }
    };
    format!("{} {}", if is_ln { "LN" } else { "RC" }, base)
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

#[allow(clippy::too_many_arguments)]
pub fn build_practice_plan_from_data(
    scores: &[PlayerScoreRecord], metrics_map: &HashMap<(i64, i32), BeatmapRateMetricsRecord>,
    dan_map: &HashMap<(i64, i32), DanEstimateRecord>, all_meta: &[CachedMapAnalysis],
    style_by_id: &HashMap<i64, String>, lazer_ids: &HashSet<i64>,
    vibro_or_gimmick_ids: &HashSet<i64>, focus_override: Option<String>, now_utc: i64,
) -> PracticePlan {
    let mut meta_by_id: HashMap<i64, &CachedMapAnalysis> = HashMap::with_capacity(all_meta.len());
    let mut sr100_by_id: HashMap<i64, f64> = HashMap::with_capacity(all_meta.len());
    for c in all_meta { meta_by_id.insert(c.beatmap_id, c); }
    for ((bmid, rate), m) in metrics_map { if *rate == 100 && m.rosu_sr > 0.0 { sr100_by_id.insert(*bmid, m.rosu_sr); } }
    let top100: Vec<PlayerScoreRecord> = scores.iter().filter(|s| s.is_top100).cloned().collect();
    let global_raw = compute_global_comfort(&top100, metrics_map);
    let mut passed_sorted: Vec<&PlayerScoreRecord> = scores.iter().filter(|s| s.passed).collect();
    passed_sorted.sort_by(|a, b| b.played_at.cmp(&a.played_at).then(b.score_id.cmp(&a.score_id)));

    let (mut all_srs, mut rc_dans, mut ln_dans) = (Vec::new(), Vec::new(), Vec::new());
    let (mut acc_sum, mut acc_cnt) = (0.0, 0usize);
    let (mut sk_srs, mut sk_dans): (HashMap<String, Vec<f64>>, HashMap<String, Vec<f64>>) = (HashMap::new(), HashMap::new());
    let mut sk_acc: HashMap<String, (f64, usize)> = HashMap::new();
    let (mut sk_recent30, mut sk_top100): (HashMap<String, usize>, HashMap<String, usize>) = (HashMap::new(), HashMap::new());
    let played_ids: HashSet<i64> = scores.iter().map(|s| s.beatmap_id).collect();

    for (idx, s) in passed_sorted.iter().enumerate() {
        let Some(c) = meta_by_id.get(&s.beatmap_id) else { continue };
        let sr = metrics_map.get(&(s.beatmap_id, s.rate_pct)).or_else(|| metrics_map.get(&(s.beatmap_id, 100))).map(|m| m.rosu_sr).filter(|v| *v > 0.0).unwrap_or(c.star_rating);
        if sr <= 0.0 { continue; }
        all_srs.push(sr);
        if s.acc_305 > 0.0 { acc_sum += s.acc_305; acc_cnt += 1; }
        let sk = classify_skill(c, style_by_id.get(&s.beatmap_id).map(|x| x.as_str()));
        sk_srs.entry(sk.clone()).or_default().push(sr);
        if s.acc_305 > 0.0 { let e = sk_acc.entry(sk.clone()).or_insert((0.0, 0)); e.0 += s.acc_305; e.1 += 1; }
        if idx < 30 { *sk_recent30.entry(sk.clone()).or_insert(0) += 1; }
        if s.is_top100 { *sk_top100.entry(sk.clone()).or_insert(0) += 1; }
        if let Some(d) = dan_map.get(&(s.beatmap_id, s.rate_pct)).or_else(|| dan_map.get(&(s.beatmap_id, 100))) {
            let (dv, is_ln, _) = resolve_dan_entry(d, c.ln_percent);
            if dv > 0.0 {
                sk_dans.entry(sk.clone()).or_default().push(dv);
                if s.is_top100 { if is_ln { ln_dans.push(dv); } else { rc_dans.push(dv); } }
            }
        }
    }
    let global_comfort_sr = if global_raw > 0.0 { global_raw } else if !all_srs.is_empty() { percentile(&mut all_srs, 0.55) } else { 2.5 };
    let rc_dan = if !rc_dans.is_empty() { percentile(&mut rc_dans, 0.60) } else { (global_comfort_sr * 1.4).clamp(1.5, 14.0) };
    let ln_dan = if !ln_dans.is_empty() { percentile(&mut ln_dans, 0.60) } else { (rc_dan - 1.5).max(1.5) };
    let global_avg_acc = if acc_cnt > 0 { acc_sum / acc_cnt as f64 } else { 95.5 };

    // Build clean candidate pool first using REAL beatmaps.dominant_style
    struct Cand<'a> { meta: &'a CachedMapAnalysis, sr: f64, dan_raw: Option<f64>, dan_label: Option<String>, is_ln_dan: bool, skill: String, played: bool, in_lazer: bool, quality: f64 }
    let mut cands: Vec<Cand<'_>> = Vec::with_capacity(all_meta.len() / 2);
    let mut skill_pool_counts: HashMap<String, usize> = HashMap::new();
    for c in all_meta {
        if c.title.trim().is_empty() || vibro_or_gimmick_ids.contains(&c.beatmap_id) || c.title.to_ascii_lowercase().contains("vibro") || c.version.to_ascii_lowercase().contains("vibro") { continue; }
        let st = c.status.to_ascii_lowercase();
        if !matches!(st.as_str(), "ranked" | "approved" | "loved" | "1" | "2" | "4") || c.total_length < 65 || c.total_length > 290 || c.bpm > 275.0 { continue; }
        let skill = classify_skill(c, style_by_id.get(&c.beatmap_id).map(|x| x.as_str()));
        if skill == "sv" { continue; }
        let sr = sr100_by_id.get(&c.beatmap_id).copied().unwrap_or(c.star_rating);
        if sr <= 0.5 { continue; }
        *skill_pool_counts.entry(skill.clone()).or_insert(0) += 1;
        let dan_info = dan_map.get(&(c.beatmap_id, 100)).map(|d| resolve_dan_entry(d, c.ln_percent));
        let (dan_raw, is_ln_dan, dan_label) = match dan_info { Some((v, lnf, lbl)) => (Some(v), lnf, Some(lbl)), None => (None, skill == "ln", None) };
        let (played, in_lazer) = (played_ids.contains(&c.beatmap_id), lazer_ids.contains(&c.beatmap_id));
        let quality = ((c.play_count.max(1) as f64).log10() * 4.0).min(24.0) + if played { -28.0 } else { 14.0 } + if in_lazer { 6.0 } else { 0.0 } + if dan_raw.is_some() { 8.0 } else { 0.0 };
        cands.push(Cand { meta: c, sr, dan_raw, dan_label, is_ln_dan, skill, played, in_lazer, quality });
    }

    let mut diagnoses: Vec<SkillDiagnosis> = Vec::new();
    for sk in TRAINABLE_SKILLS {
        let is_ln = sk == "ln";
        let ref_dan = if is_ln { ln_dan } else { rc_dan };
        let mut srs = sk_srs.get(sk).cloned().unwrap_or_default();
        let mut dans = sk_dans.get(sk).cloned().unwrap_or_default();
        let (total_plays, recent_30_plays, top100_plays) = (srs.len(), sk_recent30.get(sk).copied().unwrap_or(0), sk_top100.get(sk).copied().unwrap_or(0));
        let comfort_sr = if total_plays >= 3 { percentile(&mut srs, 0.60) } else if total_plays > 0 { 0.5 * percentile(&mut srs, 0.60) + 0.5 * (global_comfort_sr - 0.30) } else { (global_comfort_sr - 0.35).max(1.5) };
        let raw_dan_est = if dans.len() >= 3 { percentile(&mut dans, 0.60) } else if !dans.is_empty() { 0.55 * percentile(&mut dans, 0.60) + 0.45 * (ref_dan - 0.45) } else { (ref_dan - 0.65).max(1.5) };
        // Guard against 1-2 low-level scores dragging a skill's target Dan below warm-up level
        let comfort_dan = if dans.len() < 5 { raw_dan_est.max((ref_dan - 0.90).max(1.5)) } else { raw_dan_est.max((ref_dan - 1.35).max(1.5)) };
        let avg_acc = sk_acc.get(sk).filter(|(_, n)| *n > 0).map(|(s, n)| s / *n as f64).unwrap_or(global_avg_acc);
        let effective_exposure = top100_plays.max(recent_30_plays);
        let dan_gap = (ref_dan - comfort_dan).clamp(-0.6, 2.0);
        let acc_gap = (global_avg_acc - avg_acc).clamp(-3.0, 6.0);
        let neglect = if effective_exposure == 0 { 24.0 } else if effective_exposure <= 2 { 14.0 } else if recent_30_plays == 0 && top100_plays < 8 { 6.0 } else { 0.0 };
        let priority_score = dan_gap * 24.0 + acc_gap * 7.0 + neglect;
        let (dan_lbl, ref_lbl) = (dan_label_from_num(comfort_dan, is_ln), dan_label_from_num(ref_dan, is_ln));
        let reason = if effective_exposure == 0 {
            format!("0 gier w Top 100 i ostatnich 30 - warto uzupe\u{0142}ni\u{0107} ten styl ({dan_lbl})!")
        } else if dan_gap >= 0.35 {
            format!("Luka Dan: tu masz ok. {dan_lbl} vs Tw\u{00f3}j poziom {ref_lbl}.")
        } else if acc_gap >= 0.45 && total_plays >= 2 {
            format!("Ni\u{017c}sza celno\u{015b}\u{0107} ({avg_acc:.1}% vs \u{015b}rednio {global_avg_acc:.1}%) - warto doszlifowa\u{0107}.")
        } else if effective_exposure <= 3 {
            format!("Ma\u{0142}o ograne ({top100_plays} w Top 100, {recent_30_plays} w ost. 30) - dobra okazja podbi\u{0107} poziom.")
        } else {
            format!("Mocny styl ({dan_lbl}, {avg_acc:.1}% acc) - dalsze podnoszenie sufitu.")
        };
        diagnoses.push(SkillDiagnosis { skill: sk.to_string(), label: skill_pretty_label(sk).to_string(), comfort_sr: comfort_sr.max(1.2), comfort_dan, dan_label: dan_lbl, avg_acc, total_plays, recent_30_plays, priority_score, reason });
    }
    diagnoses.sort_by(|a, b| b.priority_score.partial_cmp(&a.priority_score).unwrap_or(std::cmp::Ordering::Equal));

    // Skip skills that have almost no charts in the local catalog (e.g. old HS=1 before re-parse) from auto plan
    let auto_diags: Vec<SkillDiagnosis> = diagnoses.iter().filter(|d| skill_pool_counts.get(&d.skill).copied().unwrap_or(0) >= 8).cloned().collect();
    let ranked_diags = if auto_diags.len() >= 3 { auto_diags } else { diagnoses.clone() };

    let clean_override = focus_override.as_deref().map(|s| s.trim().to_ascii_lowercase()).filter(|s| TRAINABLE_SKILLS.contains(&s.as_str()));
    let session_skills: Vec<String> = if let Some(ref ov) = clean_override {
        vec![ov.clone(); 5]
    } else {
        let p0 = ranked_diags[0].skill.clone();
        let p1 = ranked_diags.get(1).map(|d| d.skill.clone()).unwrap_or_else(|| p0.clone());
        let p2 = ranked_diags.get(2).map(|d| d.skill.clone()).unwrap_or_else(|| p0.clone());
        let p3 = ranked_diags.get(3).map(|d| d.skill.clone()).unwrap_or_else(|| p1.clone());
        vec![p0.clone(), p1, p2, p0, p3]
    };

    let mut used_sets: HashSet<i64> = HashSet::new();
    let pick_one = |target_dan: f64, dan_lo: f64, dan_hi: f64, fallback_sr: f64, req_skill: Option<&str>, want_ln: bool, used: &mut HashSet<i64>, pool: &[Cand<'_>], role: &str, target_acc: f64| -> Option<PracticeMapItem> {
        for widen in [0.0_f64, 0.45, 0.9] {
            let mut best: Option<(f64, &Cand<'_>)> = None;
            for cand in pool {
                if cand.meta.beatmapset_id > 0 && used.contains(&cand.meta.beatmapset_id) { continue; }
                if let Some(sk) = req_skill {
                    if cand.skill != sk { continue; }
                    if !want_ln && cand.meta.ln_percent > (if widen < 0.8 { 28.0 } else { 35.0 }) { continue; }
                } else if !want_ln && cand.meta.ln_percent > 28.0 {
                    continue;
                }
                let dist_pen = if let Some(dv) = cand.dan_raw {
                    if want_ln && !cand.is_ln_dan && cand.meta.ln_percent < 45.0 { continue; }
                    if !want_ln && cand.is_ln_dan && cand.meta.ln_percent >= 45.0 { continue; }
                    if dv < dan_lo - widen || dv > dan_hi + widen { continue; }
                    (dv - target_dan).abs() * 14.0
                } else {
                    if cand.sr < fallback_sr - 0.7 - widen || cand.sr > fallback_sr + 0.7 + widen { continue; }
                    (cand.sr - fallback_sr).abs() * 20.0 + 8.0
                };
                let score = cand.quality - dist_pen;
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
    let warmup_target = (rc_dan - 1.25).max(1.5);
    for (i, focus_sk) in session_skills.iter().enumerate() {
        let want_ln = focus_sk == "ln";
        let sk_dan = diag_map.get(focus_sk).map(|d| d.comfort_dan).unwrap_or(rc_dan);
        let sk_sr = diag_map.get(focus_sk).map(|d| d.comfort_sr).unwrap_or(global_comfort_sr);
        let focus_dan = if want_ln { sk_dan } else { sk_dan.max(warmup_target + 0.45) };
        let challenge_dan = focus_dan + 0.70;
        let mut maps = Vec::new();
        if let Some(m) = pick_one(warmup_target, (warmup_target - 0.55).max(1.0), warmup_target + 0.45, (global_comfort_sr - 0.7).max(1.2), None, false, &mut used_sets, &cands, "warmup", 98.0) { maps.push(m); }
        for _ in 0..2 { if let Some(m) = pick_one(focus_dan, (focus_dan - 0.45).max(1.0), focus_dan + 0.45, sk_sr, Some(focus_sk.as_str()), want_ln, &mut used_sets, &cands, "focus", 96.0) { maps.push(m); } }
        if let Some(m) = pick_one(challenge_dan, challenge_dan - 0.35, challenge_dan + 0.55, sk_sr + 0.45, Some(focus_sk.as_str()), want_ln, &mut used_sets, &cands, "challenge", 93.5) { maps.push(m); }
        for m in &maps { total_count += 1; if m.played || m.manual_done { completed_count += 1; } }
        sessions.push(PracticeSession { session_num: i + 1, focus_skill: focus_sk.clone(), focus_label: skill_pretty_label(focus_sk).to_string(), maps });
    }
    PracticePlan {
        plan_version: CURRENT_PLAN_VERSION, created_at: now_utc, global_comfort_sr,
        rc_dan, rc_dan_label: dan_label_from_num(rc_dan, false), ln_dan, ln_dan_label: dan_label_from_num(ln_dan, true),
        global_avg_acc, focus_override: clean_override, priorities: ranked_diags.into_iter().take(4).collect(),
        sessions, manual_done_ids: Vec::new(), completed_count, total_count,
    }
}

fn load_saved_plan(path: &Path) -> Option<PracticePlan> { serde_json::from_str(&fs::read_to_string(path).ok()?).ok() }
fn save_plan(path: &Path, plan: &PracticePlan) { if let Ok(j) = serde_json::to_string(plan) { let _ = fs::write(path, j); } }

fn refresh_plan_progress(db: &Database, plan: &mut PracticePlan) {
    let played_ids: HashSet<i64> = db.list_player_scores().unwrap_or_default().into_iter().map(|s| s.beatmap_id).collect();
    let manual_set: HashSet<i64> = plan.manual_done_ids.iter().copied().collect();
    let (mut done, mut total) = (0usize, 0usize);
    for sess in &mut plan.sessions {
        for m in &mut sess.maps {
            m.played = played_ids.contains(&m.beatmap_id);
            m.manual_done = manual_set.contains(&m.beatmap_id);
            if let Ok(Some(bm)) = db.get_beatmap(m.beatmap_id) { m.in_lazer_library = bm.in_lazer_library; }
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
    let (mut style_by_id, mut lazer_ids, mut vibro_or_gimmick_ids) = (HashMap::new(), HashSet::new(), HashSet::new());
    if let Ok(bms) = state.db.list_beatmaps() {
        for bm in bms {
            style_by_id.insert(bm.beatmap_id, bm.dominant_style.clone());
            if bm.in_lazer_library { lazer_ids.insert(bm.beatmap_id); }
            if bm.is_vibro_base || bm.has_bpm_gimmick || bm.dominant_style.eq_ignore_ascii_case("sv") { vibro_or_gimmick_ids.insert(bm.beatmap_id); }
        }
    }
    let mut plan = build_practice_plan_from_data(&scores, &metrics_map, &dan_map, &all_meta, &style_by_id, &lazer_ids, &vibro_or_gimmick_ids, clean_ov, now_utc);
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
}