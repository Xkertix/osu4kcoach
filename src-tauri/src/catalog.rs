use crate::db::{BeatmapRateMetricsRecord, BeatmapRecord, DanEstimateRecord, Database};
use crate::osu_parser::PARSER_VERSION;
use flate2::read::GzDecoder;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::Path;

/// Leave empty until you upload catalog_4k.json.gz to GitHub Releases.
#[allow(dead_code)]
pub const DEFAULT_CATALOG_URL: &str = "https://github.com/Xkertix/osu4kcoach/releases/latest/download/catalog_4k.json.gz";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogMetaEntry {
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
pub struct CatalogPayload {
    pub version: u32,
    pub generated_at: i64,
    pub beatmaps: Vec<BeatmapRecord>,
    pub rate_metrics: Vec<BeatmapRateMetricsRecord>,
    pub meta: Vec<CatalogMetaEntry>,
    pub dans: Vec<DanEstimateRecord>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CatalogImportSummary {
    pub beatmaps_inserted: usize,
    pub metrics_inserted: usize,
    pub meta_inserted: usize,
    pub dans_inserted: usize,
}

pub fn import_catalog_gz_bytes(db: &Database, gz_bytes: &[u8]) -> Result<CatalogImportSummary, String> {
    let mut decoder = GzDecoder::new(gz_bytes);
    let mut json_bytes = Vec::new();
    decoder
        .read_to_end(&mut json_bytes)
        .map_err(|e| format!("Błąd rozpakowania catalog_4k.json.gz: {e}"))?;
    let payload: CatalogPayload = serde_json::from_slice(&json_bytes)
        .map_err(|e| format!("Błąd odczytu JSON katalogu: {e}"))?;

    let mut conn = db.conn.lock().unwrap();
    let tx = conn
        .transaction()
        .map_err(|e| format!("Błąd transakcji SQLite: {e}"))?;

    let mut beatmaps_inserted = 0usize;
    let mut metrics_inserted = 0usize;
    let mut meta_inserted = 0usize;
    let mut dans_inserted = 0usize;

    {
        let mut bm_stmt = tx
            .prepare(
                "INSERT OR IGNORE INTO beatmaps (
                    beatmap_id, beatmapset_id, key_count, ranked_status, total_notes, ln_count, ln_ratio,
                    drain_sec, bpm_mode, bpm_max, sv_change_count, sv_multiplier_std, has_bpm_gimmick,
                    p50_nps, p90_nps, max_nps, active_drain_sec, active_drain_ratio, max_cont_sec,
                    half_split_ratio, is_stamina_trap, dominant_style, style_tags_json, is_vibro_base,
                    in_lazer_library, sha256_hash, md5_hash, osu_file_path, indexed_at
                ) VALUES (
                    ?1,?2,?3,?4,?5,?6,?7,
                    ?8,?9,?10,?11,?12,?13,
                    ?14,?15,?16,?17,?18,?19,
                    ?20,?21,?22,?23,?24,
                    0,?25,?26,'',?27
                )",
            )
            .map_err(|e| e.to_string())?;
        for rec in &payload.beatmaps {
            let n = bm_stmt
                .execute(params![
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
                ])
                .map_err(|e| e.to_string())?;
            beatmaps_inserted += n;
        }
    }

    {
        let mut m_stmt = tx
            .prepare(
                "INSERT OR IGNORE INTO beatmap_metrics_by_rate (
                    beatmap_id, rate_pct, is_ranked_rate, rosu_sr,
                    rosu_pp_92, rosu_pp_94, rosu_pp_95, rosu_pp_96, rosu_pp_97, rosu_pp_98, rosu_pp_99,
                    is_vibro_at_rate, max_combo, n_objects, n_hold_notes, is_convert
                ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15,?16)",
            )
            .map_err(|e| e.to_string())?;
        for m in &payload.rate_metrics {
            let n = m_stmt
                .execute(params![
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
                ])
                .map_err(|e| e.to_string())?;
            metrics_inserted += n;
        }
    }

    {
        let now = chrono::Utc::now().timestamp();
        let mut meta_stmt = tx
            .prepare(
                "INSERT OR IGNORE INTO beatmap_analysis_cache (
                    beatmap_id, beatmapset_id, title, artist, version, creator, status, star_rating, bpm,
                    total_length, hit_length, genre_id, genre_name, language_id, language_name, tags,
                    favourite_count, play_count, avg_nps, peak_nps, ln_percent, chordjack_score,
                    speedjack_score, stream_score, tech_score, style_label, density_profile, analyzed_at, parser_version
                 ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,0,'',0,'','',0,0,?12,?13,?14,?15,?16,?17,?18,?19,?20,?21,?22)",
            )
            .map_err(|e| e.to_string())?;
        for c in &payload.meta {
            let prof_json =
                serde_json::to_string(&c.density_profile).unwrap_or_else(|_| "[]".to_string());
            let n = meta_stmt
                .execute(params![
                    c.beatmap_id,
                    c.beatmapset_id,
                    c.title,
                    c.artist,
                    c.version,
                    c.creator,
                    c.status,
                    c.star_rating,
                    c.bpm,
                    c.total_length,
                    c.hit_length,
                    c.avg_nps,
                    c.peak_nps,
                    c.ln_percent,
                    c.chordjack_score,
                    c.speedjack_score,
                    c.stream_score,
                    c.tech_score,
                    c.style_label,
                    prof_json,
                    now,
                    PARSER_VERSION,
                ])
                .map_err(|e| e.to_string())?;
            meta_inserted += n;
        }
    }

    {
        let mut d_stmt = tx
            .prepare(
                "INSERT OR IGNORE INTO dan_estimates_cache (
                    beatmap_id, rate_pct, family, display_name, raw_dan, confidence,
                    rice_raw_dan, rice_display_name, ln_raw_dan, ln_display_name,
                    is_hybrid, primary_tile, tiles_json, msd_json, ln_ratio
                 ) VALUES (?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,?11,?12,?13,?14,?15)",
            )
            .map_err(|e| e.to_string())?;
        for d in &payload.dans {
            let n = d_stmt
                .execute(params![
                    d.beatmap_id,
                    d.rate_pct,
                    d.family,
                    d.display_name,
                    d.raw_dan,
                    d.confidence,
                    d.rice_raw_dan,
                    d.rice_display_name,
                    d.ln_raw_dan,
                    d.ln_display_name,
                    if d.is_hybrid { 1 } else { 0 },
                    d.primary_tile,
                    d.tiles_json,
                    d.msd_json,
                    d.ln_ratio,
                ])
                .map_err(|e| e.to_string())?;
            dans_inserted += n;
        }
    }

    tx.commit().map_err(|e| e.to_string())?;
    Ok(CatalogImportSummary {
        beatmaps_inserted,
        metrics_inserted,
        meta_inserted,
        dans_inserted,
    })
}

pub fn auto_import_local_catalog_if_present(db: &Database, data_dir: &Path) -> Option<CatalogImportSummary> {
    let mut candidates = vec![data_dir.join("catalog_4k.json.gz")];
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            candidates.push(dir.join("catalog_4k.json.gz"));
        }
    }
    let path = candidates.into_iter().find(|p| p.is_file())?;
    let meta = std::fs::metadata(&path).ok()?;
    let mtime = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let stamp = format!("{}:{}:{}", path.display(), meta.len(), mtime);
    let stamp_file = data_dir.join("catalog_imported_stamp.txt");
    if let Ok(prev) = std::fs::read_to_string(&stamp_file) {
        if prev.trim() == stamp {
            return None;
        }
    }
    let bytes = std::fs::read(&path).ok()?;
    let sum = import_catalog_gz_bytes(db, &bytes).ok()?;
    let _ = std::fs::write(&stamp_file, stamp);
    Some(sum)
}