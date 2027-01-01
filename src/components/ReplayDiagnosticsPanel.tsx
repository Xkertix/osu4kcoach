import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  Activity,
  CheckCircle2,
  ChevronDown,
  ChevronUp,
  Filter,
  Info,
  Loader2,
  RefreshCw,
  Target,
  Zap,
} from "lucide-react";
import {
  ReplayInspector,
  patternColor,
  patternLabel,
  type ReplayDetail,
} from "./ReplayInspector";

interface ReplayCandidate {
  sha256: string;
  beatmap_md5: string;
  played_at: number;
  file_size: number;
  is_reanalyze?: boolean;
}

interface ReplayQueueResponse {
  player_user_id: string | null;
  lazer_dir_found: boolean;
  newly_scanned_files: number;
  total_analyzed: number;
  total_queued: number;
  outdated_queued?: number;
  candidates: ReplayCandidate[];
}

interface ReplayPayload {
  osr_b64: string;
  osu_text: string;
  beatmap_id: string | null;
}

interface PatternWeaknessSummary {
  pattern: string;
  miss_bursts: number;
  bursts_count?: number;
  total_burst_misses: number;
  segment_count: number;
  windows_count?: number;
  avg_acc: number;
  avg_error_rate: number;
  panic_segments: number;
  panic_windows?: number;
  bursts_per_100_windows?: number;
  rel_weakness_score?: number;
  mash_hard_plays?: number;
  mash_soft_plays?: number;
  status?: string;
  weighted_bursts?: number;
  weighted_windows?: number;
  weighted_panic_windows?: number;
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
  analyzer_version?: number;
  stamina_norm_delta_acc?: number | null;
  dominant_patterns?: string[];
  miss_bursts_count?: number;
  burst_patterns?: string[];
  panic_windows_count?: number;
  ln_head_median_ms?: number | null;
  ln_tail_median_ms?: number | null;
  drain_sec?: number | null;
  difficulty_weight?: number;
  difficulty_label?: string;
  dan_gap?: number | null;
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
  ln_tail_miss: number;
  recent_plays: ReplayPlayRow[];
  outdated_replays?: number;
  v2_analyzed?: number;
  pattern_weaknesses?: PatternWeaknessSummary[];
  stamina_norm_eligible?: number;
  stamina_norm_drop_count?: number;
  stamina_norm_drop_pct?: number;
  stamina_norm_median_delta_acc?: number;
  ln_short_tail_err_rate?: number;
  ln_long_tail_err_rate?: number;
  ln_tail_early_bad?: number;
  ln_tail_late_bad?: number;
  col_avg_std_ms?: [number, number, number, number];
  col_avg_unmatched_pct?: [number, number, number, number];
  col_avg_offset_ms?: [number, number, number, number];
  col_avg_median_ms?: [number, number, number, number];
  timing_early_plays?: number;
  timing_exact_plays?: number;
  timing_late_plays?: number;
  mashing_hard_plays_count?: number;
  mashing_soft_plays_count?: number;
  panic_windows_total?: number;
  ln_head_median_ms?: number;
  ln_tail_median_ms?: number;
  ln_head_std_ms?: number;
  ln_tail_std_ms?: number;
  ln_head_early_bad?: number;
  ln_head_late_bad?: number;
  ln_short_count?: number;
  ln_long_count?: number;
  ln_ratio_eligible_plays?: number;
  avg_windows_acc?: number;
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
const PATTERN_ORDER = ["stream", "js", "hs", "cj", "speedjack", "tech", "ln", "stamina"];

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
            queueToRun = q.candidates.filter((c) => Boolean(c.is_reanalyze) || c.played_at > newestTs);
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

function fmtSignedMs(v: number, digits = 1): string {
  const s = v > 0 ? "+" : "";
  return `${s}${v.toFixed(digits)} ms`;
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

function statusPillMeta(status: string | undefined, en: boolean): { label: string; bg: string; color: string } {
  switch (status) {
    case "priority":
      return {
        label: en ? "Priority" : "Priorytet",
        bg: "rgba(248, 113, 113, 0.18)",
        color: "#fca5a5",
      };
    case "polish":
      return {
        label: en ? "To polish" : "Do szlifu",
        bg: "rgba(251, 191, 36, 0.16)",
        color: "#fde68a",
      };
    case "strong":
      return {
        label: en ? "Strong" : "Mocny",
        bg: "rgba(74, 222, 128, 0.16)",
        color: "#86efac",
      };
    default:
      return {
        label: en ? "Stable" : "Stabilny",
        bg: "rgba(148, 163, 184, 0.14)",
        color: "#cbd5e1",
      };
  }
}

export const ReplayDiagnosticsPanel: React.FC<{
  lang: string;
  diagStatus?: ReplayDiagStatus;
}> = ({ lang, diagStatus }) => {
  const [days, setDays] = useState<number | null>(30);
  const [style, setStyle] = useState<"all" | "rc" | "ln">("all");
  const [summary, setSummary] = useState<ReplayDiagnosticsSummary | null>(null);
  const [loading, setLoading] = useState(true);
  const [selectedPatternFilter, setSelectedPatternFilter] = useState<string | null>(null);
  const [expandedSha, setExpandedSha] = useState<string | null>(null);
  const [detailLoadingSha, setDetailLoadingSha] = useState<string | null>(null);
  const [detailCache, setDetailCache] = useState<Record<string, ReplayDetail | null>>({});

  const load = useCallback(async () => {
    try {
      const res = await invoke<ReplayDiagnosticsSummary>("get_replay_diagnostics_summary", { days, style });
      setSummary(res);
    } catch { /* ignore */ }
    finally { setLoading(false); }
  }, [days, style]);

  useEffect(() => { void load(); }, [load, diagStatus?.version]);

  const toggleExpand = useCallback(async (sha256: string) => {
    if (expandedSha === sha256) {
      setExpandedSha(null);
      return;
    }
    setExpandedSha(sha256);
    if (Object.prototype.hasOwnProperty.call(detailCache, sha256)) return;
    setDetailLoadingSha(sha256);
    try {
      const d = await invoke<ReplayDetail | null>("get_replay_detail", { sha256 });
      setDetailCache((prev) => ({ ...prev, [sha256]: d }));
    } catch {
      setDetailCache((prev) => ({ ...prev, [sha256]: null }));
    } finally {
      setDetailLoadingSha((cur) => (cur === sha256 ? null : cur));
    }
  }, [expandedSha, detailCache]);

  const en = lang === "en";
  const keyNames = en
    ? ["left out", "left mid", "right mid", "right out"]
    : ["lewy zewn.", "lewy \u015brod.", "prawy \u015brod.", "prawy zewn."];

  const v2Count = summary?.v2_analyzed ?? 0;
  const totalFiltered = summary?.total_filtered ?? 0;
  const hasV2Stamina = (summary?.stamina_norm_eligible ?? 0) >= 3;

  const weakestColIdx = useMemo(() => {
    if (!summary || summary.col_plays_count === 0) return -1;
    let idx = 0;
    for (let i = 1; i < 4; i++) if (summary.col_avg_acc[i] < summary.col_avg_acc[idx]) idx = i;
    return idx;
  }, [summary]);

  const mostMissIdx = useMemo(() => {
    if (!summary || summary.col_plays_count === 0) return -1;
    let idx = 0;
    for (let i = 1; i < 4; i++) if (summary.col_total_miss[i] > summary.col_total_miss[idx]) idx = i;
    return idx;
  }, [summary]);

  const colWeakCause = useMemo(() => {
    if (!summary || weakestColIdx < 0) return "";
    const stds = summary.col_avg_std_ms ?? [0, 0, 0, 0];
    const offs = summary.col_avg_offset_ms ?? [0, 0, 0, 0];
    const avgStdAll = (stds[0] + stds[1] + stds[2] + stds[3]) / 4;
    const isTimingIssue = Math.abs(offs[weakestColIdx]) >= 4.0 || (avgStdAll > 0 && stds[weakestColIdx] - avgStdAll >= 2.2);
    const isMissIssue = mostMissIdx === weakestColIdx;
    if (isMissIssue && isTimingIssue) return en ? "misses + timing" : "missy + timing";
    if (isMissIssue) return en ? "more misses" : "wi\u0119cej miss\u00f3w";
    if (isTimingIssue) return en ? "timing/spread" : "timing/rozrzut";
    return en ? "slightly lower acc" : "lekko ni\u017csze acc";
  }, [summary, weakestColIdx, mostMissIdx, en]);

  // Build ordered pattern weakness table including all known patterns
  const patternRows = useMemo(() => {
    const raw = summary?.pattern_weaknesses ?? [];
    const byKey = new Map<string, PatternWeaknessSummary>();
    for (const r of raw) byKey.set(r.pattern, r);
    const sorted = [...raw].sort((a, b) => {
      const ra = a.bursts_per_100_windows ?? 0;
      const rb = b.bursts_per_100_windows ?? 0;
      if (Math.abs(rb - ra) > 0.001) return rb - ra;
      return (b.windows_count ?? b.segment_count) - (a.windows_count ?? a.segment_count);
    });
    const present = new Set(sorted.map((x) => x.pattern));
    for (const k of PATTERN_ORDER) {
      if (!present.has(k) && !byKey.has(k)) {
        sorted.push({
          pattern: k,
          miss_bursts: 0,
          bursts_count: 0,
          total_burst_misses: 0,
          segment_count: 0,
          windows_count: 0,
          avg_acc: 0,
          avg_error_rate: 0,
          panic_segments: 0,
          panic_windows: 0,
          bursts_per_100_windows: 0,
          rel_weakness_score: 0,
          mash_hard_plays: 0,
          mash_soft_plays: 0,
          status: "stable",
        });
      }
    }
    return sorted;
  }, [summary]);

  const maxBurstRate = useMemo(
    () => Math.max(...patternRows.map((p) => p.bursts_per_100_windows ?? 0), 1),
    [patternRows],
  );

  // Coach diagnosis (3-4 crisp, data-backed tiles)
  const coachCards = useMemo(() => {
    if (!summary || summary.total_filtered === 0) return [];
    const cards: Array<{ tag: string; headline: string; detail: string; color: string }> = [];

    // 1. Biggest real weakness: LN early vs late bad
    const eb = summary.ln_tail_early_bad ?? 0;
    const lb = summary.ln_tail_late_bad ?? 0;
    if (eb + lb >= 40) {
      const ratio = lb > 0 ? eb / lb : eb;
      if (ratio >= 1.45) {
        cards.push({
          tag: "LN Release",
          headline: en
            ? `${ratio.toFixed(1)}\u00d7 more early than late bad`
            : `${ratio.toFixed(1)}\u00d7 wi\u0119cej early ni\u017c late bad`,
          detail: `${eb} early / ${lb} late \u00b7 ${en ? "short" : "kr\u00f3tkie"} ${((summary.ln_short_tail_err_rate ?? 0) * 100).toFixed(1)}% vs ${en ? "long" : "d\u0142ugie"} ${((summary.ln_long_tail_err_rate ?? 0) * 100).toFixed(1)}%`,
          color: "#f472b6",
        });
      } else if (lb > 0 && lb / Math.max(eb, 1) >= 1.45) {
        const lr = lb / Math.max(eb, 1);
        cards.push({
          tag: "LN Release",
          headline: en
            ? `${lr.toFixed(1)}\u00d7 more late than early bad`
            : `${lr.toFixed(1)}\u00d7 wi\u0119cej late ni\u017c early bad`,
          detail: `${eb} early / ${lb} late \u00b7 ${en ? "holding tails too long" : "zbyt d\u0142ugie trzymanie ko\u0144c\u00f3wek"}`,
          color: "#f472b6",
        });
      }
    }

    // 2. Top 1-2 choke patterns by normalized rate
    const chokeTop = (summary.pattern_weaknesses ?? [])
      .filter((p) => (p.windows_count ?? p.segment_count) >= 4 && (p.bursts_count ?? p.miss_bursts) >= 2 && (p.rel_weakness_score ?? 0) >= 1.05)
      .slice(0, 2);
    if (chokeTop.length > 0) {
      const names = chokeTop.map((p) => `${patternLabel(p.pattern)} (${(p.bursts_per_100_windows ?? 0).toFixed(1)}/100)`).join(", ");
      cards.push({
        tag: en ? "Choke Patterns" : "Top bursty miss\u00f3w",
        headline: names,
        detail: en
          ? "Normalized per 100 6s windows vs your average"
          : "Znormalizowane na 100 okien 6s wzgl\u0119dem Twojej \u015bredniej",
        color: "#f87171",
      });
    }

    // 3. K1-K4 imbalance
    if (summary.col_plays_count >= 5 && weakestColIdx >= 0) {
      const maxAcc = Math.max(...summary.col_avg_acc);
      const minAcc = summary.col_avg_acc[weakestColIdx];
      const gap = maxAcc - minAcc;
      cards.push({
        tag: en ? "Finger Balance" : "Balans K1\u2013K4",
        headline: gap >= 0.35
          ? `K${weakestColIdx + 1} (-${gap.toFixed(2)}% acc) \u00b7 ${colWeakCause}`
          : (en ? "Keys K1\u2013K4 well balanced" : "Palce K1\u2013K4 dobrze zbalansowane"),
        detail: `K${weakestColIdx + 1}: ${minAcc.toFixed(2)}% \u00b7 ${(summary.col_avg_offset_ms?.[weakestColIdx] ?? 0) >= 0 ? "+" : ""}${(summary.col_avg_offset_ms?.[weakestColIdx] ?? 0).toFixed(1)}ms \u00b7 \u00b1${(summary.col_avg_std_ms?.[weakestColIdx] ?? 0).toFixed(0)}ms`,
        color: gap >= 0.55 ? "#fbbf24" : "#86efac",
      });
    }

    // 4. Honest stamina + mashing summary
    const hardCnt = summary.mashing_hard_plays_count ?? summary.high_mash_count;
    const panicCnt = summary.panic_windows_total ?? 0;
    const stamDelta = hasV2Stamina ? (summary.stamina_norm_median_delta_acc ?? 0) : summary.stamina_delta_acc;
    if (hasV2Stamina) {
      cards.push({
        tag: en ? "Real Stamina" : "Realna stamina",
        headline: stamDelta <= -1.2
          ? `${stamDelta.toFixed(2)}% ${en ? "on flat density" : "na r\u00f3wnej g\u0119sto\u015bci"}`
          : (en ? `Steady (${stamDelta >= 0 ? "+" : ""}${stamDelta.toFixed(2)}%)` : `Stabilna (${stamDelta >= 0 ? "+" : ""}${stamDelta.toFixed(2)}%)`),
        detail: en
          ? `${(summary.stamina_norm_drop_pct ?? 0).toFixed(0)}% of ${summary.stamina_norm_eligible} equal-density maps dropped \u00b7 diffspikes filtered out`
          : `${(summary.stamina_norm_drop_pct ?? 0).toFixed(0)}% z ${summary.stamina_norm_eligible} r\u00f3wnych map ze spadkiem \u00b7 diffspike'i odfiltrowane`,
        color: stamDelta <= -1.2 ? "#fb7185" : "#4ade80",
      });
    } else if (hardCnt > 0 || panicCnt > 0) {
      cards.push({
        tag: en ? "Mashing Check" : "Kontrola mashingu",
        headline: `${summary.avg_unmatched_pct.toFixed(2)}% ${en ? "avg" : "\u015br."} \u00b7 ${hardCnt} ${en ? "plays \u22650.85%" : "gier \u22650.85%"}`,
        detail: `${panicCnt} ${en ? "panic windows detected" : "lokalnych okien paniki"}`,
        color: "#fbbf24",
      });
    }

    // Ensure mashing consistency is visible as 4th tile if space remains
    if (cards.length < 4) {
      const cleanAvg = summary.avg_unmatched_pct < 0.5;
      cards.push({
        tag: "Mashing",
        headline: `${summary.avg_unmatched_pct.toFixed(2)}% \u2014 ${cleanAvg ? (en ? "clean overall" : "czysto og\u00f3lnie") : (en ? "elevated" : "podwy\u017cszony")}`,
        detail: en
          ? `${hardCnt} plays \u22650.85% \u00b7 ${panicCnt} panic windows \u00b7 ${summary.mashing_soft_plays_count ?? 0} soft (0.5\u20130.85%)`
          : `${hardCnt} gier \u22650.85% \u00b7 ${panicCnt} okien paniki \u00b7 ${summary.mashing_soft_plays_count ?? 0} lekki sygna\u0142`,
        color: hardCnt >= 5 || panicCnt >= 6 ? "#fbbf24" : "#4ade80",
      });
    }

    return cards.slice(0, 4);
  }, [summary, en, weakestColIdx, colWeakCause, hasV2Stamina]);

  const skippedItems = !summary ? [] : [
    summary.skipped_other_user > 0 ? `${summary.skipped_other_user} ${en ? "other players" : "cudze"}` : "",
    summary.pending_missing_osu > 0 ? `${summary.pending_missing_osu} ${en ? "missing .osu" : "brak .osu"}` : "",
    summary.skipped_retry > 0 ? `${summary.skipped_retry} ${en ? "unfinished" : "niedoko\u0144czonych"}` : "",
    summary.skipped_non_4k > 0 ? `${summary.skipped_non_4k} ${en ? "non-4K" : "nie-4K"}` : "",
    summary.excluded_low_acc > 0 ? `${summary.excluded_low_acc} ${en ? "<90% excl." : "<90% poza \u015br."}` : "",
    summary.excluded_paused > 0 ? `${summary.excluded_paused} ${en ? "paused excl." : "z pauz\u0105 poza stam."}` : "",
  ].filter(Boolean);

  const visiblePlays = useMemo(() => {
    const list = summary?.recent_plays ?? [];
    if (!selectedPatternFilter) return list.slice(0, 20);
    if (selectedPatternFilter === "stamina") {
      return list.filter((p) => p.pause_count === 0 && p.stamina_norm_delta_acc != null && p.stamina_norm_delta_acc <= -1.2).slice(0, 25);
    }
    return list.filter((p) => (p.burst_patterns ?? []).includes(selectedPatternFilter)).slice(0, 25);
  }, [summary, selectedPatternFilter]);

  const timingTotal = (summary?.timing_early_plays ?? 0) + (summary?.timing_exact_plays ?? 0) + (summary?.timing_late_plays ?? 0);
  const earlyPct = timingTotal > 0 ? ((summary?.timing_early_plays ?? 0) / timingTotal) * 100 : 0;
  const exactPct = timingTotal > 0 ? ((summary?.timing_exact_plays ?? 0) / timingTotal) * 100 : 0;
  const latePct = timingTotal > 0 ? ((summary?.timing_late_plays ?? 0) / timingTotal) * 100 : 0;

  const lnEarlyBad = summary?.ln_tail_early_bad ?? 0;
  const lnLateBad = summary?.ln_tail_late_bad ?? 0;
  const lnDirTotal = lnEarlyBad + lnLateBad;
  const lnEarlyPct = lnDirTotal > 0 ? (lnEarlyBad / lnDirTotal) * 100 : 50;

  return (
    <div className="rdiag-shell">
      {/* Header & status */}
      <div className="rdiag-header">
        <div className="rdiag-header-left">
          <div className="rdiag-title-row">
            <Activity size={17} color="#a78bfa" />
            <strong className="rdiag-title">
              {en ? "Replay Diagnostics (osu!lazer)" : "Diagnostyka powt\u00f3rek (osu!lazer)"}
            </strong>
            {summary && summary.total_analyzed > 0 && (
              <>
                <span className="rdiag-pill" style={{ background: "rgba(129,140,248,0.18)", color: "#c7d2fe" }}>
                  {summary.total_filtered}/{summary.total_analyzed} {en ? "plays" : "gier"}
                </span>
                <span
                  className="rdiag-pill"
                  style={{
                    background: v2Count >= totalFiltered && totalFiltered > 0 ? "rgba(74,222,128,0.16)" : "rgba(251,191,36,0.16)",
                    color: v2Count >= totalFiltered && totalFiltered > 0 ? "#86efac" : "#fde68a",
                  }}
                  title={
                    en
                      ? "Replays upgraded to v3 calibrated segment + burst + LN + stamina diagnostics"
                      : "Powtórki przeanalizowane w v3 (skalibrowane okna 6s, bursty missów, K1-K4, LN, stamina równa)"
                  }
                >
                  v3: {v2Count}/{totalFiltered} {en ? "plays" : "gier"}
                </span>
              </>
            )}
          </div>
          {skippedItems.length > 0 && (
            <div className="rdiag-skipped-line" title={skippedItems.join(DOT)}>
              <Info size={11} />
              <span>{en ? "Filtered: " : "Pomini\u0119to: "}{skippedItems.join(DOT)}</span>
            </div>
          )}
        </div>

        <div className="rdiag-header-right">
          {diagStatus?.running ? (
            <span className="rdiag-status-badge is-running">
              <RefreshCw size={12} className="spin" />
              {en
                ? `Analyzing v3: ${diagStatus.acceptedThisBatch}/${diagStatus.batchLimit}`
                : `Przeliczam v3 w tle: ${diagStatus.acceptedThisBatch}/${diagStatus.batchLimit}`}
            </span>
          ) : diagStatus?.hasMore && diagStatus.remaining > 0 ? (
            <button type="button" className="btn-secondary" style={{ padding: "5px 10px", fontSize: 11.5 }} onClick={diagStatus.scanMore}>
              {en ? `Analyze more (${diagStatus.remaining})` : `Sprawd\u017a starsze (${diagStatus.remaining})`}
            </button>
          ) : summary && summary.total_analyzed > 0 ? (
            <span className="rdiag-status-badge is-ok">
              <CheckCircle2 size={12} />
              {en ? "Up to date" : "Aktualne"}
            </span>
          ) : null}
        </div>
      </div>

      {/* Filters */}
      <div className="rdiag-filters">
        <div className="pill-group">
          {([
            [30, "30d"],
            [90, "90d"],
            [null, en ? "All" : "Wszystko"],
          ] as Array<[number | null, string]>).map(([val, label]) => (
            <button
              key={String(val)}
              type="button"
              className={`pill-btn ${days === val ? "active" : ""}`}
              style={{ padding: "4px 11px", fontSize: 11.5 }}
              onClick={() => setDays(val)}
            >
              {label}
            </button>
          ))}
        </div>
        <div className="pill-group">
          {([
            ["all", en ? "All" : "Wszystkie"],
            ["rc", "RC"],
            ["ln", "LN"],
          ] as Array<["all" | "rc" | "ln", string]>).map(([val, label]) => (
            <button
              key={val}
              type="button"
              className={`pill-btn ${style === val ? "active" : ""}`}
              style={{ padding: "4px 11px", fontSize: 11.5 }}
              onClick={() => setStyle(val)}
            >
              {label}
            </button>
          ))}
        </div>
      </div>

      {diagStatus?.noLazerDir ? (
        <div className="rdiag-banner-warn">
          {en ? "osu!lazer folder not found. Set it in Settings." : "Nie wykryto folderu osu!lazer. Ustaw \u015bcie\u017ck\u0119 w Ustawieniach."}
        </div>
      ) : diagStatus?.noUserId ? (
        <div className="rdiag-banner-warn">
          {en ? "Connect your osu! account first." : "Najpierw po\u0142\u0105cz konto osu!, \u017ceby apka bra\u0142a tylko Twoje powt\u00f3rki."}
        </div>
      ) : loading || !summary ? (
        <div className="rdiag-empty">{en ? "Loading diagnostics..." : "\u0141adowanie diagnostyki..."}</div>
      ) : summary.total_filtered === 0 ? (
        <div className="rdiag-empty">
          {diagStatus?.running
            ? (en ? "Scanning your newest osu!lazer replays..." : "Czytam Twoje najnowsze powt\u00f3rki z osu!lazer...")
            : (en ? "No completed plays for this filter yet." : "Brak uko\u0144czonych gier dla tego filtra.")}
        </div>
      ) : (
        <>
          {/* Coach Diagnosis */}
          {coachCards.length > 0 && (
            <section className="rdiag-section">
              <div className="rdiag-section-head">
                <Target size={14} color="#f472b6" />
                <strong>{en ? "Coach Diagnosis" : "Diagnoza trenera"}</strong>
              </div>
              <div className="rdiag-coach-grid">
                {coachCards.map((c, idx) => (
                  <div key={idx} className="rdiag-coach-tile" style={{ borderColor: `${c.color}38` }}>
                    <div className="rdiag-coach-tag" style={{ color: c.color }}>{c.tag}</div>
                    <div className="rdiag-coach-headline">{c.headline}</div>
                    <div className="rdiag-coach-detail">{c.detail}</div>
                  </div>
                ))}
              </div>
            </section>
          )}

          {/* 4 upgraded KPI cards */}
          <div className="rdiag-kpi-grid">
            {/* 1. Timing & stability */}
            <div className="rdiag-kpi-card">
              <div className="rdiag-kpi-label">{en ? "Timing & Stability" : "Timing i stabilno\u015b\u0107"}</div>
              <div className="rdiag-kpi-main" style={{ color: Math.abs(summary.avg_offset_ms) >= 3.5 ? "#fbbf24" : "#4ade80" }}>
                {fmtSignedMs(summary.avg_offset_ms)}
              </div>
              <div className="rdiag-kpi-sub">
                {en ? "Median" : "Mediana"}: <strong>{fmtSignedMs(summary.median_offset_ms)}</strong> {DOT}
                {en ? "Std" : "Rozrzut"}: <strong>{"\u00b1"}{summary.avg_std_ms.toFixed(1)} ms</strong>
              </div>
              {timingTotal > 0 && (
                <div className="rdiag-stack-wrap" title={en ? "Share of plays: early (<-3.5ms) / centered / late (>+3.5ms)" : "Udzia\u0142 gier: wcze\u015bnie (<-3.5ms) / w punkt / p\u00f3\u017ano (>+3.5ms)"}>
                  <div className="rdiag-stack-bar">
                    <div style={{ width: `${earlyPct}%`, background: "#60a5fa" }} />
                    <div style={{ width: `${exactPct}%`, background: "#4ade80" }} />
                    <div style={{ width: `${latePct}%`, background: "#fbbf24" }} />
                  </div>
                  <div className="rdiag-stack-legend">
                    <span style={{ color: "#93c5fd" }}>{Math.round(earlyPct)}% {en ? "early" : "wcz."}</span>
                    <span style={{ color: "#86efac" }}>{Math.round(exactPct)}% {en ? "on-beat" : "w punkt"}</span>
                    <span style={{ color: "#fde68a" }}>{Math.round(latePct)}% {en ? "late" : "póź."}</span>
                  </div>
                </div>
              )}
            </div>

            {/* 2. Stamina (equal density) */}
            <div className="rdiag-kpi-card">
              <div className="rdiag-kpi-label">
                {en ? "Stamina (Equal Density)" : "Stamina (r\u00f3wna g\u0119sto\u015b\u0107)"}
              </div>
              {hasV2Stamina ? (
                <>
                  <div
                    className="rdiag-kpi-main"
                    style={{ color: (summary.stamina_norm_median_delta_acc ?? 0) <= -1.2 ? "#fb7185" : (summary.stamina_norm_median_delta_acc ?? 0) <= -0.6 ? "#fbbf24" : "#4ade80" }}
                  >
                    {(summary.stamina_norm_median_delta_acc ?? 0) >= 0 ? "+" : ""}
                    {(summary.stamina_norm_median_delta_acc ?? 0).toFixed(2)}%
                  </div>
                  <div className="rdiag-kpi-sub">
                    {en ? "Raw 2nd half:" : "Surowa 2. po\u0142.:"}{" "}
                    <strong style={{ color: "#cbd5e1" }}>
                      {summary.stamina_delta_acc >= 0 ? "+" : ""}{summary.stamina_delta_acc.toFixed(2)}%
                    </strong>
                  </div>
                  <div className="rdiag-kpi-foot">
                    {en
                      ? `${(summary.stamina_norm_drop_pct ?? 0).toFixed(0)}% dropped (${summary.stamina_norm_drop_count ?? 0}/${summary.stamina_norm_eligible ?? 0} equal maps)`
                      : `${(summary.stamina_norm_drop_pct ?? 0).toFixed(0)}% map ze spadkiem (${summary.stamina_norm_drop_count ?? 0}/${summary.stamina_norm_eligible ?? 0} r\u00f3wnych)`}
                  </div>
                </>
              ) : (
                <>
                  <div className="rdiag-kpi-main" style={{ color: "#fbbf24", fontSize: 18 }}>
                    {en ? "Waiting for v3" : "Brak danych v3"}
                  </div>
                  <div className="rdiag-kpi-sub">
                    {en ? "Raw 2nd half:" : "Surowa 2. po\u0142.:"} {summary.stamina_delta_acc >= 0 ? "+" : ""}{summary.stamina_delta_acc.toFixed(2)}%
                  </div>
                  <div className="rdiag-kpi-foot">
                    {en ? "Background upgrade separates diffspikes" : "Przeliczanie v3 oddzieli diffspike'i"}
                  </div>
                </>
              )}
            </div>

            {/* 3. LN Release (LN >= 25%) */}
            <div className="rdiag-kpi-card">
              <div className="rdiag-kpi-label">LN Release (LN {"\u2265"} 25%)</div>
              {lnDirTotal > 0 ? (
                <>
                  <div className="rdiag-stack-bar" style={{ height: 10, marginTop: 4 }}>
                    <div style={{ width: `${lnEarlyPct}%`, background: "linear-gradient(90deg, #38bdf8, #818cf8)" }} />
                    <div style={{ width: `${100 - lnEarlyPct}%`, background: "linear-gradient(90deg, #f59e0b, #fbbf24)" }} />
                  </div>
                  <div className="rdiag-kpi-sub" style={{ marginTop: 6 }}>
                    <strong style={{ color: "#93c5fd" }}>{lnEarlyBad} early</strong> /{" "}
                    <strong style={{ color: "#fde68a" }}>{lnLateBad} late</strong>{" "}
                    <span className="rdiag-muted">bad</span>
                  </div>
                  <div className="rdiag-kpi-foot">
                    {en ? "Med press/rel:" : "Med wci\u015b/puszcz:"}{" "}
                    <strong>{fmtSignedMs(summary.ln_head_median_ms ?? summary.ln_head_avg_ms, 0)}</strong> /{" "}
                    <strong>{fmtSignedMs(summary.ln_tail_median_ms ?? summary.ln_tail_avg_ms, 0)}</strong>
                  </div>
                  <div className="rdiag-kpi-foot">
                    {en ? "Short (\u2264250ms):" : "Kr\u00f3tkie (\u2264250ms):"}{" "}
                    <strong>{((summary.ln_short_tail_err_rate ?? 0) * 100).toFixed(1)}%</strong> {DOT}
                    {en ? "Long:" : "D\u0142ugie:"}{" "}
                    <strong>{((summary.ln_long_tail_err_rate ?? 0) * 100).toFixed(1)}%</strong>
                  </div>
                </>
              ) : summary.ln_plays_count > 0 ? (
                <>
                  <div className="rdiag-kpi-main" style={{ fontSize: 16, color: "#e879f9" }}>
                    {fmtSignedMs(summary.ln_head_avg_ms)} / {fmtSignedMs(summary.ln_tail_avg_ms)}
                  </div>
                  <div className="rdiag-kpi-foot">
                    {en ? "Upgrade to v3 for early/late bad split" : "Po przeliczeniu v3 pojawi si\u0119 podzia\u0142 early/late"}
                  </div>
                </>
              ) : (
                <div className="rdiag-kpi-foot" style={{ marginTop: 8 }}>
                  {en ? "Not enough LN \u226525% maps yet." : "Za ma\u0142o map z LN \u226525%."}
                </div>
              )}
            </div>

            {/* 4. Fingers K1-K4 */}
            <div className="rdiag-kpi-card">
              <div className="rdiag-kpi-label" style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                <span>{en ? "Fingers K1\u2013K4" : "Palce K1\u2013K4"}</span>
                {weakestColIdx >= 0 && (
                  <span style={{ fontSize: 10, color: "#fca5a5" }}>K{weakestColIdx + 1}: {colWeakCause}</span>
                )}
              </div>
              {summary.col_plays_count === 0 ? (
                <div className="rdiag-kpi-foot" style={{ marginTop: 8 }}>
                  {en ? "Skipped (Random mod used)." : "Pomini\u0119te (u\u017cyto mod Random)."}
                </div>
              ) : (
                <div className="rdiag-k4-grid">
                  {[0, 1, 2, 3].map((c) => {
                    const isWeak = c === weakestColIdx;
                    const isMiss = c === mostMissIdx && mostMissIdx !== weakestColIdx;
                    const off = summary.col_avg_offset_ms?.[c] ?? 0;
                    const sd = summary.col_avg_std_ms?.[c] ?? 0;
                    const unm = summary.col_avg_unmatched_pct?.[c] ?? 0;
                    return (
                      <div
                        key={c}
                        className={`rdiag-k4-cell ${isWeak ? "is-weak" : isMiss ? "is-miss" : ""}`}
                        title={`K${c + 1} (${keyNames[c]}): ${summary.col_avg_acc[c].toFixed(2)}% acc \u00b7 ${summary.col_total_miss[c]} miss \u00b7 ${fmtSignedMs(off)} \u00b7 \u00b1${sd.toFixed(1)}ms \u00b7 ${unm.toFixed(2)}% unmatched`}
                      >
                        <div className="rdiag-k4-head">K{c + 1}</div>
                        <div className="rdiag-k4-acc">{summary.col_avg_acc[c].toFixed(1)}%</div>
                        <div className="rdiag-k4-meta">{summary.col_total_miss[c]}m</div>
                        <div className="rdiag-k4-meta" style={{ color: Math.abs(off) >= 4 ? "#fde68a" : "var(--text-dim)" }}>
                          {off >= 0 ? "+" : ""}{off.toFixed(1)}ms
                        </div>
                        <div className="rdiag-k4-meta">{"\u00b1"}{sd.toFixed(0)} {"\u00b7"} {unm.toFixed(1)}%</div>
                      </div>
                    );
                  })}
                </div>
              )}
            </div>
          </div>

          {/* NEW SECTION: Where are you losing points? (per pattern) */}
          <section className="rdiag-section">
            <div className="rdiag-section-head" style={{ justifyContent: "space-between", flexWrap: "wrap" }}>
              <div style={{ display: "flex", alignItems: "center", gap: 7 }}>
                <Zap size={14} color="#fbbf24" />
                <strong>{en ? "Where are you losing points?" : "Gdzie tracisz punkty?"}</strong>
                <span className="rdiag-muted-sm">
                  {en
                    ? "(sorted by normalized bursts / 100 6s windows · click to filter plays)"
                    : "(posortowane wg burst\u00f3w / 100 okien 6s \u00b7 kliknij, \u017ceby filtrowa\u0107 gry)"}
                </span>
              </div>
              {selectedPatternFilter && (
                <button
                  type="button"
                  className="btn-secondary"
                  style={{ padding: "3px 9px", fontSize: 11, display: "inline-flex", alignItems: "center", gap: 4 }}
                  onClick={() => setSelectedPatternFilter(null)}
                >
                  <Filter size={11} />
                  {en ? `Clear: ${patternLabel(selectedPatternFilter)}` : `Wyczy\u015b\u0107 filtr: ${patternLabel(selectedPatternFilter)}`}
                </button>
              )}
            </div>

            <div className="rdiag-pat-table">
              <div className="rdiag-pat-header">
                <span>Pattern</span>
                <span>{en ? "Windows" : "Okna 6s"}</span>
                <span>{en ? "Avg Acc / Err" : "Śr. Acc / Err"}</span>
                <span className="rdiag-col-rate">{en ? "Bursts / 100 ok." : "Bursty / 100 ok."}</span>
                <span>{en ? "Panic win." : "Okna paniki"}</span>
                <span>Status</span>
              </div>
              {patternRows.map((p) => {
                if (p.pattern === "stamina") {
                  const elig = summary.stamina_norm_eligible ?? 0;
                  const drops = summary.stamina_norm_drop_count ?? 0;
                  const dropPct = summary.stamina_norm_drop_pct ?? 0;
                  const delta = summary.stamina_norm_median_delta_acc ?? 0;
                  const stKey = elig < 3 ? "stable" : dropPct >= 30 || delta <= -1.2 ? "priority" : dropPct >= 18 || delta <= -0.6 ? "polish" : "strong";
                  const st = statusPillMeta(stKey, en);
                  const col = patternColor("stamina");
                  const isActive = selectedPatternFilter === "stamina";
                  const barW = elig > 0 ? Math.min(100, Math.round(dropPct)) : 0;
                  return (
                    <button
                      key="stamina"
                      type="button"
                      className={`rdiag-pat-row ${isActive ? "is-active" : ""} ${elig === 0 ? "is-empty" : ""}`}
                      onClick={() => {
                        if (elig === 0) return;
                        setSelectedPatternFilter((cur) => (cur === "stamina" ? null : "stamina"));
                      }}
                      title={
                        elig > 0
                          ? (en
                            ? `Equal-density stamina: ${drops}/${elig} maps dropped (${dropPct.toFixed(0)}%), median ${delta >= 0 ? "+" : ""}${delta.toFixed(2)}% acc`
                            : `Stamina na równej gęstości: ${drops}/${elig} map ze spadkiem (${dropPct.toFixed(0)}%), mediana ${delta >= 0 ? "+" : ""}${delta.toFixed(2)}% acc`)
                          : (en ? "Not enough equal-density maps yet" : "Za mało map o równej gęstości")
                      }
                    >
                      <span className="rdiag-pat-name">
                        <i style={{ background: col }} />
                        <strong>Stamina</strong>
                      </span>
                      <span className="rdiag-num" title={en ? "Equal-density maps" : "Liczba równych map"}>
                        {elig > 0 ? `${elig} map` : "-"}
                      </span>
                      <span className="rdiag-num">
                        {elig > 0 ? (
                          <span style={{ color: delta <= -1.2 ? "#fda4af" : delta <= -0.6 ? "#fde68a" : "#86efac" }}>
                            {delta >= 0 ? "+" : ""}{delta.toFixed(2)}%{" "}
                            <span className="rdiag-muted">({drops}/{elig})</span>
                          </span>
                        ) : "-"}
                      </span>
                      <span className="rdiag-rate-cell">
                        <span className="rdiag-rate-track">
                          <span className="rdiag-rate-fill" style={{ width: `${barW}%`, background: col }} />
                        </span>
                        <strong className="rdiag-num" style={{ minWidth: 38, textAlign: "right" }}>
                          {elig > 0 ? `${dropPct.toFixed(0)}%` : "-"}
                        </strong>
                      </span>
                      <span className="rdiag-num rdiag-muted">
                        {elig > 0 ? (en ? "drop" : "spadek") : "-"}
                      </span>
                      <span>
                        <span className="rdiag-pill" style={{ background: st.bg, color: st.color }}>
                          {elig > 0 ? st.label : "-"}
                        </span>
                      </span>
                    </button>
                  );
                }
                const wins = p.windows_count ?? p.segment_count;
                const bursts = p.bursts_count ?? p.miss_bursts;
                const panics = p.panic_windows ?? p.panic_segments;
                const rate = p.bursts_per_100_windows ?? 0;
                const col = patternColor(p.pattern);
                const st = statusPillMeta(p.status, en);
                const isActive = selectedPatternFilter === p.pattern;
                const barW = wins > 0 ? Math.min(100, Math.round((rate / maxBurstRate) * 100)) : 0;
                return (
                  <button
                    key={p.pattern}
                    type="button"
                    className={`rdiag-pat-row ${isActive ? "is-active" : ""} ${wins === 0 ? "is-empty" : ""}`}
                    onClick={() => {
                      if (wins === 0) return;
                      setSelectedPatternFilter((cur) => (cur === p.pattern ? null : p.pattern));
                    }}
                    title={
                      wins > 0
                        ? `${patternLabel(p.pattern)}: ${bursts} burstów / ${wins} okien (${(p.weighted_bursts ?? bursts).toFixed(1)}/${(p.weighted_windows ?? wins).toFixed(1)} waż., ${rate.toFixed(2)}/100) · rel=${(p.rel_weakness_score ?? 0).toFixed(2)}× · ${p.mash_hard_plays ?? 0} gier ≥0.85%`
                        : (en ? "No 6s exposure windows yet" : "Brak okien ekspozycji 6s")
                    }
                  >
                    <span className="rdiag-pat-name">
                      <i style={{ background: col }} />
                      <strong>{patternLabel(p.pattern)}</strong>
                    </span>
                    <span className="rdiag-num">{wins}</span>
                    <span className="rdiag-num">
                      {wins > 0 ? (
                        <>
                          {p.avg_acc.toFixed(1)}%{" "}
                          <span className="rdiag-muted">({(p.avg_error_rate * 100).toFixed(1)}%)</span>
                        </>
                      ) : "-"}
                    </span>
                    <span className="rdiag-rate-cell">
                      <span className="rdiag-rate-track">
                        <span className="rdiag-rate-fill" style={{ width: `${barW}%`, background: col }} />
                      </span>
                      <strong className="rdiag-num" style={{ minWidth: 38, textAlign: "right" }}>
                        {wins > 0 ? rate.toFixed(1) : "-"}
                      </strong>
                    </span>
                    <span className="rdiag-num" style={{ color: panics > 0 ? "#fde68a" : "var(--text-dim)" }}>
                      {panics}
                    </span>
                    <span>
                      <span className="rdiag-pill" style={{ background: st.bg, color: st.color }}>
                        {wins > 0 ? st.label : "-"}
                      </span>
                    </span>
                  </button>
                );
              })}
            </div>
          </section>

          {/* Rebuilt recent plays list + clickable Inspector */}
          <section className="rdiag-section">
            <div className="rdiag-section-head" style={{ justifyContent: "space-between", flexWrap: "wrap" }}>
              <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                <strong>
                  {selectedPatternFilter === "stamina"
                    ? (en ? "Plays with equal-density stamina drop (≤ -1.2%)" : "Gry ze spadkiem staminy na równej gęstości (≤ -1.2%)")
                    : selectedPatternFilter
                      ? (en ? `Plays with ${patternLabel(selectedPatternFilter)} bursts` : `Gry z burstami: ${patternLabel(selectedPatternFilter)}`)
                      : (en ? "Recent analyzed plays" : "Ostatnie przeanalizowane gry")}
                </strong>
                <span className="rdiag-muted-sm">
                  {en ? "(click a row to open timeline inspector)" : "(kliknij gr\u0119, aby otworzy\u0107 Inspector osi czasu)"}
                </span>
              </div>
              <span className="rdiag-muted-sm">
                {en
                  ? `Mashing: ${summary.avg_unmatched_pct.toFixed(2)}% avg · ${summary.mashing_hard_plays_count ?? summary.high_mash_count} plays ≥0.85% · ${summary.panic_windows_total ?? 0} panic win.`
                  : `Mashing: ${summary.avg_unmatched_pct.toFixed(2)}% \u015br. \u00b7 ${summary.mashing_hard_plays_count ?? summary.high_mash_count} gier \u22650.85% \u00b7 ${summary.panic_windows_total ?? 0} okien paniki`}
              </span>
            </div>

            {visiblePlays.length === 0 ? (
              <div className="rdiag-empty" style={{ padding: 14 }}>
                {en ? "No recent plays matched this pattern burst filter." : "Brak ostatnich gier z burstami tego patternu."}
              </div>
            ) : (
              <div className="rdiag-plays-list">
                {visiblePlays.map((p) => {
                  const modBadge = formatModBadgeIfNonDefault(p.mods_json, p.rate_pct);
                  const isOpen = expandedSha === p.sha256;
                  const burstCnt = p.miss_bursts_count ?? 0;
                  const hasNormStam = p.stamina_norm_delta_acc != null;
                  const isLnMap = p.ln_ratio >= 0.25 && p.ln_has_separate;
                  const headMs = p.ln_head_median_ms ?? p.ln_head_avg_ms;
                  const tailMs = p.ln_tail_median_ms ?? p.ln_tail_avg_ms;
                  const isLoadingThis = detailLoadingSha === p.sha256;
                  const cachedDetail = detailCache[p.sha256];

                  return (
                    <div key={p.sha256} className={`rdiag-play-card ${isOpen ? "is-open" : ""}`}>
                      <button
                        type="button"
                        className="rdiag-play-row"
                        onClick={() => void toggleExpand(p.sha256)}
                      >
                        <div className="rdiag-play-left">
                          <span className="rdiag-date">{fmtDateShort(p.played_at, lang)}</span>
                          <div className="rdiag-play-title-wrap">
                            <strong>{p.title}</strong>
                            <span className="rdiag-muted"> [{p.version}]</span>
                          </div>
                          {(p.dominant_patterns ?? []).slice(0, 2).map((dp) => (
                            <span
                              key={dp}
                              className="rdiag-pat-chip"
                              style={{
                                color: patternColor(dp),
                                borderColor: `${patternColor(dp)}55`,
                                background: `${patternColor(dp)}18`,
                              }}
                            >
                              {patternLabel(dp)}
                            </span>
                          ))}
                        </div>

                        <div className="rdiag-play-right">
                          {modBadge && (
                            <span className="badge" style={{ background: "rgba(129,140,248,0.16)", color: "#c7d2fe", fontSize: 10.5, padding: "1px 6px" }}>
                              {modBadge}
                            </span>
                          )}
                          <strong className="rdiag-num" style={{ fontSize: 12.5 }}>{p.acc_hdr.toFixed(2)}%</strong>

                          {p.difficulty_label === "push" && (
                            <span
                              className="rdiag-pill"
                              style={{ background: "rgba(168,85,247,0.20)", color: "#e9d5ff" }}
                              title={
                                en
                                  ? `Push weight: ×${(p.difficulty_weight ?? 1).toFixed(2)} (map +${Math.max(0, p.dan_gap ?? 0).toFixed(2)} Dan above comfort)`
                                  : `Waga push: ×${(p.difficulty_weight ?? 1).toFixed(2)} (mapa +${Math.max(0, p.dan_gap ?? 0).toFixed(2)} Dan powyżej poziomu)`
                              }
                            >
                              push +{Math.max(0, p.dan_gap ?? 0).toFixed(1)}
                            </span>
                          )}
                          {p.difficulty_label === "easy" && (
                            <span
                              className="rdiag-pill"
                              style={{ background: "rgba(148,163,184,0.16)", color: "#cbd5e1" }}
                              title={
                                en
                                  ? `Easy map weight: ×${(p.difficulty_weight ?? 0.9).toFixed(2)}`
                                  : `Waga łatwej mapy: ×${(p.difficulty_weight ?? 0.9).toFixed(2)}`
                              }
                            >
                              {en ? "easy" : "łatwa"}
                            </span>
                          )}
                          {p.difficulty_label === "fatigue_day" && (
                            <span
                              className="rdiag-pill"
                              style={{ background: "rgba(56,189,248,0.16)", color: "#bae6fd" }}
                              title={
                                en
                                  ? `Off day weight: ×${(p.difficulty_weight ?? 0.4).toFixed(2)}`
                                  : `Waga luźnego dnia: ×${(p.difficulty_weight ?? 0.4).toFixed(2)}`
                              }
                            >
                              {en ? "off day" : "luźny dzień"}
                            </span>
                          )}

                          {burstCnt > 0 && (
                            <span
                              className="rdiag-pill"
                              style={{ background: "rgba(239,68,68,0.18)", color: "#fca5a5" }}
                              title={en ? "Localized miss bursts (excluding pauses)" : "Lokalne bursty miss\u00f3w (bez pauz)"}
                            >
                              {burstCnt} {burstCnt === 1 ? "choke" : (en ? "chokes" : "choke'i")}
                            </span>
                          )}

                          {p.pause_count > 0 ? (
                            <span className="rdiag-pill" style={{ background: "rgba(251,191,36,0.14)", color: "#fde68a" }}>
                              {en ? "pause" : "pauza"}{p.pause_count > 1 ? ` \u00d7${p.pause_count}` : ""}
                            </span>
                          ) : hasNormStam ? (
                            <span
                              className="rdiag-pill"
                              style={{
                                background: (p.stamina_norm_delta_acc ?? 0) <= -1.2 ? "rgba(251,113,133,0.18)" : "rgba(74,222,128,0.12)",
                                color: (p.stamina_norm_delta_acc ?? 0) <= -1.2 ? "#fda4af" : "#86efac",
                              }}
                              title={en ? "Equal-density stamina change (late vs matched early windows)" : "Stamina na r\u00f3wnej g\u0119sto\u015bci (p\u00f3\u017ane vs wczesne okna o tym samym NPS)"}
                            >
                              {en ? "flat" : "r\u00f3wna"} {(p.stamina_norm_delta_acc ?? 0) >= 0 ? "+" : ""}
                              {(p.stamina_norm_delta_acc ?? 0).toFixed(1)}%
                            </span>
                          ) : (p.analyzer_version ?? 1) >= 2 ? (
                            <span
                              className="rdiag-pill"
                              style={{ background: "rgba(148,163,184,0.12)", color: "#cbd5e1" }}
                              title={en ? "Raw 2nd half drop was on higher NPS (diffspike)" : "Brak r\u00f3wnych okien g\u0119sto\u015bci (diffspike lub kr\u00f3tka mapa)"}
                            >
                              diffspike
                            </span>
                          ) : null}

                          {isLnMap && headMs != null && tailMs != null && (
                            <span
                              className="rdiag-muted-sm"
                              style={{ color: "#e879f9" }}
                              title={en ? "LN median press / release offset (ms)" : "Mediana LN: wciśnięcie / puszczenie (ms)"}
                            >
                              LN {en ? "in/out" : "wciś/puszcz"} {headMs >= 0 ? "+" : ""}{headMs.toFixed(0)}/{tailMs >= 0 ? "+" : ""}{tailMs.toFixed(0)} ms
                            </span>
                          )}

                          {(p.unmatched_tap_pct >= 0.85 || (p.panic_windows_count ?? 0) > 0) && (
                            <span
                              className="rdiag-pill"
                              style={{ background: "rgba(251,146,60,0.18)", color: "#fdba74" }}
                              title={en ? "High unmatched taps or localized panic window" : "Wysoki odsetek zb\u0119dnych klik\u00f3w lub okno paniki"}
                            >
                              mash {p.unmatched_tap_pct.toFixed(1)}%
                            </span>
                          )}

                          {isOpen ? <ChevronUp size={15} color="#a78bfa" /> : <ChevronDown size={15} color="var(--text-dim)" />}
                        </div>
                      </button>

                      {isOpen && (
                        isLoadingThis ? (
                          <div className="rdiag-inspector-empty" style={{ padding: 16 }}>
                            <Loader2 size={14} className="spin" />
                            <span>{en ? "Loading replay timeline..." : "\u0141aduj\u0119 o\u015b czasu powt\u00f3rki..."}</span>
                          </div>
                        ) : cachedDetail ? (
                          <ReplayInspector
                            detail={cachedDetail}
                            en={en}
                            hasRd={p.has_rd}
                            ratePct={p.rate_pct}
                            difficultyWeight={p.difficulty_weight}
                            difficultyLabel={p.difficulty_label}
                            danGap={p.dan_gap}
                          />
                        ) : (
                          <div className="rdiag-inspector-empty" style={{ padding: 14 }}>
                            <span>{en ? "Detail data unavailable." : "Brak szczeg\u00f3\u0142owych danych dla tej powt\u00f3rki."}</span>
                          </div>
                        )
                      )}
                    </div>
                  );
                })}
              </div>
            )}
          </section>
        </>
      )}
    </div>
  );
};
