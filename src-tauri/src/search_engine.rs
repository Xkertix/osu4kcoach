use crate::db::{CachedMapAnalysis, Database};
use crate::osu_api::{is_valid_osu_file_bytes, OsuClient};
use crate::player_profiler::index_local_osu_content;
use crate::pp_push::pretty_dan_name;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::Arc;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchResultItem {
    pub beatmap_id: i64,
    pub beatmapset_id: i64,
    pub title: String,
    pub artist: String,
    pub version: String,
    pub creator: String,
    pub status: String,
    pub rosu_sr: f64,
    pub bpm: f64,
    pub drain_sec: f64,
    pub ln_ratio: f64,
    pub style: String,
    pub dan_label: Option<String>,
    pub density_profile: Vec<f64>,
    pub source: String,
    pub similarity: f64,
    pub in_lazer_library: bool,
    pub peer_count: i64,
    pub genre_name: String,
    pub language_name: String,
    pub tags: String,
    pub favourite_count: i64,
    pub play_count: i64,
    pub chordjack_score: f64,
    pub speedjack_score: f64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SearchMapsResponse {
    pub items: Vec<SearchResultItem>,
    pub downloaded_count: usize,
    pub used_online: bool,
    pub note: Option<String>,
}

fn url_encode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len() * 2);
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn normalize_text(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut last_space = true;
    for c in s.to_lowercase().chars() {
        if c.is_alphanumeric() {
            out.push(c);
            last_space = false;
        } else if !last_space {
            out.push(' ');
            last_space = true;
        }
    }
    out.trim().to_string()
}

fn bigram_dice(a: &str, b: &str) -> f64 {
    let ca: Vec<char> = a.chars().collect();
    let cb: Vec<char> = b.chars().collect();
    if ca.len() < 2 || cb.len() < 2 {
        return if !a.is_empty() && b.contains(a) { 1.0 } else { 0.0 };
    }
    let mut counts: HashMap<(char, char), i32> = HashMap::new();
    for w in ca.windows(2) {
        *counts.entry((w[0], w[1])).or_insert(0) += 1;
    }
    let mut matches = 0i32;
    for w in cb.windows(2) {
        if let Some(c) = counts.get_mut(&(w[0], w[1])) {
            if *c > 0 {
                *c -= 1;
                matches += 1;
            }
        }
    }
    (2.0 * matches as f64) / ((ca.len() - 1 + cb.len() - 1) as f64)
}

fn best_window_dice(query: &str, target: &str) -> f64 {
    if query.is_empty() || target.is_empty() {
        return 0.0;
    }
    if target.contains(query) {
        return 1.0;
    }
    let q_chars: Vec<char> = query.chars().collect();
    let t_chars: Vec<char> = target.chars().collect();
    if t_chars.len() <= q_chars.len() + 3 {
        return bigram_dice(query, target);
    }
    let mut best = bigram_dice(query, target);
    for word in target.split_whitespace() {
        if word.chars().count() >= 2 {
            let sc = bigram_dice(query, word);
            if sc > best {
                best = sc;
            }
        }
    }
    let win = q_chars.len();
    if win >= 4 {
        let step = (win / 3).max(1);
        let mut i = 0usize;
        while i < t_chars.len() {
            let end = (i + win + 2).min(t_chars.len());
            let sub: String = t_chars[i..end].iter().collect();
            let sc = bigram_dice(query, &sub);
            if sc > best {
                best = sc;
            }
            if end == t_chars.len() {
                break;
            }
            i += step;
        }
    }
    best
}

