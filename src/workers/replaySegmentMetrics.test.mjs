import assert from "node:assert/strict";
import { test } from "node:test";
import { buildSegmentAndDetailMetrics } from "./replaySegmentMetrics.ts";

const dummyAcc = (counts) => {
  const tot = counts[1] + counts[2] + counts[3] + counts[4] + counts[5] + counts[6];
  if (!tot) return 100;
  const num = counts[1] * 305 + counts[2] * 300 + counts[3] * 200 + counts[4] * 100 + counts[5] * 50;
  return (num / (tot * 305)) * 100;
};

function makeEvents(notes, judgeFn) {
  return notes.map((n, i) => ({
    column: n.column,
    judgment: 1,
    noteIndex: i,
    offsetMs: 0,
    part: n.isHold ? "hold-head" : "note",
    time: n.time,
    ...(judgeFn ? judgeFn(i, n) : {}),
  }));
}

test("classifies stream window accurately (incl. 200ms trill turns)", () => {
  const notes = [];
  const cols = [0, 1, 2, 3, 2, 1];
  for (let i = 0; i < 60; i++) {
    notes.push({ column: cols[i % cols.length], time: i * 100, endTime: i * 100, isHold: false });
  }
  const out = buildSegmentAndDetailMetrics({
    notes,
    timingPoints: [{ time: 0, beatLength: 400 }],
    simEvents: makeEvents(notes),
    unmatchedEvents: [],
    unmatchedByCol: [0, 0, 0, 0],
    colCounts: [[0, 15, 0, 0, 0, 0, 0], [0, 15, 0, 0, 0, 0, 0], [0, 15, 0, 0, 0, 0, 0], [0, 15, 0, 0, 0, 0, 0]],
    colOffsetsReal: [[0], [0], [0], [0]],
    headOffsetsReal: [],
    tailOffsetsReal: [],
    rate: 1,
    hasRd: false,
    lnHasSeparate: false,
    accuracyMode: "lazer",
    calculateAccuracy: dummyAcc,
  });
  assert.equal(out.segments.length, 1);
  assert.ok(out.segments[0].pattern_weights.stream > 0.85, `stream=${out.segments[0].pattern_weights.stream}`);
  assert.ok(out.segments[0].dominant_patterns.includes("stream"));
});

test("classifies chordjack and jack/speedjack windows", () => {
  const cjNotes = [];
  for (let i = 0; i < 24; i++) {
    const t = i * 200;
    const cols = i % 2 === 0 ? [0, 1, 2] : [0, 1, 3];
    for (const c of cols) cjNotes.push({ column: c, time: t, endTime: t, isHold: false });
  }
  const cjOut = buildSegmentAndDetailMetrics({
    notes: cjNotes,
    timingPoints: [{ time: 0, beatLength: 400 }],
    simEvents: makeEvents(cjNotes),
    unmatchedEvents: [],
    unmatchedByCol: [0, 0, 0, 0],
    colCounts: [[0, 24, 0, 0, 0, 0, 0], [0, 24, 0, 0, 0, 0, 0], [0, 12, 0, 0, 0, 0, 0], [0, 12, 0, 0, 0, 0, 0]],
    colOffsetsReal: [[0], [0], [0], [0]],
    headOffsetsReal: [],
    tailOffsetsReal: [],
    rate: 1,
    hasRd: false,
    lnHasSeparate: false,
    accuracyMode: "lazer",
    calculateAccuracy: dummyAcc,
  });
  assert.ok(cjOut.segments[0].pattern_weights.chordjack > 0.5, `cj=${cjOut.segments[0].pattern_weights.chordjack}`);
  assert.ok(cjOut.segments[0].dominant_patterns.includes("chordjack"));

  // Pure consecutive single-note jacks (column repeats directly on adjacent rows <=185ms)
  const sjNotes = [];
  for (let i = 0; i < 40; i++) {
    const col = Math.floor(i / 4) % 4;
    sjNotes.push({ column: col, time: i * 140, endTime: i * 140, isHold: false });
  }
  const sjOut = buildSegmentAndDetailMetrics({
    notes: sjNotes,
    timingPoints: [{ time: 0, beatLength: 400 }],
    simEvents: makeEvents(sjNotes),
    unmatchedEvents: [],
    unmatchedByCol: [0, 0, 0, 0],
    colCounts: [[0, 10, 0, 0, 0, 0, 0], [0, 10, 0, 0, 0, 0, 0], [0, 10, 0, 0, 0, 0, 0], [0, 10, 0, 0, 0, 0, 0]],
    colOffsetsReal: [[0], [0], [0], [0]],
    headOffsetsReal: [],
    tailOffsetsReal: [],
    rate: 1,
    hasRd: false,
    lnHasSeparate: false,
    accuracyMode: "lazer",
    calculateAccuracy: dummyAcc,
  });
  assert.ok(sjOut.segments[0].pattern_weights.speedjack > 0.6, `sj=${sjOut.segments[0].pattern_weights.speedjack}`);
  assert.ok(sjOut.segments[0].dominant_patterns.includes("speedjack"));
});

