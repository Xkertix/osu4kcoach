import React from "react";
import ReactDOM from "react-dom/client";
import App from "./App";
import { LanguageProvider } from "./i18n";
import "./styles.css";

interface ErrorBoundaryState {
  error: Error | null;
}

class ErrorBoundary extends React.Component<
  { children: React.ReactNode },
  ErrorBoundaryState
> {
  constructor(props: { children: React.ReactNode }) {
    super(props);
    this.state = { error: null };
  }

  static getDerivedStateFromError(error: Error): ErrorBoundaryState {
    return { error };
  }

  componentDidCatch(error: Error, info: React.ErrorInfo) {
    console.error("Uncaught UI error:", error, info);
  }

  render() {
    if (this.state.error) {
      return (
        <div
          style={{
            minHeight: "100vh",
            background: "#121318",
            color: "#eef0f6",
            padding: 32,
            fontFamily: "Segoe UI, system-ui, sans-serif",
            display: "flex",
            flexDirection: "column",
            gap: 14,
            justifyContent: "center",
            alignItems: "center",
          }}
        >
          <div
            style={{
              maxWidth: 680,
              width: "100%",
              background: "#1b1d24",
              border: "1px solid rgba(233, 117, 117, 0.45)",
              borderRadius: 16,
              padding: 20,
            }}
          >
            <h1 style={{ fontSize: 18, marginBottom: 8, color: "#f4a4a4" }}>
              osu!mania 4K Coach — UI Error
            </h1>
            <p style={{ fontSize: 13.5, color: "#9aa0b2", marginBottom: 12 }}>
              Wystąpił nieoczekiwany błąd renderowania interfejsu / An unexpected UI error occurred:
            </p>
            <pre
              style={{
                background: "#121318",
                border: "1px solid rgba(255,255,255,0.08)",
                borderRadius: 10,
                padding: 12,
                fontSize: 12,
                overflowX: "auto",
                whiteSpace: "pre-wrap",
                color: "#eef0f6",
              }}
            >
              {this.state.error.message}
              {this.state.error.stack ? `\n\n${this.state.error.stack}` : ""}
            </pre>
            <button
              type="button"
              onClick={() => window.location.reload()}
              style={{
                marginTop: 14,
                padding: "8px 14px",
                borderRadius: 10,
                background: "#e07ab6",
                color: "#121318",
                fontWeight: 600,
                cursor: "pointer",
              }}
            >
              Reload / Odśwież
            </button>
          </div>
        </div>
      );
    }

    return this.props.children;
  }
}

ReactDOM.createRoot(document.getElementById("root") as HTMLElement).render(
  <React.StrictMode>
    <ErrorBoundary>
      <LanguageProvider>
        <App />
      </LanguageProvider>
    </ErrorBoundary>
  </React.StrictMode>
);
