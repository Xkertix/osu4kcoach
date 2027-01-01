export interface WorkerNote {
  column: number;
  time: number;
  endTime: number;
  isHold: boolean;
}

export interface WorkerTimingPoint {
  time: number;
  beatLength: number;
}

export interface WorkerScrollVelocity {
  time: number;
  multiplier: number;
}

export interface WorkerBreakPeriod {
  startTime: number;
  endTime: number;
}

export interface WorkerJudgeEvent {
  column: number;
  judgment: number | null;
  noteIndex: number;
  offsetMs: number;
  part: "note" | "hold-head" | "hold-tail" | "hold-combined" | "hold-break";
  time: number;
}

export interface UnmatchedTapEvent {
  col: number;
  time: number;
}

export interface PatternWeights {
  jack: number;
  speedjack: number;
  chordjack: number;
  stream: number;
  js: number;
  hs: number;
  tech: number;
  ln: number;
}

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
  offset_avg_ms: number;
  offset_std_ms: number;
  unmatched_taps: number;
  head_bad: number;
  head_miss: number;
  tail_bad: number;
  tail_miss: number;
  pattern_weights: PatternWeights;
  dominant_patterns: string[];
  sv_change_count: number;
  sv_std: number;
  off_grid_ratio: number;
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

export interface SegmentDetailInput {
  notes: WorkerNote[];
  timingPoints?: WorkerTimingPoint[];
  scrollVelocities?: WorkerScrollVelocity[];
  breakPeriods?: WorkerBreakPeriod[];
  pauses?: unknown[];
  simEvents: WorkerJudgeEvent[];
  unmatchedEvents: UnmatchedTapEvent[];
  unmatchedByCol: number[];
  colCounts: number[][];
  colOffsetsReal: number[][];
  headOffsetsReal: number[];
  tailOffsetsReal: number[];
  rate: number;
  hasRd: boolean;
  lnHasSeparate: boolean;
  accuracyMode: "stable" | "stable-scorev2" | "lazer";
  calculateAccuracy: (counts: number[], mode: "stable" | "stable-scorev2" | "lazer") => number;
}

export interface SegmentDetailOutput {
  segments: ReplaySegmentMetric[];
  missBursts: ReplayMissBurst[];
  colStats: ReplayColumnStat[];
  lnDetail: ReplayLnDetail | null;
}

const ROW_GROUP_TOL_CHART_MS = 3.0;
const WINDOW_REAL_MS = 6000;
const MIN_TAIL_REAL_SEC = 2.5;
const MIN_SEGMENT_NOTES = 12;
const JACK_REAL_MS = 185;
const BURST_MAX_GAP_REAL_MS = 400;
const BURST_MAX_SPAN_REAL_MS = 1800;
const BURST_MIN_MISSES = 3;
const BURST_MIN_SPAN_REAL_MS = 45;
const BURST_DISTINCT_ROW_TOL_REAL_MS = 12;
const PAUSE_NEAR_REAL_MS = 3000;
const SHORT_LN_MAX_REAL_MS = 250;
const EARLY_LATE_BAD_MS = 10.0;

function mean(arr: number[]): number {
  if (!arr.length) return 0;
  let s = 0;
  for (let i = 0; i < arr.length; i++) s += arr[i];
  return s / arr.length;
}

function median(arr: number[]): number {
  if (!arr.length) return 0;
  const s = [...arr].sort((a, b) => a - b);
  const m = Math.floor(s.length / 2);
  return s.length % 2 === 1 ? s[m] : (s[m - 1] + s[m]) * 0.5;
}

function stdDev(arr: number[]): number {
  if (arr.length < 2) return 0;
  const m = mean(arr);
  let s = 0;
  for (let i = 0; i < arr.length; i++) {
    const d = arr[i] - m;
    s += d * d;
  }
  return Math.sqrt(s / arr.length);
}

function round(v: number, digits = 2): number {
  if (!Number.isFinite(v)) return 0;
  const f = 10 ** digits;
  return Math.round(v * f) / f;
}

function clamp01(v: number): number {
  if (!Number.isFinite(v) || v <= 0) return 0;
  if (v >= 1) return 1;
  return v;
}