test("180 BPM JS/Stream with single-column 1/2-beat anchors does NOT get dominant speedjack", () => {
  // 180 BPM: 1/4 = 83.3ms, 1/2 = 166.7ms (col 0 repeats every 166.7ms as anchor, NOT consecutive jack!)
  const notes = [];
  const pattern = [[0, 2], [1], [0], [3], [0, 2], [3], [0], [1]];
  for (let i = 0; i < 64; i++) {
    const t = Math.round(i * 83.33);
    for (const c of pattern[i % pattern.length]) {
      notes.push({ column: c, time: t, endTime: t, isHold: false });
    }
  }
  const out = buildSegmentAndDetailMetrics({
    notes,
    timingPoints: [{ time: 0, beatLength: 333.33 }],
    simEvents: makeEvents(notes),
    unmatchedEvents: [],
    unmatchedByCol: [0, 0, 0, 0],
    colCounts: [[0, 16, 0, 0, 0, 0, 0], [0, 16, 0, 0, 0, 0, 0], [0, 16, 0, 0, 0, 0, 0], [0, 16, 0, 0, 0, 0, 0]],
    colOffsetsReal: [[0], [0], [0], [0]],
    headOffsetsReal: [],
    tailOffsetsReal: [],
    rate: 1,
    hasRd: false,
    lnHasSeparate: false,
    accuracyMode: "lazer",
    calculateAccuracy: dummyAcc,
  });
  assert.ok(out.segments[0].pattern_weights.speedjack < 0.2, `speedjack=${out.segments[0].pattern_weights.speedjack}`);
  assert.ok(!out.segments[0].dominant_patterns.includes("speedjack"), `dom=${out.segments[0].dominant_patterns}`);
  assert.ok(out.segments[0].dominant_patterns.includes("js") || out.segments[0].dominant_patterns.includes("stream"));
});

test("single dropped 3-key LN/CJ chord is NOT counted as a miss burst", () => {
  const notes = [];
  for (let i = 0; i < 20; i++) {
    const t = i * 250;
    for (const c of [0, 1, 2]) {
      notes.push({ column: c, time: t, endTime: t + 180, isHold: true });
    }
  }
  const simEvents = [];
  for (let i = 0; i < notes.length; i++) {
    const n = notes[i];
    const isSingleDroppedChord = n.time === 1000; // all 3 cols missed at exact same timestamp
    simEvents.push({
      column: n.column, judgment: 1, noteIndex: i, offsetMs: 0, part: "hold-head", time: n.time,
    });
    simEvents.push({
      column: n.column, judgment: isSingleDroppedChord ? 6 : 1, noteIndex: i, offsetMs: 0, part: "hold-tail", time: n.endTime,
    });
  }
  const out = buildSegmentAndDetailMetrics({
    notes,
    timingPoints: [{ time: 0, beatLength: 500 }],
    simEvents,
    unmatchedEvents: [],
    unmatchedByCol: [0, 0, 0, 0],
    colCounts: [[0, 39, 0, 0, 0, 0, 1], [0, 39, 0, 0, 0, 0, 1], [0, 39, 0, 0, 0, 0, 1], [0, 0, 0, 0, 0, 0, 0]],
    colOffsetsReal: [[0], [0], [0], [0]],
    headOffsetsReal: [0],
    tailOffsetsReal: [0],
    rate: 1,
    hasRd: false,
    lnHasSeparate: true,
    accuracyMode: "lazer",
    calculateAccuracy: dummyAcc,
  });
  assert.equal(out.missBursts.length, 0, "single 3-key dropped chord must not create a miss burst");
});