fn similarity_score(
    norm_q: &str,
    title: &str,
    artist: &str,
    version: &str,
    creator: &str,
    tags: &str,
) -> f64 {
    let nt = normalize_text(title);
    let na = normalize_text(artist);
    let nv = normalize_text(version);
    let nc = normalize_text(creator);
    let ntags = normalize_text(tags);
    let combined = format!("{na} {nt} {nv} {nc}");

    let mut score = 0.0_f64;
    if nt == norm_q {
        score += 2.6;
    } else if nt.contains(norm_q) {
        score += 1.6;
    } else if na.contains(norm_q) {
        score += 1.25;
    } else if nv.contains(norm_q) {
        score += 0.95;
    } else if combined.contains(norm_q) {
        score += 1.1;
    } else if ntags.contains(norm_q) {
        score += 0.65;
    }

    let q_words: Vec<&str> = norm_q.split_whitespace().collect();
    let is_acronym = q_words.len() >= 2 && q_words.iter().all(|w| w.chars().count() == 1);
    if is_acronym {
        let q_compact: String = q_words.iter().copied().collect();
        let no_sp = |x: &str| -> String { x.chars().filter(|c| !c.is_whitespace()).collect() };
        let has_spaced = |x: &str| -> bool {
            x.split_whitespace()
                .collect::<Vec<_>>()
                .windows(q_words.len())
                .any(|w| w == q_words.as_slice())
        };
        let nt_c = no_sp(&nt);
        let na_c = no_sp(&na);
        let nv_c = no_sp(&nv);
        let nc_c = no_sp(&nc);
        if nt_c == q_compact || has_spaced(&nt) {
            return 3.6;
        } else if na_c == q_compact || has_spaced(&na) {
            return 2.1;
        } else if nv_c == q_compact || has_spaced(&nv) {
            return 1.6;
        } else if nc_c == q_compact || has_spaced(&nc) {
            return 1.5;
        } else if has_spaced(&ntags) {
            return 0.9;
        }
        return 0.0;
    }
    if !q_words.is_empty() {
        let meaningful: Vec<&str> = q_words.iter().copied().filter(|w| w.chars().count() >= 2).collect();
        let eff_words = if meaningful.is_empty() { &q_words } else { &meaningful };
        let mut hits = 0usize;
        for w in eff_words {
            if combined.contains(w) || ntags.contains(w) {
                hits += 1;
            } else if w.chars().count() >= 4 && best_window_dice(w, &combined) >= 0.75 {
                hits += 1;
            }
        }
        score += (hits as f64 / eff_words.len() as f64) * 0.9;
    }

    let best_dice = best_window_dice(norm_q, &nt)
        .max(best_window_dice(norm_q, &na) * 0.9)
        .max(best_window_dice(norm_q, &combined) * 0.95);
    score += best_dice;
    score
}

fn extract_url_id(q: &str) -> Option<(bool, i64)> {
    let lower = q.trim().to_ascii_lowercase();
    for (marker, is_set) in [
        ("beatmapsets/", true),
        ("/s/", true),
        ("beatmaps/", false),
        ("/b/", false),
    ] {
        if let Some(pos) = lower.find(marker) {
            let rest = &lower[pos + marker.len()..];
            let digits: String = rest.chars().take_while(|c| c.is_ascii_digit()).collect();
            if let Ok(id) = digits.parse::<i64>() {
                if id > 0 {
                    return Some((is_set, id));
                }
            }
        }
    }
    if !lower.is_empty()
        && lower.chars().all(|c| c.is_ascii_digit())
        && lower.len() >= 3
        && lower.len() <= 10
    {
        if let Ok(id) = lower.parse::<i64>() {
            if id > 0 {
                return Some((false, id));
            }
        }
    }
    None
}

