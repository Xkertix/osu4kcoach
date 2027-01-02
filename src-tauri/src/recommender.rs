use crate::db::{
    BeatmapRecord, CachedMapAnalysis, DailyWarmupState, Database, PlayerProfile, SkillBars,
};
use crate::hash_utils::{md5_hex, sha256_hex};
use crate::osu_api::{ApiBeatmap, ApiBeatmapset, ApiScore, OsuClient};
use crate::osu_parser::parse_osu_4k;
use crate::player_profiler::{
    compute_acc_305, compute_beatmap_rate_metrics, ensure_rate_metrics_from_osu_path,
    has_disqualifying_mod,
};
use crate::pp_push::is_ranked_or_approved_status;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::{Duration, Instant};
use tokio::sync::Semaphore;
use tokio::task::JoinSet;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MapCard {
    pub beatmap_id: i64,
    pub beatmapset_id: i64,
    pub title: String,
    pub artist: String,
    pub version: String,
    pub creator: String,
    pub status: String,
    pub star_rating: f64,
    pub effective_sr: f64,
    pub bpm: f64,
    pub total_length: i64,
    pub hit_length: i64,
    pub avg_nps: f64,
    pub peak_nps: f64,
    pub ln_percent: f64,
    pub chordjack_score: f64,
    pub speedjack_score: f64,
    pub style_label: String,
    pub density_profile: Vec<f64>,
    pub genre_name: String,
    pub language_name: String,
    pub tags: String,
    pub favourite_count: i64,
    pub play_count: i64,
    pub cover_url: String,
    pub preview_url: String,
    pub is_new: bool,
    pub in_queue: bool,
    pub music_vote: i32,
    pub recommended_rate: Option<f64>,
    pub recommendation_tag: Option<String>,
    pub warmup_stage: Option<u8>,
    pub warmup_done: bool,
    pub taste_match_score: f64,
}

