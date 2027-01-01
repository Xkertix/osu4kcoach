import React, { useMemo, useState } from "react";
import { AlertCircle, Clock } from "lucide-react";

export interface ReplaySegmentMetric {
  seg_idx: number;
  start_sec: number;
  end_sec: number;
  real_sec: number;
  notes: number;
  nps: number;
  ln_ratio: number;
  has_pause_or_break: boolean;
  acc: number;
  miss_count: number;
  bad_count: number;
  judged_count: number;
  offset_avg_ms?: number;
  offset_std_ms?: number;
  unmatched_taps: number;
  dominant_patterns: string[];
  pattern_weights?: Record<string, number>;
}

export interface ReplayMissBurst {
  start_sec: number;
  len_sec: number;
  miss_count: number;
  seg_idx: number;
  dominant_patterns: string[];
  nps: number;
  near_pause: boolean;
  ln_miss_count: number;
}

export interface ReplayColumnStat {
  col: number;
  avg_ms: number;
  median_ms: number;
  std_ms: number;
  unmatched_taps: number;
  unmatched_pct: number;
  miss_count: number;
  acc: number;
}

export interface ReplayLnDetail {
  head_median_ms: number | null;
  head_std_ms: number;
  tail_median_ms: number | null;
  tail_std_ms: number;
  tail_early_bad: number;
  tail_late_bad: number;
  head_early_bad: number;
  head_late_bad: number;
  short_ln_count: number;
  short_ln_tail_err: number;
  short_ln_tail_err_rate: number;
  long_ln_count: number;
  long_ln_tail_err: number;
  long_ln_tail_err_rate: number;
}

export interface ReplayDetail {
  sha256: string;
  analyzer_version: number;
  segments_json: string | null;
  miss_bursts_json: string | null;
  col_stats_json: string | null;
  ln_detail_json: string | null;
  stamina_norm_delta_acc: number | null;
  unmatched_tap_pct: number;
  ln_ratio: number;
  rate_pct: number;
  drain_sec: number;
}

export const PATTERN_META: Record<string, { label: string; color: string; bg: string }> = {
  stream: { label: "Stream", color: "#38bdf8", bg: "rgba(56, 189, 248, 0.16)" },
  js: { label: "JS", color: "#818cf8", bg: "rgba(129, 140, 248, 0.18)" },
  hs: { label: "HS", color: "#fbbf24", bg: "rgba(251, 191, 36, 0.16)" },
  cj: { label: "CJ", color: "#2dd4bf", bg: "rgba(45, 212, 191, 0.16)" },
  speedjack: { label: "Speedjack", color: "#c084fc", bg: "rgba(192, 132, 252, 0.18)" },
  tech: { label: "Tech", color: "#f472b6", bg: "rgba(244, 114, 182, 0.18)" },
  ln: { label: "LN", color: "#e879f9", bg: "rgba(232, 121, 249, 0.18)" },
  stamina: { label: "Stamina", color: "#fb7185", bg: "rgba(251, 113, 133, 0.16)" },
};

export function normalizePatternKey(raw: string): string {
  const v = (raw || "").trim().toLowerCase();
  if (v === "jumpstream") return "js";
  if (v === "handstream") return "hs";
  if (v === "chordjack") return "cj";
  if (v === "jack") return "speedjack";
  if (v === "sv") return "tech";
  if (PATTERN_META[v]) return v;
  return "stream";
}

export function patternLabel(raw: string): string {
  const k = normalizePatternKey(raw);
  return PATTERN_META[k]?.label || raw.toUpperCase();
}

export function patternColor(raw: string): string {
  const k = normalizePatternKey(raw);
  return PATTERN_META[k]?.color || "#a78bfa";
}

function fmtClock(sec: number): string {
  const s = Math.max(0, Math.round(sec));
  const m = Math.floor(s / 60);
  const r = s % 60;
  return `${m}:${String(r).padStart(2, "0")}`;
}

function safeParseJson<T>(raw: string | null | undefined): T | null {
  if (!raw) return null;
  try {
    return JSON.parse(raw) as T;
  } catch {
    return null;
  }
}

