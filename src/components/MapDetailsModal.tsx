import React, { useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  Bookmark,
  Check,
  ExternalLink,
  Loader2,
  Sparkles,
  X,
} from "lucide-react";
import {
  MapDetailsPayload,
  MapDetailsTarget,
  normStyleKey,
  styleFullLabel,
} from "../utils/styleMix";
import { StyleMixBar } from "./StyleMixBar";

interface MapDetailsModalProps {
  target: MapDetailsTarget;
  lang: "pl" | "en";
  isOpening?: boolean;
  openingMapIds?: Record<number, boolean>;
  inQueue?: boolean;
  queueIds?: Set<number>;
  onOpenBeatmap: (beatmapId: number, title?: string) => void;
  onOpenSimilar?: (beatmapId: number) => void;
  onToggleQueue?: (payload: MapDetailsPayload) => void;
  onClose: () => void;
}

const MSD_DISPLAY_ORDER = [
  "Jumpstream",
  "Stamina",
  "Handstream",
  "Technical",
  "Stream",
  "Chordjack",
  "JackSpeed",
];

function fmtLength(seconds: number): string {
  const s = Math.max(0, Math.round(seconds));
  const m = Math.floor(s / 60);
  const rem = s % 60;
  return `${m}:${rem.toString().padStart(2, "0")}`;
}

function fmtPlays(n: number): string {
  if (n >= 1_000_000) return `${(n / 1_000_000).toFixed(1)}M`;
  if (n >= 1_000) return `${(n / 1_000).toFixed(1)}K`;
  return String(n);
}

function fmtDate(ts: number, lang: "pl" | "en"): string {
  if (!ts || ts <= 0) return "—";
  try {
    return new Date(ts * 1000).toLocaleDateString(lang === "en" ? "en-US" : "pl-PL", {
      day: "2-digit",
      month: "2-digit",
      year: "numeric",
    });
  } catch {
    return "—";
  }
}

function parseMods(modsJson: string): string[] {
  try {
    const arr = JSON.parse(modsJson);
    if (!Array.isArray(arr)) return [];
    return arr
      .map((m) => (typeof m === "string" ? m : m?.acronym ? String(m.acronym) : ""))
      .filter(Boolean);
  } catch {
    return [];
  }
}

function statusPillLabel(raw: string): string {
  const s = (raw || "").trim().toLowerCase();
  if (s === "ranked" || s === "approved" || s === "1" || s === "2") return "RANKED";
  if (s === "loved" || s === "4") return "LOVED";
  return "UNRANKED";
}