test("classifies jumpstream (JS) and handstream (HS)", () => {
  const jsNotes = [];
  let t = 0;
  const jsRows = [[0, 2], [1], [3], [2], [0, 3], [1], [2], [0]];
  for (let i = 0; i < 40; i++) {
    const cols = jsRows[i % jsRows.length];
    for (const c of cols) jsNotes.push({ column: c, time: t, endTime: t, isHold: false });
    t += 120;
  }
  const jsOut = buildSegmentAndDetailMetrics({
    notes: jsNotes,
    timingPoints: [{ time: 0, beatLength: 480 }],
    simEvents: makeEvents(jsNotes),
    unmatchedEvents: [],
    unmatchedByCol: [0, 0, 0, 0],
    colCounts: [[0, 10, 0, 0, 0, 0, 0], [0, 10, 0, 0, 0, 0, 0], [0, 10, 0, 0, 0, 0, 0], [0, 10, 0, 0, 0, 0, 0]],
    colOffsetsReal: [[0], [0], [0], [0]],
    headOffsetsReal: [],
    tailOffsetsReal: [],
    rate: 1,
    hasRd: false,
    lnHasSeparate: false,
    accuracyMode: "lazer",
    calculateAccuracy: dummyAcc,
  });
  assert.ok(jsOut.segments[0].pattern_weights.js > 0.4, `js=${jsOut.segments[0].pattern_weights.js}`);

  const hsNotes = [];
  t = 0;
  const hsRows = [[0, 1, 2], [3], [0, 2], [1], [1, 2, 3], [0], [1, 3], [2]];
  for (let i = 0; i < 40; i++) {
    const cols = hsRows[i % hsRows.length];
    for (const c of cols) hsNotes.push({ column: c, time: t, endTime: t, isHold: false });
    t += 120;
  }
  const hsOut = buildSegmentAndDetailMetrics({
    notes: hsNotes,
    timingPoints: [{ time: 0, beatLength: 480 }],
    simEvents: makeEvents(hsNotes),
    unmatchedEvents: [],
    unmatchedByCol: [0, 0, 0, 0],
    colCounts: [[0, 10, 0, 0, 0, 0, 0], [0, 10, 0, 0, 0, 0, 0], [0, 10, 0, 0, 0, 0, 0], [0, 10, 0, 0, 0, 0, 0]],
    colOffsetsReal: [[0], [0], [0], [0]],
    headOffsetsReal: [],
    tailOffsetsReal: [],
    rate: 1,
    hasRd: false,
    lnHasSeparate: false,
    accuracyMode: "lazer",
    calculateAccuracy: dummyAcc,
  });
  assert.ok(hsOut.segments[0].pattern_weights.hs > 0.35, `hs=${hsOut.segments[0].pattern_weights.hs}`);
});

test("detects tech from triplets WITHOUT SV and tech WITH SV", () => {
  const triNotes = [];
  const bl = 480;
  for (let i = 0; i < 36; i++) {
    const t = Math.round(i * (bl / 3));
    triNotes.push({ column: i % 4, time: t, endTime: t, isHold: false });
  }
  const triOut = buildSegmentAndDetailMetrics({
    notes: triNotes,
    timingPoints: [{ time: 0, beatLength: bl }],
    scrollVelocities: [],
    simEvents: makeEvents(triNotes),
    unmatchedEvents: [],
    unmatchedByCol: [0, 0, 0, 0],
    colCounts: [[0, 9, 0, 0, 0, 0, 0], [0, 9, 0, 0, 0, 0, 0], [0, 9, 0, 0, 0, 0, 0], [0, 9, 0, 0, 0, 0, 0]],
    colOffsetsReal: [[0], [0], [0], [0]],
    headOffsetsReal: [],
    tailOffsetsReal: [],
    rate: 1,
    hasRd: false,
    lnHasSeparate: false,
    accuracyMode: "lazer",
    calculateAccuracy: dummyAcc,
  });
  assert.ok(triOut.segments[0].off_grid_ratio > 0.5, `offGrid=${triOut.segments[0].off_grid_ratio}`);
  assert.ok(triOut.segments[0].pattern_weights.tech > 0.5, `tech=${triOut.segments[0].pattern_weights.tech}`);

  const svNotes = [];
  for (let i = 0; i < 36; i++) {
    const t = i * 120;
    svNotes.push({ column: i % 4, time: t, endTime: t, isHold: false });
  }
  const svOut = buildSegmentAndDetailMetrics({
    notes: svNotes,
    timingPoints: [{ time: 0, beatLength: 480 }],
    scrollVelocities: [
      { time: 200, multiplier: 0.5 },
      { time: 600, multiplier: 1.8 },
      { time: 1100, multiplier: 0.4 },
      { time: 1600, multiplier: 2.0 },
      { time: 2200, multiplier: 0.7 },
      { time: 2800, multiplier: 1.5 },
    ],
    simEvents: makeEvents(svNotes),
    unmatchedEvents: [],
    unmatchedByCol: [0, 0, 0, 0],
    colCounts: [[0, 9, 0, 0, 0, 0, 0], [0, 9, 0, 0, 0, 0, 0], [0, 9, 0, 0, 0, 0, 0], [0, 9, 0, 0, 0, 0, 0]],
    colOffsetsReal: [[0], [0], [0], [0]],
    headOffsetsReal: [],
    tailOffsetsReal: [],
    rate: 1,
    hasRd: false,
    lnHasSeparate: false,
    accuracyMode: "lazer",
    calculateAccuracy: dummyAcc,
  });
  assert.ok(svOut.segments[0].sv_change_count >= 5);
  assert.ok(svOut.segments[0].pattern_weights.tech > 0.7);
});