export const ReplayInspector: React.FC<{
  detail: ReplayDetail;
  en: boolean;
  hasRd: boolean;
  ratePct: number;
  difficultyWeight?: number;
  difficultyLabel?: string;
  danGap?: number | null;
}> = ({ detail, en, hasRd, difficultyWeight, difficultyLabel, danGap }) => {
  const diffNote = useMemo(() => {
    if (!difficultyLabel || difficultyLabel === "in_range" || difficultyLabel === "unknown") return null;
    const wStr = `\u00d7${(difficultyWeight ?? 1).toFixed(2)}`;
    if (difficultyLabel === "push") {
      return en ? `Push weight: ${wStr}` : `Waga push: ${wStr}`;
    }
    if (difficultyLabel === "fatigue_day") {
      return en ? `Off day weight: ${wStr}` : `Waga luźnego dnia: ${wStr}`;
    }
    return en ? `Easy weight: ${wStr}` : `Waga łatwej: ${wStr}`;
  }, [difficultyLabel, difficultyWeight, en]);
  const [hoverBurst, setHoverBurst] = useState<{
    burst: ReplayMissBurst;
    xPct: number;
    yPct: number;
  } | null>(null);
  const [hoverSeg, setHoverSeg] = useState<{
    seg: ReplaySegmentMetric;
    xPct: number;
  } | null>(null);

  const segments = useMemo(
    () => safeParseJson<ReplaySegmentMetric[]>(detail.segments_json) ?? [],
    [detail.segments_json],
  );
  const bursts = useMemo(
    () => safeParseJson<ReplayMissBurst[]>(detail.miss_bursts_json) ?? [],
    [detail.miss_bursts_json],
  );
  const colStats = useMemo(
    () => safeParseJson<ReplayColumnStat[]>(detail.col_stats_json) ?? [],
    [detail.col_stats_json],
  );
  const lnDetail = useMemo(
    () => safeParseJson<ReplayLnDetail>(detail.ln_detail_json),
    [detail.ln_detail_json],
  );

  const activeBursts = useMemo(() => bursts.filter((b) => !b.near_pause), [bursts]);

  const usedPatterns = useMemo(() => {
    const s = new Set<string>();
    for (const seg of segments) {
      if (seg.dominant_patterns?.length) {
        s.add(normalizePatternKey(seg.dominant_patterns[0]));
      }
    }
    return Array.from(s);
  }, [segments]);

  if (detail.analyzer_version < 2 || segments.length === 0) {
    return (
      <div className="rdiag-inspector">
        <div className="rdiag-inspector-empty">
          <AlertCircle size={14} color="#fbbf24" />
          <span>
            {en
              ? "This replay is still using legacy v1 data. It will upgrade automatically to v3 in the background."
              : "Ta powtórka ma jeszcze starsze dane v1. Zostanie automatycznie przeliczona w tle do v3."}
          </span>
        </div>
      </div>
    );
  }

  // SVG coordinate space
  const W = 760;
  const H = 200;
  const PAD_L = 38;
  const PAD_R = 44;
  const PAD_T = 18;
  const PAD_B = 26;
  const plotW = W - PAD_L - PAD_R;
  const plotH = H - PAD_T - PAD_B;

  const maxSec = Math.max(...segments.map((s) => s.end_sec), 1);
  const maxNps = Math.max(...segments.map((s) => s.nps), 5) * 1.12;

  const validAccs = segments
    .filter((s) => !s.has_pause_or_break && s.judged_count >= 8 && Number.isFinite(s.acc))
    .map((s) => s.acc);
  const minAccRaw = validAccs.length ? Math.min(...validAccs) : 90;
  const accMin = Math.max(60, Math.floor((Math.min(minAccRaw, 95) - 1.5) / 2) * 2);
  const accMax = 100;

  const xOf = (sec: number) => PAD_L + (Math.min(Math.max(sec, 0), maxSec) / maxSec) * plotW;
  const yNps = (nps: number) => PAD_T + plotH - (Math.min(Math.max(nps, 0), maxNps) / maxNps) * plotH;
  const yAcc = (acc: number) => {
    const clamped = Math.min(Math.max(acc, accMin), accMax);
    return PAD_T + plotH - ((clamped - accMin) / Math.max(1, accMax - accMin)) * plotH;
  };

  // Build acc polyline segments (split across pause/break windows)
  const accPolylines: string[] = [];
  let curPts: string[] = [];
  for (const seg of segments) {
    if (seg.has_pause_or_break || seg.judged_count < 8 || !Number.isFinite(seg.acc)) {
      if (curPts.length >= 2) accPolylines.push(curPts.join(" "));
      curPts = [];
      continue;
    }
    const cx = xOf((seg.start_sec + seg.end_sec) * 0.5);
    const cy = yAcc(seg.acc);
    curPts.push(`${cx.toFixed(1)},${cy.toFixed(1)}`);
  }
  if (curPts.length >= 2) accPolylines.push(curPts.join(" "));

  const accTicks = [accMin, Math.round((accMin + accMax) * 0.5), accMax];
  const timeTickCount = Math.min(6, Math.max(3, Math.floor(maxSec / 30)));
  const timeTicks = Array.from({ length: timeTickCount + 1 }, (_, i) => (maxSec * i) / timeTickCount);

  return (
    <div className="rdiag-inspector">
      {/* Header row + legend */}
      <div className="rdiag-inspector-head">
        <div className="rdiag-inspector-title">
          <Clock size={13} color="#a78bfa" />
          <span>
            {en ? "6s Window Timeline (NPS + Acc% + Miss Bursts)" : "O\u015b czasu okien 6s (g\u0119sto\u015b\u0107 NPS + celno\u015b\u0107 % + bursty miss\u00f3w)"}
          </span>
          {detail.stamina_norm_delta_acc != null ? (
            <span
              className="rdiag-pill"
              style={{
                background: detail.stamina_norm_delta_acc <= -1.2 ? "rgba(248,113,113,0.18)" : "rgba(74,222,128,0.16)",
                color: detail.stamina_norm_delta_acc <= -1.2 ? "#fca5a5" : "#86efac",
              }}
            >
              {en ? "Equal-density stamina" : "Stamina r\u00f3wna"}: {detail.stamina_norm_delta_acc >= 0 ? "+" : ""}
              {detail.stamina_norm_delta_acc.toFixed(2)}%
            </span>
          ) : (
            <span className="rdiag-pill" style={{ background: "rgba(148,163,184,0.14)", color: "#cbd5e1" }}>
              {en ? "Diffspike / short" : "Diffspike / brak r\u00f3wnych okien"}
            </span>
          )}
          {diffNote && (
            <span
              className="rdiag-pill"
              style={{
                background: difficultyLabel === "push"
                  ? "rgba(168,85,247,0.20)"
                  : difficultyLabel === "fatigue_day"
                    ? "rgba(56,189,248,0.16)"
                    : "rgba(148,163,184,0.14)",
                color: difficultyLabel === "push"
                  ? "#e9d5ff"
                  : difficultyLabel === "fatigue_day"
                    ? "#bae6fd"
                    : "#cbd5e1",
              }}
              title={
                danGap != null
                  ? (en
                    ? `Gap vs comfort Dan: ${danGap >= 0 ? "+" : ""}${danGap.toFixed(2)}`
                    : `Różnica względem poziomu Dan: ${danGap >= 0 ? "+" : ""}${danGap.toFixed(2)}`)
                  : undefined
              }
            >
              {diffNote}
            </span>
          )}
        </div>
        <div className="rdiag-legend">
          {usedPatterns.map((p) => (
            <span key={p} className="rdiag-legend-item">
              <i style={{ background: patternColor(p) }} />
              {patternLabel(p)}
            </span>
          ))}
          <span className="rdiag-legend-item">
            <i style={{ background: "#f8fafc", height: 2, borderRadius: 1 }} />
            Acc%
          </span>
          <span className="rdiag-legend-item">
            <i style={{ background: "#ef4444", borderRadius: 99 }} />
            Burst
          </span>
          <span className="rdiag-legend-item">
            <i style={{ background: "rgba(148,163,184,0.35)" }} />
            {en ? "Pause" : "Pauza"}
          </span>
        </div>
      </div>

      {/* Interactive SVG Timeline */}
      <div className="rdiag-chart-wrap" onMouseLeave={() => { setHoverBurst(null); setHoverSeg(null); }}>
        <svg viewBox={`0 0 ${W} ${H}`} className="rdiag-chart-svg" role="img" aria-label={en ? "Replay timeline" : "O\u015b czasu powt\u00f3rki"}>
          {/* Horizontal gridlines for Acc */}
          {accTicks.map((tk) => (
            <g key={tk}>
              <line x1={PAD_L} y1={yAcc(tk)} x2={W - PAD_R} y2={yAcc(tk)} stroke="rgba(255,255,255,0.07)" strokeDasharray="3 3" />
              <text x={W - PAD_R + 6} y={yAcc(tk) + 3.5} fill="#cbd5e1" fontSize="9.5">
                {tk}%
              </text>
            </g>
          ))}

          {/* Left Y-axis NPS label */}
          <text x={PAD_L - 6} y={PAD_T + 6} textAnchor="end" fill="var(--text-dim)" fontSize="9">
            {Math.round(maxNps)}
          </text>
          <text x={PAD_L - 6} y={PAD_T + plotH * 0.5 + 3} textAnchor="end" fill="var(--text-dim)" fontSize="9">
            {Math.round(maxNps * 0.5)}
          </text>
          <text x={PAD_L - 6} y={PAD_T + plotH} textAnchor="end" fill="var(--text-dim)" fontSize="9">
            NPS
          </text>

          {/* Time ticks */}
          {timeTicks.map((sec, idx) => (
            <text key={idx} x={xOf(sec)} y={H - 8} textAnchor="middle" fill="var(--text-dim)" fontSize="9.5">
              {fmtClock(sec)}
            </text>
          ))}

          {/* NPS bars colored by dominant pattern */}
          {segments.map((seg) => {
            const x1 = xOf(seg.start_sec);
            const x2 = xOf(seg.end_sec);
            const bw = Math.max(2, x2 - x1 - 1.5);
            const dom = seg.dominant_patterns?.[0] || "stream";
            const fill = seg.has_pause_or_break ? "rgba(148,163,184,0.22)" : patternColor(dom);
            const isHovered = hoverSeg?.seg.seg_idx === seg.seg_idx;
            const yTop = yNps(seg.nps);
            const bh = Math.max(seg.has_pause_or_break ? plotH : 2, PAD_T + plotH - yTop);
            return (
              <g key={seg.seg_idx}>
                {seg.has_pause_or_break && (
                  <rect x={x1} y={PAD_T} width={Math.max(2, x2 - x1)} height={plotH} fill="rgba(100,116,139,0.16)" />
                )}
                <rect
                  x={x1 + 0.75}
                  y={seg.has_pause_or_break ? PAD_T + plotH - Math.max(2, PAD_T + plotH - yTop) : yTop}
                  width={bw}
                  height={seg.has_pause_or_break ? Math.max(2, PAD_T + plotH - yTop) : bh}
                  rx={2.5}
                  fill={fill}
                  opacity={seg.has_pause_or_break ? 0.45 : isHovered ? 0.92 : 0.58}
                  stroke={isHovered ? "#fff" : "none"}
                  strokeWidth={isHovered ? 0.9 : 0}
                  onMouseEnter={() => {
                    setHoverBurst(null);
                    setHoverSeg({
                      seg,
                      xPct: ((x1 + x2) * 0.5) / W * 100,
                    });
                  }}
                />
              </g>
            );
          })}

          {/* Accuracy line */}
          {accPolylines.map((pts, i) => (
            <polyline
              key={i}
              points={pts}
              fill="none"
              stroke="#f8fafc"
              strokeWidth="2"
              strokeLinejoin="round"
              strokeLinecap="round"
              style={{ filter: "drop-shadow(0 1px 3px rgba(0,0,0,0.65))" }}
              pointerEvents="none"
            />
          ))}

          {/* Segment acc dots */}
          {segments
            .filter((s) => !s.has_pause_or_break && s.judged_count >= 8 && Number.isFinite(s.acc))
            .map((seg) => (
              <circle
                key={`d-${seg.seg_idx}`}
                cx={xOf((seg.start_sec + seg.end_sec) * 0.5)}
                cy={yAcc(seg.acc)}
                r={hoverSeg?.seg.seg_idx === seg.seg_idx ? 3.8 : 2.1}
                fill={seg.unmatched_taps >= 3 && seg.notes > 0 && seg.unmatched_taps / seg.notes >= 0.025 ? "#fb923c" : "#f8fafc"}
                stroke="rgba(12,10,20,0.9)"
                strokeWidth="0.9"
                pointerEvents="none"
              />
            ))}

          {/* Red miss burst markers */}
          {activeBursts.map((b, i) => {
            const bx = xOf(b.start_sec);
            const r = Math.min(8, 4.2 + b.miss_count * 0.45);
            const by = PAD_T + 8;
            return (
              <g
                key={`b-${i}`}
                style={{ cursor: "pointer" }}
                onMouseEnter={() => {
                  setHoverSeg(null);
                  setHoverBurst({
                    burst: b,
                    xPct: (bx / W) * 100,
                    yPct: (by / H) * 100,
                  });
                }}
              >
                <line x1={bx} y1={by} x2={bx} y2={PAD_T + plotH} stroke="rgba(239,68,68,0.45)" strokeWidth="1.2" strokeDasharray="2 2" />
                <circle cx={bx} cy={by} r={r} fill="#ef4444" stroke="#fee2e2" strokeWidth="1.2" />
                <text x={bx} y={by + 3} textAnchor="middle" fill="#fff" fontSize="8" fontWeight="700" pointerEvents="none">
                  {b.miss_count}
                </text>
              </g>
            );
          })}
        </svg>

        {/* Hover Tooltip */}
        {hoverBurst && (
          <div
            className="rdiag-tooltip"
            style={{
              left: `${Math.min(84, Math.max(16, hoverBurst.xPct))}%`,
              top: 6,
            }}
          >
            <strong style={{ color: "#fca5a5" }}>
              {fmtClock(hoverBurst.burst.start_sec)} {"\u00b7"} {hoverBurst.burst.miss_count} {en ? "misses" : "miss\u00f3w"}
            </strong>
            <span>
              {(hoverBurst.burst.dominant_patterns || []).map(patternLabel).join("/") || "-"} {"\u00b7"} {hoverBurst.burst.nps.toFixed(1)} NPS
              {hoverBurst.burst.ln_miss_count > 0 ? ` \u00b7 LN: ${hoverBurst.burst.ln_miss_count}` : ""}
              {diffNote ? ` \u00b7 ${diffNote}` : ""}
            </span>
          </div>
        )}
        {hoverSeg && !hoverBurst && (
          <div
            className="rdiag-tooltip"
            style={{
              left: `${Math.min(84, Math.max(16, hoverSeg.xPct))}%`,
              top: 6,
            }}
          >
            <strong>
              {fmtClock(hoverSeg.seg.start_sec)}–{fmtClock(hoverSeg.seg.end_sec)} · {hoverSeg.seg.nps.toFixed(1)} NPS
            </strong>
            <span>
              {hoverSeg.seg.has_pause_or_break
                ? (en ? "Pause / break" : "Pauza / przerwa")
                : `${hoverSeg.seg.acc.toFixed(2)}% acc · ${(hoverSeg.seg.dominant_patterns || []).map(patternLabel).join("/") || "-"} · ${hoverSeg.seg.miss_count} miss · ${hoverSeg.seg.bad_count} bad`}
              {!hoverSeg.seg.has_pause_or_break && hoverSeg.seg.unmatched_taps > 0
                ? (en
                  ? ` · ${hoverSeg.seg.unmatched_taps} extra tap${hoverSeg.seg.unmatched_taps === 1 ? "" : "s"}`
                  : ` · ${hoverSeg.seg.unmatched_taps} ${hoverSeg.seg.unmatched_taps === 1 ? "zbędny tap" : hoverSeg.seg.unmatched_taps < 5 ? "zbędne tapy" : "zbędnych tapów"}`)
                : ""}
            </span>
          </div>
        )}
      </div>

      {/* Bottom compact details grid: K1-K4 | LN detail | Miss bursts */}
      <div className="rdiag-inspector-grid">
        {/* K1-K4 */}
        <div className="rdiag-inspector-box">
          <div className="rdiag-box-label">{en ? "Keys K1\u2013K4" : "Palce K1\u2013K4"}</div>
          {hasRd || colStats.length !== 4 ? (
            <div className="rdiag-muted-sm">
              {hasRd
                ? (en ? "Hidden (Random mod)" : "Pomini\u0119te (mod Random)")
                : (en ? "No per-key detail" : "Brak danych K1\u2013K4")}
            </div>
          ) : (
            <div className="rdiag-col-table">
              {colStats.map((c, idx) => (
                <div key={idx} className="rdiag-col-row">
                  <strong>K{idx + 1}</strong>
                  <span>{c.acc.toFixed(1)}%</span>
                  <span className="rdiag-muted">{c.miss_count}m</span>
                  <span style={{ color: Math.abs(c.avg_ms) >= 4 ? "#fbbf24" : "#cbd5e1" }}>
                    {c.avg_ms >= 0 ? "+" : ""}{c.avg_ms.toFixed(1)}ms
                  </span>
                  <span className="rdiag-muted">{"\u00b1"}{c.std_ms.toFixed(0)}</span>
                  <span style={{ color: c.unmatched_pct >= 0.85 ? "#fca5a5" : "var(--text-dim)" }}>
                    {c.unmatched_pct.toFixed(1)}%
                  </span>
                </div>
              ))}
            </div>
          )}
        </div>

        {/* LN detail */}
        <div className="rdiag-inspector-box">
          <div className="rdiag-box-label">{en ? "LN Press / Release" : "LN wci\u015bni\u0119cie / puszczenie"}</div>
          {!lnDetail || detail.ln_ratio < 0.05 ? (
            <div className="rdiag-muted-sm">
              {en ? `Low LN map (${(detail.ln_ratio * 100).toFixed(0)}%)` : `Ma\u0142o LN (${(detail.ln_ratio * 100).toFixed(0)}%)`}
            </div>
          ) : (
            <div className="rdiag-ln-mini">
              <div>
                <span className="rdiag-muted">{en ? "Head med/std:" : "Head med/std:"}</span>{" "}
                <strong>{lnDetail.head_median_ms != null ? `${lnDetail.head_median_ms >= 0 ? "+" : ""}${lnDetail.head_median_ms.toFixed(1)} ms` : "-"}</strong>{" "}
                <span className="rdiag-muted">{"\u00b1"}{lnDetail.head_std_ms.toFixed(1)}</span>
              </div>
              <div>
                <span className="rdiag-muted">{en ? "Tail med/std:" : "Tail med/std:"}</span>{" "}
                <strong>{lnDetail.tail_median_ms != null ? `${lnDetail.tail_median_ms >= 0 ? "+" : ""}${lnDetail.tail_median_ms.toFixed(1)} ms` : "-"}</strong>{" "}
                <span className="rdiag-muted">{"\u00b1"}{lnDetail.tail_std_ms.toFixed(1)}</span>
              </div>
              <div>
                <span className="rdiag-muted">{en ? "Tail bad:" : "Tail bad:"}</span>{" "}
                <span style={{ color: "#93c5fd" }}>{lnDetail.tail_early_bad} early</span> /{" "}
                <span style={{ color: "#fde68a" }}>{lnDetail.tail_late_bad} late</span>
              </div>
              <div>
                <span className="rdiag-muted">{en ? "\u2264250ms vs >250ms:" : "Kr\u00f3tkie vs d\u0142ugie:"}</span>{" "}
                <strong>{(lnDetail.short_ln_tail_err_rate * 100).toFixed(1)}%</strong> vs{" "}
                <strong>{(lnDetail.long_ln_tail_err_rate * 100).toFixed(1)}%</strong>
              </div>
            </div>
          )}
        </div>

        {/* Miss bursts list */}
        <div className="rdiag-inspector-box">
          <div className="rdiag-box-label">
            {en ? `Miss bursts (${activeBursts.length})` : `Bursty miss\u00f3w (${activeBursts.length})`}
          </div>
          {activeBursts.length === 0 ? (
            <div className="rdiag-muted-sm" style={{ color: "#86efac" }}>
              {en ? "No choke bursts detected." : "Brak burst\u00f3w choke na tej mapie."}
            </div>
          ) : (
            <div className="rdiag-burst-list">
              {activeBursts.slice(0, 8).map((b, idx) => (
                <div key={idx} className="rdiag-burst-item">
                  <span className="rdiag-burst-time">{fmtClock(b.start_sec)}</span>
                  <span
                    className="rdiag-pat-chip"
                    style={{
                      color: patternColor(b.dominant_patterns?.[0] || "stream"),
                      borderColor: `${patternColor(b.dominant_patterns?.[0] || "stream")}55`,
                    }}
                  >
                    {(b.dominant_patterns || []).map(patternLabel).join("/") || "-"}
                  </span>
                  <strong style={{ color: "#fca5a5" }}>{b.miss_count} miss</strong>
                </div>
              ))}
              {activeBursts.length > 8 && (
                <div className="rdiag-muted-sm">+{activeBursts.length - 8} {en ? "more" : "wi\u0119cej"}</div>
              )}
            </div>
          )}
        </div>
      </div>
    </div>
  );
};