fn default_jack_type() -> String {
    "all".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FilterParams {
    pub tab: String,          // "discover" | "pp_farm" | "push" | "rate_adjust"
    pub style: String,        // "all" | "Tech" | "Stamina" | "Speed" | "Jack"
    #[serde(default = "default_jack_type")]
    pub jack_type: String,    // "all" | "chordjack" | "speedjack"
    pub mood: String,         // "chill" | "normal" | "tryhard"
    pub status: String,       // "ranked_loved" | "ranked" | "loved" | "unranked" | "all"
    pub bpm_min: f64,
    pub bpm_max: f64,
    pub length_min: i64,
    pub length_max: i64,
    #[serde(default)]
    pub min_ln_percent: f64,
    pub max_ln_percent: f64,
    #[serde(default)]
    pub min_chordjack: f64,
    pub max_chordjack: f64,
    pub music_vibe: String,   // "all" | "electronic" | "anime" | "rock" | "instrumental"
    pub only_popular: bool,
    pub batch_size: usize,
    pub page_offset: usize,
    #[serde(default)]
    pub exclude_set_ids: Vec<i64>,
    #[serde(default)]
    pub deep_search: bool,
    #[serde(default)]
    pub only_new_unplayed: bool,
    #[serde(default)]
    pub include_stamina_traps: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WarmupPayload {
    pub cards: Vec<MapCard>,
    pub progress: DailyWarmupState,
}

pub fn mood_offset(mood: &str) -> f64 {
    match mood {
        "chill" => -0.30,
        "tryhard" => 0.25,
        _ => 0.0,
    }
}

fn accuracy_factor(acc: f64) -> f64 {
    if acc < 0.93 {
        0.92 + ((acc - 0.90).max(0.0) * 1.5)
    } else if acc < 0.97 {
        0.965 + ((acc - 0.93) * 0.875)
    } else {
        1.0 + ((acc - 0.97).min(0.03) * 0.6)
    }
}

fn api_score_acc_305_frac(s: &ApiScore) -> f64 {
    let total_hits = s.n320 + s.n300 + s.n200 + s.n100 + s.n50 + s.n_miss;
    if total_hits > 0 {
        (compute_acc_305(s.n320, s.n300, s.n200, s.n100, s.n50, s.n_miss) / 100.0).clamp(0.0, 1.0)
    } else if s.accuracy <= 1.0 {
        s.accuracy.clamp(0.0, 1.0)
    } else {
        (s.accuracy / 100.0).clamp(0.0, 1.0)
    }
}

fn resolve_profile_score_sr(
    db: &Database,
    s: &ApiScore,
    sr_cache: &mut HashMap<(i64, i32), Option<f64>>,
) -> Option<f64> {
    let rate_pct = s.rate_pct.max(25);
    let cached = *sr_cache.entry((s.beatmap_id, rate_pct)).or_insert_with(|| {
        if let Ok(Some(m)) = db.get_beatmap_rate_metrics(s.beatmap_id, rate_pct) {
            if m.rosu_sr > 0.0 {
                return Some(m.rosu_sr);
            }
        }
        if let Ok(Some(bm)) = db.get_beatmap(s.beatmap_id) {
            if !bm.osu_file_path.is_empty() {
                if let Ok(m) = ensure_rate_metrics_from_osu_path(
                    db,
                    s.beatmap_id,
                    &bm.osu_file_path,
                    rate_pct,
                ) {
                    if m.rosu_sr > 0.0 {
                        return Some(m.rosu_sr);
                    }
                }
            }
        }
        None
    });
    if cached.is_some() {
        cached
    } else if rate_pct == 100 && s.star_rating > 0.3 {
        Some(s.star_rating)
    } else {
        None
    }
}

pub(crate) struct ProfileComfortStats {
    pub comfort_sr: f64,
    pub comfort_pp: f64,
    pub comfort_bpm: f64,
    pub top_peak_sr: f64,
    pub recent_valid_count: usize,
    pub recent_median_sr: f64,
    pub top_mid_sr: f64,
}

pub(crate) fn compute_profile_comfort_stats(
    db: &Database,
    best_scores: &[ApiScore],
    recent_scores: &[ApiScore],
) -> ProfileComfortStats {
    let best_4k_valid: Vec<&ApiScore> = best_scores
        .iter()
        .filter(|s| (s.cs - 4.0).abs() < 0.15 && !has_disqualifying_mod(&s.mods_json))
        .collect();
    let best_valid: Vec<&ApiScore> = if best_4k_valid.is_empty() {
        best_scores
            .iter()
            .filter(|s| !has_disqualifying_mod(&s.mods_json))
            .collect()
    } else {
        best_4k_valid
    };

    let mut sr_cache: HashMap<(i64, i32), Option<f64>> = HashMap::new();

    // Recent valid scores (skip fails, disqualified mods, <90% acc_305, and scores missing rate SR)
    let mut recent_eff_srs: Vec<f64> = Vec::new();
    let mut recent_bpms: Vec<f64> = Vec::new();
    for s in recent_scores.iter() {
        if !s.passed || s.rank == "F" || has_disqualifying_mod(&s.mods_json) {
            continue;
        }
        if (s.cs - 4.0).abs() > 0.15 {
            continue;
        }
        let acc_305 = api_score_acc_305_frac(s);
        if acc_305 < 0.90 {
            continue;
        }
        let Some(sr) = resolve_profile_score_sr(db, s, &mut sr_cache) else {
            continue;
        };
        if sr <= 0.3 {
            continue;
        }
        let rate = (s.rate_pct.max(25) as f64) / 100.0;
        let eff_sr = sr * accuracy_factor(acc_305);
        recent_eff_srs.push(eff_sr);
        recent_bpms.push(s.bpm * rate);
        if recent_eff_srs.len() >= 30 {
            break;
        }
    }

    let recent_valid_count = recent_eff_srs.len();
    recent_eff_srs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let recent_median_sr = median(&recent_eff_srs);

    // Top 100 percentiles 25-70 (no upper outliers, no disqualified mods, exact rate metrics)
    let mut top_eff_srs: Vec<f64> = Vec::new();
    let mut top_bpms: Vec<f64> = Vec::new();
    let mut top_pps: Vec<f64> = Vec::new();
    for s in &best_valid {
        let Some(sr) = resolve_profile_score_sr(db, s, &mut sr_cache) else {
            continue;
        };
        if sr <= 0.3 {
            continue;
        }
        let acc_305 = api_score_acc_305_frac(s);
        let rate = (s.rate_pct.max(25) as f64) / 100.0;
        top_eff_srs.push(sr * accuracy_factor(acc_305));
        top_bpms.push(s.bpm * rate);
        if let Some(pp) = s.pp {
            top_pps.push(pp);
        }
    }
    top_eff_srs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let top_peak_sr = top_eff_srs.last().copied().unwrap_or(3.0);

    let top_mid_sr = if top_eff_srs.len() >= 4 {
        let lo = (top_eff_srs.len() * 25) / 100;
        let hi = ((top_eff_srs.len() * 70) / 100)
            .max(lo + 1)
            .min(top_eff_srs.len());
        let slice = &top_eff_srs[lo..hi];
        slice.iter().sum::<f64>() / slice.len() as f64
    } else if !top_eff_srs.is_empty() {
        median(&top_eff_srs)
    } else {
        2.5
    };

    top_pps.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let comfort_pp = if top_pps.len() >= 4 {
        let lo = (top_pps.len() * 25) / 100;
        let hi = ((top_pps.len() * 70) / 100)
            .max(lo + 1)
            .min(top_pps.len());
        median(&top_pps[lo..hi])
    } else {
        median(&top_pps)
    };

    let mut all_bpms = top_bpms;
    all_bpms.extend(recent_bpms);
    all_bpms.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let comfort_bpm = if all_bpms.is_empty() {
        160.0
    } else {
        median(&all_bpms)
    };

    let comfort_sr = if recent_valid_count >= 5 {
        0.60 * recent_median_sr + 0.40 * top_mid_sr
    } else if recent_valid_count > 0 {
        let w = (recent_valid_count as f64 / 10.0).min(0.55);
        w * recent_median_sr + (1.0 - w) * top_mid_sr
    } else {
        top_mid_sr
    };

    ProfileComfortStats {
        comfort_sr,
        comfort_pp,
        comfort_bpm,
        top_peak_sr,
        recent_valid_count,
        recent_median_sr,
        top_mid_sr,
    }
}

fn median(sorted: &[f64]) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let mid = sorted.len() / 2;
    if sorted.len() % 2 == 0 {
        (sorted[mid - 1] + sorted[mid]) / 2.0
    } else {
        sorted[mid]
    }
}

pub fn today_str() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

pub async fn build_or_refresh_profile(
    db: &Arc<Database>,
    api: &Arc<OsuClient>,
    username: &str,
) -> Result<PlayerProfile, String> {
    let user = api.fetch_user(username).await?;
    let best_scores = api.fetch_user_best_scores(user.id, 100).await?;
    let recent_scores = api.fetch_user_recent_scores(user.id, 100).await?;
    let extra_best = if best_scores.len() >= 100 {
        api.fetch_user_best_offset(user.id, 100, 100).await.unwrap_or_default()
    } else {
        Vec::new()
    };
    let recent_passes = api.fetch_user_recent_passes(user.id, 100).await.unwrap_or_default();
    let taste_sets = api.fetch_user_taste_beatmapsets(user.id).await;

    let mut top_ids: HashSet<i64> = HashSet::new();
    let top_records: Vec<crate::db::PlayerScoreRecord> = best_scores
        .iter()
        .filter(|s| s.score_id != 0)
        .map(|s| {
            top_ids.insert(s.score_id);
            crate::player_profiler::api_score_to_record(s, true)
        })
        .collect();
    let mut extra_scores: Vec<&ApiScore> = Vec::new();
    let mut seen_extra: HashSet<i64> = HashSet::new();
    for s in recent_scores.iter().chain(recent_passes.iter()).chain(extra_best.iter()) {
        if s.score_id != 0 && !top_ids.contains(&s.score_id) && seen_extra.insert(s.score_id) {
            extra_scores.push(s);
        }
    }
    let recent_records: Vec<crate::db::PlayerScoreRecord> = extra_scores
        .iter()
        .map(|s| crate::player_profiler::api_score_to_record(s, false))
        .collect();
    let mut missing_status_ids: Vec<i64> = Vec::new();
    let mut seen_bm_st: HashSet<i64> = HashSet::new();
    for s in recent_scores.iter().chain(recent_passes.iter()).chain(best_scores.iter()).chain(extra_best.iter()) {
        let mut got_status = false;
        if let Some(ref bm) = s.beatmap {
            if bm.id > 0 && !bm.checksum.is_empty() {
                let _ = db.migrate_negative_beatmap_id_by_md5(
                    &bm.checksum,
                    bm.id,
                    Some(s.beatmapset_id),
                    Some(&bm.status),
                );
            }
            if bm.id > 0 && !bm.status.trim().is_empty() {
                let _ = db.update_beatmap_status_and_set(bm.id, s.beatmapset_id, &bm.status.trim().to_ascii_lowercase());
                got_status = true;
            }
        }
        if !got_status && s.beatmap_id > 0 && seen_bm_st.insert(s.beatmap_id) && missing_status_ids.len() < 500 {
            missing_status_ids.push(s.beatmap_id);
        }
    }
    if !missing_status_ids.is_empty() {
        if let Ok(statuses) = api.fetch_beatmap_statuses(&missing_status_ids).await {
            for (bmid, set_id, status) in statuses {
                let _ = db.update_beatmap_status_and_set(bmid, set_id, &status);
            }
        }
    }
    if !top_records.is_empty() {
        let _ = db.replace_top100_scores(&top_records);
        let pairs: Vec<(i64, i64)> = best_scores.iter().map(|s| (s.score_id, s.beatmapset_id)).collect();
        let _ = db.update_player_score_beatmapset_ids(&pairs);
    }
    if !recent_records.is_empty() {
        let _ = db.upsert_recent_scores(&recent_records);
        let pairs: Vec<(i64, i64)> = extra_scores.iter().map(|s| (s.score_id, s.beatmapset_id)).collect();
        let _ = db.update_player_score_beatmapset_ids(&pairs);
    }
    let _ = crate::player_profiler::recompute_skill_profiles(db, chrono::Utc::now().timestamp());

    // Filter 4K scores
    let best_4k: Vec<&ApiScore> = best_scores
        .iter()
        .filter(|s| (s.cs - 4.0).abs() < 0.15 && s.star_rating > 0.3)
        .collect();
    let best_use: Vec<&ApiScore> = if best_4k.is_empty() {
        best_scores.iter().filter(|s| s.star_rating > 0.3).collect()
    } else {
        best_4k
    };

    // Mark Top 100 and recent as played in SQLite
    let mut played_entries: Vec<(i64, i64, &str)> = Vec::new();
    let mut known_bmids = Vec::new();
    let mut known_setids = HashSet::new();
    for s in &best_scores {
        played_entries.push((s.beatmap_id, s.beatmapset_id, "played_top"));
        known_bmids.push(s.beatmap_id);
        if s.beatmapset_id > 0 {
            known_setids.insert(s.beatmapset_id);
        }
    }
    for s in &recent_scores {
        played_entries.push((s.beatmap_id, s.beatmapset_id, "played_recent"));
        known_bmids.push(s.beatmap_id);
        if s.beatmapset_id > 0 {
            known_setids.insert(s.beatmapset_id);
        }
    }
    let _ = db.add_many_played(&played_entries);

    let ProfileComfortStats {
        comfort_sr,
        comfort_pp,
        comfort_bpm,
        top_peak_sr,
        recent_valid_count,
        recent_median_sr,
        top_mid_sr,
    } = compute_profile_comfort_stats(db, &best_scores, &recent_scores);

    // Build music taste weights from favourite + most_played + top 100
    let mut taste_counts: HashMap<(String, String), f64> = HashMap::new();
    for bs in &taste_sets {
        accumulate_taste(&mut taste_counts, bs, 1.2);
    }
    for s in best_use.iter().take(40) {
        if let Some(bs) = &s.beatmapset {
            accumulate_taste(&mut taste_counts, bs, 0.7);
        }
    }
    for ((key, cat), score) in taste_counts {
        let clamped = score.clamp(0.2, 8.0);
        let _ = db.upsert_taste_weight(&key, &cat, clamped, "profile", true);
    }

    // Analyze up to 12 representative maps from Top 100 & recent in parallel
    let mut sample_maps: Vec<(ApiBeatmap, ApiBeatmapset)> = Vec::new();
    let mut seen_samples = HashSet::new();
    for s in best_use.iter().copied().take(12).chain(recent_scores.iter().take(6)) {
        if seen_samples.insert(s.beatmap_id) {
            if let (Some(bm), Some(bs)) = (&s.beatmap, &s.beatmapset) {
                if (bm.cs - 4.0).abs() < 0.15 {
                    sample_maps.push((bm.clone(), bs.clone()));
                }
            }
        }
        if sample_maps.len() >= 12 {
            break;
        }
    }

    let analyzed_samples = analyze_batch_parallel(db, api, sample_maps).await;
    let mut tech_sum = 0.0;
    let mut stam_sum = 0.0;
    let mut spd_sum = 0.0;
    let mut jack_sum = 0.0;
    let analyzed_cnt = analyzed_samples.len();

    for cached in &analyzed_samples {
        tech_sum += cached.tech_score;
        stam_sum += cached.stream_score.max(28.0) * 0.35 + (cached.hit_length as f64 / 2.2).min(60.0);
        spd_sum += cached.stream_score;
        jack_sum += cached.chordjack_score.max(cached.speedjack_score);
    }

    let sr_base = (comfort_sr / 7.5 * 100.0).clamp(18.0, 96.0);
    let skills = if analyzed_cnt > 0 {
        let n = analyzed_cnt as f64;
        SkillBars {
            tech: ((tech_sum / n) * 0.55 + sr_base * 0.45).clamp(12.0, 99.0).round(),
            stamina: ((stam_sum / n) * 0.55 + sr_base * 0.45).clamp(12.0, 99.0).round(),
            speed: ((spd_sum / n) * 0.55 + sr_base * 0.45).clamp(12.0, 99.0).round(),
            jack: ((jack_sum / n) * 0.50 + sr_base * 0.40).clamp(10.0, 99.0).round(),
        }
    } else {
        SkillBars {
            tech: sr_base.round(),
            stamina: sr_base.round(),
            speed: sr_base.round(),
            jack: (sr_base * 0.85).round(),
        }
    };

    let profile = PlayerProfile {
        user_id: user.id,
        username: user.username,
        avatar_url: user.avatar_url,
        country_code: user.country_code,
        pp: (user.pp * 10.0).round() / 10.0,
        global_rank: user.global_rank,
        comfort_sr: (comfort_sr * 100.0).round() / 100.0,
        comfort_pp: (comfort_pp * 10.0).round() / 10.0,
        comfort_bpm: comfort_bpm.round(),
        top_peak_sr: (top_peak_sr * 100.0).round() / 100.0,
        recent_valid_count,
        recent_median_sr: (recent_median_sr * 100.0).round() / 100.0,
        top_mid_sr: (top_mid_sr * 100.0).round() / 100.0,
        skills,
        known_played_beatmap_ids: known_bmids,
        known_played_set_ids: known_setids.into_iter().collect(),
        updated_at: chrono::Utc::now().timestamp(),
    };

    let _ = db.update_config_profile(&profile);
    let _ = db.save_player_snapshot(&profile);
    Ok(profile)
}

async fn analyze_batch_parallel(
    db: &Arc<Database>,
    api: &Arc<OsuClient>,
    items: Vec<(ApiBeatmap, ApiBeatmapset)>,
) -> Vec<CachedMapAnalysis> {
    let sem = Arc::new(Semaphore::new(5));
    let mut join_set = JoinSet::new();

    for (bm, bs) in items {
        let db_c = Arc::clone(db);
        let api_c = Arc::clone(api);
        let sem_c = Arc::clone(&sem);
        join_set.spawn(async move {
            let _permit = sem_c.acquire_owned().await.ok()?;
            match tokio::time::timeout(
                Duration::from_secs(6),
                ensure_analyzed_map(&db_c, &api_c, &bm, &bs),
            )
            .await
            {
                Ok(Ok(res)) => Some(res),
                _ => None,
            }
        });
    }

    let mut out = Vec::new();
    while let Some(res) = join_set.join_next().await {
        if let Ok(Some(item)) = res {
            out.push(item);
        }
    }
    out
}

fn accumulate_taste(
    map: &mut HashMap<(String, String), f64>,
    bs: &ApiBeatmapset,
    weight: f64,
) {
    if !bs.genre_name.is_empty() && bs.genre_name != "Unspecified" {
        *map.entry((
            format!("genre:{}", bs.genre_name.to_lowercase()),
            "genre".to_string(),
        ))
        .or_insert(0.0) += weight * 1.4;
    }
    if !bs.language_name.is_empty() && bs.language_name != "Unspecified" {
        *map.entry((
            format!("lang:{}", bs.language_name.to_lowercase()),
            "language".to_string(),
        ))
        .or_insert(0.0) += weight * 0.9;
    }
    if !bs.artist.is_empty() {
        *map.entry((
            format!("artist:{}", bs.artist.to_lowercase()),
            "artist".to_string(),
        ))
        .or_insert(0.0) += weight * 1.6;
    }
    for tag in bs.tags.split_whitespace().take(12) {
        let clean = tag.trim().to_lowercase();
        if clean.len() >= 3 && clean.is_ascii() {
            *map.entry((format!("tag:{clean}"), "tag".to_string()))
                .or_insert(0.0) += weight * 0.5;
        }
    }
}

pub fn apply_music_vote_weights(
    db: &Arc<Database>,
    bs_genre: &str,
    bs_lang: &str,
    bs_artist: &str,
    bs_tags: &str,
    delta_sign: f64,
) {
    if !bs_genre.is_empty() && bs_genre != "Unspecified" {
        let _ = db.upsert_taste_weight(
            &format!("genre:{}", bs_genre.to_lowercase()),
            "genre",
            delta_sign * 2.5,
            "feedback",
            false,
        );
    }
    if !bs_lang.is_empty() && bs_lang != "Unspecified" {
        let _ = db.upsert_taste_weight(
            &format!("lang:{}", bs_lang.to_lowercase()),
            "language",
            delta_sign * 1.4,
            "feedback",
            false,
        );
    }
    if !bs_artist.is_empty() {
        let _ = db.upsert_taste_weight(
            &format!("artist:{}", bs_artist.to_lowercase()),
            "artist",
            delta_sign * 3.0,
            "feedback",
            false,
        );
    }
    for tag in bs_tags.split_whitespace().take(8) {
        let clean = tag.trim().to_lowercase();
        if clean.len() >= 3 && clean.is_ascii() {
            let _ = db.upsert_taste_weight(
                &format!("tag:{clean}"),
                "tag",
                delta_sign * 0.9,
                "feedback",
                false,
            );
        }
    }
}

pub async fn ensure_analyzed_map(
    db: &Arc<Database>,
    api: &Arc<OsuClient>,
    bm: &ApiBeatmap,
    bs: &ApiBeatmapset,
) -> Result<CachedMapAnalysis, String> {
    if let Ok(Some(cached)) = db.get_cached_analysis(bm.id) {
        return Ok(cached);
    }
    let osu_text = api.fetch_osu_file(bm.id).await?;
    let parsed = parse_osu_4k(&osu_text)?;
    let entry = CachedMapAnalysis {
        beatmap_id: bm.id,
        beatmapset_id: bs.id,
        title: bs.title.clone(),
        artist: bs.artist.clone(),
        version: bm.version.clone(),
        creator: bs.creator.clone(),
        status: bm.status.clone(),
        star_rating: bm.difficulty_rating,
        bpm: if bm.bpm > 0.0 { bm.bpm } else { parsed.estimated_bpm },
        total_length: bm.total_length,
        hit_length: bm.hit_length,
        genre_id: bs.genre_id,
        genre_name: bs.genre_name.clone(),
        language_id: bs.language_id,
        language_name: bs.language_name.clone(),
        tags: bs.tags.clone(),
        favourite_count: bs.favourite_count,
        play_count: bs.play_count,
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
    let _ = db.save_cached_analysis(&entry);

    let bytes = osu_text.as_bytes();
    let in_lib = db
        .get_beatmap(bm.id)
        .ok()
        .flatten()
        .map(|b| b.in_lazer_library)
        .unwrap_or(false);
    let style_tags_json =
        serde_json::to_string(&parsed.style_tags).unwrap_or_else(|_| "[]".to_string());
    let bm_rec = BeatmapRecord {
        beatmap_id: bm.id,
        beatmapset_id: bs.id,
        key_count: parsed.key_count as i32,
        ranked_status: bm.status.clone(),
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
        in_lazer_library: in_lib,
        sha256_hash: sha256_hex(bytes),
        md5_hash: md5_hex(bytes),
        osu_file_path: String::new(),
        indexed_at: chrono::Utc::now().timestamp(),
    };
    let _ = db.upsert_beatmap(&bm_rec);
    if let Ok(m100) = compute_beatmap_rate_metrics(bytes, bm.id, 100, &parsed.head_times_by_col) {
        let _ = db.upsert_beatmap_rate_metrics(&m100);
    }
    if is_ranked_or_approved_status(&bm.status) {
        for r in [75, 150] {
            if let Ok(mr) = compute_beatmap_rate_metrics(bytes, bm.id, r, &parsed.head_times_by_col) {
                let _ = db.upsert_beatmap_rate_metrics(&mr);
            }
        }
    }
    Ok(entry)
}

fn compute_taste_score(
    map: &CachedMapAnalysis,
    weights: &HashMap<String, f64>,
) -> f64 {
    let mut score = 0.0;
    if !map.genre_name.is_empty() {
        if let Some(w) = weights.get(&format!("genre:{}", map.genre_name.to_lowercase())) {
            score += w;
        }
    }
    if !map.language_name.is_empty() {
        if let Some(w) = weights.get(&format!("lang:{}", map.language_name.to_lowercase())) {
            score += w;
        }
    }
    if !map.artist.is_empty() {
        if let Some(w) = weights.get(&format!("artist:{}", map.artist.to_lowercase())) {
            score += w * 1.25;
        }
    }
    for tag in map.tags.split_whitespace().take(12) {
        let clean = tag.trim().to_lowercase();
        if let Some(w) = weights.get(&format!("tag:{clean}")) {
            score += w * 0.45;
        }
    }
    let fav_bonus = ((map.favourite_count.max(0) as f64 + 1.0).ln() * 0.65).min(4.0);
    score + fav_bonus
}

fn matches_music_vibe(vibe: &str, genre: &str, lang: &str, tags: &str) -> bool {
    if vibe == "all" || vibe.is_empty() {
        return true;
    }
    let g = genre.to_lowercase();
    let l = lang.to_lowercase();
    let t = tags.to_lowercase();
    match vibe {
        "electronic" => {
            g.contains("electronic")
                || g.contains("techno")
                || g.contains("dance")
                || t.contains("edm")
                || t.contains("hardcore")
                || t.contains("happycore")
                || t.contains("hardstyle")
                || t.contains("dubstep")
                || t.contains("dnb")
                || t.contains("drum")
                || t.contains("trance")
                || t.contains("synth")
                || t.contains("speedcore")
                || t.contains("breakcore")
                || t.contains("electronic")
                || t.contains("electro")
        }
        "anime" => {
            g.contains("anime")
                || (g.contains("pop") && l.contains("japanese"))
                || t.contains("anime")
                || t.contains("j-pop")
                || t.contains("jpop")
                || t.contains("vocaloid")
                || t.contains("utaite")
                || t.contains("touhou")
                || t.contains("doujin")
        }
        "rock" => {
            g.contains("rock")
                || g.contains("metal")
                || t.contains("rock")
                || t.contains("metal")
                || t.contains("punk")
                || t.contains("guitar")
        }
        "instrumental" => {
            g.contains("classical")
                || g.contains("jazz")
                || g.contains("novelty")
                || l.contains("instrumental")
                || t.contains("instrumental")
                || t.contains("piano")
                || t.contains("orchestra")
                || t.contains("soundtrack")
        }
        _ => true,
    }
}

fn build_search_query(
    vibe: &str,
    style: &str,
    jack_type: &str,
    tab: &str,
    page_step: usize,
) -> String {
    let vibe_kw = match vibe {
        "electronic" => "electronic",
        "anime" => "anime",
        "rock" => "rock",
        "instrumental" => "instrumental",
        _ => "",
    };
    let style_kw = match style {
        "Tech" => {
            const TECH_Q: &[&str] = &["tech", "ln", "long note", "hybrid", "sv", "dump", ""];
            TECH_Q[page_step % TECH_Q.len()]
        }
        "Stamina" => {
            const STAM_Q: &[&str] = &["stream", "stamina", "jumpstream", "handstream", ""];
            STAM_Q[page_step % STAM_Q.len()]
        }
        "Speed" => {
            const SPD_Q: &[&str] = &["speed", "stream", "jumpstream", ""];
            SPD_Q[page_step % SPD_Q.len()]
        }
        "Jack" | "light_jack" => match jack_type {
            "chordjack" => {
                const CJ_Q: &[&str] = &["chordjack", "cj", "jack", ""];
                CJ_Q[page_step % CJ_Q.len()]
            }
            "speedjack" => {
                const SJ_Q: &[&str] = &["speedjack", "minijack", "jack", ""];
                SJ_Q[page_step % SJ_Q.len()]
            }
            _ => {
                const JACK_Q: &[&str] = &["jack", "chordjack", "speedjack", "minijack", "cj", ""];
                JACK_Q[page_step % JACK_Q.len()]
            }
        },
        _ => {
            if tab == "pp_farm" {
                const PP_Q: &[&str] = &["", "mania", "tv size"];
                PP_Q[page_step % PP_Q.len()]
            } else {
                const ALL_Q: &[&str] = &["", "mania", "4k"];
                ALL_Q[page_step % ALL_Q.len()]
            }
        }
    };

    match (vibe_kw.is_empty(), style_kw.is_empty()) {
        (true, true) => String::new(),
        (false, true) => vibe_kw.to_string(),
        (true, false) => style_kw.to_string(),
        (false, false) => {
            if page_step % 2 == 0 {
                format!("{vibe_kw} {style_kw}")
            } else {
                style_kw.to_string()
            }
        }
    }
}

fn to_map_card(
    m: &CachedMapAnalysis,
    is_new: bool,
    queue_ids: &HashSet<i64>,
    votes: &HashMap<i64, i32>,
    taste_weights: &HashMap<String, f64>,
    recommended_rate: Option<f64>,
    recommendation_tag: Option<String>,
    warmup_stage: Option<u8>,
    warmup_done: bool,
) -> MapCard {
    let rate = recommended_rate.unwrap_or(1.0);
    let effective_sr = ((m.star_rating * rate.powf(0.85)) * 100.0).round() / 100.0;
    let bpm = ((m.bpm * rate) * 10.0).round() / 10.0;
    let total_length = ((m.total_length as f64) / rate).round() as i64;
    let hit_length = ((m.hit_length as f64) / rate).round() as i64;
    let avg_nps = ((m.avg_nps * rate) * 10.0).round() / 10.0;
    let peak_nps = ((m.peak_nps * rate) * 10.0).round() / 10.0;

    MapCard {
        beatmap_id: m.beatmap_id,
        beatmapset_id: m.beatmapset_id,
        title: m.title.clone(),
        artist: m.artist.clone(),
        version: m.version.clone(),
        creator: m.creator.clone(),
        status: m.status.clone(),
        star_rating: (m.star_rating * 100.0).round() / 100.0,
        effective_sr,
        bpm,
        total_length,
        hit_length,
        avg_nps,
        peak_nps,
        ln_percent: m.ln_percent,
        chordjack_score: m.chordjack_score,
        speedjack_score: m.speedjack_score,
        style_label: m.style_label.clone(),
        density_profile: m.density_profile.clone(),
        genre_name: m.genre_name.clone(),
        language_name: m.language_name.clone(),
        tags: m.tags.clone(),
        favourite_count: m.favourite_count,
        play_count: m.play_count,
        cover_url: format!("https://assets.ppy.sh/beatmaps/{}/covers/cover.jpg", m.beatmapset_id),
        preview_url: format!("https://b.ppy.sh/preview/{}.mp3", m.beatmapset_id),
        is_new,
        in_queue: queue_ids.contains(&m.beatmap_id),
        music_vote: votes.get(&m.beatmapset_id).copied().unwrap_or(0),
        recommended_rate,
        recommendation_tag,
        warmup_stage,
        warmup_done,
        taste_match_score: (compute_taste_score(m, taste_weights) * 10.0).round() / 10.0,
    }
}

pub async fn get_warmup_cards(
    db: &Arc<Database>,
    api: &Arc<OsuClient>,
    profile: &PlayerProfile,
    mood: &str,
    use_new_maps: bool,
) -> Result<WarmupPayload, String> {
    let date = today_str();
    let mut progress = db
        .get_or_create_daily_warmup(&date)
        .map_err(|e| format!("Błąd odczytu rozgrzewki: {e}"))?;

    let base_sr = (profile.comfort_sr + mood_offset(mood)).max(1.2);
    let targets = [
        (1u8, (base_sr * 0.80).max(1.0)),
        (2u8, (base_sr * 0.90).max(1.2)),
        (3u8, (base_sr * 0.97).max(1.4)),
    ];

    let (excluded_bm, excluded_set) = db.get_excluded_ids().unwrap_or_default();
    let queue_ids = db.get_queue_ids().unwrap_or_default();
    let votes = db.get_all_music_feedback().unwrap_or_default();
    let taste_weights: HashMap<String, f64> = db
        .get_taste_weights()
        .unwrap_or_default()
        .into_iter()
        .map(|w| (w.key, w.weight))
        .collect();

    let mut pool = db.get_cached_maps_pool(350).unwrap_or_default();
    let familiar_set: HashSet<i64> = profile.known_played_beatmap_ids.iter().copied().collect();
    let max_warmup_bpm = if mood == "chill" {
        (profile.comfort_bpm * 1.08).clamp(150.0, 200.0)
    } else {
        (profile.comfort_bpm * 1.22).clamp(170.0, 230.0)
    };

    let eligible_in_pool = pool
        .iter()
        .filter(|m| {
            m.star_rating >= targets[0].1 - 0.55
                && m.star_rating <= targets[2].1 + 0.45
                && m.bpm <= max_warmup_bpm + 10.0
                && m.chordjack_score <= 45.0
                && (!use_new_maps
                    || (!excluded_bm.contains(&m.beatmap_id)
                        && !excluded_set.contains(&m.beatmapset_id)))
        })
        .count();

    if use_new_maps || pool.len() < 24 || eligible_in_pool < 9 {
        for (p_idx, sort_mode) in [(1usize, "favourites"), (2usize, "plays")] {
            let sets = api
                .search_candidates("ranked", "", sort_mode, p_idx)
                .await
                .unwrap_or_default();
            let mut to_analyze: Vec<(ApiBeatmap, ApiBeatmapset)> = Vec::new();
            for bs in sets {
                if let Some(bm) = bs.beatmaps.iter().find(|bm| {
                    bm.mode_int == 3
                        && (bm.cs - 4.0).abs() < 0.15
                        && bm.bpm <= max_warmup_bpm + 20.0
                        && bm.difficulty_rating >= targets[0].1 - 0.65
                        && bm.difficulty_rating <= targets[2].1 + 0.55
                        && (!use_new_maps
                            || (!excluded_bm.contains(&bm.id) && !excluded_set.contains(&bs.id)))
                }) {
                    if !pool.iter().any(|x| x.beatmap_id == bm.id) {
                        to_analyze.push((bm.clone(), bs.clone()));
                    }
                }
                if to_analyze.len() >= 22 {
                    break;
                }
            }
            let analyzed = analyze_batch_parallel(db, api, to_analyze).await;
            pool.extend(analyzed);
            if pool.len() >= 45 {
                break;
            }
        }
    }

    let mut selected_maps: Vec<CachedMapAnalysis> = Vec::new();
    let mut used_sets: HashSet<i64> = HashSet::new();
    let mut used_styles: HashSet<String> = HashSet::new();

    for (idx, (_stage, target_sr)) in targets.iter().enumerate() {
        let prev_sr = selected_maps.last().map(|m| m.star_rating).unwrap_or(0.0);
        let max_sr_bound = match idx {
            0 => base_sr * 0.85,
            1 => base_sr * 0.94,
            _ => base_sr * 1.02,
        };

        let mut picked_stage = false;
        for pass in 0..4u8 {
            if picked_stage {
                break;
            }
            let (cj_cap, bpm_cap, sr_min_p, sr_max_p, penalize_repeat_style, respect_new) =
                match pass {
                    0 => (
                        42.0,
                        max_warmup_bpm,
                        prev_sr + 0.05,
                        max_sr_bound + 0.20,
                        true,
                        use_new_maps,
                    ),
                    1 => (
                        52.0,
                        max_warmup_bpm + 18.0,
                        prev_sr,
                        max_sr_bound + 0.45,
                        false,
                        use_new_maps,
                    ),
                    2 => (
                        68.0,
                        max_warmup_bpm + 40.0,
                        (targets[0].1 - 0.80).max(0.8),
                        targets[2].1 + 0.90,
                        false,
                        use_new_maps,
                    ),
                    _ => (
                        75.0,
                        max_warmup_bpm + 55.0,
                        (targets[0].1 - 1.0).max(0.8),
                        (targets[2].1 + 1.15).min(max_sr_bound + 0.65),
                        false,
                        false,
                    ),
                };

            let mut ranked_candidates: Vec<(f64, &CachedMapAnalysis)> = pool
                .iter()
                .filter(|m| !used_sets.contains(&m.beatmapset_id))
                .filter(|m| m.chordjack_score <= cj_cap)
                .filter(|m| m.bpm <= bpm_cap)
                .filter(|m| votes.get(&m.beatmapset_id).copied().unwrap_or(0) >= 0)
                .filter(|m| m.star_rating >= sr_min_p && m.star_rating <= sr_max_p)
                .filter(|m| {
                    if respect_new {
                        !excluded_bm.contains(&m.beatmap_id)
                            && !excluded_set.contains(&m.beatmapset_id)
                    } else {
                        true
                    }
                })
                .map(|m| {
                    let sr_diff = (m.star_rating - target_sr).abs();
                    let fam_bonus = if !use_new_maps && familiar_set.contains(&m.beatmap_id) {
                        -0.65
                    } else {
                        0.0
                    };
                    let style_repeat_penalty =
                        if penalize_repeat_style && used_styles.contains(&m.style_label) {
                            0.85
                        } else {
                            0.0
                        };
                    let chill_speed_penalty =
                        if mood == "chill" && (m.bpm > 192.0 || m.stream_score > 75.0) {
                            0.45
                        } else {
                            0.0
                        };
                    let taste_bonus = -compute_taste_score(m, &taste_weights) * 0.04;
                    (
                        sr_diff
                            + fam_bonus
                            + style_repeat_penalty
                            + chill_speed_penalty
                            + taste_bonus,
                        m,
                    )
                })
                .collect();
            ranked_candidates
                .sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));

            for (_, cand) in ranked_candidates {
                if respect_new {
                    if let Ok(Ok(true)) = tokio::time::timeout(
                        Duration::from_secs(4),
                        api.has_user_score_on_beatmap(profile.user_id, cand.beatmap_id),
                    )
                    .await
                    {
                        let _ = db.add_played_or_dismissed(
                            cand.beatmap_id,
                            cand.beatmapset_id,
                            "played_api",
                        );
                        continue;
                    }
                }
                used_sets.insert(cand.beatmapset_id);
                used_styles.insert(cand.style_label.clone());
                selected_maps.push(cand.clone());
                picked_stage = true;
                break;
            }
        }
    }

    // Strictly sort stages 1 -> 3 ascending by star_rating
    selected_maps.sort_by(|a, b| {
        a.star_rating
            .partial_cmp(&b.star_rating)
            .unwrap_or(std::cmp::Ordering::Equal)
    });

    let mut chosen_cards: Vec<MapCard> = Vec::new();
    for (i, m) in selected_maps.into_iter().enumerate() {
        let stage_num = (i + 1) as u8;
        let done = match stage_num {
            1 => {
                progress.stage1_bmid = Some(m.beatmap_id);
                progress.stage1_done || progress.completed_map_ids.contains(&m.beatmap_id)
            }
            2 => {
                progress.stage2_bmid = Some(m.beatmap_id);
                progress.stage2_done || progress.completed_map_ids.contains(&m.beatmap_id)
            }
            _ => {
                progress.stage3_bmid = Some(m.beatmap_id);
                progress.stage3_done || progress.completed_map_ids.contains(&m.beatmap_id)
            }
        };
        let is_new = !familiar_set.contains(&m.beatmap_id);
        chosen_cards.push(to_map_card(
            &m,
            is_new,
            &queue_ids,
            &votes,
            &taste_weights,
            None,
            None,
            Some(stage_num),
            done,
        ));
    }

    let _ = db.save_daily_warmup(&progress);
    Ok(WarmupPayload {
        cards: chosen_cards,
        progress,
    })
}

