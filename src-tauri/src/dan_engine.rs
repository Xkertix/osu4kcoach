use crate::db::{DanEstimateRecord, Database};
use dan_calc::{estimate, Family, Options, PlayedOd};
use serde_json::Value;
use serde::{Deserialize, Serialize};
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
#[derive(Debug, Clone, Copy, Default)]
struct MsdScores {
    stream: f64,
    js: f64,
    hs: f64,
    sj: f64,
    cj: f64,
    tech: f64,
}

impl MsdScores {
    fn best_non_jack(&self) -> f64 {
        self.stream.max(self.js).max(self.hs).max(self.tech)
    }

    fn count_non_jack_above(&self, threshold: f64) -> usize {
        [self.stream, self.js, self.hs, self.tech]
            .into_iter()
            .filter(|&v| v > threshold)
            .count()
    }

    fn is_clear_hs(&self) -> bool {
        self.hs >= 12.0
            && self.hs > self.sj + 2.0
            && self.hs > self.cj + 1.0
            && self.hs >= self.js - 0.15
            && self.hs >= self.stream + 0.5
            && self.hs >= self.tech - 0.5
    }

    fn top_non_jack(&self) -> &'static str {
        if self.is_clear_hs() {
            "hs"
        } else if self.js >= self.tech && self.js >= self.stream {
            "js"
        } else if self.tech >= self.stream {
            "tech"
        } else {
            "stream"
        }
    }
}

fn parse_msd_scores(msd_json: &str) -> Option<MsdScores> {
    if msd_json.trim().is_empty() || msd_json.trim() == "[]" {
        return None;
    }
    let pairs: Vec<(String, f64)> = serde_json::from_str(msd_json).ok()?;
    let mut m = MsdScores::default();
    let mut any = false;
    for (k, v) in pairs {
        if !v.is_finite() || v <= 0.0 {
            continue;
        }
        match k.as_str() {
            "Stream" => { m.stream = v; any = true; }
            "Jumpstream" => { m.js = v; any = true; }
            "Handstream" => { m.hs = v; any = true; }
            "JackSpeed" => { m.sj = v; any = true; }
            "Chordjack" => { m.cj = v; any = true; }
            "Technical" => { m.tech = v; any = true; }
            _ => {}
        }
    }
    if any { Some(m) } else { None }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct StyleMixEntry {
    pub key: String,
    pub pct: f64,
}

fn canonical_msd_style_key(raw: &str) -> Option<&'static str> {
    match raw.trim().to_ascii_lowercase().as_str() {
        "jumpstream" | "js" => Some("js"),
        "handstream" | "hs" => Some("hs"),
        "stream" => Some("stream"),
        "stamina" => Some("stamina"),
        "technical" | "tech" => Some("tech"),
        "chordjack" | "cj" => Some("cj"),
        "jackspeed" | "speedjack" | "sj" => Some("speedjack"),
        "ln" => Some("ln"),
        "speed" => Some("speed"),
        _ => None,
    }
}

pub fn parse_msd_entries(msd_json: &str) -> Vec<(String, f64)> {
    let trimmed = msd_json.trim();
    if trimmed.is_empty() || trimmed == "[]" {
        return Vec::new();
    }
    let Ok(pairs) = serde_json::from_str::<Vec<(String, f64)>>(trimmed) else {
        return Vec::new();
    };
    pairs
        .into_iter()
        .filter(|(_, v)| v.is_finite() && *v > 0.0)
        .collect()
}

