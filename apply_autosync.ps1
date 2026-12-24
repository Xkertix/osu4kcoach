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

Write-Host "[1/4] Przygotowuje poprawki (100% osu!lazer)..." -ForegroundColor Cyan

# --- src-tauri\src\db.rs ---
$t = Load-Src 'src-tauri\src\db.rs'
$old = @'
AND (?2 = 0 OR (b.in_lazer_library = 0 AND NOT EXISTS (
                   SELECT 1 FROM player_scores ps WHERE ps.beatmap_id = b.beatmap_id
               )))
'@
$new = @'
AND (?2 = 0 OR (b.in_lazer_library = 0 AND NOT EXISTS (
                   SELECT 1 FROM player_scores ps WHERE ps.beatmap_id = b.beatmap_id AND ps.passed = 1
               )))
'@
$t = Replace-Once $t $old $new 'db.rs pp_farm passed=1'
$old = @'
AND (?8 = 0 OR (NOT EXISTS (
                   SELECT 1 FROM player_scores ps WHERE ps.beatmap_id = b.beatmap_id
               )))
'@
$new = @'
AND (?8 = 0 OR (NOT EXISTS (
                   SELECT 1 FROM player_scores ps WHERE ps.beatmap_id = b.beatmap_id AND ps.passed = 1
               )))
'@
$t = Replace-Once $t $old $new 'db.rs discover passed=1'
$old = @'
"({status_part}) AND NOT EXISTS (SELECT 1 FROM player_scores ps WHERE ps.beatmap_id = b.beatmap_id)"
'@
$new = @'
"({status_part}) AND NOT EXISTS (SELECT 1 FROM player_scores ps WHERE ps.beatmap_id = b.beatmap_id AND ps.passed = 1)"
'@
$t = Replace-Once $t $old $new 'db.rs lucky passed=1'
$filesToPatch['src-tauri\src\db.rs'] = $t

# --- src-tauri\src\warmup_generator.rs ---
$t = Load-Src 'src-tauri\src\warmup_generator.rs'
$old = @'
    let recent = api.fetch_user_recent_scores(user_id, 50).await?;
    evaluate_warmup_scores(&plan, &mut state, &recent);
'@
$new = @'
    let recent = api.fetch_user_recent_scores(user_id, 50).await?;
    let _ = crate::persist_recent_scores(db, &recent);
    evaluate_warmup_scores(&plan, &mut state, &recent);
'@
$t = Replace-Once $t $old $new 'warmup_generator.rs persist recent'
$filesToPatch['src-tauri\src\warmup_generator.rs'] = $t

# --- src-tauri\src\lucky_map.rs ---
$t = Load-Src 'src-tauri\src\lucky_map.rs'
$old = @'
    let recent_scores = api
        .fetch_user_recent_scores(user_id, LUCKY_RECENT_FETCH_LIMIT)
        .await?;
    let outcome = evaluate_lucky_attempts(&mut run, &recent_scores, now_utc);
'@
$new = @'
    let recent_scores = api
        .fetch_user_recent_scores(user_id, LUCKY_RECENT_FETCH_LIMIT)
        .await?;
    let _ = crate::persist_recent_scores(db, &recent_scores);
    let outcome = evaluate_lucky_attempts(&mut run, &recent_scores, now_utc);
'@
$t = Replace-Once $t $old $new 'lucky_map.rs persist recent'
$filesToPatch['src-tauri\src\lucky_map.rs'] = $t