export const MapDetailsModal: React.FC<MapDetailsModalProps> = ({
  target,
  lang,
  isOpening = false,
  openingMapIds,
  inQueue = false,
  queueIds,
  onOpenBeatmap,
  onOpenSimilar,
  onToggleQueue,
  onClose,
}) => {
  const [activeBeatmapId, setActiveBeatmapId] = useState<number>(target.beatmapId);
  const [showAllDiffs, setShowAllDiffs] = useState(false);
  const [data, setData] = useState<MapDetailsPayload | null>(null);
  const [loading, setLoading] = useState(true);
  const [error, setError] = useState<string | null>(null);
  const [selectedRate, setSelectedRate] = useState<number>(target.ratePct ?? 100);
  const [coverFailed, setCoverFailed] = useState(false);
  const [rateLoading, setRateLoading] = useState(false);
  const triedRatesRef = useRef<Set<number>>(new Set());
  const requestedRateRef = useRef<number>(target.ratePct ?? 100);
  const prevTargetIdRef = useRef<number>(target.beatmapId);

  // All hooks unconditionally at top level (Rules of Hooks).
  useEffect(() => {
    if (prevTargetIdRef.current !== target.beatmapId) {
      prevTargetIdRef.current = target.beatmapId;
      requestedRateRef.current = target.ratePct ?? 100;
      setActiveBeatmapId(target.beatmapId);
      setShowAllDiffs(false);
      setCoverFailed(false);
    }
  }, [target.beatmapId, target.ratePct]);

  useEffect(() => {
    let cancelled = false;
    const reqRate = requestedRateRef.current;
    setLoading(true);
    setError(null);
    triedRatesRef.current = new Set([reqRate]);
    void invoke<MapDetailsPayload>("get_map_details", {
      beatmapId: activeBeatmapId,
      ratePct: reqRate,
    })
      .then((res) => {
        if (cancelled) return;
        setData(res);
        setSelectedRate(res.selected_rate_pct);
        requestedRateRef.current = res.selected_rate_pct;
        triedRatesRef.current.add(res.selected_rate_pct);
      })
      .catch((e) => {
        if (cancelled) return;
        setError(typeof e === "string" ? e : String(e));
      })
      .finally(() => {
        if (!cancelled) setLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [activeBeatmapId]);

  useEffect(() => {
    if (!data || loading || data.beatmap_id !== activeBeatmapId) return;
    if (data.dan_estimates.some((d) => d.rate_pct === selectedRate)) return;
    if (triedRatesRef.current.has(selectedRate)) return;
    triedRatesRef.current.add(selectedRate);
    let cancelled = false;
    setRateLoading(true);
    void invoke<MapDetailsPayload>("get_map_details", {
      beatmapId: activeBeatmapId,
      ratePct: selectedRate,
    })
      .then((res) => {
        if (cancelled) return;
        setData(res);
      })
      .catch(() => {
        // Keep current payload and show discreet missing-MSD hint.
      })
      .finally(() => {
        if (!cancelled) setRateLoading(false);
      });
    return () => {
      cancelled = true;
    };
  }, [data, loading, selectedRate, activeBeatmapId]);

  useEffect(() => {
    const onKey = (ev: KeyboardEvent) => {
      if (ev.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const exactMetrics = useMemo(() => {
    if (!data) return null;
    return data.rate_metrics.find((m) => m.rate_pct === selectedRate) ?? null;
  }, [data, selectedRate]);

  const activeMetrics = useMemo(() => {
    if (!data) return null;
    return (
      exactMetrics ??
      data.rate_metrics.find((m) => m.rate_pct === 100) ??
      data.rate_metrics[0] ??
      null
    );
  }, [data, exactMetrics]);

  const activeDan = useMemo(() => {
    if (!data) return null;
    return (
      data.dan_estimates.find((d) => d.rate_pct === selectedRate) ??
      null
    );
  }, [data, selectedRate]);

  const msdMap = useMemo(() => {
    const map = new Map<string, number>();
    if (!activeDan) return map;
    for (const [k, v] of activeDan.msd_entries) {
      if (Number.isFinite(v) && v > 0) map.set(k.toLowerCase(), v);
    }
    return map;
  }, [activeDan]);

  const overallMsd = msdMap.get("overall") ?? null;

  const msdSkills = useMemo(() => {
    const out: { key: string; label: string; value: number }[] = [];
    for (const name of MSD_DISPLAY_ORDER) {
      const val = msdMap.get(name.toLowerCase());
      if (val !== undefined && Number.isFinite(val) && val > 0) {
        out.push({ key: normStyleKey(name), label: name.toUpperCase(), value: val });
      }
    }
    out.sort((a, b) => b.value - a.value);
    return out;
  }, [msdMap]);

  const densityBars = useMemo(() => {
    const pts = data?.cache?.density_profile ?? [];
    if (pts.length === 0) return [];
    const maxVal = Math.max(...pts, 1);
    return pts.map((val) => ({
      val,
      pct: Math.max(8, Math.round((val / maxVal) * 100)),
    }));
  }, [data?.cache?.density_profile]);

  const beatmapsetId = data?.beatmap?.beatmapset_id || data?.cache?.beatmapset_id || 0;
  const coverUrl = beatmapsetId > 0 ? `https://assets.ppy.sh/beatmaps/${beatmapsetId}/covers/card@2x.jpg` : "";
  const title = data?.cache?.title || target.title || `Beatmap #${activeBeatmapId}`;
  const activeIsOpening = openingMapIds ? Boolean(openingMapIds[activeBeatmapId]) : isOpening;
  const activeInQueue = queueIds ? queueIds.has(activeBeatmapId) : inQueue;
  const allDiffs = data?.diffs ?? [];
  const DIFF_COLLAPSE_LIMIT = 8;
  const visibleDiffs = useMemo(() => {
    if (showAllDiffs || allDiffs.length <= DIFF_COLLAPSE_LIMIT) return allDiffs;
    const base = allDiffs.slice(0, 6);
    const activeItem = allDiffs.find((d) => d.beatmap_id === activeBeatmapId);
    if (activeItem && !base.some((d) => d.beatmap_id === activeBeatmapId)) {
      return [...base, activeItem];
    }
    return allDiffs.slice(0, 7);
  }, [allDiffs, showAllDiffs, activeBeatmapId]);
  const hiddenDiffsCount = Math.max(0, allDiffs.length - visibleDiffs.length);
  const handleSelectDiff = (nextId: number) => {
    if (nextId === activeBeatmapId) return;
    requestedRateRef.current = selectedRate;
    setActiveBeatmapId(nextId);
  };
  const artist = data?.cache?.artist || "";
  const creator = data?.cache?.creator || "";
  const version = data?.cache?.version || "4K";
  const statusRaw = data?.beatmap?.ranked_status || data?.cache?.status || "";
  const statusLbl = statusPillLabel(statusRaw);
  const rateMult = Math.max(0.5, selectedRate / 100);
  const activeSr = activeMetrics?.rosu_sr ?? data?.cache?.star_rating ?? null;
  const isSrFallback = selectedRate !== 100 && !exactMetrics && activeSr !== null;
  const fallbackSrRateLabel = activeMetrics ? `${(activeMetrics.rate_pct / 100).toFixed(2)}×` : "1.00×";
  const baseBpm = data?.beatmap?.bpm_mode ?? data?.cache?.bpm ?? 0;
  const bpmMax = data?.beatmap?.bpm_max ?? baseBpm;
  const effBpm = baseBpm * rateMult;
  const effBpmMax = bpmMax * rateMult;
  const baseLen = data?.beatmap?.drain_sec || data?.cache?.hit_length || data?.cache?.total_length || 0;
  const effLen = baseLen / rateMult;
  const lnCount = data?.beatmap?.ln_count ?? activeMetrics?.n_hold_notes ?? 0;
  const lnPct = data?.beatmap
    ? Math.round(data.beatmap.ln_ratio * 100)
    : data?.cache
      ? Math.round(data.cache.ln_percent)
      : 0;
  const resolvedStyle = activeDan?.resolved_style || data?.resolved_style || data?.beatmap?.dominant_style || "";
  const activeMix = activeDan && activeDan.style_mix.length >= 2 ? activeDan.style_mix : (data?.style_mix ?? []);
  const ppEntries = activeMetrics
    ? [
        { label: "95%", val: activeMetrics.rosu_pp_95 },
        { label: "97%", val: activeMetrics.rosu_pp_97 },
        { label: "98%", val: activeMetrics.rosu_pp_98 },
        { label: "99%", val: activeMetrics.rosu_pp_99 },
      ].filter((x) => Number.isFinite(x.val) && x.val > 0)
    : [];

  return (
    <div
      className="modal-backdrop map-details-backdrop"
      onClick={onClose}
      role="dialog"
      aria-modal="true"
      aria-label={title}
    >
      <div className="map-details-modal" onClick={(e) => e.stopPropagation()}>
        {/* Header with cover */}
        <div className="map-details-header">
          {coverUrl && !coverFailed && (
            <img
              src={coverUrl}
              alt=""
              className="map-details-cover"
              onError={() => setCoverFailed(true)}
            />
          )}
          <div className="map-details-header-grad" />

          <div className="map-details-header-top">
            <div className="badge-row">
              <span className="badge" style={{ background: "rgba(15,12,26,0.78)", fontWeight: 700 }}>4K</span>
              <span
                className="badge"
                style={
                  statusLbl === "LOVED"
                    ? { background: "rgba(244,114,182,0.28)", color: "#fbcfe8", borderColor: "rgba(244,114,182,0.5)" }
                    : statusLbl === "RANKED"
                      ? { background: "rgba(56,189,248,0.22)", color: "#bae6fd", borderColor: "rgba(56,189,248,0.45)" }
                      : { background: "rgba(15,12,26,0.75)" }
                }
              >
                {statusLbl}
              </span>
              {data?.beatmap?.in_lazer_library && (
                <span className="badge done">
                  <Check size={11} style={{ display: "inline", marginRight: 3 }} />
                  {lang === "en" ? "In library" : "W bibliotece"}
                </span>
              )}
              {selectedRate !== 100 && (
                <span className="badge rate">{rateMult.toFixed(2)}×</span>
              )}
            </div>
            <button
              type="button"
              className="map-details-close"
              onClick={onClose}
              aria-label={lang === "en" ? "Close" : "Zamknij"}
            >
              <X size={16} />
            </button>
          </div>

          <div className="map-details-header-main">
            <div style={{ minWidth: 0, flex: 1 }}>
              <h2 className="map-details-title" title={title}>{title}</h2>
              <div className="map-details-sub">
                {artist || (lang === "en" ? "Unknown artist" : "Nieznany artysta")}
                {creator ? ` · ${lang === "en" ? "mapped by" : "autor:"} ${creator}` : ""}
                {version ? ` · [${version}]` : ""}
              </div>
              <div className="map-details-sr-row">
                {activeSr !== null && (
                  <span
                    className="map-details-sr-pill"
                    title={
                      isSrFallback
                        ? lang === "en"
                          ? `No SR metrics cached for ${(selectedRate / 100).toFixed(2)}× — showing ${fallbackSrRateLabel} SR`
                          : `Brak zapisanych metryk SR dla ${(selectedRate / 100).toFixed(2)}× — pokazuję SR dla ${fallbackSrRateLabel}`
                        : undefined
                    }
                  >
                    ★ {activeSr.toFixed(2)}
                    {isSrFallback ? ` (${fallbackSrRateLabel})` : ""}
                  </span>
                )}
                {resolvedStyle && (
                  <span className="style-badge" data-style={normStyleKey(resolvedStyle)}>
                    {styleFullLabel(resolvedStyle)}
                  </span>
                )}
                {data?.beatmap?.is_stamina_trap && normStyleKey(resolvedStyle) !== "stamina" && (
                  <span className="badge push">Stamina</span>
                )}
                {data?.beatmap?.has_bpm_gimmick && (
                  <span className="badge" style={{ color: "#fde68a", borderColor: "rgba(251,191,36,0.4)" }}>
                    BPM Gimmick
                  </span>
                )}
              </div>
            </div>
            {overallMsd !== null && (
              <div className="map-details-overall-big" title="Overall MSD">
                <div className="map-details-overall-num">{overallMsd.toFixed(1)}</div>
                <div className="map-details-overall-lbl">MSD</div>
              </div>
            )}
          </div>
        </div>

        {/* Body */}
        <div className="map-details-body">
          {loading ? (
            <div className="map-details-state">
              <Loader2 size={20} style={{ animation: "spin 1s linear infinite" }} />
              <span>{lang === "en" ? "Loading map details..." : "Ładowanie szczegółów mapy..."}</span>
            </div>
          ) : error ? (
            <div className="map-details-state" style={{ color: "#fda4af" }}>{error}</div>
          ) : data && (
            <>
              {/* Sibling 4K diffs switcher (mania-tracker inspired) */}
              {allDiffs.length > 1 && (
                <div className="map-details-diffs-wrap">
                  <div className="map-details-diffs-grid">
                    {visibleDiffs.map((d) => {
                      const active = d.beatmap_id === activeBeatmapId;
                      return (
                        <button
                          key={d.beatmap_id}
                          type="button"
                          className={`map-details-diff-item ${active ? "active" : ""}`}
                          title={`${d.star_rating.toFixed(2)}★ · [${d.version}]${d.in_lazer_library ? (lang === "en" ? " (in library)" : " (w bibliotece)") : ""}`}
                          onClick={() => handleSelectDiff(d.beatmap_id)}
                        >
                          <span className="map-details-diff-sr">
                            {d.star_rating > 0 ? d.star_rating.toFixed(2) : "—"}
                          </span>
                          <span className="map-details-diff-name">{d.version}</span>
                        </button>
                      );
                    })}
                    {!showAllDiffs && hiddenDiffsCount > 0 && (
                      <button
                        type="button"
                        className="map-details-diff-more"
                        onClick={() => setShowAllDiffs(true)}
                      >
                        {lang === "en" ? `+${hiddenDiffsCount} more` : `+${hiddenDiffsCount} więcej`}
                      </button>
                    )}
                    {showAllDiffs && allDiffs.length > DIFF_COLLAPSE_LIMIT && (
                      <button
                        type="button"
                        className="map-details-diff-more"
                        onClick={() => setShowAllDiffs(false)}
                      >
                        {lang === "en" ? "Show fewer" : "Pokaż mniej"}
                      </button>
                    )}
                  </div>
                </div>
              )}

              {/* Stats strip */}
              <div className="map-details-stats-strip">
                {baseBpm > 0 && (
                  <span>
                    <strong>
                      {data.beatmap?.has_bpm_gimmick && effBpmMax > effBpm + 8
                        ? `${Math.round(effBpm)}–${Math.round(effBpmMax)}`
                        : Math.round(effBpm)}
                    </strong>{" "}
                    BPM
                  </span>
                )}
                {effLen > 0 && (
                  <span>
                    <strong>{fmtLength(effLen)}</strong>
                  </span>
                )}
                {data.beatmap && data.beatmap.total_notes > 0 && (
                  <span>
                    <strong>{data.beatmap.total_notes.toLocaleString()}</strong>{" "}
                    {lang === "en" ? "notes" : "nut"}
                  </span>
                )}
                <span>
                  <strong>{lnCount.toLocaleString()}</strong>{" "}
                  Long Notes{lnPct > 0 ? ` (${lnPct}%)` : ""}
                </span>
                {data.cache && data.cache.play_count > 0 && (
                  <span>
                    <strong>{fmtPlays(data.cache.play_count)}</strong>{" "}
                    {lang === "en" ? "plays" : "zagrań"}
                  </span>
                )}
                {data.beatmap && data.beatmap.sv_change_count > 0 && (
                  <span>
                    <strong>{data.beatmap.sv_change_count}</strong> SV
                  </span>
                )}
              </div>

              {/* Rate switcher */}
              {data.available_rates.length > 1 && (
                <div className="map-details-rate-row">
                  <span className="map-details-section-label">RATE</span>
                  <div className="map-details-rate-pills">
                    {data.available_rates.map((r) => {
                      const active = r === selectedRate;
                      const hasDan = data.dan_estimates.some((d) => d.rate_pct === r);
                      return (
                        <button
                          key={r}
                          type="button"
                          className={`map-details-rate-pill ${active ? "active" : ""}`}
                          onClick={() => setSelectedRate(r)}
                          title={hasDan ? "SR + PP + DAN/MSD" : "SR + PP"}
                        >
                          {(r / 100).toFixed(2)}×
                        </button>
                      );
                    })}
                  </div>
                </div>
              )}

              {/* RATING card (mania-tracker inspired) */}
              {(activeDan || ppEntries.length > 0 || rateLoading) && (
                <div className="map-details-section">
                  <div className="map-details-section-label">RATING</div>
                  {rateLoading ? (
                    <div className="map-details-rating-empty">
                      <Loader2 size={14} style={{ animation: "spin 1s linear infinite" }} />
                      <span>
                        {lang === "en"
                          ? `Computing Dan / MSD for ${(selectedRate / 100).toFixed(2)}×...`
                          : `Przeliczam Dan / MSD dla ${(selectedRate / 100).toFixed(2)}×...`}
                      </span>
                    </div>
                  ) : activeDan ? (
                    <div className="map-details-rating-card">
                      <div className="map-details-rating-left">
                        <div className="map-details-dan-box">
                          <div className="map-details-dan-badge">{activeDan.display_name || "—"}</div>
                          <div className="map-details-dan-caption">DAN EST.</div>
                          <div className="map-details-dan-raw">{activeDan.raw_dan.toFixed(2)}</div>
                        </div>
                        {overallMsd !== null && (
                          <div className="map-details-msd-overall">
                            <div className="map-details-msd-overall-val">{overallMsd.toFixed(2)}</div>
                            <div className="map-details-msd-lbl">OVERALL</div>
                          </div>
                        )}
                      </div>

                      {msdSkills.length > 0 ? (
                        <div className="map-details-msd-grid">
                          {msdSkills.map((sk) => (
                            <div key={sk.key} className="map-details-msd-cell" data-style={sk.key}>
                              <div className="map-details-msd-val">{sk.value.toFixed(2)}</div>
                              <div className="map-details-msd-lbl">{sk.label}</div>
                            </div>
                          ))}
                        </div>
                      ) : (
                        <div className="map-details-muted-inline">
                          {lang === "en"
                            ? "No computed MSD for this rate yet — download the map or switch to 1.00×."
                            : "Brak przeliczonego MSD dla tego rate'a — pobierz mapę lub przełącz na 1.00×."}
                        </div>
                      )}
                    </div>
                  ) : (
                    <div className="map-details-rating-empty">
                      <span>
                        {lang === "en"
                          ? "No computed MSD for this rate yet — download the map or switch to 1.00×."
                          : "Brak przeliczonego MSD dla tego rate'a — pobierz mapę lub przełącz na 1.00×."}
                      </span>
                    </div>
                  )}

                  {activeDan && (activeDan.rice_display_name || activeDan.ln_display_name) && (
                    <div className="map-details-sub-dans">
                      {activeDan.rice_display_name && (
                        <span className="badge">
                          Rice: <strong>{activeDan.rice_display_name}</strong>
                          {activeDan.rice_raw_dan ? ` (${activeDan.rice_raw_dan.toFixed(2)})` : ""}
                        </span>
                      )}
                      {activeDan.ln_display_name && (
                        <span className="badge ln">
                          LN: <strong>{activeDan.ln_display_name}</strong>
                          {activeDan.ln_raw_dan ? ` (${activeDan.ln_raw_dan.toFixed(2)})` : ""}
                        </span>
                      )}
                    </div>
                  )}

                  {ppEntries.length > 0 && (
                    <>
                      {statusLbl === "LOVED" && (
                        <div style={{ fontSize: 10.5, color: "#f9a8d4", marginBottom: 4 }}>
                          {lang === "en"
                            ? "Estimated PP (Loved maps give 0 PP)"
                            : "Szac. PP (mapy Loved daj\u0105 0 PP)"}
                        </div>
                      )}
                      <div
                        className="map-details-pp-row"
                        style={statusLbl === "LOVED" ? { opacity: 0.58 } : undefined}
                      >
                        {ppEntries.map((p) => (
                          <div key={p.label} className="map-details-pp-pill">
                            <span className="map-details-pp-acc">{p.label}</span>
                            <span className="map-details-pp-val">{Math.round(p.val)} pp</span>
                          </div>
                        ))}
                      </div>
                    </>
                  )}
                </div>
              )}

              {/* Style mix bar (wide mode) + tags */}
              {(activeMix.length >= 2 || (data.beatmap?.style_tags?.length ?? 0) > 0) && (
                <div className="map-details-section">
                  <div className="map-details-section-label">
                    {lang === "en" ? "STYLE BREAKDOWN" : "ROZKŁAD STYLÓW"}
                    {!activeDan && activeMix.length >= 2 && selectedRate !== 100 && data.dan_estimates.some((d) => d.rate_pct === 100) && (
                      <span style={{ marginLeft: 6, fontWeight: 400, opacity: 0.72, textTransform: "none" }}>
                        {lang === "en" ? "(from 1.00×)" : "(z 1.00×)"}
                      </span>
                    )}
                  </div>
                  {activeMix.length >= 2 && (
                    <StyleMixBar
                      beatmapId={data.beatmap_id}
                      entries={activeMix}
                      wide
                      isStaminaTrap={Boolean(data.beatmap?.is_stamina_trap)}
                    />
                  )}
                  {data.beatmap && data.beatmap.style_tags.length > 0 && (
                    <div className="badge-row" style={{ marginTop: 6 }}>
                      {data.beatmap.style_tags.map((tag) => (
                        <span key={tag} className="style-badge" data-style={normStyleKey(tag)}>
                          {styleFullLabel(tag)}
                        </span>
                      ))}
                    </div>
                  )}
                </div>
              )}

              {/* Larger density chart */}
              {densityBars.length > 0 && (
                <div className="map-details-section">
                  <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
                    <div className="map-details-section-label">
                      {lang === "en" ? "NOTE DENSITY" : "GĘSTOŚĆ NUT"}
                    </div>
                    {data.cache && (
                      <div style={{ fontSize: 11.5, color: "var(--text-muted)" }}>
                        {lang === "en" ? "avg" : "śr."} {(data.cache.avg_nps * rateMult).toFixed(1)} NPS ·{" "}
                        {lang === "en" ? "peak" : "szczyt"} {(data.cache.peak_nps * rateMult).toFixed(1)} NPS
                      </div>
                    )}
                  </div>
                  <div className="map-details-density-chart">
                    {densityBars.map((b, idx) => (
                      <div
                        key={idx}
                        className="map-details-density-bar"
                        title={`${(b.val * rateMult).toFixed(1)} NPS`}
                        style={{
                          height: `${b.pct}%`,
                          background:
                            b.pct >= 75
                              ? "linear-gradient(180deg, #f472b6 0%, #c084fc 100%)"
                              : b.pct >= 45
                                ? "linear-gradient(180deg, rgba(244,114,182,0.68) 0%, rgba(139,92,246,0.72) 100%)"
                                : "linear-gradient(180deg, rgba(167,139,250,0.42) 0%, rgba(99,102,241,0.28) 100%)",
                        }}
                      />
                    ))}
                  </div>
                </div>
              )}

              {/* Player scores */}
              <div className="map-details-section">
                <div className="map-details-section-label">
                  {lang === "en"
                    ? `YOUR SCORES (${data.player_scores.length})`
                    : `TWOJE WYNIKI (${data.player_scores.length})`}
                </div>
                {data.player_scores.length === 0 ? (
                  <div className="map-details-empty-scores">
                    {lang === "en"
                      ? "No recorded plays on this map yet."
                      : "Brak zapisanych wyników na tej mapie."}
                  </div>
                ) : (
                  <div className="map-details-scores-list">
                    {data.player_scores.slice(0, 8).map((sc) => {
                      const mods = parseMods(sc.mods_json);
                      return (
                        <div key={sc.score_id} className={`map-details-score-row ${sc.passed ? "is-pass" : "is-fail"}`}>
                          <div className="map-details-score-left">
                            <span className={`badge ${sc.passed ? "done" : ""}`} style={!sc.passed ? { color: "#fda4af", borderColor: "rgba(251,113,133,0.4)" } : undefined}>
                              {sc.passed ? "PASS" : "FAIL"}
                            </span>
                            <span className="map-details-score-acc">{sc.acc_305.toFixed(2)}%</span>
                            {sc.rate_pct !== 100 && (
                              <span className="badge rate">{(sc.rate_pct / 100).toFixed(2)}×</span>
                            )}
                            {mods.length > 0 && (
                              <span className="badge">{mods.join("")}</span>
                            )}
                          </div>
                          <div className="map-details-score-right">
                            {sc.pp_official !== null && sc.pp_official > 0 && (
                              <span style={{ color: "#f9a8d4", fontWeight: 700 }}>{Math.round(sc.pp_official)} pp</span>
                            )}
                            <span style={{ color: sc.n_miss > 0 ? "#fca5a5" : "#86efac" }}>
                              {sc.n_miss} miss
                            </span>
                            <span style={{ color: "var(--text-dim)" }}>{fmtDate(sc.played_at, lang)}</span>
                          </div>
                        </div>
                      );
                    })}
                  </div>
                )}
              </div>
            </>
          )}
        </div>

        {/* Footer actions */}
        <div className="map-details-footer">
          <button
            type="button"
            className="btn-primary"
            disabled={activeIsOpening}
            onClick={() => onOpenBeatmap(activeBeatmapId, title)}
          >
            {activeIsOpening ? (
              <Loader2 size={15} style={{ animation: "spin 1s linear infinite" }} />
            ) : (
              <ExternalLink size={15} />
            )}
            {lang === "en" ? "Open in osu!" : "Otwórz w osu!"}
          </button>
          {onOpenSimilar && (
            <button
              type="button"
              className="btn-secondary"
              onClick={() => onOpenSimilar(activeBeatmapId)}
            >
              <Sparkles size={14} />
              {lang === "en" ? "Similar" : "Podobne"}
            </button>
          )}
          {onToggleQueue && data && (
            <button
              type="button"
              className="btn-secondary"
              onClick={() => onToggleQueue(data)}
            >
              <Bookmark size={14} fill={activeInQueue ? "currentColor" : "none"} />
              {activeInQueue
                ? (lang === "en" ? "In queue" : "W kolejce")
                : (lang === "en" ? "Bookmark" : "Zakładka")}
            </button>
          )}
          <button
            type="button"
            className="btn-secondary"
            style={{ marginLeft: "auto" }}
            onClick={onClose}
          >
            {lang === "en" ? "Close" : "Zamknij"}
          </button>
        </div>
      </div>
    </div>
  );
};