pub fn normalize_style_mix_entries(
    raw: Vec<(String, f64)>,
    max_count: usize,
    sharpen: bool,
) -> Vec<StyleMixEntry> {
    if max_count == 0 {
        return Vec::new();
    }
    let mut cleaned: Vec<(String, f64)> = Vec::new();
    for (k, v) in raw {
        if !v.is_finite() || v <= 0.0 {
            continue;
        }
        let Some(canon) = canonical_msd_style_key(&k) else {
            continue;
        };
        if let Some(existing) = cleaned.iter_mut().find(|(ek, _)| ek == canon) {
            if v > existing.1 {
                existing.1 = v;
            }
        } else {
            cleaned.push((canon.to_string(), v));
        }
    }
    if cleaned.is_empty() {
        return Vec::new();
    }
    cleaned.sort_by(|a, b| b.1.total_cmp(&a.1).then_with(|| a.0.cmp(&b.0)));

    let min_val = cleaned.iter().map(|(_, v)| *v).fold(f64::INFINITY, f64::min);
    let max_val = cleaned.iter().map(|(_, v)| *v).fold(0.0_f64, f64::max);

    let mut weighted: Vec<(String, f64)> = cleaned
        .into_iter()
        .take(max_count)
        .map(|(k, v)| {
            let w = if sharpen && max_val > min_val + 0.05 {
                let floor = (min_val * 0.72).max(0.0);
                let delta = (v - floor).max(0.0);
                delta * delta
            } else {
                v
            };
            (k, if w.is_finite() && w > 0.0 { w } else { 0.0 })
        })
        .collect();

    let sum: f64 = weighted.iter().map(|(_, w)| *w).sum();
    if !sum.is_finite() || sum <= 0.0 {
        return Vec::new();
    }

    let raw_pcts: Vec<f64> = weighted.iter().map(|(_, w)| (w / sum) * 100.0).collect();
    // Round to integer percentages keeping total == 100 when non-empty.
    let mut rounded: Vec<f64> = raw_pcts.iter().map(|p| p.round()).collect();
    let total_rounded: f64 = rounded.iter().sum();
    let diff = 100.0 - total_rounded;
    if diff.abs() >= 1.0 && !rounded.is_empty() {
        rounded[0] = (rounded[0] + diff).max(0.0);
    }

    let mut out = Vec::with_capacity(weighted.len());
    for ((k, _), pct) in weighted.drain(..).zip(rounded.drain(..)) {
        if pct.is_finite() && pct > 0.0 {
            out.push(StyleMixEntry { key: k, pct });
        }
    }
    let _ = raw_pcts.len();
    out
}

/// Computes a normalized multi-style breakdown from `dan_estimates_cache.msd_json`
/// with fallback to `beatmap_analysis_cache` heuristic scores `(cj, sj, stream, tech, ln_pct)`.
pub fn compute_style_mix(
    msd_json: Option<&str>,
    cache_scores: Option<(f64, f64, f64, f64, f64)>,
    ln_ratio: f64,
    max_count: usize,
) -> Vec<StyleMixEntry> {
    if let Some(mj) = msd_json {
        let msd_pairs: Vec<(String, f64)> = parse_msd_entries(mj)
            .into_iter()
            .filter(|(k, _)| !k.eq_ignore_ascii_case("overall"))
            .collect();
        if msd_pairs.len() >= 2 {
            let mix = normalize_style_mix_entries(msd_pairs, max_count, true);
            if !mix.is_empty() {
                return mix;
            }
        }
    }
    if let Some((cj, sj, stream, tech, ln_pct)) = cache_scores {
        let mut raw = vec![
            ("cj".to_string(), cj),
            ("speedjack".to_string(), sj),
            ("stream".to_string(), stream),
            ("tech".to_string(), tech),
        ];
        let eff_ln = if ln_pct.is_finite() && ln_pct > 0.0 {
            ln_pct
        } else if ln_ratio.is_finite() && ln_ratio > 0.0 {
            ln_ratio * 100.0
        } else {
            0.0
        };
        if eff_ln >= 12.0 {
            raw.push(("ln".to_string(), eff_ln));
        }
        return normalize_style_mix_entries(raw, max_count, false);
    }
    Vec::new()
}

