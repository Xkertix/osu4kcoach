import React, { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { StyleMixEntry, normStyleKey, styleFullLabel, styleShortLabel } from "../utils/styleMix";

// Shared module-level cache & microtask batcher so rendering 20 cards sends 1 IPC call.
const mixCache = new Map<number, StyleMixEntry[]>();
const pendingIds = new Set<number>();
const listeners = new Map<number, Set<() => void>>();
let flushScheduled = false;

function notifyId(id: number) {
  const subs = listeners.get(id);
  if (!subs) return;
  for (const cb of subs) cb();
}

function scheduleFlush() {
  if (flushScheduled) return;
  flushScheduled = true;
  window.setTimeout(() => {
    flushScheduled = false;
    if (pendingIds.size === 0) return;
    const batch = Array.from(pendingIds);
    pendingIds.clear();
    void invoke<Record<string, StyleMixEntry[]>>("get_style_mix_batch", {
      beatmapIds: batch,
    })
      .then((res) => {
        for (const id of batch) {
          const val = res?.[String(id)] ?? [];
          mixCache.set(id, val);
          notifyId(id);
        }
      })
      .catch(() => {
        for (const id of batch) {
          mixCache.set(id, []);
          notifyId(id);
        }
      });
  }, 16);
}

function useStyleMix(beatmapId: number, provided?: StyleMixEntry[]): StyleMixEntry[] {
  const [tick, setTick] = useState(0);

  useEffect(() => {
    if (provided !== undefined || !beatmapId) return;
    if (mixCache.has(beatmapId)) return;
    let subs = listeners.get(beatmapId);
    if (!subs) {
      subs = new Set();
      listeners.set(beatmapId, subs);
    }
    const cb = () => setTick((n) => n + 1);
    subs.add(cb);
    pendingIds.add(beatmapId);
    scheduleFlush();
    return () => {
      subs?.delete(cb);
      if (subs && subs.size === 0) listeners.delete(beatmapId);
    };
  }, [beatmapId, provided]);

  if (provided !== undefined) return provided;
  void tick;
  return mixCache.get(beatmapId) ?? [];
}

interface StyleMixBarProps {
  beatmapId: number;
  fallbackStyle?: string;
  isStaminaTrap?: boolean;
  entries?: StyleMixEntry[];
  wide?: boolean;
  showFallbackBadge?: boolean;
  className?: string;
}

export const StyleMixBar: React.FC<StyleMixBarProps> = ({
  beatmapId,
  fallbackStyle,
  isStaminaTrap = false,
  entries,
  wide = false,
  showFallbackBadge = false,
  className = "",
}) => {
  const fetched = useStyleMix(beatmapId, entries);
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
        {isStaminaTrap && !displayItems.some((e) => normStyleKey(e.key) === "stamina") && (
          <>
            <span className="style-mix-sep">·</span>
            <span className="style-mix-item" data-style="stamina">
              <span className="style-mix-name">{wide ? "Stamina" : "Stam"}</span>
            </span>
          </>
        )}
      </div>
    </div>
  );
};