async fn get_oauth_token(db: &Database, http: &reqwest::Client) -> Result<String, String> {
    if let Ok(Some(tok)) = db.get_valid_token() {
        return Ok(tok);
    }
    let cfg = db
        .get_config()
        .map_err(|e| format!("Błąd konfiguracji: {e}"))?
        .ok_or_else(|| "Najpierw skonfiguruj konto osu! w Ustawieniach.".to_string())?;
    if cfg.client_id.trim().is_empty() || cfg.client_secret.trim().is_empty() {
        return Err("Brak Client ID / Client Secret w Ustawieniach.".to_string());
    }
    let body = serde_json::json!({
        "client_id": cfg.client_id.trim(),
        "client_secret": cfg.client_secret.trim(),
        "grant_type": "client_credentials",
        "scope": "public"
    });
    let resp = http
        .post("https://osu.ppy.sh/oauth/token")
        .json(&body)
        .send()
        .await
        .map_err(|e| format!("Błąd połączenia z osu! OAuth: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Błąd autoryzacji osu! API: HTTP {}", resp.status()));
    }
    let v: Value = resp
        .json()
        .await
        .map_err(|e| format!("Nieprawidłowa odpowiedź OAuth: {e}"))?;
    let tok = v
        .get("access_token")
        .and_then(|x| x.as_str())
        .ok_or_else(|| "Brak access_token w odpowiedzi osu!".to_string())?
        .to_string();
    let exp = v.get("expires_in").and_then(|x| x.as_i64()).unwrap_or(86_400);
    let _ = db.save_token(&tok, exp);
    Ok(tok)
}

fn search_local_items(
    db: &Database,
    query: &str,
    limit: usize,
) -> Vec<SearchResultItem> {
    let norm_q = normalize_text(query);
    if norm_q.is_empty() {
        return Vec::new();
    }
    let id_hint = extract_url_id(query).map(|(_, id)| id);
    let beatmaps = db.list_beatmaps().unwrap_or_default();
    let mut metrics_100 = HashMap::new();
    if let Ok(all_m) = db.list_all_beatmap_rate_metrics() {
        for m in all_m {
            if m.rate_pct == 100 {
                metrics_100.insert(m.beatmap_id, m);
            }
        }
    }
    let mut meta_map: HashMap<i64, CachedMapAnalysis> = HashMap::new();
    if let Ok(rows) = db.list_all_cached_meta() {
        for r in rows {
            meta_map.insert(r.beatmap_id, r);
        }
    }
    let mut dan_map = HashMap::new();
    if let Ok(rows) = db.list_all_dan_estimates() {
        for d in rows {
            if d.rate_pct == 100 {
                dan_map.insert(d.beatmap_id, d);
            }
        }
    }
    let peers = db.get_peer_count_map_any_tier().unwrap_or_default();

    let mut scored: Vec<(f64, SearchResultItem)> = Vec::new();
    for bm in beatmaps {
        if bm.key_count != 4 {
            continue;
        }
        if bm.beatmap_id.unsigned_abs() > 9_007_199_254_740_991 {
            continue;
        }
        if bm.beatmap_id < 0
            && (bm.osu_file_path.trim().is_empty()
                || !std::path::Path::new(&bm.osu_file_path).is_file())
        {
            continue;
        }
        let meta = meta_map.get(&bm.beatmap_id);
        let id_exact = id_hint.is_some_and(|id| bm.beatmap_id == id || bm.beatmapset_id == id);
        let (title, artist, version, creator, genre_name, language_name, tags, favs, plays, cj_s, sj_s, wave) =
            match meta {
                Some(c) => (
                    c.title.clone(),
                    c.artist.clone(),
                    c.version.clone(),
                    c.creator.clone(),
                    c.genre_name.clone(),
                    c.language_name.clone(),
                    c.tags.clone(),
                    c.favourite_count,
                    c.play_count,
                    c.chordjack_score,
                    c.speedjack_score,
                    c.density_profile.clone(),
                ),
                None => continue,
            };
        let sim = if id_exact {
            4.0
        } else {
            similarity_score(&norm_q, &title, &artist, &version, &creator, &tags)
        };
        if !id_exact && sim < 0.78 {
            continue;
        }
        let rosu_sr = metrics_100
            .get(&bm.beatmap_id)
            .map(|m| m.rosu_sr)
            .unwrap_or_else(|| meta.map(|c| c.star_rating).unwrap_or(0.0));
        let dan_rec = dan_map.get(&bm.beatmap_id);
        let dan_label = dan_rec.map(|d| pretty_dan_name(&d.display_name, d.family == "ln"));
        let style = crate::dan_engine::resolve_display_style(
            &bm.dominant_style,
            bm.ln_ratio,
            dan_rec,
            false,
        );
        let peer_count = peers.get(&bm.beatmap_id).copied().unwrap_or(0);

        scored.push((
            sim,
            SearchResultItem {
                beatmap_id: bm.beatmap_id,
                beatmapset_id: bm.beatmapset_id,
                title,
                artist,
                version,
                creator,
                status: bm.ranked_status,
                rosu_sr,
                bpm: bm.bpm_mode,
                drain_sec: bm.drain_sec,
                ln_ratio: bm.ln_ratio,
                style,
                dan_label,
                density_profile: wave,
                source: "local".to_string(),
                similarity: sim,
                in_lazer_library: bm.in_lazer_library,
                peer_count,
                genre_name,
                language_name,
                tags,
                favourite_count: favs,
                play_count: plays,
                chordjack_score: cj_s,
                speedjack_score: sj_s,
            },
        ));
    }

    scored.sort_by(|a, b| {
        b.0.total_cmp(&a.0)
            .then_with(|| b.1.peer_count.cmp(&a.1.peer_count))
            .then_with(|| a.1.beatmap_id.cmp(&b.1.beatmap_id))
    });
    scored.into_iter().take(limit.max(1)).map(|(_, it)| it).collect()
}

