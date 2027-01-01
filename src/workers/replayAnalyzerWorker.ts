import { parseManiaBeatmap } from "../vendor/replay-judge/beatmap";
import { decodeLzma } from "../vendor/replay-judge/lzma";
import {
  applyManiaReplayModsToNotes,
  buildReplaySegments,
  calculateReplayAccuracy,
  getManiaReplayHitWindows,
  getManiaReplayModAcronym,
  getManiaReplayModSetting,
  getManiaReplayRuleset,
  simulateManiaReplayJudgements,
} from "../vendor/replay-judge/mania-replay-judgement";
import { decodeStableManiaReplayFrames } from "../vendor/replay-judge/stable-frames";
import { buildSegmentAndDetailMetrics, type UnmatchedTapEvent } from "./replaySegmentMetrics";

const CURRENT_ANALYZER_VERSION = 3;

interface WorkerRequest {
  sha256: string;
  beatmapMd5: string;
  beatmapId: string | null;
  playedAt: number;
  fileSize: number;
  expectedUserId: string;
  osrB64: string;
  osuText: string;
}

interface WorkerSkip {
  ok: false;
  sha256: string;
  status: string;
}

interface WorkerOk {
  ok: true;
  diag: {
    sha256: string;
    beatmap_md5: string;
    beatmap_id: string | null;
    beatmapset_id: number | null;
    title: string;
    artist: string;
    version: string;
    online_id: string | null;
    user_id: string;
    played_at: number;
    file_size: number;
    mods_json: string;
    rate_pct: number;
    is_classic: boolean;
    has_mr: boolean;
    has_rd: boolean;
    ln_ratio: number;
    note_count: number;
    hold_count: number;
    n320: number;
    n300: number;
    n200: number;
    n100: number;
    n50: number;
    n_miss: number;
    acc_hdr: number;
    sim_acc_diff: number;
    avg_offset_ms: number;
    median_offset_ms: number;
    std_offset_ms: number;
    col_acc_json: string;
    col_miss_json: string;
    first_half_acc: number;
    second_half_acc: number;
    first_half_miss: number;
    second_half_miss: number;
    unmatched_taps: number;
    unmatched_tap_pct: number;
    ln_has_separate: boolean;
    ln_head_avg_ms: number | null;
    ln_head_bad: number;
    ln_head_miss: number;
    ln_tail_avg_ms: number | null;
    ln_tail_bad: number;
    ln_tail_miss: number;
    pause_count: number;
    analyzer_version: number;
    segments_json: string;
    miss_bursts_json: string;
    col_stats_json: string;
    ln_detail_json: string | null;
  };
}

const BLOCKED_MODS = new Set([
  "AT", "CN", "RX", "AP", "DS",
  "1K", "2K", "3K", "5K", "6K", "7K", "8K", "9K", "10K",
]);

function b64ToBytes(b64: string): Uint8Array {
  const bin = atob(b64);
  const out = new Uint8Array(bin.length);
  for (let i = 0; i < bin.length; i++) out[i] = bin.charCodeAt(i);
  return out;
}

function readUleb(buf: Uint8Array, st: { off: number }): number {
  let res = 0;
  let shift = 0;
  while (st.off < buf.length) {
    const b = buf[st.off++];
    res |= (b & 0x7f) << shift;
    if ((b & 0x80) === 0) break;
    shift += 7;
  }
  return res >>> 0;
}

const utf8Decoder = new TextDecoder("utf-8");

function readOsuStr(buf: Uint8Array, st: { off: number }): string {
  const flag = buf[st.off++];
  if (flag === 0x00) return "";
  if (flag !== 0x0b) throw new Error("bad_str_flag");
  const len = readUleb(buf, st);
  const slice = buf.subarray(st.off, st.off + len);
  st.off += len;
  return utf8Decoder.decode(slice);
}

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

