import React, { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  AlertTriangle,
  CheckCircle2,
  Dices,
  ExternalLink,
  Flame,
  Loader2,
  Pause,
  Play,
  RefreshCw,
  SkipForward,
  Trophy,
  Volume2,
} from "lucide-react";
import { LuckyStatePayload } from "../types";
import { useAudioPlayer } from "./AudioContext";
import { useI18n } from "../i18n";
import { StyleMixBar } from "./StyleMixBar";
import { shouldIgnoreCardClick } from "../utils/styleMix";

interface LuckyMapTabProps {
  isActiveTab: boolean;
  hasApiKeys: boolean;
  liveSyncVersion?: number;
  onOpenedMap?: () => void;
  onOpenSettings: () => void;
  onOpenDetails?: (beatmapId: number, ratePct?: number, title?: string) => void;
  onNotify: (msg: string, tone: "info" | "success" | "error") => void;
}

const AUTO_CHECK_INTERVAL_MS = 10_000;

function isUnrankedOrGraveyardStatus(status: string): boolean {
  const s = status.trim().toLowerCase();
  return !["ranked", "approved", "loved", "1", "2", "4"].includes(s);
}

export const LuckyMapTab: React.FC<LuckyMapTabProps> = ({
  isActiveTab,
  hasApiKeys,
  liveSyncVersion,
  onOpenedMap,
  onOpenSettings,
  onOpenDetails,
  onNotify,
}) => {
  const { lang, t, translateBackend } = useI18n();
  const { playingId, progress, volume, setVolume, togglePlay } = useAudioPlayer();
  const [state, setState] = useState<LuckyStatePayload | null>(null);
  const [loading, setLoading] = useState(true);
  const [drawing, setDrawing] = useState(false);
  const [checking, setChecking] = useState(false);
  const [sourceMode, setSourceMode] = useState<"library" | "new">("library");
  const [chaosMode, setChaosMode] = useState(false);
  const [includeLoved, setIncludeLoved] = useState(true);
  const [manualAcc, setManualAcc] = useState<string>("96.5");
  const [openingMap, setOpeningMap] = useState(false);
  const [errorMsg, setErrorMsg] = useState<string | null>(null);
  const [rateLimitUntil, setRateLimitUntil] = useState<number>(0);

  // StrictMode-safe refs to prevent overlapping requests and respect 429 backoff
  const inFlightCheckRef = useRef(false);
  const backoffSecsRef = useRef(30);
  const rateLimitUntilRef = useRef(0);

  const loadState = useCallback(async () => {
    try {
      const payload = await invoke<LuckyStatePayload>("get_lucky_map_state");
      setState(payload);
      setErrorMsg(null);
    } catch (err) {
      setErrorMsg(
        typeof err === "string" ? translateBackend(err) : t("toastLuckyStateError")
      );
    } finally {
      setLoading(false);
    }
  }, [t, translateBackend]);

  useEffect(() => {
    loadState();
  }, [loadState]);
  useEffect(() => {
    if (liveSyncVersion && liveSyncVersion > 0) {
      void loadState();
    }
  }, [liveSyncVersion, loadState]);


  const handleCheckNow = useCallback(
    async (silent = false) => {
      if (inFlightCheckRef.current) return;
      if (Date.now() < rateLimitUntilRef.current) return;
      if (!hasApiKeys) return;

      inFlightCheckRef.current = true;
      if (!silent) setChecking(true);
      try {
        const res = await invoke<LuckyStatePayload>("check_lucky_run");
        setState(res);
        setErrorMsg(null);
        backoffSecsRef.current = 30;
        rateLimitUntilRef.current = 0;
        setRateLimitUntil(0);

        if (res.last_eval) {
          if (res.last_eval.disqualified_mods.length > 0) {
            onNotify(
              `${t("toastLuckyDisqualifiedPrefix")} ${res.last_eval.disqualified_mods.join(", ")}).`,
              "error"
            );
          } else if (res.active_run?.status === "cleared") {
            onNotify(t("toastLuckyCleared"), "success");
          } else if (res.active_run?.status === "failed") {
            onNotify(t("toastLuckyFailed"), "error");
          } else if (!silent && res.last_eval.processed_count === 0) {
            onNotify(t("toastLuckyNoNewAttempts"), "info");
          }
        }
      } catch (err) {
        const rawMsg = typeof err === "string" ? err : t("toastLuckyCheckError");
        const msg = translateBackend(rawMsg);
        setErrorMsg(msg);
        if (msg.includes("429") || msg.toLowerCase().includes("limit")) {
          const waitMs = backoffSecsRef.current * 1000;
          const until = Date.now() + waitMs;
          rateLimitUntilRef.current = until;
          setRateLimitUntil(until);
          backoffSecsRef.current = Math.min(120, backoffSecsRef.current * 2);
        }
        if (!silent) {
          onNotify(msg, "error");
        }
      } finally {
        inFlightCheckRef.current = false;
        if (!silent) setChecking(false);
      }
    },
    [hasApiKeys, onNotify, t, translateBackend]
  );

  // Auto-check every 10s while on Lucky Map tab with an active run (React.StrictMode safe)
  const activeRunStatus = state?.active_run?.status;
  const [luckyNowSec, setLuckyNowSec] = useState<number>(() => Math.floor(Date.now() / 1000));
  useEffect(() => {
    if (activeRunStatus !== "active") return;
    const startedAt = state?.active_run?.started_at ?? 0;
    const now = Math.floor(Date.now() / 1000);
    setLuckyNowSec(now);
    if (startedAt > 0 && now >= startedAt + 86400) {
      void loadState();
      return;
    }
    const id = window.setInterval(() => {
      const cur = Math.floor(Date.now() / 1000);
      setLuckyNowSec(cur);
      if (startedAt > 0 && cur >= startedAt + 86400) {
        void loadState();
      }
    }, 15_000);
    return () => window.clearInterval(id);
  }, [activeRunStatus, state?.active_run?.started_at, loadState]);
  useEffect(() => {
    if (liveSyncVersion !== undefined || !isActiveTab || activeRunStatus !== "active" || !hasApiKeys) {
      return;
    }
    let cancelled = false;
    const timer = window.setInterval(() => {
      if (!cancelled) {
        void handleCheckNow(true);
      }
    }, AUTO_CHECK_INTERVAL_MS);

    return () => {
      cancelled = true;
      window.clearInterval(timer);
    };
  }, [liveSyncVersion, isActiveTab, activeRunStatus, hasApiKeys, handleCheckNow]);

  const handleDraw = async () => {
    setDrawing(true);
    setErrorMsg(null);
    try {
      const res = await invoke<LuckyStatePayload>("draw_lucky_map", {
        sourceMode,
        chaosMode,
        includeLoved,
      });
      setState(res);
      onNotify(t("toastLuckyDrawn"), "success");
    } catch (err) {
      const msg =
        typeof err === "string" ? translateBackend(err) : t("toastLuckyDrawError");
      setErrorMsg(msg);
      onNotify(msg, "error");
    } finally {
      setDrawing(false);
    }
  };

  const handleAbandon = async () => {
    try {
      const res = await invoke<LuckyStatePayload>("abandon_lucky_run");
      setState(res);
      onNotify(t("toastLuckyAbandoned"), "info");
    } catch (err) {
      onNotify(
        typeof err === "string" ? translateBackend(err) : t("toastLuckyAbandonError"),
        "error"
      );
    }
  };

  const handleManualAttempt = async (passed: boolean) => {
    const parsed = Number.parseFloat(manualAcc.replace(",", "."));
    const acc = Number.isFinite(parsed) ? parsed : passed ? 96.5 : 91.0;
    try {
      const res = await invoke<LuckyStatePayload>("manual_lucky_attempt", {
        passed,
        acc305: acc,
      });
      setState(res);
      onNotify(
        res.active_run?.status === "cleared"
          ? t("toastLuckyManualCleared")
          : res.active_run?.status === "failed"
            ? t("toastLuckyManualFailed")
            : t("toastLuckyManualSaved"),
        res.active_run?.status === "cleared" ? "success" : "info"
      );
    } catch (err) {
      onNotify(
        typeof err === "string" ? translateBackend(err) : t("toastLuckyManualError"),
        "error"
      );
    }
  };

  const handleOpen = async () => {
    if (!state?.active_run) return;
    setOpeningMap(true);
    try {
      onOpenedMap?.();
      await invoke("open_beatmap_in_lazer", { beatmapId: state.active_run.beatmap_id });
      onNotify(t("toastOpeningGeneric"), "info");
    } catch (err) {
      onNotify(
        typeof err === "string" ? translateBackend(err) : t("toastLuckyOpenError"),
        "error"
      );
    } finally {
      setOpeningMap(false);
    }
  };

  const sparkBars = useMemo(() => {
    const pts =
      state?.meta?.density_profile && state.meta.density_profile.length > 0
        ? state.meta.density_profile
        : [2, 4, 3, 6, 5, 8, 6, 4, 5, 7, 4, 3];
    const maxVal = Math.max(...pts, 1);
    return pts.map((val) => ({
      pct: Math.max(14, Math.round((val / maxVal) * 100)),
      heavy: val >= maxVal * 0.78,
    }));
  }, [state?.meta?.density_profile]);

  const stats = state?.stats ?? {
    cleared_count: 0,
    failed_count: 0,
    current_streak: 0,
    best_streak: 0,
  };
  const totalFinished = stats.cleared_count + stats.failed_count;
  const winRate = totalFinished > 0 ? Math.round((stats.cleared_count / totalFinished) * 100) : 0;

  const activeRun = state?.active_run ?? null;
  const bm = state?.beatmap ?? null;
  const metrics = state?.metrics ?? null;
  const meta = state?.meta ?? null;
  const isRunActive = activeRun?.status === "active";
  const remainingChances = activeRun
    ? Math.max(0, activeRun.max_attempts - activeRun.attempts_used)
    : 3;
  const showManualConfirm =
    Boolean(isRunActive && bm) &&
    (isUnrankedOrGraveyardStatus(bm!.ranked_status) || bm!.beatmap_id < 0);
  const setId = bm?.beatmapset_id ?? 0;
  const isPlaying = setId > 0 && playingId === setId;

  return (
    <div style={{ display: "flex", flexDirection: "column", gap: 14 }}>
      {/* Controls bar */}
      <div className="controls-row">
        <div style={{ display: "flex", alignItems: "center", gap: 10, flexWrap: "wrap" }}>
          <div className="pill-group">
            <button
              type="button"
              className={`pill-btn ${sourceMode === "library" ? "active" : ""}`}
              onClick={() => setSourceMode("library")}
              title={isRunActive ? (lang === "en" ? "Finish or forfeit active run first" : "Najpierw doko\u0144cz lub poddaj aktywny run") : undefined}
              disabled={isRunActive}
            >
              {t("luckySourceLibrary")}
            </button>
            <button
              type="button"
              className={`pill-btn ${sourceMode === "new" ? "active" : ""}`}
              onClick={() => setSourceMode("new")}
              title={isRunActive ? (lang === "en" ? "Finish or forfeit active run first" : "Najpierw doko\u0144cz lub poddaj aktywny run") : undefined}
              disabled={isRunActive}
            >
              {t("luckySourceNew")}
            </button>
          </div>

          <label
            className="checkbox-row"
            style={{ paddingTop: 0 }}
            title={
              lang === "en"
                ? "Disables SR comfort, SV/gimmick and vibro filters — anything 4K can be drawn!"
                : "Wy\u0142\u0105cza filtry poziomu SR, SV/gimmick i vibro \u2014 mo\u017ce wypa\u015b\u0107 dowolna mapa 4K!"
            }
          >
            <input
              type="checkbox"
              className="dark-checkbox"
              checked={chaosMode}
              disabled={isRunActive}
              onChange={(e) => setChaosMode(e.target.checked)}
            />
            <span>{t("luckyChaosMode")}</span>
          </label>

          {sourceMode === "new" && (
            <label className="checkbox-row" style={{ paddingTop: 0 }}>
              <input
                type="checkbox"
                className="dark-checkbox"
                checked={includeLoved}
                disabled={isRunActive}
                onChange={(e) => setIncludeLoved(e.target.checked)}
              />
              <span>{t("luckyIncludeLoved")}</span>
            </label>
          )}
        </div>

        <button
          type="button"
          className="btn-primary"
          disabled={drawing || isRunActive || (sourceMode === "new" && !hasApiKeys)}
          onClick={handleDraw}
        >
          {drawing ? (
            <Loader2 size={15} style={{ animation: "spin 1s linear infinite" }} />
          ) : (
            <Dices size={15} />
          )}
          {drawing ? t("luckyDrawing") : t("luckyDrawBtn")}
        </button>
      </div>

      {/* Stats strip */}
      <div className="warmup-bar">
        <div style={{ display: "flex", alignItems: "center", gap: 18, flexWrap: "wrap" }}>
          <span style={{ fontSize: 13.5 }}>
            {t("luckyClearedFailed")}{" "}
            <strong style={{ color: "var(--success)" }}>{stats.cleared_count}</strong>
            {" / "}
            <strong style={{ color: "var(--danger)" }}>{stats.failed_count}</strong>
          </span>
          <span style={{ fontSize: 13.5 }}>
            {t("luckyWinRate")} <strong>{winRate}%</strong>
          </span>
          <span style={{ fontSize: 13.5, display: "inline-flex", alignItems: "center", gap: 5 }}>
            <Flame size={14} style={{ color: "var(--accent)" }} />
            {t("luckyStreak")} <strong>{stats.current_streak}</strong>
          </span>
          <span style={{ fontSize: 13.5, display: "inline-flex", alignItems: "center", gap: 5 }}>
            <Trophy size={14} style={{ color: "#ffd0ab" }} />
            {t("luckyBest")} <strong>{stats.best_streak}</strong>
          </span>
        </div>

        {isRunActive && (
          <span className="badge new">
            {t("luckyAutoCheck")} {rateLimitUntil > Date.now() ? t("luckyRatePaused") : ""}
          </span>
        )}
      </div>

      {!hasApiKeys && (
        <div className="hint-box" style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 10 }}>
          <span>{t("luckyMissingKeys")}</span>
          <button type="button" className="btn-secondary" onClick={onOpenSettings}>
            {t("setKeysBtn")}
          </button>
        </div>
      )}

      {errorMsg && (
        <div
          className="hint-box"
          style={{
            borderColor: "rgba(233, 117, 117, 0.45)",
            color: "#f4a4a4",
            display: "flex",
            alignItems: "center",
            gap: 8,
          }}
        >
          <AlertTriangle size={15} />
          <span>{errorMsg}</span>
        </div>
      )}

      {loading ? (
        <div className="skeleton-card" />
      ) : !activeRun || !bm ? (
        <div className="empty-state">
          <Dices size={28} style={{ color: "var(--accent)" }} />
          <p>
            {t("luckyEmptyPrefix")}
            {sourceMode === "library" ? t("luckySourceLibrary") : t("luckySourceNew")}
            {t("luckyEmptySuffix")}
          </p>
        </div>
      ) : (
        <div
          className={`map-card ${activeRun.status === "cleared" ? "done" : ""} ${onOpenDetails ? "is-clickable" : ""}`}
          onClick={onOpenDetails ? (e) => { if (shouldIgnoreCardClick(e)) return; onOpenDetails(bm.beatmap_id, metrics?.rate_pct ?? 100, meta?.title); } : undefined}
        >
          {setId > 0 && (
            <div className="card-bg">
              <img
                src={`https://assets.ppy.sh/beatmaps/${setId}/covers/card@2x.jpg`}
                alt=""
                loading="lazy"
              />
              <div className="card-bg-gradient" />
            </div>
          )}

          <div className="card-content">
            <div className="card-top-badges">
              <div className="badge-row">
                <span className="badge">{bm.ranked_status ? bm.ranked_status[0].toUpperCase() + bm.ranked_status.slice(1) : (lang === "en" ? "Local" : "Lokalna")}</span>
                {state?.dan_label && (
                  <span className="badge pp" title={lang === "en" ? "Dan estimate from mania-tracker dan-calc" : "Ocena Dan z mania-tracker dan-calc"}>
                    {state.dan_label}
                  </span>
                )}
                <span className="badge">
                  {activeRun.source_mode === "new" ? t("luckySourceNewBadge") : t("luckySourceLibrary")}
                </span>
                <span className="badge">
                  {t("luckyChances")} {remainingChances}/{activeRun.max_attempts}
                </span>
                <span className="badge pp">
                  {t("luckyGoalClearPrefix")} {activeRun.target_acc.toFixed(1)}%
                </span>
                {activeRun.status === "active" && (() => {
                  const rem = Math.max(0, activeRun.started_at + 86400 - luckyNowSec);
                  const hh = Math.floor(rem / 3600);
                  const mm = Math.floor((rem % 3600) / 60);
                  const bg = rem < 3600 ? "rgba(248,113,113,0.22)" : rem < 14400 ? "rgba(251,191,36,0.20)" : "rgba(168,85,247,0.18)";
                  const col = rem < 3600 ? "#fca5a5" : rem < 14400 ? "#fde68a" : "#e9d5ff";
                  return (
                    <span className="badge" style={{ background: bg, color: col }} title={lang === "en" ? "Time left before auto-fail (24h)" : "Pozosta\u0142y czas na zagranie mapy (potem pora\u017cka)"}>
                      {"\u23f1"} {hh}h {String(mm).padStart(2, "0")}m
                    </span>
                  );
                })()}
                {bm.is_stamina_trap && <span className="badge push">Stamina</span>}
                {activeRun.status === "cleared" && (
                  <span className="badge done">
                    <CheckCircle2 size={11} style={{ display: "inline", marginRight: 3 }} />
                    {lang === "en" ? "Cleared" : "Zaliczona"}
                  </span>
                )}
                {activeRun.status === "failed" && (
                  <span
                    className="badge"
                    style={{
                      background: "rgba(233, 117, 117, 0.2)",
                      color: "#f4a4a4",
                      borderColor: "rgba(233, 117, 117, 0.45)",
                    }}
                  >
                    {lang === "en" ? "Failed" : "Nie zaliczona"}
                  </span>
                )}
              </div>

              <span style={{ fontSize: 12.5, color: "var(--text-muted)" }}>
                {activeRun.attempts_used === 0 && activeRun.best_acc_305 <= 0 ? (
                  <strong>{lang === "en" ? "No attempt yet" : "Brak wyniku"}</strong>
                ) : (
                  <>
                    {t("bestAccLabel")} <strong>{activeRun.best_acc_305.toFixed(2)}%</strong>
                  </>
                )}
              </span>
            </div>

            <div>
              <div className="card-title">
                {meta?.title || `Beatmap #${bm.beatmap_id}`}
              </div>
              <div className="card-subtitle">
                {meta?.artist || t("unknownArtist")} · [{meta?.version || "4K"}]
              </div>
            </div>

            <div className="card-stats-line">
              <span>★ {(metrics?.rosu_sr ?? 0).toFixed(2)}</span>
              <span className="stat-dot">•</span>
              <span>{Math.round(bm.bpm_mode)} BPM</span>
              <span className="stat-dot">•</span>
              <span>{`${Math.floor(Math.max(0, Math.round(bm.drain_sec)) / 60)}:${String(Math.max(0, Math.round(bm.drain_sec)) % 60).padStart(2, "0")}`}</span>
              <span className="stat-dot">•</span>
              {(() => {
                const effStyle = (state?.display_style || bm.dominant_style || "stream").toLowerCase();
                const styleKey =
                  effStyle === "jumpstream"
                    ? "js"
                    : effStyle === "handstream"
                      ? "hs"
                      : effStyle === "chordjack"
                        ? "cj"
                        : effStyle;
                return (
                  <span className="style-badge" data-style={styleKey}>
                    {styleKey.toUpperCase()}
                  </span>
                );
              })()}
              <span className="stat-dot">•</span>
              <span>LN {Math.round(bm.ln_ratio * 100)}%</span>
            </div>

            <StyleMixBar
              beatmapId={bm.beatmap_id}
              fallbackStyle={bm.dominant_style}
              isStaminaTrap={bm.is_stamina_trap}
            />

            {/* Density wave preview */}
            <div className="sparkline-wrap lucky-sparkline-wrap" title={t("luckyWaveTooltip")}>
              {sparkBars.map((b, i) => (
                <div
                  key={i}
                  style={{
                    flex: 1,
                    height: `${b.pct}%`,
                    background: b.pct >= 72
                      ? "linear-gradient(180deg, #f472b6 0%, #c084fc 100%)"
                      : b.pct >= 45
                        ? "linear-gradient(180deg, rgba(244, 114, 182, 0.62) 0%, rgba(139, 92, 246, 0.68) 100%)"
                        : "linear-gradient(180deg, rgba(167, 139, 250, 0.36) 0%, rgba(139, 92, 246, 0.24) 100%)",
                  }}
                />
              ))}
            </div>

            {setId > 0 && (
              <div className="card-audio-row">
                <button
                  type="button"
                  className={`audio-play-btn ${isPlaying ? "playing" : ""}`}
                  onClick={() => togglePlay(setId, `https://b.ppy.sh/preview/${setId}.mp3`)}
                >
                  {isPlaying ? <Pause size={14} /> : <Play size={14} />}
                </button>
                <div className="audio-progress-track">
                  <div
                    className="audio-progress-fill"
                    style={{ width: isPlaying ? `${Math.round(progress * 100)}%` : "0%" }}
                  />
                </div>
                <Volume2 size={14} style={{ color: "var(--text-dim)" }} />
                <input
                  type="range"
                  min={0}
                  max={1}
                  step={0.05}
                  value={volume}
                  onChange={(e) => setVolume(Number(e.target.value))}
                  style={{ width: 58 }}
                />
              </div>
            )}

            <div className="card-actions" style={{ flexWrap: "wrap" }}>
              <button
                type="button"
                className="btn-primary"
                disabled={openingMap}
                onClick={handleOpen}
              >
                {openingMap ? (
                  <Loader2 size={15} style={{ animation: "spin 1s linear infinite" }} />
                ) : (
                  <ExternalLink size={15} />
                )}
                {openingMap ? t("downloadingBtn") : t("openInOsuBtn")}
              </button>

              {isRunActive && (
                <>
                  <button
                    type="button"
                    className="btn-secondary"
                    disabled={checking || !hasApiKeys}
                    onClick={() => void handleCheckNow(false)}
                  >
                    {checking ? (
                      <Loader2 size={14} style={{ animation: "spin 1s linear infinite" }} />
                    ) : (
                      <RefreshCw size={14} />
                    )}
                    {t("luckyCheckResultBtn")}
                  </button>
                  <button
                    type="button"
                    className="btn-secondary"
                    onClick={handleAbandon}
                  >
                    <SkipForward size={14} />
                    {t("luckyAbandonBtn")}
                  </button>
                </>
              )}
            </div>

            {showManualConfirm && (
              <div
                className="hint-box"
                style={{
                  display: "flex",
                  alignItems: "center",
                  justifyContent: "space-between",
                  gap: 10,
                  flexWrap: "wrap",
                }}
              >
                <span>{t("luckyManualHint")}</span>
                <div style={{ display: "flex", alignItems: "center", gap: 8 }}>
                  <input
                    type="number"
                    step="0.1"
                    min="0"
                    max="100"
                    className="filter-input"
                    style={{ width: 78 }}
                    value={manualAcc}
                    onChange={(e) => setManualAcc(e.target.value)}
                  />
                  <button
                    type="button"
                    className="btn-secondary"
                    onClick={() => handleManualAttempt(true)}
                  >
                    {t("luckyManualPassBtn")}
                  </button>
                  <button
                    type="button"
                    className="btn-secondary"
                    onClick={() => handleManualAttempt(false)}
                  >
                    {t("luckyManualFailBtn")}
                  </button>
                </div>
              </div>
            )}
          </div>
        </div>
      )}
    </div>
  );
};
