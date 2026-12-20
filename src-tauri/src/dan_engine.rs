use crate::db::{DanEstimateRecord, Database};
use dan_calc::{estimate, Family, Options, PlayedOd};
use serde_json::Value;
use std::collections::HashMap;
use std::path::Path;

pub fn parse_played_od_from_mods(mods_json: &str) -> Option<PlayedOd> {
    let Ok(val) = serde_json::from_str::<Value>(mods_json) else {
        return None;
    };
    let arr = val.as_array()?;
    for m in arr {
        if let Some(s) = m.as_str() {
            if s.eq_ignore_ascii_case("HR") {
                return Some(PlayedOd::Hr);
            }
            if s.eq_ignore_ascii_case("EZ") {
                return Some(PlayedOd::Ez);
            }
        } else if let Some(obj) = m.as_object() {
            let acr = obj.get("acronym").and_then(|x| x.as_str()).unwrap_or("");
            if acr.eq_ignore_ascii_case("HR") {
                return Some(PlayedOd::Hr);
            }
            if acr.eq_ignore_ascii_case("EZ") {
                return Some(PlayedOd::Ez);
            }
            if acr.eq_ignore_ascii_case("DA") {
                if let Some(od) = obj
                    .get("settings")
                    .and_then(|s| s.get("overall_difficulty"))
                    .and_then(|v| v.as_f64())
                {
                    if od.is_finite() {
                        return Some(PlayedOd::Value(od.clamp(0.0, 11.0)));
                    }
                }
            }
        }
    }
    None
}

fn estimate_to_record(
    beatmap_id: i64,
    rate_pct: i32,
    est: &dan_calc::Estimate,
) -> Option<DanEstimateRecord> {
    if !est.supported || est.key_count != 4 {
        return None;
    }
    let primary = est.primary.as_ref()?;
    if !primary.raw_dan.is_finite() || primary.raw_dan <= 0.0 {
        return None;
    }
    let family = match primary.family {
        Family::Ln => "ln",
        Family::Rice => "rice",
    }
    .to_string();
    let primary_tile = est.tiles.first().cloned().unwrap_or_default();
    let tiles_json = serde_json::to_string(&est.tiles).unwrap_or_else(|_| "[]".to_string());
    let msd_json = serde_json::to_string(est.msd.as_deref().unwrap_or(&[]))
        .unwrap_or_else(|_| "[]".to_string());

    Some(DanEstimateRecord {
        beatmap_id,
        rate_pct,
        family,
        display_name: primary.display_name.clone(),
        raw_dan: primary.raw_dan,
        confidence: primary.confidence,
        rice_raw_dan: est.rice.as_ref().map(|d| d.raw_dan),
        rice_display_name: est.rice.as_ref().map(|d| d.display_name.clone()),
        ln_raw_dan: est.ln.as_ref().map(|d| d.raw_dan),
        ln_display_name: est.ln.as_ref().map(|d| d.display_name.clone()),
        is_hybrid: est.hybrid,
        primary_tile,
        tiles_json,
        msd_json,
        ln_ratio: est.ln_ratio,
    })
}

#[allow(clippy::too_many_arguments)]
pub fn get_or_compute_dan(
    db: &Database,
    beatmap_id: i64,
    osu_file_path: &str,
    osu_cache_dir: Option<&Path>,
    rate_pct: i32,
    od_override: Option<PlayedOd>,
    cache_map: &mut HashMap<(i64, i32), DanEstimateRecord>,
    budget: &mut usize,
) -> Option<DanEstimateRecord> {
    if od_override.is_none() {
        if let Some(rec) = cache_map.get(&(beatmap_id, rate_pct)) {
            return Some(rec.clone());
        }
        if let Ok(Some(rec)) = db.get_dan_estimate(beatmap_id, rate_pct) {
            cache_map.insert((beatmap_id, rate_pct), rec.clone());
            return Some(rec);
        }
    }
    if *budget == 0 {
        return None;
    }
    let resolved =
        crate::osu_parser::resolve_osu_file_path(beatmap_id, osu_file_path, osu_cache_dir)?;
    let bytes = std::fs::read(&resolved).ok()?;
    let osu_text = String::from_utf8_lossy(&bytes);
    *budget -= 1;

    let opts = Options {
        rate: (rate_pct.max(25) as f64) / 100.0,
        od: od_override,
        vibro_adjusted: false,
        star_rating: None,
    };
    let est = estimate(&osu_text, &opts).ok()?;
    let rec = estimate_to_record(beatmap_id, rate_pct, &est)?;
    if od_override.is_none() {
        let _ = db.upsert_dan_estimate(&rec);
        cache_map.insert((beatmap_id, rate_pct), rec.clone());
    }
    Some(rec)
}