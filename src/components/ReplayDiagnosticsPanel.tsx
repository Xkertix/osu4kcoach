import React, { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Activity, AlertTriangle, CheckCircle2, RefreshCw } from "lucide-react";

interface ReplayCandidate {
  sha256: string;
  beatmap_md5: string;
  played_at: number;
  file_size: number;
}

interface ReplayQueueResponse {
  player_user_id: string | null;
  lazer_dir_found: boolean;
  newly_scanned_files: number;
  total_analyzed: number;
  total_queued: number;
  candidates: ReplayCandidate[];
}

interface ReplayPayload {
  osr_b64: string;
  osu_text: string;
  beatmap_id: string | null;
}

interface ReplayPlayRow {
  sha256: string;
  beatmap_id: string | null;
  title: string;
  artist: string;
  version: string;
  played_at: number;
  mods_json: string;
  rate_pct: number;
  has_mr: boolean;
  has_rd: boolean;
  ln_ratio: number;
  hold_count: number;
  acc_hdr: number;
  avg_offset_ms: number;
  std_offset_ms: number;
  col_acc: number[];
  col_miss: number[];
  first_half_acc: number;
  second_half_acc: number;
  first_half_miss: number;
  second_half_miss: number;
  unmatched_taps: number;
  unmatched_tap_pct: number;
  ln_has_separate: boolean;
  ln_head_avg_ms: number | null;
  ln_tail_avg_ms: number | null;
  ln_head_bad: number;
  ln_tail_bad: number;
}

interface ReplayDiagnosticsSummary {
  total_analyzed: number;
  total_filtered: number;
  pending_missing_osu: number;
  skipped_retry: number;
  skipped_other_user: number;
  skipped_non_4k: number;
  skipped_mismatch: number;
  skipped_blocked_mod: number;
  avg_offset_ms: number;
  median_offset_ms: number;
  avg_std_ms: number;
  col_avg_acc: [number, number, number, number];
  col_total_miss: [number, number, number, number];
  col_plays_count: number;
  mr_plays_included: number;
  avg_first_half_acc: number;
  avg_second_half_acc: number;
  total_first_half_miss: number;
  total_second_half_miss: number;
  stamina_delta_acc: number;
  avg_unmatched_pct: number;
  total_unmatched_taps: number;
  high_mash_count: number;
  ln_plays_count: number;
  ln_head_avg_ms: number;
  ln_tail_avg_ms: number;
  ln_head_bad: number;
  ln_head_miss: number;
  ln_tail_bad: number;
  ln_tail_miss: number;
  recent_plays: ReplayPlayRow[];
}

export interface ReplayDiagStatus {
  running: boolean;
  acceptedThisBatch: number;
  batchLimit: number;
  remaining: number;
  hasMore: boolean;
  noUserId: boolean;
  noLazerDir: boolean;
  version: number;
  scanMore: () => void;
}

const BATCH_LIMIT = 200;
const THROTTLE_MS = 120;
const DOT = " \u00b7 ";

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