pub async fn search_and_fetch_maps(
    db: &Arc<Database>,
    api: &Arc<OsuClient>,
    osu_cache_dir: &Path,
    query: &str,
    force_online: bool,
    limit: usize,
) -> Result<SearchMapsResponse, String> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Ok(SearchMapsResponse {
            items: Vec::new(),
            downloaded_count: 0,
            used_online: false,
            note: Some("Wpisz nazwę mapy, artystę lub link z osu!.".to_string()),
        });
    }

    let mut items = search_local_items(db, trimmed, limit);
    let should_fetch_online = force_online || items.is_empty();
    if !should_fetch_online {
        return Ok(SearchMapsResponse {
            items,
            downloaded_count: 0,
            used_online: false,
            note: None,
        });
    }

    let http = reqwest::Client::builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .map_err(|e| format!("Błąd klienta HTTP: {e}"))?;
    let token = match get_oauth_token(db, &http).await {
        Ok(t) => t,
        Err(err) => {
            return Ok(SearchMapsResponse {
                items,
                downloaded_count: 0,
                used_online: false,
                note: Some(err),
            });
        }
    };

    let sets: Vec<Value> = match extract_url_id(trimmed) {
        Some((true, sid)) => {
            let url = format!("https://osu.ppy.sh/api/v2/beatmapsets/{sid}");
            let r = http.get(&url).bearer_auth(&token).send().await;
            match r {
                Ok(resp) if resp.status().is_success() => {
                    resp.json::<Value>().await.ok().into_iter().collect()
                }
                _ => Vec::new(),
            }
        }
        Some((false, bid)) => {
            let url = format!("https://osu.ppy.sh/api/v2/beatmaps/{bid}");
            let r = http.get(&url).bearer_auth(&token).send().await;
            let mut set_id = None;
            if let Ok(resp) = r {
                if resp.status().is_success() {
                    if let Ok(v) = resp.json::<Value>().await {
                        set_id = v.get("beatmapset_id").and_then(|x| x.as_i64());
                    }
                }
            }
            if let Some(sid) = set_id {
                let s_url = format!("https://osu.ppy.sh/api/v2/beatmapsets/{sid}");
                match http.get(&s_url).bearer_auth(&token).send().await {
                    Ok(resp) if resp.status().is_success() => {
                        resp.json::<Value>().await.ok().into_iter().collect()
                    }
                    _ => Vec::new(),
                }
            } else {
                Vec::new()
            }
        }
        None => {
            let enc = url_encode_query(trimmed);
            let url = format!("https://osu.ppy.sh/api/v2/beatmapsets/search?m=3&q={enc}&s=any");
            let resp = http
                .get(&url)
                .bearer_auth(&token)
                .send()
                .await
                .map_err(|e| format!("Błąd wyszukiwania w osu! API: {e}"))?;
            if !resp.status().is_success() {
                return Ok(SearchMapsResponse {
                    items,
                    downloaded_count: 0,
                    used_online: true,
                    note: Some(format!("osu! API zwróciło HTTP {}", resp.status())),
                });
            }
            let v: Value = resp
                .json()
                .await
                .map_err(|e| format!("Nieprawidłowa odpowiedź osu! API: {e}"))?;
            v.get("beatmapsets")
                .and_then(|x| x.as_array())
                .cloned()
                .unwrap_or_default()
        }
    };

    let _ = std::fs::create_dir_all(osu_cache_dir);
    let existing_ids: HashSet<i64> = items.iter().map(|x| x.beatmap_id).collect();
    let mut downloaded_items: Vec<SearchResultItem> = Vec::new();
    let mut dan_cache = HashMap::new();
    let mut dan_budget = 10usize;
    let now_utc = chrono::Utc::now().timestamp();
    let norm_q = normalize_text(trimmed);

    'outer: for set in sets.iter().take(8) {
        let set_id = set.get("id").and_then(|x| x.as_i64()).unwrap_or(0);
        let title = set.get("title").and_then(|x| x.as_str()).unwrap_or("").to_string();
        let artist = set.get("artist").and_then(|x| x.as_str()).unwrap_or("").to_string();
        let creator = set.get("creator").and_then(|x| x.as_str()).unwrap_or("").to_string();
        let status = set.get("status").and_then(|x| x.as_str()).unwrap_or("unranked").to_string();
        let favs = set.get("favourite_count").and_then(|x| x.as_i64()).unwrap_or(0);
        let plays = set.get("play_count").and_then(|x| x.as_i64()).unwrap_or(0);
        let tags = set.get("tags").and_then(|x| x.as_str()).unwrap_or("").to_string();
        let genre_name = set
            .get("genre")
            .and_then(|g| g.get("name"))
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let language_name = set
            .get("language")
            .and_then(|g| g.get("name"))
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let Some(bms) = set.get("beatmaps").and_then(|x| x.as_array()) else {
            continue;
        };

        for bm in bms {
            if downloaded_items.len() >= 10 {
                break 'outer;
            }
            let mode_int = bm.get("mode_int").and_then(|x| x.as_i64()).unwrap_or(-1);
            let cs = bm.get("cs").and_then(|x| x.as_f64()).unwrap_or(0.0);
            if mode_int != 3 || (cs - 4.0).abs() > 0.01 {
                continue;
            }
            let bmid = bm.get("id").and_then(|x| x.as_i64()).unwrap_or(0);
            if bmid <= 0 || existing_ids.contains(&bmid) {
                continue;
            }
            let version = bm.get("version").and_then(|x| x.as_str()).unwrap_or("4K").to_string();

            let osu_path = osu_cache_dir.join(format!("{bmid}.osu"));
            let was_on_disk = osu_path.is_file();
            let was_in_db = db.get_beatmap(bmid).ok().flatten().is_some();
            let bytes = if was_on_disk {
                std::fs::read(&osu_path).unwrap_or_default()
            } else {
                match api.fetch_osu_file_bytes(bmid).await {
                    Ok(b) if is_valid_osu_file_bytes(&b) => {
                        let _ = std::fs::write(&osu_path, &b);
                        b
                    }
                    _ => continue,
                }
            };
            if !is_valid_osu_file_bytes(&bytes) {
                continue;
            }
            let content = String::from_utf8_lossy(&bytes).into_owned();
            let path_str = osu_path.to_string_lossy().to_string();
            let Ok((bm_rec, rate_rec)) =
                index_local_osu_content(db, &content, &path_str, &status, false, now_utc)
            else {
                continue;
            };
            let _ = db.update_beatmap_status_and_set(bmid, set_id, &status);

            let parsed_wave = crate::osu_parser::parse_osu_4k(&content).ok();
            let (avg_nps, peak_nps, ln_pct, cj_s, sj_s, st_s, tc_s, style_lbl, wave) =
                match parsed_wave {
                    Some(p) => (
                        p.avg_nps,
                        p.peak_nps,
                        p.ln_percent,
                        p.chordjack_score,
                        p.speedjack_score,
                        p.stream_score,
                        p.tech_score,
                        p.style_label,
                        p.density_profile,
                    ),
                    None => (0.0, 0.0, bm_rec.ln_ratio * 100.0, 0.0, 0.0, 0.0, 0.0, String::new(), Vec::new()),
                };

            let cache_meta = CachedMapAnalysis {
                beatmap_id: bmid,
                beatmapset_id: set_id,
                title: title.clone(),
                artist: artist.clone(),
                version: version.clone(),
                creator: creator.clone(),
                status: status.clone(),
                star_rating: rate_rec.rosu_sr,
                bpm: bm_rec.bpm_mode,
                total_length: bm_rec.drain_sec.round() as i64,
                hit_length: bm_rec.drain_sec.round() as i64,
                genre_id: 0,
                genre_name: genre_name.clone(),
                language_id: 0,
                language_name: language_name.clone(),
                tags: tags.clone(),
                favourite_count: favs,
                play_count: plays,
                avg_nps,
                peak_nps,
                ln_percent: ln_pct,
                chordjack_score: cj_s,
                speedjack_score: sj_s,
                stream_score: st_s,
                tech_score: tc_s,
                style_label: style_lbl,
                density_profile: wave.clone(),
            };
            let _ = db.upsert_light_cache_meta(&cache_meta);

            let dan_rec = crate::dan_engine::get_or_compute_dan(
                db,
                bmid,
                &path_str,
                Some(osu_cache_dir),
                100,
                None,
                &mut dan_cache,
                &mut dan_budget,
            );
            let dan_label = dan_rec
                .as_ref()
                .map(|d| pretty_dan_name(&d.display_name, d.family == "ln"));
            let style = crate::dan_engine::resolve_display_style(
                &bm_rec.dominant_style,
                bm_rec.ln_ratio,
                dan_rec.as_ref(),
                false,
            );
            let sim = similarity_score(&norm_q, &title, &artist, &version, &creator, &tags);

            let actual_in_lib = db
                .get_beatmap(bmid)
                .ok()
                .flatten()
                .map(|x| x.in_lazer_library)
                .unwrap_or(false);
            let item_source = if was_on_disk || was_in_db {
                "local".to_string()
            } else {
                "downloaded".to_string()
            };

            downloaded_items.push(SearchResultItem {
                beatmap_id: bmid,
                beatmapset_id: set_id,
                title: title.clone(),
                artist: artist.clone(),
                version,
                creator: creator.clone(),
                status: status.clone(),
                rosu_sr: rate_rec.rosu_sr,
                bpm: bm_rec.bpm_mode,
                drain_sec: bm_rec.drain_sec,
                ln_ratio: bm_rec.ln_ratio,
                style,
                dan_label,
                density_profile: wave,
                source: item_source,
                similarity: sim,
                in_lazer_library: actual_in_lib,
                peer_count: 0,
                genre_name: genre_name.clone(),
                language_name: language_name.clone(),
                tags: tags.clone(),
                favourite_count: favs,
                play_count: plays,
                chordjack_score: cj_s,
                speedjack_score: sj_s,
            });
        }
    }

    let downloaded_count = downloaded_items
        .iter()
        .filter(|x| x.source == "downloaded")
        .count();
    items.extend(downloaded_items);
    items.sort_by(|a, b| {
        (b.source == "downloaded")
            .cmp(&(a.source == "downloaded"))
            .then_with(|| b.similarity.total_cmp(&a.similarity))
            .then_with(|| a.beatmap_id.cmp(&b.beatmap_id))
    });
    items.truncate(limit.max(1));

    let note = if items.is_empty() {
        Some("Nie znaleziono pasujących map 4K w osu!.".to_string())
    } else if downloaded_count > 0 {
        Some(format!("Pobrano {downloaded_count} map 4K prosto do apki!"))
    } else {
        None
    };

    Ok(SearchMapsResponse {
        items,
        downloaded_count,
        used_online: true,
        note,
    })
}