import React, { useCallback, useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Bookmark, Check, ExternalLink, Loader2, RefreshCw, Sparkles, Target } from "lucide-react";
import { MiniAudioPreview } from "./AudioContext";

interface SkillDiagnosis { skill: string; label: string; comfort_sr: number; comfort_dan: number; dan_label: string; avg_acc: number; total_plays: number; recent_30_plays: number; priority_score: number; reason: string; }
interface PracticeMapItem { beatmap_id: number; beatmapset_id: number; role: string; target_acc: number; skill: string; dan_label?: string | null; status: string; rosu_sr: number; bpm: number; ln_percent: number; total_length: number; in_lazer_library: boolean; played: boolean; manual_done: boolean; meta: { title: string; artist: string; version: string; creator: string; density_profile: number[]; }; }
interface PracticeSession { session_num: number; focus_skill: string; focus_label: string; maps: PracticeMapItem[]; }
interface PracticePlan { created_at: number; global_comfort_sr: number; rc_dan: number; rc_dan_label: string; ln_dan: number; ln_dan_label: string; global_avg_acc: number; focus_override: string | null; priorities: SkillDiagnosis[]; sessions: PracticeSession[]; manual_done_ids: number[]; completed_count: number; total_count: number; }

const DOT = " \u00b7 ";
const fmtLen = (sec: number) => `${Math.floor(Math.max(0, Math.round(sec)) / 60)}:${String(Math.max(0, Math.round(sec)) % 60).padStart(2, "0")}`;

const MiniBars: React.FC<{ profile?: number[] }> = ({ profile }) => {
  if (!profile || profile.length === 0) return null;
  const max = Math.max(...profile, 0.01);
  return (
    <div style={{ display: "flex", alignItems: "flex-end", gap: 2, height: 22, opacity: 0.9 }}>
      {profile.slice(0, 32).map((v, i) => {
        const h = Math.max(12, Math.round((v / max) * 100));
        return <div key={i} style={{ flex: 1, height: `${h}%`, borderRadius: 2, background: h >= 70 ? "rgba(244,114,182,0.85)" : "rgba(255,255,255,0.22)" }} />;
      })}
    </div>
  );
};