export function useReplayDiagnosticsBackground(liveSyncVersion: number): ReplayDiagStatus {
  const [running, setRunning] = useState(false);
  const [acceptedThisBatch, setAcceptedThisBatch] = useState(0);
  const [remaining, setRemaining] = useState(0);
  const [hasMore, setHasMore] = useState(false);
  const [noUserId, setNoUserId] = useState(false);
  const [noLazerDir, setNoLazerDir] = useState(false);
  const [version, setVersion] = useState(0);

  const activeRef = useRef(false);
  const mountedRef = useRef(true);
  const workerRef = useRef<Worker | null>(null);

  const runBatch = useCallback(async (includeOlder = false) => {
    if (activeRef.current) return;
    activeRef.current = true;
    if (mountedRef.current) {
      setRunning(true);
      setAcceptedThisBatch(0);
    }

    try {
      const q = await invoke<ReplayQueueResponse>("prepare_replay_queue");
      if (!mountedRef.current) return;
      setNoLazerDir(!q.lazer_dir_found);
      setNoUserId(!q.player_user_id);

      if (!q.lazer_dir_found || !q.player_user_id || q.candidates.length === 0) {
        setHasMore(false);
        setRemaining(0);
        setVersion((v) => v + 1);
        return;
      }

      // After initial 200 plays, auto-runs only process strictly NEW replays.
      // Older backlog is only scanned when the user clicks "Skanuj starsze".
      let queueToRun = q.candidates;
      if (!includeOlder && q.total_analyzed >= BATCH_LIMIT) {
        try {
          const s = await invoke<ReplayDiagnosticsSummary>("get_replay_diagnostics_summary", { days: null, style: "all" });
          const newestTs = s.recent_plays[0]?.played_at ?? 0;
          if (newestTs > 0) {
            queueToRun = q.candidates.filter((c) => c.played_at > newestTs);
          }
        } catch { /* fallback */ }
      }
      if (queueToRun.length === 0) {
        setHasMore(q.total_queued > 0);
        setRemaining(queueToRun.length);
        setVersion((v) => v + 1);
        return;
      }

      if (!workerRef.current) {
        workerRef.current = new Worker(
          new URL("../workers/replayAnalyzerWorker.ts", import.meta.url),
          { type: "module" },
        );
      }
      const worker = workerRef.current;

      const askWorker = (msg: Record<string, unknown>) =>
        new Promise<{ ok: boolean; sha256: string; status?: string; diag?: Record<string, unknown> }>((resolve) => {
          const onMsg = (ev: MessageEvent) => {
            worker.removeEventListener("message", onMsg);
            worker.removeEventListener("error", onErr);
            resolve(ev.data);
          };
          const onErr = () => {
            worker.removeEventListener("message", onMsg);
            worker.removeEventListener("error", onErr);
            resolve({ ok: false, sha256: String(msg.sha256 || ""), status: "parse_error" });
          };
          worker.addEventListener("message", onMsg);
          worker.addEventListener("error", onErr);
          worker.postMessage(msg);
        });

      let accepted = 0;
      let idx = 0;
      setRemaining(queueToRun.length);

      while (mountedRef.current && idx < queueToRun.length && accepted < BATCH_LIMIT) {
        const cand = queueToRun[idx++];
        try {
          const payload = await invoke<ReplayPayload | null>("load_replay_payload", {
            sha256: cand.sha256,
            beatmapMd5: cand.beatmap_md5,
          });
          if (!payload) {
            await invoke("mark_replay_checked", {
              sha256: cand.sha256,
              fileSize: cand.file_size,
              beatmapMd5: cand.beatmap_md5,
              playedAt: cand.played_at,
              status: "missing_osu",
            });
          } else {
            const res = await askWorker({
              sha256: cand.sha256,
              beatmapMd5: cand.beatmap_md5,
              beatmapId: payload.beatmap_id,
              playedAt: cand.played_at,
              fileSize: cand.file_size,
              expectedUserId: q.player_user_id,
              osrB64: payload.osr_b64,
              osuText: payload.osu_text,
            });
            if (res.ok && res.diag) {
              await invoke("save_replay_diagnostic", { diag: res.diag });
              accepted++;
              if (mountedRef.current) {
                setAcceptedThisBatch(accepted);
                if (accepted % 5 === 0) setVersion((v) => v + 1);
              }
            } else {
              await invoke("mark_replay_checked", {
                sha256: cand.sha256,
                fileSize: cand.file_size,
                beatmapMd5: cand.beatmap_md5,
                playedAt: cand.played_at,
                status: res.status || "parse_error",
              });
            }
          }
        } catch {
          // Ignore single replay failure and continue queue
        }
        if (mountedRef.current) {
          setRemaining(Math.max(0, queueToRun.length - idx));
        }
        await sleep(THROTTLE_MS);
      }

      if (mountedRef.current) {
        const left = q.total_queued > idx;
        setHasMore(left);
        setRemaining(Math.max(0, q.total_queued - idx));
        setVersion((v) => v + 1);
      }
    } catch {
      // Keep UI quiet on background scan failure
    } finally {
      activeRef.current = false;
      if (mountedRef.current) setRunning(false);
    }
  }, []);

  useEffect(() => {
    mountedRef.current = true;
    const t = setTimeout(() => { void runBatch(false); }, 2500);
    return () => {
      mountedRef.current = false;
      clearTimeout(t);
      if (workerRef.current) {
        workerRef.current.terminate();
        workerRef.current = null;
      }
    };
  }, [runBatch]);

  useEffect(() => {
    if (liveSyncVersion > 0 && !activeRef.current) {
      void runBatch(false);
    }
  }, [liveSyncVersion, runBatch]);

  return {
    running,
    acceptedThisBatch,
    batchLimit: BATCH_LIMIT,
    remaining,
    hasMore,
    noUserId,
    noLazerDir,
    version,
    scanMore: () => { void runBatch(true); },
  };
}

