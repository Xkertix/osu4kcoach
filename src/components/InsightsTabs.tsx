import { ReplayDiagnosticsPanel, type ReplayDiagStatus } from "./ReplayDiagnosticsPanel";
import React, { useCallback, useEffect, useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Activity, ArrowRight, Bookmark, Calendar, ExternalLink, Loader2, RefreshCw, Sparkles, X } from "lucide-react";
import { MiniAudioPreview } from "./AudioContext";
import { StyleMixBar } from "./StyleMixBar";
import { shouldIgnoreCardClick } from "../utils/styleMix";

interface WeeklySkillMetric { avg_sr: number; avg_dan: number; avg_acc: number; avg_ma: number; avg_miss1k: number; count: number; }
interface WeeklyProgressPoint { week_key: string; week_start_ts: number; plays_count: number; attempts_count: number; avg_acc_305: number; avg_sr: number; avg_dan: number; avg_ma_ratio: number; avg_misses_per_1k: number; best_pp: number; skills: Record<string, WeeklySkillMetric>; }
interface MapRetrySummary { beatmap_id: number; beatmapset_id: number; title: string; artist: string; version: string; style: string; rosu_sr: number; attempts_count: number; first_acc: number; best_acc: number; latest_acc: number; first_rate_pct?: number; latest_rate_pct?: number; acc_delta: number; first_misses: number; latest_misses: number; best_pp: number | null; latest_played_at: number; }
interface ProgressReport { total_scores: number; total_passed: number; total_weeks: number; acc_delta: number; sr_delta: number; dan_delta: number; ma_delta: number; total_maps_with_retries: number; improved_maps_count: number; weeks: WeeklyProgressPoint[]; retry_summaries: MapRetrySummary[]; }
interface AttemptRow { score_id: number; played_at: number; passed: boolean; mods_json: string; rate_pct: number; n320: number; n300: number; n200: number; n100: number; n50: number; n_miss: number; acc_305: number; acc_320: number; pp_official: number | null; ma_ratio: number; }
interface MapAttemptHistory { beatmap_id: number; beatmapset_id: number; title: string; artist: string; version: string; attempts: AttemptRow[]; }
interface WeeklyNewItem { beatmap_id: number; beatmapset_id: number; ranked_at: number; status: string; rosu_sr: number; bpm: number; ln_ratio: number; dominant_style: string; drain_sec: number; in_lazer_library: boolean; already_played: boolean; downloaded_now: boolean; dan_label?: string | null; meta: { title: string; artist: string; version: string; creator: string; genre_name: string; language_name: string; tags: string; favourite_count: number; play_count: number; chordjack_score: number; speedjack_score: number; density_profile: number[]; } | null; }
interface WeeklyNewResponse { checked_at: number; from_cache: boolean; window_days: number; comfort_sr: number; sr_min: number; sr_max: number; downloaded_new: number; error: string | null; items: WeeklyNewItem[]; }
interface HeatmapDay { date: string; passed_count: number; total_count: number; avg_acc: number; }
interface SessionAndStreakStats {
  today_date: string; today_total_plays: number; today_passed_plays: number; today_fails: number;
  today_avg_acc: number; today_ma_ratio: number; week_avg_acc: number; acc_delta_vs_week: number;
  fatigue_warning: boolean; fatigue_reason: string;
  current_streak_days: number; best_streak_days: number; total_active_days: number;
  heatmap_days: HeatmapDay[];
}
interface SimilarMapItem { beatmap_id: number; beatmapset_id: number; similarity_pct: number; rosu_sr: number; dan_label?: string | null; bpm: number; ln_percent: number; style_label: string; status: string; title: string; artist: string; version: string; creator: string; total_length: number; already_played: boolean; in_lazer_library: boolean; }

const DOT = " \u00b7 ";
function fmtShortDate(ts: number, lang: string): string {
  if (!ts || ts <= 0) return "-";
  return new Date(ts * 1000).toLocaleDateString(lang === "en" ? "en-US" : "pl-PL", { month: "short", day: "numeric" });
}
function fmtRelativeDays(ts: number, lang: string): string {
  if (!ts || ts <= 0) return "";
  const days = Math.max(0, Math.floor((Date.now() / 1000 - ts) / 86400));
  if (days === 0) return lang === "en" ? "today" : "dzi\u015b";
  if (days === 1) return lang === "en" ? "yesterday" : "wczoraj";
  return lang === "en" ? `${days}d ago` : `${days} dni temu`;
}
function fmtPl(n: number, one: string, few: string, many: string): string {
  if (n === 1) return `1 ${one}`;
  const m10 = n % 10, m100 = n % 100;
  return (m10 >= 2 && m10 <= 4 && !(m100 >= 12 && m100 <= 14)) ? `${n} ${few}` : `${n} ${many}`;
}
const fmtAttempts = (n: number, lang: string) => lang === "en" ? `${n} ${n === 1 ? "attempt" : "attempts"}` : fmtPl(n, "pr\u00f3ba", "pr\u00f3by", "pr\u00f3b");
const fmtMaps = (n: number, lang: string) => lang === "en" ? `${n} ${n === 1 ? "map" : "maps"}` : fmtPl(n, "mapa", "mapy", "map");
const fmtLen = (sec: number) => `${Math.floor(Math.max(0, Math.round(sec)) / 60)}:${String(Math.max(0, Math.round(sec)) % 60).padStart(2, "0")}`;
const fmtSigned = (v: number, digits = 2, suffix = "") => `${v > 0 ? "+" : ""}${v.toFixed(digits)}${suffix}`;

const normStyle = (s?: string) => {
  const v = (s || "").trim().toLowerCase();
  if (v === "jumpstream") return "js";
  if (v === "handstream") return "hs";
  if (v === "chordjack") return "cj";
  return v || "hybrid";
};

const MiniBars: React.FC<{ profile?: number[] }> = ({ profile }) => {
  if (!profile || profile.length === 0) return null;
  const max = Math.max(...profile, 0.01);
  return (
    <div className="sparkline-wrap" style={{ height: 28 }}>
      {profile.slice(0, 40).map((v, i) => {
        const ratio = v / max;
        const h = Math.max(12, Math.round(ratio * 100));
        const background =
          ratio >= 0.72
            ? "linear-gradient(180deg, #f472b6 0%, #c084fc 100%)"
            : ratio >= 0.45
              ? "linear-gradient(180deg, rgba(244, 114, 182, 0.62) 0%, rgba(139, 92, 246, 0.68) 100%)"
              : "linear-gradient(180deg, rgba(167, 139, 250, 0.36) 0%, rgba(139, 92, 246, 0.24) 100%)";
        return <div key={i} style={{ flex: 1, height: `${h}%`, background }} />;
      })}
    </div>
  );
};

const SKILL_FILTERS = ["all", "stream", "js", "hs", "cj", "speedjack", "tech", "ln"] as const;

