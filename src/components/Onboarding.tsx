import React, { useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ChevronDown, ChevronUp, ExternalLink, Loader2 } from "lucide-react";
import { useI18n } from "../i18n";

interface OnboardingProps {
  onConnect: (username: string, clientId: string, clientSecret: string) => Promise<void>;
}

export const Onboarding: React.FC<OnboardingProps> = ({ onConnect }) => {
  const { lang, setLang, t } = useI18n();
  const [username, setUsername] = useState("");
  const [clientId, setClientId] = useState("");
  const [clientSecret, setClientSecret] = useState("");
  const [showManual, setShowManual] = useState(false);
  const [showHint, setShowHint] = useState(false);
  const [busy, setBusy] = useState(false);
  const [browserBusy, setBrowserBusy] = useState(false);
  const [error, setError] = useState<string | null>(null);

  const en = lang === "en";

  const handleBrowserConnect = async () => {
    setError(null);
    setBrowserBusy(true);
    try {
      await invoke("connect_with_osu_browser");
      window.location.reload();
    } catch (err) {
      setError(typeof err === "string" ? err : t("connectErrorDefault"));
      setBrowserBusy(false);
    }
  };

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
      <div className="onboarding-card">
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
            <button type="button" className={`pill-btn ${lang === "pl" ? "active" : ""}`} onClick={() => setLang("pl")}>
              {t("langNamePl")}
            </button>
            <button type="button" className={`pill-btn ${lang === "en" ? "active" : ""}`} onClick={() => setLang("en")}>
              {t("langNameEn")}
            </button>
          </div>
        </div>

        <button
          type="button"
          className="btn-primary"
          disabled={browserBusy || busy}
          onClick={() => void handleBrowserConnect()}
          style={{ width: "100%", padding: "13px 16px", fontSize: 14.5, justifyContent: "center" }}
        >
          {browserBusy ? (
            <>
              <Loader2 size={16} style={{ animation: "spin 1s linear infinite" }} />
              {en ? "Waiting for browser (click Authorize)..." : "Czekam na przegl\u0105dark\u0119 (kliknij Authorize)..."}
            </>
          ) : (
            <>
              <ExternalLink size={16} />
              {en ? "Connect with osu! (1 click)" : "Po\u0142\u0105cz z osu! (1 klik)"}
            </>
          )}
        </button>

        <div style={{ fontSize: 12, color: "var(--text-muted)", lineHeight: 1.45, textAlign: "center" }}>
          {en
            ? "Opens official osu.ppy.sh in your browser. No API keys needed."
            : "Otworzy oficjaln\u0105 stron\u0119 osu.ppy.sh w przegl\u0105darce \u2014 bez zak\u0142adania w\u0142asnych kluczy API."}
        </div>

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

        <button
          type="button"
          className="btn-secondary"
          style={{ justifyContent: "space-between", width: "100%" }}
          onClick={() => setShowManual((v) => !v)}
        >
          <span>{en ? "Advanced: own Client ID & Secret" : "Zaawansowane: w\u0142asny Client ID i Secret"}</span>
          {showManual ? <ChevronUp size={16} /> : <ChevronDown size={16} />}
        </button>

        {showManual && (
          <form onSubmit={handleSubmit} style={{ display: "flex", flexDirection: "column", gap: 12 }}>
            <div className="form-field">
              <label>{t("osuUsernameLabel")}</label>
              <input type="text" placeholder={t("osuUsernamePlaceholder")} value={username} onChange={(e) => setUsername(e.target.value)} required />
            </div>

            <div className="form-field">
              <label>{t("clientIdLabel")}</label>
              <input type="text" placeholder={t("clientIdPlaceholder")} value={clientId} onChange={(e) => setClientId(e.target.value)} required />
            </div>

            <div className="form-field">
              <label>{t("clientSecretLabel")}</label>
              <input type="password" placeholder={t("clientSecretPlaceholder")} value={clientSecret} onChange={(e) => setClientSecret(e.target.value)} required />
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

            <button type="submit" className="btn-secondary" disabled={busy || browserBusy} style={{ justifyContent: "center" }}>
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
        )}
      </div>
    </div>
  );
};