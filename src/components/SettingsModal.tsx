import React, { useState } from "react";
import { Download, FolderSearch, Loader2, RefreshCw, Trash2, X } from "lucide-react";
import { PublicAppConfig } from "../types";
import { useI18n } from "../i18n";

interface SettingsModalProps {
  config: PublicAppConfig;
  dismissedCount: number;
  onClose: () => void;
  onSaveConfig: (
    username: string,
    clientId: string,
    clientSecret: string,
    lazerPath: string
  ) => Promise<void>;
  onRefreshProfile: () => Promise<void>;
  onSyncLazerLibrary: () => Promise<void>;
  onSyncMissingTop100: () => Promise<void>;
  onExportSeedPack: () => Promise<void>;
  onClearDismissedBeatmaps: () => Promise<void>;
}

export const SettingsModal: React.FC<SettingsModalProps> = ({
  config,
  dismissedCount,
  onClose,
  onSaveConfig,
  onRefreshProfile,
  onSyncLazerLibrary,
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
            onClick={async () => {
              setBusy(true);
              try {
                await onClearDismissedBeatmaps();
              } finally {
                setBusy(false);
              }
            }}
          >
            <Trash2 size={14} />
            {t("restoreHiddenMapsBtn")} ({dismissedCount})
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
    </div>
  );
};
