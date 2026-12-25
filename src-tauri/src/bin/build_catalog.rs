use dan_calc::{estimate, Family, Options};
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use flate2::Compression;
use osu_mania_coach_lib::catalog::{CatalogMetaEntry, CatalogPayload};
use osu_mania_coach_lib::db::{
    AppConfig, BeatmapRateMetricsRecord, BeatmapRecord, DanEstimateRecord, Database,
};
use osu_mania_coach_lib::hash_utils::{md5_hex, resolve_local_beatmap_id, sha256_hex};
use osu_mania_coach_lib::osu_api::OsuClient;
use osu_mania_coach_lib::osu_parser::parse_osu_4k;
use osu_mania_coach_lib::player_profiler::compute_beatmap_rate_metrics_with_mode;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::{self, File};
use std::io::{BufWriter, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;

fn is_probably_4k_mania(path: &Path) -> bool {
    let Ok(mut f) = File::open(path) else { return false };
    let mut buf = [0u8; 4096];
    let n = f.read(&mut buf).unwrap_or(0);
    if n == 0 { return false; }
    let head = String::from_utf8_lossy(&buf[..n]);
    let mut mode_ok = false;
    let mut cs_ok = false;
    for raw in head.lines() {
        let line = raw.trim();
        if let Some(v) = line.strip_prefix("Mode:") {
            if v.trim() == "3" {
                mode_ok = true;
            } else {
                return false;
            }
        } else if let Some(v) = line.strip_prefix("CircleSize:") {
            if let Ok(cs) = v.trim().parse::<f64>() {
                if (cs - 4.0).abs() < 0.01 {
                    cs_ok = true;
                } else {
                    return false;
                }
            }
        } else if line == "[HitObjects]" {
            break;
        }
    }
    mode_ok && cs_ok
}

fn collect_osu_files(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let mut stack = vec![root.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            let p = entry.path();
            if p.is_dir() {
                stack.push(p);
            } else if p
                .extension()
                .and_then(|e| e.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("osu"))
            {
                out.push(p);
            }
        }
    }
    out
}

