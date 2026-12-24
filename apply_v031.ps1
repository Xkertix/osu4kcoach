$ErrorActionPreference = 'Stop'
$proj = 'C:\Users\dawid\.gemini\antigravity\scratch\osu-mania-coach'
Set-Location -LiteralPath $proj
$root = (Get-Location).Path
if (-not (Test-Path (Join-Path $root 'src-tauri\src\lib.rs'))) {
    throw "Nie znaleziono projektu w: $root"
}

$utf8NoBom = [System.Text.UTF8Encoding]::new($false)
$filesToPatch = [ordered]@{}

function Load-Src([string]$rel) {
    $full = Join-Path $root $rel
    if (-not (Test-Path -LiteralPath $full)) { throw "Brak pliku: $rel" }
    $txt = [System.IO.File]::ReadAllText($full, $utf8NoBom)
    return $txt.Replace("`r`n", "`n")
}

function Replace-Once([string]$text, [string]$old, [string]$new, [string]$label) {
    $oldNorm = $old.Replace("`r`n", "`n")
    $newNorm = $new.Replace("`r`n", "`n")
    $count = [regex]::Matches($text, [regex]::Escape($oldNorm)).Count
    if ($count -ne 1) {
        throw "Patch '$label' nie pasuje dokladnie raz (trafien: $count). Nic nie zostalo zapisane."
    }
    $idx = $text.IndexOf($oldNorm, [System.StringComparison]::Ordinal)
    return $text.Substring(0, $idx) + $newNorm + $text.Substring($idx + $oldNorm.Length)
}

Write-Host "[1/5] Przygotowuje paczke v0.3.1 (100% osu!lazer)..." -ForegroundColor Cyan

# --- package.json ---
$t = Load-Src 'package.json'
$old = @'
  "version": "0.1.1",
'@
$new = @'
  "version": "0.3.1",
'@
$t = Replace-Once $t $old $new 'package.json version'
$filesToPatch['package.json'] = $t

# --- src-tauri\Cargo.toml ---
$t = Load-Src 'src-tauri\Cargo.toml'
$old = @'
version = "0.3.0"
'@
$new = @'
version = "0.3.1"
'@
$t = Replace-Once $t $old $new 'Cargo.toml version'
$filesToPatch['src-tauri\Cargo.toml'] = $t

# --- src-tauri\tauri.conf.json ---
$t = Load-Src 'src-tauri\tauri.conf.json'
$old = @'
  "version": "0.3.0",
'@
$new = @'
  "version": "0.3.1",
'@
$t = Replace-Once $t $old $new 'tauri.conf.json version'
$filesToPatch['src-tauri\tauri.conf.json'] = $t

# --- src-tauri\src\db.rs ---
$t = Load-Src 'src-tauri\src\db.rs'
$old = @'
AND (?2 = 0 OR (b.in_lazer_library = 0 AND NOT EXISTS (
                   SELECT 1 FROM player_scores ps WHERE ps.beatmap_id = b.beatmap_id AND ps.passed = 1
               )))
'@
$new = @'
AND (?2 = 0 OR (b.in_lazer_library = 0 AND NOT EXISTS (
                   SELECT 1 FROM player_scores ps WHERE ps.beatmap_id = b.beatmap_id AND ps.passed = 1 AND ps.rate_pct >= m.rate_pct
               )))
'@
$t = Replace-Once $t $old $new 'db.rs pp_farm rate>=m.rate'
$old = @'
AND (?8 = 0 OR (NOT EXISTS (
                   SELECT 1 FROM player_scores ps WHERE ps.beatmap_id = b.beatmap_id AND ps.passed = 1
               )))
'@
$new = @'
AND (?8 = 0 OR (NOT EXISTS (
                   SELECT 1 FROM player_scores ps WHERE ps.beatmap_id = b.beatmap_id AND ps.passed = 1 AND ps.rate_pct >= 100
               )))
'@
$t = Replace-Once $t $old $new 'db.rs discover rate>=100'
$old = @'
"({status_part}) AND NOT EXISTS (SELECT 1 FROM player_scores ps WHERE ps.beatmap_id = b.beatmap_id AND ps.passed = 1)"
'@
$new = @'
"({status_part}) AND NOT EXISTS (SELECT 1 FROM player_scores ps WHERE ps.beatmap_id = b.beatmap_id AND ps.passed = 1 AND ps.rate_pct >= 100)"
'@
$t = Replace-Once $t $old $new 'db.rs lucky rate>=100'
$old = @'
    pub fn get_best_acc_by_beatmap(&self) -> SqlResult<std::collections::HashMap<i64, f64>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT beatmap_id, MAX(acc_305) FROM player_scores WHERE passed = 1 GROUP BY beatmap_id",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?)))?;
        let mut map = std::collections::HashMap::new();
        for (bmid, acc) in rows.flatten() {
            map.insert(bmid, acc);
        }
        Ok(map)
    }
'@
$new = @'
    pub fn get_best_acc_by_beatmap(&self) -> SqlResult<std::collections::HashMap<i64, f64>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT beatmap_id, MAX(acc_305) FROM player_scores WHERE passed = 1 GROUP BY beatmap_id",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?)))?;
        let mut map = std::collections::HashMap::new();
        for (bmid, acc) in rows.flatten() {
            map.insert(bmid, acc);
        }
        Ok(map)
    }

    pub fn get_best_acc_at_or_above_100(&self) -> SqlResult<std::collections::HashMap<i64, f64>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT beatmap_id, MAX(acc_305) FROM player_scores WHERE passed = 1 AND rate_pct >= 100 GROUP BY beatmap_id",
        )?;
        let rows = stmt.query_map([], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, f64>(1)?)))?;
        let mut map = std::collections::HashMap::new();
        for (bmid, acc) in rows.flatten() {
            map.insert(bmid, acc);
        }
        Ok(map)
    }

    pub fn get_passed_scores_rate_acc(&self) -> SqlResult<Vec<(i64, i32, f64)>> {
        let conn = self.conn.lock().unwrap();
        let mut stmt = conn.prepare(
            "SELECT beatmap_id, rate_pct, MAX(acc_305) FROM player_scores WHERE passed = 1 GROUP BY beatmap_id, rate_pct",
        )?;
        let rows = stmt.query_map([], |r| {
            Ok((r.get::<_, i64>(0)?, r.get::<_, i32>(1)?, r.get::<_, f64>(2)?))
        })?;
        Ok(rows.filter_map(|r| r.ok()).collect())
    }
'@
$t = Replace-Once $t $old $new 'db.rs rate-aware helpers'
$filesToPatch['src-tauri\src\db.rs'] = $t