# --- src-tauri\src\practice_plan.rs ---
$t = Load-Src 'src-tauri\src\practice_plan.rs'
$old = @'
fn refresh_plan_progress(db: &Database, plan: &mut PracticePlan) {
    let played_ids: HashSet<i64> = db.list_player_scores().unwrap_or_default().into_iter().map(|s| s.beatmap_id).collect();
    let manual_set: HashSet<i64> = plan.manual_done_ids.iter().copied().collect();
    let (mut done, mut total) = (0usize, 0usize);
    for sess in &mut plan.sessions {
        for m in &mut sess.maps {
            m.played = played_ids.contains(&m.beatmap_id);
            m.manual_done = manual_set.contains(&m.beatmap_id);
            if let Ok(Some(bm)) = db.get_beatmap(m.beatmap_id) { m.in_lazer_library = bm.in_lazer_library; }
            total += 1;
            if m.played || m.manual_done { done += 1; }
        }
    }
    plan.completed_count = done;
    plan.total_count = total;
}
'@
$new = @'
fn refresh_plan_progress(db: &Database, plan: &mut PracticePlan) {
    let best_acc_map = db.get_best_acc_by_beatmap().unwrap_or_default();
    let manual_set: HashSet<i64> = plan.manual_done_ids.iter().copied().collect();
    let (mut done, mut total) = (0usize, 0usize);
    for sess in &mut plan.sessions {
        for m in &mut sess.maps {
            m.played = best_acc_map
                .get(&m.beatmap_id)
                .is_some_and(|&acc| acc >= m.target_acc);
            m.manual_done = manual_set.contains(&m.beatmap_id);
            if let Ok(Some(bm)) = db.get_beatmap(m.beatmap_id) { m.in_lazer_library = bm.in_lazer_library; }
            total += 1;
            if m.played || m.manual_done { done += 1; }
        }
    }
    plan.completed_count = done;
    plan.total_count = total;
}
'@
$t = Replace-Once $t $old $new 'practice_plan.rs goal+passed'
$filesToPatch['src-tauri\src\practice_plan.rs'] = $t

# --- src-tauri\src\lib.rs ---
$t = Load-Src 'src-tauri\src\lib.rs'
$old = @'
pub struct AppState {
    pub db: Arc<Database>,
    pub api: Arc<OsuClient>,
    pub data_dir: PathBuf,
    pub scan_progress: Arc<Mutex<ScanProgress>>,
    pub scan_cancel: Arc<AtomicBool>,
    pub lazer_auto_scan_running: Arc<AtomicBool>,
}
'@
$new = @'
#[derive(Debug, Default)]
pub struct LivePollState {
    pub last_api_fetch_ms: i64,
    pub last_signature: String,
}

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
'@
$t = Replace-Once $t $old $new 'lib.rs AppState + LiveSyncSnapshot'
$old = @'
async fn get_played_beatmap_ids(state: State<'_, AppState>) -> Result<Vec<i64>, String> {
    let scores = state
        .db
        .list_player_scores()
        .map_err(|e| format!("Blad odczytu player_scores: {e}"))?;
    let mut set = std::collections::HashSet::with_capacity(scores.len());
    for s in scores {
        set.insert(s.beatmap_id);
    }
    Ok(set.into_iter().collect())
}
'@
$new = @'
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
                warmup_progress: None,
                lucky_status: None,
                lucky_attempts_used: None,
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
    let mut warmup_progress_opt: Option<DailyWarmupState> = None;

    if let Some(user_id) = user_id_opt {
        if let Ok(recent) = state.api.fetch_user_recent_scores(user_id, 50).await {
            new_scores_count = persist_recent_scores(&state.db, &recent);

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

    let best_acc_raw = state.db.get_best_acc_by_beatmap().unwrap_or_default();
    let mut completed_ids: Vec<i64> = best_acc_raw.keys().copied().collect();
    completed_ids.sort_unstable();
    let acc_sum: f64 = best_acc_raw.values().sum();
    let best_acc_map: std::collections::HashMap<String, f64> = best_acc_raw
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();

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
        "{}|{}|{:.3}|{}|{:?}|{:?}",
        latest_score_id,
        completed_ids.len(),
        acc_sum,
        warmup_sig,
        lucky_status,
        lucky_attempts_used
    );

    let changed = {
        let mut guard = state.live_poll_state.lock().unwrap();
        let is_changed = new_scores_count > 0 || guard.last_signature != sig;
        guard.last_signature = sig;
        is_changed
    };

    Ok(LiveSyncSnapshot {
        changed,
        throttled: false,
        new_scores_count,
        completed_beatmap_ids: completed_ids,
        best_acc_by_beatmap: best_acc_map,
        warmup_progress: warmup_progress_opt,
        lucky_status,
        lucky_attempts_used,
    })
}
'@
$t = Replace-Once $t $old $new 'lib.rs poll_live_progress'
$old = @'
            let lazer_auto_scan_running = Arc::new(AtomicBool::new(false));
            app.manage(AppState {
                db,
                api,
                data_dir,
                scan_progress,
                scan_cancel,
                lazer_auto_scan_running,
            });
'@
$new = @'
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
'@
$t = Replace-Once $t $old $new 'lib.rs app.manage'
$old = @'
            get_played_beatmap_ids,
