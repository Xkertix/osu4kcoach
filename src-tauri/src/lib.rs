mod replay_diag;
mod safe_json;
pub mod catalog;
pub mod db;
mod dan_engine;
mod search_engine;
mod insights;
mod practice_plan;
mod updater;
pub mod hash_utils;
mod lucky_map;
pub mod osu_api;
pub mod osu_parser;
pub mod player_profiler;
mod pp_push;
mod recommender;
mod sync_engine;
mod warmup_generator;

use db::{AppConfig, BeatmapWithMetrics, DailyWarmupState, Database, PlayerProfile, SkillProfileRecord};
use lucky_map::{check_lucky_run_live, get_lucky_state, LuckyStatePayload};
use osu_api::OsuClient;
use player_profiler::{recompute_skill_profiles, sync_player_scores, sync_recent_scores_only};
use pp_push::{
    query_dan_browser, query_discover_cached_advanced, recommend_pp_farm_with_rank_mode,
    recommend_push_with_mode_and_cache, recover_meta_from_osu_file, DanBrowserResult,
    PpFarmResult, PushResult, DEFAULT_MAX_DURATION_SEC,
};
use recommender::{
    apply_music_vote_weights, build_or_refresh_profile, get_recommendations, get_warmup_cards,
    FilterParams, MapCard, WarmupPayload,
};
use serde::Serialize;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use sync_engine::{
    bootstrap_env_config, build_and_export_seed_pack as build_and_export_seed_pack_impl,
    draw_or_fetch_lucky_new, lazy_fetch_missing_osu_for_candidates,
    open_beatmap_in_lazer as open_lazer_impl, resolve_lazer_path,
    run_pp_farm_shard_scan, run_silent_auto_sync as run_silent_auto_sync_impl,
    scan_lazer_library_cancellable, sync_missing_top100_and_refresh_skills,
    sync_peer_recommendations as sync_peer_recommendations_impl, LazerScanSummary, PeerSyncSummary,
    ScanProgress, SeedPackExportSummary,
};
use tauri::{AppHandle, Manager, State};
use warmup_generator::{
    check_warmup_progress_live as check_warmup_live_v2, get_or_create_warmup_session,
    reset_warmup_session, WarmupPlan, WarmupSessionResponse,
};

#[derive(Debug, Default)]
pub struct LivePollState {
    pub last_api_fetch_ms: i64,
    pub last_signature: String,
}