function normalizePauseRanges(pauses: unknown[] | undefined): Array<{ start: number; end: number }> {
  if (!Array.isArray(pauses) || pauses.length === 0) return [];
  const out: Array<{ start: number; end: number }> = [];
  for (const p of pauses) {
    if (typeof p === "number" && Number.isFinite(p)) {
      out.push({ start: p, end: p });
    } else if (p && typeof p === "object") {
      const obj = p as Record<string, unknown>;
      const s = Number(obj.startTime ?? obj.start ?? obj.time);
      const eRaw = Number(obj.endTime ?? obj.end);
      if (Number.isFinite(s)) {
        out.push({ start: s, end: Number.isFinite(eRaw) && eRaw >= s ? eRaw : s });
      }
    }
  }
  return out;
}

function overlapMs(aStart: number, aEnd: number, bStart: number, bEnd: number): number {
  const s = Math.max(aStart, bStart);
  const e = Math.min(aEnd, bEnd);
  return e > s ? e - s : 0;
}

function groupRows(notes: WorkerNote[]): Array<{ time: number; cols: number[]; mask: number; holdCount: number }> {
  const rows: Array<{ time: number; cols: number[]; mask: number; holdCount: number }> = [];
  for (let i = 0; i < notes.length; i++) {
    const n = notes[i];
    const last = rows[rows.length - 1];
    if (last && Math.abs(n.time - last.time) <= ROW_GROUP_TOL_CHART_MS) {
      if ((last.mask & (1 << n.column)) === 0) {
        last.cols.push(n.column);
        last.mask |= 1 << n.column;
      }
      if (n.isHold) last.holdCount++;
    } else {
      rows.push({
        time: n.time,
        cols: [n.column],
        mask: 1 << n.column,
        holdCount: n.isHold ? 1 : 0,
      });
    }
  }
  return rows;
}

function popcount4(mask: number): number {
  return (mask & 1) + ((mask >> 1) & 1) + ((mask >> 2) & 1) + ((mask >> 3) & 1);
}

function computeSnapTechMetrics(
  winNotes: WorkerNote[],
  timingPoints: WorkerTimingPoint[],
  winStart: number,
  winEnd: number,
): { offGridRatio: number; bpmJumpScore: number } {
  if (!timingPoints.length || winNotes.length < 4) {
    return { offGridRatio: 0, bpmJumpScore: 0 };
  }
  const sortedTp = [...timingPoints].sort((a, b) => a.time - b.time);
  let tpIdx = 0;
  let unusual = 0;
  let checked = 0;
  const beatLengthsInWin: number[] = [];

  for (let i = 0; i < sortedTp.length; i++) {
    const tp = sortedTp[i];
    if (tp.beatLength > 0 && tp.time >= winStart && tp.time <= winEnd) {
      beatLengthsInWin.push(tp.beatLength);
    }
  }

  // Classify each note's phase relative to nearest active uninherited timing point.
  // Standard straight snaps: 1/1, 1/2, 1/4 (divisor 4) with 3.5ms tolerance.
  // Triplets (1/3, 1/6), quintuplets/1/5, 1/7, off-grid => tech rhythm complexity.
  for (let i = 0; i < winNotes.length; i++) {
    const t = winNotes[i].time;
    while (tpIdx + 1 < sortedTp.length && sortedTp[tpIdx + 1].time <= t) {
      tpIdx++;
    }
    const tp = sortedTp[tpIdx];
    if (!tp || tp.beatLength <= 0) continue;
    const bl = tp.beatLength;
    const phase = (((t - tp.time) % bl) + bl) % bl;
    const q4 = bl / 4;
    const rem4 = phase % q4;
    const dist4 = Math.min(rem4, q4 - rem4);
    checked++;
    if (dist4 > 3.5) {
      unusual++;
    }
  }

  // Also capture significant beatLength jumps inside the window
  let bpmJumpScore = 0;
  if (beatLengthsInWin.length >= 1) {
    let prevBl = sortedTp[0].beatLength;
    for (let i = 0; i < sortedTp.length; i++) {
      if (sortedTp[i].time < winStart && sortedTp[i].beatLength > 0) prevBl = sortedTp[i].beatLength;
      else break;
    }
    let jumps = 0;
    for (const bl of beatLengthsInWin) {
      if (prevBl > 0) {
        const rel = Math.abs(bl - prevBl) / prevBl;
        if (rel >= 0.08) jumps++;
      }
      prevBl = bl;
    }
    bpmJumpScore = clamp01(jumps / 3);
  }

  return {
    offGridRatio: checked > 0 ? unusual / checked : 0,
    bpmJumpScore,
  };
}

