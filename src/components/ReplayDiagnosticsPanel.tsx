import React, { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Activity, CheckCircle2, RefreshCw } from "lucide-react";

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
  pause_count: number;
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
  excluded_low_acc: number;
  excluded_paused: number;
  ln_rel_minus_head_ms: number;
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
  pause_count: number;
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
        setRemaining(q.total_queued);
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
        } catch { /* continue queue */ }
        if (mountedRef.current) {
          setRemaining(Math.max(0, queueToRun.length - idx));
        }
        await sleep(THROTTLE_MS);
      }

      if (mountedRef.current) {
        const backlogLeft = Math.max(0, q.total_queued - idx);
        setHasMore(backlogLeft > 0);
        setRemaining(backlogLeft);
        setVersion((v) => v + 1);
      }
    } catch {
      /* keep quiet */
    } finally {
      activeRef.current = false;
      if (mountedRef.current) setRunning(false);
    }
  }, []);

  useEffect(() => {
    mountedRef.current = true;
    const t = setTimeout(() => { if (!document.hidden) void runBatch(false); }, 2500);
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

function fmtSignedMs(v: number): string {
  const s = v > 0 ? "+" : "";
  return `${s}${v.toFixed(1)} ms`;
}

function fmtEarlyLate(v: number, en: boolean): string {
  if (Math.abs(v) < 2.0) return en ? "right on time" : "r\u00f3wno w punkt";
  const abs = Math.abs(v).toFixed(1);
  if (v < 0) return en ? `${abs} ms early` : `${abs} ms za wcze\u015bnie`;
  return en ? `${abs} ms late` : `${abs} ms za p\u00f3\u017ano`;
}

function fmtShortTiming(v: number, en: boolean): string {
  if (Math.abs(v) < 2.0) return en ? "on time" : "r\u00f3wno";
  const s = v > 0 ? "+" : "";
  return `${s}${v.toFixed(1)} ${v < 0 ? (en ? "early" : "wcz.") : (en ? "late" : "p\u00f3\u017a.")}`;
}

function fmtDateShort(ts: number, lang: string): string {
  if (!ts || ts <= 0) return "-";
  return new Date(ts * 1000).toLocaleDateString(lang === "en" ? "en-US" : "pl-PL", {
    day: "2-digit",
    month: "2-digit",
  });
}

function formatModBadgeIfNonDefault(modsJson: string, ratePct: number): string | null {
  let parts: string[] = [];
  try {
    const arr = JSON.parse(modsJson);
    if (Array.isArray(arr)) {
      parts = arr
        .map((m) => String(typeof m === "string" ? m : m?.acronym || "").toUpperCase())
        .filter((p) => p && p !== "4K");
    }
  } catch { /* ignore */ }
  const modsStr = parts.join("");
  if (ratePct !== 100) {
    const rx = `${(ratePct / 100).toFixed(2)}x`;
    return modsStr ? `${modsStr} ${rx}` : rx;
  }
  return modsStr || null;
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
      const res = await invoke<ReplayDiagnosticsSummary>("get_replay_diagnostics_summary", { days, style });
      setSummary(res);
    } catch { /* ignore */ }
    finally { setLoading(false); }
  }, [days, style]);

  useEffect(() => { void load(); }, [load, diagStatus?.version]);

  const en = lang === "en";
  const keyNames = en
    ? ["left out", "left mid", "right mid", "right out"]
    : ["lewy zewn.", "lewy \u015brod.", "prawy \u015brod.", "prawy zewn."];

  const weakestColIdx = (() => {
    if (!summary || summary.col_plays_count === 0) return -1;
    let idx = 0;
    for (let i = 1; i < 4; i++) if (summary.col_avg_acc[i] < summary.col_avg_acc[idx]) idx = i;
    return idx;
  })();

  const mostMissIdx = (() => {
    if (!summary || summary.col_plays_count === 0) return -1;
    let idx = 0;
    for (let i = 1; i < 4; i++) if (summary.col_total_miss[i] > summary.col_total_miss[idx]) idx = i;
    return idx;
  })();

  const timingTitle = !summary || summary.total_filtered === 0
    ? ""
    : Math.abs(summary.avg_offset_ms) < 3.5
      ? (en ? "Right on beat" : "R\u00f3wno w punkt")
      : summary.avg_offset_ms < 0
        ? (en ? "Slightly early" : "Lekko za wcze\u015bnie")
        : (en ? "Slightly late" : "Lekko za p\u00f3\u017ano");

  const spreadLabel = !summary
    ? ""
    : summary.avg_std_ms <= 22
      ? (en ? "very steady" : "bardzo r\u00f3wne")
      : summary.avg_std_ms <= 30
        ? (en ? "good consistency" : "dobra r\u00f3wno\u015b\u0107")
        : (en ? "quite spread out" : "du\u017cy rozrzut");

  const staminaState = !summary || summary.total_filtered === 0
    ? { color: "var(--text-muted)", label: "" }
    : summary.stamina_delta_acc > -0.9
      ? { color: "#4ade80", label: en ? "Holding steady to the end" : "Trzymasz poziom do ko\u0144ca" }
      : summary.stamina_delta_acc > -1.8
        ? { color: "#fbbf24", label: en ? "Slight fade in 2nd half" : "Lekki spadek w 2. po\u0142owie" }
        : { color: "#f87171", label: en ? "Big fade near the end" : "Du\u017cy spadek pod koniec" };

  const mashState = !summary
    ? { color: "#4ade80", label: "" }
    : summary.avg_unmatched_pct < 1.0
      ? { color: "#4ade80", label: en ? "Very clean" : "Bez chaosu" }
      : summary.avg_unmatched_pct < 2.0
        ? { color: "#fbbf24", label: en ? "Some extra taps" : "Troch\u0119 zb\u0119dnych klik\u00f3w" }
        : { color: "#f87171", label: en ? "Too much mashing" : "Za du\u017co mashingu" };

  const plainSummary = (() => {
    if (!summary || summary.total_filtered === 0) return "";
    const parts: string[] = [];
    if (Math.abs(summary.avg_offset_ms) < 3.5 && summary.avg_unmatched_pct < 1.0) {
      parts.push(en ? "Timing is centered and clean." : "Trafiasz r\u00f3wno i bez chaosu.");
    } else if (Math.abs(summary.avg_offset_ms) >= 3.5) {
      parts.push(en ? `You hit ${fmtEarlyLate(summary.avg_offset_ms, true)}.` : `Klikasz ${fmtEarlyLate(summary.avg_offset_ms, false)}.`);
    }
    if (summary.stamina_delta_acc <= -0.9) {
      parts.push(en
        ? `You lose ${Math.abs(summary.stamina_delta_acc).toFixed(1)}% in the 2nd half of maps.`
        : `Najwi\u0119cej tracisz w ko\u0144c\u00f3wkach map (${summary.stamina_delta_acc.toFixed(1)}%).`);
    }
    if (weakestColIdx >= 0) {
      parts.push(en
        ? `Key ${weakestColIdx + 1} (${keyNames[weakestColIdx]}) has the lowest accuracy` + (mostMissIdx !== weakestColIdx ? `, key ${mostMissIdx + 1} misses the most.` : ".")
        : `Klawisz ${weakestColIdx + 1} (${keyNames[weakestColIdx]}) ma najs\u0142absz\u0105 celno\u015b\u0107` + (mostMissIdx !== weakestColIdx ? `, a ${mostMissIdx + 1} robi najwi\u0119cej miss\u00f3w.` : "."));
    }
    if (summary.ln_plays_count >= 5) {
      const gap = summary.ln_rel_minus_head_ms;
      if (summary.ln_tail_avg_ms <= -5.0 && gap <= -4.0) {
        parts.push(en
          ? `On long notes, you release ${Math.abs(gap).toFixed(1)} ms earlier than you press.`
          : `D\u0142ugie nuty puszczasz o ${Math.abs(gap).toFixed(1)} ms wcze\u015bniej ni\u017c wciskasz.`);
      } else if (summary.ln_head_avg_ms <= -4.0 && summary.ln_tail_avg_ms <= -4.0) {
        parts.push(en
          ? "On long notes, you rush both pressing and releasing slightly."
          : "Na d\u0142ugich nutach lekko spieszysz i wci\u015bni\u0119cie, i puszczenie.");
      } else if (summary.ln_head_avg_ms >= 4.0 && summary.ln_tail_avg_ms >= 4.0) {
        parts.push(en
          ? "On long notes, you hit both pressing and releasing slightly late."
          : "Na d\u0142ugich nutach lekko sp\u00f3\u017aniasz i wci\u015bni\u0119cie, i puszczenie.");
      }
    }    return parts.join(" ");
  })();

  const skippedItems = !summary ? [] : [
    summary.skipped_other_user > 0 ? `${summary.skipped_other_user} ${en ? "other players" : "cudze"}` : "",
    summary.pending_missing_osu > 0 ? `${summary.pending_missing_osu} ${en ? "waiting for map file" : "czeka na pobranie mapy"}` : "",
    summary.skipped_retry > 0 ? `${summary.skipped_retry} ${en ? "unfinished" : "niedoko\u0144czonych"}` : "",
    summary.skipped_non_4k > 0 ? `${summary.skipped_non_4k} ${en ? "not 4K" : "nie-4K"}` : "",
    summary.excluded_low_acc > 0 ? `${summary.excluded_low_acc} ${en ? "<90% left out of avg" : "pr\u00f3b <90% poza \u015br."}` : "",
    summary.excluded_paused > 0 ? `${summary.excluded_paused} ${en ? "paused left out of stamina" : "z pauz\u0105 poza stamin\u0105"}` : "",
  ].filter(Boolean);

  return (
    <div className="warmup-bar" style={{ flexDirection: "column", flexWrap: "nowrap", alignItems: "stretch", gap: 12, padding: 16, height: "auto" }}>
      <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
        <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
          <Activity size={17} color="#818cf8" />
          <strong style={{ fontSize: 15 }}>
            {en ? "What your replays say (osu!lazer)" : "Co m\u00f3wi\u0105 Twoje powt\u00f3rki (osu!lazer)"}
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
                ? `Checking in background: ${diagStatus.acceptedThisBatch}/${diagStatus.batchLimit}`
                : `Sprawdzam w tle: ${diagStatus.acceptedThisBatch}/${diagStatus.batchLimit}`}
            </span>
          ) : diagStatus?.hasMore && diagStatus.remaining > 0 ? (
            <button type="button" className="btn-secondary" style={{ padding: "4px 9px", fontSize: 11.5 }} onClick={diagStatus.scanMore}>
              {en ? `Check older (${diagStatus.remaining})` : `Sprawd\u017a starsze (${diagStatus.remaining})`}
            </button>
          ) : summary && summary.total_analyzed > 0 ? (
            <span style={{ fontSize: 11.5, color: "#4ade80", display: "flex", alignItems: "center", gap: 4 }}>
              <CheckCircle2 size={12} />
              {en ? "Ready" : "Gotowe"}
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
            <button key={String(val)} type="button" className={days === val ? "btn-primary" : "btn-secondary"} style={{ padding: "4px 10px", fontSize: 11.5 }} onClick={() => setDays(val)}>
              {label}
            </button>
          ))}
        </div>
        <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
          {([
            ["all", en ? "All maps" : "Wszystkie"],
            ["rc", en ? "Normal (RC)" : "Zwyk\u0142e (RC)"],
            ["ln", en ? "Long notes (LN)" : "D\u0142ugie (LN)"],
          ] as Array<["all" | "rc" | "ln", string]>).map(([val, label]) => (
            <button key={val} type="button" className={style === val ? "btn-primary" : "btn-secondary"} style={{ padding: "4px 10px", fontSize: 11.5 }} onClick={() => setStyle(val)}>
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
          {en ? "Connect your osu! account first." : "Najpierw po\u0142\u0105cz konto osu!, \u017ceby apka bra\u0142a tylko Twoje powt\u00f3rki."}
        </div>
      ) : loading || !summary ? (
        <div style={{ padding: 18, textAlign: "center", color: "var(--text-muted)", fontSize: 13 }}>
          {en ? "Loading..." : "\u0141adowanie..."}
        </div>
      ) : summary.total_filtered === 0 ? (
        <div style={{ padding: 18, textAlign: "center", color: "var(--text-muted)", fontSize: 13 }}>
          {diagStatus?.running
            ? (en ? "Reading your newest osu!lazer replays..." : "Czytam Twoje najnowsze powt\u00f3rki z osu!lazer...")
            : (en ? "No completed plays for this filter yet." : "Brak uko\u0144czonych gier dla tego filtra.")}
        </div>
      ) : (
        <>
          {/* One-sentence plain-language summary */}
          {plainSummary && (
            <div style={{ padding: "10px 13px", borderRadius: 10, background: "rgba(129,140,248,0.10)", border: "1px solid rgba(129,140,248,0.28)", fontSize: 12.5, color: "#e0e7ff", lineHeight: 1.45 }}>
              <strong>{en ? "In short: " : "W skr\u00f3cie: "}</strong>
              {plainSummary}
            </div>
          )}

          {/* 4 plain-Polish cards */}
          <div style={{ display: "flex", flexWrap: "wrap", alignItems: "stretch", gap: 10, width: "100%", height: "auto" }}>
            {/* 1. Timing */}
            <div style={{ flex: "1 1 200px", minWidth: 195, height: "auto", minHeight: 0, boxSizing: "border-box", padding: 12, borderRadius: 10, background: "rgba(255,255,255,0.04)", border: "1px solid rgba(255,255,255,0.07)" }}>
              <div style={{ fontSize: 11.5, color: "var(--text-muted)", marginBottom: 4 }}>
                {en ? "When do you hit?" : "Kiedy trafiasz?"}
              </div>
              <div style={{ fontSize: 18, fontWeight: 700, color: Math.abs(summary.avg_offset_ms) >= 3.5 ? "#fbbf24" : "#4ade80" }}>
                {timingTitle}
              </div>
              <div style={{ fontSize: 11.5, color: "#e5e7eb", marginTop: 4 }}>
                {en ? `Average: ${fmtSignedMs(summary.avg_offset_ms)}` : `\u015arednio: ${fmtSignedMs(summary.avg_offset_ms)}`}
              </div>
              <div style={{ fontSize: 11, color: "var(--text-muted)", marginTop: 2 }} title={en ? "Smaller spread means more consistent timing" : "Mniejszy rozrzut = bardziej powtarzalne trafienia"}>
                {en ? `Consistency: ${spreadLabel} (\u00b1${summary.avg_std_ms.toFixed(0)} ms)` : `R\u00f3wno\u015b\u0107: ${spreadLabel} (\u00b1${summary.avg_std_ms.toFixed(0)} ms)`}
              </div>
            </div>

            {/* 2. Keys 1-4 */}
            <div style={{ flex: "1 1 230px", minWidth: 220, height: "auto", minHeight: 0, boxSizing: "border-box", padding: 12, borderRadius: 10, background: "rgba(255,255,255,0.04)", border: "1px solid rgba(255,255,255,0.07)" }}>
              <div style={{ fontSize: 11.5, color: "var(--text-muted)", marginBottom: 6 }}>
                {en ? "Which key lags behind?" : "Kt\u00f3ry klawisz odstaje?"}
              </div>
              {summary.col_plays_count === 0 ? (
                <div style={{ fontSize: 12, color: "var(--text-dim)" }}>
                  {en ? "Skipped (Random mod was used)." : "Pomini\u0119te (u\u017cyto losowania kolejno\u015bci)."}
                </div>
              ) : (
                <>
                  <div style={{ display: "grid", gridTemplateColumns: "repeat(4, 1fr)", gap: 5, textAlign: "center" }}>
                    {[0, 1, 2, 3].map((c) => {
                      const isWeak = c === weakestColIdx;
                      const isMiss = c === mostMissIdx && mostMissIdx !== weakestColIdx;
                      return (
                        <div
                          key={c}
                          title={`${en ? "Key" : "Klawisz"} ${c + 1} (${keyNames[c]}): ${summary.col_avg_acc[c].toFixed(2)}%${DOT}${summary.col_total_miss[c]} miss`}
                          style={{
                            padding: "5px 2px",
                            borderRadius: 7,
                            background: isWeak ? "rgba(248,113,113,0.14)" : isMiss ? "rgba(251,191,36,0.10)" : "rgba(255,255,255,0.04)",
                            border: isWeak ? "1px solid rgba(248,113,113,0.4)" : isMiss ? "1px solid rgba(251,191,36,0.3)" : "1px solid transparent",
                          }}
                        >
                          <div style={{ fontSize: 10.5, fontWeight: 700, color: isWeak ? "#fca5a5" : "var(--text-muted)" }}>{c + 1}</div>
                          <div style={{ fontSize: 12, fontWeight: 700, color: isWeak ? "#f87171" : "#fff" }}>{summary.col_avg_acc[c].toFixed(1)}%</div>
                          <div style={{ fontSize: 9.5, color: "var(--text-dim)" }}>{summary.col_total_miss[c]} miss</div>
                        </div>
                      );
                    })}
                  </div>
                  <div style={{ fontSize: 10, color: "var(--text-dim)", marginTop: 5 }}>
                    {en
                      ? "1=left out, 4=right out · red=lowest acc"
                      : "1=lewy zewn., 4=prawy zewn. \u00b7 czerwony=najs\u0142absza celno\u015b\u0107"}
                  </div>
                </>
              )}
            </div>

            {/* 3. Stamina */}
            <div style={{ flex: "1 1 200px", minWidth: 195, height: "auto", minHeight: 0, boxSizing: "border-box", padding: 12, borderRadius: 10, background: "rgba(255,255,255,0.04)", border: "1px solid rgba(255,255,255,0.07)" }}>
              <div style={{ fontSize: 11.5, color: "var(--text-muted)", marginBottom: 4 }}>
                {en ? "Do you fade at the end?" : "Czy s\u0142abniesz pod koniec?"}
              </div>
              <div style={{ fontSize: 18, fontWeight: 700, color: staminaState.color }}>
                {summary.stamina_delta_acc >= 0 ? "+" : ""}{summary.stamina_delta_acc.toFixed(2)}%
              </div>
              <div style={{ fontSize: 11.5, color: "#e5e7eb", marginTop: 4 }}>
                {en ? "Median diff" : "Mediana"} {"\u00b7"} {summary.avg_first_half_acc.toFixed(1)}% {"\u2192"} {summary.avg_second_half_acc.toFixed(1)}%
              </div>
              <div style={{ fontSize: 11, color: "var(--text-muted)", marginTop: 2 }}>
                {staminaState.label} ({summary.total_first_half_miss} {"\u2192"} {summary.total_second_half_miss} miss)
              </div>
            </div>

            {/* 4. LN & extra taps */}
            <div style={{ flex: "1 1 215px", minWidth: 205, height: "auto", minHeight: 0, boxSizing: "border-box", padding: 12, borderRadius: 10, background: "rgba(255,255,255,0.04)", border: "1px solid rgba(255,255,255,0.07)" }}>
              <div style={{ fontSize: 11.5, color: "var(--text-muted)", marginBottom: 4 }}>
                {en ? "Long notes (LN) & button mash" : "D\u0142ugie nuty (LN) i chaos"}
              </div>
              <div style={{ fontSize: 14, fontWeight: 700, color: mashState.color }}>
                {mashState.label} <span style={{ fontSize: 11.5, fontWeight: 500, color: "var(--text-muted)" }}>({summary.avg_unmatched_pct.toFixed(1)}%)</span>
              </div>
              {summary.ln_plays_count > 0 ? (
                <div style={{ fontSize: 11, color: "#e5e7eb", marginTop: 5, lineHeight: 1.45 }}>
                  <div>{en ? "Pressing LN:" : "Wci\u015bni\u0119cie:"} <strong>{fmtEarlyLate(summary.ln_head_avg_ms, en)}</strong></div>
                  <div>{en ? "Releasing LN:" : "Puszczenie:"} <strong>{fmtEarlyLate(summary.ln_tail_avg_ms, en)}</strong>{Math.abs(summary.ln_rel_minus_head_ms) < 4.0 && summary.ln_head_avg_ms <= -4.0 && summary.ln_tail_avg_ms <= -4.0 ? <span style={{ color: "var(--text-dim)" }}> ({en ? "same pace as press" : "podobnie jak wci\u015b."})</span> : null}</div>
                </div>
              ) : (
                <div style={{ fontSize: 11, color: "var(--text-dim)", marginTop: 5 }}>
                  {en ? "Not enough long-note maps yet." : "Za ma\u0142o map z d\u0142ugimi nutami."}
                </div>
              )}
            </div>
          </div>

          {/* Simple footer */}
          {skippedItems.length > 0 && (
            <div style={{ fontSize: 10.5, color: "var(--text-dim)" }}>
              {en ? "Skipped automatically: " : "Pomini\u0119to automatycznie: "}
              {skippedItems.join(DOT)}
            </div>
          )}

          {/* Recent plays with clear Polish labels */}
          <div style={{ display: "flex", flexDirection: "column", gap: 6 }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 6 }}>
              <strong style={{ fontSize: 12.5, color: "var(--text-muted)" }}>
                {en ? "Your recent games" : "Ostatnie przeanalizowane gry"}
              </strong>
              <span style={{ fontSize: 10.5, color: "var(--text-dim)" }}>
                {en
                  ? "wcz.=early · p\u00f3\u017a.=late · end=2nd half drop · LN=press/release ms"
                  : "wcz.=za wcze\u015bnie \u00b7 p\u00f3\u017a.=za p\u00f3\u017ano \u00b7 koniec=spadek w 2. po\u0142. \u00b7 LN=wci\u015b./puszcz. (ms)"}
              </span>
            </div>
            {summary.recent_plays.slice(0, 12).map((p) => {
              const delta = p.second_half_acc - p.first_half_acc;
              const modBadge = formatModBadgeIfNonDefault(p.mods_json, p.rate_pct);
              let weakLabel = p.has_rd ? (en ? "random" : "losowe") : "-";
              if (!p.has_rd && p.col_acc.length === 4) {
                let wi = 0;
                for (let i = 1; i < 4; i++) if (p.col_acc[i] < p.col_acc[wi]) wi = i;
                weakLabel = `${en ? "weak" : "s\u0142abszy"}: ${wi + 1}`;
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
                  <div style={{ display: "flex", alignItems: "center", gap: 9, flexWrap: "wrap", fontSize: 11.5 }}>
                    {modBadge && (
                      <span className="badge" style={{ background: "rgba(129,140,248,0.16)", color: "#c7d2fe" }}>
                        {modBadge}
                      </span>
                    )}
                    <strong title={en ? "Accuracy from osu!lazer" : "Celno\u015b\u0107 z osu!lazer"}>{p.acc_hdr.toFixed(2)}%</strong>{p.acc_hdr < 90.0 && <span title={en ? "Excluded from habit averages (<90%)" : "Pomini\u0119ta w \u015brednich (<90%)"} style={{ fontSize: 10, padding: "1px 5px", borderRadius: 5, background: "rgba(255,255,255,0.06)", color: "var(--text-dim)" }}>{en ? "excl." : "poza \u015br."}</span>}{p.pause_count > 0 && <span title={en ? "Paused during play — excluded from stamina stats" : "Pauza w trakcie gry \u2014 wy\u0142\u0105czona ze staminy"} style={{ fontSize: 10, padding: "1px 5px", borderRadius: 5, background: "rgba(251,191,36,0.14)", color: "#fde68a" }}>{p.pause_count > 1 ? `${en ? "pause" : "pauza"} \u00d7${p.pause_count}` : (en ? "pause" : "pauza")}</span>}
                    <span
                      title={en ? "Average timing (- early / + late)" : "\u015aredni timing (- za wcze\u015bnie / + za p\u00f3\u017ano)"}
                      style={{ color: Math.abs(p.avg_offset_ms) >= 4 ? "#fbbf24" : "var(--text-muted)" }}
                    >
                      {fmtShortTiming(p.avg_offset_ms, en)}
                    </span>
                    <span
                      title={en ? "Key with lowest accuracy on this map" : "Klawisz z najs\u0142absz\u0105 celno\u015bci\u0105 na tej mapie (1-4)"}
                      style={{ color: p.has_rd ? "var(--text-dim)" : "#fca5a5" }}
                    >
                      {weakLabel}
                    </span>
                    <span
                      title={en ? "Accuracy change in the 2nd half of the map" : "Zmiana celno\u015bci w 2. po\u0142owie mapy"}
                      style={{ color: delta <= -1.5 ? "#f87171" : delta >= 0 ? "#86efac" : "var(--text-muted)" }}
                    >
                      {en ? "end " : "koniec "}{delta >= 0 ? "+" : ""}{delta.toFixed(1)}%
                    </span>
                    {p.ln_has_separate && p.ln_head_avg_ms != null && p.ln_tail_avg_ms != null && (
                      <span
                        title={en ? "Long notes: press ms / release ms" : "D\u0142ugie nuty: wci\u015bni\u0119cie / puszczenie (ms)"}
                        style={{ color: "#a5b4fc" }}
                      >
                        LN {p.ln_head_avg_ms >= 0 ? "+" : ""}{p.ln_head_avg_ms.toFixed(0)}/{p.ln_tail_avg_ms >= 0 ? "+" : ""}{p.ln_tail_avg_ms.toFixed(0)}
                      </span>
                    )}
                    {p.unmatched_tap_pct >= 2.0 && (
                      <span
                        title={en ? "Extra taps near notes (possible mashing)" : "Zb\u0119dne klikni\u0119cia przy nutach (mo\u017cliwy mashing)"}
                        style={{ color: "#f87171", fontWeight: 600 }}
                      >
                        {en ? "mash " : "chaos "}{p.unmatched_tap_pct.toFixed(1)}%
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