#[derive(Debug, Clone, Serialize)]
pub struct RateAccEntry {
    pub rate: i32,
    pub acc: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct HeatmapDay {
    pub date: String,
    pub passed_count: usize,
    pub total_count: usize,
    pub avg_acc: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct SessionAndStreakStats {
    pub today_date: String,
    pub today_total_plays: usize,
    pub today_passed_plays: usize,
    pub today_fails: usize,
    pub today_avg_acc: f64,
    pub today_ma_ratio: f64,
    pub week_avg_acc: f64,
    pub acc_delta_vs_week: f64,
    pub fatigue_warning: bool,
    pub fatigue_reason: String,
    pub current_streak_days: usize,
    pub best_streak_days: usize,
    pub total_active_days: usize,
    pub heatmap_days: Vec<HeatmapDay>,
}

#[derive(Debug, Clone, Serialize)]
pub struct LiveSyncSnapshot {
    pub changed: bool,
    pub throttled: bool,
    pub new_scores_count: usize,
    pub completed_beatmap_ids: Vec<i64>,
    pub best_acc_by_beatmap: std::collections::HashMap<String, f64>,
    pub rate_acc_by_beatmap: std::collections::HashMap<String, Vec<RateAccEntry>>,
    pub warmup_progress: Option<DailyWarmupState>,
    pub lucky_status: Option<String>,
    pub lucky_attempts_used: Option<i64>,
    #[serde(default)]
    pub api_ok: bool,
}

fn build_rate_acc_map(db: &Database) -> std::collections::HashMap<String, Vec<RateAccEntry>> {
    let rows = db.get_passed_scores_rate_acc().unwrap_or_default();
    let mut map: std::collections::HashMap<String, Vec<RateAccEntry>> = std::collections::HashMap::new();
    for (bmid, rate, acc) in rows {
        map.entry(bmid.to_string()).or_default().push(RateAccEntry { rate, acc });
    }
    map
}

pub(crate) fn persist_recent_scores(db: &Database, recent: &[osu_api::ApiScore]) -> usize {
    if recent.is_empty() {
        return 0;
    }
    for s in recent {
        if let Some(ref bm) = s.beatmap {
            if bm.id > 0 && !bm.checksum.is_empty() {
                let _ = db.migrate_negative_beatmap_id_by_md5(
                    &bm.checksum,
                    bm.id,
                    Some(s.beatmapset_id),
                    Some(&bm.status),
                );
            }
        }
    }
    let records: Vec<db::PlayerScoreRecord> = recent
        .iter()
        .filter(|s| s.score_id != 0)
        .map(|s| player_profiler::api_score_to_record(s, false))
        .collect();
    if records.is_empty() {
        return 0;
    }
    let existing_ids: std::collections::HashSet<i64> = db
        .list_player_scores()
        .unwrap_or_default()
        .into_iter()
        .map(|s| s.score_id)
        .collect();
    let new_count = records
        .iter()
        .filter(|r| !existing_ids.contains(&r.score_id))
        .count();
    let _ = db.upsert_recent_scores(&records);
    let pairs: Vec<(i64, i64)> = recent
        .iter()
        .map(|s| (s.score_id, s.beatmapset_id))
        .collect();
    let _ = db.update_player_score_beatmapset_ids(&pairs);
    new_count
}

pub struct AppState {
    pub db: Arc<Database>,
    pub api: Arc<OsuClient>,
    pub data_dir: PathBuf,
    pub scan_progress: Arc<Mutex<ScanProgress>>,
    pub scan_cancel: Arc<AtomicBool>,
    pub lazer_auto_scan_running: Arc<AtomicBool>,
    pub live_poll_state: Arc<Mutex<LivePollState>>,
}

#[derive(Debug, Serialize)]
pub struct PublicAppConfig {
    pub username: String,
    pub client_id: String,
    pub has_client_secret: bool,
    pub user_id: Option<i64>,
    pub avatar_url: Option<String>,
    pub country_code: Option<String>,
    pub pp: Option<f64>,
    pub global_rank: Option<i64>,
    pub lazer_path: Option<String>,
    pub resolved_lazer_path: Option<String>,
    pub auto_scan_lazer: bool,
}

impl PublicAppConfig {
    fn from_config(cfg: &AppConfig, resolved_lazer: Option<PathBuf>, auto_scan_lazer: bool) -> Self {
        Self {
            username: cfg.username.clone(),
            client_id: cfg.client_id.clone(),
            has_client_secret: !cfg.client_secret.trim().is_empty(),
            user_id: cfg.user_id,
            avatar_url: cfg.avatar_url.clone(),
            country_code: cfg.country_code.clone(),
            pp: cfg.pp,
            global_rank: cfg.global_rank,
            lazer_path: cfg.lazer_path.clone(),
            resolved_lazer_path: resolved_lazer.map(|p| p.to_string_lossy().to_string()),
            auto_scan_lazer,
        }
    }
}

#[derive(Debug, Serialize)]
pub struct InitialStateResponse {
    pub configured: bool,
    pub has_api_keys: bool,
    pub config: Option<PublicAppConfig>,
    pub profile: Option<PlayerProfile>,
    pub dismissed_count: i64,
    pub beatmaps_count: i64,
}

#[tauri::command]
async fn get_initial_state(state: State<'_, AppState>) -> Result<InitialStateResponse, String> {
    let raw_config = state
        .db
        .get_config()
        .map_err(|e| format!("Błąd bazy danych: {e}"))?;
    let has_worker_oauth = state.db.has_worker_oauth_token();
    let has_api_keys = raw_config
        .as_ref()
        .map(|c| {
            (!c.client_id.trim().is_empty() && !c.client_secret.trim().is_empty())
                || has_worker_oauth
        })
        .unwrap_or(false);
    let configured = raw_config
        .as_ref()
        .map(|c| !c.username.trim().is_empty() && has_api_keys)
        .unwrap_or(false);
    let resolved_lazer = resolve_lazer_path(&state.db);
    let auto_scan_lazer = state.db.get_auto_scan_lazer();
    let config = raw_config
        .as_ref()
        .map(|c| PublicAppConfig::from_config(c, resolved_lazer, auto_scan_lazer));
    let profile = state.db.get_player_snapshot().unwrap_or(None);
    let dismissed_count = state.db.get_dismissed_count().unwrap_or(0);
    let beatmaps_count = state.db.count_beatmaps().unwrap_or(0);
    Ok(InitialStateResponse {
        configured,
        has_api_keys,
        config,
        profile,
        dismissed_count,
        beatmaps_count,
    })
}

fn make_oauth_nonce() -> String {
    use std::collections::hash_map::RandomState;
    use std::hash::{BuildHasher, Hasher};
    let mut out = String::with_capacity(64);
    for i in 0..4u64 {
        let mut h = RandomState::new().build_hasher();
        h.write_u64(i);
        out.push_str(&format!("{:016x}", h.finish()));
    }
    out
}

fn oauth_url_encode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn oauth_url_decode(s: &str) -> String {
    let bytes = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'+' {
            out.push(b' ');
            i += 1;
        } else if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
            out.push(bytes[i]);
            i += 1;
        } else {
            out.push(bytes[i]);
            i += 1;
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[tauri::command]
async fn connect_with_osu_browser(state: State<'_, AppState>) -> Result<PlayerProfile, String> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0")
        .await
        .map_err(|e| format!("Nie uda\u{0142}o si\u{0119} uruchomi\u{0107} lokalnego odbiornika: {e}"))?;
    let port = listener
        .local_addr()
        .map_err(|e| format!("B\u{0142}\u{0105}d adresu lokalnego: {e}"))?
        .port();
    let nonce = make_oauth_nonce();
    let redirect_uri = format!("{}/callback", osu_api::OAUTH_WORKER_URL);
    let auth_url = format!(
        "https://osu.ppy.sh/oauth/authorize?client_id={}&redirect_uri={}&response_type=code&scope=public%20identify&state={}.{}",
        osu_api::PUBLIC_OSU_CLIENT_ID,
        oauth_url_encode(&redirect_uri),
        port,
        nonce
    );

    if tauri_plugin_opener::open_url(&auth_url, None::<&str>).is_err() {
        let _ = std::process::Command::new("rundll32")
            .args(["url.dll,FileProtocolHandler", &auth_url])
            .spawn();
    }

    let ok_html = "<!doctype html><meta charset=utf-8><body style='font-family:system-ui,sans-serif;background:#14121d;color:#fff;padding:48px;text-align:center'><h2>\u{2713} Po\u{0142}\u{0105}czono z osu!</h2><p style='color:#a1a1aa'>Mo\u{017c}esz zamkn\u{0105}\u{0107} t\u{0119} kart\u{0119} i wr\u{00f3}ci\u{0107} do Taktix 4K MANIA.</p></body>";
    let err_html = "<!doctype html><meta charset=utf-8><body style='font-family:system-ui,sans-serif;background:#14121d;color:#fff;padding:48px;text-align:center'><h2>Anulowano logowanie</h2><p style='color:#a1a1aa'>Mo\u{017c}esz zamkn\u{0105}\u{0107} t\u{0119} kart\u{0119} i spr\u{00f3}bowa\u{0107} ponownie w aplikacji.</p></body>";

    let code = tokio::time::timeout(std::time::Duration::from_secs(180), async {
        loop {
            let (mut sock, _) = listener
                .accept()
                .await
                .map_err(|e| format!("B\u{0142}\u{0105}d po\u{0142}\u{0105}czenia callback: {e}"))?;
            let mut buf = [0u8; 8192];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            if n == 0 {
                continue;
            }
            let req = String::from_utf8_lossy(&buf[..n]);
            let first_line = req.lines().next().unwrap_or("");
            let target = first_line.split_whitespace().nth(1).unwrap_or("");
            if !target.starts_with("/callback") {
                let r = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
                let _ = sock.write_all(r.as_bytes()).await;
                let _ = sock.flush().await;
                continue;
            }

            let query = target.split_once('?').map(|x| x.1).unwrap_or("");
            let mut got_code = String::new();
            let mut got_state = String::new();
            let mut got_err = String::new();
            for pair in query.split('&') {
                if let Some((k, v)) = pair.split_once('=') {
                    match k {
                        "code" => got_code = oauth_url_decode(v),
                        "state" => got_state = oauth_url_decode(v),
                        "error" => got_err = oauth_url_decode(v),
                        _ => {}
                    }
                }
            }

            if !got_err.is_empty() {
                let r = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{err_html}", err_html.len());
                let _ = sock.write_all(r.as_bytes()).await;
                let _ = sock.flush().await;
                return Err("Anulowano logowanie w przegl\u{0105}darce.".to_string());
            }

            if got_state != nonce || got_code.is_empty() {
                let r = format!("HTTP/1.1 400 Bad Request\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{err_html}", err_html.len());
                let _ = sock.write_all(r.as_bytes()).await;
                let _ = sock.flush().await;
                return Err("Nieprawid\u{0142}owy token bezpiecze\u{0144}stwa (state). Spr\u{00f3}buj ponownie.".to_string());
            }

            let r = format!("HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{ok_html}", ok_html.len());
            let _ = sock.write_all(r.as_bytes()).await;
            let _ = sock.flush().await;
            return Ok(got_code);
        }
    })
    .await
    .map_err(|_| "Min\u{0105}\u{0142} czas oczekiwania na logowanie (3 min).".to_string())??;

    let (access_token, refresh_token, expires_in) = state.api.exchange_worker_oauth_code(&code).await?;
    let (uid, username) = state.api.fetch_me_mania_identity(&access_token).await?;

    let existing = state.db.get_config().ok().flatten();
    let cfg = AppConfig {
        username: username.clone(),
        client_id: existing.as_ref().map(|c| c.client_id.clone()).unwrap_or_default(),
        client_secret: existing.as_ref().map(|c| c.client_secret.clone()).unwrap_or_default(),
        user_id: Some(uid),
        avatar_url: existing.as_ref().and_then(|c| c.avatar_url.clone()),
        country_code: existing.as_ref().and_then(|c| c.country_code.clone()),
        pp: existing.as_ref().and_then(|c| c.pp),
        global_rank: existing.as_ref().and_then(|c| c.global_rank),
        lazer_path: existing.and_then(|c| c.lazer_path),
    };
    state
        .db
        .save_config(&cfg)
        .map_err(|e| format!("Nie uda\u{0142}o si\u{0119} zapisa\u{0107} konfiguracji: {e}"))?;
    state
        .db
        .save_worker_token(&access_token, refresh_token.as_deref(), expires_in)
        .map_err(|e| format!("Nie uda\u{0142}o si\u{0119} zapisa\u{0107} tokena: {e}"))?;

    build_or_refresh_profile(&state.db, &state.api, &username).await
}
#[tauri::command]
async fn save_and_connect(
    state: State<'_, AppState>,
    username: String,
    client_id: String,
    client_secret: Option<String>,
    lazer_path: Option<String>,
) -> Result<PlayerProfile, String> {
    let existing = state.db.get_config().ok().flatten();
    let effective_secret = client_secret
        .as_deref()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(|s| s.to_string())
        .or_else(|| {
            existing
                .as_ref()
                .map(|c| c.client_secret.trim().to_string())
                .filter(|s| !s.is_empty())
        })
        .unwrap_or_default();

    if username.trim().is_empty() || client_id.trim().is_empty() || effective_secret.is_empty() {
        return Err(
            "Wypełnij wszystkie pola: nick z osu!, Client ID oraz Client Secret.".to_string(),
        );
    }
    let effective_lazer = lazer_path
        .map(|s| s.trim().to_string())
        .filter(|s| !s.is_empty())
        .or_else(|| existing.and_then(|c| c.lazer_path));

    let cfg = AppConfig {
        username: username.trim().to_string(),
        client_id: client_id.trim().to_string(),
        client_secret: effective_secret,
        user_id: None,
        avatar_url: None,
        country_code: None,
        pp: None,
        global_rank: None,
        lazer_path: effective_lazer,
    };
    state
        .db
        .save_config(&cfg)
        .map_err(|e| format!("Nie udało się zapisać konfiguracji: {e}"))?;
    let _ = state.db.clear_token();

    build_or_refresh_profile(&state.db, &state.api, &cfg.username).await
}

#[tauri::command]
async fn save_lazer_path(
    state: State<'_, AppState>,
    lazer_path: Option<String>,
) -> Result<PublicAppConfig, String> {
    state
        .db
        .update_lazer_path(lazer_path.as_deref())
        .map_err(|e| format!("Nie udało się zapisać ścieżki osu!lazer: {e}"))?;
    let raw = state
        .db
        .get_config()
        .map_err(|e| format!("Błąd odczytu konfiguracji: {e}"))?
        .ok_or_else(|| "Brak zapisanej konfiguracji konta.".to_string())?;
    let resolved = resolve_lazer_path(&state.db);
    let auto_scan_lazer = state.db.get_auto_scan_lazer();
    Ok(PublicAppConfig::from_config(&raw, resolved, auto_scan_lazer))
}

#[tauri::command]
async fn refresh_profile(state: State<'_, AppState>) -> Result<PlayerProfile, String> {
    let cfg = state
        .db
        .get_config()
        .map_err(|e| format!("Błąd odczytu konfiguracji: {e}"))?
        .ok_or_else(|| "Brak zapisanej konfiguracji konta.".to_string())?;
    build_or_refresh_profile(&state.db, &state.api, &cfg.username).await
}

#[tauri::command]
async fn get_warmup(
    state: State<'_, AppState>,
    mood: String,
    use_new_maps: bool,
) -> Result<WarmupPayload, String> {
    let profile = get_or_load_profile(&state).await?;
    get_warmup_cards(&state.db, &state.api, &profile, &mood, use_new_maps).await
}

#[tauri::command]
async fn check_warmup_progress(state: State<'_, AppState>) -> Result<DailyWarmupState, String> {
    let profile = get_or_load_profile(&state).await?;
    check_warmup_live_v2(&state.db, &state.api, profile.user_id).await
}

#[tauri::command]
async fn fetch_recommendations(
    state: State<'_, AppState>,
    filters: FilterParams,
) -> Result<Vec<MapCard>, String> {
    let profile = get_or_load_profile(&state).await?;
    get_recommendations(&state.db, &state.api, &profile, &filters).await
}

#[tauri::command]
async fn dismiss_map(
    state: State<'_, AppState>,
    beatmap_id: i64,
    beatmapset_id: i64,
    reason: String,
) -> Result<(), String> {
    state
        .db
        .add_played_or_dismissed(beatmap_id, beatmapset_id, &reason)
        .map_err(|e| format!("Nie udało się zapisać odrzucenia mapy: {e}"))
}

#[tauri::command]
async fn vote_music(
    state: State<'_, AppState>,
    beatmapset_id: i64,
    genre_name: String,
    language_name: String,
    artist: String,
    tags: String,
    vote: i32,
) -> Result<i32, String> {
    let prev = state.db.get_music_feedback(beatmapset_id).unwrap_or(None).unwrap_or(0);
    let next_vote = if prev == vote { 0 } else { vote };
    let delta = (next_vote - prev) as f64;
    state
        .db
        .set_music_feedback(beatmapset_id, next_vote)
        .map_err(|e| format!("Błąd zapisu oceny utworu: {e}"))?;
    if delta.abs() > 0.1 {
        apply_music_vote_weights(&state.db, &genre_name, &language_name, &artist, &tags, delta);
    }
    Ok(next_vote)
}

#[tauri::command]
async fn toggle_queue(
    state: State<'_, AppState>,
    card: MapCard,
    add: bool,
) -> Result<bool, String> {
    if add {
        let mut stored = card.clone();
        stored.in_queue = true;
        let json = serde_json::to_string(&stored).map_err(|e| e.to_string())?;
        state
            .db
            .add_to_queue(card.beatmap_id, card.beatmapset_id, &json)
            .map_err(|e| format!("Błąd dodawania do kolejki: {e}"))?;
        Ok(true)
    } else {
        state
            .db
            .remove_from_queue(card.beatmap_id)
            .map_err(|e| format!("Błąd usuwania z kolejki: {e}"))?;
        Ok(false)
    }
}

#[tauri::command]
async fn get_queue(state: State<'_, AppState>) -> Result<Vec<MapCard>, String> {
    let rows = state
        .db
        .list_queue_json()
        .map_err(|e| format!("Błąd odczytu kolejki: {e}"))?;
    let votes = state.db.get_all_music_feedback().unwrap_or_default();
    let mut out = Vec::new();
    for j in rows {
        if let Ok(mut card) = serde_json::from_str::<MapCard>(&j) {
            card.in_queue = true;
            card.music_vote = votes.get(&card.beatmapset_id).copied().unwrap_or(0);
            out.push(card);
        }
    }
    Ok(out)
}

#[tauri::command]
async fn clear_manual_dismissed(state: State<'_, AppState>) -> Result<usize, String> {
    state
        .db
        .clear_manual_dismissed()
        .map_err(|e| format!("Błąd czyszczenia listy pominiętych: {e}"))
}

#[tauri::command]
async fn open_in_osu(
    app: AppHandle,
    state: State<'_, AppState>,
    beatmap_id: i64,
) -> Result<(), String> {
    let osz_cache_dir = state.data_dir.join("osz_cache");
    let lucky_cache_dir = state.data_dir.join("lucky_cache");
    open_lazer_impl(&app, &state.db, &state.api, &osz_cache_dir, &lucky_cache_dir, beatmap_id).await
}

#[tauri::command]
async fn open_beatmap_in_lazer(
    app: AppHandle,
    state: State<'_, AppState>,
    beatmap_id: i64,
) -> Result<(), String> {
    let osz_cache_dir = state.data_dir.join("osz_cache");
    let lucky_cache_dir = state.data_dir.join("lucky_cache");
    open_lazer_impl(&app, &state.db, &state.api, &osz_cache_dir, &lucky_cache_dir, beatmap_id).await
}

#[tauri::command]
async fn fetch_media_data_url(
    state: State<'_, AppState>,
    url: String,
    fallback_mime: String,
) -> Result<String, String> {
    state.api.fetch_data_url(&url, &fallback_mime).await
}

#[tauri::command]
async fn get_pp_farm_recommendations(
    state: State<'_, AppState>,
    only_new_unplayed: Option<bool>,
    include_stamina_traps: Option<bool>,
    style_filter: Option<String>,
    max_ln_percent: Option<f64>,
    min_pp: Option<f64>,
    max_pp: Option<f64>,
    max_duration_sec: Option<i32>,
    limit: Option<usize>,
    form_mode: Option<String>,
    rank_mode: Option<String>,
    mood: Option<String>,
) -> Result<PpFarmResult, String> {
    let _ = mood;
    let eff_max_dur = match max_duration_sec {
        None => Some(DEFAULT_MAX_DURATION_SEC),
        Some(v) if v <= 0 => None,
        Some(v) => Some(v),
    };
    let mood_sr_offset = Some(0.0);
    let osu_cache_dir = state.data_dir.join("osu_cache");
    let req_limit = limit.unwrap_or(24);
    let eff_rank_mode = match rank_mode.as_deref().map(|s| s.trim().to_ascii_lowercase()).as_deref() {
        Some("max_pp") | Some("raw") | Some("legacy") => "max_pp",
        _ => "personal",
    };
    let mut res = recommend_pp_farm_with_rank_mode(
        &state.db,
        only_new_unplayed.unwrap_or(false),
        include_stamina_traps.unwrap_or(false),
        style_filter.as_deref(),
        max_ln_percent,
        min_pp,
        max_pp,
        eff_max_dur,
        Some(&osu_cache_dir),
        req_limit.saturating_mul(2).min(120),
        match form_mode.as_deref().map(str::trim) {
            Some("top100") | Some("peak") | Some("records") => Some("records"),
            _ => Some("recent"),
        },
        mood_sr_offset,
        Some(eff_rank_mode),
    )?;
    let mut seen_pp_sets = std::collections::HashSet::new();
    res.items.retain(|it| it.beatmapset_id <= 0 || seen_pp_sets.insert(it.beatmapset_id));
    // Re-verify live status for top PP Farm candidates so pre-v0.8.2 Loved maps stored as "ranked" get fixed permanently.
    let check_ids: Vec<i64> = res
        .items
        .iter()
        .map(|it| it.beatmap_id)
        .filter(|&id| id > 0)
        .take(50)
        .collect();
    if !check_ids.is_empty() {
        if let Ok(Ok(live_statuses)) = tokio::time::timeout(
            std::time::Duration::from_secs(4),
            state.api.fetch_beatmap_statuses(&check_ids),
        )
        .await
        {
            if !live_statuses.is_empty() {
                let mut live_map = std::collections::HashMap::with_capacity(live_statuses.len());
                for (bmid, set_id, status) in live_statuses {
                    let _ = state.db.update_beatmap_status_and_set(bmid, set_id, &status);
                    live_map.insert(bmid, status);
                }
                res.items.retain(|it| match live_map.get(&it.beatmap_id) {
                    Some(st) => pp_push::is_ranked_or_approved_status(st),
                    None => true,
                });
            }
        }
    }
    res.items.truncate(req_limit);
    Ok(res)
}

#[tauri::command]
async fn get_push_recommendations(
    state: State<'_, AppState>,
    target_style: Option<String>,
    only_new_unplayed: Option<bool>,
    max_duration_sec: Option<i32>,
    limit: Option<usize>,
    nomod_only: Option<bool>,
) -> Result<PushResult, String> {
    let comfort = state
        .db
        .get_player_snapshot()
        .ok()
        .flatten()
        .map(|p| p.comfort_sr)
        .filter(|&c| c > 0.0)
        .unwrap_or(4.5);
    let osu_cache_dir = state.data_dir.join("osu_cache");
    let _ = lazy_fetch_missing_osu_for_candidates(
        &state.db,
        &state.api,
        &osu_cache_dir,
        (comfort - 1.5).max(1.0),
        comfort + 1.5,
        6,
    )
    .await;
    let eff_max_dur = max_duration_sec.filter(|&v| v > 0);
    let mut res = recommend_push_with_mode_and_cache(
        &state.db,
        target_style.as_deref(),
        only_new_unplayed.unwrap_or(false),
        eff_max_dur,
        limit.unwrap_or(24),
        nomod_only,
        Some(&osu_cache_dir),
    )?;
    for it in &mut res.items {
        if it.meta.is_none() {
            it.meta = recover_meta_from_osu_file(
                &state.db,
                it.beatmap_id,
                it.beatmapset_id,
                &it.ranked_status,
                it.rosu_sr,
                Some(&osu_cache_dir),
            );
        }
    }
    Ok(res)
}

#[tauri::command]
async fn get_discover_cached_recommendations(
    state: State<'_, AppState>,
    only_new_unplayed: Option<bool>,
    status_filter: String,
    style_filter: String,
    jack_type: Option<String>,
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
    only_popular: Option<bool>,
    mood: Option<String>,
    max_duration_sec: Option<i32>,
    limit: Option<usize>,
) -> Result<Vec<BeatmapWithMetrics>, String> {
    let target_limit = limit.unwrap_or(24).max(1);
    let pool_limit = target_limit.saturating_mul(8).max(200);
    let raw_rows = query_discover_cached_advanced(
        &state.db,
        only_new_unplayed.unwrap_or(false),
        &status_filter,
        &style_filter,
        jack_type.as_deref(),
        sr_min,
        sr_max,
        bpm_min,
        bpm_max,
        length_min,
        length_max,
        min_ln_percent,
        max_ln_percent,
        min_chordjack,
        max_chordjack,
        only_popular.unwrap_or(false),
        max_duration_sec.filter(|&v| v > 0),
        pool_limit,
    )?;

    let style_is_all = {
        let st = style_filter.trim().to_ascii_lowercase();
        let jt = jack_type.as_deref().unwrap_or("").trim().to_ascii_lowercase();
        (st.is_empty() || st == "all") && (jt.is_empty() || jt == "all")
    };
    let want_balance_status = {
        let st = status_filter.trim().to_ascii_lowercase();
        st == "ranked_loved" || st == "all"
    };

    // Per-style Dan ceiling when showing mixed styles in Odkrywaj.
    let mut dan_cache: std::collections::HashMap<(i64, i32), db::DanEstimateRecord> =
        std::collections::HashMap::new();
    let mut dan100: std::collections::HashMap<i64, db::DanEstimateRecord> =
        std::collections::HashMap::new();
    let (mut rc_ref_dan, mut ln_ref_dan): (Option<f64>, Option<f64>) = (None, None);
    if style_is_all {
        if let Ok(all_d) = state.db.list_all_dan_estimates() {
            for d in all_d {
                if d.rate_pct == 100 {
                    dan100.insert(d.beatmap_id, d.clone());
                }
                dan_cache.insert((d.beatmap_id, d.rate_pct), d);
            }
        }
        let osu_cache_dir = state.data_dir.join("osu_cache");
        let mut lazy_dan_budget = 20usize;
        let mut skipped_no_dan = 0usize;
        let mut rc_vals: Vec<f64> = Vec::new();
        let mut ln_vals: Vec<f64> = Vec::new();
        if let Ok(scores) = state.db.list_player_scores() {
            for s in scores.iter().filter(|s| {
                s.passed
                    && s.is_top100
                    && !player_profiler::has_disqualifying_mod(&s.mods_json)
            }) {
                let dan_opt = if let Some(d) = dan_cache.get(&(s.beatmap_id, s.rate_pct)) {
                    Some(d.clone())
                } else {
                    let osu_path = state
                        .db
                        .get_beatmap(s.beatmap_id)
                        .ok()
                        .flatten()
                        .map(|b| b.osu_file_path)
                        .unwrap_or_default();
                    dan_engine::get_or_compute_dan(
                        &state.db,
                        s.beatmap_id,
                        &osu_path,
                        Some(&osu_cache_dir),
                        s.rate_pct,
                        None,
                        &mut dan_cache,
                        &mut lazy_dan_budget,
                    )
                };
                let Some(d) = dan_opt else {
                    skipped_no_dan += 1;
                    continue;
                };
                let dv = d.raw_dan;
                if dv.is_finite() && dv > 0.0 {
                    if d.family == "ln" || d.ln_ratio >= 0.45 {
                        ln_vals.push(dv);
                    } else {
                        rc_vals.push(dv);
                    }
                }
            }
        }
        if skipped_no_dan > 0 {
            eprintln!(
                "[Odkrywaj] Pominieto {skipped_no_dan} wynikow Top 100 bez dokladnego Dan (rate_pct) w cache."
            );
        }
        if rc_vals.len() >= 3 {
            rc_vals.sort_by(|a, b| a.total_cmp(b));
            rc_ref_dan = Some(rc_vals[(rc_vals.len() * 65) / 100]);
        }
        if ln_vals.len() >= 3 {
            ln_vals.sort_by(|a, b| a.total_cmp(b));
            ln_ref_dan = Some(ln_vals[(ln_vals.len() * 65) / 100]);
        }
    }
    let _ = mood;
    let dan_over_cap = 1.35;

    let mut deduped: Vec<BeatmapWithMetrics> = Vec::with_capacity(raw_rows.len());
    let mut seen_sets = std::collections::HashSet::new();
    for r in raw_rows {
        if r.beatmap.beatmapset_id > 0 && !seen_sets.insert(r.beatmap.beatmapset_id) {
            continue;
        }
        if style_is_all {
            if let Some(d) = dan100.get(&r.beatmap.beatmap_id) {
                let is_ln = r.beatmap.ln_ratio >= 0.45 || d.family == "ln";
                let ref_d = if is_ln { ln_ref_dan } else { rc_ref_dan };
                if let Some(rd) = ref_d {
                    if d.raw_dan > rd + dan_over_cap {
                        continue;
                    }
                }
            }
        }
        deduped.push(r);
    }

    let is_ranked_row = |r: &BeatmapWithMetrics| -> bool {
        matches!(
            r.beatmap.ranked_status.trim().to_ascii_lowercase().as_str(),
            "ranked" | "approved" | "1" | "2"
        )
    };
    let max_loved = if want_balance_status { (target_limit + 1) / 2 } else { target_limit };
    let max_per_style = if style_is_all { ((target_limit + 3) / 4).max(3) } else { target_limit };

    let mut rows: Vec<BeatmapWithMetrics> = Vec::with_capacity(target_limit.min(deduped.len()));
    let mut used_indices = vec![false; deduped.len()];
    let mut style_counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut loved_count = 0usize;

    // Pass 1: respect both style diversity and Ranked/Loved balance caps.
    for (idx, r) in deduped.iter().enumerate() {
        if rows.len() >= target_limit {
            break;
        }
        let ranked = is_ranked_row(r);
        if !ranked && loved_count >= max_loved {
            continue;
        }
        let st_key = r.beatmap.dominant_style.to_ascii_lowercase();
        let sc = style_counts.get(&st_key).copied().unwrap_or(0);
        if sc >= max_per_style {
            continue;
        }
        used_indices[idx] = true;
        *style_counts.entry(st_key).or_insert(0) += 1;
        if !ranked {
            loved_count += 1;
        }
        rows.push(r.clone());
    }

    // Pass 2: fill remaining slots without dropping maps unnecessarily if pool is narrow.
    if rows.len() < target_limit {
        for (idx, r) in deduped.into_iter().enumerate() {
            if rows.len() >= target_limit {
                break;
            }
            if !used_indices[idx] {
                rows.push(r);
            }
        }
    }

    let osu_cache_dir = state.data_dir.join("osu_cache");
    for row in &mut rows {
        if row.meta.is_none() {
            row.meta = recover_meta_from_osu_file(
                &state.db,
                row.beatmap.beatmap_id,
                row.beatmap.beatmapset_id,
                &row.beatmap.ranked_status,
                row.metrics.rosu_sr,
                Some(&osu_cache_dir),
            );
        }
        if let Ok(Some(d)) = state.db.get_dan_estimate(row.beatmap.beatmap_id, 100) {
            let is_ln = d.family == "ln" || (row.beatmap.ln_ratio >= 0.45 && d.ln_raw_dan.is_some());
            let disp = if is_ln && d.family != "ln" {
                d.ln_display_name.as_deref().unwrap_or(&d.display_name)
            } else {
                d.display_name.as_str()
            };
            row.dan_label = Some(pp_push::pretty_dan_name(disp, is_ln));
            row.beatmap.dominant_style = dan_engine::resolve_display_style(
                &row.beatmap.dominant_style,
                row.beatmap.ln_ratio,
                Some(&d),
                false,
            );
        }
    }
    Ok(rows)
}

#[tauri::command]
async fn get_dan_browser_recommendations(
    state: State<'_, AppState>,
    family: String,
    target_dan: f64,
    wide_range: Option<bool>,
    skill_tile: Option<String>,
    rate_filter: Option<i32>,
    only_new_unplayed: Option<bool>,
    analyze_budget: Option<usize>,
    limit: Option<usize>,
) -> Result<DanBrowserResult, String> {
    let db_clone = Arc::clone(&state.db);
    let osu_cache_dir = state.data_dir.join("osu_cache");
    tokio::task::spawn_blocking(move || {
        query_dan_browser(
            &db_clone,
            Some(&osu_cache_dir),
            &family,
            target_dan,
            wide_range.unwrap_or(false),
            skill_tile.as_deref(),
            rate_filter,
            only_new_unplayed.unwrap_or(false),
            analyze_budget.unwrap_or(40),
            limit.unwrap_or(60),
        )
    })
    .await
    .map_err(|e| format!("Błąd wyszukiwania map Dan: {e}"))?
}

#[tauri::command]
async fn get_warmup_plan(
    state: State<'_, AppState>,
    target_style: Option<String>,
) -> Result<WarmupPlan, String> {
    let comfort = state
        .db
        .get_player_snapshot()
        .ok()
        .flatten()
        .map(|p| p.comfort_sr)
        .filter(|&c| c > 0.0)
        .unwrap_or(4.5);
    let osu_cache_dir = state.data_dir.join("osu_cache");
    let _ = lazy_fetch_missing_osu_for_candidates(
        &state.db,
        &state.api,
        &osu_cache_dir,
        (comfort * 0.75).max(1.0),
        comfort * 1.05,
        4,
    )
    .await;
    let now_utc = chrono::Utc::now().timestamp();
    let (mut plan, _) = get_or_create_warmup_session(&state.db, target_style.as_deref(), now_utc)?;
    for s in &mut plan.stages {
        if s.meta.is_none() {
            let st = state
                .db
                .get_beatmap(s.beatmap_id)
                .ok()
                .flatten()
                .map(|b| b.ranked_status)
                .unwrap_or_default();
            let _ = &osu_cache_dir;
            s.meta = recover_meta_with_online_fallback(
                &state,
                s.beatmap_id,
                s.beatmapset_id,
                &st,
                s.rosu_sr,
            )
            .await;
        }
    }
    Ok(plan)
}

#[tauri::command]
async fn get_warmup_state(state: State<'_, AppState>) -> Result<DailyWarmupState, String> {
    let now_utc = chrono::Utc::now().timestamp();
    get_or_create_warmup_session(&state.db, None, now_utc).map(|(_, st)| st)
}

#[tauri::command]
async fn reset_warmup(
    state: State<'_, AppState>,
    target_style: Option<String>,
) -> Result<WarmupSessionResponse, String> {
    let now_utc = chrono::Utc::now().timestamp();
    let (mut plan, progress) = reset_warmup_session(&state.db, target_style.as_deref(), now_utc)?;
    let osu_cache_dir = state.data_dir.join("osu_cache");
    for s in &mut plan.stages {
        if s.meta.is_none() {
            let st = state
                .db
                .get_beatmap(s.beatmap_id)
                .ok()
                .flatten()
                .map(|b| b.ranked_status)
                .unwrap_or_default();
            let _ = &osu_cache_dir;
            s.meta = recover_meta_with_online_fallback(
                &state,
                s.beatmap_id,
                s.beatmapset_id,
                &st,
                s.rosu_sr,
            )
            .await;
        }
    }
    Ok(WarmupSessionResponse { plan, progress })
}

async fn recover_meta_with_online_fallback(
    state: &AppState,
    beatmap_id: i64,
    beatmapset_id: i64,
    ranked_status: &str,
    rosu_sr: f64,
) -> Option<db::BeatmapCacheMeta> {
    let osu_cache_dir = state.data_dir.join("osu_cache");
    if let Some(m) = recover_meta_from_osu_file(
        &state.db,
        beatmap_id,
        beatmapset_id,
        ranked_status,
        rosu_sr,
        Some(&osu_cache_dir),
    ) {
        return Some(m);
    }
    if beatmap_id <= 0 {
        return None;
    }
    let bytes = state.api.fetch_osu_file_bytes(beatmap_id).await.ok()?;
    if !osu_api::is_valid_osu_file_bytes(&bytes) {
        return None;
    }
    let _ = std::fs::create_dir_all(&osu_cache_dir);
    let dest = osu_cache_dir.join(format!("{beatmap_id}.osu"));
    std::fs::write(&dest, &bytes).ok()?;
    recover_meta_from_osu_file(
        &state.db,
        beatmap_id,
        beatmapset_id,
        ranked_status,
        rosu_sr,
        Some(&osu_cache_dir),
    )
}

async fn hydrate_lucky_meta(state: &AppState, payload: &mut LuckyStatePayload) {
    if payload.meta.is_none() {
        if let Some(ref bm) = payload.beatmap {
            let sr = payload.metrics.as_ref().map(|m| m.rosu_sr).unwrap_or(0.0);
            payload.meta = recover_meta_with_online_fallback(
                state,
                bm.beatmap_id,
                bm.beatmapset_id,
                &bm.ranked_status,
                sr,
            )
            .await;
        }
    }
}

#[tauri::command]
async fn get_practice_plan(state: State<'_, AppState>, focus_skill: Option<String>, force_new: Option<bool>) -> Result<practice_plan::PracticePlan, String> {
    practice_plan::get_or_build_practice_plan(&state, focus_skill, force_new.unwrap_or(false))
}
#[tauri::command]
async fn toggle_practice_done(state: State<'_, AppState>, beatmap_id: i64) -> Result<practice_plan::PracticePlan, String> {
    practice_plan::toggle_practice_done(&state, beatmap_id)
}
#[tauri::command]
async fn get_progress_report(state: State<'_, AppState>) -> Result<insights::ProgressReport, String> {
    insights::get_progress_report(&state.db)
}

#[tauri::command]
async fn get_map_attempt_history(
    state: State<'_, AppState>,
    beatmap_id: i64,
) -> Result<insights::MapAttemptHistory, String> {
    insights::get_map_attempt_history(&state.db, beatmap_id)
}

#[tauri::command]
async fn sync_weekly_new_maps(
    state: State<'_, AppState>,
    days: Option<i64>,
    force: Option<bool>,
) -> Result<insights::WeeklyNewResponse, String> {
    insights::sync_weekly_new_maps(&state, days.unwrap_or(7), force.unwrap_or(false)).await
}

#[tauri::command]
async fn get_played_beatmap_ids(state: State<'_, AppState>) -> Result<Vec<i64>, String> {
    let best = state
        .db
        .get_best_acc_at_or_above_100()
        .map_err(|e| format!("Blad odczytu player_scores: {e}"))?;
    Ok(best.into_keys().collect())
}

#[tauri::command]
async fn get_best_acc_by_beatmap(
    state: State<'_, AppState>,
) -> Result<std::collections::HashMap<String, f64>, String> {
    let best = state
        .db
        .get_best_acc_at_or_above_100()
        .map_err(|e| format!("Blad odczytu best_acc: {e}"))?;
    Ok(best.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}

#[tauri::command]
async fn get_rate_acc_by_beatmap(
    state: State<'_, AppState>,
) -> Result<std::collections::HashMap<String, Vec<RateAccEntry>>, String> {
    Ok(build_rate_acc_map(&state.db))
}

#[tauri::command]
async fn reroll_practice_map(
    state: State<'_, AppState>,
    session_num: usize,
    beatmap_id: i64,
) -> Result<practice_plan::PracticePlan, String> {
    practice_plan::reroll_practice_map(&state, session_num, beatmap_id)
}
#[derive(Debug, Clone, Serialize)]
pub struct MapDetailsBeatmapInfo {
    pub beatmap_id: i64,
    pub beatmapset_id: i64,
    pub ranked_status: String,
    pub total_notes: i64,
    pub ln_count: i64,
    pub ln_ratio: f64,
    pub drain_sec: f64,
    pub bpm_mode: f64,
    pub bpm_max: f64,
    pub sv_change_count: i64,
    pub sv_multiplier_std: f64,
    pub has_bpm_gimmick: bool,
    pub is_stamina_trap: bool,
    pub dominant_style: String,
    pub style_tags: Vec<String>,
    pub in_lazer_library: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct MapDetailsDanRate {
    pub rate_pct: i32,
    pub family: String,
    pub display_name: String,
    pub raw_dan: f64,
    pub confidence: f64,
    pub rice_raw_dan: Option<f64>,
    pub rice_display_name: Option<String>,
    pub ln_raw_dan: Option<f64>,
    pub ln_display_name: Option<String>,
    pub is_hybrid: bool,
    pub primary_tile: String,
    pub tiles: Vec<String>,
    pub msd_entries: Vec<(String, f64)>,
    pub ln_ratio: f64,
    pub resolved_style: String,
    pub style_mix: Vec<dan_engine::StyleMixEntry>,
}

#[derive(Debug, Clone, Serialize)]
pub struct MapDetailsPayload {
    pub beatmap_id: i64,
    pub selected_rate_pct: i32,
    pub available_rates: Vec<i32>,
    pub resolved_style: String,
    pub style_mix: Vec<dan_engine::StyleMixEntry>,
    pub beatmap: Option<MapDetailsBeatmapInfo>,
    pub cache: Option<db::MapDetailsCacheInfo>,
    pub rate_metrics: Vec<db::BeatmapRateMetricsRecord>,
    pub dan_estimates: Vec<MapDetailsDanRate>,
    pub player_scores: Vec<db::PlayerScoreRecord>,
    pub diffs: Vec<db::SiblingDiffSummary>,
}

#[tauri::command]
async fn get_style_mix_batch(
    state: State<'_, AppState>,
    beatmap_ids: Vec<i64>,
    rate_pcts: Option<Vec<i32>>,
) -> Result<std::collections::HashMap<String, Vec<dan_engine::StyleMixEntry>>, String> {
    if let Some(rates) = rate_pcts.filter(|rs| rs.len() == beatmap_ids.len()) {
        let pairs: Vec<(i64, i32)> = beatmap_ids.into_iter().zip(rates).collect();
        let inputs = state
            .db
            .get_style_mix_inputs_batch_for_rates(&pairs)
            .map_err(|e| e.to_string())?;
        let mut out = std::collections::HashMap::with_capacity(inputs.len());
        for ((id, rate), (msd_json, cache_scores, ln_ratio)) in inputs {
            let mix = dan_engine::compute_style_mix(msd_json.as_deref(), cache_scores, ln_ratio, 4);
            if !mix.is_empty() {
                out.insert(format!("{id}@{rate}"), mix);
            }
        }
        return Ok(out);
    }
    let inputs = state
        .db
        .get_style_mix_inputs_batch(&beatmap_ids)
        .map_err(|e| e.to_string())?;
    let mut out = std::collections::HashMap::with_capacity(inputs.len());
    for (id, (msd_json, cache_scores, ln_ratio)) in inputs {
        let mix = dan_engine::compute_style_mix(msd_json.as_deref(), cache_scores, ln_ratio, 4);
        if !mix.is_empty() {
            out.insert(id.to_string(), mix);
        }
    }
    Ok(out)
}

#[tauri::command]
async fn get_map_details(
    state: State<'_, AppState>,
    beatmap_id: i64,
    rate_pct: Option<i32>,
) -> Result<MapDetailsPayload, String> {
    let bm_opt = state.db.get_beatmap(beatmap_id).map_err(|e| e.to_string())?;
    let cache = state
        .db
        .get_beatmap_analysis_for_details(beatmap_id)
        .map_err(|e| e.to_string())?;
    let rate_metrics = state
        .db
        .list_rate_metrics_for_beatmap(beatmap_id)
        .map_err(|e| e.to_string())?;
    let mut raw_dans = state
        .db
        .list_dan_estimates_for_beatmap(beatmap_id)
        .map_err(|e| e.to_string())?;
    let player_scores = state
        .db
        .list_player_scores_for_beatmap(beatmap_id)
        .map_err(|e| e.to_string())?;

    // If the requested rate is missing from dan_estimates_cache and the local .osu file exists,
    // compute real Dan/MSD on-demand and persist it to cache.
    let req_rate_hint = rate_pct.unwrap_or(100);
    let mut candidate_dan_rates = vec![req_rate_hint];
    for m in &rate_metrics {
        if m.rate_pct == req_rate_hint || m.rate_pct == 100 {
            if !candidate_dan_rates.contains(&m.rate_pct) {
                candidate_dan_rates.push(m.rate_pct);
            }
        }
    }
    let osu_path_str = bm_opt
        .as_ref()
        .map(|b| b.osu_file_path.as_str())
        .unwrap_or("");
    let osu_cache_dir = state.data_dir.join("osu_cache");
    let mut dan_cache_map = std::collections::HashMap::new();
    for d in &raw_dans {
        dan_cache_map.insert((d.beatmap_id, d.rate_pct), d.clone());
    }
    let mut computed_any = false;
    let mut budget = 2usize;
    for r in candidate_dan_rates {
        if r <= 0 || dan_cache_map.contains_key(&(beatmap_id, r)) {
            continue;
        }
        if dan_engine::get_or_compute_dan(
            &state.db,
            beatmap_id,
            osu_path_str,
            Some(&osu_cache_dir),
            r,
            None,
            &mut dan_cache_map,
            &mut budget,
        )
        .is_some()
        {
            computed_any = true;
        }
    }
    if computed_any {
        if let Ok(reloaded) = state.db.list_dan_estimates_for_beatmap(beatmap_id) {
            raw_dans = reloaded;
        }
    }

    let cache_scores = cache.as_ref().map(|c| {
        (
            c.chordjack_score,
            c.speedjack_score,
            c.stream_score,
            c.tech_score,
            c.ln_percent,
        )
    });
    let base_bm_style = bm_opt
        .as_ref()
        .map(|b| b.dominant_style.as_str())
        .or_else(|| cache.as_ref().map(|c| c.style_label.as_str()))
        .unwrap_or("stream");
    let base_ln_ratio = bm_opt
        .as_ref()
        .map(|b| b.ln_ratio)
        .or_else(|| cache.as_ref().map(|c| c.ln_percent / 100.0))
        .unwrap_or(0.0);

    let dan_estimates: Vec<MapDetailsDanRate> = raw_dans
        .iter()
        .map(|d| {
            let tiles: Vec<String> = serde_json::from_str(&d.tiles_json).unwrap_or_default();
            let msd_entries = dan_engine::parse_msd_entries(&d.msd_json);
            let resolved_style = dan_engine::resolve_display_style(
                base_bm_style,
                d.ln_ratio.max(base_ln_ratio),
                Some(d),
                false,
            );
            let style_mix = dan_engine::compute_style_mix(
                Some(&d.msd_json),
                cache_scores,
                d.ln_ratio.max(base_ln_ratio),
                4,
            );
            MapDetailsDanRate {
                rate_pct: d.rate_pct,
                family: d.family.clone(),
                display_name: d.display_name.clone(),
                raw_dan: d.raw_dan,
                confidence: d.confidence,
                rice_raw_dan: d.rice_raw_dan,
                rice_display_name: d.rice_display_name.clone(),
                ln_raw_dan: d.ln_raw_dan,
                ln_display_name: d.ln_display_name.clone(),
                is_hybrid: d.is_hybrid,
                primary_tile: d.primary_tile.clone(),
                tiles,
                msd_entries,
                ln_ratio: d.ln_ratio,
                resolved_style,
                style_mix,
            }
        })
        .collect();

    let mut rates_set = std::collections::BTreeSet::new();
    for m in &rate_metrics {
        rates_set.insert(m.rate_pct);
    }
    for d in &dan_estimates {
        rates_set.insert(d.rate_pct);
    }
    if rates_set.is_empty() {
        rates_set.insert(rate_pct.unwrap_or(100));
    }
    let available_rates: Vec<i32> = rates_set.into_iter().collect();
    let req_rate = rate_pct.unwrap_or(100);
    let selected_rate_pct = if available_rates.contains(&req_rate) {
        req_rate
    } else if available_rates.contains(&100) {
        100
    } else {
        available_rates
            .iter()
            .copied()
            .min_by_key(|r| (r - req_rate).abs())
            .unwrap_or(100)
    };

    let selected_dan = raw_dans
        .iter()
        .find(|d| d.rate_pct == selected_rate_pct)
        .or_else(|| raw_dans.iter().find(|d| d.rate_pct == 100));
    let resolved_style = dan_engine::resolve_display_style(
        base_bm_style,
        base_ln_ratio,
        selected_dan,
        false,
    );
    let style_mix = dan_engine::compute_style_mix(
        selected_dan.map(|d| d.msd_json.as_str()),
        cache_scores,
        base_ln_ratio,
        4,
    );

    let set_id_for_diffs = bm_opt
        .as_ref()
        .map(|b| b.beatmapset_id)
        .filter(|&id| id > 0)
        .or_else(|| cache.as_ref().map(|c| c.beatmapset_id).filter(|&id| id > 0))
        .unwrap_or(0);
    let diffs = if set_id_for_diffs > 0 {
        state
            .db
            .list_sibling_diffs_4k(set_id_for_diffs)
            .unwrap_or_default()
    } else {
        Vec::new()
    };

    let beatmap = bm_opt.map(|b| {
        let style_tags: Vec<String> = serde_json::from_str(&b.style_tags_json).unwrap_or_default();
        MapDetailsBeatmapInfo {
            beatmap_id: b.beatmap_id,
            beatmapset_id: b.beatmapset_id,
            ranked_status: b.ranked_status,
            total_notes: b.total_notes,
            ln_count: b.ln_count,
            ln_ratio: b.ln_ratio,
            drain_sec: b.drain_sec,
            bpm_mode: b.bpm_mode,
            bpm_max: b.bpm_max,
            sv_change_count: b.sv_change_count,
            sv_multiplier_std: b.sv_multiplier_std,
            has_bpm_gimmick: b.has_bpm_gimmick,
            is_stamina_trap: b.is_stamina_trap,
            dominant_style: b.dominant_style,
            style_tags,
            in_lazer_library: b.in_lazer_library,
        }
    });

    Ok(MapDetailsPayload {
        beatmap_id,
        selected_rate_pct,
        available_rates,
        resolved_style,
        style_mix,
        beatmap,
        cache,
        rate_metrics,
        dan_estimates,
        player_scores,
        diffs,
    })
}

#[tauri::command]
async fn get_full_session_plan(
    state: State<'_, AppState>,
    length_mode: Option<String>,
    focus_skill: Option<String>,
    force_new: Option<bool>,
    sync_succeeded: Option<bool>,
) -> Result<practice_plan::FullSessionPlan, String> {
    practice_plan::get_or_build_full_session(
        &state,
        length_mode,
        focus_skill,
        force_new.unwrap_or(false),
        sync_succeeded.unwrap_or(true),
    )
}
#[tauri::command]
async fn read_full_session_plan(
    state: State<'_, AppState>,
) -> Result<Option<practice_plan::FullSessionPlan>, String> {
    practice_plan::read_full_session(&state)
}
#[tauri::command]
async fn get_dan_summary(
    state: State<'_, AppState>,
) -> Result<Option<practice_plan::DanSummary>, String> {
    practice_plan::get_dan_summary(&state)
}
#[tauri::command]
async fn toggle_full_session_done(state: State<'_, AppState>, beatmap_id: i64) -> Result<practice_plan::FullSessionPlan, String> {
    practice_plan::toggle_full_session_done(&state, beatmap_id)
}
#[tauri::command]
async fn reroll_full_session_map(state: State<'_, AppState>, beatmap_id: i64) -> Result<practice_plan::FullSessionPlan, String> {
    practice_plan::reroll_full_session_map(&state, beatmap_id)
}

#[tauri::command]
async fn get_session_and_streak_stats(
    state: State<'_, AppState>,
) -> Result<SessionAndStreakStats, String> {
    let mut scores = state
        .db
        .list_player_scores()
        .map_err(|e| format!("Blad odczytu player_scores: {e}"))?;
    scores.sort_by(|a, b| b.played_at.cmp(&a.played_at).then(b.score_id.cmp(&a.score_id)));

    let today = chrono::Local::now().date_naive();
    let today_date = today.format("%Y-%m-%d").to_string();
    let mut week_start = today;
    for _ in 0..7 {
        if let Some(prev) = week_start.pred_opt() { week_start = prev; }
    }

    let mut day_map: std::collections::HashMap<String, (usize, usize, f64)> = std::collections::HashMap::new();
    let mut active_date_set: std::collections::HashSet<chrono::NaiveDate> = std::collections::HashSet::new();

    let mut today_scores = Vec::new();
    let mut week_acc_sum = 0.0_f64;
    let mut week_acc_cnt = 0usize;

    for s in &scores {
        if s.played_at <= 0 { continue; }
        let Some(dt) = chrono::TimeZone::timestamp_opt(&chrono::Local, s.played_at, 0).single() else {
            continue;
        };
        let d = dt.date_naive();
        let key = d.format("%Y-%m-%d").to_string();
        let entry = day_map.entry(key).or_insert((0, 0, 0.0));
        entry.1 += 1;
        if s.passed {
            entry.0 += 1;
            if s.acc_305 > 0.0 {
                entry.2 += s.acc_305;
            }
            active_date_set.insert(d);
        }
        if d == today {
            today_scores.push(s);
        } else if d >= week_start && d < today && s.passed && s.acc_305 > 0.0 {
            week_acc_sum += s.acc_305;
            week_acc_cnt += 1;
        }
    }

    let today_total_plays = today_scores.len();
    let today_passed_vec: Vec<_> = today_scores.iter().filter(|s| s.passed).copied().collect();
    let today_passed_plays = today_passed_vec.len();
    let today_fails = today_total_plays.saturating_sub(today_passed_plays);

    let mut t_acc_sum = 0.0_f64;
    let mut t_acc_cnt = 0usize;
    let mut t_320 = 0_i64;
    let mut t_300 = 0_i64;
    for s in &today_passed_vec {
        if s.acc_305 > 0.0 {
            t_acc_sum += s.acc_305;
            t_acc_cnt += 1;
        }
        t_320 += s.n320;
        t_300 += s.n300;
    }
    let today_avg_acc = if t_acc_cnt > 0 { t_acc_sum / t_acc_cnt as f64 } else { 0.0 };
    let today_ma_ratio = if t_300 > 0 { t_320 as f64 / t_300 as f64 } else { 0.0 };
    let week_avg_acc = if week_acc_cnt > 0 { week_acc_sum / week_acc_cnt as f64 } else { 0.0 };
    let acc_delta_vs_week = if t_acc_cnt > 0 && week_avg_acc > 0.0 {
        today_avg_acc - week_avg_acc
    } else {
        0.0
    };

    let mut fatigue_warning = false;
    let mut fatigue_reason = String::new();
    if today_total_plays >= 5 {
        let last4_fails = today_scores.iter().take(4).filter(|s| !s.passed).count();
        if last4_fails >= 3 {
            fatigue_warning = true;
            fatigue_reason = "fails".to_string();
        } else if today_passed_vec.len() >= 3 {
            let valid_passed: Vec<f64> = today_passed_vec
                .iter()
                .filter(|s| s.acc_305 > 0.0)
                .map(|s| s.acc_305)
                .collect();
            if valid_passed.len() >= 3 {
                let recent3 = (valid_passed[0] + valid_passed[1] + valid_passed[2]) / 3.0;
                if valid_passed.len() >= 5 {
                    let earlier = &valid_passed[3..];
                    let earlier_avg = earlier.iter().sum::<f64>() / earlier.len() as f64;
                    if recent3 + 1.8 <= earlier_avg {
                        fatigue_warning = true;
                        fatigue_reason = "drop_today".to_string();
                    }
                }
                if !fatigue_warning && week_avg_acc > 0.0 && recent3 + 2.2 <= week_avg_acc {
                    fatigue_warning = true;
                    fatigue_reason = "drop_week".to_string();
                }
            }
        }
    }

    let mut active_dates: Vec<chrono::NaiveDate> = active_date_set.iter().copied().collect();
    active_dates.sort();
    let total_active_days = active_dates.len();
    let mut best_streak_days = 0usize;
    let mut run_len = 0usize;
    let mut prev_d: Option<chrono::NaiveDate> = None;
    for d in &active_dates {
        if prev_d.is_some_and(|p| p.succ_opt() == Some(*d)) {
            run_len += 1;
        } else {
            run_len = 1;
        }
        if run_len > best_streak_days {
            best_streak_days = run_len;
        }
        prev_d = Some(*d);
    }

    let mut current_streak_days = 0usize;
    let mut check_d = if active_date_set.contains(&today) {
        Some(today)
    } else {
        today.pred_opt().filter(|y| active_date_set.contains(y))
    };
    while let Some(d) = check_d {
        if active_date_set.contains(&d) {
            current_streak_days += 1;
            check_d = d.pred_opt();
        } else {
            break;
        }
    }

    let mut cursor = today;
    for _ in 0..83 {
        if let Some(prev) = cursor.pred_opt() { cursor = prev; }
    }
    let mut heatmap_days = Vec::with_capacity(84);
    for _ in 0..84 {
        let key = cursor.format("%Y-%m-%d").to_string();
        let (passed_count, total_count, acc_sum) = day_map.get(&key).copied().unwrap_or((0, 0, 0.0));
        let avg_acc = if passed_count > 0 { acc_sum / passed_count as f64 } else { 0.0 };
        heatmap_days.push(HeatmapDay {
            date: key,
            passed_count,
            total_count,
            avg_acc,
        });
        if let Some(next) = cursor.succ_opt() { cursor = next; }
    }

    Ok(SessionAndStreakStats {
        today_date,
        today_total_plays,
        today_passed_plays,
        today_fails,
        today_avg_acc,
        today_ma_ratio,
        week_avg_acc,
        acc_delta_vs_week,
        fatigue_warning,
        fatigue_reason,
        current_streak_days,
        best_streak_days,
        total_active_days,
        heatmap_days,
    })
}

#[tauri::command]
async fn poll_live_progress(
    state: State<'_, AppState>,
    force_api: Option<bool>,
) -> Result<LiveSyncSnapshot, String> {
    let now_ms = chrono::Utc::now().timestamp_millis();
    let now_utc = now_ms / 1000;
    let force = force_api.unwrap_or(false);

    if !force {
        let guard = state.live_poll_state.lock().unwrap();
        if guard.last_api_fetch_ms > 0 && now_ms - guard.last_api_fetch_ms < 4_000 {
            return Ok(LiveSyncSnapshot {
                changed: false,
                throttled: true,
                new_scores_count: 0,
                completed_beatmap_ids: Vec::new(),
                best_acc_by_beatmap: std::collections::HashMap::new(),
                rate_acc_by_beatmap: std::collections::HashMap::new(),
                warmup_progress: None,
                lucky_status: None,
                lucky_attempts_used: None,
                api_ok: false,
            });
        }
    }
    {
        let mut guard = state.live_poll_state.lock().unwrap();
        guard.last_api_fetch_ms = now_ms;
    }

    let user_id_opt = state
        .db
        .get_config()
        .ok()
        .flatten()
        .and_then(|c| c.user_id)
        .filter(|&id| id > 0);
    let mut new_scores_count = 0usize;
    let mut api_ok = false;
    let mut settled_pending = false;
    let mut warmup_progress_opt: Option<DailyWarmupState> = None;

    if let Some(user_id) = user_id_opt {
        if let Ok(recent) = state.api.fetch_user_recent_scores(user_id, 100).await {
            api_ok = true;
            new_scores_count = persist_recent_scores(&state.db, &recent);
            settled_pending = practice_plan::settle_pending_fs_after_sync(&state.data_dir, &state.db);

            if let Ok((plan, mut w_state)) =
                get_or_create_warmup_session(&state.db, None, now_utc)
            {
                let prev_ids = w_state.completed_map_ids.clone();
                let prev_flags = (w_state.stage1_done, w_state.stage2_done, w_state.stage3_done);
                let prev_acc_len = w_state.card_achieved_acc.len();
                let prev_acc_sum: f64 = w_state.card_achieved_acc.values().sum();
                warmup_generator::evaluate_warmup_scores(&plan, &mut w_state, &recent);
                let w_changed = w_state.completed_map_ids != prev_ids
                    || (w_state.stage1_done, w_state.stage2_done, w_state.stage3_done) != prev_flags
                    || w_state.card_achieved_acc.len() != prev_acc_len
                    || (w_state.card_achieved_acc.values().sum::<f64>() - prev_acc_sum).abs() > 1e-6;
                if w_changed {
                    let _ = state.db.save_daily_warmup(&w_state);
                }
                warmup_progress_opt = Some(w_state);
            }

            if let Ok(Some(mut run)) = state.db.get_active_lucky_run() {
                if now_utc >= run.started_at + lucky_map::LUCKY_RUN_TTL_SEC {
                    run.status = "failed".to_string();
                    run.finished_at = Some(run.started_at + lucky_map::LUCKY_RUN_TTL_SEC);
                    let _ = state.db.update_lucky_run(&run);
                } else {
                    let outcome = lucky_map::evaluate_lucky_attempts(&mut run, &recent, now_utc);
                    if outcome.processed_count > 0 || outcome.status_changed {
                        let _ = state.db.update_lucky_run(&run);
                    }
                }
            }
        }
    }

    let best_acc_raw = state.db.get_best_acc_at_or_above_100().unwrap_or_default();
    let mut completed_ids: Vec<i64> = best_acc_raw.keys().copied().collect();
    completed_ids.sort_unstable();
    let acc_sum: f64 = best_acc_raw.values().sum();
    let best_acc_map: std::collections::HashMap<String, f64> = best_acc_raw
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    let rate_acc_map = build_rate_acc_map(&state.db);
    let rate_entries_cnt: usize = rate_acc_map.values().map(|v| v.len()).sum();

    let lucky_opt = state
        .db
        .list_lucky_runs()
        .ok()
        .and_then(|runs| runs.into_iter().last());
    let lucky_status = lucky_opt.as_ref().map(|r| r.status.clone());
    let lucky_attempts_used = lucky_opt.as_ref().map(|r| r.attempts_used);

    if warmup_progress_opt.is_none() {
        warmup_progress_opt = get_or_create_warmup_session(&state.db, None, now_utc)
            .ok()
            .map(|(_, st)| st);
    }

    let warmup_sig = warmup_progress_opt
        .as_ref()
        .map(|w| {
            let mut ids = w.completed_map_ids.clone();
            ids.sort_unstable();
            format!(
                "{}{}{}:{:?}",
                w.stage1_done as u8, w.stage2_done as u8, w.stage3_done as u8, ids
            )
        })
        .unwrap_or_default();
    let latest_score_id = state
        .db
        .list_player_scores()
        .ok()
        .and_then(|v| v.first().map(|s| s.score_id))
        .unwrap_or(0);
    let sig = format!(
        "{}|{}|{}|{:.3}|{}|{:?}|{:?}",
        latest_score_id,
        completed_ids.len(),
        rate_entries_cnt,
        acc_sum,
        warmup_sig,
        lucky_status,
        lucky_attempts_used
    );

    let changed = {
        let mut guard = state.live_poll_state.lock().unwrap();
        let is_changed = new_scores_count > 0 || settled_pending || guard.last_signature != sig;
        guard.last_signature = sig;
        is_changed
    };

    Ok(LiveSyncSnapshot {
        changed,
        throttled: false,
        new_scores_count,
        completed_beatmap_ids: completed_ids,
        best_acc_by_beatmap: best_acc_map,
        rate_acc_by_beatmap: rate_acc_map,
        warmup_progress: warmup_progress_opt,
        lucky_status,
        lucky_attempts_used,
        api_ok,
    })
}

#[tauri::command]
async fn find_similar_maps(
    state: State<'_, AppState>,
    beatmap_id: i64,
    limit: Option<usize>,
) -> Result<Vec<insights::SimilarMapItem>, String> {
    insights::find_similar_maps(&state.db, beatmap_id, limit.unwrap_or(12))
}

#[tauri::command]
async fn get_lucky_map_state(state: State<'_, AppState>) -> Result<LuckyStatePayload, String> {
    let mut payload = get_lucky_state(&state.db)?;
    hydrate_lucky_meta(&state, &mut payload).await;
    Ok(payload)
}

#[tauri::command]
async fn draw_lucky_map(
    state: State<'_, AppState>,
    source_mode: String,
    chaos_mode: Option<bool>,
    include_loved: Option<bool>,
) -> Result<LuckyStatePayload, String> {
    let osu_cache_dir = state.data_dir.join("osu_cache");
    let lucky_cache_dir = state.data_dir.join("lucky_cache");
    let mut payload = draw_or_fetch_lucky_new(
        &state.db,
        &state.api,
        &osu_cache_dir,
        &lucky_cache_dir,
        &source_mode,
        chaos_mode.unwrap_or(false),
        include_loved.unwrap_or(true),
    )
    .await?;
    hydrate_lucky_meta(&state, &mut payload).await;
    Ok(payload)
}

#[tauri::command]
async fn abandon_lucky_run(state: State<'_, AppState>) -> Result<LuckyStatePayload, String> {
    let now_utc = chrono::Utc::now().timestamp();
    let mut payload = lucky_map::abandon_lucky_run(&state.db, now_utc)?;
    hydrate_lucky_meta(&state, &mut payload).await;
    Ok(payload)
}

#[tauri::command]
async fn check_lucky_run(state: State<'_, AppState>) -> Result<LuckyStatePayload, String> {
    let profile = get_or_load_profile(&state).await?;
    let mut payload = check_lucky_run_live(&state.db, &state.api, profile.user_id).await?;
    hydrate_lucky_meta(&state, &mut payload).await;
    Ok(payload)
}

#[tauri::command]
async fn manual_lucky_attempt(
    state: State<'_, AppState>,
    passed: bool,
    acc_305: f64,
) -> Result<LuckyStatePayload, String> {
    let now_utc = chrono::Utc::now().timestamp();
    let mut payload = lucky_map::manual_lucky_attempt(&state.db, passed, acc_305, now_utc)?;
    hydrate_lucky_meta(&state, &mut payload).await;
    Ok(payload)
}

#[tauri::command]
async fn get_skill_profiles(state: State<'_, AppState>) -> Result<Vec<SkillProfileRecord>, String> {
    state
        .db
        .list_skill_profiles()
        .map_err(|e| format!("Błąd odczytu skill_profile: {e}"))
}

#[tauri::command]
async fn sync_lazer_library(state: State<'_, AppState>) -> Result<LazerScanSummary, String> {
    let lazer_dir = resolve_lazer_path(&state.db).ok_or_else(|| {
        "Nie wykryto katalogu osu!lazer (%APPDATA%\\osu). Ustaw ścieżkę w Ustawieniach.".to_string()
    })?;
    state.scan_cancel.store(false, Ordering::SeqCst);
    {
        let mut p = state.scan_progress.lock().unwrap();
        p.is_running = true;
        p.phase = "lazer_library".to_string();
        p.message = format!("Skanowanie biblioteki {}...", lazer_dir.display());
        p.last_error = None;
        p.is_rate_limited = false;
    }

    let db_clone = Arc::clone(&state.db);
    let progress_clone = Arc::clone(&state.scan_progress);
    let cancel_clone = Arc::clone(&state.scan_cancel);
    let res = tokio::task::spawn_blocking(move || {
        let out = scan_lazer_library_cancellable(&db_clone, &lazer_dir, Some(&progress_clone), Some(&cancel_clone));
        if out.is_ok() {
            let _ = recompute_skill_profiles(&db_clone, chrono::Utc::now().timestamp());
        }
        out
    })
    .await
    .map_err(|e| format!("Błąd wątku skanera osu!lazer: {e}"))?;

    {
        let mut p = state.scan_progress.lock().unwrap();
        p.is_running = false;
        match &res {
            Ok(sum) => {
                p.message = format!(
                    "Biblioteka osu!lazer zindeksowana ({} nowych, {} z cache).",
                    sum.indexed_4k, sum.skipped_cached
                );
            }
            Err(e) => {
                p.last_error = Some(e.clone());
                p.message = e.clone();
            }
        }
    }
    res
}

#[tauri::command]
async fn sync_missing_top100(state: State<'_, AppState>) -> Result<usize, String> {
    let profile = get_or_load_profile(&state).await?;
    let (best_scores, _) = sync_player_scores(&state.db, &state.api, profile.user_id).await?;
    let osu_cache_dir = state.data_dir.join("osu_cache");
    state.scan_cancel.store(false, Ordering::SeqCst);
    {
        let mut p = state.scan_progress.lock().unwrap();
        p.is_running = true;
        p.phase = "top100".to_string();
        p.last_error = None;
        p.is_rate_limited = false;
    }
    let res = sync_missing_top100_and_refresh_skills(
        &state.db,
        &state.api,
        &osu_cache_dir,
        &best_scores,
        Some(&state.scan_progress),
        Some(&state.scan_cancel),
    )
    .await;
    {
        let mut p = state.scan_progress.lock().unwrap();
        p.is_running = false;
        if let Err(ref e) = res {
            p.is_rate_limited = e.contains("429");
            p.last_error = Some(e.clone());
        }
    }
    res
}

#[tauri::command]
async fn scan_pp_farm_shards(
    state: State<'_, AppState>,
    deep: Option<bool>,
    max_ln_percent: Option<f64>,
    include_stamina_traps: Option<bool>,
) -> Result<usize, String> {
    {
        let guard = state.scan_progress.lock().unwrap();
        if guard.is_running {
            return Ok(0);
        }
    }
    let osu_cache_dir = state.data_dir.join("osu_cache");
    run_pp_farm_shard_scan(
        &state.db,
        &state.api,
        &osu_cache_dir,
        deep.unwrap_or(false),
        max_ln_percent,
        include_stamina_traps.unwrap_or(false),
        &state.scan_progress,
        &state.scan_cancel,
    )
    .await
}

#[tauri::command]
async fn cancel_scan(state: State<'_, AppState>) -> Result<(), String> {
    state.scan_cancel.store(true, Ordering::SeqCst);
    let mut guard = state.scan_progress.lock().unwrap();
    if guard.is_running {
        guard.message = "Zatrzymywanie skanu...".to_string();
    }
    Ok(())
}

#[tauri::command]
async fn refresh_recent_scores(state: State<'_, AppState>) -> Result<usize, String> {
    let user_id = match state.db.get_config().ok().flatten().and_then(|c| c.user_id) {
        Some(uid) if uid > 0 => uid,
        _ => get_or_load_profile(&state).await?.user_id,
    };
    sync_recent_scores_only(&state.db, &state.api, user_id).await
}

#[tauri::command]
async fn run_silent_auto_sync(state: State<'_, AppState>) -> Result<usize, String> {
    let osu_cache_dir = state.data_dir.join("osu_cache");
    run_silent_auto_sync_impl(&state.db, &state.api, &osu_cache_dir).await
}

struct AtomicFlagResetGuard(Arc<AtomicBool>);
impl Drop for AtomicFlagResetGuard {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

#[tauri::command]
async fn set_auto_scan_lazer(
    state: State<'_, AppState>,
    enabled: bool,
) -> Result<bool, String> {
    state
        .db
        .set_auto_scan_lazer(enabled)
        .map_err(|e| format!("Nie udało się zapisać ustawienia auto-skanu: {e}"))?;
    Ok(enabled)
}

#[tauri::command]
async fn run_silent_lazer_scan(
    state: State<'_, AppState>,
) -> Result<Option<LazerScanSummary>, String> {
    if !state.db.get_auto_scan_lazer() {
        return Ok(None);
    }
    let Some(lazer_dir) = resolve_lazer_path(&state.db) else {
        return Ok(None);
    };
    if !lazer_dir.join("files").is_dir() {
        return Ok(None);
    }
    if state.scan_progress.lock().unwrap().is_running {
        return Ok(None);
    }
    if state
        .lazer_auto_scan_running
        .compare_exchange(false, true, Ordering::SeqCst, Ordering::SeqCst)
        .is_err()
    {
        return Ok(None);
    }

    let db_clone = Arc::clone(&state.db);
    let cancel_clone = Arc::clone(&state.scan_cancel);
    let flag_clone = Arc::clone(&state.lazer_auto_scan_running);
    let res = tokio::task::spawn_blocking(move || {
        let _guard = AtomicFlagResetGuard(flag_clone);
        let out = scan_lazer_library_cancellable(&db_clone, &lazer_dir, None, Some(&cancel_clone));
        if let Ok(ref sum) = out {
            if sum.indexed_4k > 0 {
                let _ = recompute_skill_profiles(&db_clone, chrono::Utc::now().timestamp());
            }
        }
        out
    })
    .await
    .map_err(|e| format!("Błąd wątku auto-skanera osu!lazer: {e}"))?;

    match res {
        Ok(sum) => Ok(Some(sum)),
        Err(_) => Ok(None),
    }
}

#[tauri::command]
async fn dismiss_beatmap(state: State<'_, AppState>, beatmap_id: i64) -> Result<(), String> {
    state
        .db
        .dismiss_beatmap_by_id(beatmap_id, "manual_skip")
        .map_err(|e| format!("Nie udało się ukryć mapy: {e}"))
}

#[tauri::command]
async fn clear_dismissed_beatmaps(state: State<'_, AppState>) -> Result<usize, String> {
    state
        .db
        .clear_all_dismissed()
        .map_err(|e| format!("Błąd czyszczenia ukrytych map: {e}"))
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct HiddenMapItem {
    pub beatmap_id: i64,
    pub beatmapset_id: i64,
    pub title: String,
    pub artist: String,
    pub version: String,
    pub star_rating: f64,
    pub bpm: f64,
    pub style_label: String,
    pub reason: String,
    pub created_at: i64,
}

#[tauri::command]
async fn list_hidden_maps(state: State<'_, AppState>) -> Result<Vec<HiddenMapItem>, String> {
    let entries = state
        .db
        .list_dismissed_entries()
        .map_err(|e| format!("B\u{0142}\u{0105}d odczytu ukrytych map: {e}"))?;
    let mut meta_by_id: std::collections::HashMap<i64, crate::db::CachedMapAnalysis> =
        std::collections::HashMap::new();
    if let Ok(all_meta) = state.db.list_all_cached_meta() {
        for m in all_meta {
            meta_by_id.insert(m.beatmap_id, m);
        }
    }
    let mut style_by_id: std::collections::HashMap<i64, String> = std::collections::HashMap::new();
    if let Ok(bms) = state.db.list_beatmaps() {
        for bm in bms {
            if !bm.dominant_style.is_empty() {
                style_by_id.insert(bm.beatmap_id, bm.dominant_style);
            }
        }
    }
    Ok(entries
        .into_iter()
        .map(|(beatmap_id, entry_set_id, reason, created_at)| {
            let meta = meta_by_id.get(&beatmap_id);
            let style_label = style_by_id
                .get(&beatmap_id)
                .cloned()
                .or_else(|| meta.map(|m| m.style_label.clone()))
                .unwrap_or_default();
            let beatmapset_id = if entry_set_id > 0 {
                entry_set_id
            } else {
                meta.map(|m| m.beatmapset_id).unwrap_or(0)
            };
            HiddenMapItem {
                beatmap_id,
                beatmapset_id,
                title: meta
                    .map(|m| m.title.clone())
                    .filter(|s| !s.trim().is_empty())
                    .unwrap_or_else(|| format!("Beatmap #{beatmap_id}")),
                artist: meta.map(|m| m.artist.clone()).unwrap_or_default(),
                version: meta.map(|m| m.version.clone()).unwrap_or_default(),
                star_rating: meta.map(|m| m.star_rating).unwrap_or(0.0),
                bpm: meta.map(|m| m.bpm).unwrap_or(0.0),
                style_label,
                reason,
                created_at,
            }
        })
        .collect())
}

#[tauri::command]
async fn restore_dismissed_beatmap(
    state: State<'_, AppState>,
    beatmap_id: i64,
) -> Result<i64, String> {
    state
        .db
        .restore_dismissed_beatmap(beatmap_id)
        .map_err(|e| format!("B\u{0142}\u{0105}d przywracania mapy: {e}"))?;
    state
        .db
        .get_dismissed_count()
        .map_err(|e| format!("B\u{0142}\u{0105}d odczytu liczby ukrytych map: {e}"))
}

#[tauri::command]
async fn sync_peer_recommendations(
    state: State<'_, AppState>,
    force: Option<bool>,
) -> Result<PeerSyncSummary, String> {
    state.scan_cancel.store(false, Ordering::SeqCst);
    let osu_cache_dir = state.data_dir.join("osu_cache");
    let res = sync_peer_recommendations_impl(
        &state.db,
        &state.api,
        &osu_cache_dir,
        force,
        Some(&state.scan_progress),
        Some(&state.scan_cancel),
    )
    .await;
    if let Err(ref e) = res {
        let mut p = state.scan_progress.lock().unwrap();
        p.is_running = false;
        p.is_rate_limited = e.contains("429");
        p.last_error = Some(e.clone());
    }
    res
}

#[tauri::command]
async fn build_and_export_seed_pack(
    state: State<'_, AppState>,
    fetch_missing: Option<bool>,
) -> Result<SeedPackExportSummary, String> {
    let osu_cache_dir = state.data_dir.join("osu_cache");
    let output_path = if PathBuf::from("src-tauri").is_dir() {
        PathBuf::from("src-tauri").join("assets").join("seed_4k.json.gz")
    } else if PathBuf::from("assets").is_dir() || PathBuf::from("Cargo.toml").is_file() {
        PathBuf::from("assets").join("seed_4k.json.gz")
    } else {
        state.data_dir.join("seed_4k.json.gz")
    };
    build_and_export_seed_pack_impl(
        &state.db,
        &state.api,
        &osu_cache_dir,
        fetch_missing.unwrap_or(true),
        &output_path,
    )
    .await
}

#[tauri::command]
async fn get_scan_progress(state: State<'_, AppState>) -> Result<ScanProgress, String> {
    let guard = state.scan_progress.lock().unwrap();
    Ok(guard.clone())
}

#[tauri::command]
async fn search_and_fetch_maps(
    state: State<'_, AppState>,
    query: String,
    force_online: Option<bool>,
    limit: Option<usize>,
) -> Result<search_engine::SearchMapsResponse, String> {
    let osu_cache_dir = state.data_dir.join("osu_cache");
    search_engine::search_and_fetch_maps(
        &state.db,
        &state.api,
        &osu_cache_dir,
        &query,
        force_online.unwrap_or(false),
        limit.unwrap_or(30),
    )
    .await
}

#[tauri::command]
fn get_third_party_notices() -> String {
    include_str!("THIRD_PARTY_NOTICES.txt").to_string()
}

#[tauri::command]
async fn check_app_update(app: AppHandle) -> Result<updater::UpdateInfo, String> {
    let cur = app.package_info().version.to_string();
    updater::check_for_update(&cur).await
}

#[tauri::command]
async fn download_app_update(app: AppHandle, url: String, version: String) -> Result<String, String> {
    let (dest, is_custom) = updater::download_and_launch_installer(&url, &version).await?;
    if is_custom {
        let app_handle = app.clone();
        tokio::spawn(async move {
            tokio::time::sleep(std::time::Duration::from_millis(350)).await;
            app_handle.exit(0);
        });
    }
    Ok(dest)
}

async fn get_or_load_profile(state: &State<'_, AppState>) -> Result<PlayerProfile, String> {
    if let Ok(Some(p)) = state.db.get_player_snapshot() {
        return Ok(p);
    }
    let cfg = state
        .db
        .get_config()
        .map_err(|e| format!("Błąd bazy danych: {e}"))?
        .ok_or_else(|| "Najpierw skonfiguruj konto osu!.".to_string())?;
    build_or_refresh_profile(&state.db, &state.api, &cfg.username).await
}

#[cfg_attr(mobile, tauri::mobile_entry_point)]
pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_opener::init())
        .setup(|app| {
            updater::cleanup_stale_temp_installers();
            let data_dir = app
                .path()
                .app_local_data_dir()
                .expect("Failed to resolve local app data directory");
            let _ = std::fs::create_dir_all(data_dir.join("osu_cache"));
            let _ = std::fs::create_dir_all(data_dir.join("osz_cache"));
            let _ = std::fs::create_dir_all(data_dir.join("lucky_cache"));
            let db_path = data_dir.join("taktix_4k_mania.db");
            let db = Arc::new(Database::open(&db_path).expect("Failed to initialize SQLite database"));
            let _ = db.import_embedded_seed_pack_if_needed();
            let _ = catalog::auto_import_local_catalog_if_present(&db, &data_dir);
            {
                let db_cat = Arc::clone(&db);
                let dir_cat = data_dir.clone();
                let handle_cat = app.handle().clone();
                tauri::async_runtime::spawn(async move {
                    if let Some(inserted) = updater::sync_remote_catalog_if_newer(&db_cat, &dir_cat).await {
                        if inserted > 0 {
                            use tauri::Emitter;
                            let _ = handle_cat.emit("catalog-synced", inserted);
                        }
                    }
                });
            }
            bootstrap_env_config(&db, &data_dir);
            let api = Arc::new(OsuClient::new(Arc::clone(&db)));
            let scan_progress = Arc::new(Mutex::new(ScanProgress::default()));
            let scan_cancel = Arc::new(AtomicBool::new(false));
            let lazer_auto_scan_running = Arc::new(AtomicBool::new(false));
            let live_poll_state = Arc::new(Mutex::new(LivePollState::default()));
            app.manage(AppState {
                db,
                api,
                data_dir,
                scan_progress,
                scan_cancel,
                lazer_auto_scan_running,
                live_poll_state,
            });
            Ok(())
        })
        .invoke_handler(tauri::generate_handler![
            get_initial_state,
            save_and_connect,
            connect_with_osu_browser,
            save_lazer_path,
            refresh_profile,
            refresh_recent_scores,
            get_warmup,
            check_warmup_progress,
            fetch_recommendations,
            dismiss_map,
            dismiss_beatmap,
            clear_dismissed_beatmaps,
            vote_music,
            toggle_queue,
            get_queue,
            clear_manual_dismissed,
            list_hidden_maps,
            restore_dismissed_beatmap,
            open_in_osu,
            open_beatmap_in_lazer,
            fetch_media_data_url,
            get_pp_farm_recommendations,
            get_push_recommendations,
            get_discover_cached_recommendations,
            get_dan_browser_recommendations,
            search_and_fetch_maps,
            get_third_party_notices,
            check_app_update,
            download_app_update,
            get_warmup_plan,
            get_warmup_state,
            reset_warmup,
            get_lucky_map_state,
            draw_lucky_map,
            abandon_lucky_run,
            check_lucky_run,
            manual_lucky_attempt,
            get_skill_profiles,
            sync_lazer_library,
            set_auto_scan_lazer,
            run_silent_lazer_scan,
            sync_missing_top100,
            scan_pp_farm_shards,
            run_silent_auto_sync,
            sync_peer_recommendations,
            build_and_export_seed_pack,
            cancel_scan,
            get_scan_progress,
            get_progress_report,
            get_map_attempt_history,
            sync_weekly_new_maps,
            find_similar_maps,
            get_played_beatmap_ids,
            get_best_acc_by_beatmap,
            get_rate_acc_by_beatmap,
            reroll_practice_map,
            get_full_session_plan,
            read_full_session_plan,
            get_dan_summary,
            get_style_mix_batch,
            get_map_details,
            toggle_full_session_done,
            reroll_full_session_map,
            get_session_and_streak_stats,
            poll_live_progress,
            get_practice_plan,
            toggle_practice_done,
            replay_diag::prepare_replay_queue,
            replay_diag::load_replay_payload,
            replay_diag::mark_replay_checked,
            replay_diag::save_replay_diagnostic,
            replay_diag::get_replay_diagnostics_summary,
            replay_diag::get_replay_detail,
        ])
        .run(tauri::generate_context!())
        .expect("error while running tauri application");
}