function computeSvMetrics(
  scrollVelocities: WorkerScrollVelocity[],
  winStart: number,
  winEnd: number,
): { svChangeCount: number; svStd: number } {
  if (!scrollVelocities.length) return { svChangeCount: 0, svStd: 0 };
  const vals: number[] = [];
  let prevMult = 1;
  let changes = 0;
  for (let i = 0; i < scrollVelocities.length; i++) {
    const sv = scrollVelocities[i];
    if (sv.time < winStart) {
      prevMult = sv.multiplier;
    } else if (sv.time <= winEnd) {
      if (Math.abs(sv.multiplier - prevMult) >= 0.05) changes++;
      vals.push(sv.multiplier);
      prevMult = sv.multiplier;
    } else {
      break;
    }
  }
  if (changes === 0) return { svChangeCount: 0, svStd: 0 };
  vals.push(prevMult);
  return { svChangeCount: changes, svStd: stdDev(vals) };
}

function classifyWindowPatterns(
  winNotes: WorkerNote[],
  winStart: number,
  winEnd: number,
  rate: number,
  timingPoints: WorkerTimingPoint[],
  scrollVelocities: WorkerScrollVelocity[],
): { weights: PatternWeights; dominant: string[]; svChangeCount: number; svStd: number; offGridRatio: number } {
  const n = winNotes.length;
  const emptyWeights: PatternWeights = {
    jack: 0, speedjack: 0, chordjack: 0, stream: 0, js: 0, hs: 0, tech: 0, ln: 0,
  };
  if (n === 0) {
    return { weights: emptyWeights, dominant: [], svChangeCount: 0, svStd: 0, offGridRatio: 0 };
  }

  let holds = 0;
  for (let i = 0; i < n; i++) {
    if (winNotes[i].isHold) holds++;
  }

  const lnRatio = holds / n;
  const rows = groupRows(winNotes);
  let r1 = 0, r2 = 0, r3 = 0;
  let rowRepeats = 0;
  let rowPairs = 0;
  let singlePairs = 0;
  let singleJackPairs = 0;
  let adjSingleRepeatAll = 0;
  let chordRepeatPairs = 0;
  // Consecutive same-column single-note jack run (strictly per-column, ignoring chords & 1/2-beat anchors)
  const colSingleRun = [0, 0, 0, 0];
  let maxSingleJackRun = 0;

  for (let i = 0; i < rows.length; i++) {
    const sz = rows[i].cols.length;
    if (sz === 1) r1++;
    else if (sz === 2) r2++;
    else if (sz >= 3) r3++;
    if (i > 0) {
      const prev = rows[i - 1];
      const curr = rows[i];
      const dtReal = (curr.time - prev.time) / rate;
      if (dtReal > 0 && dtReal <= 350) {
        const shared = popcount4(prev.mask & curr.mask);
        const denom = Math.min(prev.cols.length, curr.cols.length);
        rowPairs++;
        if (denom > 0) {
          rowRepeats += shared / denom;
        }
        if (prev.cols.length === 1 && curr.cols.length === 1) {
          singlePairs++;
          if (shared > 0) {
            adjSingleRepeatAll++;
            if (dtReal <= JACK_REAL_MS) {
              singleJackPairs++;
              const c = curr.cols[0];
              colSingleRun[c] = colSingleRun[c] + 1;
              if (colSingleRun[c] > maxSingleJackRun) maxSingleJackRun = colSingleRun[c];
              for (let k = 0; k < 4; k++) if (k !== c) colSingleRun[k] = 0;
            } else {
              for (let k = 0; k < 4; k++) colSingleRun[k] = 0;
            }
          } else {
            for (let k = 0; k < 4; k++) colSingleRun[k] = 0;
          }
        } else {
          if (shared > 0) chordRepeatPairs++;
          for (let k = 0; k < 4; k++) colSingleRun[k] = 0;
        }
      } else {
        for (let k = 0; k < 4; k++) colSingleRun[k] = 0;
      }
    }
  }

  const rc = Math.max(1, rows.length);
  const s1 = r1 / rc;
  const s2 = r2 / rc;
  const s3 = r3 / rc;
  const chordShare = s2 + s3;
  const repeatRatio = rowPairs > 0 ? rowRepeats / rowPairs : 0;
  const singleJackRatio = rowPairs > 0 ? singleJackPairs / rowPairs : 0;
  const singleAdjRatio = singlePairs > 0 ? adjSingleRepeatAll / singlePairs : 0;
  const chordRepeatRatio = rowPairs > 0 ? chordRepeatPairs / rowPairs : 0;

  const { svChangeCount, svStd } = computeSvMetrics(scrollVelocities, winStart, winEnd);
  const { offGridRatio, bpmJumpScore } = computeSnapTechMetrics(winNotes, timingPoints, winStart, winEnd);

  const svTech = clamp01((svChangeCount / 6) * 0.65 + (svStd / 0.35) * 0.35);
  const snapTech = clamp01(offGridRatio * 1.9 + bpmJumpScore * 0.55);
  const techRaw = clamp01(Math.max(svTech, snapTech, svTech * 0.6 + snapTech * 0.6));

  // Chordjack: chords (size>=2, extra weight for size>=3) + frequent chord-involved repeats between adjacent rows.
  const cjChordFactor = clamp01((s2 * 0.8 + s3 * 1.45) / 0.72);
  const cjRepeatFactor = clamp01((Math.max(repeatRatio, chordRepeatRatio * 1.05) - 0.16) / 0.42);
  const chordjackRaw = clamp01(cjChordFactor * cjRepeatFactor * 1.15);

  // Strict jack / speedjack: requires genuine consecutive single-note column repeats
  // (NOT 1/2-beat anchors in JS/Stream, NOT chord-to-chord repeats in CJ).
  const singleJackBase = clamp01((singleJackRatio - 0.09) / 0.30);
  const runBonus = maxSingleJackRun >= 3 ? clamp01((maxSingleJackRun - 2) * 0.18) : 0;
  const jackPenalty = chordjackRaw * 0.65 + (chordShare > 0.45 ? 0.35 : 0);
  const jackRaw = clamp01((singleJackBase + runBonus * (singleJackRatio >= 0.07 ? 1 : 0)) * (1 - clamp01(jackPenalty)));
  const speedjackRaw = jackRaw;

  // Stream: dominated by singles with low consecutive jack ratio and low chord share.
  const streamRaw = clamp01(
    clamp01((s1 - 0.55) / 0.38) * (1 - clamp01((singleAdjRatio - 0.08) * 2.0)) * (1 - chordShare * 1.35),
  );

  // JS / HS: alternating singles with jumps (size=2) or hands/quads (size>=3), lower repeats than CJ.
  const antiCj = 1 - cjRepeatFactor * 0.72;
  const jsRaw = clamp01(
    clamp01((s2 - 0.10) / 0.33) * clamp01(s1 / 0.42) * (s3 < 0.28 ? 1 : 0.45) * antiCj,
  );
  const hsRaw = clamp01(
    clamp01((s3 - 0.08) / 0.30) * clamp01((s1 + s2 * 0.5) / 0.40) * antiCj,
  );

  const lnRaw = clamp01(lnRatio);

  const weights: PatternWeights = {
    jack: round(jackRaw, 3),
    speedjack: round(speedjackRaw, 3),
    chordjack: round(chordjackRaw, 3),
    stream: round(streamRaw, 3),
    js: round(jsRaw, 3),
    hs: round(hsRaw, 3),
    tech: round(techRaw, 3),
    ln: round(lnRaw, 3),
  };

  // Pick top 1-2 dominant tags.
  const ranked: Array<[string, number]> = [
    ["ln", lnRatio >= 0.30 ? lnRaw * 1.05 : lnRaw * 0.55],
    ["chordjack", chordjackRaw],
    ["speedjack", speedjackRaw],
    ["hs", hsRaw],
    ["js", jsRaw],
    ["stream", streamRaw],
    ["tech", techRaw >= 0.30 ? techRaw : techRaw * 0.7],
  ];
  ranked.sort((a, b) => b[1] - a[1]);
  const dominant: string[] = [];
  if (ranked[0] && ranked[0][1] >= 0.22) dominant.push(ranked[0][0]);
  if (ranked[1] && ranked[1][1] >= 0.32 && ranked[1][0] !== dominant[0]) dominant.push(ranked[1][0]);

  return { weights, dominant, svChangeCount, svStd: round(svStd, 3), offGridRatio: round(offGridRatio, 3) };
}