function analyze(req: WorkerRequest): WorkerOk | WorkerSkip {
  const buf = b64ToBytes(req.osrB64);
  const view = new DataView(buf.buffer, buf.byteOffset, buf.byteLength);
  const st = { off: 0 };

  const mode = buf[st.off++];
  const version = view.getInt32(st.off, true);
  st.off += 4;
  if (mode !== 3 || version < 30_000_000) {
    return { ok: false, sha256: req.sha256, status: "not_replay" };
  }

  readOsuStr(buf, st); // beatmap md5
  readOsuStr(buf, st); // player name
  readOsuStr(buf, st); // replay md5
  const n300 = view.getUint16(st.off, true); st.off += 2;
  const n100 = view.getUint16(st.off, true); st.off += 2;
  const n50 = view.getUint16(st.off, true); st.off += 2;
  const n320 = view.getUint16(st.off, true); st.off += 2;
  const n200 = view.getUint16(st.off, true); st.off += 2;
  const nMiss = view.getUint16(st.off, true); st.off += 2;
  st.off += 11; // score(4) + combo(2) + perfect(1) + mods(4)
  readOsuStr(buf, st); // lifebar
  st.off += 8; // ticks
  const compLen = view.getInt32(st.off, true);
  st.off += 4;
  if (compLen <= 0 || st.off + compLen > buf.length) {
    return { ok: false, sha256: req.sha256, status: "parse_error" };
  }
  const lzmaFrames = buf.subarray(st.off, st.off + compLen);
  st.off += compLen;

  let onlineId: string | null = null;
  if (st.off + 8 <= buf.length) {
    onlineId = view.getBigInt64(st.off, true).toString();
    st.off += 8;
  }

  let meta: Record<string, any> | null = null;
  if (st.off + 4 <= buf.length) {
    const metaLen = view.getUint32(st.off, true);
    st.off += 4;
    if (metaLen > 0 && st.off + metaLen <= buf.length) {
      const mBuf = buf.subarray(st.off, st.off + metaLen);
      const decMeta = decodeLzma(mBuf, { maxOutputBytes: 4 * 1024 * 1024 });
      meta = JSON.parse(utf8Decoder.decode(decMeta));
    }
  }

  // Strictly keep ONLY this player's osu!lazer replays
  if (!meta || meta.user_id == null || String(meta.user_id) !== String(req.expectedUserId)) {
    return { ok: false, sha256: req.sha256, status: "other_user" };
  }

  const mods: any[] = Array.isArray(meta.mods) ? meta.mods : [];
  const acronyms: string[] = mods.map((m) => String(getManiaReplayModAcronym(m)).toUpperCase());
  for (const ac of acronyms) {
    if (BLOCKED_MODS.has(ac)) {
      return { ok: false, sha256: req.sha256, status: "blocked_mod" };
    }
  }

  const osuModeMatch = req.osuText.match(/^Mode:\s*(\d+)/m);
  const osuMode = osuModeMatch ? Number(osuModeMatch[1]) : 3;
  const chart = parseManiaBeatmap(req.osuText);
  if (chart.keyCount !== 4 || !chart.notes || chart.notes.length < 30) {
    return { ok: false, sha256: req.sha256, status: chart.keyCount !== 4 ? "non_4k" : "retry" };
  }

  // NOTE: applyManiaReplayModsToNotes ALREADY mirrors note columns for MR.
  // Therefore ev.column emitted below is the physical finger (0..3 = K1..K4).
  // DO NOT flip ev.column a second time!
  const notes = applyManiaReplayModsToNotes(chart.notes, 4, mods, {
    timingPoints: chart.timingPoints,
  });
  const holdsCount = notes.filter((n: any) => n.isHold).length;
  const lnRatio = notes.length > 0 ? holdsCount / notes.length : 0;

  // Decode replay frames
  const rawBytes = decodeLzma(lzmaFrames, { maxOutputBytes: 32 * 1024 * 1024 });
  const rawStr = utf8Decoder.decode(rawBytes);
  const rawFrames: Array<{ time: number; mouseX: number; mouseY: number; buttonState: number }> = [];
  let t = 0;
  for (const part of rawStr.split(",")) {
    if (!part) continue;
    const p = part.split("|");
    if (p.length < 4) continue;
    const w = Number(p[0]);
    const x = Number(p[1]);
    const y = Number(p[2]);
    if (w === -12345) continue;
    t += w;
    rawFrames.push({ time: t, mouseX: x, mouseY: y, buttonState: Math.round(x) });
  }
  const frames = decodeStableManiaReplayFrames(rawFrames);
  const lastNoteEnd = notes.reduce((mx: number, n: any) => Math.max(mx, n.endTime || n.time), 0);
  const lastFrameTime = frames.length ? frames[frames.length - 1].time : 0;

  // Retry / incomplete play filter (maximum_statistics.perfect with fallback)
  const hdrCounts = [0, n320, n300, n200, n100, n50, nMiss];
  const hdrTotal = n320 + n300 + n200 + n100 + n50 + nMiss;
  const maxPerf = Number(meta?.maximum_statistics?.perfect);
  const isComplete = Number.isFinite(maxPerf) && maxPerf > 0
    ? hdrTotal >= maxPerf * 0.95
    : hdrTotal >= notes.length * 0.95 && lastFrameTime >= lastNoteEnd - 2500;
  if (!isComplete) {
    return { ok: false, sha256: req.sha256, status: "retry" };
  }

  let speedOverride: number | undefined;
  let odOverride: number | undefined;
  for (const m of mods) {
    const ac = String(getManiaReplayModAcronym(m)).toUpperCase();
    if (ac === "DT" || ac === "NC" || ac === "HT" || ac === "DC") {
      const sc = Number(getManiaReplayModSetting(m, ["speed_change", "speedChange"]));
      if (Number.isFinite(sc) && sc > 0) speedOverride = sc;
    }
    if (ac === "DA") {
      const od = Number(getManiaReplayModSetting(m, ["overall_difficulty", "overallDifficulty"]));
      if (Number.isFinite(od)) odOverride = od;
    }
  }

  const rawOd = odOverride !== undefined ? odOverride : chart.od;
  const ruleset = getManiaReplayRuleset(true, acronyms, osuMode !== 3, speedOverride);
  const windows = getManiaReplayHitWindows(rawOd, ruleset);
  const totalDur = Math.max(chart.totalLength || 0, lastNoteEnd, lastFrameTime) + 2000;
  const segments = buildReplaySegments(frames, 4, totalDur);

  const sim = simulateManiaReplayJudgements(
    notes,
    segments,
    4,
    windows,
    ruleset.accuracyMode,
    {
      lazerNoReleaseTails: acronyms.includes("NR"),
      legacyReplayFrameRounding: false,
      speedMultiplier: ruleset.speedMultiplier,
    },
  );

  const simCounts = [0, 0, 0, 0, 0, 0, 0];
  const colCounts = [
    [0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 0],
  ];
  const halfCounts = [
    [0, 0, 0, 0, 0, 0, 0],
    [0, 0, 0, 0, 0, 0, 0],
  ];
  const midTime = (notes[0].time + lastNoteEnd) * 0.5;
  const rate = ruleset.speedMultiplier > 0 ? ruleset.speedMultiplier : 1;

  const offsetsReal: number[] = [];
  const colOffsetsReal: number[][] = [[], [], [], []];
  const headOff: number[] = [];
  const tailOff: number[] = [];
  let headBad = 0, headMiss = 0, tailBad = 0, tailMiss = 0;
  let headEvents = 0, tailEvents = 0, combinedEvents = 0;

  for (const ev of sim.events) {
    if (ev.part === "hold-head") headEvents++;
    else if (ev.part === "hold-tail") tailEvents++;
    else if (ev.part === "hold-combined") combinedEvents++;

    if (!ev.judgment || ev.judgment < 1 || ev.judgment > 6) continue;
    simCounts[ev.judgment]++;
    if (ev.column >= 0 && ev.column < 4) colCounts[ev.column][ev.judgment]++;
    halfCounts[ev.time < midTime ? 0 : 1][ev.judgment]++;

    const offR = ev.offsetMs / rate;
    if (ev.judgment <= 5 && Number.isFinite(offR)) {
      offsetsReal.push(offR);
      if (ev.column >= 0 && ev.column < 4) colOffsetsReal[ev.column].push(offR);
      if (ev.part === "hold-head") headOff.push(offR);
      if (ev.part === "hold-tail") tailOff.push(offR);
    }
    if (ev.part === "hold-head") {
      if (ev.judgment === 6) headMiss++;
      else if (ev.judgment >= 4) headBad++;
    } else if (ev.part === "hold-tail") {
      if (ev.judgment === 6) tailMiss++;
      else if (ev.judgment >= 4) tailBad++;
    }
  }

  // Exact acc & counts from .osr header; simulator strictly checked against 0.4% guard
  const accHdr = calculateReplayAccuracy(hdrCounts, ruleset.accuracyMode);
  const accSim = calculateReplayAccuracy(simCounts, ruleset.accuracyMode);
  const simAccDiff = Math.abs(accSim - accHdr);
  if (!Number.isFinite(simAccDiff) || simAccDiff > 0.4) {
    return { ok: false, sha256: req.sha256, status: "sim_mismatch" };
  }

  // Real 1-to-1 unmatched press counter during active chart sections only
  // (ignores intro/outro taps, empty breaks >400ms real from any note, fast jacks, and LN regrabs)
  const noteTimes = notes.map((n: any) => n.time).sort((a: number, b: number) => a - b);
  const firstNoteTime = noteTimes[0];
  const nearWindow = 400 * rate;
  const isNearAnyNote = (ts: number): boolean => {
    let lo = 0;
    let hi = noteTimes.length;
    while (lo < hi) {
      const mid = (lo + hi) >> 1;
      if (noteTimes[mid] < ts) lo = mid + 1;
      else hi = mid;
    }
    const dRight = lo < noteTimes.length ? Math.abs(noteTimes[lo] - ts) : Infinity;
    const dLeft = lo > 0 ? Math.abs(noteTimes[lo - 1] - ts) : Infinity;
    return Math.min(dRight, dLeft) <= nearWindow;
  };

  let unmatchedTaps = 0;
  const unmatchedByCol: number[] = [0, 0, 0, 0];
  const unmatchedEvents: UnmatchedTapEvent[] = [];
  for (let col = 0; col < 4; col++) {
    const colNotes = notes
      .filter((n: any) => n.column === col)
      .sort((a: any, b: any) => a.time - b.time);
    const colSegs = segments[col] || [];
    let ni = 0;
    for (let si = 0; si < colSegs.length; si++) {
      const segStart = colSegs[si].start;
      while (ni < colNotes.length) {
        const cn = colNotes[ni];
        const endRef = cn.isHold ? Math.max(cn.endTime, cn.time) : cn.time;
        if (endRef + windows.miss < segStart) ni++;
        else break;
      }
      if (ni < colNotes.length && Math.abs(segStart - colNotes[ni].time) <= windows.miss) {
        ni++;
        continue;
      }
      let isRegrab = false;
      for (let k = Math.max(0, ni - 1); k <= Math.min(colNotes.length - 1, ni); k++) {
        const cn = colNotes[k];
        if (cn && cn.isHold && segStart >= cn.time && segStart <= cn.endTime + windows.miss) {
          isRegrab = true;
          break;
        }
      }
      if (isRegrab) continue;
      if (segStart < firstNoteTime - windows.miss || segStart > lastNoteEnd + windows.miss) continue;
      if (!isNearAnyNote(segStart)) continue;
      unmatchedTaps++;
      unmatchedByCol[col]++;
      unmatchedEvents.push({ col, time: segStart });
    }
  }
  const unmatchedTapPct = notes.length > 0 ? (unmatchedTaps / notes.length) * 100 : 0;
  const hasMr = acronyms.includes("MR");
  const hasRd = acronyms.includes("RD");
  const colAccArr = hasRd
    ? []
    : [0, 1, 2, 3].map((c) => Number(calculateReplayAccuracy(colCounts[c], ruleset.accuracyMode).toFixed(2)));
  const colMissArr = hasRd ? [] : [0, 1, 2, 3].map((c) => colCounts[c][6]);

  const lnHasSeparate = holdsCount >= 30 && headEvents > 0 && tailEvents > 0 && combinedEvents === 0;
  const detail = buildSegmentAndDetailMetrics({
    notes,
    timingPoints: chart.timingPoints,
    scrollVelocities: chart.scrollVelocities,
    breakPeriods: chart.breakPeriods,
    pauses: Array.isArray(meta.pauses) ? meta.pauses : [],
    simEvents: sim.events,
    unmatchedEvents,
    unmatchedByCol,
    colCounts,
    colOffsetsReal,
    headOffsetsReal: headOff,
    tailOffsetsReal: tailOff,
    rate,
    hasRd,
    lnHasSeparate,
    accuracyMode: ruleset.accuracyMode,
    calculateAccuracy: calculateReplayAccuracy,
  });
  const oidClean = onlineId && onlineId !== "-1" ? onlineId : (meta.online_id != null ? String(meta.online_id) : null);

  return {
    ok: true,
    diag: {
      sha256: req.sha256,
      beatmap_md5: req.beatmapMd5,
      beatmap_id: req.beatmapId,
      beatmapset_id: typeof chart.beatmapsetId === "number" ? chart.beatmapsetId : null,
      title: String(chart.title || ""),
      artist: String(chart.artist || ""),
      version: String(chart.version || ""),
      online_id: oidClean,
      user_id: String(meta.user_id),
      played_at: req.playedAt,
      file_size: req.fileSize,
      mods_json: JSON.stringify(mods),
      rate_pct: Math.round(rate * 100),
      is_classic: ruleset.useClassicWindows,
      has_mr: hasMr,
      has_rd: hasRd,
      ln_ratio: Number(lnRatio.toFixed(4)),
      note_count: notes.length,
      hold_count: holdsCount,
      n320,
      n300,
      n200,
      n100,
      n50,
      n_miss: nMiss,
      acc_hdr: Number(accHdr.toFixed(4)),
      sim_acc_diff: Number(simAccDiff.toFixed(4)),
      avg_offset_ms: Number(mean(offsetsReal).toFixed(2)),
      median_offset_ms: Number(median(offsetsReal).toFixed(2)),
      std_offset_ms: Number(stdDev(offsetsReal).toFixed(2)),
      col_acc_json: JSON.stringify(colAccArr),
      col_miss_json: JSON.stringify(colMissArr),
      first_half_acc: Number(calculateReplayAccuracy(halfCounts[0], ruleset.accuracyMode).toFixed(2)),
      second_half_acc: Number(calculateReplayAccuracy(halfCounts[1], ruleset.accuracyMode).toFixed(2)),
      first_half_miss: halfCounts[0][6],
      second_half_miss: halfCounts[1][6],
      unmatched_taps: unmatchedTaps,
      unmatched_tap_pct: Number(unmatchedTapPct.toFixed(2)),
      ln_has_separate: lnHasSeparate,
      ln_head_avg_ms: lnHasSeparate && headOff.length ? Number(mean(headOff).toFixed(2)) : null,
      ln_head_bad: lnHasSeparate ? headBad : 0,
      ln_head_miss: lnHasSeparate ? headMiss : 0,
      ln_tail_avg_ms: lnHasSeparate && tailOff.length ? Number(mean(tailOff).toFixed(2)) : null,
      ln_tail_bad: lnHasSeparate ? tailBad : 0,
      ln_tail_miss: lnHasSeparate ? tailMiss : 0,
      pause_count: Array.isArray(meta.pauses) ? meta.pauses.length : 0,
      analyzer_version: CURRENT_ANALYZER_VERSION,
      segments_json: JSON.stringify(detail.segments),
      miss_bursts_json: JSON.stringify(detail.missBursts),
      col_stats_json: JSON.stringify(detail.colStats),
      ln_detail_json: detail.lnDetail ? JSON.stringify(detail.lnDetail) : null,
    },
  };
}

self.onmessage = (ev: MessageEvent<WorkerRequest>) => {
  try {
    const res = analyze(ev.data);
    self.postMessage(res);
  } catch {
    self.postMessage({ ok: false, sha256: ev.data.sha256, status: "parse_error" } satisfies WorkerSkip);
  }
};