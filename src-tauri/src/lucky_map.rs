use crate::db::{
    BeatmapCacheMeta, BeatmapRateMetricsRecord, BeatmapRecord, Database, LuckyRunRecord,
};
use crate::osu_api::{ApiScore, OsuClient};
use crate::player_profiler::compute_acc_305;
use crate::pp_push::compute_global_comfort;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

// --- B4: Lucky Map thresholds ---
pub const LUCKY_TARGET_ACC: f64 = 96.0;
pub const LUCKY_MAX_ATTEMPTS: i64 = 3;
pub const LUCKY_RUN_TTL_SEC: i64 = 86_400; // 24h time limit

fn expire_stale_lucky_run(db: &Database, now_utc: i64) -> Option<LuckyRunRecord> {
    let mut run = db.get_active_lucky_run().ok().flatten()?;
    if run.status == "active" && now_utc >= run.started_at + LUCKY_RUN_TTL_SEC {
        run.status = "failed".to_string();
        run.finished_at = Some(run.started_at + LUCKY_RUN_TTL_SEC);
        let _ = db.update_lucky_run(&run);
        return Some(run);
    }
    None
}
pub const LUCKY_SAFE_SR_MIN_MULT: f64 = 0.80;
pub const LUCKY_SAFE_SR_MAX_MULT: f64 = 1.05;
pub const LUCKY_CHEESE_MODS: [&str; 5] = ["NF", "EZ", "HT", "DC", "DA"];
pub const LUCKY_RECENT_FETCH_LIMIT: usize = 20;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LuckyStats {
    pub cleared_count: i64,
    pub failed_count: i64,
    pub current_streak: i64,
    pub best_streak: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LuckyEvalOutcome {
    pub processed_count: usize,
    pub disqualified_mods: Vec<String>,
    pub status_changed: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LuckyStatePayload {
    pub active_run: Option<LuckyRunRecord>,
    pub beatmap: Option<BeatmapRecord>,
    pub metrics: Option<BeatmapRateMetricsRecord>,
    pub meta: Option<BeatmapCacheMeta>,
    pub stats: LuckyStats,
    pub last_eval: Option<LuckyEvalOutcome>,
    #[serde(default)]
    pub peer_count: i64,
    #[serde(default)]
    pub dan_label: Option<String>,
    #[serde(default)]
    pub display_style: Option<String>,
}

pub fn compute_lucky_stats(runs: &[LuckyRunRecord]) -> LuckyStats {
    let mut cleared_count = 0i64;
    let mut failed_count = 0i64;
    let mut current_streak = 0i64;
    let mut best_streak = 0i64;

    for r in runs {
        match r.status.as_str() {
            "cleared" => {
                cleared_count += 1;
                current_streak += 1;
                if current_streak > best_streak {
                    best_streak = current_streak;
                }
            }
            "failed" => {
                failed_count += 1;
                current_streak = 0;
            }
            _ => {}
        }
    }

    LuckyStats {
        cleared_count,
        failed_count,
        current_streak,
        best_streak,
    }
}

fn detect_cheese_mod(score: &ApiScore) -> Option<String> {
    for m in &score.mods {
        let up = m.trim().to_ascii_uppercase();
        if LUCKY_CHEESE_MODS.contains(&up.as_str()) {
            return Some(up);
        }
    }
    if let Ok(Value::Array(arr)) = serde_json::from_str::<Value>(&score.mods_json) {
        for item in arr {
            let acr = item
                .as_str()
                .or_else(|| item.get("acronym").and_then(|v| v.as_str()))
                .unwrap_or("")
                .trim()
                .to_ascii_uppercase();
            if LUCKY_CHEESE_MODS.contains(&acr.as_str()) {
                return Some(acr);
            }
        }
    }
    if score.rate_pct < 100 {
        return Some(format!("RATE_{}%", score.rate_pct));
    }
    None
}

fn resolve_score_acc_305(score: &ApiScore) -> f64 {
    let total_hits =
        score.n320 + score.n300 + score.n200 + score.n100 + score.n50 + score.n_miss;
    if total_hits > 0 {
        compute_acc_305(
            score.n320,
            score.n300,
            score.n200,
            score.n100,
            score.n50,
            score.n_miss,
        )
    } else if score.accuracy <= 1.0 {
        score.accuracy * 100.0
    } else {
        score.accuracy
    }
}

/// Pure function evaluating incoming scores against an active Lucky Map run.
pub fn evaluate_lucky_attempts(
    run: &mut LuckyRunRecord,
    scores: &[ApiScore],
    now_utc: i64,
) -> LuckyEvalOutcome {
    if run.status != "active" {
        return LuckyEvalOutcome {
            processed_count: 0,
            disqualified_mods: Vec::new(),
            status_changed: false,
        };
    }

    let initial_status = run.status.clone();
    let mut seen_ids: HashSet<i64> =
        serde_json::from_str::<Vec<i64>>(&run.seen_score_ids_json)
            .unwrap_or_default()
            .into_iter()
            .collect();

    let mut matching: Vec<&ApiScore> = scores
        .iter()
        .filter(|s| {
            s.beatmap_id == run.beatmap_id
                && s.played_at > run.started_at
                && (s.score_id == 0 || !seen_ids.contains(&s.score_id))
        })
        .collect();

    // Always process oldest attempts first
    matching.sort_by(|a, b| {
        a.played_at
            .cmp(&b.played_at)
            .then_with(|| a.score_id.cmp(&b.score_id))
    });

    let mut processed_count = 0usize;
    let mut disqualified_mods = Vec::new();

    for s in matching {
        if run.status != "active" {
            break;
        }
        if s.score_id != 0 && !seen_ids.insert(s.score_id) {
            continue;
        }

        processed_count += 1;

        if let Some(cheese) = detect_cheese_mod(s) {
            disqualified_mods.push(cheese);
            run.attempts_used += 1;
            if run.attempts_used >= run.max_attempts {
                run.status = "failed".to_string();
                run.finished_at = Some(now_utc);
                break;
            }
            continue;
        }

        let acc_305 = resolve_score_acc_305(s);
        if acc_305 > run.best_acc_305 {
            run.best_acc_305 = acc_305;
        }
        run.attempts_used += 1;

        if s.passed && acc_305 >= run.target_acc {
            run.status = "cleared".to_string();
            run.finished_at = Some(now_utc);
            break;
        } else if run.attempts_used >= run.max_attempts {
            run.status = "failed".to_string();
            run.finished_at = Some(now_utc);
            break;
        }
    }

    let mut sorted_seen: Vec<i64> = seen_ids.into_iter().collect();
    sorted_seen.sort_unstable();
    run.seen_score_ids_json =
        serde_json::to_string(&sorted_seen).unwrap_or_else(|_| "[]".to_string());

    LuckyEvalOutcome {
        processed_count,
        disqualified_mods,
        status_changed: run.status != initial_status,
    }
}

pub fn draw_lucky_run(
    db: &Database,
    source_mode: &str,
    chaos_mode: bool,
    include_loved: bool,
    now_utc: i64,
    seed_override: Option<u64>,
) -> Result<LuckyStatePayload, String> {
    let _ = expire_stale_lucky_run(db, now_utc);
    if let Ok(Some(active)) = db.get_active_lucky_run() {
        return Err(format!(
            "Masz już aktywny run Lucky Map (run_id={}, beatmap_id={}). Dokończ go lub porzuć przed losowaniem kolejnej mapy.",
            active.run_id, active.beatmap_id
        ));
    }

    let mode = if source_mode.eq_ignore_ascii_case("new") {
        "new"
    } else {
        "library"
    };

    let raw_candidates = db
        .query_lucky_candidates(mode, include_loved)
        .map_err(|e| format!("Błąd odczytu kandydatów Lucky Map: {e}"))?;

    let scores = db.list_player_scores().unwrap_or_default();
    let all_metrics = db.list_all_beatmap_rate_metrics().unwrap_or_default();
    let mut metrics_map: HashMap<(i64, i32), BeatmapRateMetricsRecord> = HashMap::new();
    for m in all_metrics {
        metrics_map.insert((m.beatmap_id, m.rate_pct), m);
    }
    let top100_scores: Vec<_> = scores.into_iter().filter(|s| s.is_top100).collect();
    let global_comfort = compute_global_comfort(&top100_scores, &metrics_map);
    let dismissed_bmids = db.get_dismissed_beatmap_ids().unwrap_or_default();
    let peer_counts = db.get_peer_count_map_any_tier().unwrap_or_default();

    let eligible: Vec<(BeatmapRecord, Option<BeatmapRateMetricsRecord>)> = raw_candidates
        .into_iter()
        .filter(|(bm, m_opt)| {
            if bm.key_count != 4 || dismissed_bmids.contains(&bm.beatmap_id) {
                return false;
            }
            if chaos_mode {
                return true;
            }
            if bm.is_vibro_base
                || bm.has_bpm_gimmick
                || bm.dominant_style.eq_ignore_ascii_case("sv")
            {
                return false;
            }
            let Some(m) = m_opt else {
                return false;
            };
            if m.is_vibro_at_rate || m.rosu_sr <= 0.0 {
                return false;
            }
            if global_comfort > 0.0 {
                let lo = global_comfort * LUCKY_SAFE_SR_MIN_MULT;
                let hi = global_comfort * LUCKY_SAFE_SR_MAX_MULT;
                if m.rosu_sr < lo || m.rosu_sr > hi {
                    return false;
                }
            } else if m.rosu_sr < 1.0 || m.rosu_sr > 3.2 {
                // Safe beginner ceiling when player has no calibrated Top 100 comfort yet
                return false;
            }
            true
        })
        .collect();

    if eligible.is_empty() {
        return Err(
            "Brak kwalifikujących się map 4K dla wybranego trybu Lucky Map (sprawdź skan biblioteki lub włącz tryb Chaos).".to_string()
        );
    }

    let pool: Vec<(BeatmapRecord, Option<BeatmapRateMetricsRecord>)> = if !chaos_mode {
        let preferred: Vec<_> = eligible
            .iter()
            .filter(|(bm, _)| {
                peer_counts.get(&bm.beatmap_id).copied().unwrap_or(0) >= 1
                    || load_lucky_meta(db, bm.beatmap_id).is_some_and(|mt| mt.play_count >= 25_000)
            })
            .cloned()
            .collect();
        if !preferred.is_empty() {
            preferred
        } else {
            eligible
        }
    } else {
        eligible
    };

    let seed = seed_override.unwrap_or_else(|| {
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(now_utc as u64);
        nanos ^ (now_utc as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15)
    });
    let idx = (seed as usize) % pool.len();
    let (chosen_bm, chosen_metrics) = pool.into_iter().nth(idx).unwrap();

    let mut run = LuckyRunRecord {
        run_id: 0,
        beatmap_id: chosen_bm.beatmap_id,
        source_mode: mode.to_string(),
        target_acc: LUCKY_TARGET_ACC,
        attempts_used: 0,
        max_attempts: LUCKY_MAX_ATTEMPTS,
        status: "active".to_string(),
        best_acc_305: 0.0,
        seen_score_ids_json: "[]".to_string(),
        started_at: now_utc,
        finished_at: None,
    };
    let run_id = db
        .insert_lucky_run(&run)
        .map_err(|e| format!("Błąd zapisu Lucky Map run: {e}"))?;
    run.run_id = run_id;

    let runs = db.list_lucky_runs().unwrap_or_default();
    let stats = compute_lucky_stats(&runs);
    let meta = load_lucky_meta(db, chosen_bm.beatmap_id);
    let peer_count = peer_counts.get(&chosen_bm.beatmap_id).copied().unwrap_or(0);
    let (dan_label, display_style) = load_lucky_dan_and_style(db, &chosen_bm);

    Ok(LuckyStatePayload {
        active_run: Some(run),
        beatmap: Some(chosen_bm),
        metrics: chosen_metrics,
        meta,
        stats,
        last_eval: None,
        peer_count,
        dan_label,
        display_style,
    })
}

pub fn abandon_lucky_run(db: &Database, now_utc: i64) -> Result<LuckyStatePayload, String> {
    let mut run = db
        .get_active_lucky_run()
        .map_err(|e| format!("Błąd odczytu aktywnego runu: {e}"))?
        .ok_or_else(|| "Brak aktywnego runu Lucky Map do porzucenia.".to_string())?;

    run.status = "failed".to_string();
    run.finished_at = Some(now_utc);
    db.update_lucky_run(&run)
        .map_err(|e| format!("Błąd aktualizacji Lucky Map run: {e}"))?;

    let runs = db.list_lucky_runs().unwrap_or_default();
    let stats = compute_lucky_stats(&runs);
    let beatmap = db.get_beatmap(run.beatmap_id).ok().flatten();
    let metrics = db.get_beatmap_rate_metrics(run.beatmap_id, 100).ok().flatten();
    let meta = load_lucky_meta(db, run.beatmap_id);
    let peer_count = db
        .get_peer_count_map_any_tier()
        .ok()
        .and_then(|m| m.get(&run.beatmap_id).copied())
        .unwrap_or(0);
    let (dan_label, display_style) = beatmap
        .as_ref()
        .map(|b| load_lucky_dan_and_style(db, b))
        .unwrap_or((None, None));

    Ok(LuckyStatePayload {
        active_run: Some(run),
        beatmap,
        metrics,
        meta,
        stats,
        last_eval: None,
        peer_count,
        dan_label,
        display_style,
    })
}

pub fn manual_lucky_attempt(
    db: &Database,
    passed: bool,
    acc_305: f64,
    now_utc: i64,
) -> Result<LuckyStatePayload, String> {
    let mut run = db
        .get_active_lucky_run()
        .map_err(|e| format!("Błąd odczytu aktywnego runu: {e}"))?
        .ok_or_else(|| "Brak aktywnego runu Lucky Map.".to_string())?;

    if expire_stale_lucky_run(db, now_utc).is_some() {
        return Err("Czas na Lucky Map (24h) min\u{0105}\u{0142} - run zaliczony jako failed.".to_string());
    }
    if run.status != "active" {
        return Err("Run Lucky Map jest ju\u{017c} zako\u{0144}czony.".to_string());
    }

    let clean_acc = acc_305.clamp(0.0, 100.0);
    if clean_acc > run.best_acc_305 {
        run.best_acc_305 = clean_acc;
    }
    run.attempts_used += 1;

    if passed && clean_acc >= run.target_acc {
        run.status = "cleared".to_string();
        run.finished_at = Some(now_utc);
    } else if run.attempts_used >= run.max_attempts {
        run.status = "failed".to_string();
        run.finished_at = Some(now_utc);
    }

    db.update_lucky_run(&run)
        .map_err(|e| format!("Błąd zapisu próby Lucky Map: {e}"))?;

    let runs = db.list_lucky_runs().unwrap_or_default();
    let stats = compute_lucky_stats(&runs);
    let beatmap = db.get_beatmap(run.beatmap_id).ok().flatten();
    let metrics = db.get_beatmap_rate_metrics(run.beatmap_id, 100).ok().flatten();
    let meta = load_lucky_meta(db, run.beatmap_id);
    let peer_count = db
        .get_peer_count_map_any_tier()
        .ok()
        .and_then(|m| m.get(&run.beatmap_id).copied())
        .unwrap_or(0);

    let status_changed = run.status != "active";
    let (dan_label, display_style) = beatmap
        .as_ref()
        .map(|b| load_lucky_dan_and_style(db, b))
        .unwrap_or((None, None));
    Ok(LuckyStatePayload {
        active_run: Some(run),
        beatmap,
        metrics,
        meta,
        stats,
        last_eval: Some(LuckyEvalOutcome {
            processed_count: 1,
            disqualified_mods: Vec::new(),
            status_changed,
        }),
        peer_count,
        dan_label,
        display_style,
    })
}

pub async fn check_lucky_run_live(
    db: &Arc<Database>,
    api: &Arc<OsuClient>,
    user_id: i64,
) -> Result<LuckyStatePayload, String> {
    let mut run = {
        db.get_active_lucky_run()
            .map_err(|e| format!("Błąd odczytu aktywnego runu: {e}"))?
            .ok_or_else(|| "Brak aktywnego runu Lucky Map.".to_string())?
    };

    let now_utc = chrono::Utc::now().timestamp();
    if let Some(expired) = expire_stale_lucky_run(db, now_utc) {
        let runs = db.list_lucky_runs().unwrap_or_default();
        let stats = compute_lucky_stats(&runs);
        let beatmap = db.get_beatmap(expired.beatmap_id).ok().flatten();
        let metrics = db.get_beatmap_rate_metrics(expired.beatmap_id, 100).ok().flatten();
        let meta = load_lucky_meta(db, expired.beatmap_id);
        let peer_count = db
            .get_peer_count_map_any_tier()
            .ok()
            .and_then(|m| m.get(&expired.beatmap_id).copied())
            .unwrap_or(0);
        let (dan_label, display_style) = beatmap
            .as_ref()
            .map(|b| load_lucky_dan_and_style(db, b))
            .unwrap_or((None, None));
        return Ok(LuckyStatePayload {
            active_run: Some(expired),
            beatmap,
            metrics,
            meta,
            stats,
            last_eval: Some(LuckyEvalOutcome {
                processed_count: 0,
                disqualified_mods: Vec::new(),
                status_changed: true,
            }),
            peer_count,
            dan_label,
            display_style,
        });
    }
    let recent_scores = api
        .fetch_user_recent_scores(user_id, LUCKY_RECENT_FETCH_LIMIT)
        .await?;
    let _ = crate::persist_recent_scores(db, &recent_scores);
    let outcome = evaluate_lucky_attempts(&mut run, &recent_scores, now_utc);

    {
        db.update_lucky_run(&run)
            .map_err(|e| format!("Błąd aktualizacji Lucky Map run: {e}"))?;
    }

    let runs = db.list_lucky_runs().unwrap_or_default();
    let stats = compute_lucky_stats(&runs);
    let beatmap = db.get_beatmap(run.beatmap_id).ok().flatten();
    let metrics = db.get_beatmap_rate_metrics(run.beatmap_id, 100).ok().flatten();
    let meta = load_lucky_meta(db, run.beatmap_id);
    let peer_count = db
        .get_peer_count_map_any_tier()
        .ok()
        .and_then(|m| m.get(&run.beatmap_id).copied())
        .unwrap_or(0);
    let (dan_label, display_style) = beatmap
        .as_ref()
        .map(|b| load_lucky_dan_and_style(db, b))
        .unwrap_or((None, None));

    Ok(LuckyStatePayload {
        active_run: Some(run),
        beatmap,
        metrics,
        meta,
        stats,
        last_eval: Some(outcome),
        peer_count,
        dan_label,
        display_style,
    })
}

pub fn get_lucky_state(db: &Database) -> Result<LuckyStatePayload, String> {
    let _ = expire_stale_lucky_run(db, chrono::Utc::now().timestamp());
    let active_run = db
        .get_active_lucky_run()
        .map_err(|e| format!("Błąd odczytu Lucky Map: {e}"))?;
    let runs = db.list_lucky_runs().unwrap_or_default();
    let stats = compute_lucky_stats(&runs);
    let (beatmap, metrics, meta, peer_count) = if let Some(ref run) = active_run {
        let pc = db
            .get_peer_count_map_any_tier()
            .ok()
            .and_then(|m| m.get(&run.beatmap_id).copied())
            .unwrap_or(0);
        (
            db.get_beatmap(run.beatmap_id).ok().flatten(),
            db.get_beatmap_rate_metrics(run.beatmap_id, 100).ok().flatten(),
            load_lucky_meta(db, run.beatmap_id),
            pc,
        )
    } else {
        (None, None, None, 0)
    };
    let (dan_label, display_style) = beatmap
        .as_ref()
        .map(|b| load_lucky_dan_and_style(db, b))
        .unwrap_or((None, None));
    Ok(LuckyStatePayload {
        active_run,
        beatmap,
        metrics,
        meta,
        stats,
        last_eval: None,
        peer_count,
        dan_label,
        display_style,
    })
}

fn load_lucky_dan_and_style(db: &Database, bm: &BeatmapRecord) -> (Option<String>, Option<String>) {
    let dan_opt = db.get_dan_estimate(bm.beatmap_id, 100).ok().flatten();
    let display_style = Some(crate::dan_engine::resolve_display_style(
        &bm.dominant_style,
        bm.ln_ratio,
        dan_opt.as_ref(),
        false,
    ));
    let dan_label = dan_opt.map(|d| {
        let is_ln = d.family == "ln" || (bm.ln_ratio >= 0.45 && d.ln_raw_dan.is_some());
        let disp = if is_ln && d.family != "ln" {
            d.ln_display_name.as_deref().unwrap_or(&d.display_name)
        } else {
            d.display_name.as_str()
        };
        crate::pp_push::pretty_dan_name(disp, is_ln)
    });
    (dan_label, display_style)
}

fn load_lucky_meta(db: &Database, beatmap_id: i64) -> Option<BeatmapCacheMeta> {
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::osu_api::{parse_iso8601_utc, parse_scores_array};

    fn make_run(beatmap_id: i64, started_at: i64) -> LuckyRunRecord {
        LuckyRunRecord {
            run_id: 1,
            beatmap_id,
            source_mode: "library".to_string(),
            target_acc: LUCKY_TARGET_ACC,
            attempts_used: 0,
            max_attempts: LUCKY_MAX_ATTEMPTS,
            status: "active".to_string(),
            best_acc_305: 0.0,
            seen_score_ids_json: "[]".to_string(),
            started_at,
            finished_at: None,
        }
    }

    fn make_api_score(
        score_id: i64,
        beatmap_id: i64,
        played_at: i64,
        passed: bool,
        acc_pct: f64,
        mods: Vec<&str>,
        rate_pct: i32,
    ) -> ApiScore {
        let mods_vec: Vec<String> = mods.into_iter().map(|s| s.to_string()).collect();
        let mods_json = serde_json::to_string(&mods_vec).unwrap();
        ApiScore {
            score_id,
            beatmap_id,
            beatmapset_id: 1,
            accuracy: acc_pct / 100.0,
            pp: Some(250.0),
            rank: if passed { "S".to_string() } else { "F".to_string() },
            passed,
            is_lazer: true,
            created_at: String::new(),
            played_at,
            mods: mods_vec,
            mods_json,
            rate_pct,
            n320: 0,
            n300: 0,
            n200: 0,
            n100: 0,
            n50: 0,
            n_miss: 0,
            star_rating: 5.0,
            bpm: 180.0,
            cs: 4.0,
            beatmap: None,
            beatmapset: None,
        }
    }

    #[test]
    fn lucky_3_fails_and_clear_on_2nd_plus_streaks() {
        let start = 1_797_500_000;
        let now = start + 500;

        // 1. 3 fails -> failed
        let mut run1 = make_run(100, start);
        let s1 = vec![
            make_api_score(11, 100, start + 10, false, 88.0, vec![], 100),
            make_api_score(12, 100, start + 20, true, 94.5, vec![], 100),
            make_api_score(13, 100, start + 30, false, 91.0, vec![], 100),
        ];
        let out1 = evaluate_lucky_attempts(&mut run1, &s1, now);
        assert_eq!(out1.processed_count, 3);
        assert_eq!(run1.status, "failed");
        assert_eq!(run1.attempts_used, 3);
        assert_eq!(run1.finished_at, Some(now));
        assert!((run1.best_acc_305 - 94.5).abs() < 1e-6);

        // 2. Clear on 2nd attempt -> cleared
        let mut run2 = make_run(101, start);
        let s2 = vec![
            make_api_score(21, 101, start + 10, false, 92.0, vec![], 100),
            make_api_score(22, 101, start + 20, true, 97.2, vec![], 100),
        ];
        evaluate_lucky_attempts(&mut run2, &s2, now);
        assert_eq!(run2.status, "cleared");
        assert_eq!(run2.attempts_used, 2);
        assert!((run2.best_acc_305 - 97.2).abs() < 1e-6);

        // Streak check: cleared, cleared, failed, cleared -> cleared=3, failed=1, current=1, best=2
        let mut run_c1 = run2.clone();
        run_c1.run_id = 1;
        let mut run_c2 = run2.clone();
        run_c2.run_id = 2;
        let mut run_f1 = run1.clone();
        run_f1.run_id = 3;
        let mut run_c3 = run2.clone();
        run_c3.run_id = 4;
        let stats = compute_lucky_stats(&[run_c1, run_c2, run_f1, run_c3]);
        assert_eq!(stats.cleared_count, 3);
        assert_eq!(stats.failed_count, 1);
        assert_eq!(stats.current_streak, 1);
        assert_eq!(stats.best_streak, 2);
    }

    #[test]
    fn lucky_sorts_ascending_and_breaks_after_3rd_fail_and_anti_cheese_and_duplicates() {
        let start = 1_797_500_000;
        let now = start + 500;

        // Batch arrives [4th clear, 3rd fail] when 2 attempts already used -> must sort ascending, process 3rd fail, break -> failed WITHOUT counting 4th clear!
        let mut run = make_run(200, start);
        run.attempts_used = 2;
        run.best_acc_305 = 93.0;
        let out_of_order = vec![
            make_api_score(40, 200, start + 40, true, 98.5, vec![], 100),  // 4th attempt (clear)
            make_api_score(30, 200, start + 30, false, 90.0, vec![], 100), // 3rd attempt (fail)
        ];
        let out = evaluate_lucky_attempts(&mut run, &out_of_order, now);
        assert_eq!(out.processed_count, 1);
        assert_eq!(run.status, "failed");
        assert_eq!(run.attempts_used, 3);
        assert!((run.best_acc_305 - 93.0).abs() < 1e-6);

        // 3rd attempt with NF / HT / DA at 99% -> failed and NO change to best_acc_305!
        for cheese_case in [
            ("NF", vec!["NF"], 100),
            ("HT", vec!["HT"], 75),
            ("DA", vec!["DA"], 90),
        ] {
            let mut r_cheese = make_run(201, start);
            r_cheese.attempts_used = 2;
            r_cheese.best_acc_305 = 91.5;
            let scores = vec![make_api_score(
                50,
                201,
                start + 15,
                true,
                99.0,
                cheese_case.1,
                cheese_case.2,
            )];
            let res = evaluate_lucky_attempts(&mut r_cheese, &scores, now);
            assert_eq!(r_cheese.status, "failed", "cheese {} must fail", cheese_case.0);
            assert_eq!(r_cheese.attempts_used, 3);
            assert!((r_cheese.best_acc_305 - 91.5).abs() < 1e-6);
            assert!(!res.disqualified_mods.is_empty());
        }

        // Duplicate score_id must be ignored on second evaluation
        let mut r_dup = make_run(202, start);
        let dup_score = vec![make_api_score(777, 202, start + 10, false, 94.0, vec![], 100)];
        let res1 = evaluate_lucky_attempts(&mut r_dup, &dup_score, now);
        let res2 = evaluate_lucky_attempts(&mut r_dup, &dup_score, now);
        assert_eq!(res1.processed_count, 1);
        assert_eq!(res2.processed_count, 0);
        assert_eq!(r_dup.attempts_used, 1);

        // ISO-8601 Z and +01:00 convert to exact same UTC i64
        let ts_z = parse_iso8601_utc("2026-12-17T12:00:00Z");
        let ts_plus1 = parse_iso8601_utc("2026-12-17T13:00:00+01:00");
        assert_eq!(ts_z, ts_plus1);
        assert!(ts_z > 1_700_000_000);

        // Verify via parse_scores_array with +01:00 timestamp
        let payload = serde_json::json!([
            {
                "id": 9901_i64,
                "beatmap_id": 202,
                "ended_at": "2026-12-17T13:00:10+01:00",
                "passed": true,
                "mods": [],
                "statistics": { "perfect": 970, "great": 30, "good": 0, "ok": 0, "meh": 0, "miss": 0 }
            }
        ]);
        let parsed = parse_scores_array(&payload);
        let mut r_tz = make_run(202, ts_z);
        evaluate_lucky_attempts(&mut r_tz, &parsed, ts_z + 30);
        assert_eq!(r_tz.status, "cleared");
    }

    #[test]
    fn lucky_reroll_blocked_while_active_and_abandon_allows_redraw() {
        let db = Database::open_in_memory().unwrap();
        let now = 1_797_500_000;
        let bm = BeatmapRecord {
            beatmap_id: 501,
            beatmapset_id: 1501,
            key_count: 4,
            ranked_status: "ranked".to_string(),
            total_notes: 800,
            ln_count: 0,
            ln_ratio: 0.0,
            drain_sec: 100.0,
            bpm_mode: 175.0,
            bpm_max: 175.0,
            sv_change_count: 0,
            sv_multiplier_std: 0.0,
            has_bpm_gimmick: false,
            p50_nps: 8.0,
            p90_nps: 11.0,
            max_nps: 14.0,
            active_drain_sec: 75.0,
            active_drain_ratio: 0.75,
            max_cont_sec: 50.0,
            half_split_ratio: 1.0,
            is_stamina_trap: false,
            dominant_style: "stream".to_string(),
            style_tags_json: "[]".to_string(),
            is_vibro_base: false,
            in_lazer_library: true,
            sha256_hash: "lsha".to_string(),
            md5_hash: "lmd5".to_string(),
            osu_file_path: String::new(),
            indexed_at: now,
        };
        db.upsert_beatmap(&bm).unwrap();
        db.upsert_beatmap_rate_metrics(&BeatmapRateMetricsRecord {
            beatmap_id: 501,
            rate_pct: 100,
            is_ranked_rate: true,
            rosu_sr: 2.8,
            rosu_pp_92: 180.0,
            rosu_pp_94: 200.0,
            rosu_pp_95: 220.0,
            rosu_pp_96: 240.0,
            rosu_pp_97: 260.0,
            rosu_pp_98: 280.0,
            rosu_pp_99: 310.0,
            is_vibro_at_rate: false,
            max_combo: 800,
            n_objects: 0,
            n_hold_notes: 0,
            is_convert: false,
        })
        .unwrap();

        let first = draw_lucky_run(&db, "library", false, true, now, Some(0)).unwrap();
        assert_eq!(first.active_run.as_ref().unwrap().status, "active");

        // Reroll must be blocked while active
        let reroll_err = draw_lucky_run(&db, "library", false, true, now + 5, Some(0));
        assert!(reroll_err.is_err());

        // Abandon sets failed
        let abandoned = abandon_lucky_run(&db, now + 10).unwrap();
        assert_eq!(abandoned.active_run.as_ref().unwrap().status, "failed");

        // Now drawing a new run succeeds, and manual_lucky_attempt works
        let second = draw_lucky_run(&db, "library", false, true, now + 20, Some(0)).unwrap();
        assert_eq!(second.active_run.as_ref().unwrap().status, "active");

        let manual = manual_lucky_attempt(&db, true, 97.5, now + 30).unwrap();
        assert_eq!(manual.active_run.as_ref().unwrap().status, "cleared");
        assert_eq!(manual.stats.cleared_count, 1);
        assert_eq!(manual.stats.failed_count, 1);
        assert_eq!(manual.stats.current_streak, 1);
    }

    #[test]
    fn lucky_expires_after_24h_and_allows_redraw() {
        let db = Database::open_in_memory().unwrap();
        let now = 1_797_500_000;
        let run = LuckyRunRecord {
            run_id: 0,
            beatmap_id: 777,
            source_mode: "library".to_string(),
            target_acc: LUCKY_TARGET_ACC,
            attempts_used: 0,
            max_attempts: LUCKY_MAX_ATTEMPTS,
            status: "active".to_string(),
            best_acc_305: 0.0,
            seen_score_ids_json: "[]".to_string(),
            started_at: now - LUCKY_RUN_TTL_SEC - 5,
            finished_at: None,
        };
        db.insert_lucky_run(&run).unwrap();
        let expired = expire_stale_lucky_run(&db, now);
        assert!(expired.is_some());
        assert_eq!(expired.unwrap().status, "failed");
        assert!(db.get_active_lucky_run().unwrap().is_none());
    }

    #[test]
    fn lucky_new_excludes_owned_set_and_failed_ht() {
        let db = Database::open_in_memory().unwrap();
        let now = 1_797_500_000;
        let mk = |id: i64, set_id: i64, in_lib: bool| BeatmapRecord {
            beatmap_id: id, beatmapset_id: set_id, key_count: 4, ranked_status: "ranked".to_string(),
            total_notes: 800, ln_count: 0, ln_ratio: 0.0, drain_sec: 100.0, bpm_mode: 180.0,
            bpm_max: 180.0, sv_change_count: 0, sv_multiplier_std: 0.0, has_bpm_gimmick: false,
            p50_nps: 8.0, p90_nps: 11.0, max_nps: 14.0, active_drain_sec: 75.0,
            active_drain_ratio: 0.75, max_cont_sec: 50.0, half_split_ratio: 1.0,
            is_stamina_trap: false, dominant_style: "js".to_string(), style_tags_json: "[]".to_string(),
            is_vibro_base: false, in_lazer_library: in_lib, sha256_hash: format!("s{id}"),
            md5_hash: format!("m{id}"), osu_file_path: String::new(), indexed_at: now,
        };
        db.upsert_beatmap(&mk(901, 5001, true)).unwrap();  // owned
        db.upsert_beatmap(&mk(902, 5001, false)).unwrap(); // sibling of owned set
        db.upsert_beatmap(&mk(903, 5002, false)).unwrap(); // played failed HT
        db.upsert_beatmap(&mk(904, 5003, false)).unwrap(); // truly new
        db.upsert_recent_scores(&[crate::db::PlayerScoreRecord {
            score_id: 9003, beatmap_id: 903, is_lazer: true, passed: false,
            mods_json: r#"["HT"]"#.to_string(), rate_pct: 75,
            n320: 100, n300: 50, n200: 10, n100: 0, n50: 0, n_miss: 20,
            acc_305: 80.0, acc_320: 78.0, pp_official: None, played_at: now, is_top100: false,
        }]).unwrap();
        let cands = db.query_lucky_candidates("new", true).unwrap();
        let ids: Vec<i64> = cands.into_iter().map(|(b, _)| b.beatmap_id).collect();
        assert_eq!(ids, vec![904], "Only truly new unplayed diff 904 must be eligible");
    }
}

