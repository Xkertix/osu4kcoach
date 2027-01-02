import React, { useCallback, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Activity, AlertTriangle, Bookmark, Check, ExternalLink, Flame, Loader2, RefreshCw, Sparkles, TrendingUp } from "lucide-react";
import { MiniAudioPreview } from "./AudioContext";
import { StyleMixBar } from "./StyleMixBar";
import { shouldIgnoreCardClick } from "../utils/styleMix";

interface SkillDiagnosis { skill: string; label: string; comfort_sr: number; comfort_dan: number; dan_label: string; avg_acc: number; total_plays: number; recent_30_plays: number; priority_score: number; reason: string; }
interface FullSessionItem { block: string; beatmap_id: number; beatmapset_id: number; role: string; target_acc: number; target_rate_pct: number; skill: string; dan_label?: string | null; status: string; rosu_sr: number; bpm: number; ln_percent: number; total_length: number; in_lazer_library: boolean; played: boolean; manual_done: boolean; display_style?: string | null; meta: { title: string; artist: string; version: string; creator: string; density_profile: number[]; }; }
interface ReplayAnalyzerCue {
  sample_plays: number;
  stamina_delta_acc: number;
  avg_offset_ms: number;
  avg_std_ms: number;
  weakest_col: number | null;
  weakest_col_acc: number;
  most_miss_col: number | null;
  most_miss_count: number;
  ln_sample_plays: number;
  ln_head_avg_ms: number;
  ln_tail_avg_ms: number;
  avg_unmatched_pct: number;
  stamina_nudge_active: boolean;
  ln_release_nudge_active: boolean;
  mashing_nudge_active: boolean;
  stamina_norm_eligible?: number;
  stamina_norm_drop_pct?: number;
  top_choke_patterns?: string[];
  ln_tail_early_bad?: number;
  ln_tail_late_bad?: number;
  mashing_hard_plays_count?: number;
  mashing_soft_plays?: number;
  mashing_soft_plays_count?: number;
  panic_windows_total?: number;
  stamina_uses_normalized?: boolean;
}
interface FullSessionPlan { created_date: string; length_mode: string; focus_override: string | null; focus_skill: string; focus_label: string; rc_dan: number; rc_dan_label: string; ln_dan: number; ln_dan_label: string; est_minutes: number; items: FullSessionItem[]; manual_done_ids: number[]; completed_count: number; total_count: number; priorities?: SkillDiagnosis[]; rotated_reason?: string | null; adaptive_active?: boolean; global_avg_acc?: number; replay_cue?: ReplayAnalyzerCue | null; focus_backfill_note?: string | null; }
interface RateAccEntry { rate: number; acc: number; }
interface TodayMiniStats { today_passed_plays: number; today_avg_acc: number; today_ma_ratio: number; acc_delta_vs_week: number; fatigue_warning: boolean; fatigue_reason: string; current_streak_days: number; }
interface WarmupStateMini { stage1_done: boolean; stage2_done: boolean; stage3_done: boolean; }

const DOT = " \u00b7 ";
const fmtLen = (sec: number) => `${Math.floor(Math.max(0, Math.round(sec)) / 60)}:${String(Math.max(0, Math.round(sec)) % 60).padStart(2, "0")}`;
const fmtGoal = (v: number) => (Math.abs(v - Math.round(v)) < 0.05 ? v.toFixed(0) : v.toFixed(1));
const statusLabel = (s: string) => { const v = (s || "").trim().toLowerCase(); return (v === "ranked" || v === "approved" || v === "1" || v === "2") ? "Ranked" : (v === "loved" || v === "4") ? "Loved" : "Unranked"; };
const bStyle = { fontSize: 10.5, padding: "2px 6px", whiteSpace: "nowrap" as const };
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

const localTodayIso = () => {
  const d = new Date();
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
};

