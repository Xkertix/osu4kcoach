use crate::db::{
    BeatmapCacheMeta, BeatmapRateMetricsRecord, CachedMapAnalysis, DanEstimateRecord, Database, PlayerScoreRecord,
};
use crate::osu_api::is_valid_osu_file_bytes;
use crate::osu_parser::parse_osu_4k;
use crate::pp_push::{compute_global_comfort, pretty_dan_name};
use crate::sync_engine::index_osu_bytes_to_cache;
use crate::AppState;
use chrono::Datelike;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::path::Path;

const WEEKLY_SYNC_TTL_SEC: i64 = 300;
const WEEKLY_MAX_DOWNLOADS_PER_RUN: usize = 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WeeklySkillMetric {
    pub avg_sr: f64,
    pub avg_dan: f64,
    pub avg_acc: f64,
    pub avg_ma: f64,
    pub avg_miss1k: f64,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WeeklyProgressPoint {
    pub week_key: String,
    pub week_start_ts: i64,
    pub plays_count: usize,
    pub attempts_count: usize,
    pub avg_acc_305: f64,
    pub avg_sr: f64,
    pub avg_dan: f64,
    pub avg_ma_ratio: f64,
    pub avg_misses_per_1k: f64,
    pub best_pp: f64,
    pub skills: HashMap<String, WeeklySkillMetric>,
}

fn default_rate_pct_100() -> i32 { 100 }

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MapRetrySummary {
    pub beatmap_id: i64,
    pub beatmapset_id: i64,
    pub title: String,
    pub artist: String,
    pub version: String,
    pub style: String,
    pub rosu_sr: f64,
    pub attempts_count: usize,
    pub first_acc: f64,
    pub best_acc: f64,
    pub latest_acc: f64,
    #[serde(default = "default_rate_pct_100")]
    pub first_rate_pct: i32,
    #[serde(default = "default_rate_pct_100")]
    pub latest_rate_pct: i32,
    pub acc_delta: f64,
    pub first_misses: i64,
    pub latest_misses: i64,
    pub best_pp: Option<f64>,
    pub latest_played_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ProgressReport {
    pub total_scores: usize,
    pub total_passed: usize,
    pub total_weeks: usize,
    pub acc_delta: f64,
    pub sr_delta: f64,
    pub dan_delta: f64,
    pub ma_delta: f64,
    pub total_maps_with_retries: usize,
    pub improved_maps_count: usize,
    pub weeks: Vec<WeeklyProgressPoint>,
    pub retry_summaries: Vec<MapRetrySummary>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AttemptRow {
    pub score_id: i64,
    pub played_at: i64,
    pub passed: bool,
    pub mods_json: String,
    pub rate_pct: i32,
    pub n320: i64,
    pub n300: i64,
    pub n200: i64,
    pub n100: i64,
    pub n50: i64,
    pub n_miss: i64,
    pub acc_305: f64,
    pub acc_320: f64,
    pub pp_official: Option<f64>,
    pub ma_ratio: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MapAttemptHistory {
    pub beatmap_id: i64,
    pub beatmapset_id: i64,
    pub title: String,
    pub artist: String,
    pub version: String,
    pub attempts: Vec<AttemptRow>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WeeklyNewItem {
    pub beatmap_id: i64,
    pub beatmapset_id: i64,
    pub ranked_at: i64,
    pub status: String,
    pub rosu_sr: f64,
    pub bpm: f64,
    pub ln_ratio: f64,
    pub dominant_style: String,
    pub drain_sec: f64,
    pub in_lazer_library: bool,
    pub already_played: bool,
    pub downloaded_now: bool,
    #[serde(default)]
    pub dan_label: Option<String>,
    pub meta: Option<BeatmapCacheMeta>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WeeklyNewResponse {
    pub checked_at: i64,
    pub from_cache: bool,
    pub window_days: i64,
    pub comfort_sr: f64,
    pub sr_min: f64,
    pub sr_max: f64,
    pub downloaded_new: usize,
    pub error: Option<String>,
    pub items: Vec<WeeklyNewItem>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SimilarMapItem {
    pub beatmap_id: i64,
    pub beatmapset_id: i64,
    pub similarity_pct: i32,
    pub rosu_sr: f64,
    #[serde(default)]
    pub dan_label: Option<String>,
    pub bpm: f64,
    pub ln_percent: f64,
    pub style_label: String,
    pub status: String,
    pub title: String,
    pub artist: String,
    pub version: String,
    pub creator: String,
    pub total_length: i64,
    pub already_played: bool,
    pub in_lazer_library: bool,
}

fn cache_to_meta(c: CachedMapAnalysis) -> BeatmapCacheMeta {
    BeatmapCacheMeta {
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
    }
}

fn normalize_style_bucket(raw: &str) -> String {
    let s = raw.trim().to_ascii_lowercase();
    if s.contains("ln") || s.contains("long") {
        "ln".to_string()
    } else if s.contains("speedjack") || s == "sj" {
        "speedjack".to_string()
    } else if s.contains("chordjack") || s == "cj" {
        "cj".to_string()
    } else if s.contains("handstream") || s == "hs" {
        "hs".to_string()
    } else if s.contains("jumpstream") || s == "js" {
        "js".to_string()
    } else if s.contains("tech") {
        "tech".to_string()
    } else if s.contains("stream") || s.contains("speed") || s.contains("stamina") {
        "stream".to_string()
    } else {
        "hybrid".to_string()
    }
}

fn resolve_dan_val(d: &DanEstimateRecord, ln_ratio: f64) -> (f64, bool, String) {
    let is_ln = d.family == "ln" || (ln_ratio >= 0.45 && d.ln_raw_dan.is_some());
    let (raw, disp) = if is_ln && d.family != "ln" {
        (d.ln_raw_dan.unwrap_or(d.raw_dan), d.ln_display_name.as_deref().unwrap_or(&d.display_name))
    } else { (d.raw_dan, d.display_name.as_str()) };
    (raw, is_ln, pretty_dan_name(disp, is_ln))
}

fn score_ma_ratio(s: &PlayerScoreRecord) -> f64 {
    if s.n320 + s.n300 <= 0 {
        return 0.0;
    }
    if s.n300 <= 0 {
        return s.n320 as f64;
    }
    (s.n320 as f64) / (s.n300 as f64)
}

fn score_misses_per_1k(s: &PlayerScoreRecord) -> f64 {
    let total = (s.n320 + s.n300 + s.n200 + s.n100 + s.n50 + s.n_miss).max(1) as f64;
    (s.n_miss.max(0) as f64) * 1000.0 / total
}

pub fn build_progress_report_from_data(
    scores: &[PlayerScoreRecord], metrics_map: &HashMap<(i64, i32), BeatmapRateMetricsRecord>,
    dan_map: &HashMap<(i64, i32), DanEstimateRecord>, style_map: &HashMap<i64, String>,
    ln_map: &HashMap<i64, f64>, meta_map: &HashMap<i64, (i64, String, String, String)>,
) -> ProgressReport {
    struct WeekAcc {
        week_start_ts: i64, plays: usize, attempts: usize, acc_sum: f64,
        sr_sum: f64, sr_cnt: usize, dan_sum: f64, dan_cnt: usize, ma_sum: f64, ma_cnt: usize, miss1k_sum: f64, best_pp: f64,
        skill_acc: HashMap<String, (f64, usize, f64, usize, f64, f64, usize, f64, usize)>,
    }
    let (mut weeks_map, mut by_map, mut total_passed): (HashMap<String, WeekAcc>, HashMap<i64, Vec<&PlayerScoreRecord>>, usize) = (HashMap::new(), HashMap::new(), 0);
    for s in scores {
        let is_disq = crate::player_profiler::has_disqualifying_mod(&s.mods_json);
        if s.passed && !is_disq { total_passed += 1; by_map.entry(s.beatmap_id).or_default().push(s); }
        if s.played_at <= 0 { continue; }
        let Some(dt) = chrono::DateTime::from_timestamp(s.played_at, 0) else { continue };
        let iw = dt.iso_week();
        let week_key = format!("{}-W{:02}", iw.year(), iw.week());
        let week_start_ts = s.played_at - (dt.weekday().num_days_from_monday() as i64) * 86_400;
        let entry = weeks_map.entry(week_key).or_insert_with(|| WeekAcc {
            week_start_ts, plays: 0, attempts: 0, acc_sum: 0.0, sr_sum: 0.0, sr_cnt: 0,
            dan_sum: 0.0, dan_cnt: 0, ma_sum: 0.0, ma_cnt: 0, miss1k_sum: 0.0, best_pp: 0.0, skill_acc: HashMap::new(),
        });
        entry.attempts += 1;
        if week_start_ts < entry.week_start_ts { entry.week_start_ts = week_start_ts; }
        if !s.passed || is_disq { continue; }
        entry.plays += 1;
        entry.acc_sum += s.acc_305;
        let miss1k = score_misses_per_1k(s);
        entry.miss1k_sum += miss1k;
        if let Some(pp) = s.pp_official { if pp > entry.best_pp { entry.best_pp = pp; } }
        let ma = score_ma_ratio(s);
        if ma > 0.0 { entry.ma_sum += ma.min(20.0); entry.ma_cnt += 1; }
        let sr_opt = metrics_map.get(&(s.beatmap_id, s.rate_pct)).or_else(|| metrics_map.get(&(s.beatmap_id, 100))).map(|m| m.rosu_sr).filter(|v| *v > 0.0);
        if let Some(sr) = sr_opt { entry.sr_sum += sr; entry.sr_cnt += 1; }
        let dan_opt = dan_map.get(&(s.beatmap_id, s.rate_pct)).or_else(|| dan_map.get(&(s.beatmap_id, 100)))
            .map(|d| resolve_dan_val(d, ln_map.get(&s.beatmap_id).copied().unwrap_or(0.0)).0).filter(|v| *v > 0.0);
        if let Some(dv) = dan_opt { entry.dan_sum += dv; entry.dan_cnt += 1; }
        let sk = normalize_style_bucket(style_map.get(&s.beatmap_id).map(|x| x.as_str()).unwrap_or("hybrid"));
        let sa = entry.skill_acc.entry(sk).or_insert((0.0, 0, 0.0, 0, 0.0, 0.0, 0, 0.0, 0));
        if let Some(sr) = sr_opt { sa.0 += sr; sa.1 += 1; }
        if let Some(dv) = dan_opt { sa.2 += dv; sa.3 += 1; }
        sa.4 += s.acc_305;
        if ma > 0.0 { sa.5 += ma.min(20.0); sa.6 += 1; }
        sa.7 += miss1k; sa.8 += 1;
    }
    let mut week_entries: Vec<(String, WeekAcc)> = weeks_map.into_iter().collect();
    week_entries.sort_by(|a, b| a.0.cmp(&b.0));
    let weeks: Vec<WeeklyProgressPoint> = week_entries.into_iter().filter(|(_, w)| w.plays > 0).map(|(week_key, w)| {
        let mut skills = HashMap::new();
        for (k, (sr_s, sr_c, dan_s, dan_c, acc_s, ma_s, ma_c, miss_s, cnt)) in w.skill_acc {
            if cnt > 0 {
                skills.insert(k, WeeklySkillMetric {
                    avg_sr: if sr_c > 0 { sr_s / sr_c as f64 } else { 0.0 }, avg_dan: if dan_c > 0 { dan_s / dan_c as f64 } else { 0.0 },
                    avg_acc: acc_s / cnt as f64, avg_ma: if ma_c > 0 { ma_s / ma_c as f64 } else { 0.0 }, avg_miss1k: miss_s / cnt as f64, count: cnt,
                });
            }
        }
        WeeklyProgressPoint {
            week_key, week_start_ts: w.week_start_ts, plays_count: w.plays, attempts_count: w.attempts,
            avg_acc_305: w.acc_sum / w.plays as f64, avg_sr: if w.sr_cnt > 0 { w.sr_sum / w.sr_cnt as f64 } else { 0.0 },
            avg_dan: if w.dan_cnt > 0 { w.dan_sum / w.dan_cnt as f64 } else { 0.0 },
            avg_ma_ratio: if w.ma_cnt > 0 { w.ma_sum / w.ma_cnt as f64 } else { 0.0 }, avg_misses_per_1k: w.miss1k_sum / w.plays as f64, best_pp: w.best_pp, skills,
        }
    }).collect();
    let (acc_delta, sr_delta, dan_delta, ma_delta) = if weeks.len() >= 2 {
        let (early, late) = (&weeks[..weeks.len()/2], &weeks[weeks.len()/2..]);
        let avg = |slice: &[WeeklyProgressPoint], f: fn(&WeeklyProgressPoint) -> f64| -> f64 {
            let vals: Vec<f64> = slice.iter().map(f).filter(|v| *v > 0.0).collect();
            if vals.is_empty() { 0.0 } else { vals.iter().sum::<f64>() / vals.len() as f64 }
        };
        (avg(late, |p| p.avg_acc_305) - avg(early, |p| p.avg_acc_305), avg(late, |p| p.avg_sr) - avg(early, |p| p.avg_sr), avg(late, |p| p.avg_dan) - avg(early, |p| p.avg_dan), avg(late, |p| p.avg_ma_ratio) - avg(early, |p| p.avg_ma_ratio))
    } else { (0.0, 0.0, 0.0, 0.0) };
    let (mut retry_summaries, mut improved_maps_count) = (Vec::new(), 0usize);
    for (bmid, mut list) in by_map {
        let max_hits = list.iter().map(|s| s.n320 + s.n300 + s.n200 + s.n100 + s.n50 + s.n_miss).max().unwrap_or(0);
        if max_hits >= 100 { list.retain(|s| (s.n320 + s.n300 + s.n200 + s.n100 + s.n50 + s.n_miss) * 2 >= max_hits); }
        if list.len() < 2 { continue; }
        list.sort_by(|a, b| a.played_at.cmp(&b.played_at).then(a.score_id.cmp(&b.score_id)));
        let (first, latest) = (list.first().unwrap(), list.last().unwrap());
        let best_acc = list
            .iter()
            .filter(|s| !crate::player_profiler::has_disqualifying_mod(&s.mods_json))
            .map(|s| s.acc_305)
            .fold(0.0_f64, f64::max);
        let best_pp = list
            .iter()
            .filter(|s| !crate::player_profiler::has_disqualifying_mod(&s.mods_json))
            .filter_map(|s| s.pp_official)
            .reduce(f64::max);
        if best_acc > first.acc_305 + 0.05 || latest.n_miss < first.n_miss { improved_maps_count += 1; }
        let (set_id, title, artist, version) = meta_map.get(&bmid).cloned().unwrap_or_else(|| (0, format!("Beatmap #{bmid}"), String::new(), "4K".to_string()));
        let rosu_sr = metrics_map.get(&(bmid, latest.rate_pct)).or_else(|| metrics_map.get(&(bmid, 100))).map(|m| m.rosu_sr).unwrap_or(0.0);
        let style = style_map.get(&bmid).cloned().unwrap_or_else(|| "hybrid".to_string());
        retry_summaries.push(MapRetrySummary { beatmap_id: bmid, beatmapset_id: set_id, title, artist, version, style, rosu_sr, attempts_count: list.len(), first_acc: first.acc_305, best_acc, latest_acc: latest.acc_305, first_rate_pct: first.rate_pct, latest_rate_pct: latest.rate_pct, acc_delta: latest.acc_305 - first.acc_305, first_misses: first.n_miss, latest_misses: latest.n_miss, best_pp, latest_played_at: latest.played_at });
    }
    retry_summaries.sort_by(|a, b| b.latest_played_at.cmp(&a.latest_played_at));
    let total_maps_with_retries = retry_summaries.len();
    retry_summaries.truncate(80);
    ProgressReport { total_scores: scores.len(), total_passed, total_weeks: weeks.len(), acc_delta, sr_delta, dan_delta, ma_delta, total_maps_with_retries, improved_maps_count, weeks, retry_summaries }
}

fn load_exact_replay_rates(db: &Database) -> HashMap<i64, i32> {
    let mut map = HashMap::new();
    let Ok(conn) = db.conn.lock() else { return map; };
    if let Ok(mut stmt) = conn.prepare(
        "SELECT online_id, rate_pct FROM replay_diagnostics
         WHERE online_id IS NOT NULL AND online_id > 0 AND rate_pct > 0",
    ) {
        if let Ok(rows) = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i32>(1)?))) {
            for (oid, rp) in rows.flatten() {
                map.insert(oid, rp);
            }
        }
    }
    map
}

pub fn get_progress_report(db: &Database) -> Result<ProgressReport, String> {
    let replay_rates = load_exact_replay_rates(db);
    let mut scores = db.list_player_scores().map_err(|e| format!("Blad odczytu wynikow: {e}"))?;
    // Display-only rate override from matched .osr replay (raw player_scores table stays untouched).
    for s in &mut scores {
        if let Some(&rp) = replay_rates.get(&s.score_id) {
            s.rate_pct = rp;
        }
    }
    let mut metrics_map = HashMap::new();
    for m in db.list_all_beatmap_rate_metrics().unwrap_or_default() { metrics_map.insert((m.beatmap_id, m.rate_pct), m); }
    let mut dan_map = HashMap::new();
    if let Ok(all_d) = db.list_all_dan_estimates() { for r in all_d { dan_map.insert((r.beatmap_id, r.rate_pct), r); } }
    let (mut style_map, mut ln_map, mut meta_map) = (HashMap::new(), HashMap::new(), HashMap::new());
    let unique_bmids: HashSet<i64> = scores.iter().map(|s| s.beatmap_id).collect();
    for bmid in unique_bmids {
        if let Ok(Some(bm)) = db.get_beatmap(bmid) { style_map.insert(bmid, bm.dominant_style); ln_map.insert(bmid, bm.ln_ratio); }
        if let Ok(Some(c)) = db.get_cached_analysis(bmid) {
            if !style_map.contains_key(&bmid) && !c.style_label.is_empty() { style_map.insert(bmid, c.style_label.clone()); }
            ln_map.entry(bmid).or_insert(c.ln_percent / 100.0);
            meta_map.insert(bmid, (c.beatmapset_id, c.title, c.artist, c.version));
        }
    }
    Ok(build_progress_report_from_data(&scores, &metrics_map, &dan_map, &style_map, &ln_map, &meta_map))
}
pub fn get_map_attempt_history(db: &Database, beatmap_id: i64) -> Result<MapAttemptHistory, String> {
    let replay_rates = load_exact_replay_rates(db);
    let scores = db
        .list_player_scores()
        .map_err(|e| format!("Blad odczytu wynikow: {e}"))?;
    let mut attempts: Vec<AttemptRow> = scores
        .into_iter()
        .filter(|s| s.beatmap_id == beatmap_id)
        .map(|s| {
            let ma_ratio = score_ma_ratio(&s);
            let display_rate = replay_rates.get(&s.score_id).copied().unwrap_or(s.rate_pct);
            AttemptRow {
                score_id: s.score_id,
                played_at: s.played_at,
                passed: s.passed,
                mods_json: s.mods_json,
                rate_pct: display_rate,
                n320: s.n320,
                n300: s.n300,
                n200: s.n200,
                n100: s.n100,
                n50: s.n50,
                n_miss: s.n_miss,
                acc_305: s.acc_305,
                acc_320: s.acc_320,
                pp_official: s.pp_official,
                ma_ratio,
            }
        })
        .collect();
    attempts.sort_by(|a, b| a.played_at.cmp(&b.played_at).then(a.score_id.cmp(&b.score_id)));

    let (beatmapset_id, title, artist, version) = db
        .get_cached_analysis(beatmap_id)
        .ok()
        .flatten()
        .map(|c| (c.beatmapset_id, c.title, c.artist, c.version))
        .unwrap_or_else(|| {
            let set_id = db
                .get_beatmap(beatmap_id)
                .ok()
                .flatten()
                .map(|b| b.beatmapset_id)
                .unwrap_or(0);
            (set_id, format!("Beatmap #{beatmap_id}"), String::new(), "4K".to_string())
        });

    Ok(MapAttemptHistory {
        beatmap_id,
        beatmapset_id,
        title,
        artist,
        version,
        attempts,
    })
}

fn compute_similarity_pct(target: &CachedMapAnalysis, cand: &CachedMapAnalysis, t_dan: Option<(f64, bool)>, c_dan: Option<(f64, bool)>, t_sr: f64, c_sr: f64) -> f64 {
    let diff_pen = match (t_dan, c_dan) {
        (Some((td, t_ln)), Some((cd, c_ln))) => (cd - td).abs() * 16.0 + if t_ln != c_ln { 18.0 } else { 0.0 },
        _ => (c_sr - t_sr).abs() * 34.0,
    };
    let bpm_diff = (cand.bpm - target.bpm).abs().min((cand.bpm * 2.0 - target.bpm).abs()).min((cand.bpm - target.bpm * 2.0).abs());
    let bpm_pen = (bpm_diff / 180.0).min(1.0) * 16.0;
    let ln_pen = (cand.ln_percent - target.ln_percent).abs() * 0.45;
    let vec_pen = ((cand.chordjack_score - target.chordjack_score).abs() + (cand.speedjack_score - target.speedjack_score).abs() + (cand.stream_score - target.stream_score).abs() + (cand.tech_score - target.tech_score).abs()) * 0.14;
    let style_bonus = if normalize_style_bucket(&cand.style_label) == normalize_style_bucket(&target.style_label) { 4.0 } else { 0.0 };
    (100.0 - diff_pen - bpm_pen - ln_pen - vec_pen + style_bonus).clamp(0.0, 99.0)
}

pub fn find_similar_maps(db: &Database, beatmap_id: i64, limit: usize) -> Result<Vec<SimilarMapItem>, String> {
    let all_meta = db.list_all_cached_meta().map_err(|e| format!("Blad odczytu katalogu: {e}"))?;
    let mut sr100_map: HashMap<i64, f64> = HashMap::new();
    for m in db.list_all_beatmap_rate_metrics().unwrap_or_default() { if m.rate_pct == 100 && m.rosu_sr > 0.0 { sr100_map.insert(m.beatmap_id, m.rosu_sr); } }
    let mut dan100_map: HashMap<i64, DanEstimateRecord> = HashMap::new();
    if let Ok(all_d) = db.list_all_dan_estimates() { for r in all_d { if r.rate_pct == 100 { dan100_map.insert(r.beatmap_id, r); } } }
    let played_ids: HashSet<i64> = db.list_player_scores().unwrap_or_default().into_iter().map(|s| s.beatmap_id).collect();
    let bm_by_id: HashMap<i64, _> = db.list_beatmaps().unwrap_or_default().into_iter().map(|b| (b.beatmap_id, b)).collect();
    let Some(target) = all_meta.iter().find(|m| m.beatmap_id == beatmap_id) else {
        return Err("Ta mapa nie ma jeszcze metadanych do porownania.".to_string());
    };
    let t_sr = sr100_map.get(&beatmap_id).copied().unwrap_or(target.star_rating);
    let t_dan = dan100_map.get(&beatmap_id).map(|d| { let (v, l, _) = resolve_dan_val(d, target.ln_percent / 100.0); (v, l) });
    let mut scored: Vec<(f64, &CachedMapAnalysis, f64, Option<String>)> = Vec::new();
    for cand in &all_meta {
        if cand.beatmap_id == beatmap_id || cand.beatmapset_id == target.beatmapset_id || cand.title.trim().is_empty() || cand.title.to_ascii_lowercase().contains("vibro") { continue; }
        if bm_by_id.get(&cand.beatmap_id).is_some_and(|b| b.is_vibro_base || b.key_count != 4) { continue; }
        let c_sr = sr100_map.get(&cand.beatmap_id).copied().unwrap_or(cand.star_rating);
        let c_dan_full = dan100_map.get(&cand.beatmap_id).map(|d| resolve_dan_val(d, cand.ln_percent / 100.0));
        let c_dan = c_dan_full.as_ref().map(|(v, l, _)| (*v, *l));
        if c_sr <= 0.0 { continue; }
        if let (Some((td, _)), Some((cd, _))) = (t_dan, c_dan) { if (cd - td).abs() > 2.2 { continue; } }
        else if (c_sr - t_sr).abs() > 1.35 { continue; }
        let sim = compute_similarity_pct(target, cand, t_dan, c_dan, t_sr, c_sr);
        if sim >= 45.0 { scored.push((sim, cand, c_sr, c_dan_full.map(|(_, _, l)| l))); }
    }
    scored.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    scored.truncate(limit.clamp(1, 30));
    Ok(scored.into_iter().map(|(sim, c, c_sr, dan_label)| SimilarMapItem {
        beatmap_id: c.beatmap_id, beatmapset_id: c.beatmapset_id, similarity_pct: sim.round() as i32,
        rosu_sr: c_sr, dan_label, bpm: c.bpm, ln_percent: c.ln_percent,
        style_label: crate::dan_engine::resolve_display_style(
            bm_by_id.get(&c.beatmap_id).map(|b| b.dominant_style.as_str()).unwrap_or(&c.style_label),
            c.ln_percent / 100.0,
            dan100_map.get(&c.beatmap_id),
            false,
        ),
        status: c.status.clone(), title: c.title.clone(), artist: c.artist.clone(), version: c.version.clone(),
        creator: c.creator.clone(), total_length: c.total_length, already_played: played_ids.contains(&c.beatmap_id),
        in_lazer_library: bm_by_id.get(&c.beatmap_id).map(|b| b.in_lazer_library).unwrap_or(false),
    }).collect())
}
fn load_weekly_cache(path: &Path) -> Option<WeeklyNewResponse> {
    match crate::safe_json::read_json_safe::<WeeklyNewResponse>(path) {
        crate::safe_json::ReadJsonResult::Loaded(v) => Some(v),
        crate::safe_json::ReadJsonResult::Missing
        | crate::safe_json::ReadJsonResult::CorruptedBackedUp { .. }
        | crate::safe_json::ReadJsonResult::Blocked { .. } => None,
    }
}

fn save_weekly_cache(path: &Path, resp: &WeeklyNewResponse) {
    if let Err(e) = crate::safe_json::write_json_atomic(path, resp) {
        eprintln!("[insights] Failed saving weekly_new_cache: {e}");
    }
}

fn refresh_weekly_flags(db: &Database, resp: &mut WeeklyNewResponse) {
    let played: HashSet<i64> = db
        .list_player_scores()
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.beatmap_id)
        .collect();
    for it in &mut resp.items {
        it.already_played = played.contains(&it.beatmap_id);
        if let Ok(Some(bm)) = db.get_beatmap(it.beatmap_id) {
            it.in_lazer_library = bm.in_lazer_library;
            it.downloaded_now = !bm.in_lazer_library;
        } else {
            it.downloaded_now = false;
        }
    }
    filter_weekly_items_by_dan(db, &mut resp.items);
}

fn compute_weekly_dan_windows(db: &Database) -> (Option<f64>, Option<f64>) {
    let scores = db.list_player_scores().unwrap_or_default();
    if scores.is_empty() {
        return (None, None);
    }
    let mut bms_by_id = HashMap::new();
    for bm in db.list_beatmaps().unwrap_or_default() {
        bms_by_id.insert(bm.beatmap_id, bm);
    }
    let mut dan_cache = HashMap::new();
    if let Ok(all_d) = db.list_all_dan_estimates() {
        for r in all_d {
            dan_cache.insert((r.beatmap_id, r.rate_pct), r);
        }
    }
    let summary = crate::pp_push::compute_cached_dan_summary_with_cache(
        db,
        &scores,
        &bms_by_id,
        None,
        &mut dan_cache,
    );
    let Some((rc_opt, ln_opt)) = summary else {
        return (None, None);
    };
    (rc_opt.map(|x| x.0), ln_opt.map(|x| x.0))
}

fn weekly_item_in_dan_window(
    raw_dan: f64,
    is_ln: bool,
    rc_dan: Option<f64>,
    ln_dan: Option<f64>,
) -> bool {
    const WEEKLY_DAN_BELOW: f64 = 1.50;
    const WEEKLY_DAN_ABOVE: f64 = 1.50;
    let ref_dan = if is_ln { ln_dan } else { rc_dan };
    match ref_dan {
        Some(rd) if rd > 0.0 => {
            raw_dan >= rd - WEEKLY_DAN_BELOW && raw_dan <= rd + WEEKLY_DAN_ABOVE
        }
        _ => true,
    }
}

fn filter_weekly_items_by_dan(db: &Database, items: &mut Vec<WeeklyNewItem>) {
    let (rc_dan, ln_dan) = compute_weekly_dan_windows(db);
    if rc_dan.is_none() && ln_dan.is_none() {
        return;
    }
    items.retain(|it| {
        if let Ok(Some(d)) = db.get_dan_estimate(it.beatmap_id, 100) {
            let (raw, is_ln, _) = resolve_dan_val(&d, it.ln_ratio);
            return weekly_item_in_dan_window(raw, is_ln, rc_dan, ln_dan);
        }
        true
    });
}

pub async fn sync_weekly_new_maps(
    state: &AppState,
    days: i64,
    force: bool,
) -> Result<WeeklyNewResponse, String> {
    let target_days = days.clamp(3, 30);
    let now_utc = chrono::Utc::now().timestamp();
    let cache_path = state.data_dir.join("weekly_new_cache.json");

    if !force {
        if let Some(mut cached) = load_weekly_cache(&cache_path) {
            if cached.window_days == target_days && (now_utc - cached.checked_at) < WEEKLY_SYNC_TTL_SEC {
                refresh_weekly_flags(&state.db, &mut cached);
                cached.from_cache = true;
                cached.downloaded_new = 0;
                cached.error = None;
                return Ok(cached);
            }
        }
    }

    let scores = state.db.list_player_scores().unwrap_or_default();
    let played_ids: HashSet<i64> = scores.iter().map(|s| s.beatmap_id).collect();
    let top100_scores: Vec<_> = scores.iter().filter(|s| s.is_top100).cloned().collect();
    let all_metrics = state.db.list_all_beatmap_rate_metrics().unwrap_or_default();
    let mut metrics_map = HashMap::with_capacity(all_metrics.len());
    for m in all_metrics {
        metrics_map.insert((m.beatmap_id, m.rate_pct), m);
    }
    let comfort = compute_global_comfort(&top100_scores, &metrics_map);
    let comfort_sr = if comfort > 0.0 { comfort } else { 2.8 };
    let sr_min = (comfort_sr - 1.25).max(1.5);
    let sr_max = (comfort_sr + 1.15).min(10.0);

    let mut fetched_sets = Vec::new();
    let mut first_err: Option<String> = None;
    for status in ["ranked", "loved"] {
        match state
            .api
            .search_recent_beatmapsets_with_dates(status, sr_min, sr_max)
            .await
        {
            Ok(mut list) => fetched_sets.append(&mut list),
            Err(e) => {
                if first_err.is_none() {
                    first_err = Some(e);
                }
            }
        }
    }

    if fetched_sets.is_empty() {
        if let Some(mut cached) = load_weekly_cache(&cache_path) {
            refresh_weekly_flags(&state.db, &mut cached);
            cached.from_cache = true;
            cached.downloaded_new = 0;
            cached.error = first_err;
            return Ok(cached);
        }
        return Ok(WeeklyNewResponse {
            checked_at: now_utc,
            from_cache: false,
            window_days: target_days,
            comfort_sr,
            sr_min,
            sr_max,
            downloaded_new: 0,
            error: first_err,
            items: Vec::new(),
        });
    }

    let mut cutoff_days = target_days;
    let mut cutoff_ts = now_utc - cutoff_days * 86_400;
    let mut matching_sets: Vec<_> = fetched_sets
        .iter()
        .filter(|(_, ts)| *ts >= cutoff_ts)
        .collect();
    if matching_sets.is_empty() && cutoff_days < 14 {
        cutoff_days = 14;
        cutoff_ts = now_utc - cutoff_days * 86_400;
        matching_sets = fetched_sets
            .iter()
            .filter(|(_, ts)| *ts >= cutoff_ts)
            .collect();
    }
    matching_sets.sort_by(|a, b| b.1.cmp(&a.1));

    let osu_cache_dir = state.data_dir.join("osu_cache");
    let mut downloaded_new = 0usize;
    let mut items = Vec::new();
    let mut seen_bmids = HashSet::new();

    for (set, ranked_at) in matching_sets {
        for diff in &set.beatmaps {
            let is_mania = diff.mode.eq_ignore_ascii_case("mania") || diff.mode_int == 3;
            let is_4k = (diff.cs - 4.0).abs() < 0.01;
            if !is_mania || !is_4k {
                continue;
            }
            if diff.difficulty_rating < sr_min || diff.difficulty_rating > sr_max {
                continue;
            }
            if !seen_bmids.insert(diff.id) {
                continue;
            }

            let existing_bm = state.db.get_beatmap(diff.id).ok().flatten();
            let existing_meta = state.db.get_cached_analysis(diff.id).ok().flatten();
            let needs_download = existing_bm.is_none()
                || existing_meta
                    .as_ref()
                    .map(|m| m.title.trim().is_empty())
                    .unwrap_or(true);

            let mut downloaded_now = false;
            if needs_download && downloaded_new < WEEKLY_MAX_DOWNLOADS_PER_RUN {
                if let Ok(bytes) = state.api.fetch_osu_file_bytes(diff.id).await {
                    if is_valid_osu_file_bytes(&bytes) {
                        if let Ok((bmid, bm_rec, rate_100)) = index_osu_bytes_to_cache(
                            &state.db,
                            &bytes,
                            set.id,
                            &osu_cache_dir,
                            &set.status,
                            &[75, 150],
                            now_utc,
                        ) {
                            let raw_text = String::from_utf8_lossy(&bytes);
                            let clean = raw_text.trim_start_matches('\u{feff}');
                            if let Ok(parsed) = parse_osu_4k(clean) {
                                let cache_rec = CachedMapAnalysis {
                                    beatmap_id: bmid,
                                    beatmapset_id: set.id,
                                    title: set.title.clone(),
                                    artist: set.artist.clone(),
                                    version: diff.version.clone(),
                                    creator: set.creator.clone(),
                                    status: set.status.clone(),
                                    star_rating: rate_100.rosu_sr,
                                    bpm: parsed.bpm_mode,
                                    total_length: diff.total_length,
                                    hit_length: diff.hit_length,
                                    genre_id: set.genre_id,
                                    genre_name: set.genre_name.clone(),
                                    language_id: set.language_id,
                                    language_name: set.language_name.clone(),
                                    tags: set.tags.clone(),
                                    favourite_count: set.favourite_count,
                                    play_count: set.play_count,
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
                                let _ = state.db.upsert_light_cache_meta(&cache_rec);
                            }
                            let _ = bm_rec;
                            downloaded_new += 1;
                            downloaded_now = true;
                        }
                    }
                }
            }

            let bm_after = state.db.get_beatmap(diff.id).ok().flatten();
            let meta_after = state.db.get_cached_analysis(diff.id).ok().flatten();
            let m100 = state.db.get_beatmap_rate_metrics(diff.id, 100).ok().flatten();

            let rosu_sr = m100
                .as_ref()
                .map(|m| m.rosu_sr)
                .filter(|v| *v > 0.0)
                .unwrap_or(diff.difficulty_rating);
            let (bpm, ln_ratio, dominant_style, drain_sec, in_lazer_library) = match bm_after {
                Some(b) => {
                    if !b.in_lazer_library {
                        downloaded_now = true;
                    }
                    (b.bpm_mode, b.ln_ratio, b.dominant_style, b.drain_sec, b.in_lazer_library)
                }
                None => (
                    diff.bpm,
                    if diff.count_circles + diff.count_sliders > 0 {
                        diff.count_sliders as f64 / (diff.count_circles + diff.count_sliders) as f64
                    } else {
                        0.0
                    },
                    meta_after
                        .as_ref()
                        .map(|m| m.style_label.clone())
                        .unwrap_or_else(|| "hybrid".to_string()),
                    diff.hit_length.max(diff.total_length) as f64,
                    false,
                ),
            };
            let meta = meta_after.map(cache_to_meta).or_else(|| {
                Some(BeatmapCacheMeta {
                    title: set.title.clone(),
                    artist: set.artist.clone(),
                    version: diff.version.clone(),
                    creator: set.creator.clone(),
                    genre_name: set.genre_name.clone(),
                    language_name: set.language_name.clone(),
                    tags: set.tags.clone(),
                    favourite_count: set.favourite_count,
                    play_count: set.play_count,
                    chordjack_score: 0.0,
                    speedjack_score: 0.0,
                    density_profile: Vec::new(),
                })
            });

            let dan_opt = state.db.get_dan_estimate(diff.id, 100).ok().flatten();
            let dan_label = dan_opt.as_ref().map(|d| resolve_dan_val(d, ln_ratio).2);
            let dominant_style = crate::dan_engine::resolve_display_style(
                &dominant_style,
                ln_ratio,
                dan_opt.as_ref(),
                false,
            );
            items.push(WeeklyNewItem {
                beatmap_id: diff.id,
                beatmapset_id: set.id,
                ranked_at: *ranked_at,
                status: set.status.clone(),
                rosu_sr,
                bpm,
                ln_ratio,
                dominant_style,
                drain_sec,
                in_lazer_library,
                already_played: played_ids.contains(&diff.id),
                downloaded_now,
                dan_label,
                meta,
            });
            if items.len() >= 60 {
                break;
            }
        }
        if items.len() >= 60 {
            break;
        }
    }

    filter_weekly_items_by_dan(&state.db, &mut items);

    let resp = WeeklyNewResponse {
        checked_at: now_utc,
        from_cache: false,
        window_days: cutoff_days,
        comfort_sr,
        sr_min,
        sr_max,
        downloaded_new,
        error: first_err,
        items,
    };
    save_weekly_cache(&cache_path, &resp);
    Ok(resp)
}

#[cfg(test)]
mod tests {
    use super::*;
    fn mk_score(id: i64, bmid: i64, ts: i64, acc: f64, n320: i64, n300: i64, miss: i64, pp: f64) -> PlayerScoreRecord {
        PlayerScoreRecord { score_id: id, beatmap_id: bmid, is_lazer: true, passed: true, mods_json: "[]".to_string(), rate_pct: 100, n320, n300, n200: 0, n100: 0, n50: 0, n_miss: miss, acc_305: acc, acc_320: acc, pp_official: Some(pp), played_at: ts, is_top100: false }
    }
    #[test]
    fn progress_report_aggregates_weeks_and_retries() {
        let w1 = 1_795_000_000;
        let scores = vec![mk_score(1, 100, w1, 92.0, 500, 250, 10, 180.0), mk_score(2, 100, w1 + 14 * 86_400, 96.0, 600, 200, 3, 230.0)];
        let mut metrics = HashMap::new();
        metrics.insert((100, 100), BeatmapRateMetricsRecord { beatmap_id: 100, rate_pct: 100, is_ranked_rate: true, rosu_sr: 5.0, rosu_pp_92: 180.0, rosu_pp_94: 200.0, rosu_pp_95: 215.0, rosu_pp_96: 230.0, rosu_pp_97: 250.0, rosu_pp_98: 270.0, rosu_pp_99: 300.0, is_vibro_at_rate: false, max_combo: 800, n_objects: 800, n_hold_notes: 0, is_convert: false });
        let mut styles = HashMap::new(); styles.insert(100, "jumpstream".to_string());
        let mut metas = HashMap::new(); metas.insert(100, (50, "Test".to_string(), "A".to_string(), "4K".to_string()));
        let rep = build_progress_report_from_data(&scores, &metrics, &HashMap::new(), &styles, &HashMap::new(), &metas);
        assert_eq!(rep.total_weeks, 2);
        assert_eq!(rep.improved_maps_count, 1);
        assert!((rep.acc_delta - 4.0).abs() < 1e-6);
    }
    #[test]
    fn similarity_prefers_closer_dan_and_style() {
        let mk = |id: i64, set: i64, sr: f64, bpm: f64, ln: f64, style: &str, js: f64| CachedMapAnalysis { beatmap_id: id, beatmapset_id: set, title: "T".to_string(), artist: "A".to_string(), version: "V".to_string(), creator: "C".to_string(), status: "ranked".to_string(), star_rating: sr, bpm, total_length: 120, hit_length: 110, genre_id: 0, genre_name: String::new(), language_id: 0, language_name: String::new(), tags: String::new(), favourite_count: 0, play_count: 0, avg_nps: 10.0, peak_nps: 15.0, ln_percent: ln, chordjack_score: 20.0, speedjack_score: 10.0, stream_score: js, tech_score: 15.0, style_label: style.to_string(), density_profile: Vec::new() };
        let s_close = compute_similarity_pct(&mk(1,1,5.0,180.0,10.0,"stream",70.0), &mk(2,2,5.1,185.0,12.0,"stream",68.0), Some((9.2,false)), Some((9.3,false)), 5.0, 5.1);
        let s_far = compute_similarity_pct(&mk(1,1,5.0,180.0,10.0,"stream",70.0), &mk(3,3,6.2,140.0,75.0,"ln",10.0), Some((9.2,false)), Some((11.0,true)), 5.0, 6.2);
        assert!(s_close > s_far + 40.0);
    }
    #[test]
    fn weekly_dan_window_filters_outliers_separately_for_rc_and_ln() {
        let rc = Some(10.97);
        let ln = Some(11.25);
        assert!(weekly_item_in_dan_window(11.0, false, rc, ln)); // RC Alpha
        assert!(!weekly_item_in_dan_window(13.73, false, rc, ln)); // Bury the Light RC Delta-
        assert!(!weekly_item_in_dan_window(8.7, false, rc, ln)); // RC 9-
        assert!(weekly_item_in_dan_window(11.6, true, rc, ln)); // Mora LN Yuugure--
        assert!(!weekly_item_in_dan_window(8.0, true, rc, ln)); // Into Gray LN 8
    }

    #[test]
    fn progress_report_excludes_nf_and_ez_from_weeks_and_retries() {
        let w1 = 1_795_000_000;
        let mut s_nf = mk_score(2, 100, w1 + 14 * 86_400, 99.5, 790, 10, 0, 320.0);
        s_nf.mods_json = r#"["NF"]"#.to_string();
        let mut s_ez = mk_score(3, 100, w1 + 14 * 86_400 + 60, 99.0, 780, 20, 0, 300.0);
        s_ez.mods_json = r#"[{"acronym":"EZ"}]"#.to_string();
        let s_clean = mk_score(1, 100, w1, 93.0, 500, 250, 8, 180.0);
        let scores = vec![s_clean, s_nf, s_ez];

        let mut metrics = HashMap::new();
        metrics.insert((100, 100), BeatmapRateMetricsRecord { beatmap_id: 100, rate_pct: 100, is_ranked_rate: true, rosu_sr: 5.0, rosu_pp_92: 180.0, rosu_pp_94: 200.0, rosu_pp_95: 215.0, rosu_pp_96: 230.0, rosu_pp_97: 250.0, rosu_pp_98: 270.0, rosu_pp_99: 300.0, is_vibro_at_rate: false, max_combo: 800, n_objects: 800, n_hold_notes: 0, is_convert: false });
        let mut styles = HashMap::new();
        styles.insert(100, "jumpstream".to_string());
        let mut metas = HashMap::new();
        metas.insert(100, (50, "Test".to_string(), "A".to_string(), "4K".to_string()));

        let rep = build_progress_report_from_data(&scores, &metrics, &HashMap::new(), &styles, &HashMap::new(), &metas);
        assert_eq!(rep.total_passed, 1);
        assert_eq!(rep.total_weeks, 1);
        assert!((rep.weeks[0].avg_acc_305 - 93.0).abs() < 1e-6);
        assert!((rep.weeks[0].best_pp - 180.0).abs() < 1e-6);
        assert!(rep.retry_summaries.is_empty());
        assert_eq!(rep.improved_maps_count, 0);
    }
}