test("detects miss bursts, tags hold-tail bursts as ln, and flags near_pause", () => {
  const notes = [];
  for (let i = 0; i < 100; i++) {
    notes.push({
      column: i % 4,
      time: i * 120,
      endTime: i * 120 + (i < 50 ? 200 : 400),
      isHold: true,
    });
  }
  const simEvents = [];
  for (let i = 0; i < notes.length; i++) {
    const n = notes[i];
    const tailMiss1 = i === 10 || i === 11 || i === 12;
    const tailMiss2 = i === 75 || i === 76 || i === 77;
    simEvents.push({
      column: n.column, judgment: 1, noteIndex: i, offsetMs: -2, part: "hold-head", time: n.time,
    });
    simEvents.push({
      column: n.column,
      judgment: tailMiss1 || tailMiss2 ? 6 : i === 5 ? 4 : i === 6 ? 5 : 1,
      noteIndex: i,
      offsetMs: i === 5 ? -18 : i === 6 ? 18 : 1,
      part: "hold-tail",
      time: n.endTime,
    });
  }
  const out = buildSegmentAndDetailMetrics({
    notes,
    timingPoints: [{ time: 0, beatLength: 480 }],
    pauses: [9200],
    simEvents,
    unmatchedEvents: [{ col: 1, time: 1400 }],
    unmatchedByCol: [0, 1, 0, 0],
    colCounts: [[0, 20, 0, 0, 0, 0, 1], [0, 20, 0, 0, 1, 0, 2], [0, 20, 0, 0, 0, 1, 2], [0, 20, 0, 0, 0, 0, 1]],
    colOffsetsReal: [[0, 2], [-1, 3], [0, -2], [1, 1]],
    headOffsetsReal: [-2, -2, -1],
    tailOffsetsReal: [-18, 1, 18],
    rate: 1,
    hasRd: false,
    lnHasSeparate: true,
    accuracyMode: "lazer",
    calculateAccuracy: dummyAcc,
  });

  assert.equal(out.segments.length, 2);
  assert.equal(out.missBursts.length, 2);
  assert.equal(out.missBursts[0].near_pause, false);
  assert.ok(out.missBursts[0].dominant_patterns.includes("ln"));
  assert.equal(out.missBursts[1].near_pause, true);

  assert.equal(out.colStats.length, 4);
  assert.equal(out.colStats[1].unmatched_taps, 1);

  assert.ok(out.lnDetail !== null);
  assert.equal(out.lnDetail.tail_early_bad, 1);
  assert.equal(out.lnDetail.tail_late_bad, 1);
  assert.ok(out.lnDetail.short_ln_count > 0 && out.lnDetail.long_ln_count > 0);
  assert.ok(out.lnDetail.short_ln_tail_err_rate > 0);
});

test("skips short trailing segments and respects hasRd for colStats", () => {
  const notes = [];
  for (let i = 0; i < 40; i++) {
    notes.push({ column: i % 4, time: i * 160, endTime: i * 160, isHold: false });
  }
  const out = buildSegmentAndDetailMetrics({
    notes,
    timingPoints: [{ time: 0, beatLength: 480 }],
    simEvents: makeEvents(notes),
    unmatchedEvents: [],
    unmatchedByCol: [0, 0, 0, 0],
    colCounts: [[0, 10, 0, 0, 0, 0, 0], [0, 10, 0, 0, 0, 0, 0], [0, 10, 0, 0, 0, 0, 0], [0, 10, 0, 0, 0, 0, 0]],
    colOffsetsReal: [[0], [0], [0], [0]],
    headOffsetsReal: [],
    tailOffsetsReal: [],
    rate: 1,
    hasRd: true,
    lnHasSeparate: false,
    accuracyMode: "lazer",
    calculateAccuracy: dummyAcc,
  });
  assert.equal(out.segments.length, 1);
  assert.equal(out.colStats.length, 0);
  assert.equal(out.lnDetail, null);
});