export const ProgressTab: React.FC<{
  lang: string; liveSyncVersion?: number; onOpenCompare: (id: number) => void; onOpenSimilar: (id: number) => void; onOpenBeatmap: (id: number, title?: string) => void; replayDiag?: ReplayDiagStatus;
}> = ({ lang, liveSyncVersion = 0, onOpenCompare, onOpenSimilar, onOpenBeatmap, replayDiag }) => {
  const [report, setReport] = useState<ProgressReport | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [metric, setMetric] = useState<"acc" | "dan" | "ma" | "miss">("acc");
  const [skillFilter, setSkillFilter] = useState<string>("all");
  const [hoverIdx, setHoverIdx] = useState<number | null>(null);
  const [sessionStats, setSessionStats] = useState<SessionAndStreakStats | null>(null);

  const loadReport = useCallback(async () => {
    setLoading(true); setError(null);
    try { setReport(await invoke<ProgressReport>("get_progress_report")); }
    catch (e) { setError(typeof e === "string" ? e : "Error loading progress"); }
    finally { setLoading(false); }
  }, []);
  useEffect(() => { void loadReport(); }, [loadReport]);
  useEffect(() => {
    invoke<SessionAndStreakStats>("get_session_and_streak_stats").then(setSessionStats).catch(() => {});
    if (liveSyncVersion > 0) {
      invoke<ProgressReport>("get_progress_report").then(setReport).catch(() => {});
    }
  }, [liveSyncVersion]);

  const series = useMemo(() => {
    if (!report) return [];
    return report.weeks.map((w) => {
      let val = 0, cnt = w.plays_count;
      if (skillFilter !== "all") {
        const sk = w.skills[skillFilter];
        if (!sk || sk.count === 0) return null;
        val = metric === "acc" ? sk.avg_acc : metric === "dan" ? (sk.avg_dan > 0 ? sk.avg_dan : sk.avg_sr) : metric === "ma" ? sk.avg_ma : sk.avg_miss1k;
        cnt = sk.count;
      } else {
        val = metric === "acc" ? w.avg_acc_305 : metric === "dan" ? (w.avg_dan > 0 ? w.avg_dan : w.avg_sr) : metric === "ma" ? w.avg_ma_ratio : w.avg_misses_per_1k;
      }
      return { w, val, cnt };
    }).filter((x): x is { w: WeeklyProgressPoint; val: number; cnt: number } => x !== null && (metric === "miss" || x.val > 0));
  }, [report, metric, skillFilter]);

  const chart = useMemo(() => {
    const W = 760, H = 220, padL = 50, padR = 26, padT = 18, padB = 34;
    if (series.length === 0) return null;
    const vals = series.map((s) => s.val);
    let minV = Math.min(...vals), maxV = Math.max(...vals);
    if (Math.abs(maxV - minV) < 0.05) { minV -= 0.5; maxV += 0.5; }
    else { const m = (maxV - minV) * 0.16; minV -= m; maxV += m; }
    minV = Math.max(0, minV);
    if (metric === "acc") { maxV = Math.min(100.0, maxV); if (maxV <= minV) minV = Math.max(0, maxV - 1.0); }
    const xOf = (i: number) => series.length === 1 ? (padL + W - padR) / 2 : padL + (i / (series.length - 1)) * (W - padL - padR);
    const yOf = (v: number) => padT + (1 - (v - minV) / Math.max(0.01, maxV - minV)) * (H - padT - padB);
    const pts = series.map((s, i) => ({ x: xOf(i), y: yOf(s.val), ...s }));
    const poly = pts.map((p) => `${p.x.toFixed(1)},${p.y.toFixed(1)}`).join(" ");
    let trend: { x1: number; y1: number; x2: number; y2: number } | null = null;
    if (pts.length >= 3) {
      const n = pts.length, sx = pts.reduce((a, _, i) => a + i, 0), sy = pts.reduce((a, p) => a + p.val, 0);
      const sxy = pts.reduce((a, p, i) => a + i * p.val, 0), sxx = pts.reduce((a, _, i) => a + i * i, 0), denom = n * sxx - sx * sx;
      if (Math.abs(denom) > 1e-9) {
        const slope = (n * sxy - sx * sy) / denom, intercept = (sy - slope * sx) / n;
        trend = { x1: pts[0].x, y1: yOf(Math.max(minV, Math.min(maxV, intercept))), x2: pts[n - 1].x, y2: yOf(Math.max(minV, Math.min(maxV, intercept + slope * (n - 1)))) };
      }
    }
    const labelIdxs: number[] = [];
    let lastX = -999; const endX = pts[pts.length - 1].x;
    for (let i = 0; i < pts.length; i++) {
      if (i === pts.length - 1 || (pts[i].x - lastX >= 78 && endX - pts[i].x >= 68)) { labelIdxs.push(i); lastX = pts[i].x; }
    }
    return { W, H, padL, padR, padT, padB, minV, maxV, pts, poly, trend, labelIdxs };
  }, [series, metric]);

  const color = metric === "acc" ? "#4ade80" : metric === "dan" ? "#f472b6" : metric === "ma" ? "#38bdf8" : "#fb923c";
  const unit = metric === "acc" ? "%" : metric === "dan" ? " Dan" : metric === "ma" ? "x" : "/1k";
  const metricHint = metric === "acc"
    ? (lang === "en" ? "Average accuracy of your passed maps each week. Higher = better." : "\u015arednia celno\u015b\u0107 Twoich uko\u0144czonych map w tygodniu. Wy\u017cej = lepiej (im bli\u017cej 100%, tym lepiej).")
    : metric === "dan"
      ? (lang === "en" ? "Average dan-calc difficulty level (10 = 10th, 11 = Alpha/Yoake). Lower just means lighter picks." : "\u015aredni poziom Dan (silnik dan-calc: 10 = 10th, 11 = Alpha/Yoake). Ni\u017cszy wynik oznacza po prostu l\u017cejsze mapy (np. rozgrzewki)!")
      : metric === "ma"
        ? (lang === "en" ? "How many perfect 320s you hit per one 300. Higher = cleaner timing." : "Ile idealnych 320 trafiasz na jedno zwyk\u0142e 300. Wy\u017cej = dok\u0142adniejsze wyczucie rytmu!")
        : (lang === "en" ? "Average misses per 1000 notes. Lower = cleaner runs." : "\u015arednia liczba miss\u00f3w na ka\u017cde 1000 nut. Ni\u017cej = mniej b\u0142\u0119d\u00f3w.");

  if (loading) return <div className="warmup-bar" style={{ justifyContent: "center", padding: 32, gap: 10 }}><Loader2 size={18} style={{ animation: "spin 1s linear infinite" }} /><span>{lang === "en" ? "Analyzing weekly progress..." : "Analizuj\u0119 Tw\u00f3j tygodniowy post\u0119p..."}</span></div>;
  if (error || !report) return <div className="warmup-bar" style={{ justifyContent: "space-between" }}><span>{error || (lang === "en" ? "No data" : "Brak danych")}</span><button type="button" className="btn-secondary" onClick={() => void loadReport()}><RefreshCw size={14} /> {lang === "en" ? "Retry" : "Pon\u00f3w"}</button></div>;

  const improving = report.acc_delta >= 0 || report.ma_delta >= 0.05;
  const verdict = report.total_weeks < 2
    ? (lang === "en" ? "Keep playing across a couple of weeks to unlock trend verdict!" : "Graj dalej przez kilka tygodni, \u017ceby zobaczy\u0107 pe\u0142ny trend!")
    : report.acc_delta >= 0.1 && report.ma_delta >= 0.05
      ? (lang === "en" ? `You're improving! Accuracy up (${fmtSigned(report.acc_delta, 2, "%")}) and cleaner hits (${fmtSigned(report.ma_delta, 2)} more 320s per 300).` : `Jest progres! Ostatnio trafiasz dok\u0142adniej (${fmtSigned(report.acc_delta, 2, "%")} celno\u015bci) i czy\u015bciej (${fmtSigned(report.ma_delta, 2)} wi\u0119cej idealnych 320 na ka\u017cde 300).`)
      : report.acc_delta >= 0
        ? (lang === "en" ? `Solid progress! Accuracy up (${fmtSigned(report.acc_delta, 2, "%")}) vs earlier weeks.` : `Dobra robota! Twoja celno\u015b\u0107 posz\u0142a w g\u00f3r\u0119 (${fmtSigned(report.acc_delta, 2, "%")}) wzgl\u0119dem wcze\u015bniejszych tygodni.`)
        : (lang === "en" ? `Tougher sessions lately (${fmtSigned(report.acc_delta, 2, "%")} acc). Look at the dashed trend line!` : `Ostatnio nieco trudniejsze sesje (${fmtSigned(report.acc_delta, 2, "%")} celno\u015bci). Patrz na ca\u0142\u0105 lini\u0119 trendu, nie na jeden gorszy tydzie\u0144!`);
  const activePoint = hoverIdx !== null && chart ? chart.pts[hoverIdx] : null;
  const shownDiffDelta = report.dan_delta !== 0 ? report.dan_delta : report.sr_delta;
  const shownDiffUnit = report.dan_delta !== 0 ? " Dan" : "\u2605";

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 14 }}>
      {sessionStats && (
        <div style={{ background: "rgba(255,255,255,0.03)", border: "1px solid rgba(255,255,255,0.08)", borderRadius: 14, padding: 16, display: "flex", flexDirection: "column", gap: 14, height: "auto", minHeight: 0 }}>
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
          <div style={{ display: "flex", flexWrap: "wrap", gap: 18, alignItems: "center", justifyContent: "space-between" }}>
            <div style={{ flex: "1 1 340px", minWidth: 260, display: "grid", gridTemplateColumns: "repeat(2, minmax(0, 1fr))", gap: 10, alignContent: "start" }}>
              <div style={{ padding: "11px 14px", borderRadius: 10, background: "rgba(255,255,255,0.035)", border: "1px solid rgba(255,255,255,0.07)", display: "flex", flexDirection: "column", gap: 2, minHeight: 0, height: "auto" }}>
                <div style={{ fontSize: 11, color: "var(--text-muted)" }}>{lang === "en" ? "Cleared today" : "Uko\u0144czone dzi\u015b"}</div>
                <strong style={{ fontSize: 20, color: "#4ade80" }}>{sessionStats.today_passed_plays}</strong>
                <div style={{ fontSize: 11, color: "var(--text-dim)" }}>{lang === "en" ? `${sessionStats.today_fails} fails ignored` : `${sessionStats.today_fails} faili pomini\u0119tych`}</div>
              </div>
              <div style={{ padding: "11px 14px", borderRadius: 10, background: "rgba(255,255,255,0.035)", border: "1px solid rgba(255,255,255,0.07)", display: "flex", flexDirection: "column", gap: 2, minHeight: 0, height: "auto" }}>
                <div style={{ fontSize: 11, color: "var(--text-muted)" }}>{lang === "en" ? "Today's accuracy" : "Celno\u015b\u0107 dzi\u015b"}</div>
                <strong style={{ fontSize: 20 }}>{sessionStats.today_avg_acc > 0 ? `${sessionStats.today_avg_acc.toFixed(2)}%` : "-"}</strong>
                <div style={{ fontSize: 11, color: sessionStats.today_avg_acc > 0 && sessionStats.week_avg_acc > 0 ? (sessionStats.acc_delta_vs_week >= 0 ? "#4ade80" : "#f87171") : "var(--text-dim)" }}>
                  {sessionStats.today_avg_acc > 0 && sessionStats.week_avg_acc > 0
                    ? `${fmtSigned(sessionStats.acc_delta_vs_week, 2, "%")} vs 7d`
                    : sessionStats.week_avg_acc > 0
                      ? (lang === "en" ? `7d avg: ${sessionStats.week_avg_acc.toFixed(2)}%` : `\u015br. 7d: ${sessionStats.week_avg_acc.toFixed(2)}%`)
                      : (lang === "en" ? "no 7d baseline" : "brak bazy 7 dni")}
                </div>
              </div>
              <div style={{ padding: "11px 14px", borderRadius: 10, background: "rgba(255,255,255,0.035)", border: "1px solid rgba(255,255,255,0.07)", display: "flex", flexDirection: "column", gap: 2, minHeight: 0, height: "auto" }}>
                <div style={{ fontSize: 11, color: "var(--text-muted)" }}>{lang === "en" ? "Today's timing" : "Czysto\u015b\u0107 (320:300)"}</div>
                <strong style={{ fontSize: 20, color: "#38bdf8" }}>{sessionStats.today_ma_ratio > 0 ? `${sessionStats.today_ma_ratio.toFixed(2)}x` : "-"}</strong>
                <div style={{ fontSize: 11, color: "var(--text-dim)" }}>{lang === "en" ? "320 per one 300" : "320 na jedno 300"}</div>
              </div>
              <div style={{ padding: "11px 14px", borderRadius: 10, background: "rgba(255,255,255,0.035)", border: "1px solid rgba(255,255,255,0.07)", display: "flex", flexDirection: "column", gap: 2, minHeight: 0, height: "auto" }}>
                <div style={{ fontSize: 11, color: "var(--text-muted)" }}>{lang === "en" ? "Daily streak" : "Seria dni"}</div>
                <strong style={{ fontSize: 20, color: "#f472b6" }}>{sessionStats.current_streak_days}d</strong>
                <div style={{ fontSize: 11, color: "var(--text-dim)" }}>{lang === "en" ? `record ${sessionStats.best_streak_days}d` : `rekord ${sessionStats.best_streak_days}d`}</div>
              </div>
            </div>
            <div style={{ flex: "0 0 auto", display: "flex", flexDirection: "column", gap: 7, padding: "12px 14px", borderRadius: 12, background: "rgba(255,255,255,0.025)", border: "1px solid rgba(255,255,255,0.07)" }}>
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 12, fontSize: 11.5, color: "var(--text-muted)" }}>
                <span>{lang === "en" ? "Last 12 weeks" : "Ostatnie 12 tygodni"}</span>
                <span>{lang === "en" ? "Cleared maps" : "Uko\u0144czone mapy"}</span>
              </div>
              <div style={{ display: "grid", gridTemplateColumns: "repeat(12, 16px)", gridTemplateRows: "repeat(7, 16px)", gridAutoFlow: "column", gap: 5 }}>
                {sessionStats.heatmap_days.map((d) => {
                  const c = d.passed_count;
                  const bg = c === 0 ? "rgba(255,255,255,0.06)" : c <= 2 ? "rgba(168,85,247,0.40)" : c <= 5 ? "rgba(244,114,182,0.60)" : c <= 10 ? "rgba(244,114,182,0.85)" : "#4ade80";
                  return (
                    <div
                      key={d.date}
                      title={`${d.date}${DOT}${d.passed_count} ${lang === "en" ? "cleared" : "uko\u0144czonych"}${d.avg_acc > 0 ? `${DOT}${d.avg_acc.toFixed(1)}%` : ""}`}
                      style={{ borderRadius: 4, background: bg, border: d.date === sessionStats.today_date ? "1.5px solid #fff" : "1px solid rgba(255,255,255,0.05)" }}
                    />
                  );
                })}
              </div>
              <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", fontSize: 10.5, color: "var(--text-dim)" }}>
                <span>{lang === "en" ? "12w ago" : "12 tyg. temu"}</span>
                <div style={{ display: "flex", alignItems: "center", gap: 4 }}>
                  <span>{lang === "en" ? "Less" : "Mniej"}</span>
                  {["rgba(255,255,255,0.06)", "rgba(168,85,247,0.40)", "rgba(244,114,182,0.60)", "rgba(244,114,182,0.85)", "#4ade80"].map((col, idx) => (
                    <span key={idx} style={{ width: 10, height: 10, borderRadius: 2, background: col, display: "inline-block" }} />
                  ))}
                  <span>{lang === "en" ? "More" : "Wi\u0119cej"}</span>
                </div>
                <span>{lang === "en" ? "Today" : "Dzi\u015b"}</span>
              </div>
            </div>
          </div>
        </div>
      )}

      <div className="warmup-bar" style={{ justifyContent: "flex-start", gap: 12, padding: "13px 16px", borderColor: improving ? "rgba(74,222,128,0.35)" : "rgba(255,255,255,0.12)", background: improving ? "rgba(74,222,128,0.07)" : undefined }}>
        <Activity size={18} color={improving ? "#4ade80" : "#a855f7"} style={{ flexShrink: 0 }} />
        <div style={{ fontSize: 13.5, lineHeight: 1.4 }}><strong>{lang === "en" ? "Summary:" : "Podsumowanie:"}</strong> {verdict}</div>
      </div>

      <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(150px, 1fr))", gap: 10 }}>
        <div className="warmup-bar" style={{ flexDirection: "column", alignItems: "flex-start", gap: 2, padding: "12px 14px" }}><span style={{ fontSize: 11, color: "var(--text-muted)" }}>{lang === "en" ? "Passed plays" : "Zapisane gry"}</span><strong style={{ fontSize: 20 }}>{report.total_passed}</strong><span style={{ fontSize: 11, color: "var(--text-dim)" }}>{lang === "en" ? `from ${report.total_weeks} weeks` : `z ${report.total_weeks} tygodni`}</span></div>
        <div className="warmup-bar" style={{ flexDirection: "column", alignItems: "flex-start", gap: 2, padding: "12px 14px" }}><span style={{ fontSize: 11, color: "var(--text-muted)" }}>{lang === "en" ? "Accuracy (Acc)" : "Celno\u015b\u0107 (Acc)"}</span><strong style={{ fontSize: 20, color: report.acc_delta >= 0 ? "#4ade80" : "#f87171" }}>{fmtSigned(report.acc_delta, 2, "%")} {report.acc_delta >= 0 ? "\u2191" : "\u2193"}</strong><span style={{ fontSize: 11, color: "var(--text-dim)" }}>{lang === "en" ? "recent vs earlier" : "ostatnio vs wcze\u015bniej"}</span></div>
        <div className="warmup-bar" style={{ flexDirection: "column", alignItems: "flex-start", gap: 2, padding: "12px 14px" }}><span style={{ fontSize: 11, color: "var(--text-muted)" }}>{lang === "en" ? "Timing (320 vs 300)" : "Czysto\u015b\u0107 (320 vs 300)"}</span><strong style={{ fontSize: 20, color: report.ma_delta >= 0 ? "#38bdf8" : "#f87171" }}>{fmtSigned(report.ma_delta, 2, "")} {report.ma_delta >= 0 ? "\u2191" : "\u2193"}</strong><span style={{ fontSize: 11, color: "var(--text-dim)" }}>{lang === "en" ? "more 320s per 300" : "wi\u0119cej 320 na jedno 300"}</span></div>
        <div className="warmup-bar" style={{ flexDirection: "column", alignItems: "flex-start", gap: 2, padding: "12px 14px" }}><span style={{ fontSize: 11, color: "var(--text-muted)" }}>{lang === "en" ? "Avg Dan level" : "\u015aredni poziom Dan"}</span><strong style={{ fontSize: 20, color: "#e9d5ff" }}>{fmtSigned(shownDiffDelta, 2, shownDiffUnit)}</strong><span style={{ fontSize: 11, color: "var(--text-dim)" }}>{lang === "en" ? "recent vs earlier (avg)" : "ostatnio vs wcze\u015bniej (\u015br.)"}</span></div>
        <div className="warmup-bar" style={{ flexDirection: "column", alignItems: "flex-start", gap: 2, padding: "12px 14px" }}><span style={{ fontSize: 11, color: "var(--text-muted)" }}>{lang === "en" ? "Improved replays" : "Poprawione mapy"}</span><strong style={{ fontSize: 20, color: "#c084fc" }}>{report.improved_maps_count} {lang === "en" ? "of" : "z"} {report.total_maps_with_retries}</strong><span style={{ fontSize: 11, color: "var(--text-dim)" }}>{lang === "en" ? "better on retry" : "lepszy wynik za 2. razem"}</span></div>
      </div>

      <div className="warmup-bar" style={{ flexDirection: "column", alignItems: "stretch", gap: 10, padding: 16 }}>
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 10 }}>
          <strong style={{ fontSize: 15 }}>{lang === "en" ? "Weekly chart" : "Wykres tydzie\u0144 po tygodniu"}</strong>
          <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
            {([["acc", lang === "en" ? "Accuracy %" : "Celno\u015b\u0107 %"], ["ma", lang === "en" ? "Timing (320:300)" : "Czysto\u015b\u0107 (320:300)"], ["dan", lang === "en" ? "Level (Dan)" : "Poziom (Dan)"], ["miss", lang === "en" ? "Miss / 1000" : "Missy / 1000"]] as const).map(([id, lbl]) => (
              <button key={id} type="button" className={metric === id ? "btn-primary" : "btn-secondary"} style={{ padding: "5px 10px", fontSize: 12 }} onClick={() => { setMetric(id); setHoverIdx(null); }}>{lbl}</button>
            ))}
          </div>
        </div>
        <div style={{ display: "flex", gap: 6, flexWrap: "wrap" }}>
          {SKILL_FILTERS.map((sk) => (
            <button key={sk} type="button" className={skillFilter === sk ? "btn-primary" : "btn-secondary"} style={{ padding: "3px 9px", fontSize: 11 }} onClick={() => { setSkillFilter(sk); setHoverIdx(null); }}>
              {sk === "all" ? (lang === "en" ? "All styles" : "Wszystkie style") : sk.toUpperCase()}
            </button>
          ))}
        </div>
        {chart ? (
          <div style={{ position: "relative", width: "100%" }}>
            <svg viewBox={`0 0 ${chart.W} ${chart.H}`} style={{ width: "100%", maxHeight: 240, display: "block" }}>
              {[0, 0.25, 0.5, 0.75, 1].map((frac) => {
                const y = chart.padT + frac * (chart.H - chart.padT - chart.padB);
                const val = chart.maxV - frac * (chart.maxV - chart.minV);
                return <g key={frac}><line x1={chart.padL} x2={chart.W - chart.padR} y1={y} y2={y} stroke="rgba(255,255,255,0.08)" strokeDasharray="3,4" /><text x={chart.padL - 8} y={y + 4} textAnchor="end" fontSize={10} fill="rgba(255,255,255,0.45)">{val.toFixed(metric === "miss" || metric === "acc" ? 1 : 2)}</text></g>;
              })}
              {chart.trend && <line x1={chart.trend.x1} y1={chart.trend.y1} x2={chart.trend.x2} y2={chart.trend.y2} stroke={color} strokeOpacity={0.38} strokeWidth={2} strokeDasharray="6,6" />}
              <polyline fill="none" stroke={color} strokeWidth={2.5} strokeLinejoin="round" strokeLinecap="round" points={chart.poly} />
              {chart.pts.map((p, i) => {
                const stripW = chart.pts.length > 1 ? (chart.W - chart.padL - chart.padR) / (chart.pts.length - 1) : 60;
                return (
                  <g key={p.w.week_key} style={{ cursor: "pointer" }} onMouseEnter={() => setHoverIdx(i)} onMouseLeave={() => setHoverIdx(null)}>
                    <rect x={p.x - stripW / 2} y={chart.padT} width={stripW} height={chart.H - chart.padT - chart.padB} fill="transparent" />
                    {hoverIdx === i && <line x1={p.x} x2={p.x} y1={chart.padT} y2={chart.H - chart.padB} stroke="rgba(255,255,255,0.18)" />}
                    <circle cx={p.x} cy={p.y} r={hoverIdx === i ? 6 : 3.8} fill={color} stroke="#14121d" strokeWidth={2} />
                    {chart.labelIdxs.includes(i) && <text x={p.x} y={chart.H - 10} textAnchor="middle" fontSize={10.5} fill="rgba(255,255,255,0.55)">{fmtShortDate(p.w.week_start_ts, lang)}</text>}
                  </g>
                );
              })}
            </svg>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8, marginTop: 6, fontSize: 12, color: "var(--text-muted)" }}>
              <span>{metricHint}</span>
              {activePoint ? (
                <span style={{ padding: "3px 10px", borderRadius: 8, background: "rgba(255,255,255,0.08)", color: "#fff" }}>
                  <strong>{fmtShortDate(activePoint.w.week_start_ts, lang)}:</strong> <span style={{ color, fontWeight: 700 }}>{activePoint.val.toFixed(2)}{unit}</span>{DOT}{activePoint.cnt} {lang === "en" ? "plays" : "gier"}{activePoint.w.best_pp > 0 ? `${DOT}best ${activePoint.w.best_pp.toFixed(0)}pp` : ""}
                </span>
              ) : (
                <span style={{ fontSize: 11, color: "var(--text-dim)" }}>{lang === "en" ? "Hover any week for details - dashed line = trend" : "Najed\u017a na wykres po szczeg\u00f3\u0142y - przerywana linia = trend"}</span>
              )}
            </div>
          </div>
        ) : <div style={{ padding: 24, textAlign: "center", color: "var(--text-muted)", fontSize: 13 }}>{lang === "en" ? "Not enough passed plays for this filter yet." : "Za ma\u0142o uko\u0144czonych gier dla tego filtra."}</div>}
      </div>

      <div className="warmup-bar" style={{ flexDirection: "column", alignItems: "stretch", gap: 10, padding: 16 }}>
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
          <strong style={{ fontSize: 15 }}>{lang === "en" ? "Before \u2192 Now (replayed maps)" : "Przed \u2192 Teraz (mapy grane wi\u0119cej ni\u017c raz)"}</strong>
          <span style={{ fontSize: 12, color: "var(--text-muted)" }}>{fmtMaps(report.total_maps_with_retries, lang)}</span>
        </div>
        {report.retry_summaries.length === 0 ? (
          <div style={{ padding: 18, textAlign: "center", color: "var(--text-muted)", fontSize: 13 }}>{lang === "en" ? "Replay a map you already played to unlock Before \u2192 Now!" : "Zagraj ponownie map\u0119, kt\u00f3r\u0105 ju\u017c gra\u0142e\u015b, aby zobaczy\u0107 por\u00f3wnanie Przed \u2192 Teraz!"}</div>
        ) : (
          <div style={{ display: "flex", flexDirection: "column", gap: 8 }}>
            {report.retry_summaries.slice(0, 30).map((r) => (
              <div key={r.beatmap_id} style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 10, flexWrap: "wrap", padding: "10px 12px", borderRadius: 10, background: "rgba(255,255,255,0.035)", border: "1px solid rgba(255,255,255,0.07)" }}>
                <div style={{ display: "flex", alignItems: "center", gap: 10, minWidth: 200, flex: 1 }}>
                  <MiniAudioPreview beatmapsetId={r.beatmapset_id} compact />
                  <div style={{ minWidth: 0 }}>
                    <div style={{ fontWeight: 600, fontSize: 13, overflow: "hidden", textOverflow: "ellipsis", whiteSpace: "nowrap" }}>{r.title}</div>
                    <div style={{ fontSize: 11.5, color: "var(--text-muted)" }}>{`${r.artist}${DOT}[${r.version}]${DOT}\u2605${r.rosu_sr.toFixed(2)}${DOT}${fmtAttempts(r.attempts_count, lang)}${r.first_misses !== r.latest_misses ? `${DOT}miss: ${r.first_misses} \u2192 ${r.latest_misses}` : ""}`}</div>
                  </div>
                </div>
                <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                  <span style={{ fontSize: 12.5, color: "var(--text-muted)" }}>{r.first_acc.toFixed(2)}%{r.first_rate_pct && r.first_rate_pct !== 100 ? ` (${(r.first_rate_pct / 100).toFixed(2)}x)` : ""}</span><ArrowRight size={13} color="var(--text-dim)" /><strong style={{ fontSize: 13 }}>{r.latest_acc.toFixed(2)}%{r.latest_rate_pct && r.latest_rate_pct !== 100 ? ` (${(r.latest_rate_pct / 100).toFixed(2)}x)` : (r.first_rate_pct && r.first_rate_pct !== 100 ? " (1.00x)" : "")}</strong>
                  <span className="badge" style={{ background: r.acc_delta >= 0 ? "rgba(74,222,128,0.16)" : "rgba(248,113,113,0.16)", color: r.acc_delta >= 0 ? "#4ade80" : "#f87171" }}>{fmtSigned(r.acc_delta, 2, "%")}</span>
                  <button type="button" className="btn-secondary" style={{ padding: "5px 9px", fontSize: 11.5 }} onClick={() => onOpenCompare(r.beatmap_id)}>{lang === "en" ? "Compare" : "Por\u00f3wnaj"}</button>
                  <button type="button" className="btn-secondary" style={{ padding: "5px 9px", fontSize: 11.5 }} onClick={() => onOpenSimilar(r.beatmap_id)}>{lang === "en" ? "Similar" : "Podobne"}</button>
                  <button type="button" className="btn-primary" style={{ padding: "5px 9px", fontSize: 11.5 }} onClick={() => onOpenBeatmap(r.beatmap_id, r.title)}><ExternalLink size={12} /></button>
                </div>
              </div>
            ))}
          </div>
        )}
      </div>
      <ReplayDiagnosticsPanel lang={lang} diagStatus={replayDiag} />
    </div>
  );
};