pub fn resolve_display_style(
    bm_style: &str,
    ln_ratio: f64,
    dan_opt: Option<&DanEstimateRecord>,
    preserve_ln_tile: bool,
) -> String {
    let raw_bm = bm_style.trim().to_ascii_lowercase();
    let fallback_bm = || -> String {
        if raw_bm.is_empty() {
            "stream".to_string()
        } else {
            raw_bm.clone()
        }
    };
    if ln_ratio >= 0.45 {
        if preserve_ln_tile {
            if let Some(d) = dan_opt {
                let t = d.primary_tile.trim().to_ascii_lowercase();
                if t.starts_with("ln") {
                    return t;
                }
            }
        }
        return "ln".to_string();
    }
    let Some(d) = dan_opt else {
        return fallback_bm();
    };
    let tile = d.primary_tile.trim().to_ascii_lowercase();
    if d.family == "ln" {
        if preserve_ln_tile && tile.starts_with("ln") {
            return tile;
        }
        return "ln".to_string();
    }
    if raw_bm == "sv" {
        return "sv".to_string();
    }
    let msd = parse_msd_scores(&d.msd_json);

    // Fix false-positive "speedjack" (caused by legacy unscaled 140ms threshold in osu_parser)
    if raw_bm == "speedjack" {
        if let Some(m) = msd {
            let best_nj = m.best_non_jack();
            if m.sj >= m.cj - 0.3 && m.sj >= best_nj - 2.0 {
                return "speedjack".to_string();
            } else if m.cj >= best_nj - 1.5 && m.cj >= m.sj {
                return "cj".to_string();
            } else {
                return m.top_non_jack().to_string();
            }
        }
        return "speedjack".to_string();
    }

    // Replace generic dan-calc "jack" tile with specific "cj" / "speedjack" (or true non-jack style)
    if tile == "jack" {
        if let Some(m) = msd {
            let best_nj = m.best_non_jack();
            let best_jack = m.cj.max(m.sj);
            let jack_outclassed = m.count_non_jack_above(best_jack + 1.0) >= 2 && best_jack < best_nj - 2.5;
            if raw_bm == "hs" && m.hs >= best_jack {
                return "hs".to_string();
            } else if best_jack < best_nj - 4.5 || jack_outclassed {
                if !matches!(raw_bm.as_str(), "" | "jack" | "speedjack" | "cj" | "stamina" | "speed") {
                    return raw_bm;
                }
                return m.top_non_jack().to_string();
            } else if m.sj > m.cj + 0.3 {
                return "speedjack".to_string();
            } else {
                return "cj".to_string();
            }
        }
        return if raw_bm == "speedjack" || raw_bm == "cj" {
            raw_bm
        } else {
            "cj".to_string()
        };
    }

    // Unlock real Handstream charts that legacy osu_parser hid under speed/stream/js
    if raw_bm == "hs" {
        return "hs".to_string();
    }
    if let Some(m) = msd {
        if m.is_clear_hs() {
            return "hs".to_string();
        }
    }

    if tile == "stamina" || (raw_bm == "stamina" && tile.is_empty()) {
        if let Some(m) = msd {
            return m.top_non_jack().to_string();
        }
        if !raw_bm.is_empty() && raw_bm != "stamina" {
            return raw_bm;
        }
    }

    if tile == "tech" && raw_bm != "tech" {
        if let Some(m) = msd {
            if m.js > m.tech + 0.5 && m.js >= m.stream && m.js >= m.hs {
                return "js".to_string();
            }
        }
    }

    if !tile.is_empty() {
        tile
    } else {
        fallback_bm()
    }
}