#[allow(dead_code)]
pub async fn check_warmup_progress_live(
    db: &Arc<Database>,
    api: &Arc<OsuClient>,
    user_id: i64,
) -> Result<DailyWarmupState, String> {
    crate::warmup_generator::check_warmup_progress_live(db, api, user_id).await
}

pub async fn get_recommendations(
    db: &Arc<Database>,
    api: &Arc<OsuClient>,
    profile: &PlayerProfile,
    params: &FilterParams,
) -> Result<Vec<MapCard>, String> {
    let (excluded_bm, excluded_set) = db.get_excluded_ids().unwrap_or_default();
    let session_shown_sets = if params.deep_search {
        HashSet::new()
    } else {
        db.get_recent_shown_set_ids(60).unwrap_or_default()
    };
    let visible_exclude_sets: HashSet<i64> = params.exclude_set_ids.iter().copied().collect();

    let queue_ids = db.get_queue_ids().unwrap_or_default();
    let votes = db.get_all_music_feedback().unwrap_or_default();
    let taste_weights: HashMap<String, f64> = db
        .get_taste_weights()
        .unwrap_or_default()
        .into_iter()
        .map(|w| (w.key, w.weight))
        .collect();

    let base_sr = (profile.comfort_sr + mood_offset(&params.mood)).max(1.2);
    let (sr_min, sr_max) = match params.tab.as_str() {
        "pp_farm" => ((profile.comfort_sr - 0.25).max(1.0), profile.comfort_sr + 0.45),
        "push" => (profile.comfort_sr + 0.30, profile.comfort_sr + 0.80),
        "rate_adjust" => ((profile.comfort_sr * 0.72).max(1.0), profile.comfort_sr * 0.96),
        _ => ((base_sr - 0.38).max(1.0), base_sr + 0.38),
    };

    let effective_status = match params.tab.as_str() {
        "pp_farm" => "ranked".to_string(),
        "push" => {
            if params.status == "ranked_loved" {
                "all".to_string()
            } else {
                params.status.clone()
            }
        }
        _ => params.status.clone(),
    };

    let mut candidates: Vec<CachedMapAnalysis> = Vec::new();
    let mut seen_sets: HashSet<i64> = HashSet::new();

    // Step 1: Fast local cache scan
    for m in db.get_cached_maps_pool(450).unwrap_or_default() {
        if excluded_bm.contains(&m.beatmap_id)
            || excluded_set.contains(&m.beatmapset_id)
            || visible_exclude_sets.contains(&m.beatmapset_id)
            || session_shown_sets.contains(&m.beatmapset_id)
        {
            continue;
        }
        if votes.get(&m.beatmapset_id).copied().unwrap_or(0) < 0 {
            continue;
        }
        if seen_sets.contains(&m.beatmapset_id) {
            continue;
        }
        if matches_filters(&m, params, &effective_status, sr_min, sr_max) {
            seen_sets.insert(m.beatmapset_id);
            candidates.push(m);
        }
    }

    // Step 2: Fetch & parallel-analyze additional candidates across multiple cursors/queries
    let batch_limit = params.batch_size.clamp(1, 12);
    let desired_pool = (batch_limit + 4).max(13);
    let max_search_steps = if params.deep_search { 10 } else { 7 };
    let search_started = Instant::now();
    let time_budget = Duration::from_secs(if params.deep_search { 20 } else { 15 });

    for step in 0..max_search_steps {
        if candidates.len() >= desired_pool || search_started.elapsed() > time_budget {
            break;
        }
        let step_idx = params.page_offset + step;
        let page = 1 + step_idx;
        let search_q = build_search_query(
            &params.music_vibe,
            &params.style,
            &params.jack_type,
            &params.tab,
            step_idx,
        );
        let sort_mode = if params.tab == "pp_farm" {
            if step_idx % 2 == 0 {
                "plays"
            } else {
                "favourites"
            }
        } else if params.only_popular || (params.deep_search && step % 3 == 1) {
            "favourites"
        } else if step_idx % 3 == 1 {
            "plays"
        } else if step_idx % 3 == 2 {
            "ranked_desc"
        } else {
            "relevance"
        };

        let sets = api
            .search_candidates(&effective_status, &search_q, sort_mode, page)
            .await
            .unwrap_or_default();

        let mut to_analyze: Vec<(ApiBeatmap, ApiBeatmapset)> = Vec::new();
        for bs in sets {
            if excluded_set.contains(&bs.id)
                || seen_sets.contains(&bs.id)
                || visible_exclude_sets.contains(&bs.id)
                || session_shown_sets.contains(&bs.id)
            {
                continue;
            }
            if votes.get(&bs.id).copied().unwrap_or(0) < 0 {
                continue;
            }
            if params.only_popular && bs.favourite_count < 40 && bs.play_count < 45_000 {
                continue;
            }
            if !matches_music_vibe(&params.music_vibe, &bs.genre_name, &bs.language_name, &bs.tags) {
                continue;
            }
            if !status_matches(&bs.status, &effective_status) {
                continue;
            }
            let matching_bm = bs.beatmaps.iter().find(|bm| {
                bm.mode_int == 3
                    && (bm.cs - 4.0).abs() < 0.15
                    && !excluded_bm.contains(&bm.id)
                    && status_matches(&bm.status, &effective_status)
                    && bm.difficulty_rating >= sr_min - 0.1
                    && bm.difficulty_rating <= sr_max + 0.1
                    && bm.bpm >= params.bpm_min
                    && bm.bpm <= params.bpm_max
                    && bm.hit_length >= params.length_min
                    && bm.hit_length <= params.length_max
            });
            if let Some(bm) = matching_bm {
                seen_sets.insert(bs.id);
                to_analyze.push((bm.clone(), bs.clone()));
            }
            if to_analyze.len() >= 28 {
                break;
            }
        }

        let analyzed = analyze_batch_parallel(db, api, to_analyze).await;
        for m in analyzed {
            if matches_filters(&m, params, &effective_status, sr_min, sr_max) {
                candidates.push(m);
            }
        }
    }

    // Rank candidates by taste, SR proximity, and style fit
    let target_sr = (sr_min + sr_max) / 2.0;
    candidates.sort_by(|a, b| {
        let score_a = rank_candidate(a, target_sr, params, &taste_weights);
        let score_b = rank_candidate(b, target_sr, params, &taste_weights);
        score_b.partial_cmp(&score_a).unwrap_or(std::cmp::Ordering::Equal)
    });

    // Step 3: Layer 2 live score verification in parallel batches of 4
    let mut final_cards = Vec::new();
    let sem = Arc::new(Semaphore::new(4));

    for chunk in candidates.chunks(6) {
        if final_cards.len() >= batch_limit {
            break;
        }
        let mut join_set = JoinSet::new();
        for (idx, cand) in chunk.iter().enumerate() {
            let api_c = Arc::clone(api);
            let db_c = Arc::clone(db);
            let sem_c = Arc::clone(&sem);
            let uid = profile.user_id;
            let cand_c = cand.clone();
            join_set.spawn(async move {
                let _permit = sem_c.acquire_owned().await.ok();
                let played = match tokio::time::timeout(
                    Duration::from_secs(5),
                    api_c.has_user_score_on_beatmap(uid, cand_c.beatmap_id),
                )
                .await
                {
                    Ok(Ok(true)) => {
                        let _ = db_c.add_played_or_dismissed(
                            cand_c.beatmap_id,
                            cand_c.beatmapset_id,
                            "played_api",
                        );
                        true
                    }
                    _ => false,
                };
                (idx, cand_c, played)
            });
        }

        let mut verified: Vec<(usize, CachedMapAnalysis)> = Vec::new();
        while let Some(res) = join_set.join_next().await {
            if let Ok((idx, cand_c, played)) = res {
                if !played {
                    verified.push((idx, cand_c));
                }
            }
        }
        verified.sort_by_key(|(idx, _)| *idx);

        for (_, cand) in verified {
            if final_cards.len() >= batch_limit {
                break;
            }
            let rate = if params.tab == "rate_adjust" {
                let goal = profile.comfort_sr * 1.05;
                let raw_rate = (goal / cand.star_rating.max(0.5)).powf(1.15);
                let snapped = ((raw_rate * 20.0).round() / 20.0).clamp(1.05, 1.30);
                Some(snapped)
            } else {
                None
            };
            let rec_tag = match params.tab.as_str() {
                "push" => Some("PUSH".to_string()),
                "pp_farm" => Some("PP".to_string()),
                _ => None,
            };
            let _ = db.record_shown(cand.beatmap_id, cand.beatmapset_id, &params.tab);
            final_cards.push(to_map_card(
                &cand,
                true,
                &queue_ids,
                &votes,
                &taste_weights,
                rate,
                rec_tag,
                None,
                false,
            ));
        }
    }

    Ok(final_cards)
}