export function buildSegmentAndDetailMetrics(input: SegmentDetailInput): SegmentDetailOutput {
  const {
    notes,
    timingPoints = [],
    scrollVelocities = [],
    breakPeriods = [],
    pauses,
    simEvents,
    unmatchedEvents,
    unmatchedByCol,
    colCounts,
    colOffsetsReal,
    headOffsetsReal,
    tailOffsetsReal,
    hasRd,
    lnHasSeparate,
    accuracyMode,
    calculateAccuracy,
  } = input;
  const rate = input.rate > 0 ? input.rate : 1;

  if (!notes.length) {
    return { segments: [], missBursts: [], colStats: [], lnDetail: null };
  }

  const firstNoteTime = notes[0].time;
  const lastNoteEnd = notes.reduce((mx, n) => Math.max(mx, n.endTime || n.time), firstNoteTime);
  const winMs = WINDOW_REAL_MS * rate;
  const totalChartMs = Math.max(0, lastNoteEnd - firstNoteTime);
  const maxSegs = Math.max(1, Math.ceil(totalChartMs / winMs));
  const pauseRanges = normalizePauseRanges(pauses);

  interface Bucket {
    segIdx: number;
    winStart: number;
    winEnd: number;
    notes: WorkerNote[];
    counts: number[];
    offsets: number[];
    unmatched: number;
    headBad: number;
    headMiss: number;
    tailBad: number;
    tailMiss: number;
  }

  const buckets: Bucket[] = [];
  for (let i = 0; i < maxSegs; i++) {
    const winStart = firstNoteTime + i * winMs;
    const winEnd = Math.min(lastNoteEnd + 1, winStart + winMs);
    buckets.push({
      segIdx: i,
      winStart,
      winEnd,
      notes: [],
      counts: [0, 0, 0, 0, 0, 0, 0],
      offsets: [],
      unmatched: 0,
      headBad: 0,
      headMiss: 0,
      tailBad: 0,
      tailMiss: 0,
    });
  }

  const getBucketIdx = (t: number): number => {
    if (t <= firstNoteTime) return 0;
    const idx = Math.floor((t - firstNoteTime) / winMs);
    return Math.max(0, Math.min(maxSegs - 1, idx));
  };

  for (let i = 0; i < notes.length; i++) {
    buckets[getBucketIdx(notes[i].time)].notes.push(notes[i]);
  }

  const missesSorted: Array<{
    time: number;
    part: WorkerJudgeEvent["part"];
    noteIndex: number;
  }> = [];

  let headEarlyBad = 0, headLateBad = 0, tailEarlyBad = 0, tailLateBad = 0;
  let shortLnCount = 0, shortLnTailErr = 0, longLnCount = 0, longLnTailErr = 0;

  for (let i = 0; i < simEvents.length; i++) {
    const ev = simEvents[i];
    if (!ev.judgment || ev.judgment < 1 || ev.judgment > 6) continue;
    const b = buckets[getBucketIdx(ev.time)];
    b.counts[ev.judgment]++;
    const offReal = ev.offsetMs / rate;
    if (ev.judgment <= 5 && Number.isFinite(offReal)) {
      b.offsets.push(offReal);
    }
    if (ev.part === "hold-head") {
      if (ev.judgment === 6) b.headMiss++;
      else if (ev.judgment >= 4) b.headBad++;
      if (lnHasSeparate && ev.judgment >= 4 && Number.isFinite(offReal)) {
        if (offReal <= -EARLY_LATE_BAD_MS) headEarlyBad++;
        else if (offReal >= EARLY_LATE_BAD_MS) headLateBad++;
      }
    } else if (ev.part === "hold-tail") {
      if (ev.judgment === 6) b.tailMiss++;
      else if (ev.judgment >= 4) b.tailBad++;
      if (lnHasSeparate) {
        if (ev.judgment >= 4 && Number.isFinite(offReal)) {
          if (offReal <= -EARLY_LATE_BAD_MS) tailEarlyBad++;
          else if (offReal >= EARLY_LATE_BAD_MS) tailLateBad++;
        }
        const srcNote = notes[ev.noteIndex];
        if (srcNote && srcNote.isHold) {
          const durReal = Math.max(0, (srcNote.endTime - srcNote.time) / rate);
          const isErr = ev.judgment >= 4;
          if (durReal <= SHORT_LN_MAX_REAL_MS) {
            shortLnCount++;
            if (isErr) shortLnTailErr++;
          } else {
            longLnCount++;
            if (isErr) longLnTailErr++;
          }
        }
      }
    }
    if (ev.judgment === 6) {
      missesSorted.push({ time: ev.time, part: ev.part, noteIndex: ev.noteIndex });
    }
  }

  for (let i = 0; i < unmatchedEvents.length; i++) {
    buckets[getBucketIdx(unmatchedEvents[i].time)].unmatched++;
  }

  const segByIdx = new Map<number, ReplaySegmentMetric>();
  const segments: ReplaySegmentMetric[] = [];
  const pausePad = 500 * rate;

  for (let i = 0; i < buckets.length; i++) {
    const b = buckets[i];
    const spanEnd = i === buckets.length - 1 ? lastNoteEnd : b.winEnd;
    const realSec = Math.max(0, (spanEnd - b.winStart) / (1000 * rate));
    if (realSec < MIN_TAIL_REAL_SEC || b.notes.length < MIN_SEGMENT_NOTES) continue;

    let hasPause = false;
    for (const pr of pauseRanges) {
      if (pr.end >= b.winStart - pausePad && pr.start <= spanEnd + pausePad) {
        hasPause = true;
        break;
      }
    }
    let breakOv = 0;
    for (const bp of breakPeriods) {
      breakOv += overlapMs(b.winStart, spanEnd, bp.startTime, bp.endTime);
    }
    const winChartDur = Math.max(1, spanEnd - b.winStart);
    const hasPauseOrBreak = hasPause || breakOv / winChartDur >= 0.5;

    const judgedCount = b.counts[1] + b.counts[2] + b.counts[3] + b.counts[4] + b.counts[5] + b.counts[6];
    const badCount = b.counts[4] + b.counts[5];
    const missCount = b.counts[6];
    const acc = judgedCount > 0 ? calculateAccuracy(b.counts, accuracyMode) : 0;
    const holdCount = b.notes.reduce((s, nt) => s + (nt.isHold ? 1 : 0), 0);
    const { weights, dominant, svChangeCount, svStd, offGridRatio } = classifyWindowPatterns(
      b.notes, b.winStart, spanEnd, rate, timingPoints, scrollVelocities,
    );

    const seg: ReplaySegmentMetric = {
      seg_idx: b.segIdx,
      start_sec: round((b.winStart - firstNoteTime) / (1000 * rate), 2),
      end_sec: round((spanEnd - firstNoteTime) / (1000 * rate), 2),
      real_sec: round(realSec, 2),
      notes: b.notes.length,
      nps: round(b.notes.length / realSec, 2),
      ln_ratio: round(holdCount / b.notes.length, 3),
      has_pause_or_break: hasPauseOrBreak,
      acc: round(acc, 2),
      miss_count: missCount,
      bad_count: badCount,
      judged_count: judgedCount,
      offset_avg_ms: round(mean(b.offsets), 2),
      offset_std_ms: round(stdDev(b.offsets), 2),
      unmatched_taps: b.unmatched,
      head_bad: b.headBad,
      head_miss: b.headMiss,
      tail_bad: b.tailBad,
      tail_miss: b.tailMiss,
      pattern_weights: weights,
      dominant_patterns: dominant,
      sv_change_count: svChangeCount,
      sv_std: svStd,
      off_grid_ratio: offGridRatio,
    };
    segments.push(seg);
    segByIdx.set(seg.seg_idx, seg);
  }

  // Miss bursts (<=400ms real gap OR <=1800ms real span from burst start, min >=3 misses)
  missesSorted.sort((a, b) => a.time - b.time);
  const missBursts: ReplayMissBurst[] = [];
  const nearPauseChartPad = PAUSE_NEAR_REAL_MS * rate;
  const isNearPause = (tStart: number, tEnd: number, seg: ReplaySegmentMetric | undefined): boolean => {
    for (const pr of pauseRanges) {
      if (pr.end >= tStart - nearPauseChartPad && pr.start <= tEnd + nearPauseChartPad) return true;
    }
    return Boolean(seg?.has_pause_or_break);
  };

  let cur: typeof missesSorted = [];
  const flushBurst = () => {
    if (cur.length < BURST_MIN_MISSES) {
      cur = [];
      return;
    }
    const bStart = cur[0].time;
    const bEnd = cur[cur.length - 1].time;
    const spanRealMs = (bEnd - bStart) / rate;
    // Require >= 2 distinct time rows (>=45ms real span) so one dropped 3-4K LN/CJ chord
    // does not inflate miss bursts artificially.
    let distinctRows = 1;
    let lastRowTime = cur[0].time;
    const rowTolChartMs = BURST_DISTINCT_ROW_TOL_REAL_MS * rate;
    for (let i = 1; i < cur.length; i++) {
      if (cur[i].time - lastRowTime > rowTolChartMs) {
        distinctRows++;
        lastRowTime = cur[i].time;
      }
    }
    if (distinctRows < 2 || spanRealMs < BURST_MIN_SPAN_REAL_MS) {
      cur = [];
      return;
    }
    const lnMissCount = cur.reduce(
      (s, m) => s + (m.part === "hold-tail" || m.part === "hold-break" ? 1 : 0),
      0,
    );
    const segIdx = getBucketIdx(bStart);
    const seg = segByIdx.get(segIdx);
    const doms: string[] = [];
    if (lnMissCount > cur.length * 0.5) {
      doms.push("ln");
    }
    if (seg) {
      for (const p of seg.dominant_patterns) {
        if (!doms.includes(p)) doms.push(p);
        if (doms.length >= 2) break;
      }
    }
    missBursts.push({
      start_sec: round((bStart - firstNoteTime) / (1000 * rate), 2),
      len_sec: round((bEnd - bStart) / (1000 * rate), 2),
      miss_count: cur.length,
      seg_idx: segIdx,
      dominant_patterns: doms.slice(0, 2),
      nps: seg ? seg.nps : 0,
      near_pause: isNearPause(bStart, bEnd, seg),
      ln_miss_count: lnMissCount,
    });
    cur = [];
  };

  for (let i = 0; i < missesSorted.length; i++) {
    const m = missesSorted[i];
    if (!cur.length) {
      cur.push(m);
      continue;
    }
    const dtPrevReal = (m.time - cur[cur.length - 1].time) / rate;
    const spanReal = (m.time - cur[0].time) / rate;
    if (dtPrevReal <= BURST_MAX_GAP_REAL_MS || spanReal <= BURST_MAX_SPAN_REAL_MS) {
      cur.push(m);
    } else {
      flushBurst();
      cur.push(m);
    }
  }
  flushBurst();

  // Per-column stats (only when !hasRd so K1..K4 map to real physical fingers)
  const colStats: ReplayColumnStat[] = [];
  if (!hasRd) {
    const colNoteTotals = [0, 0, 0, 0];
    for (let i = 0; i < notes.length; i++) {
      const c = notes[i].column;
      if (c >= 0 && c < 4) colNoteTotals[c]++;
    }
    for (let c = 0; c < 4; c++) {
      const offs = colOffsetsReal[c] || [];
      const u = unmatchedByCol[c] || 0;
      const tot = colNoteTotals[c];
      colStats.push({
        col: c + 1,
        avg_ms: round(mean(offs), 2),
        median_ms: round(median(offs), 2),
        std_ms: round(stdDev(offs), 2),
        unmatched_taps: u,
        unmatched_pct: round(tot > 0 ? (u / tot) * 100 : 0, 2),
        miss_count: colCounts[c]?.[6] ?? 0,
        acc: round(calculateAccuracy(colCounts[c] ?? [0, 0, 0, 0, 0, 0, 0], accuracyMode), 2),
      });
    }
  }

  // Extended LN detail
  const lnDetail: ReplayLnDetail | null = lnHasSeparate
    ? {
        head_median_ms: headOffsetsReal.length ? round(median(headOffsetsReal), 2) : null,
        head_std_ms: round(stdDev(headOffsetsReal), 2),
        tail_median_ms: tailOffsetsReal.length ? round(median(tailOffsetsReal), 2) : null,
        tail_std_ms: round(stdDev(tailOffsetsReal), 2),
        tail_early_bad: tailEarlyBad,
        tail_late_bad: tailLateBad,
        head_early_bad: headEarlyBad,
        head_late_bad: headLateBad,
        short_ln_count: shortLnCount,
        short_ln_tail_err: shortLnTailErr,
        short_ln_tail_err_rate: round(shortLnCount > 0 ? shortLnTailErr / shortLnCount : 0, 4),
        long_ln_count: longLnCount,
        long_ln_tail_err: longLnTailErr,
        long_ln_tail_err_rate: round(longLnCount > 0 ? longLnTailErr / longLnCount : 0, 4),
      }
    : null;

  return { segments, missBursts, colStats, lnDetail };
}