export const PracticePlanTab: React.FC<{
  lang: string; openingMapIds: Record<number, boolean>; queueIds: Set<number>; playedBeatmapIds: Set<number>; playedIdsLoaded: boolean;
  onOpenBeatmap: (id: number, title?: string) => void; onOpenSimilar: (id: number) => void; onToggleQueueById: (id: number) => void; onNotify: (m: string, t?: "info" | "success" | "error") => void;
}> = ({ lang, openingMapIds, queueIds, playedBeatmapIds, playedIdsLoaded, onOpenBeatmap, onOpenSimilar, onToggleQueueById, onNotify }) => {
  const [focus, setFocus] = useState<string>("auto");
  const [plan, setPlan] = useState<PracticePlan | null>(null);
  const [loading, setLoading] = useState<boolean>(true);

  const loadPlan = useCallback(async (focusKey: string, forceNew: boolean) => {
    setLoading(true);
    try {
      const res = await invoke<PracticePlan>("get_practice_plan", { focusSkill: focusKey === "auto" ? null : focusKey, forceNew });
      setPlan(res);
      if (forceNew) onNotify(lang === "en" ? "Generated a fresh 5-session practice plan!" : "U\u0142o\u017cono nowy plan treningowy (5 sesji)!", "success");
    } catch (e) { onNotify(typeof e === "string" ? e : "Practice plan error", "error"); }
    finally { setLoading(false); }
  }, [lang, onNotify]);

  useEffect(() => { void loadPlan(focus, false); }, [focus, loadPlan]);
  const handleToggleDone = async (beatmapId: number) => {
    try { setPlan(await invoke<PracticePlan>("toggle_practice_done", { beatmapId })); }
    catch (e) { onNotify(typeof e === "string" ? e : "Error", "error"); }
  };
  const roleBadge = (role: string) => role === "warmup" ? { text: lang === "en" ? "WARM-UP" : "ROZGRZEWKA", bg: "rgba(56,189,248,0.18)", col: "#7dd3fc" } : role === "challenge" ? { text: lang === "en" ? "CHALLENGE" : "WYZWANIE", bg: "rgba(248,113,113,0.20)", col: "#fca5a5" } : { text: lang === "en" ? "FOCUS" : "TRENING", bg: "rgba(244,114,182,0.22)", col: "#f9a8d4" };
  const isDone = (m: PracticeMapItem) => m.manual_done || (playedIdsLoaded ? playedBeatmapIds.has(m.beatmap_id) : m.played);
  const totalMaps = plan ? plan.sessions.reduce((a, s) => a + s.maps.length, 0) : 0;
  const doneMaps = plan ? plan.sessions.reduce((a, s) => a + s.maps.filter(isDone).length, 0) : 0;

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
      <div className="warmup-bar" style={{ justifyContent: "space-between", flexWrap: "wrap", gap: 12, padding: "14px 16px" }}>
        <div style={{ display: "flex", alignItems: "center", gap: 10 }}>
          <Target size={19} color="#f472b6" />
          <div>
            <strong style={{ fontSize: 15.5 }}>{lang === "en" ? "Your weekly training plan (5 sessions)" : "Tw\u00f3j plan treningowy na tydzie\u0144 (5 sesji)"}</strong>
            <div style={{ fontSize: 12, color: "var(--text-muted)" }}>{plan ? (lang === "en" ? `${doneMaps} / ${totalMaps} maps completed${DOT}Each session: 1 warm-up, 2 focus, 1 challenge` : `Uko\u0144czono ${doneMaps} / ${totalMaps} map${DOT}Ka\u017cda sesja: rozgrzewka, 2x trening s\u0142abego skilla, 1x wyzwanie`) : ""}</div>
          </div>
        </div>
        <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
          <select value={focus} onChange={(e) => setFocus(e.target.value)} style={{ padding: "6px 10px", borderRadius: 8, background: "#231e33", color: "#fff", border: "1px solid rgba(255,255,255,0.14)", fontSize: 12.5 }}>
            <option value="auto">{lang === "en" ? "Auto (my weakest skills)" : "Auto (moje najs\u0142absze skille)"}</option>
            <option value="stream">Stream / Speed</option><option value="js">Jumpstream (JS)</option><option value="hs">Handstream (HS)</option>
            <option value="cj">Chordjack (CJ)</option><option value="speedjack">Speedjack</option><option value="tech">Tech</option><option value="ln">LN (Holdy)</option>
          </select>
          <button type="button" className="btn-primary" disabled={loading} onClick={() => void loadPlan(focus, true)}>{loading ? <Loader2 size={14} style={{ animation: "spin 1s linear infinite" }} /> : <RefreshCw size={14} />}{lang === "en" ? "New plan" : "Nowy plan"}</button>
        </div>
      </div>

      {loading && !plan ? (
        <div className="warmup-bar" style={{ justifyContent: "center", padding: 36, gap: 10 }}><Loader2 size={18} style={{ animation: "spin 1s linear infinite" }} /><span>{lang === "en" ? "Analyzing your Dan profile..." : "Analizuj\u0119 Tw\u00f3j profil Dan i uk\u0142adam plan treningu..."}</span></div>
      ) : plan && (
        <>
          <div className="warmup-bar" style={{ flexDirection: "column", alignItems: "stretch", gap: 10, padding: 14 }}>
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", flexWrap: "wrap", gap: 8 }}>
              <strong style={{ fontSize: 13.5 }}>{focus === "auto" ? (lang === "en" ? "What to train to improve fastest (dan-calc):" : "Co warto teraz \u0107wiczy\u0107, \u017ceby najszybciej zrobi\u0107 progres (dan-calc):") : (lang === "en" ? "Custom focus active:" : "Wybrany fokus treningu:")}</strong>
              <span style={{ fontSize: 12, color: "var(--text-muted)" }}><strong>{plan.rc_dan_label}</strong>{` (${plan.rc_dan.toFixed(1)})${DOT}`}<strong>{plan.ln_dan_label}</strong>{` (${plan.ln_dan.toFixed(1)})${DOT}${plan.global_avg_acc.toFixed(1)}% acc`}</span>
            </div>
            <div style={{ width: "100%", height: 7, borderRadius: 99, background: "rgba(255,255,255,0.08)", overflow: "hidden" }}><div style={{ width: `${totalMaps > 0 ? Math.round((doneMaps / totalMaps) * 100) : 0}%`, height: "100%", background: "linear-gradient(90deg, #a855f7, #f472b6, #4ade80)", transition: "width 0.3s ease" }} /></div>
            <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(210px, 1fr))", gap: 8 }}>
              {plan.priorities.slice(0, 3).map((d, idx) => (
                <div key={d.skill} style={{ padding: "9px 12px", borderRadius: 10, background: "rgba(255,255,255,0.035)", border: "1px solid rgba(255,255,255,0.08)", fontSize: 12 }}>
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", marginBottom: 3 }}><strong style={{ color: idx === 0 ? "#f9a8d4" : "#e9d5ff" }}>{`#${idx + 1}${DOT}${d.label}`}</strong><span style={{ fontSize: 11, color: "#d8b4fe", fontWeight: 600 }}>{d.dan_label}</span></div>
                  <div style={{ color: "var(--text-muted)", lineHeight: 1.35 }}>{d.reason}</div>
                </div>
              ))}
            </div>
          </div>

          {plan.sessions.map((sess) => {
            const sDone = sess.maps.filter(isDone).length;
            return (
              <div key={sess.session_num} style={{ display: "flex", flexDirection: "column", gap: 10 }}>
                <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", padding: "0 4px" }}>
                  <div style={{ display: "flex", alignItems: "center", gap: 8 }}><strong style={{ fontSize: 15 }}>{`${lang === "en" ? `Session ${sess.session_num}` : `Sesja ${sess.session_num}`}${DOT}${sess.focus_label}`}</strong><span className={sDone >= sess.maps.length && sess.maps.length > 0 ? "badge done" : "badge"}>{sDone}/{sess.maps.length}</span></div>
                  {sDone >= sess.maps.length && sess.maps.length > 0 && <span style={{ fontSize: 12, color: "#4ade80" }}>{"\u2713"} {lang === "en" ? "Completed!" : "Sesja uko\u0144czona!"}</span>}
                </div>
                <div style={{ display: "grid", gridTemplateColumns: "repeat(auto-fit, minmax(250px, 1fr))", gap: 12 }}>
                  {sess.maps.map((m) => {
                    const done = isDone(m), rb = roleBadge(m.role), inQueue = queueIds.has(m.beatmap_id);
                    const cover = m.beatmapset_id > 0 ? `https://assets.ppy.sh/beatmaps/${m.beatmapset_id}/covers/card@2x.jpg` : "";
                    return (
                      <div key={m.beatmap_id} className="map-card" style={{ position: "relative", overflow: "hidden", padding: 14, display: "flex", flexDirection: "column", gap: 8, borderRadius: 12, border: done ? "1px solid rgba(74,222,128,0.45)" : "1px solid rgba(255,255,255,0.09)" }}>
                        {cover && (<><img src={cover} alt="" loading="lazy" onError={(e) => { (e.currentTarget as HTMLImageElement).style.display = "none"; }} style={{ position: "absolute", inset: 0, width: "100%", height: "100%", objectFit: "cover", opacity: 0.16, pointerEvents: "none" }} /><div style={{ position: "absolute", inset: 0, background: "linear-gradient(180deg, rgba(20,18,29,0.58) 0%, rgba(20,18,29,0.92) 72%)", pointerEvents: "none" }} /></>)}
                        <div style={{ position: "relative", display: "flex", flexDirection: "column", gap: 8 }}>
                          <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 6 }}>
                            <div style={{ display: "flex", gap: 5, flexWrap: "wrap", alignItems: "center" }}>
                              <span className="badge" style={{ background: rb.bg, color: rb.col }}>{rb.text}</span>
                              {m.dan_label && <span className="badge">{m.dan_label}</span>}
                              <span className="badge">{lang === "en" ? `Goal ${m.target_acc.toFixed(0)}%` : `Cel ~${m.target_acc.toFixed(0)}%`}</span>
                              {done && <span className="badge done">{"\u2713"} {lang === "en" ? "Done" : "Zagrane"}</span>}
                            </div>
                            <button type="button" className="btn-secondary" style={{ padding: "3px 6px" }} onClick={() => void handleToggleDone(m.beatmap_id)} title={lang === "en" ? "Toggle completed" : "Odhacz / cofnij"}><Check size={12} color={done ? "#4ade80" : undefined} /></button>
                          </div>
                          <div className="card-title">{m.meta.title}</div>
                          <div className="card-subtitle">{`${m.meta.artist}${DOT}[${m.meta.version}]`}</div>
                          <div style={{ display: "flex", gap: 8, flexWrap: "wrap", fontSize: 12, color: "var(--text-muted)" }}><span>{"\u2605"}{m.rosu_sr.toFixed(2)}</span><span>{Math.round(m.bpm)} BPM</span><span>{fmtLen(m.total_length)}</span><span>LN {Math.round(m.ln_percent)}%</span><span style={{ color: "#f472b6" }}>{m.skill.toUpperCase()}</span></div>
                          <MiniBars profile={m.meta.density_profile} />
                          <MiniAudioPreview beatmapsetId={m.beatmapset_id} />
                          <div className="card-actions">
                            <button type="button" className="btn-primary" disabled={Boolean(openingMapIds[m.beatmap_id])} onClick={() => onOpenBeatmap(m.beatmap_id, m.meta.title)}>{openingMapIds[m.beatmap_id] ? <Loader2 size={14} style={{ animation: "spin 1s linear infinite" }} /> : <ExternalLink size={14} />}{lang === "en" ? "Open in osu!" : "Otw\u00f3rz w osu!"}</button>
                            <button type="button" className="btn-secondary" onClick={() => onOpenSimilar(m.beatmap_id)} title={lang === "en" ? "Similar maps" : "Podobne mapy"}><Sparkles size={14} /></button>
                            <button type="button" className="btn-secondary" onClick={() => onToggleQueueById(m.beatmap_id)} title={inQueue ? (lang === "en" ? "In queue" : "W kolejce") : (lang === "en" ? "Add to queue" : "Dodaj do kolejki")}><Bookmark size={14} fill={inQueue ? "currentColor" : "none"} /></button>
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