fn status_matches(status: &str, effective_status: &str) -> bool {
    let st = status.to_lowercase();
    match effective_status {
        "ranked" => st == "ranked" || st == "approved",
        "loved" => st == "loved",
        "ranked_loved" => st == "ranked" || st == "approved" || st == "loved",
        "unranked" => st == "pending" || st == "wip" || st == "graveyard" || st == "unranked",
        _ => true,
    }
}

fn matches_filters(
    m: &CachedMapAnalysis,
    params: &FilterParams,
    effective_status: &str,
    sr_min: f64,
    sr_max: f64,
) -> bool {
    if m.star_rating < sr_min || m.star_rating > sr_max {
        return false;
    }
    if !status_matches(&m.status, effective_status) {
        return false;
    }
    if m.bpm < params.bpm_min || m.bpm > params.bpm_max {
        return false;
    }
    if m.hit_length < params.length_min || m.hit_length > params.length_max {
        return false;
    }
    if m.ln_percent < params.min_ln_percent || m.ln_percent > params.max_ln_percent {
        return false;
    }
    if m.chordjack_score < params.min_chordjack || m.chordjack_score > params.max_chordjack {
        return false;
    }
    if params.only_popular && m.favourite_count < 40 && m.play_count < 45_000 {
        return false;
    }
    if !matches_music_vibe(&params.music_vibe, &m.genre_name, &m.language_name, &m.tags) {
        return false;
    }
    // Strict style filter with zero fallback to Speed
    let effective_style = if params.style == "all" && params.jack_type != "all" {
        "Jack"
    } else {
        params.style.as_str()
    };
    match effective_style {
        "Tech" => {
            m.style_label == "Tech"
                || m.ln_percent >= 35.0
                || (m.tech_score >= 48.0 && m.stream_score < 62.0)
        }
        "Stamina" => {
            m.style_label == "Stamina"
                || (m.hit_length >= 105
                    && m.stream_score < 65.0
                    && m.chordjack_score < 45.0
                    && m.ln_percent < 45.0)
        }
        "Speed" => m.style_label == "Speed" && m.ln_percent < 35.0,
        "Jack" | "light_jack" => {
            let not_pure_stream =
                !(m.bpm > 210.0 && m.stream_score >= 55.0 && m.chordjack_score < 28.0 && m.speedjack_score < 28.0);
            match params.jack_type.as_str() {
                "chordjack" => {
                    (m.style_label == "Chordjack" || m.chordjack_score >= 26.0)
                        && m.chordjack_score >= m.speedjack_score * 0.85
                        && not_pure_stream
                }
                "speedjack" => {
                    (m.style_label == "Speedjack" || m.speedjack_score >= 24.0)
                        && m.chordjack_score <= params.max_chordjack
                        && not_pure_stream
                }
                _ => {
                    (m.style_label == "Chordjack"
                        || m.style_label == "Speedjack"
                        || m.chordjack_score >= 22.0
                        || m.speedjack_score >= 22.0)
                        && not_pure_stream
                }
            }
        }
        _ => true,
    }
}

