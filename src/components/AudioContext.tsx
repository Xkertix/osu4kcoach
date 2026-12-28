import React, { createContext, useContext, useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Pause, Play } from "lucide-react";
import { useI18n } from "../i18n";

interface AudioCtxValue {
  playingId: number | null;
  progress: number;
  volume: number;
  setVolume: (v: number) => void;
  togglePlay: (beatmapsetId: number, previewUrl: string) => void;
  stopAll: () => void;
}

const AudioPlayerContext = createContext<AudioCtxValue | null>(null);

export const AudioProvider: React.FC<{ children: React.ReactNode }> = ({ children }) => {
  const audioRef = useRef<HTMLAudioElement | null>(null);
  const reqSeqRef = useRef<number>(0);
  const [playingId, setPlayingId] = useState<number | null>(null);
  const [progress, setProgress] = useState<number>(0);
  const [volume, setVolumeState] = useState<number>(() => {
    const saved = localStorage.getItem("omc_volume");
    return saved ? Number(saved) : 0.45;
  });

  useEffect(() => {
    const audio = new Audio();
    audio.volume = volume;
    audioRef.current = audio;

    const onTime = () => {
      if (audio.duration && isFinite(audio.duration)) {
        setProgress(Math.min(1, audio.currentTime / audio.duration));
      }
    };
    const onEnded = () => {
      setPlayingId(null);
      setProgress(0);
    };
    audio.addEventListener("timeupdate", onTime);
    audio.addEventListener("ended", onEnded);

    return () => {
      audio.pause();
      audio.removeEventListener("timeupdate", onTime);
      audio.removeEventListener("ended", onEnded);
    };
  }, []);

  const setVolume = (v: number) => {
    const clamped = Math.max(0, Math.min(1, v));
    setVolumeState(clamped);
    localStorage.setItem("omc_volume", String(clamped));
    if (audioRef.current) {
      audioRef.current.volume = clamped;
    }
  };

  const stopAll = () => {
    reqSeqRef.current += 1;
    if (audioRef.current) {
      audioRef.current.pause();
      audioRef.current.currentTime = 0;
    }
    setPlayingId(null);
    setProgress(0);
  };

  const togglePlay = async (beatmapsetId: number, previewUrl: string) => {
    const audio = audioRef.current;
    if (!audio || !previewUrl) return;

    if (playingId === beatmapsetId) {
      stopAll();
      return;
    }

    const reqId = ++reqSeqRef.current;
    audio.pause();
    audio.currentTime = 0;
    setProgress(0);
    setPlayingId(beatmapsetId);
    audio.src = previewUrl;

    try {
      await audio.play();
    } catch {
      if (reqSeqRef.current !== reqId) return;
      try {
        const dataUrl = await invoke<string>("fetch_media_data_url", {
          url: previewUrl,
          fallbackMime: "audio/ogg",
        });
        if (reqSeqRef.current !== reqId) return;
        audio.src = dataUrl;
        await audio.play();
      } catch {
        if (reqSeqRef.current === reqId) {
          setPlayingId(null);
          setProgress(0);
        }
      }
    }
  };

  return (
    <AudioPlayerContext.Provider
      value={{ playingId, progress, volume, setVolume, togglePlay, stopAll }}
    >
      {children}
    </AudioPlayerContext.Provider>
  );
};

export function useAudioPlayer(): AudioCtxValue {
  const ctx = useContext(AudioPlayerContext);
  if (!ctx) throw new Error("useAudioPlayer must be inside AudioProvider");
  return ctx;
}

export const MiniAudioPreview: React.FC<{
  beatmapsetId: number;
  compact?: boolean;
}> = ({ beatmapsetId, compact = false }) => {
  const { playingId, progress, volume, setVolume, togglePlay } = useAudioPlayer();
  const { t } = useI18n();
  if (!beatmapsetId || beatmapsetId <= 0) return null;
  const isPlaying = playingId === beatmapsetId;
  const previewUrl = `https://b.ppy.sh/preview/${beatmapsetId}.mp3`;

  if (compact) {
    return (
      <button
        type="button"
        className={`audio-play-btn ${isPlaying ? "playing" : ""}`}
        onClick={(e) => {
          e.stopPropagation();
          togglePlay(beatmapsetId, previewUrl);
        }}
        title={isPlaying ? t("stopAudioPreviewTitle") : t("playAudioPreviewTitle")}
        style={{ flexShrink: 0 }}
      >
        {isPlaying ? <Pause size={13} /> : <Play size={13} />}
      </button>
    );
  }

  return (
    <div className="card-audio-row" onClick={(e) => e.stopPropagation()}>
      <button
        type="button"
        className={`audio-play-btn ${isPlaying ? "playing" : ""}`}
        onClick={(e) => {
          e.stopPropagation();
          togglePlay(beatmapsetId, previewUrl);
        }}
        title={isPlaying ? t("stopAudioPreviewTitle") : t("playAudioPreviewTitle")}
      >
        {isPlaying ? <Pause size={13} /> : <Play size={13} />}
      </button>
      <div className="audio-progress-track">
        <div
          className="audio-progress-fill"
          style={{ width: isPlaying ? `${Math.round(progress * 100)}%` : "0%" }}
        />
      </div>
      <input
        type="range"
        min={0}
        max={1}
        step={0.05}
        value={volume}
        onChange={(e) => setVolume(Number(e.target.value))}
        style={{ width: 52 }}
        title={t("previewVolumeTitle")}
      />
    </div>
  );
};