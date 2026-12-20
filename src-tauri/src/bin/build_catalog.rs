use dan_calc::{estimate, Family, Options};
use flate2::write::GzEncoder;
use flate2::Compression;
use osu_mania_coach_lib::catalog::{CatalogMetaEntry, CatalogPayload};
use osu_mania_coach_lib::db::{BeatmapRateMetricsRecord, BeatmapRecord, DanEstimateRecord};
use osu_mania_coach_lib::hash_utils::{md5_hex, resolve_local_beatmap_id, sha256_hex};
use osu_mania_coach_lib::osu_parser::parse_osu_4k;
use osu_mania_coach_lib::player_profiler::compute_beatmap_rate_metrics_with_mode;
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
        ranked_status: "ranked".to_string(),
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
        status: "ranked".to_string(),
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

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() < 3 {
        eprintln!("Uzycie: build_catalog <folder_z_osu> <wyjscie_catalog_4k.json.gz> [--all-rates]");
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