pub fn resolve_practice_style_override(
    bm_style: &str,
    ln_pct: f64,
    dan_opt: Option<&DanEstimateRecord>,
) -> Option<&'static str> {
    if ln_pct >= 45.0 {
        return None;
    }
    let raw_bm = bm_style.trim().to_ascii_lowercase();
    if raw_bm == "sv" {
        return Some("sv");
    }
    let d = dan_opt?;
    if d.family == "ln" {
        return Some("ln");
    }
    let m = parse_msd_scores(&d.msd_json)?;
    if raw_bm == "speedjack" {
        let best_nj = m.best_non_jack();
        if m.sj >= m.cj - 0.3 && m.sj >= best_nj - 2.0 {
            return Some("speedjack");
        } else if m.cj >= best_nj - 1.5 && m.cj >= m.sj {
            return Some("cj");
        } else {
            return Some(m.top_non_jack());
        }
    }
    let tile = d.primary_tile.trim().to_ascii_lowercase();
    if tile == "jack" {
        let best_nj = m.best_non_jack();
        let best_jack = m.cj.max(m.sj);
        let jack_outclassed = m.count_non_jack_above(best_jack + 1.0) >= 2 && best_jack < best_nj - 2.5;
        if raw_bm == "hs" && m.hs >= best_jack {
            return Some("hs");
        } else if best_jack < best_nj - 4.5 || jack_outclassed {
            if !matches!(raw_bm.as_str(), "" | "jack" | "speedjack" | "cj" | "stamina" | "speed") {
                return None;
            }
            return Some(m.top_non_jack());
        } else if m.sj > m.cj + 0.3 {
            return Some("speedjack");
        } else {
            return Some("cj");
        }
    }
    if raw_bm != "cj" && raw_bm != "hs" && m.is_clear_hs() {
        return Some("hs");
    }
    if tile == "stamina" || raw_bm == "stamina" {
        return Some(m.top_non_jack());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mk_dan(primary_tile: &str, family: &str, msd_json: &str) -> DanEstimateRecord {
        DanEstimateRecord {
            beatmap_id: 1,
            rate_pct: 100,
            family: family.to_string(),
            display_name: "10".to_string(),
            raw_dan: 10.0,
            confidence: 0.72,
            rice_raw_dan: Some(10.0),
            rice_display_name: Some("10".to_string()),
            ln_raw_dan: None,
            ln_display_name: None,
            is_hybrid: false,
            primary_tile: primary_tile.to_string(),
            tiles_json: "[]".to_string(),
            msd_json: msd_json.to_string(),
            ln_ratio: 0.0,
        }
    }

    #[test]
    fn resolves_jack_and_false_speedjack_and_hs() {
        let xmas_cj = mk_dan(
            "jack",
            "rice",
            r#"[["Stream",15.0],["Jumpstream",17.0],["Handstream",13.1],["JackSpeed",18.0],["Chordjack",21.9],["Technical",16.8]]"#,
        );
        assert_eq!(resolve_display_style("speedjack", 0.04, Some(&xmas_cj), false), "cj");
        assert_eq!(resolve_practice_style_override("speedjack", 4.4, Some(&xmas_cj)), Some("cj"));

        let fd_4d = mk_dan(
            "stamina",
            "rice",
            r#"[["Stream",21.2],["Jumpstream",27.6],["Handstream",27.5],["JackSpeed",15.9],["Chordjack",18.4],["Technical",25.2]]"#,
        );
        assert_eq!(resolve_display_style("speedjack", 0.02, Some(&fd_4d), false), "hs");
        assert_eq!(resolve_practice_style_override("speedjack", 2.1, Some(&fd_4d)), Some("hs"));

        let tml_12 = mk_dan(
            "stamina",
            "rice",
            r#"[["Stream",20.3],["Jumpstream",26.1],["Handstream",15.3],["JackSpeed",14.9],["Chordjack",16.0],["Technical",20.8]]"#,
        );
        assert_eq!(resolve_display_style("speedjack", 0.005, Some(&tml_12), false), "js");

        let lone_digger = mk_dan(
            "jack",
            "rice",
            r#"[["Stream",13.9],["Jumpstream",17.4],["Handstream",16.3],["JackSpeed",12.3],["Chordjack",17.5],["Technical",20.9]]"#,
        );
        assert_eq!(resolve_display_style("js", 0.014, Some(&lone_digger), false), "cj");

        let true_sj = mk_dan(
            "jack",
            "rice",
            r#"[["Stream",18.0],["Jumpstream",23.0],["Handstream",20.9],["JackSpeed",30.9],["Chordjack",30.0],["Technical",21.0]]"#,
        );
        assert_eq!(resolve_display_style("speedjack", 0.0, Some(&true_sj), false), "speedjack");

        let lacrima = mk_dan(
            "jack",
            "rice",
            r#"[["Stream",14.0],["Jumpstream",17.4],["Handstream",11.3],["JackSpeed",9.7],["Chordjack",10.4],["Technical",16.6]]"#,
        );
        assert_eq!(resolve_display_style("js", 0.02, Some(&lacrima), false), "js");

        let bosom = mk_dan(
            "jack",
            "rice",
            r#"[["Stream",17.1],["Jumpstream",23.9],["Handstream",24.7],["JackSpeed",13.1],["Chordjack",21.8],["Technical",25.0]]"#,
        );
        assert_eq!(resolve_display_style("hs", 0.0, Some(&bosom), false), "hs");

        let xmas_js_hs = mk_dan(
            "stamina",
            "rice",
            r#"[["Stream",19.8],["Jumpstream",21.1],["Handstream",24.4],["JackSpeed",15.3],["Chordjack",17.4],["Technical",22.9]]"#,
        );
        assert_eq!(resolve_practice_style_override("speed", 3.1, Some(&xmas_js_hs)), Some("hs"));
        assert_eq!(resolve_display_style("speed", 0.03, Some(&xmas_js_hs), false), "hs");
    }

    #[test]
    fn stamina_does_not_override_jumpstream_in_display_or_practice() {
        let jof_vol1 = mk_dan(
            "stamina",
            "rice",
            r#"[["Stream",18.2],["Jumpstream",23.5],["Handstream",17.0],["JackSpeed",12.1],["Chordjack",14.0],["Technical",16.5]]"#,
        );
        assert_eq!(resolve_display_style("stamina", 0.02, Some(&jof_vol1), false), "js");
        assert_eq!(resolve_display_style("js", 0.02, Some(&jof_vol1), false), "js");
        assert_eq!(resolve_practice_style_override("stamina", 2.0, Some(&jof_vol1)), Some("js"));
        assert_eq!(resolve_display_style("js", 0.02, Some(&mk_dan("stamina", "rice", "[]")), false), "js");
    }

    #[test]
    fn resolves_grayedout_js_and_mood_breaker_cj() {
        let grayedout_130 = mk_dan(
            "tech",
            "rice",
            r#"[["Stream",18.82],["Jumpstream",24.69],["Handstream",23.16],["Stamina",24.34],["JackSpeed",17.06],["Chordjack",20.90],["Technical",23.80]]"#,
        );
        assert_eq!(resolve_display_style("js", 0.171, Some(&grayedout_130), false), "js");

        let mood_breaker = mk_dan(
            "jack",
            "rice",
            r#"[["Stream",17.78],["Jumpstream",23.21],["Handstream",19.30],["Stamina",23.05],["JackSpeed",18.82],["Chordjack",24.67],["Technical",21.70]]"#,
        );
        assert_eq!(resolve_display_style("hs", 0.016, Some(&mood_breaker), false), "cj");
    }

    #[test]
    fn normalizes_style_mix_top3_and_handles_zeros() {
        let empty = normalize_style_mix_entries(
            vec![
                ("Jumpstream".to_string(), 0.0),
                ("Stream".to_string(), f64::NAN),
                ("Tech".to_string(), -5.0),
            ],
            3,
            true,
        );
        assert!(empty.is_empty());

        let msd = r#"[["Overall",20.9],["Jumpstream",22.4],["Stamina",20.5],["Technical",18.2],["Handstream",15.1],["Chordjack",12.0]]"#;
        let mix = compute_style_mix(Some(msd), None, 0.02, 3);
        assert_eq!(mix.len(), 3);
        assert_eq!(mix[0].key, "js");
        assert_eq!(mix[1].key, "stamina");
        assert_eq!(mix[2].key, "tech");
        let sum: f64 = mix.iter().map(|e| e.pct).sum();
        assert!((sum - 100.0).abs() < 0.01, "expected sum=100, got {sum}");
        assert!(mix.iter().all(|e| e.pct.is_finite() && e.pct > 0.0));

        // Fallback to beatmap_analysis_cache scores when MSD is missing
        let fb = compute_style_mix(None, Some((10.0, 5.0, 50.0, 30.0, 20.0)), 0.2, 3);
        assert_eq!(fb.len(), 3);
        assert_eq!(fb[0].key, "stream");
        let fb_sum: f64 = fb.iter().map(|e| e.pct).sum();
        assert!((fb_sum - 100.0).abs() < 0.01);
    }

    #[test]
    fn resolves_edamame_not_cj_when_jack_is_outclassed_by_mix() {
        let edamame_14 = mk_dan(
            "jack",
            "rice",
            r#"[["Stream",16.58],["Jumpstream",22.52],["Handstream",22.19],["Stamina",22.73],["JackSpeed",12.42],["Chordjack",19.46],["Technical",23.52],["Overall",23.88],["LN",0.0]]"#,
        );
        let disp = resolve_display_style("js", 0.001, Some(&edamame_14), false);
        assert_eq!(disp, "js", "edamame 1.4x must not be labeled CJ");
        assert_eq!(resolve_practice_style_override("js", 0.1, Some(&edamame_14)), None);
        // When raw_bm is missing or "cj", should pick top non-jack ("tech")
        let disp_no_bm = resolve_display_style("cj", 0.001, Some(&edamame_14), false);
        assert_eq!(disp_no_bm, "tech");

        let doraemon = mk_dan(
            "jack",
            "rice",
            r#"[["Stream",10.7],["Jumpstream",14.8],["Handstream",10.5],["JackSpeed",10.7],["Chordjack",11.1],["Technical",15.2]]"#,
        );
        assert_eq!(resolve_display_style("cj", 0.0, Some(&doraemon), false), "tech");

        // Consistency with Style Mix top-3
        let mix = compute_style_mix(Some(&edamame_14.msd_json), None, 0.001, 3);
        let mix_keys: Vec<&str> = mix.iter().map(|e| e.key.as_str()).collect();
        assert!(mix_keys.contains(&disp.as_str()), "badge '{disp}' should appear in style mix {mix_keys:?}");
    }
}