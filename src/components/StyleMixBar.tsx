import React, { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { StyleMixEntry, normStyleKey, styleFullLabel, styleShortLabel } from "../utils/styleMix";

// Shared module-level cache & microtask batcher so rendering 20 cards sends 1 IPC call.
const mixCache = new Map<string, StyleMixEntry[]>();
const pendingKeys = new Map<string, { beatmapId: number; ratePct: number }>();
const listeners = new Map<string, Set<() => void>>();
let flushScheduled = false;

function notifyKey(key: string) {
  const subs = listeners.get(key);
  if (!subs) return;
  for (const cb of subs) cb();
}

function scheduleFlush() {
  if (flushScheduled) return;
  flushScheduled = true;
  window.setTimeout(() => {
    flushScheduled = false;
    if (pendingKeys.size === 0) return;
    const entries = Array.from(pendingKeys.entries());
    pendingKeys.clear();
    const beatmapIds = entries.map(([, v]) => v.beatmapId);
    const ratePcts = entries.map(([, v]) => v.ratePct);
    void invoke<Record<string, StyleMixEntry[]>>("get_style_mix_batch", {
      beatmapIds,
      ratePcts,
    })
      .then((res) => {
        for (const [key] of entries) {
          const val = res?.[key] ?? [];
          mixCache.set(key, val);
          notifyKey(key);
        }
      })
      .catch(() => {
        for (const [key] of entries) {
          mixCache.set(key, []);
          notifyKey(key);
        }
      });
  }, 16);
}

function useStyleMix(
  beatmapId: number,
  ratePct: number,
  provided?: StyleMixEntry[]
): StyleMixEntry[] {
  const cacheKey = `${beatmapId}@${ratePct}`;
  const [tick, setTick] = useState(0);

  useEffect(() => {
    if (provided !== undefined || !beatmapId) return;
    if (mixCache.has(cacheKey)) return;
    let subs = listeners.get(cacheKey);
    if (!subs) {
      subs = new Set();
      listeners.set(cacheKey, subs);
    }
    const cb = () => setTick((n) => n + 1);
    subs.add(cb);
    pendingKeys.set(cacheKey, { beatmapId, ratePct });
    scheduleFlush();
    return () => {
      subs?.delete(cb);
      if (subs && subs.size === 0) listeners.delete(cacheKey);
    };
  }, [beatmapId, ratePct, cacheKey, provided]);

  if (provided !== undefined) return provided;
  void tick;
  return mixCache.get(cacheKey) ?? [];
}

interface StyleMixBarProps {
  beatmapId: number;
  ratePct?: number;
  fallbackStyle?: string;
  isStaminaTrap?: boolean;
  entries?: StyleMixEntry[];
  wide?: boolean;
  showFallbackBadge?: boolean;
  className?: string;
}

export const StyleMixBar: React.FC<StyleMixBarProps> = ({
  beatmapId,
  ratePct = 100,
  fallbackStyle,
  isStaminaTrap = false,
  entries,
  wide = false,
  showFallbackBadge = false,
  className = "",
}) => {
  const fetched = useStyleMix(beatmapId, ratePct, entries);
  const valid = fetched.filter((e) => Number.isFinite(e.pct) && e.pct > 0);

  if (valid.length < 2) {
    if (!showFallbackBadge || !fallbackStyle) return null;
    const fk = normStyleKey(fallbackStyle);
    return (
      <div className={`style-mix-fallback ${className}`}>
        <span className="style-badge" data-style={fk}>
          {fallbackStyle.toUpperCase()}
        </span>
        {isStaminaTrap && fk !== "stamina" && (
          <span className="badge push" style={{ fontSize: 10, padding: "1px 6px" }}>Stamina</span>
        )}
      </div>
    );
  }

  const displayItems = valid.slice(0, wide ? 4 : 3);
  const barSum = displayItems.reduce((acc, e) => acc + e.pct, 0) || 100;

  return (
    <div
      className={`style-mix-wrap ${wide ? "is-wide" : ""} ${className}`}
      title={valid.map((e) => `${styleFullLabel(e.key)} ${Math.round(e.pct)}%`).join(" · ")}
    >
      <div className="style-mix-bar">
        {displayItems.map((seg) => {
          const sk = normStyleKey(seg.key);
          return (
            <div
              key={sk}
              className="style-mix-seg"
              data-style={sk}
              title={`${styleFullLabel(sk)} ${Math.round(seg.pct)}%`}
              style={{ width: `${(seg.pct / barSum) * 100}%` }}
            />
          );
        })}
      </div>
      <div className="style-mix-legend">
        {displayItems.map((seg, idx) => {
          const sk = normStyleKey(seg.key);
          const lbl = wide ? styleFullLabel(sk) : styleShortLabel(sk);
          return (
            <React.Fragment key={sk}>
              {idx > 0 && <span className="style-mix-sep">·</span>}
              <span className="style-mix-item" data-style={sk}>
                <span className="style-mix-name">{lbl}</span>{" "}
                <span className="style-mix-pct">{Math.round(seg.pct)}%</span>
              </span>
            </React.Fragment>
          );
        })}
      </div>
    </div>
  );
};
