import React, { useState } from "react";
import { ChevronDown, ChevronUp, Loader2 } from "lucide-react";
import { useI18n } from "../i18n";

interface OnboardingProps {
  onConnect: (username: string, clientId: string, clientSecret: string) => Promise<void>;
}

export const Onboarding: React.FC<OnboardingProps> = ({ onConnect }) => {
  const { lang, setLang, t } = useI18n();
  const [username, setUsername] = useState("");
  const [clientId, setClientId] = useState("");
  const [clientSecret, setClientSecret] = useState("");
  const [showHint, setShowHint] = useState(false);
  const [busy, setBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const handleSubmit = async (e: React.FormEvent) => {
    e.preventDefault();
    setError(null);
    setBusy(true);
    try {
      await onConnect(username, clientId, clientSecret);
    } catch (err) {
      setError(typeof err === "string" ? err : t("connectErrorDefault"));
    } finally {
      setBusy(false);
    }
  };

  return (
    <div className="center-screen">
      <form className="onboarding-card" onSubmit={handleSubmit}>
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "flex-start", gap: 12 }}>
          <div>
            <h1 style={{ fontSize: 22, fontWeight: 700, color: "#fff" }}>
              osu!mania 4K Coach
            </h1>
            <p style={{ color: "var(--text-muted)", marginTop: 4, fontSize: 13.5 }}>
              {t("onboardingSubtitle")}
            </p>
          </div>

          <div className="pill-group" role="group" aria-label={t("languageLabel")} style={{ flexShrink: 0 }}>
            <button
              type="button"
              className={`pill-btn ${lang === "pl" ? "active" : ""}`}
              onClick={() => setLang("pl")}
            >
              {t("langNamePl")}
            </button>
            <button
              type="button"
              className={`pill-btn ${lang === "en" ? "active" : ""}`}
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
            placeholder={t("osuUsernamePlaceholder")}
            value={username}
            onChange={(e) => setUsername(e.target.value)}
            required
          />
        </div>

        <div className="form-field">
          <label>{t("clientIdLabel")}</label>
          <input
            type="text"
            placeholder={t("clientIdPlaceholder")}
            value={clientId}
            onChange={(e) => setClientId(e.target.value)}
            required
          />
        </div>

        <div className="form-field">
          <label>{t("clientSecretLabel")}</label>
          <input
            type="password"
            placeholder={t("clientSecretPlaceholder")}
            value={clientSecret}
            onChange={(e) => setClientSecret(e.target.value)}
            required
          />
        </div>

        <button
          type="button"
          className="btn-secondary"
          style={{ justifyContent: "space-between", width: "100%" }}
          onClick={() => setShowHint((v) => !v)}
        >
          <span>{t("oauthHintToggle")}</span>
          {showHint ? <ChevronUp size={16} /> : <ChevronDown size={16} />}
        </button>

        {showHint && (
          <div className="hint-box">
            {t("oauthHintStep1Prefix")} <strong>osu.ppy.sh</strong> {t("oauthHintStep1Mid")}{" "}
            <strong>{t("oauthHintStep1Bold")}</strong> {t("oauthHintStep1Suffix")}
            <br />
            {t("oauthHintStep2Prefix")} <strong>{t("oauthHintStep2Bold")}</strong>.<br />
            {t("oauthHintStep3Prefix")} <em>{t("oauthHintStep3Em")}</em>
            {t("oauthHintStep3Suffix")}
            <br />
            {t("oauthHintStep4Prefix")} <strong>{t("clientIdLabel")}</strong> {t("oauthHintStep4Mid")}{" "}
            <strong>{t("clientSecretLabel")}</strong> {t("oauthHintStep4Suffix")}
          </div>
        )}

        {error && (
          <div
            style={{
              background: "rgba(233, 117, 117, 0.12)",
              border: "1px solid rgba(233, 117, 117, 0.4)",
              color: "#f4a4a4",
              borderRadius: 10,
              padding: "10px 12px",
              fontSize: 13,
            }}
          >
            {error}
          </div>
        )}

        <button type="submit" className="btn-primary" disabled={busy}>
          {busy ? (
            <>
              <Loader2 size={16} style={{ animation: "spin 1s linear infinite" }} />
              {t("connecting")}
            </>
          ) : (
            t("connectAndStart")
          )}
        </button>
      </form>
    </div>
  );
};