export interface QueueCardSeed {
  beatmap_id: number;
  beatmapset_id: number;
  status: string;
  sr: number;
  bpm: number;
  drain_sec: number;
  ln_ratio: number;
  style: string;
  rate_pct?: number;
  in_lazer_library?: boolean;
  peer_count?: number;
  direct: {
    title: string;
    artist: string;
    version: string;
    creator: string;
    genre_name: string;
    language_name: string;
    tags: string;
    favourite_count: number;
    play_count: number;
    chordjack_score: number;
    speedjack_score: number;
    density_profile: number[];
  };
}

export const WeeklyNewTab: React.FC<{
  lang: string; openingMapIds: Record<number, boolean>; queueIds: Set<number>; playedBeatmapIds: Set<number>; playedIdsLoaded: boolean; openedIds?: Set<number>;
  onOpenBeatmap: (id: number, title?: string) => void; replayDiag?: ReplayDiagStatus; onOpenSimilar: (id: number) => void; onOpenDetails?: (id: number, ratePct?: number, title?: string) => void; onToggleQueueById: (id: number, seed?: QueueCardSeed) => void; onNotify: (m: string, t?: "info" | "success" | "error") => void;
}> = ({ lang, openingMapIds, queueIds, playedBeatmapIds, playedIdsLoaded, openedIds, onOpenBeatmap, onOpenSimilar, onOpenDetails, onToggleQueueById, onNotify }) => {
  const [days, setDays] = useState<number>(7);
  const [onlyUnplayed, setOnlyUnplayed] = useState<boolean>(true);
  const [showAllDiffs, setShowAllDiffs] = useState<boolean>(false);
  const [resp, setResp] = useState<WeeklyNewResponse | null>(null);
  const [loading, setLoading] = useState<boolean>(true);

  const runSync = useCallback(async (daysArg: number, force: boolean) => {
    setLoading(true);
    try {
      const r = await invoke<WeeklyNewResponse>("sync_weekly_new_maps", { days: daysArg, force });
      setResp(r);
      if (r.downloaded_new > 0) onNotify(lang === "en" ? `Downloaded ${r.downloaded_new} new 4K maps from this week!` : `Pobrano ${r.downloaded_new} nowych map 4K z tego tygodnia!`, "success");
      else if (r.error && r.items.length === 0) onNotify(r.error, "error");
    } catch (e) { onNotify(typeof e === "string" ? e : "Weekly sync failed", "error"); }
    finally { setLoading(false); }
  }, [lang, onNotify]);

  useEffect(() => { void runSync(days, false); }, [days, runSync]);

  const visible = useMemo(() => {
    if (!resp) return [];
    const base = onlyUnplayed ? resp.items.filter((x) => !(playedIdsLoaded ? playedBeatmapIds.has(x.beatmap_id) : x.already_played)) : resp.items;
    if (showAllDiffs) return base;
    const bestBySet = new Map<number, WeeklyNewItem>();
    for (const item of base) {
      const prev = bestBySet.get(item.beatmapset_id);
      if (!prev || Math.abs(item.rosu_sr - resp.comfort_sr) < Math.abs(prev.rosu_sr - resp.comfort_sr)) bestBySet.set(item.beatmapset_id, item);
    }
    return Array.from(bestBySet.values()).sort((a, b) => b.ranked_at - a.ranked_at);
  }, [resp, onlyUnplayed, showAllDiffs, playedBeatmapIds, playedIdsLoaded]);

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
      <div className="warmup-bar" style={{ justifyContent: "space-between", flexWrap: "wrap", gap: 10 }}>
        <div style={{ display: "flex", alignItems: "center", gap: 10, flexWrap: "wrap" }}>
          <Calendar size={17} color="#f472b6" />
          <div>
            <strong style={{ fontSize: 15 }}>{lang === "en" ? "New for you this week" : "Nowe dla Ciebie w tym tygodniu"}</strong>
            <div style={{ fontSize: 11.5, color: "var(--text-muted)" }}>
              {loading ? (lang === "en" ? `Checking osu! API & auto-downloading new 4K .osu files (${days}d)...` : `Sprawdzam nowe mapy z ostatnich ${days} dni i pobieram brakuj\u0105ce .osu...`) : resp ? (lang === "en" ? `Range: ${resp.sr_min.toFixed(2)}-${resp.sr_max.toFixed(2)}\u2605${DOT}Last ${resp.window_days}d${DOT}${fmtMaps(visible.length, lang)}` : `Zakres: ${resp.sr_min.toFixed(2)}-${resp.sr_max.toFixed(2)}\u2605${DOT}Ostatnie ${resp.window_days} dni${DOT}${fmtMaps(visible.length, lang)}`) : ""}
            </div>
          </div>
        </div>
        <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
          <button type="button" className={(!loading && resp?.window_days ? resp.window_days : days) === 7 ? "btn-primary" : "btn-secondary"} style={{ padding: "5px 10px", fontSize: 12 }} onClick={() => { setDays(7); if (days === 7 && resp?.window_days !== 7) void runSync(7, true); }}>7 {lang === "en" ? "days" : "dni"}</button>
          <button type="button" className={(!loading && resp?.window_days ? resp.window_days : days) === 14 ? "btn-primary" : "btn-secondary"} style={{ padding: "5px 10px", fontSize: 12 }} onClick={() => { setDays(14); if (days === 14 && resp?.window_days !== 14) void runSync(14, true); }}>14 {lang === "en" ? "days" : "dni"}</button>
          <label style={{ display: "flex", alignItems: "center", gap: 5, fontSize: 12, color: "var(--text-muted)", cursor: "pointer" }}><input type="checkbox" className="dark-checkbox" checked={onlyUnplayed} onChange={(e) => setOnlyUnplayed(e.target.checked)} />{lang === "en" ? "Unplayed" : "Tylko niegrane"}</label>
          <label style={{ display: "flex", alignItems: "center", gap: 5, fontSize: 12, color: "var(--text-muted)", cursor: "pointer" }}><input type="checkbox" className="dark-checkbox" checked={showAllDiffs} onChange={(e) => setShowAllDiffs(e.target.checked)} />{lang === "en" ? "All diffs" : "Wszystkie diffy"}</label>
          <button type="button" className="btn-secondary" disabled={loading} onClick={() => void runSync(days, true)}>{loading ? <Loader2 size={14} style={{ animation: "spin 1s linear infinite" }} /> : <RefreshCw size={14} />}{lang === "en" ? "Check now" : "Sprawd\u017a teraz"}</button>
        </div>
      </div>
      {resp?.error && <div className="warmup-bar" style={{ borderColor: "rgba(248,113,113,0.45)", color: "#fca5a5", fontSize: 12.5 }}>{resp.error}</div>}
      {!loading && visible.length === 0 ? (
        <div className="warmup-bar" style={{ justifyContent: "center", padding: 32, color: "var(--text-muted)" }}>{lang === "en" ? "No newly ranked 4K maps matched your window yet. Try 14 days!" : "Brak nowych map 4K w Twoim zakresie. Spr\u00f3buj prze\u0142\u0105czy\u0107 na 14 dni!"}</div>
      ) : (
        <div className="cards-grid">
          {visible.map((item) => {
            const title = item.meta?.title || `Beatmap #${item.beatmap_id}`, inQueue = queueIds.has(item.beatmap_id);
            const isPlayed = playedIdsLoaded ? playedBeatmapIds.has(item.beatmap_id) : item.already_played;
            const isInLazer = Boolean(item.in_lazer_library || openedIds?.has(item.beatmap_id));
            const cover = item.beatmapset_id > 0 ? `https://assets.ppy.sh/beatmaps/${item.beatmapset_id}/covers/card@2x.jpg` : "";
            return (
              <div
                key={item.beatmap_id}
                className={`map-card ${onOpenDetails ? "is-clickable" : ""}`}
                style={{ position: "relative", overflow: "hidden", padding: 14, display: "flex", flexDirection: "column", gap: 8, borderRadius: 12, border: "1px solid rgba(255,255,255,0.09)" }}
                onClick={onOpenDetails ? (e) => { if (shouldIgnoreCardClick(e)) return; onOpenDetails(item.beatmap_id, 100, title); } : undefined}
              >
                {cover && (<><img src={cover} alt="" loading="lazy" onError={(e) => { (e.currentTarget as HTMLImageElement).style.display = "none"; }} style={{ position: "absolute", inset: 0, width: "100%", height: "100%", objectFit: "cover", opacity: 0.18, pointerEvents: "none" }} /><div style={{ position: "absolute", inset: 0, background: "linear-gradient(180deg, rgba(20,18,29,0.58) 0%, rgba(20,18,29,0.92) 72%)", pointerEvents: "none" }} /></>)}
                <div style={{ position: "relative", display: "flex", flexDirection: "column", gap: 8, flex: 1 }}>
                  <div style={{ display: "flex", gap: 6, flexWrap: "wrap", alignItems: "center" }}>
                    {isPlayed ? <span className="badge done">{"\u2713"} {lang === "en" ? "Cleared" : "Uko\u0144czone"}</span> : isInLazer ? <span className="badge done" title={lang === "en" ? "Already in your osu!lazer library" : "Mapa jest ju\u017c w bibliotece osu!lazer"}>{"\u2713"} {lang === "en" ? "Downloaded" : "Pobrana"}</span> : <span className="badge new">{lang === "en" ? "NEW" : "NOWA"}</span>}
                    {item.dan_label && <span className="badge">{item.dan_label}</span>}
                    <span className="badge">{item.status ? item.status[0].toUpperCase() + item.status.slice(1) : ""}</span>
                    {item.ranked_at > 0 && <span className="badge">{fmtRelativeDays(item.ranked_at, lang)}</span>}
                    {item.drain_sec >= 270 && <span className="badge push">{lang === "en" ? "Marathon" : "Maraton"}</span>}
                    {item.downloaded_now && !isInLazer && <span className="badge" style={{ color: "#cbd5e1", background: "rgba(148,163,184,0.12)", borderColor: "rgba(148,163,184,0.28)" }} title={lang === "en" ? "Map is in the app catalog for analysis (.osu cached) — click Open in osu! to download into osu!lazer" : "Mapa jest w katalogu aplikacji do analizy (plik .osu w cache) \u2014 kliknij Otw\u00f3rz w osu!, aby pobra\u0107 j\u0105 do osu!lazer"}>{lang === "en" ? "In catalog" : "W katalogu"}</span>}
                  </div>
                  <div className="card-title">{title}</div>
                  <div className="card-subtitle">{`${item.meta?.artist || ""}${DOT}[${item.meta?.version || "4K"}]`}</div>
                  <div className="card-stats-line">
                    <span>{"\u2605"} {item.rosu_sr.toFixed(2)}</span>
                    <span className="stat-dot">{"\u2022"}</span>
                    <span>{Math.round(item.bpm)} BPM</span>
                    <span className="stat-dot">{"\u2022"}</span>
                    <span>{fmtLen(item.drain_sec)}</span>
                    <span className="stat-dot">{"\u2022"}</span>
                    <span>LN {Math.round(item.ln_ratio * 100)}%</span>
                    <span className="style-badge" data-style={normStyle(item.dominant_style)} style={{ marginLeft: 2 }}>{item.dominant_style.toUpperCase()}</span>
                  </div>
                  <StyleMixBar beatmapId={item.beatmap_id} fallbackStyle={item.dominant_style} />
                  <MiniBars profile={item.meta?.density_profile} />
                  <MiniAudioPreview beatmapsetId={item.beatmapset_id} />
                  <div className="card-actions" style={{ marginTop: "auto" }}>
                    <button type="button" className="btn-primary" disabled={Boolean(openingMapIds[item.beatmap_id])} onClick={(e) => { e.stopPropagation(); onOpenBeatmap(item.beatmap_id, title); }}>{openingMapIds[item.beatmap_id] ? <Loader2 size={14} style={{ animation: "spin 1s linear infinite" }} /> : <ExternalLink size={14} />}{lang === "en" ? "Open in osu!" : "Otw\u00f3rz w osu!"}</button>
                    <button type="button" className="btn-secondary" onClick={(e) => { e.stopPropagation(); onOpenSimilar(item.beatmap_id); }} title={lang === "en" ? "Similar maps" : "Podobne mapy"}><Sparkles size={14} /></button>
                    <button type="button" className="btn-secondary" onClick={(e) => { e.stopPropagation(); onToggleQueueById(item.beatmap_id, { beatmap_id: item.beatmap_id, beatmapset_id: item.beatmapset_id, status: item.status, sr: item.rosu_sr, bpm: item.bpm, drain_sec: item.drain_sec, ln_ratio: item.ln_ratio, style: item.dominant_style, in_lazer_library: item.in_lazer_library, direct: { title, artist: item.meta?.artist || "", version: item.meta?.version || "4K", creator: item.meta?.creator || "", genre_name: item.meta?.genre_name || "", language_name: item.meta?.language_name || "", tags: item.meta?.tags || "", favourite_count: item.meta?.favourite_count || 0, play_count: item.meta?.play_count || 0, chordjack_score: item.meta?.chordjack_score || 0, speedjack_score: item.meta?.speedjack_score || 0, density_profile: item.meta?.density_profile || [] } }); }} title={inQueue ? (lang === "en" ? "In queue" : "W kolejce") : (lang === "en" ? "Add to queue" : "Dodaj do kolejki")}><Bookmark size={14} fill={inQueue ? "currentColor" : "none"} /></button>
                  </div>
                </div>
              </div>
            );
          })}
        </div>
      )}
    </div>
  );
};