export const PracticePlanTab: React.FC<{
  lang: string; openingMapIds: Record<number, boolean>; queueIds: Set<number>;
  playedBeatmapIds?: Set<number>; bestAccByBeatmap?: Record<string, number>;
  rateAccByBeatmap?: Record<string, RateAccEntry[]>; playedIdsLoaded: boolean; liveSyncVersion?: number;
  onSyncBeforeNewSession?: () => Promise<boolean>;
  onOpenBeatmap: (id: number, title?: string) => void; onOpenSimilar: (id: number) => void;
  onOpenDetails?: (id: number, ratePct?: number, title?: string) => void;
  onToggleQueueById: (id: number, seed?: { beatmap_id: number; beatmapset_id: number; status: string; sr: number; bpm: number; drain_sec: number; ln_ratio: number; style: string; rate_pct?: number; in_lazer_library?: boolean; peer_count?: number; direct: { title: string; artist: string; version: string; creator: string; genre_name: string; language_name: string; tags: string; favourite_count: number; play_count: number; chordjack_score: number; speedjack_score: number; density_profile: number[]; }; }) => void; onNotify: (m: string, t?: "info" | "success" | "error") => void;
}> = ({ lang, openingMapIds, queueIds, rateAccByBeatmap = {}, liveSyncVersion = 0, onSyncBeforeNewSession, onOpenBeatmap, onOpenSimilar, onOpenDetails, onToggleQueueById, onNotify }) => {
  const [focus, setFocus] = useState<string>("auto");
  const [lengthMode, setLengthMode] = useState<"short" | "normal" | "long">(() => {
    try {
      const v = window.localStorage.getItem("taktix_fs_length_mode");
      return v === "short" || v === "long" ? v : "normal";
    } catch {
      return "normal";
    }
  });
  const [fullSession, setFullSession] = useState<FullSessionPlan | null>(null);
  const [readingSession, setReadingSession] = useState<boolean>(true);
  const [buildingSession, setBuildingSession] = useState<boolean>(false);
  const [sessionGen, setSessionGen] = useState<number>(0);
  const [rerollingKey, setRerollingKey] = useState<string | null>(null);
  const [todayStats, setTodayStats] = useState<TodayMiniStats | null>(null);
  const [warmupState, setWarmupState] = useState<WarmupStateMini | null>(null);
  const langRef = useRef(lang);
  const onNotifyRef = useRef(onNotify);
  const onSyncRef = useRef(onSyncBeforeNewSession);
  const loadReqIdRef = useRef(0);
  const userChangedFocusRef = useRef(false);
  const skipNextFocusEffectRef = useRef(false);
  useEffect(() => { langRef.current = lang; }, [lang]);
  useEffect(() => { onNotifyRef.current = onNotify; }, [onNotify]);
  useEffect(() => { onSyncRef.current = onSyncBeforeNewSession; }, [onSyncBeforeNewSession]);

  const trSkill = (lbl: string) => (lang === "en" ? lbl.replace("LN (Holdy)", "LN (Holds)") : lbl);
  const trReason = (r: string) => {
    if (lang !== "en") return r;
    const tm = r.match(/^(.*?)\s+(\[(?:Adaptacja|Forma 30d):[^\]]+\])$/);
    const base = tm ? tm[1] : r;
    const suffix = tm ? " " + tm[2].replace(/Adaptacja:/g, "Adaptation:").replace(/Forma 30d:/g, "30d form:") : "";
    let m: RegExpMatchArray | null;
    if ((m = base.match(/^Brak ocenionych gier w tym stylu [-\u2013] warto czasem sprawdzi\u0107 \(ok\. (.+)\), ale priorytet maj\u0105 zmierzone luki\.$/))) return `No rated plays yet \u2013 worth checking occasionally (~${m[1]}), measured gaps go first.${suffix}`;
    if ((m = base.match(/^Luka Dan: tu masz ok\. (.+) vs Tw\u00f3j poziom (.+)\.$/))) return `Dan gap: around ${m[1]} here vs your ${m[2]} level.${suffix}`;
    if ((m = base.match(/^Ni\u017csza celno\u015b\u0107 \((.+)% vs \u015br\. (RC|LN) (.+)%\) [-\u2013] warto doszlifowa\u0107\.$/))) return `Lower acc (${m[1]}% vs ${m[2]} ${m[3]}% avg) \u2013 worth sharpening.${suffix}`;
    if ((m = base.match(/^Ma\u0142o ograne \((\d+) Top 100, (\d+) ost\. 30 gier, (\d+) ost\. 30 dni\) [-\u2013] dobra okazja podbi\u0107 poziom\.$/))) return `Underplayed (${m[1]} Top 100, ${m[2]} last 30, ${m[3]} 30d).${suffix}`;
    if ((m = base.match(/^Mocny styl \((.+), (.+)% acc\) [-\u2013] stabilizacja poziomu\.$/))) return `Strong style (${m[1]}, ${m[2]}% acc) \u2013 stabilizing level.${suffix}`;
    if ((m = base.match(/^Mocny styl \((.+), (.+)% acc\) [-\u2013] dalsze podnoszenie sufitu\.$/))) return `Strong style (${m[1]}, ${m[2]}% acc) \u2013 push the ceiling.${suffix}`;
    return base + suffix;
  };
  const bestAt = (id: number, req: number): number | undefined => { const l = rateAccByBeatmap[String(id)]; if (!l || !l.length) return undefined; let b: number | undefined; for (const e of l) if (e.rate >= req && (b === undefined || e.acc > b)) b = e.acc; return b; };
  const onlySlow = (id: number, req: number): boolean => { const l = rateAccByBeatmap[String(id)]; return Boolean(l && l.length && l.every((e) => e.rate < req)); };

  const loadSess = useCallback(async (lk: "short" | "normal" | "long", fk: string, force: boolean) => {
    const reqId = ++loadReqIdRef.current;
    if (force) {
      setReadingSession(false);
      setBuildingSession(true);
    } else {
      setReadingSession(true);
    }
    try {
      const ov = fk === "auto" ? null : fk;
      if (!force) {
        const existing = await invoke<FullSessionPlan | null>("read_full_session_plan").catch(() => null);
        if (loadReqIdRef.current !== reqId) return;
        const hasTodayData =
          Boolean(existing) &&
          existing!.created_date === localTodayIso() &&
          existing!.length_mode === lk &&
          existing!.items.length > 0 &&
          (existing!.priorities?.length ?? 0) > 0;
        const exactFocusMatch = hasTodayData && (existing!.focus_override ?? null) === ov;
        const startupAdoptFocus =
          hasTodayData && !userChangedFocusRef.current && existing!.focus_override != null;
        if (exactFocusMatch || startupAdoptFocus) {
          if (startupAdoptFocus && existing!.focus_override && existing!.focus_override !== fk) {
            skipNextFocusEffectRef.current = true;
            setFocus(existing!.focus_override);
          }
          setFullSession(existing);
          return;
        }
        setReadingSession(false);
        setBuildingSession(true);
      }
      const syncSucceeded = onSyncRef.current ? await onSyncRef.current() : true;
      if (loadReqIdRef.current !== reqId) return;
      const r = await invoke<FullSessionPlan>("get_full_session_plan", {
        lengthMode: lk,
        focusSkill: ov,
        forceNew: force,
        syncSucceeded,
      });
      if (loadReqIdRef.current !== reqId) return;
      setFullSession(r);
      if (force) {
        setSessionGen((g) => g + 1);
        const curLang = langRef.current;
        onNotifyRef.current(curLang === "en" ? `New session: ${r.focus_label.replace("LN (Holdy)", "LN (Holds)")}!` : `Nowa sesja: ${r.focus_label}!`, "success");
      }
    } catch (e) {
      if (loadReqIdRef.current === reqId) {
        onNotifyRef.current(typeof e === "string" ? e : "Full session error", "error");
      }
    } finally {
      if (loadReqIdRef.current === reqId) {
        setReadingSession(false);
        setBuildingSession(false);
      }
    }
  }, []);

  useEffect(() => {
    if (skipNextFocusEffectRef.current) {
      skipNextFocusEffectRef.current = false;
      return;
    }
    void loadSess(lengthMode, focus, false);
  }, [lengthMode, focus, loadSess]);
  useEffect(() => {
    void invoke<TodayMiniStats>("get_session_and_streak_stats").then(setTodayStats).catch(() => {});
    void invoke<WarmupStateMini>("get_warmup_state").then(setWarmupState).catch(() => {});
  }, [liveSyncVersion]);
  useEffect(() => {
    if (liveSyncVersion <= 0) return;
    void invoke<FullSessionPlan | null>("read_full_session_plan")
      .then((res) => { if (res) setFullSession(res); })
      .catch(() => {});
  }, [liveSyncVersion]);

  const roleBadge = (role: string) =>
    role === "push" ? { text: "PUSH", bg: "rgba(248,113,113,0.20)", col: "#fca5a5" }
    : role === "finisher" ? { text: "FINISHER", bg: "rgba(74,222,128,0.18)", col: "#86efac" }
    : { text: lang === "en" ? "FOCUS" : "TRENING", bg: "rgba(244,114,182,0.22)", col: "#f9a8d4" };
  const isSDone = (m: FullSessionItem) => m.manual_done || m.played;
  const uniqueItems = (() => {
    if (!fullSession) return [] as FullSessionItem[];
    const seen = new Set<number>();
    const out: FullSessionItem[] = [];
    for (const item of fullSession.items) {
      if (seen.has(item.beatmap_id)) continue;
      seen.add(item.beatmap_id);
      out.push(item);
    }
    return out;
  })();
  const sTotal = uniqueItems.length;
  const sDone = uniqueItems.filter(isSDone).length;
  const warmupCnt = warmupState ? (warmupState.stage1_done ? 1 : 0) + (warmupState.stage2_done ? 1 : 0) + (warmupState.stage3_done ? 1 : 0) : 0;
  const priorities = fullSession?.priorities ?? [];

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
      <div className="warmup-bar" style={{ justifyContent: "space-between", flexWrap: "wrap", gap: 12, padding: "14px 16px" }}>
        <div style={{ display: "flex", alignItems: "center", gap: 10, flexWrap: "wrap" }}>
          <strong style={{ fontSize: 14.5 }}><Flame size={15} color="#f472b6" style={{ display: "inline", marginRight: 6, verticalAlign: "-2px" }} />{lang === "en" ? "Full session (today)" : "Pe\u0142na sesja (dzi\u015b)"}</strong>
          {fullSession && <span style={{ fontSize: 12, color: "var(--text-muted)" }}>{`${sDone} / ${sTotal}${DOT}~${fullSession.est_minutes} min`}</span>}
          {warmupState && (warmupCnt >= 3
            ? <span className="badge done" style={{ fontSize: 11 }}>{"\u2713"} {lang === "en" ? "Warm-up 3/3 done" : "Rozgrzewka 3/3 zaliczona"}</span>
            : <span className="badge" style={{ fontSize: 11, color: "#fde68a", borderColor: "rgba(251,191,36,0.4)" }}><AlertTriangle size={11} style={{ display: "inline", marginRight: 4, verticalAlign: "-1px" }} />{lang === "en" ? `Warm-up ${warmupCnt}/3 skipped` : `Rozgrzewka ${warmupCnt}/3 pomini\u0119ta`}</span>)}
        </div>
        <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
          <div className="pill-group">{([["short", "~20m"], ["normal", "~40m"], ["long", "~60m"]] as const).map(([id, lbl]) => (<button key={id} type="button" className={`pill-btn ${lengthMode === id ? "active" : ""}`} onClick={() => { try { window.localStorage.setItem("taktix_fs_length_mode", id); } catch {} setLengthMode(id); }}>{lbl}</button>))}</div>
          <select value={focus} onChange={(e) => { userChangedFocusRef.current = true; setFocus(e.target.value); }} style={{ padding: "6px 10px", borderRadius: 8, background: "#231e33", color: "#fff", border: "1px solid rgba(255,255,255,0.14)", fontSize: 12.5 }}>
            <option value="auto">{lang === "en" ? "Auto (rotate weak skills)" : "Auto (rotacja s\u0142abszych)"}</option>
            <option value="stream">Stream / Speed</option><option value="js">Jumpstream (JS)</option><option value="hs">Handstream (HS)</option><option value="cj">Chordjack (CJ)</option><option value="speedjack">Speedjack</option><option value="tech">Tech</option><option value="ln">{lang === "en" ? "LN (Holds)" : "LN (Holdy)"}</option>
          </select>
          <button type="button" className="btn-primary" disabled={buildingSession} onClick={() => void loadSess(lengthMode, focus, true)}>{buildingSession ? <Loader2 size={14} style={{ animation: "spin 1s linear infinite" }} /> : <RefreshCw size={14} />}{lang === "en" ? "New session" : "Nowa sesja"}</button>
        </div>
      </div>

      {todayStats && (todayStats.today_passed_plays > 0 || todayStats.fatigue_warning) && (
        <div className="warmup-bar" style={{ justifyContent: "space-between", flexWrap: "wrap", gap: 10, padding: "10px 14px", borderColor: todayStats.fatigue_warning ? "rgba(251,191,36,0.45)" : "rgba(74,222,128,0.28)", background: todayStats.fatigue_warning ? "rgba(251,191,36,0.08)" : undefined }}>
          <span style={{ fontSize: 12.5 }}><strong>{lang === "en" ? "Today (all osu!):" : "Dzi\u015b (wszystkie gry w osu!):"}</strong>{` ${todayStats.today_passed_plays} ${lang === "en" ? "passed" : "zaliczonych"}`}{todayStats.today_avg_acc > 0 ? `${DOT}${todayStats.today_avg_acc.toFixed(2)}% acc` : ""}{todayStats.today_ma_ratio > 0 ? `${DOT}320:300 = ${todayStats.today_ma_ratio.toFixed(2)}x` : ""}{todayStats.current_streak_days > 0 ? `${DOT}${lang === "en" ? "Streak" : "Seria"}: ${todayStats.current_streak_days}d` : ""}</span>
          {todayStats.fatigue_warning && <span style={{ fontSize: 12, color: "#fde68a" }}>{todayStats.fatigue_reason === "fails" ? (lang === "en" ? "Several fails in a row \u2014 take a short break!" : "Sporo faili z rz\u0119du \u2014 kr\u00f3tka przerwa?") : (lang === "en" ? "Accuracy dipping \u2014 rest or drop intensity." : "Spada celno\u015b\u0107 \u2014 zr\u00f3b przerw\u0119 albo l\u017cejsze mapy.")}</span>}
        </div>
      )}

      {(readingSession || buildingSession) && !fullSession ? (
        <div className="warmup-bar" style={{ justifyContent: "center", padding: 36, gap: 10 }}>
          <Loader2 size={18} style={{ animation: "spin 1s linear infinite" }} />
          <span>
            {buildingSession
              ? (lang === "en" ? "Building today's full session..." : "Uk\u0142adam pe\u0142n\u0105 sesj\u0119 na dzi\u015b...")
              : (lang === "en" ? "Loading today's session..." : "Wczytuj\u0119 dzisiejsz\u0105 sesj\u0119...")}
          </span>
        </div>
      ) : fullSession && (
        <>
          <div className="warmup-bar" style={{ flexDirection: "column", flexWrap: "nowrap", justifyContent: "flex-start", alignItems: "stretch", height: "auto", minHeight: 0, gap: 10, padding: 14 }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
              <strong style={{ fontSize: 14 }}><TrendingUp size={15} color="#f472b6" style={{ display: "inline", marginRight: 6, verticalAlign: "-2px" }} />{lang === "en" ? `${trSkill(fullSession.focus_label)} -> Push -> Finisher` : `${trSkill(fullSession.focus_label)} -> Push -> Finisher`}</strong>
              <span style={{ fontSize: 12, color: "var(--text-muted)" }}><strong>{fullSession.rc_dan_label}</strong>{` (${fullSession.rc_dan.toFixed(2)})${DOT}`}<strong>{fullSession.ln_dan_label}</strong>{` (${fullSession.ln_dan.toFixed(2)})${fullSession.global_avg_acc ? `${DOT}${fullSession.global_avg_acc.toFixed(1)}% acc` : ""}${fullSession.adaptive_active ? `${DOT}${lang === "en" ? "Adaptive ON" : "Adaptacja ON"}` : ""}`}</span>
            </div>
            <div style={{ width: "100%", height: 8, borderRadius: 99, background: "rgba(255,255,255,0.08)", overflow: "hidden" }}><div style={{ width: `${sTotal > 0 ? Math.round((sDone / sTotal) * 100) : 0}%`, height: "100%", background: "linear-gradient(90deg, #f472b6, #fb923c, #4ade80)", transition: "width 0.4s ease" }} /></div>
            <div style={{ fontSize: 12, color: sDone >= sTotal && sTotal > 0 ? "#4ade80" : "var(--text-dim)" }}>{sDone >= sTotal && sTotal > 0 ? (lang === "en" ? "\u2713 Full session completed!" : "\u2713 Ca\u0142a sesja dnia uko\u0144czona!") : (fullSession.rotated_reason || (warmupCnt >= 3 ? (lang === "en" ? "Warm-up done \u2014 jump straight into Focus -> Push -> Finisher." : "Rozgrzewka zaliczona \u2014 od razu Fokus dnia -> Push -> Finisher.") : (lang === "en" ? "Play 1\u20132 lighter maps first if you skipped Warm-up 3/3." : "Je\u015bli pomin\u0105\u0142e\u015b Rozgrzewk\u0119 3/3, zagraj najpierw 1\u20132 l\u017cejsze mapy przed Push.")))}</div>
            {priorities.length > 0 && (
              <div className="priority-grid">
                {priorities.map((d, idx) => (
                  <div
                    key={d.skill}
                    className={`priority-tile ${d.skill === fullSession.focus_skill ? "is-focus" : ""}`}
                    data-style={normStyle(d.skill)}
                  >
                    <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 8, marginBottom: 4, minWidth: 0 }}>
                      <strong style={{ color: "var(--st-color)", display: "flex", alignItems: "baseline", gap: 4, minWidth: 0, overflow: "hidden" }}>
                        <span style={{ whiteSpace: "nowrap", flexShrink: 0 }}>{`#${idx + 1}\u00a0\u00b7`}</span>
                        <span style={{ whiteSpace: "nowrap", overflow: "hidden", textOverflow: "ellipsis" }}>{trSkill(d.label)}</span>
                      </strong>
                      <span className="style-badge" data-style={normStyle(d.skill)} style={{ whiteSpace: "nowrap", flexShrink: 0 }}>{d.dan_label}</span>
                    </div>
                    <div style={{ color: "var(--text-muted)", lineHeight: 1.35, fontSize: 11.5 }}>{trReason(d.reason)}</div>
                  </div>
                ))}
              </div>
            )}
          </div>
          {fullSession.replay_cue && fullSession.replay_cue.sample_plays >= 10 && (() => {
            const rc = fullSession.replay_cue!;
            const en = lang === "en";
            const tips: string[] = [];
            if (rc.stamina_nudge_active) {
              if (rc.stamina_uses_normalized && (rc.stamina_norm_eligible ?? 0) >= 5) {
                tips.push(en
                  ? `Stamina drop on ${(rc.stamina_norm_drop_pct ?? 0).toFixed(0)}% density-matched maps (${rc.stamina_delta_acc.toFixed(1)}% acc) -> Push/Finisher favor longer maps (\u2265140s)`
                  : `Spadek staminy w ${(rc.stamina_norm_drop_pct ?? 0).toFixed(0)}% r\u00f3wnych map (${rc.stamina_delta_acc.toFixed(1)}% acc) \u2192 Push/Finisher promuj\u0105 d\u0142u\u017csze mapy (\u2265140s)`);
              } else {
                tips.push(en
                  ? `Stamina ${rc.stamina_delta_acc.toFixed(2)}% in 2nd half -> Push/Finisher favor longer maps (\u2265140s)`
                  : `Stamina ${rc.stamina_delta_acc.toFixed(2)}% w 2. po\u0142. \u2192 Push/Finisher promuj\u0105 d\u0142u\u017csze mapy (\u2265140s)`);
              }
            }
            if (rc.ln_release_nudge_active) {
              const eb = rc.ln_tail_early_bad ?? 0;
              const lb = rc.ln_tail_late_bad ?? 0;
              const lnDetail = eb + lb > 0
                ? (en ? ` (LN \u226525%: early ${eb} / late ${lb} bad)` : ` (LN \u226525%: early ${eb} / late ${lb} bad)`)
                : (en ? ` (${rc.ln_tail_avg_ms.toFixed(1)} ms)` : ` (${rc.ln_tail_avg_ms.toFixed(1)} ms)`);
              tips.push(en
                ? `LN release errors${lnDetail} -> tighten tail control`
                : `B\u0142\u0119dy LN release${lnDetail} \u2192 kontroluj puszczanie ko\u0144c\u00f3wek`);
            } else if (rc.ln_sample_plays >= 10 && rc.ln_head_avg_ms <= -4.0 && rc.ln_tail_avg_ms <= -4.0) {
              tips.push(en
                ? `LN: rushing whole holds slightly (press ${rc.ln_head_avg_ms.toFixed(1)} / rel ${rc.ln_tail_avg_ms.toFixed(1)} ms)`
                : `LN: lekko spieszysz ca\u0142e d\u0142ugie nuty (wci\u015b. ${rc.ln_head_avg_ms.toFixed(1)} / puszcz. ${rc.ln_tail_avg_ms.toFixed(1)} ms)`);
            } else if (rc.ln_sample_plays >= 10 && rc.ln_head_avg_ms >= 4.0 && rc.ln_tail_avg_ms >= 4.0) {
              tips.push(en
                ? `LN: hitting whole holds slightly late (press +${rc.ln_head_avg_ms.toFixed(1)} / rel +${rc.ln_tail_avg_ms.toFixed(1)} ms)`
                : `LN: lekko sp\u00f3\u017aniasz ca\u0142e d\u0142ugie nuty (wci\u015b. +${rc.ln_head_avg_ms.toFixed(1)} / puszcz. +${rc.ln_tail_avg_ms.toFixed(1)} ms)`);
            }
            if (rc.top_choke_patterns && rc.top_choke_patterns.length > 0) {
              tips.push(en
                ? `Chokes: ${rc.top_choke_patterns.join(", ")}`
                : `Choke'i: ${rc.top_choke_patterns.join(", ")}`);
            }
            if (rc.weakest_col || rc.most_miss_col) {
              const parts: string[] = [];
              if (rc.weakest_col) parts.push(`K${rc.weakest_col} (${rc.weakest_col_acc.toFixed(1)}% acc)`);
              if (rc.most_miss_col && rc.most_miss_col !== rc.weakest_col) parts.push(`K${rc.most_miss_col} (${rc.most_miss_count} m)`);
              tips.push(en ? `Finger focus: ${parts.join(", ")}` : `Pilnuj palc\u00f3w: ${parts.join(", ")}`);
            }
            if (rc.mashing_nudge_active || (rc.mashing_hard_plays_count ?? 0) > 0 || (rc.panic_windows_total ?? 0) > 0) {
              const hardCnt = rc.mashing_hard_plays_count ?? 0;
              const panicCnt = rc.panic_windows_total ?? 0;
              const overallClean = rc.avg_unmatched_pct < 0.5;
              const detailParts: string[] = [];
              if (hardCnt > 0) detailParts.push(en ? `${hardCnt} plays \u22650.85%` : `${hardCnt} gier \u22650.85%`);
              if (panicCnt > 0) detailParts.push(en ? `${panicCnt} panic win.` : `${panicCnt} okien paniki`);
              const detailStr = detailParts.length > 0 ? ` (${detailParts.join(" / ")})` : "";
              tips.push(en
                ? `Mashing ${rc.avg_unmatched_pct.toFixed(2)}%${overallClean ? " avg clean" : ""}${detailStr} -> prioritize acc over pushing rate`
                : `Mashing ${rc.avg_unmatched_pct.toFixed(2)}%${overallClean ? " (\u015br. czysto)" : ""}${detailStr} \u2192 skup si\u0119 na celno\u015bci przed rate'em`);
            } else if ((rc.mashing_soft_plays_count ?? rc.mashing_soft_plays ?? 0) > 0) {
              const softCnt = rc.mashing_soft_plays_count ?? rc.mashing_soft_plays ?? 0;
              tips.push(en
                ? `Tapping ${rc.avg_unmatched_pct.toFixed(2)}% (clean avg, ${softCnt} plays 0.5\u20130.85%)`
                : `Tapping ${rc.avg_unmatched_pct.toFixed(2)}% (czysto og\u00f3lnie, ${softCnt} gier 0.5\u20130.85%)`);
            }
            if (Math.abs(rc.avg_offset_ms) >= 4.0) {
              const sign = rc.avg_offset_ms > 0 ? "+" : "";
              tips.push(en
                ? `Offset ${sign}${rc.avg_offset_ms.toFixed(1)} ms (std ${rc.avg_std_ms.toFixed(1)} ms)`
                : `Offset ${sign}${rc.avg_offset_ms.toFixed(1)} ms (std ${rc.avg_std_ms.toFixed(1)} ms)`);
            }
            if (tips.length === 0) {
              tips.push(en
                ? `Timing centered (${rc.avg_offset_ms.toFixed(1)} ms) \u00b7 steady endurance \u00b7 clean tapping`
                : `R\u00f3wny timing (${rc.avg_offset_ms.toFixed(1)} ms) \u00b7 stabilna stamina \u00b7 czyste trafienia`);
            }
            return (
              <div className="replay-cue-bar">
                <Activity size={16} color="#a78bfa" style={{ flexShrink: 0, marginTop: 1 }} />
                <div style={{ display: "flex", flexDirection: "column", gap: 3 }}>
                  <strong style={{ color: "#ddd6fe", fontSize: 12 }}>
                    {en ? `Replay analyzer (${rc.sample_plays} plays, 30d)` : `Wskaz\u00f3wki z powt\u00f3rek (${rc.sample_plays} gier, 30 dni)`}
                  </strong>
                  <div style={{ color: "var(--text-muted)", lineHeight: 1.4 }}>{tips.join(" \u00b7 ")}</div>
                </div>
              </div>
            );
          })()}
          {([{ id: "weakness", title: lang === "en" ? `1. Day focus${DOT}${trSkill(fullSession.focus_label)}` : `1. Fokus dnia${DOT}${trSkill(fullSession.focus_label)}` }, { id: "push", title: lang === "en" ? "2. Push ceiling (+0.75 Dan / light rate)" : "2. Push sufitu (+0.75 Dan / lekki rate)" }, { id: "finisher", title: lang === "en" ? "3. Finisher (timing & flow)" : "3. Finisher (timing i flow)" }] as const).map((sec) => {
            const list = uniqueItems.filter((x) => x.block === sec.id);
            if (!list.length) return null;
            const sd = list.filter(isSDone).length;
            return (
              <div key={sec.id} style={{ display: "flex", flexDirection: "column", gap: 10 }}>
                <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", padding: "0 4px" }}><div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}><strong style={{ fontSize: 15 }}>{sec.title}</strong><span className={sd >= list.length ? "badge done" : "badge"}>{sd}/{list.length}</span>{sec.id === "weakness" && fullSession.focus_backfill_note && <span className="badge" style={{ background: "rgba(167,139,250,0.14)", color: "#ddd6fe", borderColor: "rgba(167,139,250,0.34)", fontSize: 10.5 }} title={lang === "en" ? "Rare focus skill topped up with related styles in the same Dan window" : "Rzadki styl fokusu uzupe\u0142niony pokrewnymi stylami w tym samym oknie Dan"}>{lang === "en" ? fullSession.focus_backfill_note.replace("uzup. pokrewnym stylem", "related-style fill") : fullSession.focus_backfill_note}</span>}{fullSession.replay_cue && (sec.id === "push" || sec.id === "finisher") && fullSession.replay_cue.stamina_nudge_active && <span className="badge" style={{ background: "rgba(251,191,36,0.14)", color: "#fde68a", fontSize: 10.5 }}>{lang === "en" ? "Stamina (\u2265140s)" : "Pod stamin\u0119 (\u2265140s)"}</span>}{fullSession.replay_cue && sec.id === "weakness" && fullSession.focus_skill === "ln" && fullSession.replay_cue.ln_release_nudge_active && <span className="badge" style={{ background: "rgba(129,140,248,0.16)", color: "#c7d2fe", fontSize: 10.5 }}>{lang === "en" ? "Hold LN longer" : "Trzymaj LN d\u0142u\u017cej"}</span>}{fullSession.replay_cue && sec.id === "weakness" && fullSession.replay_cue.weakest_col && <span className="badge" style={{ background: "rgba(248,113,113,0.14)", color: "#fca5a5", fontSize: 10.5 }} title={lang === "en" ? `Weakest finger column from replays (K${fullSession.replay_cue.weakest_col}: ${fullSession.replay_cue.weakest_col_acc.toFixed(1)}% acc)` : `Najs\u0142absza kolumna / palec z powt\u00f3rek (K${fullSession.replay_cue.weakest_col}: ${fullSession.replay_cue.weakest_col_acc.toFixed(1)}% acc)`}>{`K${fullSession.replay_cue.weakest_col}${fullSession.replay_cue.most_miss_col && fullSession.replay_cue.most_miss_col !== fullSession.replay_cue.weakest_col ? ` / K${fullSession.replay_cue.most_miss_col}` : ""}`}</span>}</div>{sd >= list.length && <span style={{ fontSize: 12, color: "#4ade80" }}>{"\u2713"} {lang === "en" ? "Block cleared!" : "Blok uko\u0144czony!"}</span>}</div>
                <div key={`${sessionGen}-${fullSession.created_date}-${fullSession.focus_skill}-${sec.id}`} style={{ display: "grid", gridTemplateColumns: "repeat(auto-fill, minmax(260px, 1fr))", gap: 12 }}>
                  {list.map((m) => {
                    const done = isSDone(m), rb = roleBadge(m.role), inQ = queueIds.has(m.beatmap_id), rm = m.target_rate_pct / 100, bAcc = bestAt(m.beatmap_id, m.target_rate_pct), rk = `s-${m.beatmap_id}`, stLbl = statusLabel(m.status);
                    const cover = m.beatmapset_id > 0 ? `https://assets.ppy.sh/beatmaps/${m.beatmapset_id}/covers/card@2x.jpg` : "";
                    return (
                      <div
                        key={m.beatmap_id}
                        className={`map-card ${done ? "done" : ""} ${onOpenDetails ? "is-clickable" : ""}`}
                        style={{ position: "relative", overflow: "hidden", padding: 14, display: "flex", flexDirection: "column", gap: 8, borderRadius: 14 }}
                        onClick={onOpenDetails ? (e) => { if (shouldIgnoreCardClick(e)) return; onOpenDetails(m.beatmap_id, m.target_rate_pct, m.meta.title); } : undefined}
                      >
                        {cover && (<><img src={cover} alt="" loading="lazy" onError={(e) => { (e.currentTarget as HTMLImageElement).style.display = "none"; }} style={{ position: "absolute", inset: 0, width: "100%", height: "100%", objectFit: "cover", opacity: 0.24, pointerEvents: "none" }} /><div style={{ position: "absolute", inset: 0, background: "linear-gradient(180deg, rgba(16,13,28,0.52) 0%, rgba(16,13,28,0.88) 68%, rgba(14,11,24,0.96) 100%)", pointerEvents: "none" }} /></>)}
                        <div style={{ position: "relative", display: "flex", flexDirection: "column", gap: 8, flex: 1 }}>
                          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "flex-start", gap: 6, minHeight: 22 }}>
                            <div style={{ display: "flex", gap: 4, flexWrap: "wrap", alignItems: "center" }}>
                              <span className="badge" style={{ ...bStyle, background: rb.bg, color: rb.col }}>{rb.text}</span>
                              <span className="badge" style={{ ...bStyle, color: stLbl === "Loved" ? "#f9a8d4" : undefined }}>{stLbl}</span>
                              {m.target_rate_pct !== 100 && <span className="badge rate" style={bStyle}>{`${rm.toFixed(2)}x`}</span>}
                              {m.dan_label && <span className="badge" style={bStyle}>{m.dan_label}</span>}
                              <span className="badge" style={bStyle}>{lang === "en" ? `Goal ${fmtGoal(m.target_acc)}%` : `Cel ${fmtGoal(m.target_acc)}%`}</span>
                              {done ? <span className="badge done" style={bStyle}>{"\u2713"} {lang === "en" ? "Cleared" : "Uko\u0144czone"}{bAcc !== undefined ? ` (${bAcc.toFixed(1)}%)` : ""}</span> : bAcc !== undefined ? <span className="badge" style={{ ...bStyle, color: "#fde68a" }}>{lang === "en" ? `Best ${bAcc.toFixed(1)}%` : `Najl. ${bAcc.toFixed(1)}%`}</span> : onlySlow(m.beatmap_id, m.target_rate_pct) ? <span className="badge" style={{ ...bStyle, color: "#fda4af" }}>{`<${rm.toFixed(2)}x`}</span> : null}
                            </div>
                            <div style={{ display: "flex", gap: 4, flexShrink: 0 }}>
                              <button type="button" className="btn-secondary" style={{ padding: "3px 6px" }} disabled={rerollingKey === rk} onClick={(e) => { e.stopPropagation(); setRerollingKey(rk); void invoke<FullSessionPlan>("reroll_full_session_map", { beatmapId: m.beatmap_id }).then((r) => { setFullSession(r); onNotify(lang === "en" ? "Replaced map!" : "Wymieniono map\u0119!", "success"); }).catch((e) => onNotify(typeof e === "string" ? e : "Error", "error")).finally(() => setRerollingKey(null)); }} title={lang === "en" ? "Swap this map" : "Wymie\u0144 tylko t\u0119 map\u0119"}>{rerollingKey === rk ? <Loader2 size={12} style={{ animation: "spin 1s linear infinite" }} /> : <RefreshCw size={12} />}</button>
                              <button type="button" className="btn-secondary" style={{ padding: "3px 6px" }} onClick={(e) => { e.stopPropagation(); void invoke<FullSessionPlan>("toggle_full_session_done", { beatmapId: m.beatmap_id }).then(setFullSession).catch((e) => onNotify(String(e), "error")); }} title={lang === "en" ? "Toggle completed" : "Odhacz / cofnij"}><Check size={12} color={done ? "#4ade80" : undefined} /></button>
                            </div>
                          </div>
                          <div className="card-title">{m.meta.title}</div>
                          <div className="card-subtitle">{`${m.meta.artist}${DOT}[${m.meta.version}]`}</div>
                          <div className="card-stats-line" style={{ flexWrap: "wrap", rowGap: 4 }}><span>{"\u2605"} {m.rosu_sr.toFixed(2)}</span><span className="stat-dot">{"\u2022"}</span><span>{Math.round(m.bpm * rm)} BPM</span><span className="stat-dot">{"\u2022"}</span><span>{fmtLen(m.total_length / rm)}</span><span className="stat-dot">{"\u2022"}</span><span>LN {Math.round(m.ln_percent)}%</span><span className="style-badge" data-style={normStyle(m.display_style || m.skill)} style={{ marginLeft: 2 }}>{(m.display_style || m.skill).toUpperCase()}</span></div>
                          <StyleMixBar beatmapId={m.beatmap_id} ratePct={m.target_rate_pct} fallbackStyle={m.display_style || m.skill} />
                          <MiniBars profile={m.meta.density_profile} />
                          <MiniAudioPreview beatmapsetId={m.beatmapset_id} />
                          <div className="card-actions" style={{ marginTop: "auto" }}>
                            <button type="button" className="btn-primary" disabled={Boolean(openingMapIds[m.beatmap_id])} onClick={(e) => { e.stopPropagation(); onOpenBeatmap(m.beatmap_id, m.meta.title); }}>{openingMapIds[m.beatmap_id] ? <Loader2 size={14} style={{ animation: "spin 1s linear infinite" }} /> : <ExternalLink size={14} />}{lang === "en" ? "Open in osu!" : "Otw\u00f3rz w osu!"}</button>
                            <button type="button" className="btn-secondary" onClick={(e) => { e.stopPropagation(); onOpenSimilar(m.beatmap_id); }} title={lang === "en" ? "Similar maps" : "Podobne mapy"}><Sparkles size={14} /></button>
                            <button type="button" className="btn-secondary" onClick={(e) => { e.stopPropagation(); onToggleQueueById(m.beatmap_id, { beatmap_id: m.beatmap_id, beatmapset_id: m.beatmapset_id, status: m.status, sr: m.rosu_sr, bpm: m.bpm, drain_sec: m.total_length, ln_ratio: m.ln_percent / 100, style: m.display_style || m.skill, rate_pct: m.target_rate_pct, in_lazer_library: m.in_lazer_library, direct: { title: m.meta.title, artist: m.meta.artist, version: m.meta.version, creator: m.meta.creator || "", genre_name: "", language_name: "", tags: "", favourite_count: 0, play_count: 0, chordjack_score: 0, speedjack_score: 0, density_profile: m.meta.density_profile || [] } }); }} title={inQ ? (lang === "en" ? "In queue" : "W kolejce") : (lang === "en" ? "Add to queue" : "Dodaj do kolejki")}><Bookmark size={14} fill={inQ ? "currentColor" : "none"} /></button>
                          </div>
                        </div>
                      </div>
                    );
                  })}
                </div>
              </div>
            );
          })}
        </>
      )}
    </div>
  );
};