import React, { useEffect } from "react";
import { ExternalLink, Sparkles, X } from "lucide-react";
import { CHANGELOG_ENTRIES, RELEASES_URL } from "../changelog";
import { useI18n } from "../i18n";

interface WhatsNewModalProps {
  currentVersion: string;
  onClose: () => void;
}

export const WhatsNewModal: React.FC<WhatsNewModalProps> = ({
  currentVersion,
  onClose,
}) => {
  const { lang } = useI18n();
  const en = lang === "en";

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (e.key === "Escape") onClose();
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [onClose]);

  const badgeVersion = currentVersion.trim().replace(/^v/i, "") || CHANGELOG_ENTRIES[0]?.version || "";

  return (
    <div
      className="map-details-backdrop"
      style={{ zIndex: 120 }}
      onClick={onClose}
      role="dialog"
      aria-modal="true"
      aria-label={en ? "What's new" : "Co nowego"}
    >
      <div
        className="map-details-modal"
        style={{ width: "min(540px, 95vw)", maxHeight: "84vh" }}
        onClick={(e) => e.stopPropagation()}
      >
        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            gap: 12,
            padding: "16px 20px 14px",
            background: "linear-gradient(135deg, rgba(168,85,247,0.18) 0%, rgba(27,22,45,0.92) 60%)",
            borderBottom: "1px solid rgba(196,181,253,0.16)",
          }}
        >
          <div style={{ display: "flex", alignItems: "center", gap: 10, minWidth: 0 }}>
            <div
              style={{
                width: 34,
                height: 34,
                borderRadius: 10,
                display: "flex",
                alignItems: "center",
                justifyContent: "center",
                background: "rgba(192,132,252,0.18)",
                border: "1px solid rgba(192,132,252,0.35)",
                color: "#e9d5ff",
                flexShrink: 0,
              }}
            >
              <Sparkles size={17} />
            </div>
            <div>
              <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
                <h2 style={{ margin: 0, fontSize: 16, fontWeight: 700, color: "#f8fafc" }}>
                  {en ? "What's new after updating" : "Co nowego po aktualizacji"}
                </h2>
                {badgeVersion && (
                  <span
                    className="badge"
                    style={{
                      fontSize: 11,
                      padding: "2px 8px",
                      color: "#f5d0fe",
                      background: "rgba(192,132,252,0.18)",
                      borderColor: "rgba(192,132,252,0.4)",
                    }}
                  >
                    v{badgeVersion}
                  </span>
                )}
              </div>
              <div style={{ fontSize: 12, color: "var(--text-muted)", marginTop: 2 }}>
                {en
                  ? "Quick summary of the latest player-facing improvements."
                  : "Krótkie podsumowanie ostatnich zmian dla gracza."}
              </div>
            </div>
          </div>
          <button
            type="button"
            onClick={onClose}
            aria-label={en ? "Close" : "Zamknij"}
            style={{
              width: 30,
              height: 30,
              borderRadius: 8,
              border: "1px solid rgba(196,181,253,0.18)",
              background: "rgba(255,255,255,0.04)",
              color: "var(--text-muted)",
              display: "flex",
              alignItems: "center",
              justifyContent: "center",
              cursor: "pointer",
              flexShrink: 0,
            }}
          >
            <X size={15} />
          </button>
        </div>

        <div
          style={{
            padding: "16px 20px",
            overflowY: "auto",
            display: "flex",
            flexDirection: "column",
            gap: 14,
          }}
        >
          {CHANGELOG_ENTRIES.map((entry, idx) => {
            const title = en ? entry.titleEn : entry.titlePl;
            const items = en ? entry.itemsEn : entry.itemsPl;
            return (
              <div
                key={entry.version}
                style={{
                  padding: "13px 15px",
                  borderRadius: 12,
                  background: idx === 0 ? "rgba(139,92,246,0.09)" : "rgba(255,255,255,0.03)",
                  border: idx === 0
                    ? "1px solid rgba(192,132,252,0.28)"
                    : "1px solid rgba(255,255,255,0.08)",
                }}
              >
                <div
                  style={{
                    display: "flex",
                    alignItems: "baseline",
                    justifyContent: "space-between",
                    gap: 8,
                    marginBottom: 8,
                  }}
                >
                  <div style={{ fontSize: 13.5, fontWeight: 700, color: "#f1f5f9" }}>
                    <span style={{ color: "#d8b4fe", marginRight: 6 }}>v{entry.version}</span>
                    {title}
                  </div>
                  <span style={{ fontSize: 11, color: "var(--text-dim)", flexShrink: 0 }}>
                    {entry.date}
                  </span>
                </div>
                <ul
                  style={{
                    margin: 0,
                    paddingLeft: 18,
                    display: "flex",
                    flexDirection: "column",
                    gap: 5,
                    fontSize: 12.5,
                    lineHeight: 1.48,
                    color: "#cbd5e1",
                  }}
                >
                  {items.map((item, i) => (
                    <li key={i}>{item}</li>
                  ))}
                </ul>
              </div>
            );
          })}
        </div>

        <div
          style={{
            display: "flex",
            alignItems: "center",
            justifyContent: "space-between",
            gap: 12,
            padding: "12px 20px 16px",
            borderTop: "1px solid rgba(196,181,253,0.14)",
            background: "rgba(15,12,28,0.65)",
          }}
        >
          <a
            href={RELEASES_URL}
            target="_blank"
            rel="noreferrer"
            style={{
              display: "inline-flex",
              alignItems: "center",
              gap: 5,
              fontSize: 11.5,
              color: "var(--text-muted)",
              textDecoration: "underline",
            }}
          >
            <ExternalLink size={12} />
            {en ? "Full changelog on GitHub" : "Pełna lista zmian na GitHubie"}
          </a>
          <button type="button" className="btn-primary" onClick={onClose} style={{ minWidth: 112 }}>
            {en ? "Got it" : "OK / Gotowe"}
          </button>
        </div>
      </div>
    </div>
  );
};