export const BeforeAfterModal: React.FC<{ beatmapId: number; lang: string; onClose: () => void; }> = ({ beatmapId, lang, onClose }) => {
  const [data, setData] = useState<MapAttemptHistory | null>(null);
  const [loadError, setLoadError] = useState<string | null>(null);
  const [leftIdx, setLeftIdx] = useState(0);
  const [rightIdx, setRightIdx] = useState(0);
  const hitCount = (a: AttemptRow) => a.n320 + a.n300 + a.n200 + a.n100 + a.n50 + a.n_miss;

  useEffect(() => {
    let active = true;
    setData(null);
    setLoadError(null);
    invoke<MapAttemptHistory>("get_map_attempt_history", { beatmapId }).then((res) => {
      if (!active) return;
      setData(res);
      const maxH = Math.max(0, ...res.attempts.map(hitCount));
      const fullIdxs = res.attempts.map((a, i) => ({ a, i })).filter(({ a }) => a.passed && (maxH < 100 || hitCount(a) * 2 >= maxH)).map(({ i }) => i);
      if (fullIdxs.length >= 2) { setLeftIdx(fullIdxs[0]); setRightIdx(fullIdxs[fullIdxs.length - 1]); }
      else { setLeftIdx(0); setRightIdx(Math.max(0, res.attempts.length - 1)); }
    }).catch((err) => {
      if (!active) return;
      setLoadError(typeof err === "string" && err.trim() ? err : (lang === "en" ? "Failed to load attempt history." : "Nie uda\u0142o si\u0119 wczyta\u0107 historii pr\u00f3b."));
    });
    return () => { active = false; };
  }, [beatmapId, lang]);

  const left = data?.attempts[leftIdx], right = data?.attempts[rightIdx];
  const maxHits = data ? Math.max(0, ...data.attempts.map(hitCount)) : 0;
  const hitsL = left ? hitCount(left) : 0, hitsR = right ? hitCount(right) : 0;
  const differentLengths = Boolean(left && right && Math.max(hitsL, hitsR) > 0 && Math.abs(hitsL - hitsR) > Math.max(hitsL, hitsR) * 0.15);
  const renderRow = (label: string, a: number, b: number, fmt: (v: number) => string, lowerIsBetter = false, neutral = false) => {
    const diff = b - a, better = lowerIsBetter ? diff < 0 : diff > 0;
    const col = neutral || Math.abs(diff) < 1e-6 ? "var(--text-muted)" : better ? "#4ade80" : "#f87171";
    return <div style={{ display: "grid", gridTemplateColumns: "1.4fr 1fr 1fr 0.9fr", padding: "7px 10px", borderBottom: "1px solid rgba(255,255,255,0.06)", fontSize: 13 }}><span style={{ color: "var(--text-muted)" }}>{label}</span><span>{fmt(a)}</span><strong>{fmt(b)}</strong><span style={{ color: col, textAlign: "right", fontWeight: 600 }}>{diff > 0 ? "+" : ""}{fmt(diff)}</span></div>;
  };
  const optLabel = (a: AttemptRow, i: number) => {
    const h = hitCount(a), tag = !a.passed ? `${DOT}FAIL` : (maxHits >= 100 && h * 2 < maxHits) ? (lang === "en" ? `${DOT}${h} notes` : `${DOT}${h} nut`) : "";
    return `#${i + 1}${DOT}${fmtShortDate(a.played_at, lang)}${DOT}${a.acc_305.toFixed(2)}% (${a.rate_pct}%)${tag}`;
  };

  return (
    <div style={{ position: "fixed", inset: 0, zIndex: 9998, background: "rgba(0,0,0,0.72)", display: "flex", alignItems: "center", justifyContent: "center", padding: 16 }} onClick={onClose}>
      <div className="warmup-bar" style={{ display: "flex", flexDirection: "column", flexWrap: "nowrap", alignItems: "stretch", gap: 12, width: "min(620px, 100%)", maxHeight: "86vh", overflowY: "auto", overflowX: "hidden", padding: 18, background: "#171422" }} onClick={(e) => e.stopPropagation()}>
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 10 }}>
          <div><strong style={{ fontSize: 15 }}>{lang === "en" ? "Before \u2192 Now" : "Przed \u2192 Teraz"}</strong>{data && <div style={{ fontSize: 12, color: "var(--text-muted)" }}>{`${data.title}${DOT}${data.artist}${DOT}[${data.version}]`}</div>}</div>
          <button type="button" className="btn-secondary" onClick={onClose}><X size={15} /></button>
        </div>
        {loadError ? (
          <div style={{ padding: 16, borderRadius: 8, background: "rgba(248,113,113,0.12)", border: "1px solid rgba(248,113,113,0.35)", color: "#fca5a5", fontSize: 13 }}>{loadError}</div>
        ) : !data ? <div style={{ padding: 20, textAlign: "center" }}><Loader2 size={18} style={{ animation: "spin 1s linear infinite" }} /></div> : data.attempts.length < 2 ? (
          <div style={{ padding: 16, fontSize: 13, color: "var(--text-muted)" }}>{lang === "en" ? `Only ${fmtAttempts(data.attempts.length, lang)} recorded so far. Replay to compare!` : `Na tej mapie zapisano na razie ${fmtAttempts(data.attempts.length, lang)}. Zagraj ponownie, aby por\u00f3wna\u0107!`}</div>
        ) : (
          <>
            <div style={{ display: "grid", gridTemplateColumns: "1fr 1fr", gap: 10 }}>
              <select value={leftIdx} onChange={(e) => setLeftIdx(Number(e.target.value))} style={{ padding: 6, borderRadius: 8, background: "#231e33", color: "#fff", border: "1px solid rgba(255,255,255,0.12)" }}>{data.attempts.map((a, i) => <option key={a.score_id} value={i}>{optLabel(a, i)}</option>)}</select>
              <select value={rightIdx} onChange={(e) => setRightIdx(Number(e.target.value))} style={{ padding: 6, borderRadius: 8, background: "#231e33", color: "#fff", border: "1px solid rgba(255,255,255,0.12)" }}>{data.attempts.map((a, i) => <option key={a.score_id} value={i}>{optLabel(a, i)}</option>)}</select>
            </div>
            {differentLengths && <div style={{ padding: "7px 10px", borderRadius: 8, background: "rgba(251,191,36,0.14)", border: "1px solid rgba(251,191,36,0.35)", color: "#fde68a", fontSize: 12 }}>{lang === "en" ? `Different play lengths (${hitsL} vs ${hitsR} notes) - likely early restart or fail.` : `Uwaga: r\u00f3\u017cna liczba nut (${hitsL} vs ${hitsR}) - jedna z pr\u00f3b to szybki restart albo fail.`}</div>}
            {left && right && (
              <div style={{ borderRadius: 10, border: "1px solid rgba(255,255,255,0.08)", overflow: "hidden" }}>
                <div style={{ display: "grid", gridTemplateColumns: "1.4fr 1fr 1fr 0.9fr", padding: "7px 10px", background: "rgba(255,255,255,0.05)", fontSize: 11.5, color: "var(--text-muted)" }}><span>{lang === "en" ? "Stat" : "Statystyka"}</span><span>{lang === "en" ? "Before" : "Przed"}</span><span>{lang === "en" ? "Now" : "Teraz"}</span><span style={{ textAlign: "right" }}>{lang === "en" ? "Diff" : "R\u00f3\u017cnica"}</span></div>
                {renderRow(lang === "en" ? "Accuracy" : "Celno\u015b\u0107", left.acc_305, right.acc_305, (v) => `${v.toFixed(2)}%`)}
                {renderRow("Missy", left.n_miss, right.n_miss, (v) => `${Math.round(v)}`, true, differentLengths)}
                {renderRow(lang === "en" ? "Timing (320:300)" : "Czysto\u015b\u0107 (320:300)", left.ma_ratio, right.ma_ratio, (v) => `${v.toFixed(2)}x`)}
                {renderRow("320 (Idealne)", left.n320, right.n320, (v) => `${Math.round(v)}`, false, differentLengths)}
                {renderRow("300", left.n300, right.n300, (v) => `${Math.round(v)}`, true, differentLengths)}
                {renderRow("200", left.n200, right.n200, (v) => `${Math.round(v)}`, true, differentLengths)}
                {renderRow("100", left.n100, right.n100, (v) => `${Math.round(v)}`, true, differentLengths)}
                {renderRow("50", left.n50, right.n50, (v) => `${Math.round(v)}`, true, differentLengths)}
                {renderRow("PP", left.pp_official || 0, right.pp_official || 0, (v) => `${v.toFixed(1)}`)}
              </div>
            )}
          </>
        )}
      </div>
    </div>
  );
};