fn process_one(
    path: &Path,
    all_dan_rates: bool,
    now_utc: i64,
) -> Option<(BeatmapRecord, Vec<BeatmapRateMetricsRecord>, CatalogMetaEntry, Vec<DanEstimateRecord>)> {
    if !is_probably_4k_mania(path) {
        return None;
    }
    let bytes = fs::read(path).ok()?;
    let raw = String::from_utf8_lossy(&bytes);
    let clean = raw.trim_start_matches('\u{feff}');
    let parsed = parse_osu_4k(clean).ok()?;
    let sha = sha256_hex(&bytes);
    let md5 = md5_hex(&bytes);
    let bmid = resolve_local_beatmap_id(parsed.beatmap_id, &sha);
    if bmid <= 0 {
        return None;
    }
    let set_id = parsed.beatmapset_id.unwrap_or(0);
    let tags_json = serde_json::to_string(&parsed.style_tags).unwrap_or_else(|_| "[]".to_string());

    let bm = BeatmapRecord {
        beatmap_id: bmid,
        beatmapset_id: set_id,
        key_count: 4,
        ranked_status: String::new(),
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
        style_tags_json: tags_json,
        is_vibro_base: parsed.is_vibro_base,
        in_lazer_library: false,
        sha256_hash: sha,
        md5_hash: md5,
        osu_file_path: String::new(),
        indexed_at: now_utc,
    };

    let mut rates = Vec::with_capacity(3);
    let mut sr_100 = 0.0_f64;
    for rate_pct in [75_i32, 100, 150] {
        if let Ok(mr) = compute_beatmap_rate_metrics_with_mode(
            clean.as_bytes(),
            bmid,
            rate_pct,
            &parsed.head_times_by_col,
            true,
        ) {
            if rate_pct == 100 {
                sr_100 = mr.rosu_sr;
            }
            rates.push(mr);
        }
    }
    if rates.is_empty() || sr_100 <= 0.0 {
        return None;
    }

    let meta = CatalogMetaEntry {
        beatmap_id: bmid,
        beatmapset_id: set_id,
        title: parsed.title,
        artist: parsed.artist,
        version: parsed.version,
        creator: parsed.creator,
        status: String::new(),
        star_rating: sr_100,
        bpm: parsed.bpm_mode,
        total_length: parsed.drain_sec.round() as i64,
        hit_length: parsed.drain_sec.round() as i64,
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

    let dan_rates: &[i32] = if all_dan_rates { &[75, 100, 150] } else { &[100] };
    let mut dans = Vec::with_capacity(dan_rates.len());
    for &rate_pct in dan_rates {
        let opts = Options {
            rate: rate_pct as f64 / 100.0,
            od: None,
            vibro_adjusted: false,
            star_rating: None,
        };
        if let Ok(est) = estimate(clean, &opts) {
            if est.supported && est.key_count == 4 {
                if let Some(p) = est.primary.as_ref() {
                    if p.raw_dan.is_finite() && p.raw_dan > 0.0 {
                        dans.push(DanEstimateRecord {
                            beatmap_id: bmid,
                            rate_pct,
                            family: if p.family == Family::Ln { "ln" } else { "rice" }.to_string(),
                            display_name: p.display_name.clone(),
                            raw_dan: p.raw_dan,
                            confidence: p.confidence,
                            rice_raw_dan: est.rice.as_ref().map(|d| d.raw_dan),
                            rice_display_name: est.rice.as_ref().map(|d| d.display_name.clone()),
                            ln_raw_dan: est.ln.as_ref().map(|d| d.raw_dan),
                            ln_display_name: est.ln.as_ref().map(|d| d.display_name.clone()),
                            is_hybrid: est.hybrid,
                            primary_tile: est.tiles.first().cloned().unwrap_or_default(),
                            tiles_json: serde_json::to_string(&est.tiles).unwrap_or_else(|_| "[]".to_string()),
                            msd_json: serde_json::to_string(est.msd.as_deref().unwrap_or(&[])).unwrap_or_else(|_| "[]".to_string()),
                            ln_ratio: est.ln_ratio,
                        });
                    }
                }
            }
        }
    }

    Some((bm, rates, meta, dans))
}

fn checkpoint_path_for(out_file: &Path) -> PathBuf {
    let key = &sha256_hex(out_file.to_string_lossy().as_bytes())[..12];
    std::env::temp_dir().join(format!("osu_catalog_status_checkpoint_{key}.json"))
}

fn save_checkpoint_atomic(path: &Path, map: &BTreeMap<i64, String>) -> Result<(), String> {
    let tmp = path.with_extension("json.tmp");
    let json = serde_json::to_vec(map).map_err(|e| format!("Blad serializacji checkpointu: {e}"))?;
    fs::write(&tmp, json).map_err(|e| format!("Blad zapisu checkpointu: {e}"))?;
    fs::rename(&tmp, path).map_err(|e| format!("Blad podmiany checkpointu: {e}"))?;
    Ok(())
}

fn open_api_database(db_path_opt: Option<&Path>) -> Result<Arc<Database>, String> {
    if let Some(p) = db_path_opt {
        let db = Database::open(p).map_err(|e| format!("Nie moge otworzyc SQLite {}: {e}", p.display()))?;
        return Ok(Arc::new(db));
    }
    let cid = std::env::var("OSU_CLIENT_ID").unwrap_or_default();
    let csec = std::env::var("OSU_CLIENT_SECRET").unwrap_or_default();
    if cid.trim().is_empty() || csec.trim().is_empty() {
        return Err(
            "Brak danych osu! API. Podaj sciezke do SQLite aplikacji jako 4. argument albo ustaw zmienne OSU_CLIENT_ID i OSU_CLIENT_SECRET."
                .to_string(),
        );
    }
    let db = Database::open_in_memory().map_err(|e| format!("Blad otwarcia DB w pamieci: {e}"))?;
    db.save_config(&AppConfig {
        username: "catalog_builder".to_string(),
        client_id: cid.trim().to_string(),
        client_secret: csec.trim().to_string(),
        user_id: None,
        avatar_url: None,
        country_code: None,
        pp: None,
        global_rank: None,
        lazer_path: None,
    })
    .map_err(|e| format!("Blad zapisu configu w pamieci: {e}"))?;
    Ok(Arc::new(db))
}

fn refresh_statuses(in_file: &Path, out_file: &Path, db_path_opt: Option<&Path>) -> Result<(), String> {
    let gz_bytes = fs::read(in_file).map_err(|e| format!("Nie moge odczytac {}: {e}", in_file.display()))?;
    let mut decoder = GzDecoder::new(&gz_bytes[..]);
    let mut json_bytes = Vec::new();
    decoder
        .read_to_end(&mut json_bytes)
        .map_err(|e| format!("Blad rozpakowania gzip: {e}"))?;
    let mut payload: CatalogPayload =
        serde_json::from_slice(&json_bytes).map_err(|e| format!("Blad JSON katalogu: {e}"))?;

    let mut all_ids_set: BTreeSet<i64> = BTreeSet::new();
    for bm in &payload.beatmaps {
        if bm.beatmap_id > 0 {
            all_ids_set.insert(bm.beatmap_id);
        }
    }
    for m in &payload.meta {
        if m.beatmap_id > 0 {
            all_ids_set.insert(m.beatmap_id);
        }
    }
    let all_ids: Vec<i64> = all_ids_set.into_iter().collect();

    let cp_path = checkpoint_path_for(out_file);
    let mut statuses: BTreeMap<i64, String> = if cp_path.is_file() {
        let raw = fs::read(&cp_path).unwrap_or_default();
        serde_json::from_slice(&raw).unwrap_or_default()
    } else {
        BTreeMap::new()
    };
    let pending: Vec<i64> = all_ids
        .iter()
        .copied()
        .filter(|id| !statuses.contains_key(id))
        .collect();
    println!(
        "Katalog: {} unikalnych ID (>0). W checkpoincie ({}): {}. Do pobrania: {}.",
        all_ids.len(),
        cp_path.display(),
        statuses.len(),
        pending.len()
    );

    if !pending.is_empty() {
        let db = open_api_database(db_path_opt)?;
        let api = OsuClient::new(db);
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| format!("Blad startu tokio runtime: {e}"))?;

        let total_batches = (pending.len() + 49) / 50;
        let t0 = Instant::now();
        rt.block_on(async {
            for (idx, chunk) in pending.chunks(50).enumerate() {
                match api.fetch_beatmap_statuses_batch_with_backoff(chunk).await {
                    Ok(found) => {
                        for &id in chunk {
                            let st = found.get(&id).cloned().unwrap_or_default();
                            statuses.insert(id, st);
                        }
                    }
                    Err(e) => {
                        let _ = save_checkpoint_atomic(&cp_path, &statuses);
                        return Err(format!(
                            "Blad batcha {}/{} ({e}). Checkpoint zapisany w {} — mozesz wznowic komende.",
                            idx + 1,
                            total_batches,
                            cp_path.display()
                        ));
                    }
                }
                if (idx + 1) % 5 == 0 || idx + 1 == total_batches {
                    save_checkpoint_atomic(&cp_path, &statuses)?;
                    println!(
                        "[{}/{} batchy] Zweryfikowano {}/{} ID ({:.1}s)",
                        idx + 1,
                        total_batches,
                        statuses.len(),
                        all_ids.len(),
                        t0.elapsed().as_secs_f64()
                    );
                }
            }
            Ok(())
        })?;
    }

    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for bm in &mut payload.beatmaps {
        let st = if bm.beatmap_id > 0 {
            statuses.get(&bm.beatmap_id).cloned().unwrap_or_default()
        } else {
            String::new()
        };
        *counts.entry(if st.is_empty() { "(empty)".to_string() } else { st.clone() }).or_insert(0) += 1;
        bm.ranked_status = st;
    }
    for m in &mut payload.meta {
        m.status = if m.beatmap_id > 0 {
            statuses.get(&m.beatmap_id).cloned().unwrap_or_default()
        } else {
            String::new()
        };
    }
    payload.version = 1;
    payload.statuses_verified = true;
    payload.generated_at = chrono::Utc::now().timestamp();

    let tmp_out = out_file.with_extension("json.gz.tmp");
    let f = File::create(&tmp_out).map_err(|e| format!("Nie moge utworzyc {}: {e}", tmp_out.display()))?;
    let writer = BufWriter::new(f);
    let mut enc = GzEncoder::new(writer, Compression::best());
    serde_json::to_writer(&mut enc, &payload).map_err(|e| format!("Blad serializacji JSON: {e}"))?;
    enc.finish().map_err(|e| format!("Blad zapisu gzip: {e}"))?;
    fs::rename(&tmp_out, out_file).map_err(|e| format!("Blad podmiany {}: {e}", out_file.display()))?;
    let _ = fs::remove_file(&cp_path);

    println!("Rozklad statusow (beatmaps):");
    for (k, v) in counts {
        println!("  {k}: {v}");
    }
    println!("ZAPISANO {} (statuses_verified=true, version=1)!", out_file.display());
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|s| s.as_str()) == Some("--refresh-statuses") {
        if args.len() < 4 {
            eprintln!("Uzycie: build_catalog --refresh-statuses <wejscie_catalog_4k.json.gz> <wyjscie_catalog_4k.json.gz> [sciezka_do_sqlite]");
            std::process::exit(1);
        }
        let in_file = PathBuf::from(&args[2]);
        let out_file = PathBuf::from(&args[3]);
        let db_opt = args.get(4).map(PathBuf::from);
        if let Err(e) = refresh_statuses(&in_file, &out_file, db_opt.as_deref()) {
            eprintln!("BLAD: {e}");
            std::process::exit(1);
        }
        return;
    }
    if args.len() < 3 {
        eprintln!("Uzycie:");
        eprintln!("  build_catalog <folder_z_osu> <wyjscie_catalog_4k.json.gz> [--all-rates]");
        eprintln!("  build_catalog --refresh-statuses <wejscie_catalog_4k.json.gz> <wyjscie_catalog_4k.json.gz> [sciezka_do_sqlite]");
        std::process::exit(1);
    }
    let in_dir = PathBuf::from(&args[1]);
    let out_file = PathBuf::from(&args[2]);
    let all_dan_rates = args.iter().any(|a| a == "--all-rates");

    let t0 = Instant::now();
    println!("Szukam plikow .osu w {} ...", in_dir.display());
    let files = collect_osu_files(&in_dir);
    let total = files.len();
    println!("Znaleziono {total} plikow .osu. Filtruje i przeliczam 4K mania...");

    let queue = Arc::new(Mutex::new(files));
    let scanned = Arc::new(AtomicUsize::new(0));
    let kept = Arc::new(AtomicUsize::new(0));
    let results = Arc::new(Mutex::new((
        Vec::<BeatmapRecord>::new(),
        Vec::<BeatmapRateMetricsRecord>::new(),
        Vec::<CatalogMetaEntry>::new(),
        Vec::<DanEstimateRecord>::new(),
    )));
    let now_utc = chrono::Utc::now().timestamp();
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, 12);
    println!("Startuje {threads} watkow (all_dan_rates={all_dan_rates})...");

    let mut handles = Vec::new();
    for _ in 0..threads {
        let q = Arc::clone(&queue);
        let sc = Arc::clone(&scanned);
        let kp = Arc::clone(&kept);
        let res = Arc::clone(&results);
        handles.push(std::thread::spawn(move || {
            loop {
                let batch: Vec<PathBuf> = {
                    let mut g = q.lock().unwrap();
                    let take = g.len().min(64);
                    if take == 0 {
                        break;
                    }
                    let start = g.len() - take;
                    g.split_off(start)
                };
                let mut local_bm = Vec::new();
                let mut local_mr = Vec::new();
                let mut local_meta = Vec::new();
                let mut local_dan = Vec::new();
                for p in batch {
                    let s = sc.fetch_add(1, Ordering::Relaxed) + 1;
                    if let Some((bm, mr, meta, dan)) = process_one(&p, all_dan_rates, now_utc) {
                        local_bm.push(bm);
                        local_mr.extend(mr);
                        local_meta.push(meta);
                        local_dan.extend(dan);
                        let k = kp.fetch_add(1, Ordering::Relaxed) + 1;
                        if k % 250 == 0 {
                            println!("[{s}/{total}] Przeliczono {k} map 4K ({:.1}s)", t0.elapsed().as_secs_f64());
                        }
                    } else if s % 5000 == 0 {
                        println!("[{s}/{total}] Przeskanowano... (map 4K: {})", kp.load(Ordering::Relaxed));
                    }
                }
                if !local_bm.is_empty() {
                    let mut g = res.lock().unwrap();
                    g.0.extend(local_bm);
                    g.1.extend(local_mr);
                    g.2.extend(local_meta);
                    g.3.extend(local_dan);
                }
            }
        }));
    }
    for h in handles {
        let _ = h.join();
    }

    let (beatmaps, rate_metrics, meta, dans) = Arc::try_unwrap(results).unwrap().into_inner().unwrap();
    println!(
        "Gotowe! Map 4K: {}, metryk rate: {}, tytulow: {}, ocen dan-calc: {} ({:.1}s). Pakuje do {}...",
        beatmaps.len(),
        rate_metrics.len(),
        meta.len(),
        dans.len(),
        t0.elapsed().as_secs_f64(),
        out_file.display()
    );
    let payload = CatalogPayload {
        version: 1,
        generated_at: now_utc,
        statuses_verified: false,
        beatmaps,
        rate_metrics,
        meta,
        dans,
    };
    let f = File::create(&out_file).expect("Nie moge utworzyc pliku wyjsciowego");
    let writer = BufWriter::new(f);
    let mut enc = GzEncoder::new(writer, Compression::best());
    serde_json::to_writer(&mut enc, &payload).expect("Blad serializacji JSON");
    enc.finish().expect("Blad zapisu gzip");
    println!("ZAPISANO {}!", out_file.display());
}