# --- src-tauri\src\warmup_generator.rs ---
$t = Load-Src 'src-tauri\src\warmup_generator.rs'
$old = @'
    let mut stage_and_gate: HashMap<i64, (u8, f64)> = HashMap::new();
    for item in &plan.stages {
        stage_and_gate.insert(item.beatmap_id, (item.stage, item.gate_acc));
    }

    let mut sorted_scores: Vec<&ApiScore> = scores.iter().collect();
    sorted_scores.sort_by_key(|s| (s.played_at, s.score_id));

    for s in sorted_scores {
        if !s.passed || s.rank == "F" {
            continue;
        }
        if s.played_at < state.started_at {
            continue;
        }
        let Some(&(stage, gate_acc)) = stage_and_gate.get(&s.beatmap_id) else {
            continue;
        };
'@
$new = @'
    let mut stage_and_gate: HashMap<i64, (u8, f64, i32)> = HashMap::new();
    for item in &plan.stages {
        stage_and_gate.insert(item.beatmap_id, (item.stage, item.gate_acc, item.rate_pct));
    }

    let mut sorted_scores: Vec<&ApiScore> = scores.iter().collect();
    sorted_scores.sort_by_key(|s| (s.played_at, s.score_id));

    for s in sorted_scores {
        if !s.passed || s.rank == "F" {
            continue;
        }
        if s.played_at < state.started_at {
            continue;
        }
        let Some(&(stage, gate_acc, req_rate)) = stage_and_gate.get(&s.beatmap_id) else {
            continue;
        };
        if s.rate_pct < req_rate {
            continue;
        }
'@
$t = Replace-Once $t $old $new 'warmup_generator.rs rate check'
$filesToPatch['src-tauri\src\warmup_generator.rs'] = $t

# --- src-tauri\src\practice_plan.rs ---
$t = Load-Src 'src-tauri\src\practice_plan.rs'
$old = @'
fn refresh_plan_progress(db: &Database, plan: &mut PracticePlan) {
    let best_acc_map = db.get_best_acc_by_beatmap().unwrap_or_default();
'@
$new = @'
fn refresh_plan_progress(db: &Database, plan: &mut PracticePlan) {
    let best_acc_map = db.get_best_acc_at_or_above_100().unwrap_or_default();
'@
$t = Replace-Once $t $old $new 'practice_plan.rs rate>=100'
$old = @'
pub fn toggle_practice_done(state: &AppState, beatmap_id: i64) -> Result<PracticePlan, String> {
    let path = state.data_dir.join("practice_plan.json");
    let mut plan = load_saved_plan(&path).ok_or_else(|| "Brak zapisanego planu treningowego.".to_string())?;
    if let Some(pos) = plan.manual_done_ids.iter().position(|&id| id == beatmap_id) { plan.manual_done_ids.remove(pos); } else { plan.manual_done_ids.push(beatmap_id); }
    refresh_plan_progress(&state.db, &mut plan);
    save_plan(&path, &plan);
    Ok(plan)
}
'@
$new = @'
pub fn toggle_practice_done(state: &AppState, beatmap_id: i64) -> Result<PracticePlan, String> {
    let path = state.data_dir.join("practice_plan.json");
    let mut plan = load_saved_plan(&path).ok_or_else(|| "Brak zapisanego planu treningowego.".to_string())?;
    if let Some(pos) = plan.manual_done_ids.iter().position(|&id| id == beatmap_id) { plan.manual_done_ids.remove(pos); } else { plan.manual_done_ids.push(beatmap_id); }
    refresh_plan_progress(&state.db, &mut plan);
    save_plan(&path, &plan);
    Ok(plan)
}

pub fn reroll_practice_map(state: &AppState, session_num: usize, beatmap_id: i64) -> Result<PracticePlan, String> {
    let path = state.data_dir.join("practice_plan.json");
    let mut plan = load_saved_plan(&path).ok_or_else(|| "Brak zapisanego planu treningowego.".to_string())?;

    let mut used_sets: HashSet<i64> = HashSet::new();
    let mut target_loc: Option<(usize, usize)> = None;
    for (si, s) in plan.sessions.iter().enumerate() {
        for (mi, m) in s.maps.iter().enumerate() {
            if m.beatmapset_id > 0 {
                used_sets.insert(m.beatmapset_id);
            }
            if s.session_num == session_num && m.beatmap_id == beatmap_id {
                target_loc = Some((si, mi));
            }
        }
    }
    let (si, mi) = target_loc.ok_or_else(|| "Nie znaleziono tej mapy w planie treningowym.".to_string())?;
    let focus_sk = plan.sessions[si].focus_skill.clone();
    let old_item = plan.sessions[si].maps[mi].clone();
    let want_ln = focus_sk == "ln";
    let req_skill = if old_item.role == "warmup" { None } else { Some(focus_sk.as_str()) };

    let all_meta = state.db.list_all_cached_meta().map_err(|e| format!("Blad katalogu: {e}"))?;
    let dismissed = state.db.get_dismissed_beatmap_ids().unwrap_or_default();
    let played_valid: HashSet<i64> = state.db.get_best_acc_at_or_above_100().unwrap_or_default().into_keys().collect();
    let mut sr100_by_id: HashMap<i64, f64> = HashMap::new();
    for m in state.db.list_all_beatmap_rate_metrics().unwrap_or_default() {
        if m.rate_pct == 100 && m.rosu_sr > 0.0 {
            sr100_by_id.insert(m.beatmap_id, m.rosu_sr);
        }
    }
    let mut dan_map: HashMap<(i64, i32), DanEstimateRecord> = HashMap::new();
    if let Ok(all_d) = state.db.list_all_dan_estimates() {
        for r in all_d {
            dan_map.insert((r.beatmap_id, r.rate_pct), r);
        }
    }
    let (mut style_by_id, mut lazer_ids, mut blocked_ids) = (HashMap::new(), HashSet::new(), HashSet::new());
    if let Ok(bms) = state.db.list_beatmaps() {
        for bm in bms {
            style_by_id.insert(bm.beatmap_id, bm.dominant_style.clone());
            if bm.in_lazer_library { lazer_ids.insert(bm.beatmap_id); }
            if bm.is_vibro_base || bm.has_bpm_gimmick || bm.dominant_style.eq_ignore_ascii_case("sv") {
                blocked_ids.insert(bm.beatmap_id);
            }
        }
    }

    let old_dan: Option<f64> = dan_map
        .get(&(old_item.beatmap_id, 100))
        .map(|d| resolve_dan_entry(d, old_item.ln_percent).0);
    let target_dan = old_dan.unwrap_or_else(|| {
        if old_item.role == "warmup" {
            (plan.rc_dan - 1.25).max(1.5)
        } else if old_item.role == "challenge" {
            (if want_ln { plan.ln_dan } else { plan.rc_dan }) + 0.65
        } else if want_ln {
            plan.ln_dan
        } else {
            plan.rc_dan
        }
    });
    let fallback_sr = if old_item.rosu_sr > 0.5 { old_item.rosu_sr } else { plan.global_comfort_sr.max(1.5) };

    let mut chosen: Option<PracticeMapItem> = None;
    let seed = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos() as usize)
        .unwrap_or(0);

    for widen in [0.0_f64, 0.50, 1.05, 1.75] {
        let mut pool: Vec<(f64, PracticeMapItem)> = Vec::new();
        for c in &all_meta {
            if c.beatmap_id == beatmap_id || c.title.trim().is_empty() { continue; }
            if c.beatmapset_id > 0 && used_sets.contains(&c.beatmapset_id) { continue; }
            if dismissed.contains(&c.beatmap_id) || blocked_ids.contains(&c.beatmap_id) { continue; }
            if c.title.to_ascii_lowercase().contains("vibro") || c.version.to_ascii_lowercase().contains("vibro") { continue; }
            let st = c.status.to_ascii_lowercase();
            if !matches!(st.as_str(), "ranked" | "approved" | "loved" | "1" | "2" | "4") { continue; }
            if c.total_length < 65 || c.total_length > 290 || c.bpm > 275.0 { continue; }

            let sk = classify_skill(c, style_by_id.get(&c.beatmap_id).map(|x| x.as_str()));
            if sk == "sv" { continue; }
            if let Some(req) = req_skill {
                if sk != req { continue; }
                if !want_ln && c.ln_percent > (if widen < 0.8 { 28.0 } else { 36.0 }) { continue; }
            } else if !want_ln && c.ln_percent > 28.0 {
                continue;
            }
            let sr = sr100_by_id.get(&c.beatmap_id).copied().unwrap_or(c.star_rating);
            if sr <= 0.5 { continue; }

            let dan_info = dan_map.get(&(c.beatmap_id, 100)).map(|d| resolve_dan_entry(d, c.ln_percent));
            let (dan_raw, is_ln_dan, dan_label) = match dan_info {
                Some((v, lnf, lbl)) => (Some(v), lnf, Some(lbl)),
                None => (None, sk == "ln", None),
            };
            let dist_pen = if let Some(dv) = dan_raw {
                if want_ln && !is_ln_dan && c.ln_percent < 45.0 { continue; }
                if !want_ln && is_ln_dan && c.ln_percent >= 45.0 { continue; }
                if (dv - target_dan).abs() > 0.65 + widen { continue; }
                (dv - target_dan).abs() * 14.0
            } else {
                if (sr - fallback_sr).abs() > 0.65 + widen { continue; }
                (sr - fallback_sr).abs() * 20.0 + 8.0
            };
            let is_played = played_valid.contains(&c.beatmap_id);
            let in_lazer = lazer_ids.contains(&c.beatmap_id);
            let quality = ((c.play_count.max(1) as f64).log10() * 4.0).min(24.0)
                + if is_played { -28.0 } else { 14.0 }
                + if in_lazer { 6.0 } else { 0.0 }
                + if dan_raw.is_some() { 8.0 } else { 0.0 };
            pool.push((
                quality - dist_pen,
                PracticeMapItem {
                    beatmap_id: c.beatmap_id,
                    beatmapset_id: c.beatmapset_id,
                    role: old_item.role.clone(),
                    target_acc: old_item.target_acc,
                    skill: sk,
                    dan_label,
                    status: c.status.clone(),
                    rosu_sr: sr,
                    bpm: c.bpm,
                    ln_percent: c.ln_percent,
                    total_length: c.total_length,
                    in_lazer_library: in_lazer,
                    played: is_played,
                    manual_done: false,
                    meta: cache_to_meta(c),
                },
            ));
        }
        if !pool.is_empty() {
            pool.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
            let top_n = pool.len().min(8);
            chosen = Some(pool.into_iter().nth(seed % top_n).unwrap().1);
            break;
        }
    }

    let replacement = chosen.ok_or_else(|| "Brak innej pasuj\u{0105}cej mapy do wymiany dla tego slotu.".to_string())?;
    plan.manual_done_ids.retain(|&id| id != beatmap_id);
    plan.sessions[si].maps[mi] = replacement;
    refresh_plan_progress(&state.db, &mut plan);
    save_plan(&path, &plan);
    Ok(plan)
}
'@
$t = Replace-Once $t $old $new 'practice_plan.rs reroll_practice_map'
$filesToPatch['src-tauri\src\practice_plan.rs'] = $t

# --- src-tauri\src\lib.rs ---
$t = Load-Src 'src-tauri\src\lib.rs'
$old = @'
#[derive(Debug, Clone, Serialize)]
pub struct LiveSyncSnapshot {
    pub changed: bool,
    pub throttled: bool,
    pub new_scores_count: usize,
    pub completed_beatmap_ids: Vec<i64>,
    pub best_acc_by_beatmap: std::collections::HashMap<String, f64>,
    pub warmup_progress: Option<DailyWarmupState>,
    pub lucky_status: Option<String>,
    pub lucky_attempts_used: Option<i64>,
}
'@
$new = @'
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
}

fn build_rate_acc_map(db: &Database) -> std::collections::HashMap<String, Vec<RateAccEntry>> {
    let rows = db.get_passed_scores_rate_acc().unwrap_or_default();
    let mut map: std::collections::HashMap<String, Vec<RateAccEntry>> = std::collections::HashMap::new();
    for (bmid, rate, acc) in rows {
        map.entry(bmid.to_string()).or_default().push(RateAccEntry { rate, acc });
    }
    map
}
'@
$t = Replace-Once $t $old $new 'lib.rs structs'
$old = @'
async fn get_played_beatmap_ids(state: State<'_, AppState>) -> Result<Vec<i64>, String> {
    let best = state
        .db
        .get_best_acc_by_beatmap()
        .map_err(|e| format!("Blad odczytu player_scores: {e}"))?;
    Ok(best.into_keys().collect())
}

#[tauri::command]
async fn get_best_acc_by_beatmap(
    state: State<'_, AppState>,
) -> Result<std::collections::HashMap<String, f64>, String> {
    let best = state
        .db
        .get_best_acc_by_beatmap()
        .map_err(|e| format!("Blad odczytu best_acc: {e}"))?;
    Ok(best.into_iter().map(|(k, v)| (k.to_string(), v)).collect())
}
'@
$new = @'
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
'@
$t = Replace-Once $t $old $new 'lib.rs commands rate>=100 + stats + reroll'
$old = @'
                best_acc_by_beatmap: std::collections::HashMap::new(),
                warmup_progress: None,
'@
$new = @'
                best_acc_by_beatmap: std::collections::HashMap::new(),
                rate_acc_by_beatmap: std::collections::HashMap::new(),
                warmup_progress: None,
'@
$t = Replace-Once $t $old $new 'lib.rs poll throttled'
$old = @'
    let best_acc_raw = state.db.get_best_acc_by_beatmap().unwrap_or_default();
    let mut completed_ids: Vec<i64> = best_acc_raw.keys().copied().collect();
    completed_ids.sort_unstable();
    let acc_sum: f64 = best_acc_raw.values().sum();
    let best_acc_map: std::collections::HashMap<String, f64> = best_acc_raw
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
'@
$new = @'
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
'@
$t = Replace-Once $t $old $new 'lib.rs poll rate_acc'
$old = @'
    let sig = format!(
        "{}|{}|{:.3}|{}|{:?}|{:?}",
        latest_score_id,
        completed_ids.len(),
        acc_sum,
        warmup_sig,
        lucky_status,
        lucky_attempts_used
    );
'@
$new = @'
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
'@
$t = Replace-Once $t $old $new 'lib.rs poll sig'
$old = @'
        best_acc_by_beatmap: best_acc_map,
        warmup_progress: warmup_progress_opt,
'@
$new = @'
        best_acc_by_beatmap: best_acc_map,
        rate_acc_by_beatmap: rate_acc_map,
        warmup_progress: warmup_progress_opt,
'@
$t = Replace-Once $t $old $new 'lib.rs poll return'
$old = @'
            get_best_acc_by_beatmap,
            poll_live_progress,
'@
$new = @'
            get_best_acc_by_beatmap,
            get_rate_acc_by_beatmap,
            reroll_practice_map,
            get_session_and_streak_stats,
            poll_live_progress,
'@
$t = Replace-Once $t $old $new 'lib.rs invoke_handler'
$filesToPatch['src-tauri\src\lib.rs'] = $t

# --- src\components\PracticePlanTab.tsx ---
$t = Load-Src 'src\components\PracticePlanTab.tsx'
$old = @'
export const PracticePlanTab: React.FC<{
  lang: string; openingMapIds: Record<number, boolean>; queueIds: Set<number>; playedBeatmapIds?: Set<number>; bestAccByBeatmap?: Record<string, number>; playedIdsLoaded: boolean; liveSyncVersion?: number;
  onOpenBeatmap: (id: number, title?: string) => void; onOpenSimilar: (id: number) => void; onToggleQueueById: (id: number) => void; onNotify: (m: string, t?: "info" | "success" | "error") => void;
}> = ({ lang, openingMapIds, queueIds, bestAccByBeatmap = {}, playedIdsLoaded, liveSyncVersion = 0, onOpenBeatmap, onOpenSimilar, onToggleQueueById, onNotify }) => {
  const [focus, setFocus] = useState<string>("auto");
  const [plan, setPlan] = useState<PracticePlan | null>(null);
  const [loading, setLoading] = useState<boolean>(true);
'@
$new = @'
interface RateAccEntry { rate: number; acc: number; }
interface TodayMiniStats {
  today_passed_plays: number;
  today_avg_acc: number;
  today_ma_ratio: number;
  acc_delta_vs_week: number;
  fatigue_warning: boolean;
  fatigue_reason: string;
  current_streak_days: number;
}

export const PracticePlanTab: React.FC<{
  lang: string; openingMapIds: Record<number, boolean>; queueIds: Set<number>; playedBeatmapIds?: Set<number>; bestAccByBeatmap?: Record<string, number>; rateAccByBeatmap?: Record<string, RateAccEntry[]>; playedIdsLoaded: boolean; liveSyncVersion?: number;
  onOpenBeatmap: (id: number, title?: string) => void; onOpenSimilar: (id: number) => void; onToggleQueueById: (id: number) => void; onNotify: (m: string, t?: "info" | "success" | "error") => void;
}> = ({ lang, openingMapIds, queueIds, bestAccByBeatmap = {}, rateAccByBeatmap = {}, playedIdsLoaded, liveSyncVersion = 0, onOpenBeatmap, onOpenSimilar, onToggleQueueById, onNotify }) => {
  const [focus, setFocus] = useState<string>("auto");
  const [plan, setPlan] = useState<PracticePlan | null>(null);
  const [loading, setLoading] = useState<boolean>(true);
  const [rerollingKey, setRerollingKey] = useState<string | null>(null);
  const [todayStats, setTodayStats] = useState<TodayMiniStats | null>(null);
'@
$t = Replace-Once $t $old $new 'PracticePlanTab.tsx types + props'
$old = @'
  useEffect(() => {
    if (liveSyncVersion <= 0) return;
    void invoke<PracticePlan>("get_practice_plan", { focusSkill: focus === "auto" ? null : focus, forceNew: false })
      .then((res) => setPlan(res))
      .catch(() => {});
  }, [liveSyncVersion, focus]);
  const handleToggleDone = async (beatmapId: number) => {
    try { setPlan(await invoke<PracticePlan>("toggle_practice_done", { beatmapId })); }
    catch (e) { onNotify(typeof e === "string" ? e : "Error", "error"); }
  };
'@
$new = @'
  useEffect(() => {
    void invoke<TodayMiniStats>("get_session_and_streak_stats").then(setTodayStats).catch(() => {});
  }, [liveSyncVersion]);
  useEffect(() => {
    if (liveSyncVersion <= 0) return;
    void invoke<PracticePlan>("get_practice_plan", { focusSkill: focus === "auto" ? null : focus, forceNew: false })
      .then((res) => setPlan(res))
      .catch(() => {});
  }, [liveSyncVersion, focus]);
  const handleToggleDone = async (beatmapId: number) => {
    try { setPlan(await invoke<PracticePlan>("toggle_practice_done", { beatmapId })); }
    catch (e) { onNotify(typeof e === "string" ? e : "Error", "error"); }
  };
  const handleRerollOne = async (sessionNum: number, beatmapId: number) => {
    const key = `${sessionNum}-${beatmapId}`;
    setRerollingKey(key);
    try {
      const updated = await invoke<PracticePlan>("reroll_practice_map", { sessionNum, beatmapId });
      setPlan(updated);
      onNotify(lang === "en" ? "Replaced map with a fresh pick!" : "Wymieniono map\u0119 na inn\u0105!", "success");
    } catch (e) {
      onNotify(typeof e === "string" ? e : (lang === "en" ? "No replacement found" : "Brak innej mapy do wymiany"), "error");
    } finally {
      setRerollingKey(null);
    }
  };
'@
$t = Replace-Once $t $old $new 'PracticePlanTab.tsx today + reroll'
$old = @'
  const getBestAcc = (id: number) => bestAccByBeatmap[String(id)];
  const fmtGoal = (v: number) => (Math.abs(v - Math.round(v)) < 0.05 ? v.toFixed(0) : v.toFixed(1));
'@
$new = @'
  const getBestAcc = (id: number) => bestAccByBeatmap[String(id)];
  const hasOnlySlowPass = (id: number) => {
    const list = rateAccByBeatmap[String(id)];
    if (!list || list.length === 0) return false;
    return list.every((e) => e.rate < 100);
  };
  const fmtGoal = (v: number) => (Math.abs(v - Math.round(v)) < 0.05 ? v.toFixed(0) : v.toFixed(1));
'@
$t = Replace-Once $t $old $new 'PracticePlanTab.tsx slow helper'
$old = @'
      {loading && !plan ? (
'@
$new = @'
      {todayStats && (todayStats.today_passed_plays > 0 || todayStats.fatigue_warning) && (
        <div
          className="warmup-bar"
          style={{
            justifyContent: "space-between",
            flexWrap: "wrap",
            gap: 10,
            padding: "10px 14px",
            borderColor: todayStats.fatigue_warning ? "rgba(251,191,36,0.45)" : "rgba(74,222,128,0.28)",
            background: todayStats.fatigue_warning ? "rgba(251,191,36,0.08)" : undefined,
          }}
        >
          <span style={{ fontSize: 12.5 }}>
            <strong>{lang === "en" ? "Today:" : "Dzi\u015b:"}</strong>{" "}
            {`${todayStats.today_passed_plays} ${lang === "en" ? "cleared" : "uko\u0144czonych"}`}
            {todayStats.today_avg_acc > 0 ? `${DOT}${todayStats.today_avg_acc.toFixed(2)}% acc` : ""}
            {todayStats.today_ma_ratio > 0 ? `${DOT}320:300 = ${todayStats.today_ma_ratio.toFixed(2)}x` : ""}
            {todayStats.current_streak_days > 0 ? `${DOT}${lang === "en" ? "Streak" : "Seria"}: ${todayStats.current_streak_days}d` : ""}
          </span>
          {todayStats.fatigue_warning && (
            <span style={{ fontSize: 12, color: "#fde68a" }}>
              {todayStats.fatigue_reason === "fails"
                ? (lang === "en" ? "Several fails in a row \u2014 maybe take a short break!" : "Sporo faili z rz\u0119du \u2014 mo\u017ce kr\u00f3tka przerwa?")
                : (lang === "en" ? "Accuracy dipping vs baseline \u2014 rest or drop intensity." : "Spada celno\u015b\u0107 \u2014 zr\u00f3b przerw\u0119 albo l\u017cejsze mapy.")}
            </span>
          )}
        </div>
      )}

      {loading && !plan ? (
'@
$t = Replace-Once $t $old $new 'PracticePlanTab.tsx today strip'
$old = @'
                              ) : getBestAcc(m.beatmap_id) !== undefined ? (
                                <span className="badge" style={{ color: "#fde68a" }}>{lang === "en" ? `Best ${getBestAcc(m.beatmap_id)!.toFixed(1)}%` : `Najl. ${getBestAcc(m.beatmap_id)!.toFixed(1)}%`}</span>
                              ) : null}
                            </div>
                            <button type="button" className="btn-secondary" style={{ padding: "3px 6px" }} onClick={() => void handleToggleDone(m.beatmap_id)} title={lang === "en" ? "Toggle completed" : "Odhacz / cofnij"}><Check size={12} color={done ? "#4ade80" : undefined} /></button>
'@
$new = @'
                              ) : getBestAcc(m.beatmap_id) !== undefined ? (
                                <span className="badge" style={{ color: "#fde68a" }}>{lang === "en" ? `Best ${getBestAcc(m.beatmap_id)!.toFixed(1)}%` : `Najl. ${getBestAcc(m.beatmap_id)!.toFixed(1)}%`}</span>
                              ) : hasOnlySlowPass(m.beatmap_id) ? (
                                <span className="badge" style={{ color: "#fda4af" }} title={lang === "en" ? "Cleared only below 1.00x \u2014 play Nomod or faster" : "Zagrane tylko poni\u017cej 1.00x \u2014 zagraj Nomod lub szybciej"}>{"<1.00x"}</span>
                              ) : null}
                            </div>
                            <div style={{ display: "flex", gap: 4, flexShrink: 0 }}>
                              <button type="button" className="btn-secondary" style={{ padding: "3px 6px" }} disabled={rerollingKey === `${sess.session_num}-${m.beatmap_id}`} onClick={() => void handleRerollOne(sess.session_num, m.beatmap_id)} title={lang === "en" ? "Swap this map" : "Wymie\u0144 tylko t\u0119 map\u0119"}>{rerollingKey === `${sess.session_num}-${m.beatmap_id}` ? <Loader2 size={12} style={{ animation: "spin 1s linear infinite" }} /> : <RefreshCw size={12} />}</button>
                              <button type="button" className="btn-secondary" style={{ padding: "3px 6px" }} onClick={() => void handleToggleDone(m.beatmap_id)} title={lang === "en" ? "Toggle completed" : "Odhacz / cofnij"}><Check size={12} color={done ? "#4ade80" : undefined} /></button>
                            </div>
'@
$t = Replace-Once $t $old $new 'PracticePlanTab.tsx slow badge + reroll'
$filesToPatch['src\components\PracticePlanTab.tsx'] = $t

# --- src\components\InsightsTabs.tsx ---
$t = Load-Src 'src\components\InsightsTabs.tsx'
$old = @'
interface SimilarMapItem {
'@
$new = @'
interface HeatmapDay { date: string; passed_count: number; total_count: number; avg_acc: number; }
interface SessionAndStreakStats {
  today_date: string; today_total_plays: number; today_passed_plays: number; today_fails: number;
  today_avg_acc: number; today_ma_ratio: number; week_avg_acc: number; acc_delta_vs_week: number;
  fatigue_warning: boolean; fatigue_reason: string;
  current_streak_days: number; best_streak_days: number; total_active_days: number;
  heatmap_days: HeatmapDay[];
}
interface SimilarMapItem {
'@
$t = Replace-Once $t $old $new 'InsightsTabs.tsx types'
$old = @'
  const [hoverIdx, setHoverIdx] = useState<number | null>(null);

  const loadReport = useCallback(async () => {
'@
$new = @'
  const [hoverIdx, setHoverIdx] = useState<number | null>(null);
  const [sessionStats, setSessionStats] = useState<SessionAndStreakStats | null>(null);

  const loadReport = useCallback(async () => {
'@
$t = Replace-Once $t $old $new 'InsightsTabs.tsx state'
$old = @'
  useEffect(() => { void loadReport(); }, [loadReport]);
  useEffect(() => {
    if (liveSyncVersion <= 0) return;
    invoke<ProgressReport>("get_progress_report").then(setReport).catch(() => {});
  }, [liveSyncVersion]);
'@
$new = @'
  useEffect(() => { void loadReport(); }, [loadReport]);
  useEffect(() => {
    invoke<SessionAndStreakStats>("get_session_and_streak_stats").then(setSessionStats).catch(() => {});
    if (liveSyncVersion > 0) {
      invoke<ProgressReport>("get_progress_report").then(setReport).catch(() => {});
    }
  }, [liveSyncVersion]);
'@
$t = Replace-Once $t $old $new 'InsightsTabs.tsx load'
$old = @'
      <div className="warmup-bar" style={{ justifyContent: "flex-start", gap: 12, padding: "13px 16px", borderColor: improving ? "rgba(74,222,128,0.35)" : "rgba(255,255,255,0.12)", background: improving ? "rgba(74,222,128,0.07)" : undefined }}>
'@
$new = @'
      {sessionStats && (
        <div className="warmup-bar" style={{ flexDirection: "column", alignItems: "stretch", gap: 12, padding: 16 }}>
          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
            <strong style={{ fontSize: 15 }}>{lang === "en" ? "Today's session & streak" : "Dzisiejsza sesja i seria dni"}</strong>
            <span style={{ fontSize: 12, color: "var(--text-muted)" }}>
              {lang === "en"
                ? `Streak: ${sessionStats.current_streak_days}d${DOT}Best: ${sessionStats.best_streak_days}d${DOT}Active days: ${sessionStats.total_active_days}`
                : `Seria: ${sessionStats.current_streak_days} dni${DOT}Rekord: ${sessionStats.best_streak_days} dni${DOT}Aktywne dni: ${sessionStats.total_active_days}`}
            </span>
          </div>
          {sessionStats.fatigue_warning && (
            <div style={{ padding: "8px 12px", borderRadius: 10, background: "rgba(251,191,36,0.12)", border: "1px solid rgba(251,191,36,0.38)", color: "#fde68a", fontSize: 12.5 }}>
              {sessionStats.fatigue_reason === "fails"
                ? (lang === "en" ? "Fatigue alert: 3+ fails in your last 4 plays today. Consider a short break or lighter maps!" : "Wykryto zm\u0119czenie: 3+ faile w ostatnich 4 grach dzi\u015b. Zr\u00f3b kr\u00f3tk\u0105 przerw\u0119 albo zejd\u017a z trudno\u015bci\u0105!")
                : sessionStats.fatigue_reason === "drop_today"
                  ? (lang === "en" ? "Fatigue alert: accuracy on your last 3 clears dropped sharply vs earlier today." : "Wykryto zm\u0119czenie: celno\u015b\u0107 w ostatnich 3 grach wyra\u017anie spad\u0142a wzgl\u0119dem pocz\u0105tku sesji.")
                  : (lang === "en" ? "Fatigue alert: recent accuracy is well below your 7-day average." : "Wykryto zm\u0119czenie: ostatnie wyniki s\u0105 wyra\u017anie poni\u017cej \u015bredniej z ostatnich 7 dni.")}
            </div>
          )}
          <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(140px, 1fr))", gap: 10 }}>
            <div style={{ padding: "10px 12px", borderRadius: 10, background: "rgba(255,255,255,0.035)", border: "1px solid rgba(255,255,255,0.07)" }}>
              <div style={{ fontSize: 11, color: "var(--text-muted)" }}>{lang === "en" ? "Cleared today" : "Uko\u0144czone dzi\u015b"}</div>
              <strong style={{ fontSize: 19, color: "#4ade80" }}>{sessionStats.today_passed_plays}</strong>
              <div style={{ fontSize: 11, color: "var(--text-dim)" }}>{lang === "en" ? `${sessionStats.today_fails} fails ignored` : `${sessionStats.today_fails} faili pomini\u0119tych`}</div>
            </div>
            <div style={{ padding: "10px 12px", borderRadius: 10, background: "rgba(255,255,255,0.035)", border: "1px solid rgba(255,255,255,0.07)" }}>
              <div style={{ fontSize: 11, color: "var(--text-muted)" }}>{lang === "en" ? "Today's accuracy" : "Celno\u015b\u0107 dzi\u015b"}</div>
              <strong style={{ fontSize: 19 }}>{sessionStats.today_avg_acc > 0 ? `${sessionStats.today_avg_acc.toFixed(2)}%` : "-"}</strong>
              <div style={{ fontSize: 11, color: sessionStats.acc_delta_vs_week >= 0 ? "#4ade80" : "#f87171" }}>
                {sessionStats.week_avg_acc > 0 && sessionStats.today_avg_acc > 0
                  ? `${fmtSigned(sessionStats.acc_delta_vs_week, 2, "%")} vs 7d`
                  : (lang === "en" ? "no 7d baseline" : "brak bazy 7 dni")}
              </div>
            </div>
            <div style={{ padding: "10px 12px", borderRadius: 10, background: "rgba(255,255,255,0.035)", border: "1px solid rgba(255,255,255,0.07)" }}>
              <div style={{ fontSize: 11, color: "var(--text-muted)" }}>{lang === "en" ? "Today's timing" : "Czysto\u015b\u0107 (320:300)"}</div>
              <strong style={{ fontSize: 19, color: "#38bdf8" }}>{sessionStats.today_ma_ratio > 0 ? `${sessionStats.today_ma_ratio.toFixed(2)}x` : "-"}</strong>
              <div style={{ fontSize: 11, color: "var(--text-dim)" }}>{lang === "en" ? "320 per one 300" : "320 na jedno 300"}</div>
            </div>
            <div style={{ padding: "10px 12px", borderRadius: 10, background: "rgba(255,255,255,0.035)", border: "1px solid rgba(255,255,255,0.07)" }}>
              <div style={{ fontSize: 11, color: "var(--text-muted)" }}>{lang === "en" ? "Daily streak" : "Seria dni"}</div>
              <strong style={{ fontSize: 19, color: "#f472b6" }}>{sessionStats.current_streak_days}d</strong>
              <div style={{ fontSize: 11, color: "var(--text-dim)" }}>{lang === "en" ? `record ${sessionStats.best_streak_days}d` : `rekord ${sessionStats.best_streak_days}d`}</div>
            </div>
          </div>
          <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
            <div style={{ fontSize: 11.5, color: "var(--text-muted)" }}>{lang === "en" ? "Last 12 weeks activity (cleared maps)" : "Aktywno\u015b\u0107 z ostatnich 12 tygodni (uko\u0144czone mapy)"}</div>
            <div style={{ display: "grid", gridTemplateColumns: "repeat(12, minmax(0, 1fr))", gridTemplateRows: "repeat(7, 13px)", gridAutoFlow: "column", gap: 4, maxWidth: 320 }}>
              {sessionStats.heatmap_days.map((d) => {
                const c = d.passed_count;
                const bg = c === 0 ? "rgba(255,255,255,0.06)" : c <= 2 ? "rgba(168,85,247,0.38)" : c <= 5 ? "rgba(244,114,182,0.58)" : c <= 10 ? "rgba(244,114,182,0.82)" : "#4ade80";
                return (
                  <div
                    key={d.date}
                    title={`${d.date}${DOT}${d.passed_count} ${lang === "en" ? "cleared" : "uko\u0144czonych"}${d.avg_acc > 0 ? `${DOT}${d.avg_acc.toFixed(1)}%` : ""}`}
                    style={{ borderRadius: 3, background: bg, border: d.date === sessionStats.today_date ? "1px solid #fff" : "1px solid rgba(255,255,255,0.04)" }}
                  />
                );
              })}
            </div>
          </div>
        </div>
      )}

      <div className="warmup-bar" style={{ justifyContent: "flex-start", gap: 12, padding: "13px 16px", borderColor: improving ? "rgba(74,222,128,0.35)" : "rgba(255,255,255,0.12)", background: improving ? "rgba(74,222,128,0.07)" : undefined }}>
'@
$t = Replace-Once $t $old $new 'InsightsTabs.tsx render session + heatmap'
$filesToPatch['src\components\InsightsTabs.tsx'] = $t

# --- src\App.tsx ---
$t = Load-Src 'src\App.tsx'
$old = @'
interface LiveSyncSnapshot {
  changed: boolean;
  throttled: boolean;
  new_scores_count: number;
  completed_beatmap_ids: number[];
  best_acc_by_beatmap: Record<string, number>;
  warmup_progress: DailyWarmupState | null;
  lucky_status: string | null;
  lucky_attempts_used: number | null;
}
'@
$new = @'
interface RateAccEntry {
  rate: number;
  acc: number;
}

interface LiveSyncSnapshot {
  changed: boolean;
  throttled: boolean;
  new_scores_count: number;
  completed_beatmap_ids: number[];
  best_acc_by_beatmap: Record<string, number>;
  rate_acc_by_beatmap: Record<string, RateAccEntry[]>;
  warmup_progress: DailyWarmupState | null;
  lucky_status: string | null;
  lucky_attempts_used: number | null;
}
'@
$t = Replace-Once $t $old $new 'App.tsx RateAccEntry'
$old = @'
  const [bestAccByBeatmap, setBestAccByBeatmap] = useState<Record<string, number>>({});
'@
$new = @'
  const [bestAccByBeatmap, setBestAccByBeatmap] = useState<Record<string, number>>({});
  const [rateAccByBeatmap, setRateAccByBeatmap] = useState<Record<string, RateAccEntry[]>>({});
'@
$t = Replace-Once $t $old $new 'App.tsx state'
$old = @'
  const loadPlayedIds = useCallback(async () => {
    try {
      const [ids, accMap] = await Promise.all([
        invoke<number[]>("get_played_beatmap_ids"),
        invoke<Record<string, number>>("get_best_acc_by_beatmap"),
      ]);
      setPlayedBeatmapIds(new Set(ids));
      setBestAccByBeatmap(accMap);
'@
$new = @'
  const hasPassedAtRate = useCallback(
    (beatmapId: number, requiredRatePct = 100): boolean => {
      const list = rateAccByBeatmap[String(beatmapId)];
      if (!list || list.length === 0) return false;
      return list.some((e) => e.rate >= requiredRatePct);
    },
    [rateAccByBeatmap]
  );

  const loadPlayedIds = useCallback(async () => {
    try {
      const [ids, accMap, rateMap] = await Promise.all([
        invoke<number[]>("get_played_beatmap_ids"),
        invoke<Record<string, number>>("get_best_acc_by_beatmap"),
        invoke<Record<string, RateAccEntry[]>>("get_rate_acc_by_beatmap"),
      ]);
      setPlayedBeatmapIds(new Set(ids));
      setBestAccByBeatmap(accMap);
      setRateAccByBeatmap(rateMap);
'@
$t = Replace-Once $t $old $new 'App.tsx hasPassedAtRate + load'
$old = @'
          setPlayedBeatmapIds(new Set(snap.completed_beatmap_ids));
          setBestAccByBeatmap(snap.best_acc_by_beatmap);
'@
$new = @'
          setPlayedBeatmapIds(new Set(snap.completed_beatmap_ids));
          setBestAccByBeatmap(snap.best_acc_by_beatmap);
          setRateAccByBeatmap(snap.rate_acc_by_beatmap ?? {});
'@
$t = Replace-Once $t $old $new 'App.tsx poll rateMap'
$old = @'
                          {playedIdsLoaded && playedBeatmapIds.has(item.beatmap_id) ? <span className="badge done">{"\u2713"} {lang === "en" ? "Cleared" : "Uko\u0144czone"}</span> : (playedIdsLoaded ? !playedBeatmapIds.has(item.beatmap_id) : item.is_new_unplayed) && <span className="badge new">{t("newBadge")}</span>}
                          <span className="badge ln" title=
'@
$new = @'
                          {playedIdsLoaded && hasPassedAtRate(item.beatmap_id, item.rate_pct) ? <span className="badge done">{"\u2713"} {lang === "en" ? "Cleared" : "Uko\u0144czone"}</span> : (playedIdsLoaded ? !hasPassedAtRate(item.beatmap_id, item.rate_pct) : item.is_new_unplayed) && <span className="badge new">{t("newBadge")}</span>}
                          <span className="badge ln" title=
'@
$t = Replace-Once $t $old $new 'App.tsx PP Farm badge'
$old = @'
                        {playedIdsLoaded && playedBeatmapIds.has(item.beatmap_id) ? <span className="badge done">{"\u2713"} {lang === "en" ? "Cleared" : "Uko\u0144czone"}</span> : (playedIdsLoaded ? !playedBeatmapIds.has(item.beatmap_id) : Boolean(item.is_new_unplayed)) && <span className="badge new">{t("newBadge")}</span>}
'@
$new = @'
                        {playedIdsLoaded && hasPassedAtRate(item.beatmap_id, item.rate_pct) ? <span className="badge done">{"\u2713"} {lang === "en" ? "Cleared" : "Uko\u0144czone"}</span> : (playedIdsLoaded ? !hasPassedAtRate(item.beatmap_id, item.rate_pct) : Boolean(item.is_new_unplayed)) && <span className="badge new">{t("newBadge")}</span>}
'@
$t = Replace-Once $t $old $new 'App.tsx Push badge'
$old = @'
                        {playedIdsLoaded && playedBeatmapIds.has(item.beatmap_id) ? <span className="badge done">{"\u2713"} {lang === "en" ? "Cleared" : "Uko\u0144czone"}</span> : (playedIdsLoaded ? !playedBeatmapIds.has(item.beatmap_id) : item.is_new_unplayed) && <span className="badge new">{t("newBadge")}</span>}
                        <span className="badge ln">LN {Math.round(item.ln_ratio * 100)}%</span>
'@
$new = @'
                        {playedIdsLoaded && hasPassedAtRate(item.beatmap_id, item.rate_pct) ? <span className="badge done">{"\u2713"} {lang === "en" ? "Cleared" : "Uko\u0144czone"}</span> : (playedIdsLoaded ? !hasPassedAtRate(item.beatmap_id, item.rate_pct) : item.is_new_unplayed) && <span className="badge new">{t("newBadge")}</span>}
                        <span className="badge ln">LN {Math.round(item.ln_ratio * 100)}%</span>
'@
$t = Replace-Once $t $old $new 'App.tsx Dans badge'
$old = @'
          bestAccByBeatmap={bestAccByBeatmap}
          playedIdsLoaded={playedIdsLoaded}
          liveSyncVersion={liveSyncVersion}
'@
$new = @'
          bestAccByBeatmap={bestAccByBeatmap}
          rateAccByBeatmap={rateAccByBeatmap}
          playedIdsLoaded={playedIdsLoaded}
          liveSyncVersion={liveSyncVersion}
'@
$t = Replace-Once $t $old $new 'App.tsx PracticePlanTab prop'
$old = @'
                    card={{
                      ...card,
                      is_new: playedIdsLoaded ? !playedBeatmapIds.has(card.beatmap_id) : card.is_new,
                    }}
                    isPassed={playedIdsLoaded && playedBeatmapIds.has(card.beatmap_id)}
'@
$new = @'
                    card={{
                      ...card,
                      is_new: playedIdsLoaded ? !hasPassedAtRate(card.beatmap_id, card.recommended_rate ? Math.round(card.recommended_rate * 100) : 100) : card.is_new,
                    }}
                    isPassed={playedIdsLoaded && hasPassedAtRate(card.beatmap_id, card.recommended_rate ? Math.round(card.recommended_rate * 100) : 100)}
'@
$t = Replace-Once $t $old $new 'App.tsx Queue badge'
$filesToPatch['src\App.tsx'] = $t

$backupDir = Join-Path $root '.backup_v031'
Write-Host "[2/5] Tworze backup w .backup_v031 i zapisuje 10 plikow..." -ForegroundColor Cyan
foreach ($kv in $filesToPatch.GetEnumerator()) {
    $srcPath = Join-Path $root $kv.Key
    $bakPath = Join-Path $backupDir $kv.Key
    New-Item -ItemType Directory -Force -Path (Split-Path $bakPath -Parent) | Out-Null
    Copy-Item -LiteralPath $srcPath -Destination $bakPath -Force
    [System.IO.File]::WriteAllText($srcPath, $kv.Value, $utf8NoBom)
    Write-Host "  OK: $($kv.Key)" -ForegroundColor Green
}

Write-Host "[3/5] Buduje aplikacje i instalator NSIS v0.3.1 (npm run tauri build)..." -ForegroundColor Cyan
& npm run tauri build
if ($LASTEXITCODE -ne 0) {
    throw "Build nie powiodl sie (exit $LASTEXITCODE). Release v0.3.1 NIE zostal utworzony."
}

$nsisDir = Join-Path $root 'src-tauri\target\release\bundle\nsis'
$exe = Get-ChildItem -LiteralPath $nsisDir -Filter '*0.3.1*.exe' | Sort-Object LastWriteTime -Descending | Select-Object -First 1
if (-not $exe) {
    $exe = Get-ChildItem -LiteralPath $nsisDir -Filter '*.exe' | Sort-Object LastWriteTime -Descending | Select-Object -First 1
}
if (-not $exe) {
    throw "Nie znaleziono instalatora .exe w $nsisDir"
}

Write-Host "[4/5] Kopiuje catalog_4k.json.gz z v0.3.0 i publikuje NOWY release v0.3.1..." -ForegroundColor Cyan
$tmpCatDir = Join-Path $env:TEMP 'osu_coach_cat_v031'
New-Item -ItemType Directory -Force -Path $tmpCatDir | Out-Null
$catPath = Join-Path $tmpCatDir 'catalog_4k.json.gz'
$ErrorActionPreference = 'Continue'
& gh release download v0.3.0 -p 'catalog_4k.json.gz' -D $tmpCatDir --clobber
$catOk = ($LASTEXITCODE -eq 0 -and (Test-Path -LiteralPath $catPath))
if (-not $catOk -and (Test-Path -LiteralPath (Join-Path $root 'catalog_4k.json.gz'))) {
    Copy-Item -LiteralPath (Join-Path $root 'catalog_4k.json.gz') -Destination $catPath -Force
    $catOk = $true
}

$notes = @'
## Co nowego w v0.3.1 (100% osu!lazer)
- Wyniki i cele liczone per (beatmap_id, rate_pct) - wyzszy rate zalicza, nizszy (np. HT 0.75x) nie zalicza mapy Nomod 1.00x
- Przycisk **Wymien te mape** na kazdej karcie w zakladce Trening (reroll 1 slotu bez resetowania calego planu)
- Nowa karta **Dzisiejsza sesja** (ukonczone dzis, celnosc vs 7 dni, czystosc 320:300) i delikatne ostrzezenie o zmeczeniu
- **Daily streak** oraz 12-tygodniowa **heatmapa dni** w zakladce Postep
- Wyrownana wersja 0.3.1 w package.json, Cargo.toml i tauri.conf.json (auto-updater dziala poprawnie)
'@

$assets = @($exe.FullName)
if ($catOk) { $assets += $catPath }

& gh release view v0.3.1 >$null 2>&1
if ($LASTEXITCODE -eq 0) {
    & gh release upload v0.3.1 @assets --clobber
} else {
    & gh release create v0.3.1 @assets --title "osu!mania 4K Coach v0.3.1" --notes $notes --latest
}
$ghExit = $LASTEXITCODE
$ErrorActionPreference = 'Stop'
Remove-Item -LiteralPath $tmpCatDir -Recurse -Force -ErrorAction SilentlyContinue
if ($ghExit -ne 0) {
    throw "Blad podczas publikacji release v0.3.1!"
}

Write-Host "`nGOTOWE! Opublikowano release v0.3.1:" -ForegroundColor Green
& gh release view v0.3.1 --json assets --jq '.assets[].name'
Write-Host "`n[5/5] Uruchamiam nowy instalator: $($exe.Name)..." -ForegroundColor Cyan
Start-Process -FilePath $exe.FullName