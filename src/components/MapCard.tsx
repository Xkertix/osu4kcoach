import React, { useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import {
  Bookmark,
  Check,
  ExternalLink,
  Loader2,
  Pause,
  Play,
  Volume2,
  Sparkles,
} from "lucide-react";
import { MapCardData } from "../types";
import { useAudioPlayer } from "./AudioContext";
import { useI18n } from "../i18n";
import { StyleMixBar } from "./StyleMixBar";
import { shouldIgnoreCardClick } from "../utils/styleMix";

interface MapCardProps {
  card: MapCardData;
  onOpenInOsu: (card: MapCardData) => void;
  onToggleQueue: (card: MapCardData) => void;
  onDismiss?: (card: MapCardData) => void;
  onVoteMusic: (card: MapCardData, vote: 1 | -1) => void;
  showDismiss?: boolean;
  isOpening?: boolean;
  isPassed?: boolean;
  bestAcc?: number;
  onOpenSimilar?: (card: MapCardData) => void;
  onOpenDetails?: (beatmapId: number, ratePct?: number, title?: string) => void;
}

function formatLength(seconds: number): string {
  const s = Math.max(0, Math.round(seconds));
  const m = Math.floor(s / 60);
  const rem = s % 60;
  return `${m}:${rem.toString().padStart(2, "0")}`;
}

export const MapCard: React.FC<MapCardProps> = ({
  card,
  onOpenInOsu,
  onToggleQueue,
  onDismiss,
  onVoteMusic: _onVoteMusic,
  showDismiss = true,
  isOpening = false,
  isPassed = false,
  bestAcc,
  onOpenSimilar,
  onOpenDetails,
}) => {
  const openDetails = () => {
    if (!onOpenDetails) return;
    const ratePct = card.recommended_rate ? Math.round(card.recommended_rate * 100) : 100;
    onOpenDetails(card.beatmap_id, ratePct, card.title);
  };
  const { lang, t } = useI18n();
  const { playingId, progress, volume, setVolume, togglePlay } = useAudioPlayer();
  const isPlaying = playingId === card.beatmapset_id;
  const [coverSrc, setCoverSrc] = useState<string>(card.cover_url);
  const [coverFailed, setCoverFailed] = useState<boolean>(false);
  const [triedProxy, setTriedProxy] = useState<boolean>(false);

  const handleImgError = async () => {
    if (!triedProxy) {
      setTriedProxy(true);
      try {
        const dataUrl = await invoke<string>("fetch_media_data_url", {
          url: card.cover_url,
          fallbackMime: "image/jpeg",
        });
        setCoverSrc(dataUrl);
        return;
      } catch {
        // ignore and show clean gradient fallback
      }
    }
    setCoverFailed(true);
  };

  const sparkBars = useMemo(() => {
    const pts = card.density_profile && card.density_profile.length > 0 ? card.density_profile : [1, 2, 3, 2, 4, 3];
    const maxVal = Math.max(...pts, 1);
    return pts.map((val) => ({
      pct: Math.max(12, Math.round((val / maxVal) * 100)),
      heavy: val >= maxVal * 0.78,
    }));
  }, [card.density_profile]);

  const statusNormalized = (card.status || "").trim().toLowerCase();
  const statusText =
    statusNormalized === "ranked" || statusNormalized === "approved" || statusNormalized === "1" || statusNormalized === "2"
      ? "Ranked"
      : statusNormalized === "loved" || statusNormalized === "4"
        ? "Loved"
        : "Unranked";

  const densityTooltip =
    lang === "en"
      ? `Note density: avg ${card.avg_nps.toFixed(1)} NPS · peak ${card.peak_nps.toFixed(1)} NPS · LN ${Math.round(card.ln_percent)}%`
      : `Gęstość nut: śr. ${card.avg_nps.toFixed(1)} NPS · szczyt ${card.peak_nps.toFixed(1)} NPS · LN ${Math.round(card.ln_percent)}%`;

  return (
    <div
      className={`map-card ${card.warmup_done || isPassed ? "done" : ""} ${onOpenDetails ? "is-clickable" : ""}`}
      onClick={onOpenDetails ? (e) => { if (shouldIgnoreCardClick(e)) return; openDetails(); } : undefined}
    >
      <div className="card-bg">
        {!coverFailed && (
          <img src={coverSrc} alt="" loading="lazy" onError={handleImgError} />
        )}
        <div className="card-bg-gradient" />
      </div>

      <div className="card-content">
        <div className="card-top-badges">
          <div className="badge-row">
            {card.warmup_stage && (
              <span className="badge">
                {t("stageBadge")} {card.warmup_stage}
              </span>
            )}
            <span className="badge">{statusText}</span>
            {card.recommendation_tag === "PUSH" && (
              <span className="badge push">PUSH</span>
            )}
            {card.recommendation_tag === "PP" && (
              <span className="badge pp">PP</span>
            )}
            {card.is_new && !isPassed && !card.warmup_done && (
              <span className="badge new">{t("newBadge")}</span>
            )}
            {!card.is_new && !isPassed && !card.warmup_done && !card.warmup_stage && (
              <span
                className="badge done"
                title={lang === "en" ? "Already in your osu!lazer library" : "Mapa jest ju\u017c w bibliotece osu!lazer"}
              >
                <Check size={11} style={{ display: "inline", marginRight: 3 }} />
                {lang === "en" ? "Downloaded" : "Pobrana"}
              </span>
            )}
            {card.ln_percent >= 15 && (
              <span className="badge ln">LN {Math.round(card.ln_percent)}%</span>
            )}
            {card.recommended_rate && (
              <span className="badge rate">Rate {card.recommended_rate.toFixed(2)}x</span>
            )}
            {card.warmup_done ? (
              <span className="badge done">
                <Check size={11} style={{ display: "inline", marginRight: 3 }} />
                {t("stageDoneBadge")}
              </span>
            ) : isPassed ? (
              <span className="badge done">
                <Check size={11} style={{ display: "inline", marginRight: 3 }} />
                {lang === "en" ? "Cleared" : "Uko\u0144czone"}{bestAcc !== undefined ? ` (${bestAcc.toFixed(1)}%)` : ""}
              </span>
            ) : null}
            {(card.peer_count ?? 0) >= 2 && (
              <span className="badge peers" title={lang === "en" ? `Played by ${card.peer_count} similar-skill players in Peer Meta` : `Grane przez ${card.peer_count} graczy o podobnym poziomie w Peer Meta`}>
                🔥 {card.peer_count} {t("peerBadgePlural")}
              </span>
            )}
          </div>
          <div style={{ display: "flex", alignItems: "center", gap: 6, flexShrink: 0 }}>
            {card.genre_name && card.genre_name !== "Unspecified" && (
              <span style={{ fontSize: 11.5, color: "var(--text-dim)" }}>
                {card.genre_name}
              </span>
            )}
            {showDismiss && onDismiss && (
              <button
                type="button"
                className="card-dismiss-btn"
                onClick={(e) => { e.stopPropagation(); onDismiss(card); }}
                title={t("hideMapBtn")}
                aria-label={t("hideMapBtn")}
              >
                ✕
              </button>
            )}
          </div>
        </div>

        <div>
          <div className="card-title" title={card.title}>
            {card.title}
          </div>
          <div className="card-subtitle" title={`${card.artist} — [${card.version}]`}>
            {card.artist} · [{card.version}]
          </div>
        </div>

        <div className="card-stats-line">
          <span>★ {card.effective_sr.toFixed(2)}</span>
          <span className="stat-dot">•</span>
          <span>{Math.round(card.bpm)} BPM</span>
          <span className="stat-dot">•</span>
          <span>{formatLength(card.hit_length || card.total_length)}</span>
          <span className="stat-dot">•</span>
          <span
            className="style-badge"
            data-style={
              card.style_label.toLowerCase() === "jumpstream"
                ? "js"
                : card.style_label.toLowerCase() === "handstream"
                  ? "hs"
                  : card.style_label.toLowerCase() === "chordjack"
                    ? "cj"
                    : card.style_label.toLowerCase()
            }
          >
            {card.style_label}
          </span>
        </div>

        <StyleMixBar
          beatmapId={card.beatmap_id}
          fallbackStyle={card.style_label}
        />

        <div className="sparkline-wrap" title={densityTooltip}>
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

        <div className="card-audio-row">
          <button
            type="button"
            className={`audio-play-btn ${isPlaying ? "playing" : ""}`}
            onClick={(e) => { e.stopPropagation(); togglePlay(card.beatmapset_id, card.preview_url); }}
            title={isPlaying ? t("stopAudioPreviewTitle") : t("playAudioPreviewTitle")}
          >
            {isPlaying ? <Pause size={14} /> : <Play size={14} />}
          </button>
          <div className="audio-progress-track">
            <div
              className="audio-progress-fill"
              style={{ width: isPlaying ? `${Math.round(progress * 100)}%` : "0%" }}
            />
          </div>
          <Volume2 size={14} style={{ color: "var(--text-dim)", flexShrink: 0 }} />
          <input
            type="range"
            min={0}
            max={1}
            step={0.05}
            value={volume}
            onChange={(e) => setVolume(Number(e.target.value))}
            style={{ width: 58 }}
            title={t("previewVolumeTitle")}
          />
        </div>

        <div className="card-music-row">
          <div className="vote-group">
            {null}
          </div>
        </div>

        <div className="card-actions">
          <button
            type="button"
            className="btn-primary"
            disabled={isOpening}
            onClick={(e) => { e.stopPropagation(); onOpenInOsu(card); }}
          >
            {isOpening ? (
              <Loader2 size={15} style={{ animation: "spin 1s linear infinite" }} />
            ) : (
              <ExternalLink size={15} />
            )}
            {isOpening ? t("downloadingBtn") : (lang === "en" ? "Open in osu!" : "Otw\u00f3rz w osu!")}
          </button>

          {onOpenSimilar && (
            <button
              type="button"
              className="icon-btn"
              onClick={(e) => { e.stopPropagation(); onOpenSimilar(card); }}
              title={lang === "en" ? "Similar maps" : "Podobne mapy"}
            >
              <Sparkles size={15} />
            </button>
          )}
          <button
            type="button"
            className={`icon-btn ${card.in_queue ? "active" : ""}`}
            onClick={(e) => { e.stopPropagation(); onToggleQueue(card); }}
            title={card.in_queue ? t("removeFromQueueTitle") : t("addToQueueTitle")}
          >
            <Bookmark size={16} />
          </button>
        </div>
      </div>
    </div>
  );
};
