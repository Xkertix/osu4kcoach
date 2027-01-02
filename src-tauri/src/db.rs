use crate::osu_parser::PARSER_VERSION;
use flate2::read::GzDecoder;
use rusqlite::{params, Connection, OptionalExtension, Result as SqlResult};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::io::Read;
use std::path::Path;
use std::sync::Mutex;

const EMBEDDED_SEED_4K_GZ: &[u8] = include_bytes!("../assets/seed_4k.json.gz");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SeedPackPayload {
    pub version: u32,
    pub generated_at: i64,
    pub beatmaps: Vec<BeatmapRecord>,
    pub rate_metrics: Vec<BeatmapRateMetricsRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    pub username: String,
    pub client_id: String,
    pub client_secret: String,
    pub user_id: Option<i64>,
    pub avatar_url: Option<String>,
    pub country_code: Option<String>,
    pub pp: Option<f64>,
    pub global_rank: Option<i64>,
    #[serde(default)]
    pub lazer_path: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CachedMapAnalysis {
    pub beatmap_id: i64,
    pub beatmapset_id: i64,
    pub title: String,
    pub artist: String,
    pub version: String,
    pub creator: String,
    pub status: String,
    pub star_rating: f64,
    pub bpm: f64,
    pub total_length: i64,
    pub hit_length: i64,
    pub genre_id: i64,
    pub genre_name: String,
    pub language_id: i64,
    pub language_name: String,
    pub tags: String,
    pub favourite_count: i64,
    pub play_count: i64,
    pub avg_nps: f64,
    pub peak_nps: f64,
    pub ln_percent: f64,
    pub chordjack_score: f64,
    pub speedjack_score: f64,
    pub stream_score: f64,
    pub tech_score: f64,
    pub style_label: String,
    pub density_profile: Vec<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillBars {
    pub tech: f64,
    pub stamina: f64,
    pub speed: f64,
    pub jack: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerProfile {
    pub user_id: i64,
    pub username: String,
    pub avatar_url: String,
    pub country_code: String,
    pub pp: f64,
    pub global_rank: Option<i64>,
    pub comfort_sr: f64,
    pub comfort_pp: f64,
    pub comfort_bpm: f64,
    pub top_peak_sr: f64,
    pub recent_valid_count: usize,
    pub recent_median_sr: f64,
    pub top_mid_sr: f64,
    pub skills: SkillBars,
    pub known_played_beatmap_ids: Vec<i64>,
    pub known_played_set_ids: Vec<i64>,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DailyWarmupState {
    pub date: String,
    #[serde(default)]
    pub started_at: i64,
    #[serde(default)]
    pub expires_at: i64,
    pub stage1_done: bool,
    pub stage2_done: bool,
    pub stage3_done: bool,
    pub stage1_bmid: Option<i64>,
    pub stage2_bmid: Option<i64>,
    pub stage3_bmid: Option<i64>,
    pub completed_map_ids: Vec<i64>,
    #[serde(default)]
    pub card_achieved_acc: std::collections::HashMap<i64, f64>,
    #[serde(default)]
    pub target_style: String,
    #[serde(skip)]
    pub plan_json: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TasteWeight {
    pub key: String,
    pub category: String,
    pub weight: f64,
    pub source: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BeatmapRecord {
    pub beatmap_id: i64,
    pub beatmapset_id: i64,
    pub key_count: i32,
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
    pub p50_nps: f64,
    pub p90_nps: f64,
    pub max_nps: f64,
    pub active_drain_sec: f64,
    pub active_drain_ratio: f64,
    pub max_cont_sec: f64,
    pub half_split_ratio: f64,
    pub is_stamina_trap: bool,
    pub dominant_style: String,
    pub style_tags_json: String,
    pub is_vibro_base: bool,
    pub in_lazer_library: bool,
    pub sha256_hash: String,
    pub md5_hash: String,
    pub osu_file_path: String,
    pub indexed_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BeatmapRateMetricsRecord {
    pub beatmap_id: i64,
    pub rate_pct: i32,
    pub is_ranked_rate: bool,
    pub rosu_sr: f64,
    pub rosu_pp_92: f64,
    pub rosu_pp_94: f64,
    pub rosu_pp_95: f64,
    pub rosu_pp_96: f64,
    pub rosu_pp_97: f64,
    pub rosu_pp_98: f64,
    pub rosu_pp_99: f64,
    pub is_vibro_at_rate: bool,
    pub max_combo: i64,
    pub n_objects: i64,
    pub n_hold_notes: i64,
    pub is_convert: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PlayerScoreRecord {
    pub score_id: i64,
    pub beatmap_id: i64,
    pub is_lazer: bool,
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
    pub played_at: i64,
    pub is_top100: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SkillProfileRecord {
    pub skill_name: String,
    pub comfort_level: f64,
    pub comfort_bpm: f64,
    pub median_acc_305: f64,
    pub misses_per_1k: f64,
    pub sample_count: i64,
    pub is_estimated: bool,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FailedDownloadRecord {
    pub beatmapset_id: i64,
    pub attempts: i64,
    pub last_error: String,
    pub next_retry_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LuckyRunRecord {
    pub run_id: i64,
    pub beatmap_id: i64,
    pub source_mode: String,
    pub target_acc: f64,
    pub attempts_used: i64,
    pub max_attempts: i64,
    pub status: String,
    pub best_acc_305: f64,
    pub seen_score_ids_json: String,
    pub started_at: i64,
    pub finished_at: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BeatmapCacheMeta {
    pub title: String,
    pub artist: String,
    pub version: String,
    pub creator: String,
    pub genre_name: String,
    pub language_name: String,
    pub tags: String,
    pub favourite_count: i64,
    pub play_count: i64,
    pub chordjack_score: f64,
    pub speedjack_score: f64,
    pub density_profile: Vec<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct BeatmapWithMetrics {
    pub beatmap: BeatmapRecord,
    pub metrics: BeatmapRateMetricsRecord,
    pub meta: Option<BeatmapCacheMeta>,
    #[serde(default)]
    pub peer_count: i64,
    #[serde(default)]
    pub dan_label: Option<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct PeerPopularityRecord {
    pub beatmap_id: i64,
    pub rate_pct: i32,
    pub peer_tier: String,
    pub peer_count: i64,
    pub peer_median_pp: f64,
    pub peer_median_acc: f64,
    pub updated_at: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DanEstimateRecord {
    pub beatmap_id: i64,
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
    pub tiles_json: String,
    pub msd_json: String,
    pub ln_ratio: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MapDetailsCacheInfo {
    pub beatmapset_id: i64,
    pub title: String,
    pub artist: String,
    pub version: String,
    pub creator: String,
    pub status: String,
    pub star_rating: f64,
    pub bpm: f64,
    pub total_length: i64,
    pub hit_length: i64,
    pub play_count: i64,
    pub favourite_count: i64,
    pub avg_nps: f64,
    pub peak_nps: f64,
    pub ln_percent: f64,
    pub chordjack_score: f64,
    pub speedjack_score: f64,
    pub stream_score: f64,
    pub tech_score: f64,
    pub style_label: String,
    pub density_profile: Vec<f64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SiblingDiffSummary {
    pub beatmap_id: i64,
    pub version: String,
    pub star_rating: f64,
    pub in_lazer_library: bool,
}

pub struct Database {
    pub conn: Mutex<Connection>,
}

fn ensure_columns(conn: &Connection, table: &str, columns: &[(&str, &str)]) -> SqlResult<()> {
    let mut existing: HashSet<String> = HashSet::new();
    let pragma_sql = format!("PRAGMA table_info({table})");
    let mut stmt = conn.prepare(&pragma_sql)?;
    let rows = stmt.query_map([], |row| row.get::<_, String>(1))?;
    for col in rows.flatten() {
        existing.insert(col.to_lowercase());
    }
    for (col_name, col_def) in columns {
        if !existing.contains(&col_name.to_lowercase()) {
            let alter_sql = format!("ALTER TABLE {table} ADD COLUMN {col_name} {col_def}");
            conn.execute(&alter_sql, [])?;
        }
    }
    Ok(())
}

impl Database {
    pub fn open(db_path: &Path) -> SqlResult<Self> {
        if let Some(parent) = db_path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let conn = Connection::open(db_path)?;
        Self::init_connection(conn)
    }

    pub fn open_in_memory() -> SqlResult<Self> {
        let conn = Connection::open_in_memory()?;
        Self::init_connection(conn)
    }

    pub fn init_connection(conn: Connection) -> SqlResult<Self> {
        conn.execute_batch(
            "PRAGMA journal_mode = WAL;
             PRAGMA synchronous = NORMAL;
             PRAGMA foreign_keys = ON;

             CREATE TABLE IF NOT EXISTS config (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                username TEXT NOT NULL,
                client_id TEXT NOT NULL,
                client_secret TEXT NOT NULL,
                user_id INTEGER,
                avatar_url TEXT,
                country_code TEXT,
                pp REAL,
                global_rank INTEGER,
                lazer_path TEXT,
                updated_at TEXT
             );

             CREATE TABLE IF NOT EXISTS oauth_token (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                access_token TEXT NOT NULL,
                expires_at INTEGER NOT NULL
             );

             CREATE TABLE IF NOT EXISTS beatmap_analysis_cache (
                beatmap_id INTEGER PRIMARY KEY,
                beatmapset_id INTEGER NOT NULL,
                title TEXT NOT NULL,
                artist TEXT NOT NULL,
                version TEXT NOT NULL,
                creator TEXT NOT NULL,
                status TEXT NOT NULL,
                star_rating REAL NOT NULL,
                bpm REAL NOT NULL,
                total_length INTEGER NOT NULL,
                hit_length INTEGER NOT NULL,
                genre_id INTEGER NOT NULL DEFAULT 0,
                genre_name TEXT NOT NULL DEFAULT '',
                language_id INTEGER NOT NULL DEFAULT 0,
                language_name TEXT NOT NULL DEFAULT '',
                tags TEXT NOT NULL DEFAULT '',
                favourite_count INTEGER NOT NULL DEFAULT 0,
                play_count INTEGER NOT NULL DEFAULT 0,
                avg_nps REAL NOT NULL,
                peak_nps REAL NOT NULL,
                ln_percent REAL NOT NULL,
                chordjack_score REAL NOT NULL,
                speedjack_score REAL NOT NULL DEFAULT 0.0,
                stream_score REAL NOT NULL,
                tech_score REAL NOT NULL,
                style_label TEXT NOT NULL,
                density_profile TEXT NOT NULL,
                analyzed_at INTEGER NOT NULL,
                parser_version INTEGER NOT NULL DEFAULT 1
             );
             CREATE INDEX IF NOT EXISTS idx_cache_set ON beatmap_analysis_cache(beatmapset_id);

             CREATE TABLE IF NOT EXISTS played_or_dismissed (
                beatmap_id INTEGER PRIMARY KEY,
                beatmapset_id INTEGER NOT NULL,
                reason TEXT NOT NULL,
                created_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_pod_set ON played_or_dismissed(beatmapset_id);

             CREATE TABLE IF NOT EXISTS shown_history (
                id INTEGER PRIMARY KEY AUTOINCREMENT,
                beatmap_id INTEGER NOT NULL,
                beatmapset_id INTEGER NOT NULL,
                tab TEXT NOT NULL,
                shown_at INTEGER NOT NULL
             );

             CREATE TABLE IF NOT EXISTS saved_queue (
                beatmap_id INTEGER PRIMARY KEY,
                beatmapset_id INTEGER NOT NULL,
                map_json TEXT NOT NULL,
                added_at INTEGER NOT NULL
             );

             CREATE TABLE IF NOT EXISTS daily_warmup (
                date TEXT PRIMARY KEY,
                stage1_bmid INTEGER,
                stage1_done INTEGER NOT NULL DEFAULT 0,
                stage2_bmid INTEGER,
                stage2_done INTEGER NOT NULL DEFAULT 0,
                stage3_bmid INTEGER,
                stage3_done INTEGER NOT NULL DEFAULT 0,
                completed_map_ids TEXT NOT NULL DEFAULT '[]',
                started_at INTEGER NOT NULL DEFAULT 0,
                expires_at INTEGER NOT NULL DEFAULT 0,
                target_style TEXT NOT NULL DEFAULT '',
                plan_json TEXT NOT NULL DEFAULT '',
                card_acc_json TEXT NOT NULL DEFAULT '{}'
             );

             CREATE TABLE IF NOT EXISTS music_taste_weights (
                key TEXT PRIMARY KEY,
                category TEXT NOT NULL,
                weight REAL NOT NULL DEFAULT 0.0,
                source TEXT NOT NULL,
                updated_at INTEGER NOT NULL
             );

             CREATE TABLE IF NOT EXISTS music_feedback (
                beatmapset_id INTEGER PRIMARY KEY,
                vote INTEGER NOT NULL,
                updated_at INTEGER NOT NULL
             );

             CREATE TABLE IF NOT EXISTS player_snapshot (
                id INTEGER PRIMARY KEY CHECK (id = 1),
                json_data TEXT NOT NULL,
                updated_at INTEGER NOT NULL
             );

             CREATE TABLE IF NOT EXISTS beatmaps (
                beatmap_id INTEGER PRIMARY KEY,
                beatmapset_id INTEGER NOT NULL DEFAULT 0,
                key_count INTEGER NOT NULL DEFAULT 4,
                ranked_status TEXT NOT NULL DEFAULT '',
                total_notes INTEGER NOT NULL DEFAULT 0,
                ln_count INTEGER NOT NULL DEFAULT 0,
                ln_ratio REAL NOT NULL DEFAULT 0.0,
                drain_sec REAL NOT NULL DEFAULT 0.0,
                bpm_mode REAL NOT NULL DEFAULT 120.0,
                bpm_max REAL NOT NULL DEFAULT 120.0,
                sv_change_count INTEGER NOT NULL DEFAULT 0,
                sv_multiplier_std REAL NOT NULL DEFAULT 0.0,
                has_bpm_gimmick INTEGER NOT NULL DEFAULT 0,
                p50_nps REAL NOT NULL DEFAULT 0.0,
                p90_nps REAL NOT NULL DEFAULT 0.0,
                max_nps REAL NOT NULL DEFAULT 0.0,
                active_drain_sec REAL NOT NULL DEFAULT 0.0,
                active_drain_ratio REAL NOT NULL DEFAULT 0.0,
                max_cont_sec REAL NOT NULL DEFAULT 0.0,
                half_split_ratio REAL NOT NULL DEFAULT 1.0,
                is_stamina_trap INTEGER NOT NULL DEFAULT 0,
                dominant_style TEXT NOT NULL DEFAULT 'stream',
                style_tags_json TEXT NOT NULL DEFAULT '[]',
                is_vibro_base INTEGER NOT NULL DEFAULT 0,
                in_lazer_library INTEGER NOT NULL DEFAULT 0,
                sha256_hash TEXT NOT NULL DEFAULT '',
                md5_hash TEXT NOT NULL DEFAULT '',
                osu_file_path TEXT NOT NULL DEFAULT '',
                indexed_at INTEGER NOT NULL DEFAULT 0
             );

             CREATE TABLE IF NOT EXISTS beatmap_metrics_by_rate (
                beatmap_id INTEGER NOT NULL,
                rate_pct INTEGER NOT NULL,
                is_ranked_rate INTEGER NOT NULL DEFAULT 0,
                rosu_sr REAL NOT NULL DEFAULT 0.0,
                rosu_pp_92 REAL NOT NULL DEFAULT 0.0,
                rosu_pp_94 REAL NOT NULL DEFAULT 0.0,
                rosu_pp_95 REAL NOT NULL DEFAULT 0.0,
                rosu_pp_96 REAL NOT NULL DEFAULT 0.0,
                rosu_pp_97 REAL NOT NULL DEFAULT 0.0,
                rosu_pp_98 REAL NOT NULL DEFAULT 0.0,
                rosu_pp_99 REAL NOT NULL DEFAULT 0.0,
                is_vibro_at_rate INTEGER NOT NULL DEFAULT 0,
                max_combo INTEGER NOT NULL DEFAULT 0,
                n_objects INTEGER NOT NULL DEFAULT 0,
                n_hold_notes INTEGER NOT NULL DEFAULT 0,
                is_convert INTEGER NOT NULL DEFAULT 0,
                PRIMARY KEY (beatmap_id, rate_pct)
             );

             CREATE TABLE IF NOT EXISTS replay_diagnostics (
                sha256 TEXT PRIMARY KEY,
                beatmap_md5 TEXT NOT NULL,
                beatmap_id INTEGER,
                beatmapset_id INTEGER,
                title TEXT NOT NULL DEFAULT '',
                artist TEXT NOT NULL DEFAULT '',
                version TEXT NOT NULL DEFAULT '',
                online_id INTEGER,
                user_id INTEGER NOT NULL DEFAULT 0,
                played_at INTEGER NOT NULL,
                file_size INTEGER NOT NULL DEFAULT 0,
                mods_json TEXT NOT NULL DEFAULT '[]',
                rate_pct INTEGER NOT NULL DEFAULT 100,
                is_classic INTEGER NOT NULL DEFAULT 0,
                has_mr INTEGER NOT NULL DEFAULT 0,
                has_rd INTEGER NOT NULL DEFAULT 0,
                ln_ratio REAL NOT NULL DEFAULT 0.0,
                note_count INTEGER NOT NULL DEFAULT 0,
                hold_count INTEGER NOT NULL DEFAULT 0,
                n320 INTEGER NOT NULL DEFAULT 0,
                n300 INTEGER NOT NULL DEFAULT 0,
                n200 INTEGER NOT NULL DEFAULT 0,
                n100 INTEGER NOT NULL DEFAULT 0,
                n50 INTEGER NOT NULL DEFAULT 0,
                n_miss INTEGER NOT NULL DEFAULT 0,
                acc_hdr REAL NOT NULL DEFAULT 0.0,
                sim_acc_diff REAL NOT NULL DEFAULT 0.0,
                avg_offset_ms REAL NOT NULL DEFAULT 0.0,
                median_offset_ms REAL NOT NULL DEFAULT 0.0,
                std_offset_ms REAL NOT NULL DEFAULT 0.0,
                col_acc_json TEXT NOT NULL DEFAULT '[]',
                col_miss_json TEXT NOT NULL DEFAULT '[]',
                first_half_acc REAL NOT NULL DEFAULT 0.0,
                second_half_acc REAL NOT NULL DEFAULT 0.0,
                first_half_miss INTEGER NOT NULL DEFAULT 0,
                second_half_miss INTEGER NOT NULL DEFAULT 0,
                unmatched_taps INTEGER NOT NULL DEFAULT 0,
                unmatched_tap_pct REAL NOT NULL DEFAULT 0.0,
                ln_has_separate INTEGER NOT NULL DEFAULT 0,
                ln_head_avg_ms REAL,
                ln_head_bad INTEGER NOT NULL DEFAULT 0,
                ln_head_miss INTEGER NOT NULL DEFAULT 0,
                ln_tail_avg_ms REAL,
                ln_tail_bad INTEGER NOT NULL DEFAULT 0,
                ln_tail_miss INTEGER NOT NULL DEFAULT 0,
                analyzed_at INTEGER NOT NULL,
                pause_count INTEGER NOT NULL DEFAULT 0,
                analyzer_version INTEGER NOT NULL DEFAULT 1,
                segments_json TEXT,
                miss_bursts_json TEXT,
                col_stats_json TEXT,
                ln_detail_json TEXT,
                stamina_norm_delta_acc REAL
             );
             CREATE INDEX IF NOT EXISTS idx_replay_diag_played ON replay_diagnostics(played_at DESC);

             CREATE TABLE IF NOT EXISTS replay_checked_files (
                sha256 TEXT PRIMARY KEY,
                file_size INTEGER NOT NULL DEFAULT 0,
                beatmap_md5 TEXT NOT NULL DEFAULT '',
                played_at INTEGER NOT NULL DEFAULT 0,
                status TEXT NOT NULL,
                checked_at INTEGER NOT NULL
             );
             CREATE INDEX IF NOT EXISTS idx_replay_checked_status ON replay_checked_files(status);

             CREATE TABLE IF NOT EXISTS player_scores (
                score_id INTEGER PRIMARY KEY,
                beatmap_id INTEGER NOT NULL,
                is_lazer INTEGER NOT NULL DEFAULT 1,
                passed INTEGER NOT NULL DEFAULT 1,
                mods_json TEXT NOT NULL DEFAULT '[]',
                rate_pct INTEGER NOT NULL DEFAULT 100,
                n320 INTEGER NOT NULL DEFAULT 0,
                n300 INTEGER NOT NULL DEFAULT 0,
                n200 INTEGER NOT NULL DEFAULT 0,
                n100 INTEGER NOT NULL DEFAULT 0,
                n50 INTEGER NOT NULL DEFAULT 0,
                n_miss INTEGER NOT NULL DEFAULT 0,
                acc_305 REAL NOT NULL DEFAULT 0.0,
                acc_320 REAL NOT NULL DEFAULT 0.0,
                pp_official REAL,
                played_at INTEGER NOT NULL DEFAULT 0,
                is_top100 INTEGER NOT NULL DEFAULT 0
             );

             CREATE TABLE IF NOT EXISTS skill_profile (
                skill_name TEXT PRIMARY KEY,
                comfort_level REAL NOT NULL DEFAULT 0.0,
                comfort_bpm REAL NOT NULL DEFAULT 160.0,
                median_acc_305 REAL NOT NULL DEFAULT 0.0,
                misses_per_1k REAL NOT NULL DEFAULT 0.0,
                sample_count INTEGER NOT NULL DEFAULT 0,
                is_estimated INTEGER NOT NULL DEFAULT 1,
                updated_at INTEGER NOT NULL DEFAULT 0
             );

             CREATE TABLE IF NOT EXISTS failed_downloads (
                beatmapset_id INTEGER PRIMARY KEY,
                attempts INTEGER NOT NULL DEFAULT 0,
                last_error TEXT NOT NULL DEFAULT '',
                next_retry_at INTEGER NOT NULL DEFAULT 0
             );

             CREATE TABLE IF NOT EXISTS lucky_runs (
                run_id INTEGER PRIMARY KEY AUTOINCREMENT,
                beatmap_id INTEGER NOT NULL,
                source_mode TEXT NOT NULL DEFAULT 'library',
                target_acc REAL NOT NULL DEFAULT 96.0,
                attempts_used INTEGER NOT NULL DEFAULT 0,
                max_attempts INTEGER NOT NULL DEFAULT 3,
                status TEXT NOT NULL DEFAULT 'active',
                best_acc_305 REAL NOT NULL DEFAULT 0.0,
                seen_score_ids_json TEXT NOT NULL DEFAULT '[]',
                started_at INTEGER NOT NULL DEFAULT 0,
                finished_at INTEGER
             );

             CREATE TABLE IF NOT EXISTS peer_beatmap_popularity (
                beatmap_id INTEGER NOT NULL,
                rate_pct INTEGER NOT NULL,
                peer_tier TEXT NOT NULL,
                peer_count INTEGER NOT NULL,
                peer_median_pp REAL NOT NULL,
                peer_median_acc REAL NOT NULL,
                updated_at INTEGER NOT NULL,
                PRIMARY KEY (beatmap_id, rate_pct, peer_tier)
             );
             CREATE INDEX IF NOT EXISTS idx_peer_pop_tier_count ON peer_beatmap_popularity(peer_tier, peer_count DESC);

             CREATE TABLE IF NOT EXISTS dan_estimates_cache (
                beatmap_id INTEGER NOT NULL,
                rate_pct INTEGER NOT NULL,
                family TEXT NOT NULL,
                display_name TEXT NOT NULL,
                raw_dan REAL NOT NULL,
                confidence REAL NOT NULL,
                rice_raw_dan REAL,
                rice_display_name TEXT,
                ln_raw_dan REAL,
                ln_display_name TEXT,
                is_hybrid INTEGER NOT NULL DEFAULT 0,
                primary_tile TEXT NOT NULL DEFAULT '',
                tiles_json TEXT NOT NULL DEFAULT '[]',
                msd_json TEXT NOT NULL DEFAULT '[]',
                ln_ratio REAL NOT NULL DEFAULT 0.0,
                PRIMARY KEY (beatmap_id, rate_pct)
             );",
        )?;

        ensure_columns(
            &conn,
            "replay_diagnostics",
            &[
                ("pause_count", "INTEGER NOT NULL DEFAULT 0"),
                ("analyzer_version", "INTEGER NOT NULL DEFAULT 1"),
                ("segments_json", "TEXT"),
                ("miss_bursts_json", "TEXT"),
                ("col_stats_json", "TEXT"),
                ("ln_detail_json", "TEXT"),
                ("stamina_norm_delta_acc", "REAL"),
            ],
        )?;
        ensure_columns(
            &conn,
            "config",
            &[
                ("user_id", "INTEGER"),
                ("avatar_url", "TEXT"),
                ("country_code", "TEXT"),
                ("pp", "REAL"),
                ("global_rank", "INTEGER"),
                ("lazer_path", "TEXT"),
                ("updated_at", "TEXT"),
                ("peer_sync_at", "INTEGER NOT NULL DEFAULT 0"),
                ("auto_scan_lazer", "INTEGER NOT NULL DEFAULT 1"),
            ],
        )?;
        ensure_columns(
            &conn,
            "oauth_token",
            &[
                ("refresh_token", "TEXT"),
                ("auth_mode", "TEXT NOT NULL DEFAULT 'client_credentials'"),
            ],
        )?;
        ensure_columns(
            &conn,
            "daily_warmup",
            &[
                ("started_at", "INTEGER NOT NULL DEFAULT 0"),
                ("expires_at", "INTEGER NOT NULL DEFAULT 0"),
                ("target_style", "TEXT NOT NULL DEFAULT ''"),
                ("plan_json", "TEXT NOT NULL DEFAULT ''"),
                ("card_acc_json", "TEXT NOT NULL DEFAULT '{}'"),
            ],
        )?;
        ensure_columns(
            &conn,
            "beatmap_analysis_cache",
            &[
                ("parser_version", "INTEGER NOT NULL DEFAULT 1"),
                ("speedjack_score", "REAL NOT NULL DEFAULT 0.0"),
            ],
        )?;
        ensure_columns(
            &conn,
            "beatmaps",
            &[
                ("beatmapset_id", "INTEGER NOT NULL DEFAULT 0"),
                ("key_count", "INTEGER NOT NULL DEFAULT 4"),
                ("ranked_status", "TEXT NOT NULL DEFAULT ''"),
                ("total_notes", "INTEGER NOT NULL DEFAULT 0"),
                ("ln_count", "INTEGER NOT NULL DEFAULT 0"),
                ("ln_ratio", "REAL NOT NULL DEFAULT 0.0"),
                ("drain_sec", "REAL NOT NULL DEFAULT 0.0"),
                ("bpm_mode", "REAL NOT NULL DEFAULT 120.0"),
                ("bpm_max", "REAL NOT NULL DEFAULT 120.0"),
                ("sv_change_count", "INTEGER NOT NULL DEFAULT 0"),
                ("sv_multiplier_std", "REAL NOT NULL DEFAULT 0.0"),
                ("has_bpm_gimmick", "INTEGER NOT NULL DEFAULT 0"),
                ("p50_nps", "REAL NOT NULL DEFAULT 0.0"),
                ("p90_nps", "REAL NOT NULL DEFAULT 0.0"),
                ("max_nps", "REAL NOT NULL DEFAULT 0.0"),
                ("active_drain_sec", "REAL NOT NULL DEFAULT 0.0"),
                ("active_drain_ratio", "REAL NOT NULL DEFAULT 0.0"),
                ("max_cont_sec", "REAL NOT NULL DEFAULT 0.0"),
                ("half_split_ratio", "REAL NOT NULL DEFAULT 1.0"),
                ("is_stamina_trap", "INTEGER NOT NULL DEFAULT 0"),
                ("dominant_style", "TEXT NOT NULL DEFAULT 'stream'"),
                ("style_tags_json", "TEXT NOT NULL DEFAULT '[]'"),
                ("is_vibro_base", "INTEGER NOT NULL DEFAULT 0"),
                ("in_lazer_library", "INTEGER NOT NULL DEFAULT 0"),
                ("sha256_hash", "TEXT NOT NULL DEFAULT ''"),
                ("md5_hash", "TEXT NOT NULL DEFAULT ''"),
                ("osu_file_path", "TEXT NOT NULL DEFAULT ''"),
                ("indexed_at", "INTEGER NOT NULL DEFAULT 0"),
            ],
        )?;
        ensure_columns(
            &conn,
            "beatmap_metrics_by_rate",
            &[
                ("is_ranked_rate", "INTEGER NOT NULL DEFAULT 0"),
                ("rosu_sr", "REAL NOT NULL DEFAULT 0.0"),
                ("rosu_pp_92", "REAL NOT NULL DEFAULT 0.0"),
                ("rosu_pp_94", "REAL NOT NULL DEFAULT 0.0"),
                ("rosu_pp_95", "REAL NOT NULL DEFAULT 0.0"),
                ("rosu_pp_96", "REAL NOT NULL DEFAULT 0.0"),
                ("rosu_pp_97", "REAL NOT NULL DEFAULT 0.0"),
                ("rosu_pp_98", "REAL NOT NULL DEFAULT 0.0"),
                ("rosu_pp_99", "REAL NOT NULL DEFAULT 0.0"),
                ("is_vibro_at_rate", "INTEGER NOT NULL DEFAULT 0"),
                ("max_combo", "INTEGER NOT NULL DEFAULT 0"),
                ("n_objects", "INTEGER NOT NULL DEFAULT 0"),
                ("n_hold_notes", "INTEGER NOT NULL DEFAULT 0"),
                ("is_convert", "INTEGER NOT NULL DEFAULT 0"),
            ],
        )?;
        ensure_columns(
            &conn,
            "player_scores",
            &[
                ("beatmap_id", "INTEGER NOT NULL DEFAULT 0"),
                ("is_lazer", "INTEGER NOT NULL DEFAULT 1"),
                ("passed", "INTEGER NOT NULL DEFAULT 1"),
                ("mods_json", "TEXT NOT NULL DEFAULT '[]'"),
                ("rate_pct", "INTEGER NOT NULL DEFAULT 100"),
                ("n320", "INTEGER NOT NULL DEFAULT 0"),
                ("n300", "INTEGER NOT NULL DEFAULT 0"),
                ("n200", "INTEGER NOT NULL DEFAULT 0"),
                ("n100", "INTEGER NOT NULL DEFAULT 0"),
                ("n50", "INTEGER NOT NULL DEFAULT 0"),
                ("n_miss", "INTEGER NOT NULL DEFAULT 0"),
                ("acc_305", "REAL NOT NULL DEFAULT 0.0"),
                ("acc_320", "REAL NOT NULL DEFAULT 0.0"),
                ("pp_official", "REAL"),
                ("played_at", "INTEGER NOT NULL DEFAULT 0"),
                ("is_top100", "INTEGER NOT NULL DEFAULT 0"),
                ("beatmapset_id", "INTEGER NOT NULL DEFAULT 0"),
            ],
        )?;
        ensure_columns(
            &conn,
            "skill_profile",
            &[
                ("comfort_level", "REAL NOT NULL DEFAULT 0.0"),
                ("comfort_bpm", "REAL NOT NULL DEFAULT 160.0"),
                ("median_acc_305", "REAL NOT NULL DEFAULT 0.0"),
                ("misses_per_1k", "REAL NOT NULL DEFAULT 0.0"),
                ("sample_count", "INTEGER NOT NULL DEFAULT 0"),
                ("is_estimated", "INTEGER NOT NULL DEFAULT 1"),
                ("updated_at", "INTEGER NOT NULL DEFAULT 0"),
            ],
        )?;
        ensure_columns(
            &conn,
            "failed_downloads",
            &[
                ("attempts", "INTEGER NOT NULL DEFAULT 0"),
                ("last_error", "TEXT NOT NULL DEFAULT ''"),
                ("next_retry_at", "INTEGER NOT NULL DEFAULT 0"),
            ],
        )?;
        ensure_columns(
            &conn,
            "lucky_runs",
            &[
                ("beatmap_id", "INTEGER NOT NULL DEFAULT 0"),
                ("source_mode", "TEXT NOT NULL DEFAULT 'library'"),
                ("target_acc", "REAL NOT NULL DEFAULT 96.0"),
                ("attempts_used", "INTEGER NOT NULL DEFAULT 0"),
                ("max_attempts", "INTEGER NOT NULL DEFAULT 3"),
                ("status", "TEXT NOT NULL DEFAULT 'active'"),
                ("best_acc_305", "REAL NOT NULL DEFAULT 0.0"),
                ("seen_score_ids_json", "TEXT NOT NULL DEFAULT '[]'"),
                ("started_at", "INTEGER NOT NULL DEFAULT 0"),
                ("finished_at", "INTEGER"),
            ],
        )?;

        conn.execute_batch(
            "CREATE INDEX IF NOT EXISTS idx_beatmaps_set ON beatmaps(beatmapset_id);
             CREATE INDEX IF NOT EXISTS idx_beatmaps_sha256 ON beatmaps(sha256_hash);
             CREATE INDEX IF NOT EXISTS idx_beatmaps_md5 ON beatmaps(md5_hash);
             CREATE INDEX IF NOT EXISTS idx_player_scores_bmid ON player_scores(beatmap_id);
             CREATE INDEX IF NOT EXISTS idx_player_scores_set ON player_scores(beatmapset_id);
             CREATE INDEX IF NOT EXISTS idx_player_scores_played_at ON player_scores(played_at DESC);",
        )?;

        // Keep cached titles, artists, and density waveforms across PARSER_VERSION bumps.
        let _ = conn.execute(
            "UPDATE beatmaps SET dominant_style = 'ln' WHERE ln_ratio >= 0.45 AND dominant_style != 'ln'",
            [],
        );
        let _ = conn.execute(
            "UPDATE beatmaps SET dominant_style = 'hybrid' WHERE ln_ratio >= 0.25 AND ln_ratio < 0.45 AND dominant_style = 'sv'",
            [],
        );
        Ok(Self {
            conn: Mutex::new(conn),
        })
    }

    pub fn get_config(&self) -> SqlResult<Option<AppConfig>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT username, client_id, client_secret, user_id, avatar_url, country_code, pp, global_rank, lazer_path FROM config WHERE id = 1",
            [],
            |row| {
                Ok(AppConfig {
                    username: row.get(0)?,
                    client_id: row.get(1)?,
                    client_secret: row.get(2)?,
                    user_id: row.get(3)?,
                    avatar_url: row.get(4)?,
                    country_code: row.get(5)?,
                    pp: row.get(6)?,
                    global_rank: row.get(7)?,
                    lazer_path: row.get(8)?,
                })
            },
        )
        .optional()
    }

    pub fn save_config(&self, cfg: &AppConfig) -> SqlResult<()> {
        let now = chrono::Utc::now().to_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO config (id, username, client_id, client_secret, user_id, avatar_url, country_code, pp, global_rank, lazer_path, updated_at)
             VALUES (1, ?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)
             ON CONFLICT(id) DO UPDATE SET
               username = excluded.username,
               client_id = excluded.client_id,
               client_secret = CASE WHEN excluded.client_secret != '' THEN excluded.client_secret ELSE config.client_secret END,
               user_id = COALESCE(excluded.user_id, config.user_id),
               avatar_url = COALESCE(excluded.avatar_url, config.avatar_url),
               country_code = COALESCE(excluded.country_code, config.country_code),
               pp = COALESCE(excluded.pp, config.pp),
               global_rank = COALESCE(excluded.global_rank, config.global_rank),
               lazer_path = COALESCE(excluded.lazer_path, config.lazer_path),
               updated_at = excluded.updated_at",
            params![
                cfg.username.trim(),
                cfg.client_id.trim(),
                cfg.client_secret.trim(),
                cfg.user_id,
                cfg.avatar_url,
                cfg.country_code,
                cfg.pp,
                cfg.global_rank,
                cfg.lazer_path.as_deref().map(str::trim).filter(|s| !s.is_empty()),
                now
            ],
        )?;
        Ok(())
    }

    pub fn update_lazer_path(&self, lazer_path: Option<&str>) -> SqlResult<()> {
        let now = chrono::Utc::now().to_rfc3339();
        let cleaned = lazer_path.map(str::trim).filter(|s| !s.is_empty());
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE config SET lazer_path = ?1, updated_at = ?2 WHERE id = 1",
            params![cleaned, now],
        )?;
        Ok(())
    }

    pub fn update_config_profile(&self, profile: &PlayerProfile) -> SqlResult<()> {
        let now = chrono::Utc::now().to_rfc3339();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE config SET user_id = ?1, username = ?2, avatar_url = ?3, country_code = ?4, pp = ?5, global_rank = ?6, updated_at = ?7 WHERE id = 1",
            params![
                profile.user_id,
                profile.username,
                profile.avatar_url,
                profile.country_code,
                profile.pp,
                profile.global_rank,
                now
            ],
        )?;
        Ok(())
    }

    pub fn clear_token(&self) -> SqlResult<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM oauth_token", [])?;
        Ok(())
    }

    pub fn get_valid_token(&self) -> SqlResult<Option<String>> {
        let now = chrono::Utc::now().timestamp();
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT access_token FROM oauth_token WHERE id = 1 AND expires_at > ?1",
            params![now + 60],
            |row| row.get(0),
        )
        .optional()
    }

    pub fn save_token(&self, token: &str, expires_in: i64) -> SqlResult<()> {
        let expires_at = chrono::Utc::now().timestamp() + expires_in;
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO oauth_token (id, access_token, expires_at) VALUES (1, ?1, ?2)
             ON CONFLICT(id) DO UPDATE SET access_token = excluded.access_token, expires_at = excluded.expires_at, refresh_token = NULL, auth_mode = 'client_credentials'",
            params![token, expires_at],
        )?;
        Ok(())
    }

        pub fn save_worker_token(&self, token: &str, refresh_token: Option<&str>, expires_in: i64) -> SqlResult<()> {
        let expires_at = chrono::Utc::now().timestamp() + expires_in;
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO oauth_token (id, access_token, expires_at, refresh_token, auth_mode) VALUES (1, ?1, ?2, ?3, 'worker_oauth')
             ON CONFLICT(id) DO UPDATE SET
               access_token = excluded.access_token,
               expires_at = excluded.expires_at,
               refresh_token = excluded.refresh_token,
               auth_mode = 'worker_oauth'",
            params![token, expires_at, refresh_token],
        )?;
        Ok(())
    }

    pub fn get_token_record(&self) -> SqlResult<Option<(String, i64, Option<String>, String)>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT access_token, expires_at, refresh_token, auth_mode FROM oauth_token WHERE id = 1",
            [],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()
    }

    pub fn has_worker_oauth_token(&self) -> bool {
        let Ok(conn) = self.conn.lock() else { return false; };
        conn.query_row(
            "SELECT 1 FROM oauth_token WHERE id = 1 AND auth_mode = 'worker_oauth' AND (expires_at > ?1 OR (refresh_token IS NOT NULL AND refresh_token != ''))",
            params![chrono::Utc::now().timestamp()],
            |_| Ok(true),
        )
        .optional()
        .ok()
        .flatten()
        .unwrap_or(false)
    }
    pub fn save_player_snapshot(&self, profile: &PlayerProfile) -> SqlResult<()> {
        let json = serde_json::to_string(profile).unwrap_or_default();
        let now = chrono::Utc::now().timestamp();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO player_snapshot (id, json_data, updated_at) VALUES (1, ?1, ?2)
             ON CONFLICT(id) DO UPDATE SET json_data = excluded.json_data, updated_at = excluded.updated_at",
            params![json, now],
        )?;
        Ok(())
    }

    pub fn get_player_snapshot(&self) -> SqlResult<Option<PlayerProfile>> {
        let conn = self.conn.lock().unwrap();
        let json: Option<String> = conn
            .query_row("SELECT json_data FROM player_snapshot WHERE id = 1", [], |r| r.get(0))
            .optional()?;
        Ok(json.and_then(|s| serde_json::from_str(&s).ok()))
    }

    pub fn get_cached_analysis(&self, beatmap_id: i64) -> SqlResult<Option<CachedMapAnalysis>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT beatmap_id, beatmapset_id, title, artist, version, creator, status, star_rating, bpm,
                    total_length, hit_length, genre_id, genre_name, language_id, language_name, tags,
                    favourite_count, play_count, avg_nps, peak_nps, ln_percent, chordjack_score,
                    speedjack_score, stream_score, tech_score, style_label, density_profile
             FROM beatmap_analysis_cache WHERE beatmap_id = ?1 AND parser_version = ?2",
            params![beatmap_id, PARSER_VERSION],
            |row| {
                let profile_str: String = row.get(26)?;
                let density_profile: Vec<f64> =
                    serde_json::from_str(&profile_str).unwrap_or_default();
                Ok(CachedMapAnalysis {
                    beatmap_id: row.get(0)?,
                    beatmapset_id: row.get(1)?,
                    title: row.get(2)?,
                    artist: row.get(3)?,
                    version: row.get(4)?,
                    creator: row.get(5)?,
                    status: row.get(6)?,
                    star_rating: row.get(7)?,
                    bpm: row.get(8)?,
                    total_length: row.get(9)?,
                    hit_length: row.get(10)?,
                    genre_id: row.get(11)?,
                    genre_name: row.get(12)?,
                    language_id: row.get(13)?,
                    language_name: row.get(14)?,
                    tags: row.get(15)?,
                    favourite_count: row.get(16)?,
                    play_count: row.get(17)?,
                    avg_nps: row.get(18)?,
                    peak_nps: row.get(19)?,
                    ln_percent: row.get(20)?,
                    chordjack_score: row.get(21)?,
                    speedjack_score: row.get(22)?,
                    stream_score: row.get(23)?,
                    tech_score: row.get(24)?,
                    style_label: row.get(25)?,
                    density_profile,
                })
            },
        )
        .optional()
    }

    pub(crate) fn merge_ranked_status_sql(current_col: &str, new_expr: &str) -> String {
        format!(
            "CASE \
                WHEN TRIM({new_expr}) = '' THEN {current_col} \
                WHEN LOWER(TRIM({current_col})) IN ('loved', '4') AND LOWER(TRIM({new_expr})) IN ('ranked', 'approved', '1', '2') THEN {current_col} \
                ELSE LOWER(TRIM({new_expr})) \
             END"
        )
    }

    pub fn save_cached_analysis(&self, item: &CachedMapAnalysis) -> SqlResult<()> {
        let profile_json = serde_json::to_string(&item.density_profile).unwrap_or_else(|_| "[]".into());
        let now = chrono::Utc::now().timestamp();
        let status_expr = Self::merge_ranked_status_sql("beatmap_analysis_cache.status", "excluded.status");
        let sql = format!(
            "INSERT INTO beatmap_analysis_cache (
                beatmap_id, beatmapset_id, title, artist, version, creator, status, star_rating, bpm,
                total_length, hit_length, genre_id, genre_name, language_id, language_name, tags,
                favourite_count, play_count, avg_nps, peak_nps, ln_percent, chordjack_score,
                speedjack_score, stream_score, tech_score, style_label, density_profile, analyzed_at, parser_version
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28,?29)
             ON CONFLICT(beatmap_id) DO UPDATE SET
                status = {status_expr},
                star_rating = excluded.star_rating,
                bpm = excluded.bpm,
                genre_id = excluded.genre_id,
                genre_name = excluded.genre_name,
                language_id = excluded.language_id,
                language_name = excluded.language_name,
                tags = excluded.tags,
                favourite_count = excluded.favourite_count,
                play_count = excluded.play_count,
                avg_nps = excluded.avg_nps,
                peak_nps = excluded.peak_nps,
                ln_percent = excluded.ln_percent,
                chordjack_score = excluded.chordjack_score,
                speedjack_score = excluded.speedjack_score,
                stream_score = excluded.stream_score,
                tech_score = excluded.tech_score,
                style_label = excluded.style_label,
                density_profile = excluded.density_profile,
                analyzed_at = excluded.analyzed_at,
                parser_version = excluded.parser_version"
        );
        let conn = self.conn.lock().unwrap();
        conn.execute(
            &sql,
            params![
                item.beatmap_id,
                item.beatmapset_id,
                item.title,
                item.artist,
                item.version,
                item.creator,
                item.status,
                item.star_rating,
                item.bpm,
                item.total_length,
                item.hit_length,
                item.genre_id,
                item.genre_name,
                item.language_id,
                item.language_name,
                item.tags,
                item.favourite_count,
                item.play_count,
                item.avg_nps,
                item.peak_nps,
                item.ln_percent,
                item.chordjack_score,
                item.speedjack_score,
                item.stream_score,
                item.tech_score,
                item.style_label,
                profile_json,
                now,
                PARSER_VERSION
            ],
        )?;
        Ok(())
    }

    pub fn add_played_or_dismissed(&self, beatmap_id: i64, beatmapset_id: i64, reason: &str) -> SqlResult<()> {
        let now = chrono::Utc::now().timestamp();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO played_or_dismissed (beatmap_id, beatmapset_id, reason, created_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(beatmap_id) DO UPDATE SET
               beatmapset_id = excluded.beatmapset_id,
               reason = excluded.reason,
               created_at = excluded.created_at",
            params![beatmap_id, beatmapset_id, reason, now],
        )?;
        Ok(())
    }

    pub fn add_many_played(&self, entries: &[(i64, i64, &str)]) -> SqlResult<()> {
        let now = chrono::Utc::now().timestamp();
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO played_or_dismissed (beatmap_id, beatmapset_id, reason, created_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(beatmap_id) DO NOTHING",
            )?;
            for (bmid, setid, reason) in entries {
                stmt.execute(params![bmid, setid, reason, now])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn get_excluded_ids(&self) -> SqlResult<(HashSet<i64>, HashSet<i64>)> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT beatmap_id, beatmapset_id FROM played_or_dismissed")?;
        let mut bmids = HashSet::new();
        let mut setids = HashSet::new();
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?;
        for row in rows {
            if let Ok((b, s)) = row {
                bmids.insert(b);
                if s > 0 {
                    setids.insert(s);
                }
            }
        }
        Ok((bmids, setids))
    }

    pub fn get_dismissed_count(&self) -> SqlResult<i64> {
        let conn = self.conn.lock().unwrap();
        conn.query_row("SELECT COUNT(*) FROM played_or_dismissed", [], |r| r.get(0))
    }

    pub fn clear_manual_dismissed(&self) -> SqlResult<usize> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM played_or_dismissed WHERE reason IN ('manual_played', 'manual_skip')",
            [],
        )
    }

    pub fn record_shown(&self, beatmap_id: i64, beatmapset_id: i64, tab: &str) -> SqlResult<()> {
        let now = chrono::Utc::now().timestamp();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO shown_history (beatmap_id, beatmapset_id, tab, shown_at) VALUES (?1, ?2, ?3, ?4)",
            params![beatmap_id, beatmapset_id, tab, now],
        )?;
        Ok(())
    }

    pub fn get_recent_shown_set_ids(&self, limit: i64) -> SqlResult<HashSet<i64>> {
        let cutoff = chrono::Utc::now().timestamp() - 45 * 60;
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT beatmapset_id FROM shown_history WHERE shown_at >= ?1 ORDER BY id DESC LIMIT ?2",
        )?;
        let mut setids = HashSet::new();
        let rows = stmt.query_map(params![cutoff, limit], |r| r.get::<_, i64>(0))?;
        for r in rows.flatten() {
            setids.insert(r);
        }
        Ok(setids)
    }

    pub fn add_to_queue(&self, beatmap_id: i64, beatmapset_id: i64, map_json: &str) -> SqlResult<()> {
        let now = chrono::Utc::now().timestamp();
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO saved_queue (beatmap_id, beatmapset_id, map_json, added_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(beatmap_id) DO UPDATE SET map_json = excluded.map_json",
            params![beatmap_id, beatmapset_id, map_json, now],
        )?;
        Ok(())
    }

    pub fn remove_from_queue(&self, beatmap_id: i64) -> SqlResult<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM saved_queue WHERE beatmap_id = ?1", params![beatmap_id])?;
        Ok(())
    }

    pub fn list_queue_json(&self) -> SqlResult<Vec<String>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT map_json FROM saved_queue ORDER BY added_at DESC")?;
        let rows = stmt.query_map([], |r| r.get::<_, String>(0))?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn get_queue_ids(&self) -> SqlResult<HashSet<i64>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT beatmap_id FROM saved_queue")?;
        let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn get_or_create_daily_warmup(&self, date: &str) -> SqlResult<DailyWarmupState> {
        let now = chrono::Utc::now().timestamp();
        let conn = self.conn.lock().unwrap();
        let existing: Option<DailyWarmupState> = conn
            .query_row(
                "SELECT date, stage1_bmid, stage1_done, stage2_bmid, stage2_done, stage3_bmid, stage3_done,
                        completed_map_ids, started_at, expires_at, target_style, plan_json, card_acc_json
                 FROM daily_warmup WHERE date = ?1",
                params![date],
                |row| {
                    let ids_str: String = row.get(7)?;
                    let completed_map_ids: Vec<i64> =
                        serde_json::from_str(&ids_str).unwrap_or_default();
                    let raw_started: i64 = row.get(8)?;
                    let raw_expires: i64 = row.get(9)?;
                    let acc_str: String = row.get(12)?;
                    let card_achieved_acc: std::collections::HashMap<i64, f64> =
                        serde_json::from_str(&acc_str).unwrap_or_default();
                    Ok(DailyWarmupState {
                        date: row.get(0)?,
                        started_at: if raw_started > 0 { raw_started } else { now },
                        expires_at: if raw_expires > 0 { raw_expires } else { now + 86_400 },
                        stage1_bmid: row.get(1)?,
                        stage1_done: row.get::<_, i64>(2)? != 0,
                        stage2_bmid: row.get(3)?,
                        stage2_done: row.get::<_, i64>(4)? != 0,
                        stage3_bmid: row.get(5)?,
                        stage3_done: row.get::<_, i64>(6)? != 0,
                        completed_map_ids,
                        card_achieved_acc,
                        target_style: row.get(10)?,
                        plan_json: row.get(11)?,
                    })
                },
            )
            .optional()?;
        if let Some(st) = existing {
            return Ok(st);
        }
        let expires_at = now + 86_400;
        conn.execute(
            "INSERT INTO daily_warmup (date, started_at, expires_at) VALUES (?1, ?2, ?3)",
            params![date, now, expires_at],
        )?;
        Ok(DailyWarmupState {
            date: date.to_string(),
            started_at: now,
            expires_at,
            stage1_done: false,
            stage2_done: false,
            stage3_done: false,
            stage1_bmid: None,
            stage2_bmid: None,
            stage3_bmid: None,
            completed_map_ids: Vec::new(),
            card_achieved_acc: std::collections::HashMap::new(),
            target_style: String::new(),
            plan_json: String::new(),
        })
    }

    pub fn save_daily_warmup(&self, st: &DailyWarmupState) -> SqlResult<()> {
        let ids_json = serde_json::to_string(&st.completed_map_ids).unwrap_or_else(|_| "[]".into());
        let acc_json = serde_json::to_string(&st.card_achieved_acc).unwrap_or_else(|_| "{}".into());
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO daily_warmup (
                date, stage1_bmid, stage1_done, stage2_bmid, stage2_done, stage3_bmid, stage3_done,
                completed_map_ids, started_at, expires_at, target_style, plan_json, card_acc_json
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13)
             ON CONFLICT(date) DO UPDATE SET
               stage1_bmid = excluded.stage1_bmid,
               stage1_done = excluded.stage1_done,
               stage2_bmid = excluded.stage2_bmid,
               stage2_done = excluded.stage2_done,
               stage3_bmid = excluded.stage3_bmid,
               stage3_done = excluded.stage3_done,
               completed_map_ids = excluded.completed_map_ids,
               started_at = excluded.started_at,
               expires_at = excluded.expires_at,
               target_style = excluded.target_style,
               plan_json = excluded.plan_json,
               card_acc_json = excluded.card_acc_json",
            params![
                st.date,
                st.stage1_bmid,
                if st.stage1_done { 1 } else { 0 },
                st.stage2_bmid,
                if st.stage2_done { 1 } else { 0 },
                st.stage3_bmid,
                if st.stage3_done { 1 } else { 0 },
                ids_json,
                st.started_at,
                st.expires_at,
                st.target_style,
                st.plan_json,
                acc_json
            ],
        )?;
        Ok(())
    }

    pub fn upsert_taste_weight(&self, key: &str, category: &str, delta: f64, source: &str, replace_profile: bool) -> SqlResult<()> {
        let now = chrono::Utc::now().timestamp();
        let conn = self.conn.lock().unwrap();
        if replace_profile {
            conn.execute(
                "INSERT INTO music_taste_weights (key, category, weight, source, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(key) DO UPDATE SET
                   weight = CASE WHEN music_taste_weights.source = 'feedback' THEN music_taste_weights.weight ELSE excluded.weight END,
                   updated_at = excluded.updated_at",
                params![key, category, delta, source, now],
            )?;
        } else {
            conn.execute(
                "INSERT INTO music_taste_weights (key, category, weight, source, updated_at)
                 VALUES (?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(key) DO UPDATE SET
                   weight = MAX(-12.0, MIN(18.0, music_taste_weights.weight + ?3)),
                   source = ?4,
                   updated_at = excluded.updated_at",
                params![key, category, delta, source, now],
            )?;
        }
        Ok(())
    }

    pub fn get_taste_weights(&self) -> SqlResult<Vec<TasteWeight>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT key, category, weight, source FROM music_taste_weights")?;
        let rows = stmt.query_map([], |r| {
            Ok(TasteWeight {
                key: r.get(0)?,
                category: r.get(1)?,
                weight: r.get(2)?,
                source: r.get(3)?,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn get_music_feedback(&self, beatmapset_id: i64) -> SqlResult<Option<i32>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT vote FROM music_feedback WHERE beatmapset_id = ?1",
            params![beatmapset_id],
            |r| r.get(0),
        )
        .optional()
    }

    pub fn get_all_music_feedback(&self) -> SqlResult<std::collections::HashMap<i64, i32>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT beatmapset_id, vote FROM music_feedback")?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i32>(1)?)))?;
        let mut map = std::collections::HashMap::new();
        for row in rows.flatten() {
            map.insert(row.0, row.1);
        }
        Ok(map)
    }

    pub fn set_music_feedback(&self, beatmapset_id: i64, vote: i32) -> SqlResult<()> {
        let now = chrono::Utc::now().timestamp();
        let conn = self.conn.lock().unwrap();
        if vote == 0 {
            conn.execute("DELETE FROM music_feedback WHERE beatmapset_id = ?1", params![beatmapset_id])?;
        } else {
            conn.execute(
                "INSERT INTO music_feedback (beatmapset_id, vote, updated_at) VALUES (?1, ?2, ?3)
                 ON CONFLICT(beatmapset_id) DO UPDATE SET vote = excluded.vote, updated_at = excluded.updated_at",
                params![beatmapset_id, vote, now],
            )?;
        }
        Ok(())
    }

    pub fn list_all_cached_meta(&self) -> SqlResult<Vec<CachedMapAnalysis>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT beatmap_id, beatmapset_id, title, artist, version, creator, status, star_rating, bpm,
                    total_length, hit_length, genre_id, genre_name, language_id, language_name, tags,
                    favourite_count, play_count, avg_nps, peak_nps, ln_percent, chordjack_score,
                    speedjack_score, stream_score, tech_score, style_label, density_profile
             FROM beatmap_analysis_cache",
        )?;
        let rows = stmt.query_map([], |row| {
            let profile_str: String = row.get(26)?;
            let density_profile: Vec<f64> =
                serde_json::from_str(&profile_str).unwrap_or_default();
            Ok(CachedMapAnalysis {
                beatmap_id: row.get(0)?,
                beatmapset_id: row.get(1)?,
                title: row.get(2)?,
                artist: row.get(3)?,
                version: row.get(4)?,
                creator: row.get(5)?,
                status: row.get(6)?,
                star_rating: row.get(7)?,
                bpm: row.get(8)?,
                total_length: row.get(9)?,
                hit_length: row.get(10)?,
                genre_id: row.get(11)?,
                genre_name: row.get(12)?,
                language_id: row.get(13)?,
                language_name: row.get(14)?,
                tags: row.get(15)?,
                favourite_count: row.get(16)?,
                play_count: row.get(17)?,
                avg_nps: row.get(18)?,
                peak_nps: row.get(19)?,
                ln_percent: row.get(20)?,
                chordjack_score: row.get(21)?,
                speedjack_score: row.get(22)?,
                stream_score: row.get(23)?,
                tech_score: row.get(24)?,
                style_label: row.get(25)?,
                density_profile,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn get_cached_maps_pool(&self, limit: usize) -> SqlResult<Vec<CachedMapAnalysis>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT beatmap_id, beatmapset_id, title, artist, version, creator, status, star_rating, bpm,
                    total_length, hit_length, genre_id, genre_name, language_id, language_name, tags,
                    favourite_count, play_count, avg_nps, peak_nps, ln_percent, chordjack_score,
                    speedjack_score, stream_score, tech_score, style_label, density_profile
             FROM beatmap_analysis_cache WHERE parser_version = ?1 ORDER BY analyzed_at DESC LIMIT ?2",
        )?;
        let rows = stmt.query_map(params![PARSER_VERSION, limit as i64], |row| {
            let profile_str: String = row.get(26)?;
            let density_profile: Vec<f64> = serde_json::from_str(&profile_str).unwrap_or_default();
            Ok(CachedMapAnalysis {
                beatmap_id: row.get(0)?,
                beatmapset_id: row.get(1)?,
                title: row.get(2)?,
                artist: row.get(3)?,
                version: row.get(4)?,
                creator: row.get(5)?,
                status: row.get(6)?,
                star_rating: row.get(7)?,
                bpm: row.get(8)?,
                total_length: row.get(9)?,
                hit_length: row.get(10)?,
                genre_id: row.get(11)?,
                genre_name: row.get(12)?,
                language_id: row.get(13)?,
                language_name: row.get(14)?,
                tags: row.get(15)?,
                favourite_count: row.get(16)?,
                play_count: row.get(17)?,
                avg_nps: row.get(18)?,
                peak_nps: row.get(19)?,
                ln_percent: row.get(20)?,
                chordjack_score: row.get(21)?,
                speedjack_score: row.get(22)?,
                stream_score: row.get(23)?,
                tech_score: row.get(24)?,
                style_label: row.get(25)?,
                density_profile,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn upsert_beatmap(&self, rec: &BeatmapRecord) -> SqlResult<()> {
        let status_expr = Self::merge_ranked_status_sql("beatmaps.ranked_status", "excluded.ranked_status");
        let sql = format!(
            "INSERT INTO beatmaps (
                beatmap_id, beatmapset_id, key_count, ranked_status, total_notes, ln_count, ln_ratio,
                drain_sec, bpm_mode, bpm_max, sv_change_count, sv_multiplier_std, has_bpm_gimmick,
                p50_nps, p90_nps, max_nps, active_drain_sec, active_drain_ratio, max_cont_sec,
                half_split_ratio, is_stamina_trap, dominant_style, style_tags_json, is_vibro_base,
                in_lazer_library, sha256_hash, md5_hash, osu_file_path, indexed_at
            ) VALUES (
                ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                ?8, ?9, ?10, ?11, ?12, ?13,
                ?14, ?15, ?16, ?17, ?18, ?19,
                ?20, ?21, ?22, ?23, ?24,
                ?25, ?26, ?27, ?28, ?29
            )
            ON CONFLICT(beatmap_id) DO UPDATE SET
                beatmapset_id = CASE WHEN excluded.beatmapset_id > 0 THEN excluded.beatmapset_id ELSE beatmaps.beatmapset_id END,
                key_count = excluded.key_count,
                ranked_status = {status_expr},
                total_notes = excluded.total_notes,
                ln_count = excluded.ln_count,
                ln_ratio = excluded.ln_ratio,
                drain_sec = excluded.drain_sec,
                bpm_mode = excluded.bpm_mode,
                bpm_max = excluded.bpm_max,
                sv_change_count = excluded.sv_change_count,
                sv_multiplier_std = excluded.sv_multiplier_std,
                has_bpm_gimmick = excluded.has_bpm_gimmick,
                p50_nps = excluded.p50_nps,
                p90_nps = excluded.p90_nps,
                max_nps = excluded.max_nps,
                active_drain_sec = excluded.active_drain_sec,
                active_drain_ratio = excluded.active_drain_ratio,
                max_cont_sec = excluded.max_cont_sec,
                half_split_ratio = excluded.half_split_ratio,
                is_stamina_trap = excluded.is_stamina_trap,
                dominant_style = excluded.dominant_style,
                style_tags_json = excluded.style_tags_json,
                is_vibro_base = excluded.is_vibro_base,
                in_lazer_library = MAX(beatmaps.in_lazer_library, excluded.in_lazer_library),
                sha256_hash = CASE WHEN excluded.sha256_hash != '' THEN excluded.sha256_hash ELSE beatmaps.sha256_hash END,
                md5_hash = CASE WHEN excluded.md5_hash != '' THEN excluded.md5_hash ELSE beatmaps.md5_hash END,
                osu_file_path = CASE WHEN excluded.osu_file_path != '' AND (excluded.in_lazer_library = 1 OR beatmaps.osu_file_path = '') THEN excluded.osu_file_path ELSE beatmaps.osu_file_path END,
                indexed_at = excluded.indexed_at"
        );
        let conn = self.conn.lock().unwrap();
        conn.execute(
            &sql,
            params![
                rec.beatmap_id,
                rec.beatmapset_id,
                rec.key_count,
                rec.ranked_status,
                rec.total_notes,
                rec.ln_count,
                rec.ln_ratio,
                rec.drain_sec,
                rec.bpm_mode,
                rec.bpm_max,
                rec.sv_change_count,
                rec.sv_multiplier_std,
                if rec.has_bpm_gimmick { 1 } else { 0 },
                rec.p50_nps,
                rec.p90_nps,
                rec.max_nps,
                rec.active_drain_sec,
                rec.active_drain_ratio,
                rec.max_cont_sec,
                rec.half_split_ratio,
                if rec.is_stamina_trap { 1 } else { 0 },
                rec.dominant_style,
                rec.style_tags_json,
                if rec.is_vibro_base { 1 } else { 0 },
                if rec.in_lazer_library { 1 } else { 0 },
                rec.sha256_hash,
                rec.md5_hash,
                rec.osu_file_path,
                rec.indexed_at
            ],
        )?;
        Ok(())
    }

    pub fn get_beatmap_by_sha256(&self, sha256_hash: &str) -> SqlResult<Option<BeatmapRecord>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT beatmap_id, beatmapset_id, key_count, ranked_status, total_notes, ln_count, ln_ratio,
                    drain_sec, bpm_mode, bpm_max, sv_change_count, sv_multiplier_std, has_bpm_gimmick,
                    p50_nps, p90_nps, max_nps, active_drain_sec, active_drain_ratio, max_cont_sec,
                    half_split_ratio, is_stamina_trap, dominant_style, style_tags_json, is_vibro_base,
                    in_lazer_library, sha256_hash, md5_hash, osu_file_path, indexed_at
             FROM beatmaps WHERE sha256_hash = ?1 LIMIT 1",
            params![sha256_hash],
            Self::map_beatmap_row,
        )
        .optional()
    }

    pub fn has_beatmap_with_metrics(&self, beatmap_id: i64, rate_pct: i32) -> SqlResult<bool> {
        let conn = self.conn.lock().unwrap();
        let found: Option<i64> = conn
            .query_row(
                "SELECT 1 FROM beatmaps b
                 JOIN beatmap_metrics_by_rate m ON m.beatmap_id = b.beatmap_id
                 WHERE b.beatmap_id = ?1 AND m.rate_pct = ?2 AND m.rosu_sr > 0.0 LIMIT 1",
                params![beatmap_id, rate_pct],
                |r| r.get(0),
            )
            .optional()?;
        Ok(found.is_some())
    }

    pub fn update_beatmap_status_and_set(
        &self,
        beatmap_id: i64,
        beatmapset_id: i64,
        ranked_status: &str,
    ) -> SqlResult<()> {
        let status_expr = Self::merge_ranked_status_sql("ranked_status", "?3");
        let sql = format!(
            "UPDATE beatmaps
             SET beatmapset_id = CASE WHEN ?2 > 0 THEN ?2 ELSE beatmapset_id END,
                 ranked_status = {status_expr}
             WHERE beatmap_id = ?1"
        );
        let conn = self.conn.lock().unwrap();
        conn.execute(&sql, params![beatmap_id, beatmapset_id, ranked_status])?;
        Ok(())
    }

    pub fn update_beatmap_osu_file_path(
        &self,
        beatmap_id: i64,
        osu_file_path: &str,
    ) -> SqlResult<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE beatmaps SET osu_file_path = ?2 WHERE beatmap_id = ?1",
            params![beatmap_id, osu_file_path],
        )?;
        Ok(())
    }

    /// Migrates a local beatmap stored under a temporary negative ID (`beatmap_id < 0`)
    /// to its canonical positive `beatmap_id > 0` when its `md5_hash` matches an API checksum.
    pub fn migrate_negative_beatmap_id_by_md5(
        &self,
        md5_hash: &str,
        canonical_beatmap_id: i64,
        canonical_beatmapset_id: Option<i64>,
        ranked_status: Option<&str>,
    ) -> SqlResult<Option<i64>> {
        if canonical_beatmap_id <= 0 || md5_hash.trim().is_empty() {
            return Ok(None);
        }
        let mut conn = self.conn.lock().unwrap();
        let old_id_opt: Option<i64> = conn
            .query_row(
                "SELECT beatmap_id FROM beatmaps WHERE md5_hash = ?1 AND beatmap_id < 0 LIMIT 1",
                params![md5_hash.trim()],
                |r| r.get(0),
            )
            .optional()?;
        let Some(old_id) = old_id_opt else {
            return Ok(None);
        };

        let tx = conn.transaction()?;
        let canonical_exists: bool = tx
            .query_row(
                "SELECT 1 FROM beatmaps WHERE beatmap_id = ?1 LIMIT 1",
                params![canonical_beatmap_id],
                |r| r.get::<_, i64>(0),
            )
            .optional()?
            .is_some();

        let set_id_val = canonical_beatmapset_id.unwrap_or(0);
        let status_val = ranked_status.unwrap_or("");

        if canonical_exists {
            let status_expr = Self::merge_ranked_status_sql("ranked_status", "?4");
            let update_sql = format!(
                "UPDATE beatmaps
                 SET in_lazer_library = MAX(in_lazer_library, COALESCE((SELECT in_lazer_library FROM beatmaps WHERE beatmap_id = ?2), 0)),
                     beatmapset_id = CASE WHEN ?3 > 0 THEN ?3 ELSE beatmapset_id END,
                     ranked_status = {status_expr},
                     sha256_hash = CASE WHEN sha256_hash = '' THEN COALESCE((SELECT sha256_hash FROM beatmaps WHERE beatmap_id = ?2), '') ELSE sha256_hash END,
                     md5_hash = CASE WHEN md5_hash = '' THEN ?5 ELSE md5_hash END,
                     osu_file_path = CASE WHEN osu_file_path = '' THEN COALESCE((SELECT osu_file_path FROM beatmaps WHERE beatmap_id = ?2), '') ELSE osu_file_path END
                 WHERE beatmap_id = ?1"
            );
            tx.execute(
                &update_sql,
                params![canonical_beatmap_id, old_id, set_id_val, status_val, md5_hash.trim()],
            )?;
            tx.execute(
                "INSERT OR IGNORE INTO beatmap_metrics_by_rate (
                    beatmap_id, rate_pct, is_ranked_rate, rosu_sr,
                    rosu_pp_92, rosu_pp_94, rosu_pp_95, rosu_pp_96, rosu_pp_97, rosu_pp_98, rosu_pp_99,
                    is_vibro_at_rate, max_combo, n_objects, n_hold_notes, is_convert
                 )
                 SELECT ?1, rate_pct, is_ranked_rate, rosu_sr,
                        rosu_pp_92, rosu_pp_94, rosu_pp_95, rosu_pp_96, rosu_pp_97, rosu_pp_98, rosu_pp_99,
                        is_vibro_at_rate, max_combo, n_objects, n_hold_notes, is_convert
                 FROM beatmap_metrics_by_rate WHERE beatmap_id = ?2",
                params![canonical_beatmap_id, old_id],
            )?;
            tx.execute(
                "DELETE FROM beatmap_metrics_by_rate WHERE beatmap_id = ?1",
                params![old_id],
            )?;
            tx.execute(
                "DELETE FROM beatmap_analysis_cache WHERE beatmap_id = ?1",
                params![old_id],
            )?;
            tx.execute(
                "INSERT OR IGNORE INTO played_or_dismissed (beatmap_id, beatmapset_id, reason, created_at)
                 SELECT ?1, beatmapset_id, reason, created_at FROM played_or_dismissed WHERE beatmap_id = ?2",
                params![canonical_beatmap_id, old_id],
            )?;
            tx.execute(
                "DELETE FROM played_or_dismissed WHERE beatmap_id = ?1",
                params![old_id],
            )?;
            tx.execute(
                "INSERT OR IGNORE INTO saved_queue (beatmap_id, beatmapset_id, map_json, added_at)
                 SELECT ?1, beatmapset_id, map_json, added_at FROM saved_queue WHERE beatmap_id = ?2",
                params![canonical_beatmap_id, old_id],
            )?;
            tx.execute(
                "DELETE FROM saved_queue WHERE beatmap_id = ?1",
                params![old_id],
            )?;
            tx.execute(
                "INSERT OR IGNORE INTO dan_estimates_cache (
                    beatmap_id, rate_pct, family, display_name, raw_dan, confidence,
                    rice_raw_dan, rice_display_name, ln_raw_dan, ln_display_name,
                    is_hybrid, primary_tile, tiles_json, msd_json, ln_ratio
                 )
                 SELECT ?1, rate_pct, family, display_name, raw_dan, confidence,
                        rice_raw_dan, rice_display_name, ln_raw_dan, ln_display_name,
                        is_hybrid, primary_tile, tiles_json, msd_json, ln_ratio
                 FROM dan_estimates_cache WHERE beatmap_id = ?2",
                params![canonical_beatmap_id, old_id],
            )?;
            tx.execute(
                "DELETE FROM dan_estimates_cache WHERE beatmap_id = ?1",
                params![old_id],
            )?;
            tx.execute(
                "DELETE FROM beatmaps WHERE beatmap_id = ?1",
                params![old_id],
            )?;
        } else {
            let status_expr = Self::merge_ranked_status_sql("ranked_status", "?4");
            let update_sql = format!(
                "UPDATE beatmaps
                 SET beatmap_id = ?1,
                     beatmapset_id = CASE WHEN ?3 > 0 THEN ?3 ELSE beatmapset_id END,
                     ranked_status = {status_expr}
                 WHERE beatmap_id = ?2"
            );
            tx.execute(
                &update_sql,
                params![canonical_beatmap_id, old_id, set_id_val, status_val],
            )?;
            tx.execute(
                "UPDATE beatmap_metrics_by_rate SET beatmap_id = ?1 WHERE beatmap_id = ?2",
                params![canonical_beatmap_id, old_id],
            )?;
            tx.execute(
                "UPDATE beatmap_analysis_cache SET beatmap_id = ?1 WHERE beatmap_id = ?2",
                params![canonical_beatmap_id, old_id],
            )?;
            tx.execute(
                "INSERT OR IGNORE INTO played_or_dismissed (beatmap_id, beatmapset_id, reason, created_at)
                 SELECT ?1, beatmapset_id, reason, created_at FROM played_or_dismissed WHERE beatmap_id = ?2",
                params![canonical_beatmap_id, old_id],
            )?;
            tx.execute(
                "DELETE FROM played_or_dismissed WHERE beatmap_id = ?1",
                params![old_id],
            )?;
            tx.execute(
                "INSERT OR IGNORE INTO saved_queue (beatmap_id, beatmapset_id, map_json, added_at)
                 SELECT ?1, beatmapset_id, map_json, added_at FROM saved_queue WHERE beatmap_id = ?2",
                params![canonical_beatmap_id, old_id],
            )?;
            tx.execute(
                "DELETE FROM saved_queue WHERE beatmap_id = ?1",
                params![old_id],
            )?;
            tx.execute(
                "INSERT OR IGNORE INTO dan_estimates_cache (
                    beatmap_id, rate_pct, family, display_name, raw_dan, confidence,
                    rice_raw_dan, rice_display_name, ln_raw_dan, ln_display_name,
                    is_hybrid, primary_tile, tiles_json, msd_json, ln_ratio
                 )
                 SELECT ?1, rate_pct, family, display_name, raw_dan, confidence,
                        rice_raw_dan, rice_display_name, ln_raw_dan, ln_display_name,
                        is_hybrid, primary_tile, tiles_json, msd_json, ln_ratio
                 FROM dan_estimates_cache WHERE beatmap_id = ?2",
                params![canonical_beatmap_id, old_id],
            )?;
            tx.execute(
                "DELETE FROM dan_estimates_cache WHERE beatmap_id = ?1",
                params![old_id],
            )?;
        }

        tx.execute(
            "UPDATE lucky_runs SET beatmap_id = ?1 WHERE beatmap_id = ?2",
            params![canonical_beatmap_id, old_id],
        )?;
        tx.execute(
            "UPDATE player_scores SET beatmap_id = ?1 WHERE beatmap_id = ?2",
            params![canonical_beatmap_id, old_id],
        )?;
        tx.commit()?;
        Ok(Some(old_id))
    }

    pub fn upsert_light_cache_meta(&self, item: &CachedMapAnalysis) -> SqlResult<()> {
        let profile_json = serde_json::to_string(&item.density_profile).unwrap_or_else(|_| "[]".into());
        let now = chrono::Utc::now().timestamp();
        let status_expr = Self::merge_ranked_status_sql("beatmap_analysis_cache.status", "excluded.status");
        let sql = format!(
            "INSERT INTO beatmap_analysis_cache (
                beatmap_id, beatmapset_id, title, artist, version, creator, status, star_rating, bpm,
                total_length, hit_length, genre_id, genre_name, language_id, language_name, tags,
                favourite_count, play_count, avg_nps, peak_nps, ln_percent, chordjack_score,
                speedjack_score, stream_score, tech_score, style_label, density_profile, analyzed_at, parser_version
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22,?23,?24,?25,?26,?27,?28,?29)
             ON CONFLICT(beatmap_id) DO UPDATE SET
                beatmapset_id = CASE WHEN excluded.beatmapset_id > 0 THEN excluded.beatmapset_id ELSE beatmap_analysis_cache.beatmapset_id END,
                title = CASE WHEN excluded.title != '' THEN excluded.title ELSE beatmap_analysis_cache.title END,
                artist = CASE WHEN excluded.artist != '' THEN excluded.artist ELSE beatmap_analysis_cache.artist END,
                version = CASE WHEN excluded.version != '' THEN excluded.version ELSE beatmap_analysis_cache.version END,
                creator = CASE WHEN excluded.creator != '' THEN excluded.creator ELSE beatmap_analysis_cache.creator END,
                status = {status_expr},
                star_rating = CASE WHEN excluded.star_rating > 0.0 THEN excluded.star_rating ELSE beatmap_analysis_cache.star_rating END,
                bpm = CASE WHEN excluded.bpm > 0.0 THEN excluded.bpm ELSE beatmap_analysis_cache.bpm END,
                genre_name = CASE WHEN excluded.genre_name != '' THEN excluded.genre_name ELSE beatmap_analysis_cache.genre_name END,
                language_name = CASE WHEN excluded.language_name != '' THEN excluded.language_name ELSE beatmap_analysis_cache.language_name END,
                tags = CASE WHEN excluded.tags != '' THEN excluded.tags ELSE beatmap_analysis_cache.tags END,
                favourite_count = MAX(beatmap_analysis_cache.favourite_count, excluded.favourite_count),
                play_count = MAX(beatmap_analysis_cache.play_count, excluded.play_count),
                avg_nps = excluded.avg_nps,
                peak_nps = excluded.peak_nps,
                ln_percent = excluded.ln_percent,
                chordjack_score = excluded.chordjack_score,
                speedjack_score = excluded.speedjack_score,
                stream_score = excluded.stream_score,
                tech_score = excluded.tech_score,
                style_label = excluded.style_label,
                density_profile = excluded.density_profile,
                analyzed_at = excluded.analyzed_at,
                parser_version = excluded.parser_version"
        );
        let conn = self.conn.lock().unwrap();
        conn.execute(
            &sql,
            params![
                item.beatmap_id,
                item.beatmapset_id,
                item.title,
                item.artist,
                item.version,
                item.creator,
                item.status,
                item.star_rating,
                item.bpm,
                item.total_length,
                item.hit_length,
                item.genre_id,
                item.genre_name,
                item.language_id,
                item.language_name,
                item.tags,
                item.favourite_count,
                item.play_count,
                item.avg_nps,
                item.peak_nps,
                item.ln_percent,
                item.chordjack_score,
                item.speedjack_score,
                item.stream_score,
                item.tech_score,
                item.style_label,
                profile_json,
                now,
                PARSER_VERSION
            ],
        )?;
        Ok(())
    }

    pub fn get_beatmap(&self, beatmap_id: i64) -> SqlResult<Option<BeatmapRecord>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT beatmap_id, beatmapset_id, key_count, ranked_status, total_notes, ln_count, ln_ratio,
                    drain_sec, bpm_mode, bpm_max, sv_change_count, sv_multiplier_std, has_bpm_gimmick,
                    p50_nps, p90_nps, max_nps, active_drain_sec, active_drain_ratio, max_cont_sec,
                    half_split_ratio, is_stamina_trap, dominant_style, style_tags_json, is_vibro_base,
                    in_lazer_library, sha256_hash, md5_hash, osu_file_path, indexed_at
             FROM beatmaps WHERE beatmap_id = ?1",
            params![beatmap_id],
            Self::map_beatmap_row,
        )
        .optional()
    }

    pub fn list_beatmaps(&self) -> SqlResult<Vec<BeatmapRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT beatmap_id, beatmapset_id, key_count, ranked_status, total_notes, ln_count, ln_ratio,
                    drain_sec, bpm_mode, bpm_max, sv_change_count, sv_multiplier_std, has_bpm_gimmick,
                    p50_nps, p90_nps, max_nps, active_drain_sec, active_drain_ratio, max_cont_sec,
                    half_split_ratio, is_stamina_trap, dominant_style, style_tags_json, is_vibro_base,
                    in_lazer_library, sha256_hash, md5_hash, osu_file_path, indexed_at
             FROM beatmaps",
        )?;
        let rows = stmt.query_map([], Self::map_beatmap_row)?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    fn map_beatmap_row(row: &rusqlite::Row<'_>) -> SqlResult<BeatmapRecord> {
        Ok(BeatmapRecord {
            beatmap_id: row.get(0)?,
            beatmapset_id: row.get(1)?,
            key_count: row.get(2)?,
            ranked_status: row.get(3)?,
            total_notes: row.get(4)?,
            ln_count: row.get(5)?,
            ln_ratio: row.get(6)?,
            drain_sec: row.get(7)?,
            bpm_mode: row.get(8)?,
            bpm_max: row.get(9)?,
            sv_change_count: row.get(10)?,
            sv_multiplier_std: row.get(11)?,
            has_bpm_gimmick: row.get::<_, i64>(12)? != 0,
            p50_nps: row.get(13)?,
            p90_nps: row.get(14)?,
            max_nps: row.get(15)?,
            active_drain_sec: row.get(16)?,
            active_drain_ratio: row.get(17)?,
            max_cont_sec: row.get(18)?,
            half_split_ratio: row.get(19)?,
            is_stamina_trap: row.get::<_, i64>(20)? != 0,
            dominant_style: row.get(21)?,
            style_tags_json: row.get(22)?,
            is_vibro_base: row.get::<_, i64>(23)? != 0,
            in_lazer_library: row.get::<_, i64>(24)? != 0,
            sha256_hash: row.get(25)?,
            md5_hash: row.get(26)?,
            osu_file_path: row.get(27)?,
            indexed_at: row.get(28)?,
        })
    }

    pub fn upsert_beatmap_rate_metrics(&self, rec: &BeatmapRateMetricsRecord) -> SqlResult<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO beatmap_metrics_by_rate (
                beatmap_id, rate_pct, is_ranked_rate, rosu_sr,
                rosu_pp_92, rosu_pp_94, rosu_pp_95, rosu_pp_96, rosu_pp_97, rosu_pp_98, rosu_pp_99,
                is_vibro_at_rate, max_combo, n_objects, n_hold_notes, is_convert
            ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)
            ON CONFLICT(beatmap_id, rate_pct) DO UPDATE SET
                is_ranked_rate = excluded.is_ranked_rate,
                rosu_sr = excluded.rosu_sr,
                rosu_pp_92 = excluded.rosu_pp_92,
                rosu_pp_94 = excluded.rosu_pp_94,
                rosu_pp_95 = excluded.rosu_pp_95,
                rosu_pp_96 = excluded.rosu_pp_96,
                rosu_pp_97 = excluded.rosu_pp_97,
                rosu_pp_98 = excluded.rosu_pp_98,
                rosu_pp_99 = excluded.rosu_pp_99,
                is_vibro_at_rate = excluded.is_vibro_at_rate,
                max_combo = excluded.max_combo,
                n_objects = excluded.n_objects,
                n_hold_notes = excluded.n_hold_notes,
                is_convert = excluded.is_convert",
            params![
                rec.beatmap_id,
                rec.rate_pct,
                if rec.is_ranked_rate { 1 } else { 0 },
                rec.rosu_sr,
                rec.rosu_pp_92,
                rec.rosu_pp_94,
                rec.rosu_pp_95,
                rec.rosu_pp_96,
                rec.rosu_pp_97,
                rec.rosu_pp_98,
                rec.rosu_pp_99,
                if rec.is_vibro_at_rate { 1 } else { 0 },
                rec.max_combo,
                rec.n_objects,
                rec.n_hold_notes,
                if rec.is_convert { 1 } else { 0 }
            ],
        )?;
        Ok(())
    }

    pub fn get_beatmap_rate_metrics(
        &self,
        beatmap_id: i64,
        rate_pct: i32,
    ) -> SqlResult<Option<BeatmapRateMetricsRecord>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT beatmap_id, rate_pct, is_ranked_rate, rosu_sr,
                    rosu_pp_92, rosu_pp_94, rosu_pp_95, rosu_pp_96, rosu_pp_97, rosu_pp_98, rosu_pp_99,
                    is_vibro_at_rate, max_combo, n_objects, n_hold_notes, is_convert
             FROM beatmap_metrics_by_rate WHERE beatmap_id = ?1 AND rate_pct = ?2",
            params![beatmap_id, rate_pct],
            |row| {
                Ok(BeatmapRateMetricsRecord {
                    beatmap_id: row.get(0)?,
                    rate_pct: row.get(1)?,
                    is_ranked_rate: row.get::<_, i64>(2)? != 0,
                    rosu_sr: row.get(3)?,
                    rosu_pp_92: row.get(4)?,
                    rosu_pp_94: row.get(5)?,
                    rosu_pp_95: row.get(6)?,
                    rosu_pp_96: row.get(7)?,
                    rosu_pp_97: row.get(8)?,
                    rosu_pp_98: row.get(9)?,
                    rosu_pp_99: row.get(10)?,
                    is_vibro_at_rate: row.get::<_, i64>(11)? != 0,
                    max_combo: row.get(12)?,
                    n_objects: row.get(13)?,
                    n_hold_notes: row.get(14)?,
                    is_convert: row.get::<_, i64>(15)? != 0,
                })
            },
        )
        .optional()
    }

    pub fn replace_top100_scores(&self, scores: &[PlayerScoreRecord]) -> SqlResult<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute("UPDATE player_scores SET is_top100 = 0 WHERE is_top100 = 1", [])?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO player_scores (
                    score_id, beatmap_id, is_lazer, passed, mods_json, rate_pct,
                    n320, n300, n200, n100, n50, n_miss, acc_305, acc_320,
                    pp_official, played_at, is_top100
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, 1)
                ON CONFLICT(score_id) DO UPDATE SET
                    beatmap_id = excluded.beatmap_id,
                    is_lazer = excluded.is_lazer,
                    passed = excluded.passed,
                    mods_json = excluded.mods_json,
                    rate_pct = excluded.rate_pct,
                    n320 = excluded.n320,
                    n300 = excluded.n300,
                    n200 = excluded.n200,
                    n100 = excluded.n100,
                    n50 = excluded.n50,
                    n_miss = excluded.n_miss,
                    acc_305 = excluded.acc_305,
                    acc_320 = excluded.acc_320,
                    pp_official = excluded.pp_official,
                    played_at = excluded.played_at,
                    is_top100 = 1",
            )?;
            for s in scores {
                stmt.execute(params![
                    s.score_id,
                    s.beatmap_id,
                    if s.is_lazer { 1 } else { 0 },
                    if s.passed { 1 } else { 0 },
                    s.mods_json,
                    s.rate_pct,
                    s.n320,
                    s.n300,
                    s.n200,
                    s.n100,
                    s.n50,
                    s.n_miss,
                    s.acc_305,
                    s.acc_320,
                    s.pp_official,
                    s.played_at,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn upsert_recent_scores(&self, scores: &[PlayerScoreRecord]) -> SqlResult<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO player_scores (
                    score_id, beatmap_id, is_lazer, passed, mods_json, rate_pct,
                    n320, n300, n200, n100, n50, n_miss, acc_305, acc_320,
                    pp_official, played_at, is_top100
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16, ?17)
                ON CONFLICT(score_id) DO UPDATE SET
                    beatmap_id = excluded.beatmap_id,
                    is_lazer = excluded.is_lazer,
                    passed = excluded.passed,
                    mods_json = excluded.mods_json,
                    rate_pct = excluded.rate_pct,
                    n320 = excluded.n320,
                    n300 = excluded.n300,
                    n200 = excluded.n200,
                    n100 = excluded.n100,
                    n50 = excluded.n50,
                    n_miss = excluded.n_miss,
                    acc_305 = excluded.acc_305,
                    acc_320 = excluded.acc_320,
                    pp_official = COALESCE(excluded.pp_official, player_scores.pp_official),
                    played_at = excluded.played_at,
                    is_top100 = MAX(player_scores.is_top100, excluded.is_top100)",
            )?;
            for s in scores {
                stmt.execute(params![
                    s.score_id,
                    s.beatmap_id,
                    if s.is_lazer { 1 } else { 0 },
                    if s.passed { 1 } else { 0 },
                    s.mods_json,
                    s.rate_pct,
                    s.n320,
                    s.n300,
                    s.n200,
                    s.n100,
                    s.n50,
                    s.n_miss,
                    s.acc_305,
                    s.acc_320,
                    s.pp_official,
                    s.played_at,
                    if s.is_top100 { 1 } else { 0 },
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn update_player_score_beatmapset_ids(&self, pairs: &[(i64, i64)]) -> SqlResult<()> {
        if pairs.is_empty() {
            return Ok(());
        }
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "UPDATE player_scores SET beatmapset_id = ?2 WHERE score_id = ?1 AND beatmapset_id = 0",
            )?;
            for &(score_id, beatmapset_id) in pairs {
                if score_id != 0 && beatmapset_id > 0 {
                    stmt.execute(params![score_id, beatmapset_id])?;
                }
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn get_missing_top100_beatmap_info(&self) -> SqlResult<Vec<(i64, i64, i32)>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT ps.beatmap_id,
                    COALESCE(
                        NULLIF(ps.beatmapset_id, 0),
                        (SELECT pod.beatmapset_id FROM played_or_dismissed pod WHERE pod.beatmap_id = ps.beatmap_id LIMIT 1),
                        (SELECT c.beatmapset_id FROM beatmap_analysis_cache c WHERE c.beatmap_id = ps.beatmap_id LIMIT 1),
                        0
                    ) AS set_id,
                    ps.rate_pct
             FROM player_scores ps
             LEFT JOIN beatmaps b ON b.beatmap_id = ps.beatmap_id
             WHERE ps.is_top100 = 1
               AND (b.beatmap_id IS NULL OR b.osu_file_path = '' OR b.in_lazer_library = 0)
             ORDER BY ps.pp_official DESC",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, i32>(2)?)))?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn list_player_scores(&self) -> SqlResult<Vec<PlayerScoreRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT score_id, beatmap_id, is_lazer, passed, mods_json, rate_pct,
                    n320, n300, n200, n100, n50, n_miss, acc_305, acc_320,
                    pp_official, played_at, is_top100
             FROM player_scores ORDER BY played_at DESC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(PlayerScoreRecord {
                score_id: row.get(0)?,
                beatmap_id: row.get(1)?,
                is_lazer: row.get::<_, i64>(2)? != 0,
                passed: row.get::<_, i64>(3)? != 0,
                mods_json: row.get(4)?,
                rate_pct: row.get(5)?,
                n320: row.get(6)?,
                n300: row.get(7)?,
                n200: row.get(8)?,
                n100: row.get(9)?,
                n50: row.get(10)?,
                n_miss: row.get(11)?,
                acc_305: row.get(12)?,
                acc_320: row.get(13)?,
                pp_official: row.get(14)?,
                played_at: row.get(15)?,
                is_top100: row.get::<_, i64>(16)? != 0,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn replace_skill_profiles(&self, profiles: &[SkillProfileRecord]) -> SqlResult<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO skill_profile (
                    skill_name, comfort_level, comfort_bpm, median_acc_305,
                    misses_per_1k, sample_count, is_estimated, updated_at
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8)
                ON CONFLICT(skill_name) DO UPDATE SET
                    comfort_level = excluded.comfort_level,
                    comfort_bpm = excluded.comfort_bpm,
                    median_acc_305 = excluded.median_acc_305,
                    misses_per_1k = excluded.misses_per_1k,
                    sample_count = excluded.sample_count,
                    is_estimated = excluded.is_estimated,
                    updated_at = excluded.updated_at",
            )?;
            for p in profiles {
                stmt.execute(params![
                    p.skill_name,
                    p.comfort_level,
                    p.comfort_bpm,
                    p.median_acc_305,
                    p.misses_per_1k,
                    p.sample_count,
                    if p.is_estimated { 1 } else { 0 },
                    p.updated_at,
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn list_skill_profiles(&self) -> SqlResult<Vec<SkillProfileRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT skill_name, comfort_level, comfort_bpm, median_acc_305,
                    misses_per_1k, sample_count, is_estimated, updated_at
             FROM skill_profile ORDER BY skill_name ASC",
        )?;
        let rows = stmt.query_map([], |row| {
            Ok(SkillProfileRecord {
                skill_name: row.get(0)?,
                comfort_level: row.get(1)?,
                comfort_bpm: row.get(2)?,
                median_acc_305: row.get(3)?,
                misses_per_1k: row.get(4)?,
                sample_count: row.get(5)?,
                is_estimated: row.get::<_, i64>(6)? != 0,
                updated_at: row.get(7)?,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn count_beatmaps(&self) -> SqlResult<i64> {
        let conn = self.conn.lock().unwrap();
        conn.query_row("SELECT COUNT(*) FROM beatmaps WHERE key_count = 4", [], |r| r.get(0))
    }

    pub fn list_beatmap_rate_metrics_for_map(
        &self,
        beatmap_id: i64,
    ) -> SqlResult<Vec<BeatmapRateMetricsRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT beatmap_id, rate_pct, is_ranked_rate, rosu_sr,
                    rosu_pp_92, rosu_pp_94, rosu_pp_95, rosu_pp_96, rosu_pp_97, rosu_pp_98, rosu_pp_99,
                    is_vibro_at_rate, max_combo, n_objects, n_hold_notes, is_convert
             FROM beatmap_metrics_by_rate WHERE beatmap_id = ?1 ORDER BY rate_pct ASC",
        )?;
        let rows = stmt.query_map(params![beatmap_id], Self::map_rate_metrics_row)?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn list_all_beatmap_rate_metrics(&self) -> SqlResult<Vec<BeatmapRateMetricsRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT beatmap_id, rate_pct, is_ranked_rate, rosu_sr,
                    rosu_pp_92, rosu_pp_94, rosu_pp_95, rosu_pp_96, rosu_pp_97, rosu_pp_98, rosu_pp_99,
                    is_vibro_at_rate, max_combo, n_objects, n_hold_notes, is_convert
             FROM beatmap_metrics_by_rate",
        )?;
        let rows = stmt.query_map([], Self::map_rate_metrics_row)?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    /// Returns ONLY public 4K Ranked/Approved/Loved beatmaps and their rate metrics,
    /// with `in_lazer_library = false` and `osu_file_path = ""` (zero user paths or scores).
    pub fn export_public_seed_records(
        &self,
    ) -> SqlResult<(Vec<BeatmapRecord>, Vec<BeatmapRateMetricsRecord>)> {
        let beatmaps: Vec<BeatmapRecord> = self
            .list_beatmaps()?
            .into_iter()
            .filter(|b| {
                b.key_count == 4
                    && b.beatmap_id > 0
                    && matches!(
                        b.ranked_status.trim().to_ascii_lowercase().as_str(),
                        "ranked" | "approved" | "loved" | "1" | "2" | "4"
                    )
            })
            .map(|mut b| {
                b.in_lazer_library = false;
                b.osu_file_path.clear();
                b
            })
            .collect();
        let allowed_ids: HashSet<i64> = beatmaps.iter().map(|b| b.beatmap_id).collect();
        let metrics: Vec<BeatmapRateMetricsRecord> = self
            .list_all_beatmap_rate_metrics()?
            .into_iter()
            .filter(|m| allowed_ids.contains(&m.beatmap_id))
            .collect();
        Ok((beatmaps, metrics))
    }

    /// One-time automatic import of the embedded 4K seed pack when `beatmaps` is empty
    /// or has fewer than 50 ranked/approved/loved maps. Never overwrites existing player maps.
    pub fn import_embedded_seed_pack_if_needed(&self) -> SqlResult<usize> {
        let mut conn = self.conn.lock().unwrap();
        let ranked_count: i64 = conn.query_row(
            "SELECT COUNT(*) FROM beatmaps
             WHERE LOWER(ranked_status) IN ('ranked', 'approved', 'loved', '1', '2', '4')",
            [],
            |r| r.get(0),
        )?;
        if ranked_count >= 50 {
            return Ok(0);
        }

        let mut decoder = GzDecoder::new(EMBEDDED_SEED_4K_GZ);
        let mut json_bytes = Vec::new();
        if decoder.read_to_end(&mut json_bytes).is_err() {
            return Ok(0);
        }
        let Ok(payload) = serde_json::from_slice::<SeedPackPayload>(&json_bytes) else {
            return Ok(0);
        };

        let tx = conn.transaction()?;
        let mut inserted = 0usize;
        {
            let mut bm_stmt = tx.prepare(
                "INSERT OR IGNORE INTO beatmaps (
                    beatmap_id, beatmapset_id, key_count, ranked_status, total_notes, ln_count, ln_ratio,
                    drain_sec, bpm_mode, bpm_max, sv_change_count, sv_multiplier_std, has_bpm_gimmick,
                    p50_nps, p90_nps, max_nps, active_drain_sec, active_drain_ratio, max_cont_sec,
                    half_split_ratio, is_stamina_trap, dominant_style, style_tags_json, is_vibro_base,
                    in_lazer_library, sha256_hash, md5_hash, osu_file_path, indexed_at
                ) VALUES (
                    ?1, ?2, ?3, ?4, ?5, ?6, ?7,
                    ?8, ?9, ?10, ?11, ?12, ?13,
                    ?14, ?15, ?16, ?17, ?18, ?19,
                    ?20, ?21, ?22, ?23, ?24,
                    0, ?25, ?26, '', ?27
                )",
            )?;
            for rec in &payload.beatmaps {
                let changed = bm_stmt.execute(params![
                    rec.beatmap_id,
                    rec.beatmapset_id,
                    rec.key_count,
                    rec.ranked_status,
                    rec.total_notes,
                    rec.ln_count,
                    rec.ln_ratio,
                    rec.drain_sec,
                    rec.bpm_mode,
                    rec.bpm_max,
                    rec.sv_change_count,
                    rec.sv_multiplier_std,
                    if rec.has_bpm_gimmick { 1 } else { 0 },
                    rec.p50_nps,
                    rec.p90_nps,
                    rec.max_nps,
                    rec.active_drain_sec,
                    rec.active_drain_ratio,
                    rec.max_cont_sec,
                    rec.half_split_ratio,
                    if rec.is_stamina_trap { 1 } else { 0 },
                    rec.dominant_style,
                    rec.style_tags_json,
                    if rec.is_vibro_base { 1 } else { 0 },
                    rec.sha256_hash,
                    rec.md5_hash,
                    rec.indexed_at,
                ])?;
                if changed > 0 {
                    inserted += 1;
                }
            }

            let mut m_stmt = tx.prepare(
                "INSERT OR IGNORE INTO beatmap_metrics_by_rate (
                    beatmap_id, rate_pct, is_ranked_rate, rosu_sr,
                    rosu_pp_92, rosu_pp_94, rosu_pp_95, rosu_pp_96, rosu_pp_97, rosu_pp_98, rosu_pp_99,
                    is_vibro_at_rate, max_combo, n_objects, n_hold_notes, is_convert
                ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15, ?16)",
            )?;
            for m in &payload.rate_metrics {
                m_stmt.execute(params![
                    m.beatmap_id,
                    m.rate_pct,
                    if m.is_ranked_rate { 1 } else { 0 },
                    m.rosu_sr,
                    m.rosu_pp_92,
                    m.rosu_pp_94,
                    m.rosu_pp_95,
                    m.rosu_pp_96,
                    m.rosu_pp_97,
                    m.rosu_pp_98,
                    m.rosu_pp_99,
                    if m.is_vibro_at_rate { 1 } else { 0 },
                    m.max_combo,
                    m.n_objects,
                    m.n_hold_notes,
                    if m.is_convert { 1 } else { 0 },
                ])?;
            }
        }
        tx.commit()?;
        Ok(inserted)
    }

    fn map_rate_metrics_row(row: &rusqlite::Row<'_>) -> SqlResult<BeatmapRateMetricsRecord> {
        Ok(BeatmapRateMetricsRecord {
            beatmap_id: row.get(0)?,
            rate_pct: row.get(1)?,
            is_ranked_rate: row.get::<_, i64>(2)? != 0,
            rosu_sr: row.get(3)?,
            rosu_pp_92: row.get(4)?,
            rosu_pp_94: row.get(5)?,
            rosu_pp_95: row.get(6)?,
            rosu_pp_96: row.get(7)?,
            rosu_pp_97: row.get(8)?,
            rosu_pp_98: row.get(9)?,
            rosu_pp_99: row.get(10)?,
            is_vibro_at_rate: row.get::<_, i64>(11)? != 0,
            max_combo: row.get(12)?,
            n_objects: row.get(13)?,
            n_hold_notes: row.get(14)?,
            is_convert: row.get::<_, i64>(15)? != 0,
        })
    }

    fn map_joined_beatmap_metrics_row(row: &rusqlite::Row<'_>) -> SqlResult<BeatmapWithMetrics> {
        let beatmap = Self::map_beatmap_row(row)?;
        let metrics = BeatmapRateMetricsRecord {
            beatmap_id: row.get(29)?,
            rate_pct: row.get(30)?,
            is_ranked_rate: row.get::<_, i64>(31)? != 0,
            rosu_sr: row.get(32)?,
            rosu_pp_92: row.get(33)?,
            rosu_pp_94: row.get(34)?,
            rosu_pp_95: row.get(35)?,
            rosu_pp_96: row.get(36)?,
            rosu_pp_97: row.get(37)?,
            rosu_pp_98: row.get(38)?,
            rosu_pp_99: row.get(39)?,
            is_vibro_at_rate: row.get::<_, i64>(40)? != 0,
            max_combo: row.get(41)?,
            n_objects: row.get(42)?,
            n_hold_notes: row.get(43)?,
            is_convert: row.get::<_, i64>(44)? != 0,
        };
        let title_opt: Option<String> = row.get(45)?;
        let meta = title_opt.map(|title| {
            let density_str: String = row.get::<_, Option<String>>(56).unwrap_or(None).unwrap_or_default();
            BeatmapCacheMeta {
                title,
                artist: row.get::<_, Option<String>>(46).unwrap_or(None).unwrap_or_default(),
                version: row.get::<_, Option<String>>(47).unwrap_or(None).unwrap_or_default(),
                creator: row.get::<_, Option<String>>(48).unwrap_or(None).unwrap_or_default(),
                genre_name: row.get::<_, Option<String>>(49).unwrap_or(None).unwrap_or_default(),
                language_name: row.get::<_, Option<String>>(50).unwrap_or(None).unwrap_or_default(),
                tags: row.get::<_, Option<String>>(51).unwrap_or(None).unwrap_or_default(),
                favourite_count: row.get::<_, Option<i64>>(52).unwrap_or(None).unwrap_or(0),
                play_count: row.get::<_, Option<i64>>(53).unwrap_or(None).unwrap_or(0),
                chordjack_score: row.get::<_, Option<f64>>(54).unwrap_or(None).unwrap_or(0.0),
                speedjack_score: row.get::<_, Option<f64>>(55).unwrap_or(None).unwrap_or(0.0),
                density_profile: serde_json::from_str(&density_str).unwrap_or_default(),
            }
        });
        let peer_count: i64 = row.get::<_, Option<i64>>(57).unwrap_or(None).unwrap_or(0);
        Ok(BeatmapWithMetrics {
            beatmap,
            metrics,
            meta,
            peer_count,
            dan_label: None,
        })
    }

    const JOINED_BEATMAP_SELECT: &'static str = "
        SELECT b.beatmap_id, b.beatmapset_id, b.key_count, b.ranked_status, b.total_notes, b.ln_count, b.ln_ratio,
               b.drain_sec, b.bpm_mode, b.bpm_max, b.sv_change_count, b.sv_multiplier_std, b.has_bpm_gimmick,
               b.p50_nps, b.p90_nps, b.max_nps, b.active_drain_sec, b.active_drain_ratio, b.max_cont_sec,
               b.half_split_ratio, b.is_stamina_trap, b.dominant_style, b.style_tags_json, b.is_vibro_base,
               b.in_lazer_library, b.sha256_hash, b.md5_hash, b.osu_file_path, b.indexed_at,
               m.beatmap_id, m.rate_pct, m.is_ranked_rate, m.rosu_sr,
               m.rosu_pp_92, m.rosu_pp_94, m.rosu_pp_95, m.rosu_pp_96, m.rosu_pp_97, m.rosu_pp_98, m.rosu_pp_99,
               m.is_vibro_at_rate, m.max_combo, m.n_objects, m.n_hold_notes, m.is_convert,
               c.title, c.artist, c.version, c.creator, c.genre_name, c.language_name, c.tags,
               c.favourite_count, c.play_count, c.chordjack_score, c.speedjack_score, c.density_profile,
               COALESCE((SELECT MAX(p.peer_count) FROM peer_beatmap_popularity p WHERE p.beatmap_id = b.beatmap_id AND p.rate_pct = m.rate_pct), 0) AS peer_count
        FROM beatmaps b
        JOIN beatmap_metrics_by_rate m ON m.beatmap_id = b.beatmap_id
        LEFT JOIN beatmap_analysis_cache c ON c.beatmap_id = b.beatmap_id
    ";

    /// Query PP Farm candidates directly in SQL so `only_new_unplayed` filters BEFORE `LIMIT`.
    pub fn query_pp_farm_candidates(
        &self,
        only_new_unplayed: bool,
        include_stamina_traps: bool,
        limit: usize,
    ) -> SqlResult<Vec<BeatmapWithMetrics>> {
        self.query_pp_farm_candidates_filtered(only_new_unplayed, include_stamina_traps, None, limit)
    }

    pub fn query_pp_farm_candidates_filtered(
        &self,
        only_new_unplayed: bool,
        include_stamina_traps: bool,
        max_ln_percent: Option<f64>,
        limit: usize,
    ) -> SqlResult<Vec<BeatmapWithMetrics>> {
        self.query_pp_farm_candidates_in_window(
            only_new_unplayed,
            include_stamina_traps,
            max_ln_percent,
            None,
            None,
            limit,
        )
    }

    /// Reusable SQL predicate (uses table alias `b`) excluding downloaded, played,
    /// and any sibling diff belonging to the same `beatmapset_id > 0` (excluding `manual_skip`).
    const NOT_OWNED_OR_PLAYED_SQL: &'static str = "(
        b.in_lazer_library = 0
        AND NOT EXISTS (
            SELECT 1 FROM player_scores ps WHERE ps.beatmap_id = b.beatmap_id
        )
        AND (
            b.beatmapset_id <= 0 OR (
                NOT EXISTS (
                    SELECT 1 FROM beatmaps b2
                    WHERE b2.beatmapset_id = b.beatmapset_id
                      AND b2.in_lazer_library = 1
                )
                AND NOT EXISTS (
                    SELECT 1 FROM player_scores ps2
                    WHERE ps2.beatmapset_id = b.beatmapset_id
                )
                AND NOT EXISTS (
                    SELECT 1 FROM player_scores ps3
                    JOIN beatmaps b3 ON b3.beatmap_id = ps3.beatmap_id
                    WHERE b3.beatmapset_id = b.beatmapset_id
                )
                AND NOT EXISTS (
                    SELECT 1 FROM played_or_dismissed pod2
                    WHERE pod2.beatmapset_id = b.beatmapset_id
                      AND pod2.reason != 'manual_skip'
                )
            )
        )
    )";

    /// Returns all `beatmapset_id > 0` where the player already owns, played, or
    /// auto-excluded (non-`manual_skip`) any difficulty in that set.
    pub fn get_owned_or_played_beatmapset_ids(&self) -> SqlResult<HashSet<i64>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT DISTINCT beatmapset_id FROM beatmaps WHERE beatmapset_id > 0 AND in_lazer_library = 1
             UNION
             SELECT DISTINCT beatmapset_id FROM player_scores WHERE beatmapset_id > 0
             UNION
             SELECT DISTINCT b.beatmapset_id FROM player_scores ps
             JOIN beatmaps b ON b.beatmap_id = ps.beatmap_id
             WHERE b.beatmapset_id > 0
             UNION
             SELECT DISTINCT beatmapset_id FROM played_or_dismissed
             WHERE beatmapset_id > 0 AND reason != 'manual_skip'",
        )?;
        let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn query_pp_farm_candidates_in_window(
        &self,
        only_new_unplayed: bool,
        include_stamina_traps: bool,
        max_ln_percent: Option<f64>,
        sr_min: Option<f64>,
        sr_max: Option<f64>,
        limit: usize,
    ) -> SqlResult<Vec<BeatmapWithMetrics>> {
        let max_ln_ratio = max_ln_percent.map(|p| (p / 100.0).clamp(0.0, 1.0)).unwrap_or(1.01);
        let sql = format!(
            "{}
             WHERE b.key_count = 4
               AND LOWER(b.ranked_status) IN ('ranked', 'approved', '1', '2')
               AND LOWER(b.dominant_style) != 'sv'
               AND m.rate_pct IN (75, 100, 150)
               AND m.is_vibro_at_rate = 0
               AND b.has_bpm_gimmick = 0
               AND b.ln_ratio <= ?4
               AND (?5 IS NULL OR m.rosu_sr >= ?5)
               AND (?6 IS NULL OR m.rosu_sr <= ?6)
               AND (?1 = 1 OR b.is_stamina_trap = 0)
               AND NOT EXISTS (
                   SELECT 1 FROM played_or_dismissed pod WHERE pod.beatmap_id = b.beatmap_id
               )
               AND (?2 = 0 OR {})
             ORDER BY m.rosu_pp_96 DESC, b.beatmap_id ASC
             LIMIT ?3",
            Self::JOINED_BEATMAP_SELECT,
            Self::NOT_OWNED_OR_PLAYED_SQL
        );
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(
            params![
                if include_stamina_traps { 1 } else { 0 },
                if only_new_unplayed { 1 } else { 0 },
                limit as i64,
                max_ln_ratio,
                sr_min,
                sr_max
            ],
            Self::map_joined_beatmap_metrics_row,
        )?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    /// Query Discover (`Odkrywaj`) candidates directly in SQL so `only_new_unplayed` filters BEFORE `LIMIT`.
    pub fn query_discover_candidates(
        &self,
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
    ) -> SqlResult<Vec<BeatmapWithMetrics>> {
        self.query_discover_candidates_filtered(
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

    pub fn query_discover_candidates_filtered(
        &self,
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
    ) -> SqlResult<Vec<BeatmapWithMetrics>> {
        self.query_discover_candidates_advanced(
            only_new_unplayed,
            status_filter,
            style_filter,
            None,
            sr_min,
            sr_max,
            bpm_min,
            bpm_max,
            length_min,
            length_max,
            None,
            max_ln_percent,
            None,
            None,
            false,
            limit,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub fn query_discover_candidates_advanced(
        &self,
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
        limit: usize,
    ) -> SqlResult<Vec<BeatmapWithMetrics>> {
        let min_ln_ratio = min_ln_percent.map(|p| (p / 100.0).clamp(0.0, 1.0)).unwrap_or(0.0);
        let max_ln_ratio = max_ln_percent.map(|p| (p / 100.0).clamp(0.0, 1.0)).unwrap_or(1.01);
        let status_clause = match status_filter.to_lowercase().as_str() {
            "ranked" => "LOWER(b.ranked_status) IN ('ranked', 'approved', '1', '2')",
            "loved" => "LOWER(b.ranked_status) IN ('loved', '4')",
            "ranked_loved" => "LOWER(b.ranked_status) IN ('ranked', 'approved', 'loved', '1', '2', '4')",
            "unranked" => "LOWER(b.ranked_status) IN ('pending', 'wip', 'graveyard', 'unranked', '0', '-1', '-2')",
            _ => "1 = 1",
        };
        let jt_lower = jack_type.unwrap_or("").trim().to_lowercase();
        let raw_style = style_filter.trim().to_lowercase();
        let style_lower = match jt_lower.as_str() {
            "chordjack" => "cj".to_string(),
            "speedjack" => "speedjack".to_string(),
            _ if raw_style == "jack" => "jack".to_string(),
            _ => raw_style,
        };
        let style_clause = if style_lower.is_empty() || style_lower == "all" {
            "LOWER(b.dominant_style) != 'sv' AND (?7 = ?7)"
        } else if style_lower == "stream" {
            "LOWER(b.dominant_style) IN ('stream', 'speed', 'stamina') AND (?7 = ?7)"
        } else if style_lower == "jack" {
            "LOWER(b.dominant_style) IN ('cj', 'speedjack') AND (?7 = ?7)"
        } else {
            "LOWER(b.dominant_style) = ?7"
        };
        let sql = format!(
            "{}
             WHERE b.key_count = 4
               AND m.rate_pct = 100
               AND m.rosu_sr BETWEEN ?1 AND ?2
               AND b.bpm_mode BETWEEN ?3 AND ?4
               AND b.drain_sec BETWEEN ?5 AND ?6
               AND b.ln_ratio BETWEEN ?11 AND ?10
               AND (?12 IS NULL OR COALESCE(c.chordjack_score, 0.0) >= ?12)
               AND (?13 IS NULL OR COALESCE(c.chordjack_score, 0.0) <= ?13)
               AND ({status_clause})
               AND ({style_clause})
               AND NOT EXISTS (
                   SELECT 1 FROM played_or_dismissed pod WHERE pod.beatmap_id = b.beatmap_id
               )
               AND (?8 = 0 OR {})
             ORDER BY (CASE
                          WHEN ?14 = 1 AND (COALESCE(c.favourite_count, 0) >= 40 OR COALESCE(c.play_count, 0) >= 45000) THEN 2
                          WHEN ?14 = 1 AND (COALESCE(c.favourite_count, 0) > 0 OR COALESCE(c.play_count, 0) > 0) THEN 1
                          ELSE 0
                       END) DESC,
                      (peer_count > 0) DESC,
                      (CASE WHEN LOWER(b.ranked_status) IN ('ranked', 'approved', '1', '2') THEN 25 ELSE 0 END
                       + peer_count * 20
                       + MIN(COALESCE(c.favourite_count, 0) / 30, 40)
                       + (CASE WHEN ?14 = 1 THEN MIN(COALESCE(c.play_count, 0) / 2000, 40) ELSE 0 END)) DESC,
                      COALESCE(c.play_count, 0) DESC,
                      b.indexed_at DESC,
                      b.beatmap_id ASC
             LIMIT ?9",
            Self::JOINED_BEATMAP_SELECT,
            Self::NOT_OWNED_OR_PLAYED_SQL
        );
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map(
            params![
                sr_min,
                sr_max,
                bpm_min,
                bpm_max,
                length_min as f64,
                length_max as f64,
                style_lower,
                if only_new_unplayed { 1 } else { 0 },
                limit as i64,
                max_ln_ratio,
                min_ln_ratio,
                min_chordjack,
                max_chordjack,
                if only_popular { 1 } else { 0 },
            ],
            Self::map_joined_beatmap_metrics_row,
        )?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn get_last_played_at_by_beatmap(&self) -> SqlResult<std::collections::HashMap<i64, i64>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT beatmap_id, MAX(played_at) FROM player_scores GROUP BY beatmap_id",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?;
        let mut map = std::collections::HashMap::new();
        for (bmid, ts) in rows.flatten() {
            map.insert(bmid, ts);
        }
        Ok(map)
    }

    pub fn get_best_acc_by_beatmap(&self) -> SqlResult<std::collections::HashMap<i64, f64>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT beatmap_id, acc_305, mods_json FROM player_scores WHERE passed = 1",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, f64>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut map = std::collections::HashMap::new();
        for (bmid, acc, mods_json) in rows.flatten() {
            if crate::player_profiler::has_disqualifying_mod(&mods_json) {
                continue;
            }
            map.entry(bmid)
                .and_modify(|cur| {
                    if acc > *cur {
                        *cur = acc;
                    }
                })
                .or_insert(acc);
        }
        Ok(map)
    }

    pub fn get_best_acc_at_or_above_100(&self) -> SqlResult<std::collections::HashMap<i64, f64>> {
        self.get_best_acc_at_or_above_100_since(0)
    }

    pub fn get_best_acc_at_or_above_100_since(
        &self,
        since_ts: i64,
    ) -> SqlResult<std::collections::HashMap<i64, f64>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT beatmap_id, acc_305, mods_json FROM player_scores WHERE passed = 1 AND rate_pct >= 100 AND played_at >= ?1",
        )?;
        let rows = stmt.query_map(params![since_ts], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, f64>(1)?,
                r.get::<_, String>(2)?,
            ))
        })?;
        let mut map = std::collections::HashMap::new();
        for (bmid, acc, mods_json) in rows.flatten() {
            if crate::player_profiler::has_disqualifying_mod(&mods_json) {
                continue;
            }
            map.entry(bmid)
                .and_modify(|cur| {
                    if acc > *cur {
                        *cur = acc;
                    }
                })
                .or_insert(acc);
        }
        Ok(map)
    }

    pub fn get_passed_scores_rate_acc(&self) -> SqlResult<Vec<(i64, i32, f64)>> {
        self.get_passed_scores_rate_acc_since(0)
    }

    pub fn get_passed_scores_rate_acc_since(
        &self,
        since_ts: i64,
    ) -> SqlResult<Vec<(i64, i32, f64)>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT beatmap_id, rate_pct, acc_305, mods_json FROM player_scores WHERE passed = 1 AND played_at >= ?1",
        )?;
        let rows = stmt.query_map(params![since_ts], |r| {
            Ok((
                r.get::<_, i64>(0)?,
                r.get::<_, i32>(1)?,
                r.get::<_, f64>(2)?,
                r.get::<_, String>(3)?,
            ))
        })?;
        let mut map: std::collections::HashMap<(i64, i32), f64> = std::collections::HashMap::new();
        for (bmid, rate_pct, acc, mods_json) in rows.flatten() {
            if crate::player_profiler::has_disqualifying_mod(&mods_json) {
                continue;
            }
            map.entry((bmid, rate_pct))
                .and_modify(|cur| {
                    if acc > *cur {
                        *cur = acc;
                    }
                })
                .or_insert(acc);
        }
        Ok(map.into_iter().map(|((b, r), a)| (b, r, a)).collect())
    }

    fn map_lucky_run_row(row: &rusqlite::Row<'_>) -> SqlResult<LuckyRunRecord> {
        Ok(LuckyRunRecord {
            run_id: row.get(0)?,
            beatmap_id: row.get(1)?,
            source_mode: row.get(2)?,
            target_acc: row.get(3)?,
            attempts_used: row.get(4)?,
            max_attempts: row.get(5)?,
            status: row.get(6)?,
            best_acc_305: row.get(7)?,
            seen_score_ids_json: row.get(8)?,
            started_at: row.get(9)?,
            finished_at: row.get(10)?,
        })
    }

    pub fn get_active_lucky_run(&self) -> SqlResult<Option<LuckyRunRecord>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT run_id, beatmap_id, source_mode, target_acc, attempts_used, max_attempts,
                    status, best_acc_305, seen_score_ids_json, started_at, finished_at
             FROM lucky_runs WHERE status = 'active' ORDER BY run_id DESC LIMIT 1",
            [],
            Self::map_lucky_run_row,
        )
        .optional()
    }

    pub fn get_lucky_run(&self, run_id: i64) -> SqlResult<Option<LuckyRunRecord>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT run_id, beatmap_id, source_mode, target_acc, attempts_used, max_attempts,
                    status, best_acc_305, seen_score_ids_json, started_at, finished_at
             FROM lucky_runs WHERE run_id = ?1",
            params![run_id],
            Self::map_lucky_run_row,
        )
        .optional()
    }

    pub fn insert_lucky_run(&self, run: &LuckyRunRecord) -> SqlResult<i64> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO lucky_runs (
                beatmap_id, source_mode, target_acc, attempts_used, max_attempts,
                status, best_acc_305, seen_score_ids_json, started_at, finished_at
             ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10)",
            params![
                run.beatmap_id,
                run.source_mode,
                run.target_acc,
                run.attempts_used,
                run.max_attempts,
                run.status,
                run.best_acc_305,
                run.seen_score_ids_json,
                run.started_at,
                run.finished_at
            ],
        )?;
        Ok(conn.last_insert_rowid())
    }

    pub fn update_lucky_run(&self, run: &LuckyRunRecord) -> SqlResult<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE lucky_runs SET
                attempts_used = ?1,
                status = ?2,
                best_acc_305 = ?3,
                seen_score_ids_json = ?4,
                finished_at = ?5
             WHERE run_id = ?6",
            params![
                run.attempts_used,
                run.status,
                run.best_acc_305,
                run.seen_score_ids_json,
                run.finished_at,
                run.run_id
            ],
        )?;
        Ok(())
    }

    pub fn record_failed_download(
        &self,
        beatmapset_id: i64,
        last_error: &str,
        now_utc: i64,
    ) -> SqlResult<FailedDownloadRecord> {
        let conn = self.conn.lock().unwrap();
        let prev_attempts: i64 = conn
            .query_row(
                "SELECT attempts FROM failed_downloads WHERE beatmapset_id = ?1",
                params![beatmapset_id],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0);
        let attempts = prev_attempts + 1;
        let delay_sec = (60_i64.saturating_mul(1_i64 << attempts.min(6) as u32)).min(3600);
        let next_retry_at = now_utc + delay_sec;
        conn.execute(
            "INSERT INTO failed_downloads (beatmapset_id, attempts, last_error, next_retry_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(beatmapset_id) DO UPDATE SET
               attempts = excluded.attempts,
               last_error = excluded.last_error,
               next_retry_at = excluded.next_retry_at",
            params![beatmapset_id, attempts, last_error, next_retry_at],
        )?;
        Ok(FailedDownloadRecord {
            beatmapset_id,
            attempts,
            last_error: last_error.to_string(),
            next_retry_at,
        })
    }

    pub fn clear_failed_download(&self, beatmapset_id: i64) -> SqlResult<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM failed_downloads WHERE beatmapset_id = ?1",
            params![beatmapset_id],
        )?;
        Ok(())
    }

    pub fn is_download_backed_off(&self, beatmapset_id: i64, now_utc: i64) -> SqlResult<bool> {
        let conn = self.conn.lock().unwrap();
        let next_retry: Option<i64> = conn
            .query_row(
                "SELECT next_retry_at FROM failed_downloads WHERE beatmapset_id = ?1",
                params![beatmapset_id],
                |r| r.get(0),
            )
            .optional()?;
        Ok(next_retry.is_some_and(|t| t > now_utc))
    }

    pub fn get_peer_sync_at(&self) -> SqlResult<i64> {
        let conn = self.conn.lock().unwrap();
        let ts: Option<i64> = conn
            .query_row(
                "SELECT COALESCE(peer_sync_at, 0) FROM config WHERE id = 1",
                [],
                |r| r.get(0),
            )
            .optional()?;
        Ok(ts.unwrap_or(0))
    }

    pub fn set_peer_sync_at(&self, ts: i64) -> SqlResult<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE config SET peer_sync_at = ?1 WHERE id = 1",
            params![ts],
        )?;
        Ok(())
    }

    pub fn get_auto_scan_lazer(&self) -> bool {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT COALESCE(auto_scan_lazer, 1) FROM config WHERE id = 1",
            [],
            |r| r.get::<_, i64>(0),
        )
        .optional()
        .ok()
        .flatten()
        .map(|v| v != 0)
        .unwrap_or(true)
    }

    pub fn set_auto_scan_lazer(&self, enabled: bool) -> SqlResult<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "UPDATE config SET auto_scan_lazer = ?1 WHERE id = 1",
            params![if enabled { 1i64 } else { 0i64 }],
        )?;
        Ok(())
    }

    pub fn has_beatmapset_in_lazer(&self, beatmapset_id: i64) -> SqlResult<bool> {
        if beatmapset_id <= 0 {
            return Ok(false);
        }
        let conn = self.conn.lock().unwrap();
        let found: i64 = conn.query_row(
            "SELECT EXISTS(SELECT 1 FROM beatmaps WHERE beatmapset_id = ?1 AND in_lazer_library = 1)",
            params![beatmapset_id],
            |r| r.get(0),
        )?;
        Ok(found != 0)
    }

    pub fn mark_beatmapset_in_lazer(&self, beatmapset_id: i64, beatmap_id: i64) -> SqlResult<usize> {
        let conn = self.conn.lock().unwrap();
        if beatmapset_id > 0 {
            conn.execute(
                "UPDATE beatmaps SET in_lazer_library = 1 WHERE beatmapset_id = ?1 OR beatmap_id = ?2",
                params![beatmapset_id, beatmap_id],
            )
        } else if beatmap_id > 0 {
            conn.execute(
                "UPDATE beatmaps SET in_lazer_library = 1 WHERE beatmap_id = ?1",
                params![beatmap_id],
            )
        } else {
            Ok(0)
        }
    }

    pub fn replace_all_peer_popularity(&self, records: &[PeerPopularityRecord]) -> SqlResult<()> {
        let mut conn = self.conn.lock().unwrap();
        let tx = conn.transaction()?;
        tx.execute("DELETE FROM peer_beatmap_popularity", [])?;
        {
            let mut stmt = tx.prepare(
                "INSERT INTO peer_beatmap_popularity (
                    beatmap_id, rate_pct, peer_tier, peer_count, peer_median_pp, peer_median_acc, updated_at
                 ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)
                 ON CONFLICT(beatmap_id, rate_pct, peer_tier) DO UPDATE SET
                    peer_count = excluded.peer_count,
                    peer_median_pp = excluded.peer_median_pp,
                    peer_median_acc = excluded.peer_median_acc,
                    updated_at = excluded.updated_at",
            )?;
            for rec in records {
                stmt.execute(params![
                    rec.beatmap_id,
                    rec.rate_pct,
                    rec.peer_tier,
                    rec.peer_count,
                    rec.peer_median_pp,
                    rec.peer_median_acc,
                    rec.updated_at
                ])?;
            }
        }
        tx.commit()?;
        Ok(())
    }

    pub fn get_peer_count_map_for_tier(
        &self,
        tier: &str,
    ) -> SqlResult<std::collections::HashMap<(i64, i32), i64>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT beatmap_id, rate_pct, peer_count
             FROM peer_beatmap_popularity
             WHERE peer_tier = ?1",
        )?;
        let rows = stmt.query_map(params![tier], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i32>(1)?, r.get::<_, i64>(2)?))
        })?;
        let mut out = std::collections::HashMap::new();
        for (bmid, rate, cnt) in rows.flatten() {
            out.insert((bmid, rate), cnt);
        }
        Ok(out)
    }

    pub fn get_peer_count_map_any_tier(
        &self,
    ) -> SqlResult<std::collections::HashMap<i64, i64>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT beatmap_id, MAX(peer_count)
             FROM peer_beatmap_popularity
             GROUP BY beatmap_id",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?)))?;
        let mut out = std::collections::HashMap::new();
        for (bmid, cnt) in rows.flatten() {
            out.insert(bmid, cnt);
        }
        Ok(out)
    }

    pub fn list_peer_popularity_for_tier(
        &self,
        tier: &str,
    ) -> SqlResult<Vec<PeerPopularityRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT beatmap_id, rate_pct, peer_tier, peer_count, peer_median_pp, peer_median_acc, updated_at
             FROM peer_beatmap_popularity
             WHERE peer_tier = ?1
             ORDER BY peer_count DESC, beatmap_id ASC",
        )?;
        let rows = stmt.query_map(params![tier], |r| {
            Ok(PeerPopularityRecord {
                beatmap_id: r.get(0)?,
                rate_pct: r.get(1)?,
                peer_tier: r.get(2)?,
                peer_count: r.get(3)?,
                peer_median_pp: r.get(4)?,
                peer_median_acc: r.get(5)?,
                updated_at: r.get(6)?,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn upsert_dan_estimate(&self, rec: &DanEstimateRecord) -> SqlResult<()> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "INSERT INTO dan_estimates_cache (
                beatmap_id, rate_pct, family, display_name, raw_dan, confidence,
                rice_raw_dan, rice_display_name, ln_raw_dan, ln_display_name,
                is_hybrid, primary_tile, tiles_json, msd_json, ln_ratio
             ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)
             ON CONFLICT(beatmap_id, rate_pct) DO UPDATE SET
                family = excluded.family,
                display_name = excluded.display_name,
                raw_dan = excluded.raw_dan,
                confidence = excluded.confidence,
                rice_raw_dan = excluded.rice_raw_dan,
                rice_display_name = excluded.rice_display_name,
                ln_raw_dan = excluded.ln_raw_dan,
                ln_display_name = excluded.ln_display_name,
                is_hybrid = excluded.is_hybrid,
                primary_tile = excluded.primary_tile,
                tiles_json = excluded.tiles_json,
                msd_json = excluded.msd_json,
                ln_ratio = excluded.ln_ratio",
            params![
                rec.beatmap_id,
                rec.rate_pct,
                rec.family,
                rec.display_name,
                rec.raw_dan,
                rec.confidence,
                rec.rice_raw_dan,
                rec.rice_display_name,
                rec.ln_raw_dan,
                rec.ln_display_name,
                if rec.is_hybrid { 1 } else { 0 },
                rec.primary_tile,
                rec.tiles_json,
                rec.msd_json,
                rec.ln_ratio,
            ],
        )?;
        Ok(())
    }

    pub fn get_dan_estimate(
        &self,
        beatmap_id: i64,
        rate_pct: i32,
    ) -> SqlResult<Option<DanEstimateRecord>> {
        let conn = self.conn.lock().unwrap();
        conn.query_row(
            "SELECT beatmap_id, rate_pct, family, display_name, raw_dan, confidence,
                    rice_raw_dan, rice_display_name, ln_raw_dan, ln_display_name,
                    is_hybrid, primary_tile, tiles_json, msd_json, ln_ratio
             FROM dan_estimates_cache WHERE beatmap_id = ?1 AND rate_pct = ?2",
            params![beatmap_id, rate_pct],
            |r| {
                Ok(DanEstimateRecord {
                    beatmap_id: r.get(0)?,
                    rate_pct: r.get(1)?,
                    family: r.get(2)?,
                    display_name: r.get(3)?,
                    raw_dan: r.get(4)?,
                    confidence: r.get(5)?,
                    rice_raw_dan: r.get(6)?,
                    rice_display_name: r.get(7)?,
                    ln_raw_dan: r.get(8)?,
                    ln_display_name: r.get(9)?,
                    is_hybrid: r.get::<_, i64>(10)? != 0,
                    primary_tile: r.get(11)?,
                    tiles_json: r.get(12)?,
                    msd_json: r.get(13)?,
                    ln_ratio: r.get(14)?,
                })
            },
        )
        .optional()
    }

    pub fn list_all_dan_estimates(&self) -> SqlResult<Vec<DanEstimateRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT beatmap_id, rate_pct, family, display_name, raw_dan, confidence,
                    rice_raw_dan, rice_display_name, ln_raw_dan, ln_display_name,
                    is_hybrid, primary_tile, tiles_json, msd_json, ln_ratio
             FROM dan_estimates_cache",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok(DanEstimateRecord {
                beatmap_id: r.get(0)?,
                rate_pct: r.get(1)?,
                family: r.get(2)?,
                display_name: r.get(3)?,
                raw_dan: r.get(4)?,
                confidence: r.get(5)?,
                rice_raw_dan: r.get(6)?,
                rice_display_name: r.get(7)?,
                ln_raw_dan: r.get(8)?,
                ln_display_name: r.get(9)?,
                is_hybrid: r.get::<_, i64>(10)? != 0,
                primary_tile: r.get(11)?,
                tiles_json: r.get(12)?,
                msd_json: r.get(13)?,
                ln_ratio: r.get(14)?,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn list_dan_estimates_for_beatmap(&self, beatmap_id: i64) -> SqlResult<Vec<DanEstimateRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT beatmap_id, rate_pct, family, display_name, raw_dan, confidence,
                    rice_raw_dan, rice_display_name, ln_raw_dan, ln_display_name,
                    is_hybrid, primary_tile, tiles_json, msd_json, ln_ratio
             FROM dan_estimates_cache WHERE beatmap_id = ?1 ORDER BY rate_pct ASC",
        )?;
        let rows = stmt.query_map(params![beatmap_id], |r| {
            Ok(DanEstimateRecord {
                beatmap_id: r.get(0)?,
                rate_pct: r.get(1)?,
                family: r.get(2)?,
                display_name: r.get(3)?,
                raw_dan: r.get(4)?,
                confidence: r.get(5)?,
                rice_raw_dan: r.get(6)?,
                rice_display_name: r.get(7)?,
                ln_raw_dan: r.get(8)?,
                ln_display_name: r.get(9)?,
                is_hybrid: r.get::<_, i64>(10)? != 0,
                primary_tile: r.get(11)?,
                tiles_json: r.get(12)?,
                msd_json: r.get(13)?,
                ln_ratio: r.get(14)?,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn list_rate_metrics_for_beatmap(
        &self,
        beatmap_id: i64,
    ) -> SqlResult<Vec<BeatmapRateMetricsRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT beatmap_id, rate_pct, is_ranked_rate, rosu_sr,
                    rosu_pp_92, rosu_pp_94, rosu_pp_95, rosu_pp_96, rosu_pp_97, rosu_pp_98, rosu_pp_99,
                    is_vibro_at_rate, max_combo, n_objects, n_hold_notes, is_convert
             FROM beatmap_metrics_by_rate WHERE beatmap_id = ?1 ORDER BY rate_pct ASC",
        )?;
        let rows = stmt.query_map(params![beatmap_id], |row| {
            Ok(BeatmapRateMetricsRecord {
                beatmap_id: row.get(0)?,
                rate_pct: row.get(1)?,
                is_ranked_rate: row.get::<_, i32>(2)? != 0,
                rosu_sr: row.get(3)?,
                rosu_pp_92: row.get(4)?,
                rosu_pp_94: row.get(5)?,
                rosu_pp_95: row.get(6)?,
                rosu_pp_96: row.get(7)?,
                rosu_pp_97: row.get(8)?,
                rosu_pp_98: row.get(9)?,
                rosu_pp_99: row.get(10)?,
                is_vibro_at_rate: row.get::<_, i32>(11)? != 0,
                max_combo: row.get(12)?,
                n_objects: row.get(13)?,
                n_hold_notes: row.get(14)?,
                is_convert: row.get::<_, i32>(15)? != 0,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn list_player_scores_for_beatmap(&self, beatmap_id: i64) -> SqlResult<Vec<PlayerScoreRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT score_id, beatmap_id, is_lazer, passed, mods_json, rate_pct,
                    n320, n300, n200, n100, n50, n_miss, acc_305, acc_320,
                    pp_official, played_at, is_top100
             FROM player_scores WHERE beatmap_id = ?1 ORDER BY played_at DESC",
        )?;
        let rows = stmt.query_map(params![beatmap_id], |row| {
            Ok(PlayerScoreRecord {
                score_id: row.get(0)?,
                beatmap_id: row.get(1)?,
                is_lazer: row.get::<_, i32>(2)? != 0,
                passed: row.get::<_, i32>(3)? != 0,
                mods_json: row.get(4)?,
                rate_pct: row.get(5)?,
                n320: row.get(6)?,
                n300: row.get(7)?,
                n200: row.get(8)?,
                n100: row.get(9)?,
                n50: row.get(10)?,
                n_miss: row.get(11)?,
                acc_305: row.get(12)?,
                acc_320: row.get(13)?,
                pp_official: row.get(14)?,
                played_at: row.get(15)?,
                is_top100: row.get::<_, i32>(16)? != 0,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn get_beatmap_analysis_for_details(
        &self,
        beatmap_id: i64,
    ) -> SqlResult<Option<MapDetailsCacheInfo>> {
        let conn = self.conn.lock().unwrap();
        let res = conn.query_row(
            "SELECT beatmapset_id, title, artist, version, creator, status, star_rating, bpm,
                    total_length, hit_length, play_count, favourite_count, avg_nps, peak_nps,
                    ln_percent, chordjack_score, speedjack_score, stream_score, tech_score,
                    style_label, density_profile
             FROM beatmap_analysis_cache WHERE beatmap_id = ?1",
            params![beatmap_id],
            |r| {
                let dp_json: String = r.get(20)?;
                let density_profile: Vec<f64> = serde_json::from_str(&dp_json).unwrap_or_default();
                Ok(MapDetailsCacheInfo {
                    beatmapset_id: r.get(0)?,
                    title: r.get(1)?,
                    artist: r.get(2)?,
                    version: r.get(3)?,
                    creator: r.get(4)?,
                    status: r.get(5)?,
                    star_rating: r.get(6)?,
                    bpm: r.get(7)?,
                    total_length: r.get(8)?,
                    hit_length: r.get(9)?,
                    play_count: r.get(10)?,
                    favourite_count: r.get(11)?,
                    avg_nps: r.get(12)?,
                    peak_nps: r.get(13)?,
                    ln_percent: r.get(14)?,
                    chordjack_score: r.get(15)?,
                    speedjack_score: r.get(16)?,
                    stream_score: r.get(17)?,
                    tech_score: r.get(18)?,
                    style_label: r.get(19)?,
                    density_profile,
                })
            },
        );
        match res {
            Ok(v) => Ok(Some(v)),
            Err(rusqlite::Error::QueryReturnedNoRows) => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn get_style_mix_inputs_batch(
        &self,
        beatmap_ids: &[i64],
    ) -> SqlResult<
        std::collections::HashMap<
            i64,
            (
                Option<String>,
                Option<(f64, f64, f64, f64, f64)>,
                f64,
            ),
        >,
    > {
        let mut out = std::collections::HashMap::new();
        if beatmap_ids.is_empty() {
            return Ok(out);
        }
        let conn = self.conn.lock().unwrap();
        let placeholders: String = beatmap_ids
            .iter()
            .enumerate()
            .map(|(i, _)| format!("?{}", i + 1))
            .collect::<Vec<_>>()
            .join(",");
        let params_vec: Vec<rusqlite::types::Value> = beatmap_ids
            .iter()
            .map(|&id| rusqlite::types::Value::Integer(id))
            .collect();

        let sql_dan = format!(
            "SELECT beatmap_id, msd_json, ln_ratio FROM dan_estimates_cache WHERE rate_pct = 100 AND beatmap_id IN ({placeholders})"
        );
        if let Ok(mut stmt) = conn.prepare(&sql_dan) {
            if let Ok(rows) = stmt.query_map(rusqlite::params_from_iter(params_vec.iter()), |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, String>(1)?,
                    r.get::<_, f64>(2)?,
                ))
            }) {
                for (id, mj, lnr) in rows.flatten() {
                    let entry = out.entry(id).or_insert((None, None, 0.0));
                    if !mj.trim().is_empty() && mj.trim() != "[]" {
                        entry.0 = Some(mj);
                    }
                    if lnr.is_finite() && lnr > entry.2 {
                        entry.2 = lnr;
                    }
                }
            }
        }

        let sql_cache = format!(
            "SELECT beatmap_id, chordjack_score, speedjack_score, stream_score, tech_score, ln_percent
             FROM beatmap_analysis_cache WHERE beatmap_id IN ({placeholders})"
        );
        if let Ok(mut stmt) = conn.prepare(&sql_cache) {
            if let Ok(rows) = stmt.query_map(rusqlite::params_from_iter(params_vec.iter()), |r| {
                Ok((
                    r.get::<_, i64>(0)?,
                    r.get::<_, f64>(1)?,
                    r.get::<_, f64>(2)?,
                    r.get::<_, f64>(3)?,
                    r.get::<_, f64>(4)?,
                    r.get::<_, f64>(5)?,
                ))
            }) {
                for (id, cj, sj, st, te, lnp) in rows.flatten() {
                    let entry = out.entry(id).or_insert((None, None, 0.0));
                    entry.1 = Some((cj, sj, st, te, lnp));
                    if entry.2 <= 0.0 && lnp.is_finite() && lnp > 0.0 {
                        entry.2 = lnp / 100.0;
                    }
                }
            }
        }

        Ok(out)
    }

    pub fn get_style_mix_inputs_batch_for_rates(
        &self,
        items: &[(i64, i32)],
    ) -> SqlResult<
        std::collections::HashMap<
            (i64, i32),
            (
                Option<String>,
                Option<(f64, f64, f64, f64, f64)>,
                f64,
            ),
        >,
    > {
        let mut out = std::collections::HashMap::new();
        if items.is_empty() {
            return Ok(out);
        }
        let unique_ids: Vec<i64> = {
            let mut set = std::collections::HashSet::new();
            items.iter().map(|&(id, _)| id).filter(|id| set.insert(*id)).collect()
        };
        let base_map = self.get_style_mix_inputs_batch(&unique_ids)?;
        for &(id, rate_pct) in items {
            let entry = base_map.get(&id).cloned().unwrap_or((None, None, 0.0));
            out.insert((id, rate_pct), entry);
        }
        // Override msd_json with exact target rate_pct when present in dan_estimates_cache.
        let non_100_ids: Vec<i64> = items
            .iter()
            .filter(|&&(_, r)| r != 100)
            .map(|&(id, _)| id)
            .collect();
        if !non_100_ids.is_empty() {
            let conn = self.conn.lock().unwrap();
            let placeholders: String = non_100_ids
                .iter()
                .enumerate()
                .map(|(i, _)| format!("?{}", i + 1))
                .collect::<Vec<_>>()
                .join(",");
            let params_vec: Vec<rusqlite::types::Value> = non_100_ids
                .iter()
                .map(|&id| rusqlite::types::Value::Integer(id))
                .collect();
            let sql = format!(
                "SELECT beatmap_id, rate_pct, msd_json, ln_ratio FROM dan_estimates_cache
                 WHERE rate_pct != 100 AND beatmap_id IN ({placeholders})"
            );
            if let Ok(mut stmt) = conn.prepare(&sql) {
                if let Ok(rows) =
                    stmt.query_map(rusqlite::params_from_iter(params_vec.iter()), |r| {
                        Ok((
                            r.get::<_, i64>(0)?,
                            r.get::<_, i32>(1)?,
                            r.get::<_, String>(2)?,
                            r.get::<_, f64>(3)?,
                        ))
                    })
                {
                    for (id, rp, mj, lnr) in rows.flatten() {
                        if let Some(entry) = out.get_mut(&(id, rp)) {
                            if !mj.trim().is_empty() && mj.trim() != "[]" {
                                entry.0 = Some(mj);
                            }
                            if lnr.is_finite() && lnr > entry.2 {
                                entry.2 = lnr;
                            }
                        }
                    }
                }
            };
        }
        Ok(out)
    }

    pub fn list_sibling_diffs_4k(&self, beatmapset_id: i64) -> SqlResult<Vec<SiblingDiffSummary>> {
        if beatmapset_id <= 0 {
            return Ok(Vec::new());
        }
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT b.beatmap_id,
                    COALESCE(NULLIF(TRIM(c.version), ''), '4K') AS version,
                    COALESCE(NULLIF(m.rosu_sr, 0), c.star_rating, 0.0) AS star_rating,
                    b.in_lazer_library
             FROM beatmaps b
             LEFT JOIN beatmap_analysis_cache c ON c.beatmap_id = b.beatmap_id
             LEFT JOIN beatmap_metrics_by_rate m ON m.beatmap_id = b.beatmap_id AND m.rate_pct = 100
             WHERE b.beatmapset_id = ?1 AND b.key_count = 4
             ORDER BY star_rating ASC, b.beatmap_id ASC",
        )?;
        let rows = stmt.query_map(params![beatmapset_id], |r| {
            Ok(SiblingDiffSummary {
                beatmap_id: r.get(0)?,
                version: r.get(1)?,
                star_rating: r.get(2)?,
                in_lazer_library: r.get::<_, i64>(3)? != 0,
            })
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn dismiss_beatmap_by_id(&self, beatmap_id: i64, reason: &str) -> SqlResult<()> {
        let now = chrono::Utc::now().timestamp();
        let conn = self.conn.lock().unwrap();
        let beatmapset_id: i64 = conn
            .query_row(
                "SELECT beatmapset_id FROM beatmaps WHERE beatmap_id = ?1",
                params![beatmap_id],
                |r| r.get(0),
            )
            .optional()?
            .unwrap_or(0);
        conn.execute(
            "INSERT INTO played_or_dismissed (beatmap_id, beatmapset_id, reason, created_at)
             VALUES (?1, ?2, ?3, ?4)
             ON CONFLICT(beatmap_id) DO UPDATE SET
               beatmapset_id = CASE WHEN excluded.beatmapset_id > 0 THEN excluded.beatmapset_id ELSE played_or_dismissed.beatmapset_id END,
               reason = excluded.reason,
               created_at = excluded.created_at",
            params![beatmap_id, beatmapset_id, reason, now],
        )?;
        Ok(())
    }

    pub fn clear_all_dismissed(&self) -> SqlResult<usize> {
        let conn = self.conn.lock().unwrap();
        conn.execute("DELETE FROM played_or_dismissed", [])
    }

    pub fn get_dismissed_beatmap_ids(&self) -> SqlResult<HashSet<i64>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare("SELECT beatmap_id FROM played_or_dismissed")?;
        let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    /// Beatmap IDs manually skipped/dismissed by the player.
    /// Intentionally ignores automatic `played_top`, `played_recent`, and `played_api`
    /// entries so the coach can still schedule previously played maps.
    pub fn get_manually_dismissed_beatmap_ids(&self) -> SqlResult<HashSet<i64>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT beatmap_id FROM played_or_dismissed
             WHERE reason NOT IN ('played_top', 'played_recent', 'played_api')",
        )?;
        let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn list_dismissed_entries(&self) -> SqlResult<Vec<(i64, i64, String, i64)>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT beatmap_id, beatmapset_id, reason, created_at
             FROM played_or_dismissed
             ORDER BY created_at DESC",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn restore_dismissed_beatmap(&self, beatmap_id: i64) -> SqlResult<usize> {
        let conn = self.conn.lock().unwrap();
        conn.execute(
            "DELETE FROM played_or_dismissed WHERE beatmap_id = ?1",
            params![beatmap_id],
        )
    }

    pub fn get_active_lucky_beatmapset_ids(&self) -> SqlResult<HashSet<i64>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT DISTINCT b.beatmapset_id
             FROM lucky_runs lr
             JOIN beatmaps b ON b.beatmap_id = lr.beatmap_id
             WHERE lr.status = 'active' AND b.beatmapset_id > 0",
        )?;
        let rows = stmt.query_map([], |r| r.get::<_, i64>(0))?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn list_lucky_runs(&self) -> SqlResult<Vec<LuckyRunRecord>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT run_id, beatmap_id, source_mode, target_acc, attempts_used, max_attempts,
                    status, best_acc_305, seen_score_ids_json, started_at, finished_at
             FROM lucky_runs ORDER BY started_at ASC, run_id ASC",
        )?;
        let rows = stmt.query_map([], Self::map_lucky_run_row)?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }

    pub fn query_lucky_candidates(
        &self,
        source_mode: &str,
        include_loved: bool,
    ) -> SqlResult<Vec<(BeatmapRecord, Option<BeatmapRateMetricsRecord>)>> {
        let source_clause = if source_mode == "new" {
            let status_part = if include_loved {
                "LOWER(b.ranked_status) IN ('ranked', 'approved', 'loved', '1', '2', '4')"
            } else {
                "LOWER(b.ranked_status) IN ('ranked', 'approved', '1', '2')"
            };
            format!("({status_part}) AND {}", Self::NOT_OWNED_OR_PLAYED_SQL)
        } else {
            "b.in_lazer_library = 1".to_string()
        };
        let sql = format!(
            "SELECT b.beatmap_id, b.beatmapset_id, b.key_count, b.ranked_status, b.total_notes, b.ln_count, b.ln_ratio,
                    b.drain_sec, b.bpm_mode, b.bpm_max, b.sv_change_count, b.sv_multiplier_std, b.has_bpm_gimmick,
                    b.p50_nps, b.p90_nps, b.max_nps, b.active_drain_sec, b.active_drain_ratio, b.max_cont_sec,
                    b.half_split_ratio, b.is_stamina_trap, b.dominant_style, b.style_tags_json, b.is_vibro_base,
                    b.in_lazer_library, b.sha256_hash, b.md5_hash, b.osu_file_path, b.indexed_at,
                    m.beatmap_id, m.rate_pct, m.is_ranked_rate, m.rosu_sr,
                    m.rosu_pp_92, m.rosu_pp_94, m.rosu_pp_95, m.rosu_pp_96, m.rosu_pp_97, m.rosu_pp_98, m.rosu_pp_99,
                    m.is_vibro_at_rate, m.max_combo, m.n_objects, m.n_hold_notes, m.is_convert
             FROM beatmaps b
             LEFT JOIN beatmap_metrics_by_rate m ON m.beatmap_id = b.beatmap_id AND m.rate_pct = 100
             WHERE b.key_count = 4 AND ({source_clause})"
        );
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(&sql)?;
        let rows = stmt.query_map([], |row| {
            let bm = Self::map_beatmap_row(row)?;
            let m_bmid: Option<i64> = row.get(29)?;
            let metrics = if m_bmid.is_some() {
                Some(BeatmapRateMetricsRecord {
                    beatmap_id: row.get(29)?,
                    rate_pct: row.get(30)?,
                    is_ranked_rate: row.get::<_, i64>(31)? != 0,
                    rosu_sr: row.get(32)?,
                    rosu_pp_92: row.get(33)?,
                    rosu_pp_94: row.get(34)?,
                    rosu_pp_95: row.get(35)?,
                    rosu_pp_96: row.get(36)?,
                    rosu_pp_97: row.get(37)?,
                    rosu_pp_98: row.get(38)?,
                    rosu_pp_99: row.get(39)?,
                    is_vibro_at_rate: row.get::<_, i64>(40)? != 0,
                    max_combo: row.get(41)?,
                    n_objects: row.get(42)?,
                    n_hold_notes: row.get(43)?,
                    is_convert: row.get::<_, i64>(44)? != 0,
                })
            } else {
                None
            };
            Ok((bm, metrics))
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn table_columns(conn: &Connection, table: &str) -> HashSet<String> {
        let mut stmt = conn
            .prepare(&format!("PRAGMA table_info({table})"))
            .expect("pragma table_info");
        stmt.query_map([], |r| r.get::<_, String>(1))
            .expect("query_map")
            .filter_map(|r| r.ok())
            .collect()
    }

    #[test]
    fn migration_is_idempotent_on_empty_and_legacy_db() {
        let tmp = std::env::temp_dir().join(format!(
            "taktix_4k_mania_mig_test_{}.db",
            std::process::id()
        ));
        let _ = std::fs::remove_file(&tmp);

        // 1. Migrate 2x on completely empty DB
        {
            let db1 = Database::open(&tmp).expect("first open");
            drop(db1);
            let db2 = Database::open(&tmp).expect("second open");
            let conn = db2.conn.lock().unwrap();
            let bm_cols = table_columns(&conn, "beatmaps");
            for col in [
                "beatmap_id",
                "beatmapset_id",
                "key_count",
                "ranked_status",
                "total_notes",
                "ln_count",
                "ln_ratio",
                "drain_sec",
                "bpm_mode",
                "bpm_max",
                "sv_change_count",
                "sv_multiplier_std",
                "has_bpm_gimmick",
                "p50_nps",
                "p90_nps",
                "max_nps",
                "active_drain_sec",
                "active_drain_ratio",
                "max_cont_sec",
                "half_split_ratio",
                "is_stamina_trap",
                "dominant_style",
                "style_tags_json",
                "is_vibro_base",
                "in_lazer_library",
                "sha256_hash",
                "md5_hash",
                "osu_file_path",
                "indexed_at",
            ] {
                assert!(bm_cols.contains(col), "missing beatmaps col {col}");
            }
            let lr_cols = table_columns(&conn, "lucky_runs");
            for col in [
                "run_id",
                "beatmap_id",
                "source_mode",
                "target_acc",
                "attempts_used",
                "max_attempts",
                "status",
                "best_acc_305",
                "seen_score_ids_json",
                "started_at",
                "finished_at",
            ] {
                assert!(lr_cols.contains(col), "missing lucky_runs col {col}");
            }
        }
        let _ = std::fs::remove_file(&tmp);

        // 2. Migrate 2x on minimal legacy DB missing beatmapset_id and new tables
        let legacy_conn = Connection::open_in_memory().expect("mem");
        legacy_conn
            .execute_batch(
                "CREATE TABLE config (id INTEGER PRIMARY KEY CHECK (id = 1), username TEXT NOT NULL, client_id TEXT NOT NULL, client_secret TEXT NOT NULL);
                 INSERT INTO config (id, username, client_id, client_secret) VALUES (1, 'tester', '123', 'sec');
                 CREATE TABLE beatmaps (beatmap_id INTEGER PRIMARY KEY);",
            )
            .expect("legacy seed");
        let db_legacy = Database::init_connection(legacy_conn).expect("migrate legacy 1");
        let cfg = db_legacy.get_config().expect("cfg").expect("some cfg");
        assert_eq!(cfg.username, "tester");
        let raw_conn = db_legacy.conn.into_inner().unwrap();
        let db_legacy2 = Database::init_connection(raw_conn).expect("migrate legacy 2");
        let conn2 = db_legacy2.conn.lock().unwrap();
        assert!(table_columns(&conn2, "beatmaps").contains("beatmapset_id"));
        assert!(table_columns(&conn2, "lucky_runs").contains("run_id"));
        assert!(table_columns(&conn2, "player_scores").contains("is_top100"));
        assert!(table_columns(&conn2, "skill_profile").contains("comfort_level"));
        assert!(table_columns(&conn2, "failed_downloads").contains("next_retry_at"));
        assert!(table_columns(&conn2, "beatmap_metrics_by_rate").contains("is_ranked_rate"));
    }

    #[test]
    fn embedded_seed_pack_imports_once_on_empty_db() {
        let db = Database::open_in_memory().expect("mem");
        assert_eq!(db.count_beatmaps().unwrap(), 0);

        let imported = db
            .import_embedded_seed_pack_if_needed()
            .expect("first seed import");
        assert!(
            imported >= 50,
            "expected at least 50 seed beatmaps, got {imported}"
        );
        assert_eq!(db.count_beatmaps().unwrap(), imported as i64);

        let beatmaps = db.list_beatmaps().unwrap();
        assert_eq!(beatmaps.len(), imported);
        assert!(beatmaps.iter().all(|b| !b.in_lazer_library));
        assert!(beatmaps.iter().all(|b| b.osu_file_path.is_empty()));
        assert!(!db.list_all_beatmap_rate_metrics().unwrap().is_empty());

        // Second call must be a no-op (one-time import)
        let second = db
            .import_embedded_seed_pack_if_needed()
            .expect("second seed import");
        assert_eq!(second, 0);

        // Existing player map must not be overwritten
        let first_id = beatmaps[0].beatmap_id;
        let db2 = Database::open_in_memory().expect("mem2");
        let mut custom = beatmaps[0].clone();
        custom.in_lazer_library = true;
        custom.osu_file_path = "C:\\lazer\\custom.osu".to_string();
        db2.upsert_beatmap(&custom).unwrap();
        let imported2 = db2.import_embedded_seed_pack_if_needed().unwrap();
        assert_eq!(imported2, imported - 1);
        let preserved = db2
            .list_beatmaps()
            .unwrap()
            .into_iter()
            .find(|b| b.beatmap_id == first_id)
            .unwrap();
        assert!(preserved.in_lazer_library);
        assert_eq!(preserved.osu_file_path, "C:\\lazer\\custom.osu");
    }

    #[test]
    fn loved_status_is_never_overwritten_by_ranked_approved_or_empty() {
        let db = Database::open_in_memory().expect("mem");
        let make_bm = |id: i64, status: &str, md5: &str| BeatmapRecord {
            beatmap_id: id,
            beatmapset_id: 1000,
            key_count: 4,
            ranked_status: status.to_string(),
            total_notes: 500,
            ln_count: 50,
            ln_ratio: 0.1,
            drain_sec: 120.0,
            bpm_mode: 180.0,
            bpm_max: 180.0,
            sv_change_count: 0,
            sv_multiplier_std: 0.0,
            has_bpm_gimmick: false,
            p50_nps: 8.0,
            p90_nps: 12.0,
            max_nps: 15.0,
            active_drain_sec: 110.0,
            active_drain_ratio: 0.9,
            max_cont_sec: 30.0,
            half_split_ratio: 1.0,
            is_stamina_trap: false,
            dominant_style: "stream".to_string(),
            style_tags_json: "[]".to_string(),
            is_vibro_base: false,
            in_lazer_library: false,
            sha256_hash: format!("sha-{id}"),
            md5_hash: md5.to_string(),
            osu_file_path: String::new(),
            indexed_at: 1,
        };
        let make_meta = |id: i64, status: &str| CachedMapAnalysis {
            beatmap_id: id,
            beatmapset_id: 1000,
            title: "T".to_string(),
            artist: "A".to_string(),
            version: "4K".to_string(),
            creator: "C".to_string(),
            status: status.to_string(),
            star_rating: 4.5,
            bpm: 180.0,
            total_length: 120,
            hit_length: 110,
            genre_id: 0,
            genre_name: String::new(),
            language_id: 0,
            language_name: String::new(),
            tags: String::new(),
            favourite_count: 0,
            play_count: 0,
            avg_nps: 8.0,
            peak_nps: 12.0,
            ln_percent: 10.0,
            chordjack_score: 0.0,
            speedjack_score: 0.0,
            stream_score: 0.0,
            tech_score: 0.0,
            style_label: "Stream".to_string(),
            density_profile: Vec::new(),
        };

        // 1. upsert_beatmap
        db.upsert_beatmap(&make_bm(10, "loved", "md5-10")).unwrap();
        for bad in ["ranked", "approved", "1", "2", "", "  "] {
            db.upsert_beatmap(&make_bm(10, bad, "md5-10")).unwrap();
            assert_eq!(db.get_beatmap(10).unwrap().unwrap().ranked_status, "loved");
        }
        // Numeric '4' is also protected
        db.upsert_beatmap(&make_bm(11, "4", "md5-11")).unwrap();
        db.upsert_beatmap(&make_bm(11, "approved", "md5-11")).unwrap();
        assert_eq!(db.get_beatmap(11).unwrap().unwrap().ranked_status, "4");

        // 2. update_beatmap_status_and_set
        for bad in ["ranked", "approved", "1", "2", ""] {
            db.update_beatmap_status_and_set(10, 2000, bad).unwrap();
            assert_eq!(db.get_beatmap(10).unwrap().unwrap().ranked_status, "loved");
        }
        // Non-ranked real status change (e.g. graveyard) is allowed
        db.update_beatmap_status_and_set(12, 2000, "ranked").unwrap();
        db.upsert_beatmap(&make_bm(12, "ranked", "md5-12")).unwrap();
        db.update_beatmap_status_and_set(12, 2000, "graveyard").unwrap();
        assert_eq!(db.get_beatmap(12).unwrap().unwrap().ranked_status, "graveyard");

        // 3. migrate_negative_beatmap_id_by_md5 (both branches)
        db.upsert_beatmap(&make_bm(-20, "loved", "md5-mig-a")).unwrap();
        db.migrate_negative_beatmap_id_by_md5("md5-mig-a", 20, Some(3000), Some("ranked")).unwrap();
        assert_eq!(db.get_beatmap(20).unwrap().unwrap().ranked_status, "loved");

        db.upsert_beatmap(&make_bm(-21, "ranked", "md5-mig-b")).unwrap();
        db.upsert_beatmap(&make_bm(21, "loved", "md5-mig-b")).unwrap();
        db.migrate_negative_beatmap_id_by_md5("md5-mig-b", 21, Some(3000), Some("approved")).unwrap();
        assert_eq!(db.get_beatmap(21).unwrap().unwrap().ranked_status, "loved");

        // 4. save_cached_analysis and 5. upsert_light_cache_meta
        db.save_cached_analysis(&make_meta(10, "loved")).unwrap();
        for bad in ["ranked", "approved", "1", "2", ""] {
            db.save_cached_analysis(&make_meta(10, bad)).unwrap();
            assert_eq!(db.get_cached_analysis(10).unwrap().unwrap().status, "loved");
            db.upsert_light_cache_meta(&make_meta(10, bad)).unwrap();
            assert_eq!(db.get_cached_analysis(10).unwrap().unwrap().status, "loved");
        }
    }

    #[test]
    fn disqualifying_mods_excluded_from_best_acc_and_rate_acc_queries() {
        let db = Database::open_in_memory().unwrap();
        let now = 1_797_500_000_i64;
        let mk = |score_id: i64, beatmap_id: i64, rate_pct: i32, mods_json: &str, acc: f64| PlayerScoreRecord {
            score_id,
            beatmap_id,
            is_lazer: true,
            passed: true,
            mods_json: mods_json.to_string(),
            rate_pct,
            n320: 900,
            n300: 100,
            n200: 0,
            n100: 0,
            n50: 0,
            n_miss: 0,
            acc_305: acc,
            acc_320: acc,
            pp_official: None,
            played_at: now,
            is_top100: false,
        };

        // Beatmap 1001: only HO and NF passes
        // Beatmap 1002: 99.8% with NF/HO object form, 96.4% clean -> clean must win
        // Beatmap 1003: clean DT 1.2x pass
        // Beatmap 1004: EZ pass only
        db.upsert_recent_scores(&[
            mk(1, 1001, 100, r#"["HO"]"#, 99.5),
            mk(2, 1001, 120, r#"["NF"]"#, 99.2),
            mk(3, 1002, 100, r#"[{"acronym":"HO"}]"#, 99.9),
            mk(4, 1002, 100, r#"[{"acronym":"NF"}]"#, 99.8),
            mk(5, 1002, 100, r#"[]"#, 96.4),
            mk(6, 1003, 120, r#"[{"acronym":"DT","settings":{"speed_change":1.2}}]"#, 97.1),
            mk(7, 1004, 100, r#"["EZ"]"#, 99.0),
        ])
        .unwrap();

        let best100 = db.get_best_acc_at_or_above_100().unwrap();
        assert!(!best100.contains_key(&1001));
        assert!(!best100.contains_key(&1004));
        assert!((best100[&1002] - 96.4).abs() < 1e-6);
        assert!((best100[&1003] - 97.1).abs() < 1e-6);

        let best100_since = db.get_best_acc_at_or_above_100_since(now - 10).unwrap();
        assert!(!best100_since.contains_key(&1001));
        assert!((best100_since[&1002] - 96.4).abs() < 1e-6);

        let best_any = db.get_best_acc_by_beatmap().unwrap();
        assert!(!best_any.contains_key(&1001));
        assert!(!best_any.contains_key(&1004));
        assert!((best_any[&1002] - 96.4).abs() < 1e-6);

        let rate_acc = db.get_passed_scores_rate_acc_since(now - 10).unwrap();
        assert!(rate_acc.iter().all(|&(id, _, _)| id != 1001 && id != 1004));
        let row_1002 = rate_acc.iter().find(|&&(id, r, _)| id == 1002 && r == 100).unwrap();
        assert!((row_1002.2 - 96.4).abs() < 1e-6);
        let row_1003 = rate_acc.iter().find(|&&(id, r, _)| id == 1003 && r == 120).unwrap();
        assert!((row_1003.2 - 97.1).abs() < 1e-6);
    }
}