fn rank_candidate(
    m: &CachedMapAnalysis,
    target_sr: f64,
    params: &FilterParams,
    taste_weights: &HashMap<String, f64>,
) -> f64 {
    let sr_closeness = 10.0 - ((m.star_rating - target_sr).abs() * 14.0);
    let taste = compute_taste_score(m, taste_weights);
    let style_bonus = match params.style.as_str() {
        "Jack" | "light_jack"
            if m.style_label == "Chordjack" || m.style_label == "Speedjack" =>
        {
            4.5
        }
        "Tech" if m.style_label == "Tech" => 4.0,
        "Stamina" if m.style_label == "Stamina" => 4.0,
        "Speed" if m.style_label == "Speed" => 4.0,
        _ => 0.0,
    };
    let mode_bonus = match params.tab.as_str() {
        "pp_farm" => {
            let farm_len = if (55..=150).contains(&m.hit_length) {
                3.0
            } else if m.hit_length > 200 {
                -2.2
            } else {
                0.5
            };
            let pop_bonus = ((m.play_count.max(0) as f64 + 1.0).ln() * 0.45).min(5.0);
            let clean_bonus = if m.chordjack_score < 42.0 { 1.5 } else { -1.0 }
                + if m.ln_percent <= 40.0 { 1.0 } else { 0.0 };
            farm_len + pop_bonus + clean_bonus
        }
        "push" => {
            let push_target_sr = target_sr;
            let push_fit = 2.0 - (m.star_rating - push_target_sr).abs() * 4.0;
            push_fit
        }
        _ => 0.0,
    };
    sr_closeness + taste + style_bonus + mode_bonus
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::BeatmapRateMetricsRecord;

    fn make_api_score(
        score_id: i64,
        beatmap_id: i64,
        rate_pct: i32,
        mods: &[&str],
        mods_json: &str,
        bpm: f64,
        star_rating: f64,
        accuracy_field: f64,
        counts: (i64, i64, i64, i64, i64, i64),
    ) -> ApiScore {
        ApiScore {
            score_id,
            beatmap_id,
            beatmapset_id: beatmap_id + 10_000,
            accuracy: accuracy_field,
            pp: Some(250.0),
            rank: "S".to_string(),
            passed: true,
            is_lazer: true,
            created_at: String::new(),
            played_at: 1_797_500_000,
            mods: mods.iter().map(|s| s.to_string()).collect(),
            mods_json: mods_json.to_string(),
            rate_pct,
            n320: counts.0,
            n300: counts.1,
            n200: counts.2,
            n100: counts.3,
            n50: counts.4,
            n_miss: counts.5,
            star_rating,
            bpm,
            cs: 4.0,
            beatmap: None,
            beatmapset: None,
        }
    }

    fn seed_rate_sr(db: &Database, beatmap_id: i64, rate_pct: i32, rosu_sr: f64) {
        db.upsert_beatmap_rate_metrics(&BeatmapRateMetricsRecord {
            beatmap_id,
            rate_pct,
            is_ranked_rate: matches!(rate_pct, 75 | 100 | 150),
            rosu_sr,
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
            n_hold_notes: 0,
            is_convert: false,
        })
        .unwrap();
    }

    #[test]
    fn profile_comfort_uses_custom_dt_rate_1_2x_and_acc_305_and_skips_ho_nf() {
        let db = Database::open_in_memory().unwrap();
        // Exact metrics for 1.2x (5.10) vs 1.5x (6.80) — DT 1.2x must pick 5.10, NOT 6.80 or 4.0*1.35=5.40
        seed_rate_sr(&db, 501, 120, 5.10);
        seed_rate_sr(&db, 501, 150, 6.80);
        seed_rate_sr(&db, 502, 100, 9.00);
        seed_rate_sr(&db, 503, 100, 9.50);

        // Give s.accuracy = 0.85 (would be rejected if s.accuracy were used),
        // while hit counts yield acc_305 = 99.0% (approx 969 x 320 + 31 x 200 -> exact check below).
        let counts_98_9 = (968, 0, 32, 0, 0, 0);
        let expected_acc_305 = compute_acc_305(968, 0, 32, 0, 0, 0) / 100.0;
        assert!(expected_acc_305 > 0.96);

        let dt_1_2 = make_api_score(
            1,
            501,
            120,
            &["DT"],
            r#"[{"acronym":"DT","settings":{"speed_change":1.2}}]"#,
            150.0,
            4.0,
            0.85,
            counts_98_9,
        );
        let ho_score = make_api_score(2, 502, 100, &["HO"], r#"["HO"]"#, 300.0, 9.0, 1.0, (1000, 0, 0, 0, 0, 0));
        let nf_score = make_api_score(3, 503, 100, &["NF"], r#"[{"acronym":"NF"}]"#, 320.0, 9.5, 1.0, (1000, 0, 0, 0, 0, 0));

        let stats = compute_profile_comfort_stats(&db, &[dt_1_2.clone(), ho_score.clone(), nf_score.clone()], &[dt_1_2, ho_score, nf_score]);

        let expected_eff_sr = 5.10 * accuracy_factor(expected_acc_305);
        assert_eq!(stats.recent_valid_count, 1, "HO and NF must be skipped, DT 1.2x with acc_305 >= 90% must pass");
        assert!((stats.comfort_bpm - 180.0).abs() < 1e-6, "150 BPM * 1.2x must be 180.0 (not 225.0), got {}", stats.comfort_bpm);
        assert!((stats.top_mid_sr - expected_eff_sr).abs() < 1e-6, "expected top_mid_sr {expected_eff_sr}, got {}", stats.top_mid_sr);
        assert!((stats.recent_median_sr - expected_eff_sr).abs() < 1e-6);
        assert!((stats.comfort_sr - expected_eff_sr).abs() < 1e-6);
    }

    #[test]
    fn profile_comfort_computes_missing_rate_metrics_from_osu_or_skips_without_osu() {
        let db = Database::open_in_memory().unwrap();
        let tmp_path = std::env::temp_dir().join(format!("taktix_recommender_test_{}.osu", chrono::Utc::now().timestamp_nanos_opt().unwrap_or(1)));
        let mut osu = String::from(
            "osu file format v14\n[General]\nMode: 3\n[Difficulty]\nHPDrainRate:8\nCircleSize:4\nOverallDifficulty:8\nApproachRate:5\nSliderMultiplier:1.4\nSliderTickRate:1\n[TimingPoints]\n1000,333.3333,4,2,0,50,1,0\n[HitObjects]\n",
        );
        let xs = [64, 192, 320, 448];
        for i in 0..80 {
            let t = 1000 + i * 166;
            let x = xs[i % 4];
            osu.push_str(&format!("{x},192,{t},1,0,0:0:0:0:\n"));
        }
        std::fs::write(&tmp_path, &osu).unwrap();

        let (bm, _) = crate::player_profiler::index_local_osu_content(
            &db,
            &osu,
            tmp_path.to_str().unwrap(),
            "ranked",
            true,
            1_797_500_000,
        )
        .unwrap();

        let dt_with_osu = make_api_score(
            10,
            bm.beatmap_id,
            120,
            &["DT"],
            r#"[{"acronym":"DT","settings":{"speed_change":1.2}}]"#,
            180.0,
            3.0,
            0.98,
            (1000, 0, 0, 0, 0, 0),
        );
        // No DB metrics and no local .osu for beatmap 999999 at 120% -> must be skipped
        let dt_missing = make_api_score(
            11,
            999_999,
            120,
            &["DT"],
            r#"[{"acronym":"DT","settings":{"speed_change":1.2}}]"#,
            200.0,
            7.0,
            0.99,
            (1000, 0, 0, 0, 0, 0),
        );

        let stats = compute_profile_comfort_stats(&db, &[dt_with_osu.clone(), dt_missing.clone()], &[dt_with_osu, dt_missing]);
        let computed_120 = db.get_beatmap_rate_metrics(bm.beatmap_id, 120).unwrap().unwrap();
        let expected_eff = computed_120.rosu_sr * accuracy_factor(1.0);

        let _ = std::fs::remove_file(&tmp_path);

        assert_eq!(stats.recent_valid_count, 1, "missing non-100% rate without .osu must be skipped");
        assert!((stats.comfort_bpm - 216.0).abs() < 1e-6, "180 * 1.2 = 216.0, got {}", stats.comfort_bpm);
        assert!((stats.comfort_sr - expected_eff).abs() < 1e-6, "expected {expected_eff}, got {}", stats.comfort_sr);
    }
}