export const SimilarMapsModal: React.FC<{
  beatmapId: number; lang: string; openingMapIds: Record<number, boolean>; queueIds: Set<number>;
  onOpenBeatmap: (id: number, title?: string) => void; replayDiag?: ReplayDiagStatus; onSelectAnother: (id: number) => void; onToggleQueueById: (id: number, seed?: QueueCardSeed) => void; onClose: () => void;
}> = ({ beatmapId, lang, openingMapIds, queueIds, onOpenBeatmap, onSelectAnother, onToggleQueueById, onClose }) => {
  const [items, setItems] = useState<SimilarMapItem[] | null>(null);
  const [err, setErr] = useState<string | null>(null);
  useEffect(() => {
    setItems(null); setErr(null);
    invoke<SimilarMapItem[]>("find_similar_maps", { beatmapId, limit: 12 }).then(setItems).catch((e) => setErr(typeof e === "string" ? e : "Error"));
  }, [beatmapId]);

  return (
    <div style={{ position: "fixed", inset: 0, zIndex: 9998, background: "rgba(0,0,0,0.72)", display: "flex", alignItems: "center", justifyContent: "center", padding: 16 }} onClick={onClose}>
      <div className="warmup-bar" style={{ display: "flex", flexDirection: "column", flexWrap: "nowrap", alignItems: "stretch", gap: 12, width: "min(820px, 100%)", maxHeight: "82vh", overflow: "hidden", padding: 18, background: "#171422" }} onClick={(e) => e.stopPropagation()}>
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 12, flexShrink: 0, width: "100%" }}>
          <div style={{ display: "flex", alignItems: "center", gap: 8, minWidth: 0 }}><Sparkles size={16} color="#f472b6" style={{ flexShrink: 0 }} /><strong style={{ fontSize: 15 }}>{lang === "en" ? "Similar 4K maps" : "Podobne mapy 4K"}</strong></div>
          <button type="button" className="btn-secondary" style={{ flexShrink: 0, padding: "6px 8px" }} onClick={onClose}><X size={15} /></button>
        </div>
        {err ? <div style={{ color: "#fca5a5", fontSize: 13 }}>{err}</div> : items === null ? (
          <div style={{ padding: 24, textAlign: "center" }}><Loader2 size={18} style={{ animation: "spin 1s linear infinite" }} /><div style={{ fontSize: 12, color: "var(--text-muted)", marginTop: 6 }}>{lang === "en" ? "Searching similar maps..." : "Szukam podobnych map..."}</div></div>
        ) : items.length === 0 ? (
          <div style={{ padding: 20, textAlign: "center", color: "var(--text-muted)" }}>{lang === "en" ? "No similar maps found." : "Brak wynik\u00f3w."}</div>
        ) : (
          <div style={{ display: "flex", flexDirection: "column", flexWrap: "nowrap", gap: 8, overflowY: "auto", overflowX: "hidden", flex: "0 1 auto", minHeight: 0, paddingRight: 4 }}>
            {items.map((m) => (
              <div key={m.beatmap_id} style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 10, flexWrap: "wrap", flexShrink: 0, padding: "9px 12px", borderRadius: 10, background: "rgba(255,255,255,0.035)", border: "1px solid rgba(255,255,255,0.07)" }}>
                <div style={{ display: "flex", alignItems: "center", gap: 10, flex: 1, minWidth: 200 }}>
                  <MiniAudioPreview beatmapsetId={m.beatmapset_id} compact />
                  <div style={{ flex: 1, minWidth: 0 }}>
                    <div style={{ fontWeight: 600, fontSize: 13, overflowWrap: "anywhere" }}>{m.title}</div>
                    <div style={{ fontSize: 11.5, color: "var(--text-muted)", overflowWrap: "anywhere" }}>{`${m.artist}${DOT}[${m.version}]${DOT}${m.dan_label ? `${m.dan_label}${DOT}` : ""}\u2605${m.rosu_sr.toFixed(2)}${DOT}${Math.round(m.bpm)} BPM${DOT}LN ${Math.round(m.ln_percent)}%${DOT}${m.style_label.toUpperCase()}`}</div>
                  </div>
                </div>
                <div style={{ display: "flex", alignItems: "center", gap: 6, flexShrink: 0 }}>
                  <span className="badge" style={{ background: "rgba(168,85,247,0.22)", color: "#d8b4fe" }}>{m.similarity_pct}%</span>
                  <button type="button" className="btn-secondary" style={{ padding: "5px 8px", fontSize: 11 }} onClick={() => onSelectAnother(m.beatmap_id)} title={lang === "en" ? "Similar to this" : "Podobne do tej"}><Sparkles size={13} /></button>
                  <button type="button" className="btn-secondary" style={{ padding: "5px 8px" }} onClick={() => onToggleQueueById(m.beatmap_id, { beatmap_id: m.beatmap_id, beatmapset_id: m.beatmapset_id, status: m.status || "ranked", sr: m.rosu_sr, bpm: m.bpm, drain_sec: m.total_length || 0, ln_ratio: m.ln_percent / 100, style: m.style_label, in_lazer_library: m.in_lazer_library, direct: { title: m.title, artist: m.artist, version: m.version, creator: m.creator || "", genre_name: "", language_name: "", tags: "", favourite_count: 0, play_count: 0, chordjack_score: 0, speedjack_score: 0, density_profile: [] } })}><Bookmark size={13} fill={queueIds.has(m.beatmap_id) ? "currentColor" : "none"} /></button>
                  <button type="button" className="btn-primary" style={{ padding: "5px 9px", fontSize: 11.5 }} disabled={Boolean(openingMapIds[m.beatmap_id])} onClick={() => onOpenBeatmap(m.beatmap_id, m.title)}><ExternalLink size={12} /> {lang === "en" ? "Play" : "Graj"}</button>
                </div>
              </div>
            ))}
          </div>
        )}
      </div>
    </div>
  );
};