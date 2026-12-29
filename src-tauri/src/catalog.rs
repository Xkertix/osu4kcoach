use crate::db::{BeatmapRateMetricsRecord, BeatmapRecord, DanEstimateRecord, Database};
use crate::osu_parser::PARSER_VERSION;
use flate2::read::GzDecoder;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::io::Read;
use std::path::Path;

/// Leave empty until you upload catalog_4k.json.gz to GitHub Releases.
#[allow(dead_code)]
pub const DEFAULT_CATALOG_URL: &str = "https://github.com/Xkertix/taktix-4k-mania/releases/latest/download/catalog_4k.json.gz";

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
    #[serde(default)]
    pub statuses_verified: bool,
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
    #[serde(default)]
    pub statuses_updated: usize,
}

pub const MAX_CATALOG_GZ_BYTES: usize = 64 * 1024 * 1024;
pub const MAX_CATALOG_JSON_BYTES: u64 = 256 * 1024 * 1024;

pub fn import_catalog_gz_bytes(db: &Database, gz_bytes: &[u8]) -> Result<CatalogImportSummary, String> {
    if gz_bytes.len() > MAX_CATALOG_GZ_BYTES {
        return Err("Plik catalog_4k.json.gz przekracza dozwolony rozmiar.".to_string());
    }
    let decoder = GzDecoder::new(gz_bytes);
    let mut json_bytes = Vec::new();
    decoder
        .take(MAX_CATALOG_JSON_BYTES + 1)
        .read_to_end(&mut json_bytes)
        .map_err(|e| format!("Błąd rozpakowania catalog_4k.json.gz: {e}"))?;
    if json_bytes.len() as u64 > MAX_CATALOG_JSON_BYTES {
        return Err("Rozpakowany catalog_4k.json.gz przekracza bezpieczny limit rozmiaru.".to_string());
    }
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
    let mut statuses_updated = 0usize;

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

    if payload.statuses_verified {
        let bm_status_expr = Database::merge_ranked_status_sql("ranked_status", "?2");
        let bm_set_sql = format!(
            "UPDATE beatmaps
             SET ranked_status = {bm_status_expr}
             WHERE beatmap_id = ?1
               AND LOWER(TRIM(ranked_status)) IN ('', 'ranked', 'approved', '1', '2')"
        );
        let mut bm_clear_stmt = tx
            .prepare(
                "UPDATE beatmaps
                 SET ranked_status = ''
                 WHERE beatmap_id = ?1
                   AND LOWER(TRIM(ranked_status)) IN ('ranked', 'approved', '1', '2')",
            )
            .map_err(|e| e.to_string())?;
        let mut bm_set_stmt = tx.prepare(&bm_set_sql).map_err(|e| e.to_string())?;

        for rec in &payload.beatmaps {
            let st = rec.ranked_status.trim().to_ascii_lowercase();
            let n = if st.is_empty() {
                bm_clear_stmt.execute(params![rec.beatmap_id]).map_err(|e| e.to_string())?
            } else {
                bm_set_stmt.execute(params![rec.beatmap_id, st]).map_err(|e| e.to_string())?
            };
            statuses_updated += n;
        }

        let meta_status_expr = Database::merge_ranked_status_sql("status", "?2");
        let meta_set_sql = format!(
            "UPDATE beatmap_analysis_cache
             SET status = {meta_status_expr}
             WHERE beatmap_id = ?1
               AND LOWER(TRIM(status)) IN ('', 'ranked', 'approved', '1', '2')"
        );
        let mut meta_clear_stmt = tx
            .prepare(
                "UPDATE beatmap_analysis_cache
                 SET status = ''
                 WHERE beatmap_id = ?1
                   AND LOWER(TRIM(status)) IN ('ranked', 'approved', '1', '2')",
            )
            .map_err(|e| e.to_string())?;
        let mut meta_set_stmt = tx.prepare(&meta_set_sql).map_err(|e| e.to_string())?;

        for c in &payload.meta {
            let st = c.status.trim().to_ascii_lowercase();
            if st.is_empty() {
                meta_clear_stmt.execute(params![c.beatmap_id]).map_err(|e| e.to_string())?;
            } else {
                meta_set_stmt.execute(params![c.beatmap_id, st]).map_err(|e| e.to_string())?;
            }
        }
    }

    tx.commit().map_err(|e| e.to_string())?;
    Ok(CatalogImportSummary {
        beatmaps_inserted,
        metrics_inserted,
        meta_inserted,
        dans_inserted,
        statuses_updated,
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::db::CachedMapAnalysis;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;

    fn encode_gz(payload: &CatalogPayload) -> Vec<u8> {
        let json = serde_json::to_vec(payload).unwrap();
        let mut enc = GzEncoder::new(Vec::new(), Compression::default());
        enc.write_all(&json).unwrap();
        enc.finish().unwrap()
    }

    fn mk_bm(id: i64, status: &str) -> BeatmapRecord {
        BeatmapRecord {
            beatmap_id: id,
            beatmapset_id: 5000 + id,
            key_count: 4,
            ranked_status: status.to_string(),
            total_notes: 400,
            ln_count: 0,
            ln_ratio: 0.0,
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
            max_cont_sec: 20.0,
            half_split_ratio: 1.0,
            is_stamina_trap: false,
            dominant_style: "stream".to_string(),
            style_tags_json: "[]".to_string(),
            is_vibro_base: false,
            in_lazer_library: false,
            sha256_hash: format!("sha-{id}"),
            md5_hash: format!("md5-{id}"),
            osu_file_path: String::new(),
            indexed_at: 1,
        }
    }

    fn mk_meta(id: i64, status: &str) -> CatalogMetaEntry {
        CatalogMetaEntry {
            beatmap_id: id,
            beatmapset_id: 5000 + id,
            title: format!("Map {id}"),
            artist: "A".to_string(),
            version: "4K".to_string(),
            creator: "C".to_string(),
            status: status.to_string(),
            star_rating: 4.5,
            bpm: 180.0,
            total_length: 120,
            hit_length: 110,
            avg_nps: 8.0,
            peak_nps: 12.0,
            ln_percent: 0.0,
            chordjack_score: 0.0,
            speedjack_score: 0.0,
            stream_score: 0.0,
            tech_score: 0.0,
            style_label: "Stream".to_string(),
            density_profile: Vec::new(),
        }
    }

    fn mk_cached(id: i64, status: &str) -> CachedMapAnalysis {
        CachedMapAnalysis {
            beatmap_id: id,
            beatmapset_id: 5000 + id,
            title: format!("Map {id}"),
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
            ln_percent: 0.0,
            chordjack_score: 0.0,
            speedjack_score: 0.0,
            stream_score: 0.0,
            tech_score: 0.0,
            style_label: "Stream".to_string(),
            density_profile: Vec::new(),
        }
    }

    #[test]
    fn verified_catalog_repairs_fake_ranked_without_clobbering_known_statuses() {
        let db = Database::open_in_memory().unwrap();
        // Existing DB rows from old broken catalog / API sync
        db.upsert_beatmap(&mk_bm(1, "ranked")).unwrap(); // really loved
        db.upsert_beatmap(&mk_bm(2, "ranked")).unwrap(); // deleted/unknown -> ""
        db.upsert_beatmap(&mk_bm(3, "loved")).unwrap(); // already verified loved
        db.upsert_beatmap(&mk_bm(4, "graveyard")).unwrap(); // already known graveyard
        db.upsert_beatmap(&mk_bm(5, "pending")).unwrap(); // already known pending

        db.save_cached_analysis(&mk_cached(1, "ranked")).unwrap();
        db.save_cached_analysis(&mk_cached(2, "ranked")).unwrap();
        db.save_cached_analysis(&mk_cached(3, "loved")).unwrap();
        db.save_cached_analysis(&mk_cached(4, "graveyard")).unwrap();

        // 1. Unverified catalog (statuses_verified = false) must NOT modify existing rows
        let unverified = CatalogPayload {
            version: 1,
            generated_at: 100,
            statuses_verified: false,
            beatmaps: vec![mk_bm(1, "loved"), mk_bm(2, "")],
            rate_metrics: vec![],
            meta: vec![mk_meta(1, "loved"), mk_meta(2, "")],
            dans: vec![],
        };
        let s1 = import_catalog_gz_bytes(&db, &encode_gz(&unverified)).unwrap();
        assert_eq!(s1.statuses_updated, 0);
        assert_eq!(db.get_beatmap(1).unwrap().unwrap().ranked_status, "ranked");
        assert_eq!(db.get_beatmap(2).unwrap().unwrap().ranked_status, "ranked");

        // 2. Verified catalog repairs fake ranked -> loved / "", keeps known loved / graveyard / pending
        let verified = CatalogPayload {
            version: 1,
            generated_at: 200,
            statuses_verified: true,
            beatmaps: vec![
                mk_bm(1, "loved"),
                mk_bm(2, ""),
                mk_bm(3, "ranked"),
                mk_bm(4, ""),
                mk_bm(5, "ranked"),
            ],
            rate_metrics: vec![],
            meta: vec![
                mk_meta(1, "loved"),
                mk_meta(2, ""),
                mk_meta(3, "ranked"),
                mk_meta(4, ""),
            ],
            dans: vec![],
        };
        let s2 = import_catalog_gz_bytes(&db, &encode_gz(&verified)).unwrap();
        assert_eq!(s2.statuses_updated, 2);
        assert_eq!(db.get_beatmap(1).unwrap().unwrap().ranked_status, "loved");
        assert_eq!(db.get_beatmap(2).unwrap().unwrap().ranked_status, "");
        assert_eq!(db.get_beatmap(3).unwrap().unwrap().ranked_status, "loved");
        assert_eq!(db.get_beatmap(4).unwrap().unwrap().ranked_status, "graveyard");
        assert_eq!(db.get_beatmap(5).unwrap().unwrap().ranked_status, "pending");

        assert_eq!(db.get_cached_analysis(1).unwrap().unwrap().status, "loved");
        assert_eq!(db.get_cached_analysis(2).unwrap().unwrap().status, "");
        assert_eq!(db.get_cached_analysis(3).unwrap().unwrap().status, "loved");
        assert_eq!(db.get_cached_analysis(4).unwrap().unwrap().status, "graveyard");
    }
}