'@
$new = @'
            get_played_beatmap_ids,
            get_best_acc_by_beatmap,
            poll_live_progress,
'@
$t = Replace-Once $t $old $new 'lib.rs invoke_handler'
$filesToPatch['src-tauri\src\lib.rs'] = $t

# --- src\components\MapCard.tsx ---
$t = Load-Src 'src\components\MapCard.tsx'
$old = @'
  showDismiss?: boolean;
  isOpening?: boolean;
}
'@
$new = @'
  showDismiss?: boolean;
  isOpening?: boolean;
  isPassed?: boolean;
}
'@
$t = Replace-Once $t $old $new 'MapCard.tsx prop'
$old = @'
  showDismiss = true,
  isOpening = false,
}) => {
'@
$new = @'
  showDismiss = true,
  isOpening = false,
  isPassed = false,
}) => {
'@
$t = Replace-Once $t $old $new 'MapCard.tsx destructure'
$old = @'
    <div className={`map-card ${card.warmup_done ? "done" : ""}`}>
'@
$new = @'
    <div className={`map-card ${card.warmup_done || isPassed ? "done" : ""}`}>
'@
$t = Replace-Once $t $old $new 'MapCard.tsx class'
$old = @'
            {card.warmup_done && (
              <span className="badge done">
                <Check size={11} style={{ display: "inline", marginRight: 3 }} />
                {t("stageDoneBadge")}
              </span>
            )}
'@
$new = @'
            {card.warmup_done ? (
              <span className="badge done">
                <Check size={11} style={{ display: "inline", marginRight: 3 }} />
                {t("stageDoneBadge")}
              </span>
            ) : isPassed ? (
              <span className="badge done">
                <Check size={11} style={{ display: "inline", marginRight: 3 }} />
                {lang === "en" ? "Cleared" : "Uko\u0144czone"}
              </span>
            ) : null}
'@
$t = Replace-Once $t $old $new 'MapCard.tsx badge'
$filesToPatch['src\components\MapCard.tsx'] = $t

# --- src\components\PracticePlanTab.tsx ---
$t = Load-Src 'src\components\PracticePlanTab.tsx'
$old = @'
export const PracticePlanTab: React.FC<{
  lang: string; openingMapIds: Record<number, boolean>; queueIds: Set<number>; playedBeatmapIds: Set<number>; playedIdsLoaded: boolean;
  onOpenBeatmap: (id: number, title?: string) => void; onOpenSimilar: (id: number) => void; onToggleQueueById: (id: number) => void; onNotify: (m: string, t?: "info" | "success" | "error") => void;
}> = ({ lang, openingMapIds, queueIds, playedBeatmapIds, playedIdsLoaded, onOpenBeatmap, onOpenSimilar, onToggleQueueById, onNotify }) => {
'@
$new = @'
export const PracticePlanTab: React.FC<{
  lang: string; openingMapIds: Record<number, boolean>; queueIds: Set<number>; playedBeatmapIds?: Set<number>; bestAccByBeatmap?: Record<string, number>; playedIdsLoaded: boolean; liveSyncVersion?: number;
  onOpenBeatmap: (id: number, title?: string) => void; onOpenSimilar: (id: number) => void; onToggleQueueById: (id: number) => void; onNotify: (m: string, t?: "info" | "success" | "error") => void;
}> = ({ lang, openingMapIds, queueIds, bestAccByBeatmap = {}, playedIdsLoaded, liveSyncVersion = 0, onOpenBeatmap, onOpenSimilar, onToggleQueueById, onNotify }) => {
'@
$t = Replace-Once $t $old $new 'PracticePlanTab.tsx props'
$old = @'
  useEffect(() => { void loadPlan(focus, false); }, [focus, loadPlan]);
'@
$new = @'
  useEffect(() => { void loadPlan(focus, false); }, [focus, loadPlan]);
  useEffect(() => {
    if (liveSyncVersion <= 0) return;
    void invoke<PracticePlan>("get_practice_plan", { focusSkill: focus === "auto" ? null : focus, forceNew: false })
      .then((res) => setPlan(res))
      .catch(() => {});
  }, [liveSyncVersion, focus]);
'@
$t = Replace-Once $t $old $new 'PracticePlanTab.tsx live reload'
$old = @'
  const isDone = (m: PracticeMapItem) => m.manual_done || (playedIdsLoaded ? playedBeatmapIds.has(m.beatmap_id) : m.played);
'@
$new = @'
  const getBestAcc = (id: number) => bestAccByBeatmap[String(id)];
  const fmtGoal = (v: number) => (Math.abs(v - Math.round(v)) < 0.05 ? v.toFixed(0) : v.toFixed(1));
  const isDone = (m: PracticeMapItem) => {
    if (m.manual_done) return true;
    if (playedIdsLoaded) {
      const acc = getBestAcc(m.beatmap_id);
      return acc !== undefined && acc >= m.target_acc;
    }
    return m.played;
  };
'@
$t = Replace-Once $t $old $new 'PracticePlanTab.tsx isDone'
$old = @'
                              <span className="badge">{lang === "en" ? `Goal ${m.target_acc.toFixed(0)}%` : `Cel ~${m.target_acc.toFixed(0)}%`}</span>
                              {done && <span className="badge done">{"\u2713"} {lang === "en" ? "Done" : "Zagrane"}</span>}
'@
$new = @'
                              <span className="badge">{lang === "en" ? `Goal ${fmtGoal(m.target_acc)}%` : `Cel ${fmtGoal(m.target_acc)}%`}</span>
                              {done ? (
                                <span className="badge done">{"\u2713"} {lang === "en" ? "Cleared" : "Uko\u0144czone"}</span>
                              ) : getBestAcc(m.beatmap_id) !== undefined ? (
                                <span className="badge" style={{ color: "#fde68a" }}>{lang === "en" ? `Best ${getBestAcc(m.beatmap_id)!.toFixed(1)}%` : `Najl. ${getBestAcc(m.beatmap_id)!.toFixed(1)}%`}</span>
                              ) : null}
'@
$t = Replace-Once $t $old $new 'PracticePlanTab.tsx badges'
$filesToPatch['src\components\PracticePlanTab.tsx'] = $t

# --- src\components\LuckyMapTab.tsx ---
$t = Load-Src 'src\components\LuckyMapTab.tsx'
$old = @'
interface LuckyMapTabProps {
  isActiveTab: boolean;
  hasApiKeys: boolean;
  onOpenSettings: () => void;
  onNotify: (msg: string, tone: "info" | "success" | "error") => void;
}
'@
$new = @'
interface LuckyMapTabProps {
  isActiveTab: boolean;
  hasApiKeys: boolean;
  liveSyncVersion?: number;
  onOpenedMap?: () => void;
  onOpenSettings: () => void;
  onNotify: (msg: string, tone: "info" | "success" | "error") => void;
}
'@
$t = Replace-Once $t $old $new 'LuckyMapTab.tsx props'
$old = @'
export const LuckyMapTab: React.FC<LuckyMapTabProps> = ({
  isActiveTab,
  hasApiKeys,
  onOpenSettings,
  onNotify,
}) => {
'@
$new = @'
export const LuckyMapTab: React.FC<LuckyMapTabProps> = ({
  isActiveTab,
  hasApiKeys,
  liveSyncVersion,
  onOpenedMap,
  onOpenSettings,
  onNotify,
}) => {
'@
$t = Replace-Once $t $old $new 'LuckyMapTab.tsx destructure'
$old = @'
  useEffect(() => {
    loadState();
  }, [loadState]);
'@
$new = @'
  useEffect(() => {
    loadState();
  }, [loadState]);
  useEffect(() => {
    if (liveSyncVersion && liveSyncVersion > 0) {
      void loadState();
    }
  }, [liveSyncVersion, loadState]);
'@
$t = Replace-Once $t $old $new 'LuckyMapTab.tsx live reload'
$old = @'
    if (!isActiveTab || activeRunStatus !== "active" || !hasApiKeys) {
      return;
    }
'@
$new = @'
    if (liveSyncVersion !== undefined || !isActiveTab || activeRunStatus !== "active" || !hasApiKeys) {
      return;
    }
'@
$t = Replace-Once $t $old $new 'LuckyMapTab.tsx disable duplicate interval'
$old = @'
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [isActiveTab, activeRunStatus, hasApiKeys, handleCheckNow]);
'@
$new = @'
    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [liveSyncVersion, isActiveTab, activeRunStatus, hasApiKeys, handleCheckNow]);
'@
$t = Replace-Once $t $old $new 'LuckyMapTab.tsx deps'
$old = @'
      await invoke("open_beatmap_in_lazer", { beatmapId: state.active_run.beatmap_id });
      onNotify(t("toastOpeningGeneric"), "info");
'@
$new = @'
      onOpenedMap?.();
      await invoke("open_beatmap_in_lazer", { beatmapId: state.active_run.beatmap_id });
      onNotify(t("toastOpeningGeneric"), "info");
'@
$t = Replace-Once $t $old $new 'LuckyMapTab.tsx onOpenedMap'
$filesToPatch['src\components\LuckyMapTab.tsx'] = $t

# --- src\components\InsightsTabs.tsx ---
$t = Load-Src 'src\components\InsightsTabs.tsx'
$old = @'
export const ProgressTab: React.FC<{
  lang: string; onOpenCompare: (id: number) => void; onOpenSimilar: (id: number) => void; onOpenBeatmap: (id: number, title?: string) => void;
}> = ({ lang, onOpenCompare, onOpenSimilar, onOpenBeatmap }) => {
'@
$new = @'
export const ProgressTab: React.FC<{
  lang: string; liveSyncVersion?: number; onOpenCompare: (id: number) => void; onOpenSimilar: (id: number) => void; onOpenBeatmap: (id: number, title?: string) => void;
}> = ({ lang, liveSyncVersion = 0, onOpenCompare, onOpenSimilar, onOpenBeatmap }) => {
'@
$t = Replace-Once $t $old $new 'InsightsTabs.tsx ProgressTab props'
$old = @'
  useEffect(() => { void loadReport(); }, [loadReport]);
'@
$new = @'
  useEffect(() => { void loadReport(); }, [loadReport]);
  useEffect(() => {
    if (liveSyncVersion <= 0) return;
    invoke<ProgressReport>("get_progress_report").then(setReport).catch(() => {});
  }, [liveSyncVersion]);
'@
$t = Replace-Once $t $old $new 'InsightsTabs.tsx ProgressTab live reload'
$old = @'
                    {!isPlayed && <span className="badge new">{lang === "en" ? "+ NEW" : "+ NOWA"}</span>}
'@
$new = @'
                    {isPlayed ? <span className="badge done">{"\u2713"} {lang === "en" ? "Cleared" : "Uko\u0144czone"}</span> : <span className="badge new">{lang === "en" ? "+ NEW" : "+ NOWA"}</span>}
'@
$t = Replace-Once $t $old $new 'InsightsTabs.tsx WeeklyNewTab badge'
$filesToPatch['src\components\InsightsTabs.tsx'] = $t

# --- src\App.tsx ---
$t = Load-Src 'src\App.tsx'
$old = @'
interface UpdateInfo {
'@
$new = @'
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

interface UpdateInfo {
'@
$t = Replace-Once $t $old $new 'App.tsx LiveSyncSnapshot'
$old = @'
  const [playedBeatmapIds, setPlayedBeatmapIds] = useState<Set<number>>(() => new Set());
  const [playedIdsLoaded, setPlayedIdsLoaded] = useState<boolean>(false);
  const [retriedIds, setRetriedIds] = useState<Set<number>>(() => new Set());
'@
$new = @'
  const [playedBeatmapIds, setPlayedBeatmapIds] = useState<Set<number>>(() => new Set());
  const [bestAccByBeatmap, setBestAccByBeatmap] = useState<Record<string, number>>({});
  const [playedIdsLoaded, setPlayedIdsLoaded] = useState<boolean>(false);
  const [liveSyncVersion, setLiveSyncVersion] = useState<number>(0);
  const [retriedIds, setRetriedIds] = useState<Set<number>>(() => new Set());
  const playedIdsLoadedRef = useRef<boolean>(false);
  const livePollInFlightRef = useRef<boolean>(false);
  const fastModeUntilRef = useRef<number>(0);
  const lastFocusPollRef = useRef<number>(0);
  const prevLuckyStatusRef = useRef<string | null>(null);
'@
$t = Replace-Once $t $old $new 'App.tsx state + refs'
$old = @'
  const warmupComplete = warmupCount >= 3;

'@
$new = ''
$t = Replace-Once $t $old $new 'App.tsx remove unused warmupComplete'
$old = @'
  const loadPlayedIds = useCallback(async () => {
    try {
      const ids = await invoke<number[]>("get_played_beatmap_ids");
      setPlayedBeatmapIds(new Set(ids));
      setPlayedIdsLoaded(true);
      try {
        const rep = await invoke<{ retry_summaries?: { beatmap_id: number }[] }>("get_progress_report");
        if (rep?.retry_summaries) setRetriedIds(new Set(rep.retry_summaries.map((r) => r.beatmap_id)));
      } catch {}
    } catch {
      // ignore transient errors
    }
  }, []);

  useEffect(() => {
    if (!configured) return;
    void loadPlayedIds();
    const timer = window.setInterval(() => {
      void invoke("check_warmup_progress")
        .catch(() => {})
        .finally(() => {
          void loadPlayedIds();
        });
    }, 35_000);
    return () => window.clearInterval(timer);
  }, [configured, loadPlayedIds]);

  useEffect(() => {
    if (!configured || warmupComplete) return;
    const timer = window.setInterval(() => {
      void checkWarmupProgress(true);
    }, 45_000);
    return () => window.clearInterval(timer);
  }, [configured, warmupComplete, checkWarmupProgress]);
'@
$new = @'
  const activateFastPoll = useCallback(() => {
    fastModeUntilRef.current = Date.now() + 10 * 60 * 1000;
  }, []);

  const loadPlayedIds = useCallback(async () => {
    try {
      const [ids, accMap] = await Promise.all([
        invoke<number[]>("get_played_beatmap_ids"),
        invoke<Record<string, number>>("get_best_acc_by_beatmap"),
      ]);
      setPlayedBeatmapIds(new Set(ids));
      setBestAccByBeatmap(accMap);
      playedIdsLoadedRef.current = true;
      setPlayedIdsLoaded(true);
      try {
        const rep = await invoke<{ retry_summaries?: { beatmap_id: number }[] }>("get_progress_report");
        if (rep?.retry_summaries) setRetriedIds(new Set(rep.retry_summaries.map((r) => r.beatmap_id)));
      } catch {}
    } catch {
      // ignore transient errors
    }
  }, []);

  const pollLiveProgress = useCallback(
    async (forceApi = false) => {
      if (!configured || livePollInFlightRef.current) return;
      livePollInFlightRef.current = true;
      try {
        const snap = await invoke<LiveSyncSnapshot>("poll_live_progress", { forceApi });
        if (snap.throttled) return;
        if (snap.changed || !playedIdsLoadedRef.current) {
          setPlayedBeatmapIds(new Set(snap.completed_beatmap_ids));
          setBestAccByBeatmap(snap.best_acc_by_beatmap);
          playedIdsLoadedRef.current = true;
          setPlayedIdsLoaded(true);
          if (snap.warmup_progress) {
            setWarmupProgress(snap.warmup_progress);
          }
          if (prevLuckyStatusRef.current === "active") {
            if (snap.lucky_status === "cleared") pushToast(t("toastLuckyCleared"), "success");
            else if (snap.lucky_status === "failed") pushToast(t("toastLuckyFailed"), "error");
          }
          prevLuckyStatusRef.current = snap.lucky_status;
          if (snap.changed) {
            setLiveSyncVersion((v) => v + 1);
            try {
              const rep = await invoke<{ retry_summaries?: { beatmap_id: number }[] }>("get_progress_report");
              if (rep?.retry_summaries) setRetriedIds(new Set(rep.retry_summaries.map((r) => r.beatmap_id)));
            } catch {}
          }
        }
      } catch {
        // ignore transient offline / rate-limit errors
      } finally {
        livePollInFlightRef.current = false;
      }
    },
    [configured, pushToast, t]
  );

  useEffect(() => {
    if (!configured) return;
    let disposed = false;
    let timer: number | undefined;

    void loadPlayedIds();

    const schedule = (delayMs: number) => {
      if (disposed) return;
      timer = window.setTimeout(() => {
        if (disposed) return;
        void pollLiveProgress(false).finally(() => {
          const isFast = Date.now() < fastModeUntilRef.current;
          const nextDelay = isFast ? 5_000 : document.visibilityState === "hidden" ? 18_000 : 10_000;
          schedule(nextDelay);
        });
      }, delayMs);
    };

    void pollLiveProgress(false).finally(() => schedule(10_000));

    const onFocusOrVisible = () => {
      if (document.visibilityState === "hidden") return;
      const now = Date.now();
      if (now - lastFocusPollRef.current < 2_500) return;
      lastFocusPollRef.current = now;
      void pollLiveProgress(false);
    };

    window.addEventListener("focus", onFocusOrVisible);
    document.addEventListener("visibilitychange", onFocusOrVisible);

    return () => {
      disposed = true;
      if (timer !== undefined) window.clearTimeout(timer);
      window.removeEventListener("focus", onFocusOrVisible);
      document.removeEventListener("visibilitychange", onFocusOrVisible);
    };
  }, [configured, loadPlayedIds, pollLiveProgress]);
'@
$t = Replace-Once $t $old $new 'App.tsx unified smart polling'
$old = @'
  const handleOpenBeatmap = async (beatmapId: number, title?: string) => {
    setOpeningMapIds((prev) => ({ ...prev, [beatmapId]: true }));
'@
$new = @'
  const handleOpenBeatmap = async (beatmapId: number, title?: string) => {
    activateFastPoll();
    setOpeningMapIds((prev) => ({ ...prev, [beatmapId]: true }));
'@
$t = Replace-Once $t $old $new 'App.tsx handleOpenBeatmap fast poll'
$old = @'
{(playedIdsLoaded ? !playedBeatmapIds.has(row.beatmap.beatmap_id) : !row.beatmap.in_lazer_library) && <span className="badge new">{t("newBadge")}</span>}
'@
$new = @'
{playedIdsLoaded && playedBeatmapIds.has(row.beatmap.beatmap_id) ? <span className="badge done">{"\u2713"} {lang === "en" ? "Cleared" : "Uko\u0144czone"}</span> : (playedIdsLoaded ? !playedBeatmapIds.has(row.beatmap.beatmap_id) : !row.beatmap.in_lazer_library) && <span className="badge new">{t("newBadge")}</span>}
'@
$t = Replace-Once $t $old $new 'App.tsx Discover badge'
$old = @'
                          {(playedIdsLoaded ? !playedBeatmapIds.has(item.beatmap_id) : item.is_new_unplayed) && <span className="badge new">{t("newBadge")}</span>}
                          <span className="badge ln" title=
'@
$new = @'
                          {playedIdsLoaded && playedBeatmapIds.has(item.beatmap_id) ? <span className="badge done">{"\u2713"} {lang === "en" ? "Cleared" : "Uko\u0144czone"}</span> : (playedIdsLoaded ? !playedBeatmapIds.has(item.beatmap_id) : item.is_new_unplayed) && <span className="badge new">{t("newBadge")}</span>}
                          <span className="badge ln" title=
'@
$t = Replace-Once $t $old $new 'App.tsx PP Farm badge'
$old = @'
{(playedIdsLoaded ? !playedBeatmapIds.has(item.beatmap_id) : Boolean(item.is_new_unplayed)) && <span className="badge new">{t("newBadge")}</span>}
'@
$new = @'
{playedIdsLoaded && playedBeatmapIds.has(item.beatmap_id) ? <span className="badge done">{"\u2713"} {lang === "en" ? "Cleared" : "Uko\u0144czone"}</span> : (playedIdsLoaded ? !playedBeatmapIds.has(item.beatmap_id) : Boolean(item.is_new_unplayed)) && <span className="badge new">{t("newBadge")}</span>}
'@
$t = Replace-Once $t $old $new 'App.tsx Push badge'
$old = @'
                        {(playedIdsLoaded ? !playedBeatmapIds.has(item.beatmap_id) : item.is_new_unplayed) && <span className="badge new">{t("newBadge")}</span>}
                        <span className="badge ln">LN {Math.round(item.ln_ratio * 100)}%</span>
'@
$new = @'
                        {playedIdsLoaded && playedBeatmapIds.has(item.beatmap_id) ? <span className="badge done">{"\u2713"} {lang === "en" ? "Cleared" : "Uko\u0144czone"}</span> : (playedIdsLoaded ? !playedBeatmapIds.has(item.beatmap_id) : item.is_new_unplayed) && <span className="badge new">{t("newBadge")}</span>}
                        <span className="badge ln">LN {Math.round(item.ln_ratio * 100)}%</span>
'@
$t = Replace-Once $t $old $new 'App.tsx Dans badge'
$old = @'
      {/* PROGRESS TAB */}
      {activeTab === "progress" && (
        <ProgressTab
          lang={lang}
          onOpenCompare={(id) => setCompareTargetId(id)}
'@
$new = @'
      {/* PROGRESS TAB */}
      {activeTab === "progress" && (
        <ProgressTab
          lang={lang}
          liveSyncVersion={liveSyncVersion}
          onOpenCompare={(id) => setCompareTargetId(id)}
'@
$t = Replace-Once $t $old $new 'App.tsx ProgressTab prop'
$old = @'
      {/* PRACTICE PLAN TAB */}
      {activeTab === "practice" && (
        <PracticePlanTab
          lang={lang}
          openingMapIds={openingMapIds}
          queueIds={queueIds}
          playedBeatmapIds={playedBeatmapIds}
          playedIdsLoaded={playedIdsLoaded}
'@
$new = @'
      {/* PRACTICE PLAN TAB */}
      {activeTab === "practice" && (
        <PracticePlanTab
          lang={lang}
          openingMapIds={openingMapIds}
          queueIds={queueIds}
          playedBeatmapIds={playedBeatmapIds}
          bestAccByBeatmap={bestAccByBeatmap}
          playedIdsLoaded={playedIdsLoaded}
          liveSyncVersion={liveSyncVersion}
'@
$t = Replace-Once $t $old $new 'App.tsx PracticePlanTab props'
$old = @'
      {/* LUCKY MAP TAB */}
      {activeTab === "lucky" && (
        <LuckyMapTab
          isActiveTab={activeTab === "lucky"}
          hasApiKeys={hasApiKeys}
          onOpenSettings={() => setSettingsOpen(true)}
          onNotify={pushToast}
        />
      )}
'@
$new = @'
      {/* LUCKY MAP TAB */}
      {activeTab === "lucky" && (
        <LuckyMapTab
          isActiveTab={activeTab === "lucky"}
          hasApiKeys={hasApiKeys}
          liveSyncVersion={liveSyncVersion}
          onOpenedMap={activateFastPoll}
          onOpenSettings={() => setSettingsOpen(true)}
          onNotify={pushToast}
        />
      )}
'@
$t = Replace-Once $t $old $new 'App.tsx LuckyMapTab props'
$old = @'
                {queueCards.map((card) => (
                  <MapCard
                    key={card.beatmap_id}
                    card={card}
'@
$new = @'
                {queueCards.map((card) => (
                  <MapCard
                    key={card.beatmap_id}
                    card={{
                      ...card,
                      is_new: playedIdsLoaded ? !playedBeatmapIds.has(card.beatmap_id) : card.is_new,
                    }}
                    isPassed={playedIdsLoaded && playedBeatmapIds.has(card.beatmap_id)}
'@
$t = Replace-Once $t $old $new 'App.tsx Queue MapCard props'
$filesToPatch['src\App.tsx'] = $t

$backupDir = Join-Path $root '.backup_autosync'
Write-Host "[2/4] Tworze backup w .backup_autosync i zapisuje 10 plikow..." -ForegroundColor Cyan
foreach ($kv in $filesToPatch.GetEnumerator()) {
    $srcPath = Join-Path $root $kv.Key
    $bakPath = Join-Path $backupDir $kv.Key
    New-Item -ItemType Directory -Force -Path (Split-Path $bakPath -Parent) | Out-Null
    Copy-Item -LiteralPath $srcPath -Destination $bakPath -Force
    [System.IO.File]::WriteAllText($srcPath, $kv.Value, $utf8NoBom)
    Write-Host "  OK: $($kv.Key)" -ForegroundColor Green
}

Write-Host "[3/4] Buduje aplikacje i instalator NSIS (npm run tauri build)..." -ForegroundColor Cyan
& npm run tauri build
if ($LASTEXITCODE -ne 0) {
    throw "Build nie powiodl sie (exit $LASTEXITCODE). Release v0.3.0 NIE zostal ruszony."
}

$nsisDir = Join-Path $root 'src-tauri\target\release\bundle\nsis'
$exe = Get-ChildItem -LiteralPath $nsisDir -Filter '*.exe' | Sort-Object LastWriteTime -Descending | Select-Object -First 1
if (-not $exe) {
    throw "Nie znaleziono instalatora .exe w $nsisDir"
}

Write-Host "[4/4] Nadpisuje instalator w release v0.3.0: $($exe.Name)..." -ForegroundColor Cyan
& gh release upload v0.3.0 $exe.FullName --clobber
if ($LASTEXITCODE -ne 0) {
    throw "Blad podczas gh release upload!"
}

Write-Host "`nGOTOWE! Release v0.3.0 zaktualizowany:" -ForegroundColor Green
& gh release view v0.3.0 --json assets --jq '.assets[].name'