function fmtMs(v: number): string {
  const s = v > 0 ? "+" : "";
  return `${s}${v.toFixed(1)} ms`;
}

function fmtDateShort(ts: number, lang: string): string {
  if (!ts || ts <= 0) return "-";
  return new Date(ts * 1000).toLocaleDateString(lang === "en" ? "en-US" : "pl-PL", {
    day: "2-digit",
    month: "2-digit",
  });
}

function formatModBadges(modsJson: string, ratePct: number): string {
  let parts: string[] = [];
  try {
    const arr = JSON.parse(modsJson);
    if (Array.isArray(arr)) {
      parts = arr.map((m) => String(typeof m === "string" ? m : m?.acronym || "").toUpperCase()).filter(Boolean);
    }
  } catch { /* ignore */ }
  const label = parts.filter((p) => p !== "4K").join("");
  if (ratePct !== 100) {
    const rx = `${(ratePct / 100).toFixed(2)}x`;
    return label ? `${label} ${rx}` : rx;
  }
  return label || "NM";
}

export const ReplayDiagnosticsPanel: React.FC<{
  lang: string;
  diagStatus?: ReplayDiagStatus;
}> = ({ lang, diagStatus }) => {
  const [days, setDays] = useState<number | null>(30);
  const [style, setStyle] = useState<"all" | "rc" | "ln">("all");
  const [summary, setSummary] = useState<ReplayDiagnosticsSummary | null>(null);
  const [loading, setLoading] = useState(true);

  const load = useCallback(async () => {
    try {
      const res = await invoke<ReplayDiagnosticsSummary>("get_replay_diagnostics_summary", {
        days,
        style,
      });
      setSummary(res);
    } catch {
      /* ignore */
    } finally {
      setLoading(false);
    }
  }, [days, style]);

  useEffect(() => {
    void load();
  }, [load, diagStatus?.version]);

  const en = lang === "en";
  const weakestColIdx = (() => {
    if (!summary || summary.col_plays_count === 0) return -1;
    let best = 0;
    for (let i = 1; i < 4; i++) {
      if (summary.col_avg_acc[i] < summary.col_avg_acc[best]) best = i;
    }
    return best;
  })();

  const offsetVerdict = (() => {
    if (!summary || summary.total_filtered === 0) return "";
    const m = summary.avg_offset_ms;
    if (m <= -3.5) return en ? "Slightly early" : "Lekko za wcze\u015bnie";
    if (m >= 3.5) return en ? "Slightly late" : "Lekko za p\u00f3\u017ano";
    return en ? "Well centered" : "Bardzo r\u00f3wno";
  })();

  const staminaColor = !summary || summary.total_filtered === 0
    ? "var(--text-muted)"
    : summary.stamina_delta_acc >= -0.6
      ? "#4ade80"
      : summary.stamina_delta_acc >= -1.8
        ? "#fbbf24"
        : "#f87171";

  return (
    <div className="warmup-bar" style={{ flexDirection: "column", flexWrap: "nowrap", alignItems: "stretch", gap: 12, padding: 16, height: "auto" }}>
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
        <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
          <Activity size={17} color="#818cf8" />
          <strong style={{ fontSize: 15 }}>
            {en ? "Replay diagnostics (osu!lazer)" : "Diagnoza z powt\u00f3rek (osu!lazer)"}
          </strong>
          {summary && summary.total_analyzed > 0 && (
            <span className="badge" style={{ background: "rgba(129,140,248,0.16)", color: "#a5b4fc", fontSize: 11 }}>
              {summary.total_filtered}/{summary.total_analyzed} {en ? "plays" : "gier"}
            </span>
          )}
        </div>

        <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
          {diagStatus?.running ? (
            <span style={{ fontSize: 11.5, color: "#a5b4fc", display: "flex", alignItems: "center", gap: 5 }}>
              <RefreshCw size={12} className="spin" />
              {en
                ? `Background: ${diagStatus.acceptedThisBatch}/${diagStatus.batchLimit} (left ~${diagStatus.remaining})`
                : `W tle: ${diagStatus.acceptedThisBatch}/${diagStatus.batchLimit} (w kolejce ~${diagStatus.remaining})`}
            </span>
          ) : diagStatus?.hasMore ? (
            <button type="button" className="btn-secondary" style={{ padding: "4px 9px", fontSize: 11.5 }} onClick={diagStatus.scanMore}>
              {en ? `Scan older (${diagStatus.remaining})` : `Skanuj starsze (${diagStatus.remaining})`}
            </button>
          ) : summary && summary.total_analyzed > 0 ? (
            <span style={{ fontSize: 11.5, color: "#4ade80", display: "flex", alignItems: "center", gap: 4 }}>
              <CheckCircle2 size={12} />
              {en ? "Saved in SQLite" : "Zapisane w SQLite"}
            </span>
          ) : null}
        </div>
      </div>

      {/* Filters */}
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
        <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
          {([
            [30, en ? "30 days" : "30 dni"],
            [90, en ? "90 days" : "90 dni"],
            [null, en ? "All" : "Wszystkie"],
          ] as Array<[number | null, string]>).map(([val, label]) => (
            <button
              key={String(val)}
              type="button"
              className={days === val ? "btn-primary" : "btn-secondary"}
              style={{ padding: "4px 10px", fontSize: 11.5 }}
              onClick={() => setDays(val)}
            >
              {label}
            </button>
          ))}
        </div>
        <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
          {([
            ["all", en ? "All styles" : "RC + LN"],
            ["rc", "RC"],
            ["ln", "LN (\u226525%)"],
          ] as Array<["all" | "rc" | "ln", string]>).map(([val, label]) => (
            <button
              key={val}
              type="button"
              className={style === val ? "btn-primary" : "btn-secondary"}
              style={{ padding: "4px 10px", fontSize: 11.5 }}
              onClick={() => setStyle(val)}
            >
              {label}
            </button>
          ))}
        </div>
      </div>

      {diagStatus?.noLazerDir ? (
        <div style={{ padding: 14, borderRadius: 10, background: "rgba(251,191,36,0.1)", fontSize: 12.5, color: "#fde68a" }}>
          {en ? "osu!lazer folder not found. Set it in Settings." : "Nie wykryto folderu osu!lazer. Ustaw \u015bcie\u017ck\u0119 w Ustawieniach."}
        </div>
      ) : diagStatus?.noUserId ? (
        <div style={{ padding: 14, borderRadius: 10, background: "rgba(251,191,36,0.1)", fontSize: 12.5, color: "#fde68a" }}>
          {en ? "Connect your osu! account first so replays are filtered by your user_id." : "Najpierw po\u0142\u0105cz konto osu!, aby odfiltrowa\u0107 powt\u00f3rki po Twoim user_id."}
        </div>
      ) : loading || !summary ? (
        <div style={{ padding: 18, textAlign: "center", color: "var(--text-muted)", fontSize: 13 }}>
          {en ? "Loading replay diagnostics..." : "\u0141adowanie diagnozy powt\u00f3rek..."}
        </div>
      ) : summary.total_filtered === 0 ? (
        <div style={{ padding: 18, textAlign: "center", color: "var(--text-muted)", fontSize: 13 }}>
          {diagStatus?.running
            ? (en ? "Analyzing newest completed osu!lazer replays in the background..." : "Analizuj\u0119 najnowsze uko\u0144czone powt\u00f3rki osu!lazer w tle...")
            : (en ? "No completed replays for this filter yet." : "Brak uko\u0144czonych powt\u00f3rek dla tego filtra.")}
        </div>
      ) : (
        <>
          {/* 4 diagnostic cards */}
          <div style={{ display: "flex", flexWrap: "wrap", alignItems: "stretch", gap: 10, width: "100%", height: "auto" }}>
            {/* 1. Timing */}
            <div style={{ flex: "1 1 200px", minWidth: 195, height: "auto", minHeight: 0, boxSizing: "border-box", padding: 12, borderRadius: 10, background: "rgba(255,255,255,0.04)", border: "1px solid rgba(255,255,255,0.07)" }}>
              <div style={{ fontSize: 11.5, color: "var(--text-muted)", marginBottom: 4 }}>
                {en ? "Timing (real ms)" : "Offset (real ms)"}
              </div>
              <div style={{ fontSize: 20, fontWeight: 700, color: Math.abs(summary.avg_offset_ms) >= 3.5 ? "#fbbf24" : "#4ade80" }}>
                {fmtMs(summary.avg_offset_ms)}
              </div>
              <div style={{ fontSize: 11.5, color: "var(--text-muted)", marginTop: 4 }}>
                {offsetVerdict}{DOT}med {fmtMs(summary.median_offset_ms)}{DOT}std {summary.avg_std_ms.toFixed(1)} ms
              </div>
              <div style={{ fontSize: 10.5, color: "var(--text-dim)", marginTop: 3 }}>
                {en ? "- early / + late" : "- za wcze\u015bnie / + za p\u00f3\u017ano"}
              </div>
            </div>

            {/* 2. Columns 1-4 */}
            <div style={{ flex: "1 1 200px", minWidth: 195, height: "auto", minHeight: 0, boxSizing: "border-box", padding: 12, borderRadius: 10, background: "rgba(255,255,255,0.04)", border: "1px solid rgba(255,255,255,0.07)" }}>
              <div style={{ display: "flex", justifyContent: "space-between", fontSize: 11.5, color: "var(--text-muted)", marginBottom: 6 }}>
                <span>{en ? "Columns 1-4" : "Kolumny 1-4"}</span>
                <span>{summary.col_plays_count} {en ? "plays" : "gier"}{summary.mr_plays_included > 0 ? ` (MR:${summary.mr_plays_included})` : ""}</span>
              </div>
              {summary.col_plays_count === 0 ? (
                <div style={{ fontSize: 12, color: "var(--text-dim)" }}>
                  {en ? "All filtered plays used RD." : "Wszystkie gry w filtrze mia\u0142y mod RD."}
                </div>
              ) : (
                <div style={{ display: "grid", gridTemplateColumns: "repeat(4, 1fr)", gap: 6, textAlign: "center" }}>
                  {[0, 1, 2, 3].map((c) => {
                    const isWeak = c === weakestColIdx;
                    return (
                      <div
                        key={c}
                        style={{
                          padding: "5px 3px",
                          borderRadius: 7,
                          background: isWeak ? "rgba(248,113,113,0.14)" : "rgba(255,255,255,0.04)",
                          border: isWeak ? "1px solid rgba(248,113,113,0.4)" : "1px solid transparent",
                        }}
                      >
                        <div style={{ fontSize: 10.5, fontWeight: 700, color: isWeak ? "#fca5a5" : "var(--text-muted)" }}>K{c + 1}</div>
                        <div style={{ fontSize: 12.5, fontWeight: 700, color: isWeak ? "#f87171" : "#fff" }}>{summary.col_avg_acc[c].toFixed(1)}%</div>
                        <div style={{ fontSize: 10, color: "var(--text-dim)" }}>{summary.col_total_miss[c]} m</div>
                      </div>
                    );
                  })}
                </div>
              )}
              <div style={{ fontSize: 10, color: "var(--text-dim)", marginTop: 4 }}>
                {en ? "RD excluded; MR mapped to physical fingers" : "RD pomini\u0119te; MR przypisane do fizycznych palc\u00f3w"}
              </div>
            </div>

            {/* 3. Stamina */}
            <div style={{ flex: "1 1 200px", minWidth: 195, height: "auto", minHeight: 0, boxSizing: "border-box", padding: 12, borderRadius: 10, background: "rgba(255,255,255,0.04)", border: "1px solid rgba(255,255,255,0.07)" }}>
              <div style={{ fontSize: 11.5, color: "var(--text-muted)", marginBottom: 4 }}>
                {en ? "Stamina (1st vs 2nd half)" : "Stamina (1. vs 2. po\u0142owa)"}
              </div>
              <div style={{ fontSize: 20, fontWeight: 700, color: staminaColor }}>
                {summary.stamina_delta_acc >= 0 ? "+" : ""}{summary.stamina_delta_acc.toFixed(2)}%
              </div>
              <div style={{ fontSize: 11.5, color: "var(--text-muted)", marginTop: 4 }}>
                {summary.avg_first_half_acc.toFixed(2)}% ({summary.total_first_half_miss}m) {"\u2192"} {summary.avg_second_half_acc.toFixed(2)}% ({summary.total_second_half_miss}m)
              </div>
              <div style={{ fontSize: 10.5, color: "var(--text-dim)", marginTop: 3 }}>
                {summary.stamina_delta_acc < -1.5
                  ? (en ? "Noticeable drop in the 2nd half" : "Wyra\u017any spadek w 2. po\u0142owie")
                  : (en ? "Steady endurance across maps" : "Stabilna wytrzyma\u0142o\u015b\u0107 na mapach")}
              </div>
            </div>

            {/* 4. Mashing + LN head vs release */}
            <div style={{ flex: "1 1 200px", minWidth: 195, height: "auto", minHeight: 0, boxSizing: "border-box", padding: 12, borderRadius: 10, background: "rgba(255,255,255,0.04)", border: "1px solid rgba(255,255,255,0.07)" }}>
              <div style={{ fontSize: 11.5, color: "var(--text-muted)", marginBottom: 4 }}>
                {en ? "Mashing & LN (head vs release)" : "Mashing i LN (head vs release)"}
              </div>
              <div style={{ display: "flex", alignItems: "baseline", gap: 6 }}>
                <span style={{ fontSize: 18, fontWeight: 700, color: summary.avg_unmatched_pct >= 2.0 ? "#f87171" : "#4ade80" }}>
                  {summary.avg_unmatched_pct.toFixed(2)}%
                </span>
                <span style={{ fontSize: 11, color: "var(--text-muted)" }}>
                  {en ? "unmatched taps" : "niesparowanych klik\u00f3w"}
                </span>
              </div>
              <div style={{ fontSize: 11, color: "var(--text-muted)", marginTop: 4 }}>
                {summary.ln_plays_count > 0 ? (
                  <>
                    LN ({summary.ln_plays_count}): head <strong>{fmtMs(summary.ln_head_avg_ms)}</strong> ({summary.ln_head_miss}m){DOT}rel <strong>{fmtMs(summary.ln_tail_avg_ms)}</strong> ({summary.ln_tail_bad} bad)
                  </>
                ) : (
                  <span style={{ color: "var(--text-dim)" }}>
                    {en ? "LN head/release needs maps with \u226530 holds" : "LN head/release wymaga map z \u226530 hold\u00f3w"}
                  </span>
                )}
              </div>
              <div style={{ fontSize: 10, color: "var(--text-dim)", marginTop: 3 }}>
                {en ? "1-to-1 near notes (breaks, intro & fast jacks excluded)" : "Dopasowanie 1:1 przy nutach (bez przerw, intro i jack\u00f3w)"}
              </div>
            </div>
          </div>

          {/* Skipped summary footer */}
          <div style={{ fontSize: 10.5, color: "var(--text-dim)", display: "flex", flexWrap: "wrap", gap: 8 }}>
            <span>
              {en ? "Ignored:" : "Odsiane:"} {summary.skipped_retry} retry{DOT}{summary.skipped_other_user} {en ? "other user" : "cudze"}{DOT}{summary.skipped_non_4k} non-4K{DOT}{summary.skipped_blocked_mod} AT/CN/RX{DOT}{summary.skipped_mismatch} mismatch
              {summary.pending_missing_osu > 0 ? `${DOT}${summary.pending_missing_osu} ${en ? "missing .osu (rechecked later)" : "brak .osu (sprawdzi p\u00f3\u017aniej)"}` : ""}
            </span>
          </div>

          {/* Recent analyzed plays */}
          <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
            <strong style={{ fontSize: 12.5, color: "var(--text-muted)" }}>
              {en ? "Recent diagnosed plays (acc from .osr header)" : "Ostatnie zdiagnozowane gry (acc z nag\u0142\u00f3wka gry)"}
            </strong>
            {summary.recent_plays.slice(0, 12).map((p) => {
              const delta = p.second_half_acc - p.first_half_acc;
              let weakLabel = p.has_rd ? "RD" : "-";
              if (!p.has_rd && p.col_acc.length === 4) {
                let wi = 0;
                for (let i = 1; i < 4; i++) if (p.col_acc[i] < p.col_acc[wi]) wi = i;
                weakLabel = `K${wi + 1} ${p.col_acc[wi].toFixed(1)}%`;
              }
              return (
                <div
                  key={p.sha256}
                  style={{
                    display: "flex",
                    alignItems: "center",
                    justifyContent: "space-between",
                    gap: 8,
                    flexWrap: "wrap",
                    padding: "7px 10px",
                    borderRadius: 8,
                    background: "rgba(255,255,255,0.03)",
                    border: "1px solid rgba(255,255,255,0.06)",
                    fontSize: 12,
                  }}
                >
                  <div style={{ minWidth: 180, flex: 1, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>
                    <span style={{ color: "var(--text-dim)", marginRight: 6 }}>{fmtDateShort(p.played_at, lang)}</span>
                    <strong>{p.title}</strong>
                    <span style={{ color: "var(--text-muted)" }}> [{p.version}]</span>
                  </div>
                  <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap", fontSize: 11.5 }}>
                    <span className="badge" style={{ background: "rgba(255,255,255,0.08)", color: "#e5e7eb" }}>
                      {formatModBadges(p.mods_json, p.rate_pct)}
                    </span>
                    <strong>{p.acc_hdr.toFixed(2)}%</strong>
                    <span style={{ color: Math.abs(p.avg_offset_ms) >= 4 ? "#fbbf24" : "var(--text-muted)" }}>{fmtMs(p.avg_offset_ms)}</span>
                    <span style={{ color: p.has_rd ? "var(--text-dim)" : "#fca5a5" }}>{weakLabel}</span>
                    <span style={{ color: delta < -1.5 ? "#f87171" : "var(--text-muted)" }}>
                      {delta >= 0 ? "+" : ""}{delta.toFixed(1)}%
                    </span>
                    {p.ln_has_separate && p.ln_head_avg_ms != null && p.ln_tail_avg_ms != null && (
                      <span style={{ color: "#a5b4fc" }}>
                        LN {fmtMs(p.ln_head_avg_ms)}/{fmtMs(p.ln_tail_avg_ms)}
                      </span>
                    )}
                    {p.unmatched_tap_pct >= 2.0 && (
                      <span style={{ color: "#f87171", display: "flex", alignItems: "center", gap: 2 }}>
                        <AlertTriangle size={11} />{p.unmatched_tap_pct.toFixed(1)}%
                      </span>
                    )}
                  </div>
                </div>
              );
            })}
          </div>
        </>
      )}
    </div>
  );
};