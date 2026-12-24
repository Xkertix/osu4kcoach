import React, { useMemo, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Download, ExternalLink, EyeOff, FolderSearch, Loader2, RefreshCw, RotateCcw, Search, Trash2, X } from "lucide-react";
import { PublicAppConfig } from "../types";
import { useI18n } from "../i18n";

interface HiddenMapItem {
  beatmap_id: number;
  beatmapset_id: number;
  title: string;
  artist: string;
  version: string;
  star_rating: number;
  bpm: number;
  style_label: string;
  reason: string;
  created_at: number;
}

interface SettingsModalProps {
  config: PublicAppConfig;
  dismissedCount: number;
  onDismissedCountChange?: (count: number) => void;
  onClose: () => void;
  onSaveConfig: (
    username: string,
    clientId: string,
    clientSecret: string,
    lazerPath: string
  ) => Promise<void>;
  onRefreshProfile: () => Promise<void>;
  onSyncLazerLibrary: () => Promise<void>;
  onToggleAutoScanLazer: (enabled: boolean) => Promise<void>;
  onSyncMissingTop100: () => Promise<void>;
  onExportSeedPack: () => Promise<void>;
  onClearDismissedBeatmaps: () => Promise<void>;
}

export const SettingsModal: React.FC<SettingsModalProps> = ({
  config,
  dismissedCount,
  onDismissedCountChange,
  onClose,
  onSaveConfig,
  onRefreshProfile,
  onSyncLazerLibrary,
  onToggleAutoScanLazer,
  onSyncMissingTop100,
  onExportSeedPack,
  onClearDismissedBeatmaps,
}) => {
  const { lang, setLang, t } = useI18n();
  const [username, setUsername] = useState(config.username);
  const [clientId, setClientId] = useState(config.client_id);
  const [clientSecret, setClientSecret] = useState("");
  const [lazerPath, setLazerPath] = useState(config.lazer_path ?? "");
  const [busy, setBusy] = useState(false);
  const [oauthBusy, setOauthBusy] = useState(false);
  const [oauthError, setOauthError] = useState<string | null>(null);

  const [hiddenOpen, setHiddenOpen] = useState(false);
  const [hiddenLoading, setHiddenLoading] = useState(false);
  const [hiddenError, setHiddenError] = useState<string | null>(null);
  const [hiddenItems, setHiddenItems] = useState<HiddenMapItem[]>([]);
  const [hiddenQuery, setHiddenQuery] = useState("");
  const [manualOnly, setManualOnly] = useState(false);
  const [restoringId, setRestoringId] = useState<number | null>(null);

  const reasonLabel = (r: string) => {
    if (r === "manual_skip") return lang === "en" ? "Hidden manually" : "R\u0119cznie ukryta";
    if (r === "manual_played") return lang === "en" ? "Marked played" : "Oznaczona jako zagrana";
    if (r === "played_top") return lang === "en" ? "Played (Top 100)" : "Zagrana (Top 100)";
    if (r === "played_recent") return lang === "en" ? "Played (recent)" : "Zagrana (ostatnie)";
    if (r === "played_api" || r === "api_played") return lang === "en" ? "Played (osu!)" : "Zagrana (osu!)";
    if (r === "lazer") return lang === "en" ? "In osu! library" : "W bibliotece osu!";
    return r;
  };

  const openHiddenManager = async () => {
    setHiddenOpen(true);
    setHiddenLoading(true);
    setHiddenError(null);
    setHiddenQuery("");
    try {
      const list = await invoke<HiddenMapItem[]>("list_hidden_maps");
      setHiddenItems(list);
      setManualOnly(list.some((x) => x.reason === "manual_skip" || x.reason === "manual_played"));
      onDismissedCountChange?.(list.length);
    } catch (e) {
      setHiddenError(typeof e === "string" ? e : String(e));
    } finally {
      setHiddenLoading(false);
    }
  };

  const handleRestoreOne = async (beatmapId: number) => {
    setRestoringId(beatmapId);
    try {
      const newCnt = await invoke<number>("restore_dismissed_beatmap", { beatmapId });
      setHiddenItems((prev) => prev.filter((x) => x.beatmap_id !== beatmapId));
      onDismissedCountChange?.(newCnt);
    } catch (e) {
      setHiddenError(typeof e === "string" ? e : String(e));
    } finally {
      setRestoringId(null);
    }
  };

  const filteredHidden = useMemo(() => {
    const q = hiddenQuery.trim().toLowerCase();
    return hiddenItems.filter((item) => {
      if (manualOnly && item.reason !== "manual_skip" && item.reason !== "manual_played") return false;
      if (!q) return true;
      const hay = `${item.title} ${item.artist} ${item.version} ${item.style_label} ${item.reason} ${reasonLabel(item.reason)} ${item.beatmap_id}`.toLowerCase();
      return hay.includes(q);
    });
  }, [hiddenItems, hiddenQuery, manualOnly, lang]);

  const handleSave = async (e: React.FormEvent) => {
    e.preventDefault();
    setBusy(true);
    try {
      await onSaveConfig(username, clientId, clientSecret, lazerPath);
      onClose();
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="modal-backdrop" onClick={onClose}>
      <form
        className="modal-card"
        onClick={(e) => e.stopPropagation()}
        onSubmit={handleSave}
      >
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
          <h2 style={{ fontSize: 17, fontWeight: 700 }}>{t("settingsHeading")}</h2>
          <button type="button" className="icon-btn" onClick={onClose}>
            <X size={16} />
          </button>
        </div>

        <div className="form-field">
          <label>{t("languageLabel")}</label>
          <div className="pill-group" role="group" aria-label={t("languageLabel")}>
            <button
              type="button"
              className={`pill-btn ${lang === "pl" ? "active" : ""}`}
              style={{ flex: 1 }}
              onClick={() => setLang("pl")}
            >
              {t("langNamePl")}
            </button>
            <button
              type="button"
              className={`pill-btn ${lang === "en" ? "active" : ""}`}
              style={{ flex: 1 }}
              onClick={() => setLang("en")}
            >
              {t("langNameEn")}
            </button>
          </div>
        </div>

        <div style={{ display: "flex", flexDirection: "column", gap: 6, marginBottom: 4 }}>
          <button
            type="button"
            className="btn-primary"
            disabled={oauthBusy || busy}
            style={{ width: "100%", justifyContent: "center" }}
            onClick={async () => {
              setOauthError(null);
              setOauthBusy(true);
              try {
                await invoke("connect_with_osu_browser");
                window.location.reload();
              } catch (err) {
                setOauthError(typeof err === "string" ? err : String(err));
                setOauthBusy(false);
              }
            }}
          >
            {oauthBusy ? (
              <>
                <Loader2 size={15} style={{ animation: "spin 1s linear infinite" }} />
                {lang === "en" ? "Waiting for browser..." : "Czekam na przegl\u0105dark\u0119..."}
              </>
            ) : (
              <>
                <ExternalLink size={15} />
                {lang === "en" ? "Connect with osu! (browser, 1 click)" : "Po\u0142\u0105cz z osu! (przegl\u0105darka, 1 klik)"}
              </>
            )}
          </button>
          {oauthError && <div style={{ fontSize: 12, color: "#fca5a5" }}>{oauthError}</div>}
          <div style={{ fontSize: 11, color: "var(--text-dim)" }}>
            {lang === "en" ? "Or keep your manual API keys below:" : "Albo zostaw poni\u017cej w\u0142asne klucze API:"}
          </div>
        </div>

        <div className="form-field">
          <label>{t("osuUsernameLabel")}</label>
          <input
            type="text"
            value={username}
            onChange={(e) => setUsername(e.target.value)}
            required
          />
        </div>

        <div className="form-field">
          <label>{t("clientIdLabel")}</label>
          <input
            type="text"
            value={clientId}
            onChange={(e) => setClientId(e.target.value)}
            required
          />
        </div>

        <div className="form-field">
          <label>
            {t("clientSecretLabel")} {config.has_client_secret ? t("clientSecretSavedNote") : ""}
          </label>
          <input
            type="password"
            value={clientSecret}
            placeholder={
              config.has_client_secret
                ? t("clientSecretKeepPlaceholder")
                : t("clientSecretPlaceholder")
            }
            onChange={(e) => setClientSecret(e.target.value)}
            required={!config.has_client_secret}
          />
        </div>

        <div className="form-field">
          <label>{t("lazerDirLabel")}</label>
          <input
            type="text"
            value={lazerPath}
            placeholder={config.resolved_lazer_path ?? "%APPDATA%\\osu"}
            onChange={(e) => setLazerPath(e.target.value)}
          />
          <label
            style={{
              display: "flex",
              alignItems: "center",
              gap: 8,
              marginTop: 6,
              fontSize: 12,
              fontWeight: 500,
              cursor: "pointer",
            }}
          >
            <input
              type="checkbox"
              checked={config.auto_scan_lazer ?? true}
              onChange={(e) => void onToggleAutoScanLazer(e.target.checked)}
              style={{ width: 15, height: 15, margin: 0, cursor: "pointer" }}
            />
            <span>{t("autoScanLazerLabel")}</span>
          </label>
        </div>

        <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
          <button
            type="button"
            className="btn-secondary"
            style={{ flex: 1 }}
            disabled={busy}
            onClick={async () => {
              setBusy(true);
              try {
                await onSyncLazerLibrary();
              } finally {
                setBusy(false);
              }
            }}
          >
            <FolderSearch size={14} />
            {t("scanOsuLazerBtn")}
          </button>
          <button
            type="button"
            className="btn-secondary"
            style={{ flex: 1 }}
            disabled={busy}
            onClick={async () => {
              setBusy(true);
              try {
                await onSyncMissingTop100();
              } finally {
                setBusy(false);
              }
            }}
          >
            <Download size={14} />
            {t("downloadMissingTop100Btn")}
          </button>
        </div>

        <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
          <button
            type="button"
            className="btn-secondary"
            style={{ flex: 1 }}
            disabled={busy}
            onClick={async () => {
              setBusy(true);
              try {
                await onRefreshProfile();
              } finally {
                setBusy(false);
              }
            }}
          >
            <RefreshCw size={14} />
            {t("refreshProfileBtn")}
          </button>
          <button
            type="button"
            className="btn-secondary"
            style={{ flex: 1 }}
            disabled={busy}
            onClick={() => void openHiddenManager()}
          >
            <EyeOff size={14} />
            {lang === "en" ? "Hidden maps" : "Ukryte mapy"} ({dismissedCount})
          </button>
        </div>

        {import.meta.env.DEV ? (
          <button
            type="button"
            className="btn-secondary"
            disabled={busy}
            onClick={async () => {
              setBusy(true);
              try {
                await onExportSeedPack();
              } finally {
                setBusy(false);
              }
            }}
          >
            <Download size={14} />
            {busy ? t("exportingSeedPackBtn") : t("exportSeedPackBtn")}
          </button>
        ) : null}

        <button type="submit" className="btn-primary" disabled={busy}>
          {busy ? <Loader2 size={15} style={{ animation: "spin 1s linear infinite" }} /> : null}
          {t("saveAndConnectBtn")}
        </button>
      </form>

      {hiddenOpen && (
        <div
          style={{
            position: "fixed",
            inset: 0,
            zIndex: 9999,
            background: "rgba(0,0,0,0.72)",
            display: "flex",
            alignItems: "center",
            justifyContent: "center",
            padding: 16,
          }}
          onClick={(e) => {
            e.stopPropagation();
            setHiddenOpen(false);
          }}
        >
          <div
            className="warmup-bar"
            style={{
              display: "flex",
              flexDirection: "column",
              flexWrap: "nowrap",
              alignItems: "stretch",
              gap: 12,
              width: "min(760px, 100%)",
              maxHeight: "82vh",
              overflow: "hidden",
              padding: 18,
              background: "#171422",
            }}
            onClick={(e) => e.stopPropagation()}
          >
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 12, flexShrink: 0, width: "100%" }}>
              <div style={{ display: "flex", alignItems: "center", gap: 8, minWidth: 0 }}>
                <EyeOff size={16} color="#f472b6" style={{ flexShrink: 0 }} />
                <strong style={{ fontSize: 15 }}>
                  {lang === "en" ? `Hidden maps (${hiddenItems.length})` : `Ukryte mapy (${hiddenItems.length})`}
                </strong>
              </div>
              <button
                type="button"
                className="btn-secondary"
                style={{ flexShrink: 0, padding: "6px 8px" }}
                onClick={() => setHiddenOpen(false)}
              >
                <X size={15} />
              </button>
            </div>

            <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap", flexShrink: 0 }}>
              <div style={{ display: "flex", alignItems: "center", gap: 8, flex: "1 1 260px", padding: "6px 10px", borderRadius: 10, background: "rgba(255,255,255,0.04)", border: "1px solid rgba(255,255,255,0.09)" }}>
                <Search size={14} color="var(--text-muted)" style={{ flexShrink: 0 }} />
                <input
                  type="text"
                  value={hiddenQuery}
                  onChange={(e) => setHiddenQuery(e.target.value)}
                  onKeyDown={(e) => {
                    if (e.key === "Enter") e.preventDefault();
                  }}
                  placeholder={lang === "en" ? "Search title, artist, diff, style, reason or ID..." : "Szukaj: tytu\u0142, artysta, poziom, styl, pow\u00f3d lub ID..."}
                  style={{ flex: 1, minWidth: 0, background: "transparent", border: "none", outline: "none", color: "var(--text)", fontSize: 13 }}
                  autoFocus
                />
                {hiddenQuery && (
                  <button type="button" className="btn-secondary" style={{ padding: "2px 6px", flexShrink: 0 }} onClick={() => setHiddenQuery("")}>
                    <X size={12} />
                  </button>
                )}
              </div>
              <label className="checkbox-row" style={{ paddingTop: 0, flexShrink: 0, fontSize: 12.5 }}>
                <input
                  type="checkbox"
                  className="dark-checkbox"
                  checked={manualOnly}
                  onChange={(e) => setManualOnly(e.target.checked)}
                />
                <span>{lang === "en" ? "Manually hidden only" : "Tylko r\u0119cznie ukryte"}</span>
              </label>
            </div>

            {hiddenError && <div style={{ color: "#fca5a5", fontSize: 12.5, flexShrink: 0 }}>{hiddenError}</div>}

            {hiddenLoading ? (
              <div style={{ padding: 28, textAlign: "center", flexShrink: 0 }}>
                <Loader2 size={18} style={{ animation: "spin 1s linear infinite" }} />
                <div style={{ fontSize: 12, color: "var(--text-muted)", marginTop: 6 }}>
                  {lang === "en" ? "Loading hidden maps..." : "\u0141aduj\u0119 ukryte mapy..."}
                </div>
              </div>
            ) : filteredHidden.length === 0 ? (
              <div style={{ padding: 24, textAlign: "center", color: "var(--text-muted)", fontSize: 13, flexShrink: 0 }}>
                {hiddenItems.length === 0
                  ? (lang === "en" ? "No hidden maps right now." : "Brak ukrytych map.")
                  : (lang === "en" ? "No maps match your search." : "Brak map pasuj\u0105cych do wyszukiwania.")}
              </div>
            ) : (
              <div style={{ display: "flex", flexDirection: "column", flexWrap: "nowrap", gap: 8, overflowY: "auto", overflowX: "hidden", flex: "0 1 auto", minHeight: 0, paddingRight: 4 }}>
                {filteredHidden.map((m) => (
                  <div
                    key={m.beatmap_id}
                    style={{
                      display: "flex",
                      justifyContent: "space-between",
                      alignItems: "center",
                      gap: 10,
                      flexWrap: "wrap",
                      flexShrink: 0,
                      padding: "9px 12px",
                      borderRadius: 10,
                      background: "rgba(255,255,255,0.035)",
                      border: "1px solid rgba(255,255,255,0.07)",
                    }}
                  >
                    <div style={{ flex: 1, minWidth: 200 }}>
                      <div style={{ fontWeight: 600, fontSize: 13, overflowWrap: "anywhere" }}>{m.title}</div>
                      <div style={{ fontSize: 11.5, color: "var(--text-muted)", overflowWrap: "anywhere" }}>
                        {[
                          m.artist,
                          m.version ? `[${m.version}]` : "",
                          m.star_rating > 0 ? `\u2605${m.star_rating.toFixed(2)}` : "",
                          m.bpm > 0 ? `${Math.round(m.bpm)} BPM` : "",
                          m.style_label ? m.style_label.toUpperCase() : "",
                          `#${m.beatmap_id}`,
                        ].filter(Boolean).join(" \u00b7 ")}
                      </div>
                    </div>
                    <div style={{ display: "flex", alignItems: "center", gap: 6, flexShrink: 0 }}>
                      <span className="badge" style={{ fontSize: 10.5 }}>{reasonLabel(m.reason)}</span>
                      <button
                        type="button"
                        className="btn-secondary"
                        style={{ padding: "5px 9px", fontSize: 11.5 }}
                        disabled={restoringId === m.beatmap_id || busy}
                        onClick={() => void handleRestoreOne(m.beatmap_id)}
                      >
                        {restoringId === m.beatmap_id ? <Loader2 size={12} style={{ animation: "spin 1s linear infinite" }} /> : <RotateCcw size={12} />}
                        {lang === "en" ? "Restore" : "Przywr\u00f3\u0107"}
                      </button>
                    </div>
                  </div>
                ))}
              </div>
            )}

            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 10, flexWrap: "wrap", flexShrink: 0, paddingTop: 4, borderTop: "1px solid rgba(255,255,255,0.07)" }}>
              <span style={{ fontSize: 12, color: "var(--text-muted)" }}>
                {(hiddenQuery.trim() || manualOnly)
                  ? (lang === "en" ? `Showing ${filteredHidden.length} of ${hiddenItems.length}` : `Pokazano ${filteredHidden.length} z ${hiddenItems.length}`)
                  : (lang === "en" ? `${hiddenItems.length} total` : `\u0141\u0105cznie: ${hiddenItems.length}`)}
              </span>
              <button
                type="button"
                className="btn-secondary"
                disabled={busy || hiddenItems.length === 0}
                onClick={async () => {
                  setBusy(true);
                  try {
                    await onClearDismissedBeatmaps();
                    setHiddenItems([]);
                    onDismissedCountChange?.(0);
                  } finally {
                    setBusy(false);
                  }
                }}
              >
                <Trash2 size={13} />
                {lang === "en" ? "Restore all" : "Przywr\u00f3\u0107 wszystkie"} ({hiddenItems.length})
              </button>
            </div>
          </div>
        </div>
      )}
    </div>
  );
};
