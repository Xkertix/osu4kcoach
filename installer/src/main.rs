#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::borrow::Cow;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use tao::dpi::{LogicalSize, PhysicalPosition};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::window::WindowBuilder;
use wry::http::{header::CONTENT_TYPE, Response};
use wry::WebViewBuilder;

#[cfg(target_os = "windows")]
use std::os::windows::process::CommandExt;

#[cfg(target_os = "windows")]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;

const NSIS_PAYLOAD: &[u8] = include_bytes!(env!("OSU4K_NSIS_PAYLOAD"));
const APP_ICON_PNG: &[u8] = include_bytes!("../../src-tauri/icons/128x128@2x.png");
const APP_VERSION: &str = env!("OSU4K_APP_VERSION");
const APP_DISPLAY_NAME: &str = "osu!mania 4K Coach";
const APP_EXE_NAME: &str = "osu-mania-coach.exe";
const UNINSTALL_REG_KEY: &str =
    r"HKCU\Software\Microsoft\Windows\CurrentVersion\Uninstall\osu!mania 4K Coach";

#[derive(Debug, Clone)]
enum UserEvent {
    Drag,
    Minimize,
    Close,
    Ready,
    StartInstall { auto_launch: bool },
    Progress { pct: u8, title: String, detail: String },
    Error { title: String, detail: String },
    Finished { launched: bool },
    ExitNow,
}

#[derive(Debug, Clone)]
struct CliOpts {
    update_mode: bool,
    wait_pid: Option<u32>,
    version: String,
}

fn parse_cli() -> CliOpts {
    let args: Vec<String> = std::env::args().collect();
    let mut update_mode = false;
    let mut wait_pid: Option<u32> = None;
    let mut version = APP_VERSION.to_string();

    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--update" => update_mode = true,
            "--pid" => {
                if let Some(v) = args.get(i + 1) {
                    wait_pid = v.parse::<u32>().ok();
                    i += 1;
                }
            }
            "--version" => {
                if let Some(v) = args.get(i + 1) {
                    let clean = v.trim().trim_start_matches(['v', 'V']);
                    if !clean.is_empty() {
                        version = clean.to_string();
                    }
                    i += 1;
                }
            }
            _ => {}
        }
        i += 1;
    }
    CliOpts {
        update_mode,
        wait_pid,
        version,
    }
}

fn html_esc(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

fn run_hidden(mut cmd: Command) -> Option<std::process::Output> {
    #[cfg(target_os = "windows")]
    {
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    cmd.output().ok()
}

fn read_install_dir_from_registry() -> Option<PathBuf> {
    #[cfg(target_os = "windows")]
    {
        let mut cmd = Command::new("reg.exe");
        cmd.args(["query", UNINSTALL_REG_KEY, "/v", "InstallLocation"]);
        let out = run_hidden(cmd)?;
        if !out.status.success() {
            return None;
        }
        let text = String::from_utf8_lossy(&out.stdout);
        for line in text.lines() {
            if let Some(idx) = line.find("REG_SZ") {
                let raw = line[idx + 6..].trim().trim_matches('"').trim_end_matches('\\');
                if !raw.is_empty() {
                    return Some(PathBuf::from(raw));
                }
            }
        }
    }
    None
}

fn default_install_dir() -> PathBuf {
    if let Some(local) = std::env::var_os("LOCALAPPDATA") {
        return PathBuf::from(local).join(APP_DISPLAY_NAME);
    }
    PathBuf::from(APP_DISPLAY_NAME)
}

fn resolve_install_dir() -> PathBuf {
    read_install_dir_from_registry().unwrap_or_else(default_install_dir)
}

fn is_already_installed(dir: &Path) -> bool {
    dir.join(APP_EXE_NAME).is_file()
}

fn is_pid_running(pid: u32) -> bool {
    #[cfg(target_os = "windows")]
    {
        let mut cmd = Command::new("tasklist.exe");
        cmd.args(["/FI", &format!("PID eq {pid}"), "/NH"]);
        if let Some(out) = run_hidden(cmd) {
            let txt = String::from_utf8_lossy(&out.stdout);
            let pid_str = pid.to_string();
            return txt.lines().any(|l| {
                let cols: Vec<&str> = l.split_whitespace().collect();
                cols.len() >= 2 && cols[1] == pid_str
            });
        }
    }
    false
}

fn is_app_image_running() -> bool {
    #[cfg(target_os = "windows")]
    {
        let mut cmd = Command::new("tasklist.exe");
        cmd.args(["/FI", &format!("IMAGENAME eq {APP_EXE_NAME}"), "/NH"]);
        if let Some(out) = run_hidden(cmd) {
            let txt = String::from_utf8_lossy(&out.stdout).to_ascii_lowercase();
            return txt.contains(&APP_EXE_NAME.to_ascii_lowercase());
        }
    }
    false
}

fn kill_running_app() {
    #[cfg(target_os = "windows")]
    {
        let mut cmd = Command::new("taskkill.exe");
        cmd.args(["/IM", APP_EXE_NAME, "/F"]);
        let _ = run_hidden(cmd);
    }
}

fn schedule_temp_self_cleanup() {
    #[cfg(target_os = "windows")]
    {
        let Ok(cur) = std::env::current_exe() else { return; };
        let tmp = std::env::temp_dir();
        if let (Ok(canon_cur), Ok(canon_tmp)) = (std::fs::canonicalize(&cur), std::fs::canonicalize(&tmp)) {
            if canon_cur.starts_with(&canon_tmp) {
                let exe_str = canon_cur.to_string_lossy().to_string();
                let mut cmd = Command::new("cmd.exe");
                cmd.args(["/C", &format!("ping 127.0.0.1 -n 3 > nul & del /f /q \"{exe_str}\"")]);
                cmd.creation_flags(CREATE_NO_WINDOW);
                let _ = cmd.spawn();
            }
        }
    }
}

fn launch_installed_app() -> bool {
    let dir = resolve_install_dir();
    let exe = dir.join(APP_EXE_NAME);
    if !exe.is_file() {
        return false;
    }
    Command::new(&exe).current_dir(&dir).spawn().is_ok()
}

fn start_install_worker(
    proxy: tao::event_loop::EventLoopProxy<UserEvent>,
    opts: CliOpts,
    auto_launch: bool,
    busy: Arc<AtomicBool>,
) {
    thread::spawn(move || {
        let send = |ev: UserEvent| {
            let _ = proxy.send_event(ev);
        };

        if let Some(pid) = opts.wait_pid {
            send(UserEvent::Progress {
                pct: 8,
                title: "Zamykanie poprzedniej wersji...".to_string(),
                detail: "Oczekiwanie na zwolnienie plików".to_string(),
            });
            let start = Instant::now();
            while is_pid_running(pid) && start.elapsed() < Duration::from_secs(8) {
                thread::sleep(Duration::from_millis(150));
            }
        }
        if is_app_image_running() {
            send(UserEvent::Progress {
                pct: 12,
                title: "Zamykanie aplikacji...".to_string(),
                detail: APP_EXE_NAME.to_string(),
            });
            kill_running_app();
            thread::sleep(Duration::from_millis(350));
        }

        send(UserEvent::Progress {
            pct: 18,
            title: "Wypakowywanie...".to_string(),
            detail: format!("osu!mania 4K Coach {}", opts.version),
        });
        let payload_path = std::env::temp_dir().join(format!(
            "osu4kcoach-payload-{}.exe",
            std::process::id()
        ));
        if let Err(e) = std::fs::write(&payload_path, NSIS_PAYLOAD) {
            busy.store(false, Ordering::SeqCst);
            send(UserEvent::Error {
                title: "Błąd zapisu pliku tymczasowego".to_string(),
                detail: format!("{e}"),
            });
            return;
        }

        send(UserEvent::Progress {
            pct: 28,
            title: if opts.update_mode {
                format!("Aktualizowanie do {}...", opts.version)
            } else {
                "Instalowanie...".to_string()
            },
            detail: "Kopiowanie plików".to_string(),
        });

        let mut nsis_cmd = Command::new(&payload_path);
        nsis_cmd.arg("/S");
        #[cfg(target_os = "windows")]
        {
            nsis_cmd.creation_flags(CREATE_NO_WINDOW);
        }

        let mut child = match nsis_cmd.spawn() {
            Ok(c) => c,
            Err(e) => {
                let _ = std::fs::remove_file(&payload_path);
                busy.store(false, Ordering::SeqCst);
                send(UserEvent::Error {
                    title: "Nie udało się uruchomić instalatora".to_string(),
                    detail: format!("{e}"),
                });
                return;
            }
        };

        let started = Instant::now();
        let exit_status = loop {
            match child.try_wait() {
                Ok(Some(st)) => break Ok(st),
                Ok(None) => {
                    let secs = started.elapsed().as_secs_f64();
                    let smooth = (28.0 + 62.0 * (1.0 - (-secs / 2.2).exp())).round().min(92.0) as u8;
                    let (t, d) = if secs < 2.0 {
                        (
                            if opts.update_mode {
                                format!("Aktualizowanie do {}...", opts.version)
                            } else {
                                "Instalowanie...".to_string()
                            },
                            "Kopiowanie plików aplikacji",
                        )
                    } else if secs < 4.5 {
                        (
                            "Rejestrowanie aplikacji...".to_string(),
                            "Skróty i wpis w systemie Windows",
                        )
                    } else {
                        (
                            "Kończenie...".to_string(),
                            "Jeszcze chwila",
                        )
                    };
                    send(UserEvent::Progress {
                        pct: smooth,
                        title: t,
                        detail: d.to_string(),
                    });
                    thread::sleep(Duration::from_millis(120));
                }
                Err(e) => break Err(e),
            }
        };

        let _ = std::fs::remove_file(&payload_path);

        match exit_status {
            Ok(st) if st.success() => {
                send(UserEvent::Progress {
                    pct: 100,
                    title: "Gotowe".to_string(),
                    detail: if auto_launch {
                        "Uruchamianie osu!mania 4K Coach...".to_string()
                    } else {
                        "Możesz zamknąć to okno.".to_string()
                    },
                });
                let launched = if auto_launch {
                    thread::sleep(Duration::from_millis(850));
                    launch_installed_app()
                } else {
                    false
                };
                send(UserEvent::Finished { launched });
                if opts.update_mode || auto_launch {
                    thread::sleep(Duration::from_millis(if launched { 800 } else { 1400 }));
                    if opts.update_mode {
                        schedule_temp_self_cleanup();
                    }
                    send(UserEvent::ExitNow);
                } else {
                    busy.store(false, Ordering::SeqCst);
                }
            }
            Ok(st) => {
                busy.store(false, Ordering::SeqCst);
                send(UserEvent::Error {
                    title: "Instalacja nie powiodła się".to_string(),
                    detail: format!(
                        "Kod wyjścia: {}",
                        st.code().map(|c| c.to_string()).unwrap_or_else(|| "nieznany".into())
                    ),
                });
            }
            Err(e) => {
                busy.store(false, Ordering::SeqCst);
                send(UserEvent::Error {
                    title: "Błąd podczas instalacji".to_string(),
                    detail: format!("{e}"),
                });
            }
        }
    });
}

fn build_html(opts: &CliOpts, install_dir: &Path, already_installed: bool) -> String {
    let dir_str = html_esc(&install_dir.to_string_lossy());
    let ver_str = html_esc(&opts.version);
    let sub_str = if opts.update_mode {
        format!("Aktualizacja do {ver_str}")
    } else {
        format!("Wersja {ver_str}")
    };
    let status_str = if already_installed {
        "Wykryto zainstalowaną wersję (wyniki i ustawienia zostaną zachowane)"
    } else {
        "Nowa instalacja dla bieżącego użytkownika"
    };
    let btn_str = if already_installed {
        "Aktualizuj"
    } else {
        "Zainstaluj"
    };
    let welcome_cls = if opts.update_mode { "hidden" } else { "" };
    let prog_cls = if opts.update_mode { "" } else { "hidden" };
    let footer_welcome_cls = if opts.update_mode { "hidden" } else { "" };
    let footer_prog_cls = if opts.update_mode { "" } else { "hidden" };
    let init_update = if opts.update_mode { "true" } else { "false" };
    let init_prog_title = if opts.update_mode {
        format!("Aktualizowanie do {ver_str}...")
    } else {
        "Przygotowanie...".to_string()
    };

    let template = r##"<!DOCTYPE html>
<html lang="pl">
<head>
<meta charset="UTF-8" />
<title>osu!mania 4K Coach</title>
<style>
  * { box-sizing: border-box; margin: 0; padding: 0; user-select: none; -webkit-user-select: none; }
  html, body {
    width: 100%; height: 100%;
    background: #131316;
    color: #e4e4e7;
    font-family: "Segoe UI", system-ui, -apple-system, sans-serif;
    overflow: hidden;
  }
  .window {
    width: 100%; height: 100%;
    border: 1px solid #2b2b31;
    display: flex;
    flex-direction: column;
    background: #131316;
  }

  .titlebar {
    height: 36px;
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding-left: 14px;
    cursor: default;
    flex-shrink: 0;
  }
  .tb-title {
    font-size: 12px;
    color: #71717a;
    pointer-events: none;
  }
  .tb-controls { display: flex; height: 100%; }
  .tb-btn {
    width: 44px; height: 100%;
    border: none;
    background: transparent;
    color: #a1a1aa;
    font-size: 13px;
    display: flex;
    align-items: center;
    justify-content: center;
    cursor: pointer;
    transition: background 0.12s, color 0.12s;
  }
  .tb-btn:hover:not(:disabled) { background: #222228; color: #f4f4f5; }
  .tb-btn.close:hover:not(:disabled) { background: #c42b1c; color: #fff; }
  .tb-btn:disabled { opacity: 0.3; cursor: default; }

  .main {
    flex: 1;
    padding: 14px 24px 18px;
    display: flex;
    flex-direction: column;
    justify-content: center;
    gap: 20px;
  }
  .head {
    display: flex;
    align-items: center;
    gap: 14px;
  }
  .app-icon {
    width: 46px; height: 46px;
    border-radius: 10px;
    flex-shrink: 0;
    display: block;
  }
  .head-text h1 {
    font-size: 17px;
    font-weight: 600;
    color: #f4f4f5;
    letter-spacing: -0.01em;
    line-height: 1.25;
  }
  .head-text p {
    font-size: 12.5px;
    color: #8b8b96;
    margin-top: 2px;
  }

  .meta {
    display: flex;
    flex-direction: column;
    gap: 8px;
    padding-top: 16px;
    border-top: 1px solid #232329;
  }
  .meta-row {
    display: flex;
    align-items: baseline;
    gap: 12px;
    font-size: 12.5px;
    line-height: 1.4;
  }
  .meta-k {
    width: 58px;
    flex-shrink: 0;
    color: #71717a;
  }
  .meta-v {
    color: #d4d4d8;
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
  .meta-v.muted { color: #a1a1aa; white-space: normal; }

  .prog {
    padding-top: 16px;
    border-top: 1px solid #232329;
    display: flex;
    flex-direction: column;
    gap: 10px;
  }
  .prog-top {
    display: flex;
    justify-content: space-between;
    align-items: baseline;
    gap: 10px;
  }
  .prog-title { font-size: 13px; color: #f4f4f5; font-weight: 500; }
  .prog-pct { font-size: 12.5px; color: #a1a1aa; font-variant-numeric: tabular-nums; }
  .prog-track {
    width: 100%; height: 4px;
    background: #27272e;
    border-radius: 2px;
    overflow: hidden;
  }
  .prog-fill {
    height: 100%;
    width: 0%;
    background: #f4f4f5;
    transition: width 0.2s ease, background 0.2s ease;
  }
  .prog-fill.done { background: #22c55e; }
  .prog-fill.error { background: #ef4444; }
  .prog-detail { font-size: 12px; color: #8b8b96; min-height: 16px; }

  .footer {
    height: 58px;
    padding: 0 24px;
    background: #0f0f12;
    border-top: 1px solid #232329;
    display: flex;
    align-items: center;
    justify-content: space-between;
    flex-shrink: 0;
  }
  .chk {
    display: inline-flex;
    align-items: center;
    gap: 8px;
    font-size: 12.5px;
    color: #a1a1aa;
    cursor: pointer;
  }
  .chk input {
    width: 14px; height: 14px;
    accent-color: #e4e4e7;
    cursor: pointer;
  }
  .btns { display: flex; align-items: center; gap: 8px; margin-left: auto; }
  .btn {
    height: 32px;
    padding: 0 16px;
    border-radius: 6px;
    font-size: 12.5px;
    font-weight: 600;
    cursor: pointer;
    border: 1px solid transparent;
    transition: background 0.12s, border-color 0.12s, color 0.12s;
  }
  .btn-ghost {
    background: transparent;
    border-color: #2f2f37;
    color: #d4d4d8;
  }
  .btn-ghost:hover { background: #1d1d22; border-color: #3f3f48; }
  .btn-solid {
    background: #f4f4f5;
    color: #09090b;
  }
  .btn-solid:hover { background: #ffffff; }
  .btn-solid:active { background: #d4d4d8; }
  .hidden { display: none !important; }
</style>
</head>
<body>
<div class="window">
  <div class="titlebar" id="titlebar">
    <span class="tb-title">osu!mania 4K Coach</span>
    <div class="tb-controls">
      <button type="button" class="tb-btn" id="btnMin" aria-label="Minimalizuj">&#8211;</button>
      <button type="button" class="tb-btn close" id="btnClose" aria-label="Zamknij">&#215;</button>
    </div>
  </div>

  <div class="main">
    <div class="head">
      <img class="app-icon" src="/icon.png" alt="" draggable="false" />
      <div class="head-text">
        <h1>osu!mania 4K Coach</h1>
        <p>__SUB__</p>
      </div>
    </div>

    <div class="meta __WELCOME_CLS__" id="viewWelcome">
      <div class="meta-row">
        <span class="meta-k">Folder</span>
        <span class="meta-v" title="__DIR__">__DIR__</span>
      </div>
      <div class="meta-row">
        <span class="meta-k">Stan</span>
        <span class="meta-v muted" id="stateText">__STATUS__</span>
      </div>
    </div>

    <div class="prog __PROG_CLS__" id="viewProgress">
      <div class="prog-top">
        <span class="prog-title" id="progTitle">__INIT_TITLE__</span>
        <span class="prog-pct" id="progPct">0%</span>
      </div>
      <div class="prog-track">
        <div class="prog-fill" id="progFill"></div>
      </div>
      <div class="prog-detail" id="progDetail"></div>
    </div>
  </div>

  <div class="footer">
    <label class="chk __FOOTER_WELCOME_CLS__" id="chkWrap">
      <input type="checkbox" id="chkLaunch" checked />
      <span>Uruchom po zakończeniu</span>
    </label>

    <div class="btns __FOOTER_WELCOME_CLS__" id="welcomeBtns">
      <button type="button" class="btn btn-ghost" id="btnCancel">Anuluj</button>
      <button type="button" class="btn btn-solid" id="btnStart">__BTN__</button>
    </div>

    <div class="btns __FOOTER_PROG_CLS__" id="progBtns">
      <button type="button" class="btn btn-ghost hidden" id="btnDoneClose">Zamknij</button>
    </div>
  </div>
</div>

<script>
(function () {
  function ipc(msg) {
    try {
      if (window.ipc && typeof window.ipc.postMessage === "function") {
        window.ipc.postMessage(msg);
      }
    } catch (e) {}
  }

  window.onerror = function (msg) {
    var el = document.getElementById("stateText");
    if (el) el.textContent = "Błąd UI: " + msg;
  };

  function showProgress() {
    document.getElementById("viewWelcome").classList.add("hidden");
    document.getElementById("chkWrap").classList.add("hidden");
    document.getElementById("welcomeBtns").classList.add("hidden");
    document.getElementById("viewProgress").classList.remove("hidden");
    document.getElementById("progBtns").classList.remove("hidden");
    document.getElementById("btnClose").disabled = true;
  }

  var tb = document.getElementById("titlebar");
  if (tb) {
    tb.addEventListener("mousedown", function (e) {
      if (e.button === 0 && !e.target.closest("button")) {
        ipc("drag");
      }
    });
  }

  document.getElementById("btnMin").addEventListener("click", function () { ipc("minimize"); });
  document.getElementById("btnClose").addEventListener("click", function () { ipc("close"); });
  document.getElementById("btnCancel").addEventListener("click", function () { ipc("close"); });
  document.getElementById("btnDoneClose").addEventListener("click", function () { ipc("close"); });
  document.getElementById("btnStart").addEventListener("click", function () {
    showProgress();
    var launch = document.getElementById("chkLaunch").checked;
    ipc(launch ? "start" : "start:no_launch");
  });

  window.__setProgress = function (pct, title, detail) {
    showProgress();
    var p = Math.max(0, Math.min(100, pct));
    document.getElementById("progPct").textContent = p + "%";
    var fill = document.getElementById("progFill");
    fill.style.width = p + "%";
    document.getElementById("progTitle").textContent = title;
    document.getElementById("progDetail").textContent = detail;
    if (p >= 100) {
      fill.classList.add("done");
    }
  };

  window.__setError = function (title, detail) {
    showProgress();
    var fill = document.getElementById("progFill");
    fill.style.width = "100%";
    fill.classList.add("error");
    document.getElementById("progPct").textContent = "!";
    document.getElementById("progTitle").textContent = title;
    document.getElementById("progDetail").textContent = detail;
    document.getElementById("btnClose").disabled = false;
    document.getElementById("btnDoneClose").classList.remove("hidden");
  };

  window.__setFinished = function () {
    document.getElementById("btnClose").disabled = false;
    document.getElementById("btnDoneClose").classList.remove("hidden");
  };

  if (__INIT_UPDATE__) {
    showProgress();
  }

  ipc("ready");
})();
</script>
</body>
</html>
"##;

    template
        .replace("__SUB__", &sub_str)
        .replace("__DIR__", &dir_str)
        .replace("__STATUS__", status_str)
        .replace("__BTN__", btn_str)
        .replace("__WELCOME_CLS__", welcome_cls)
        .replace("__PROG_CLS__", prog_cls)
        .replace("__FOOTER_WELCOME_CLS__", footer_welcome_cls)
        .replace("__FOOTER_PROG_CLS__", footer_prog_cls)
        .replace("__INIT_TITLE__", &html_esc(&init_prog_title))
        .replace("__INIT_UPDATE__", init_update)
}

fn main() -> wry::Result<()> {
    let opts = parse_cli();
    let install_dir = resolve_install_dir();
    let already_installed = is_already_installed(&install_dir);

    let event_loop = EventLoopBuilder::<UserEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();

    let win_w = 480.0_f64;
    let win_h = 256.0_f64;

    #[allow(unused_mut)]
    let mut wb = WindowBuilder::new()
        .with_title(APP_DISPLAY_NAME)
        .with_inner_size(LogicalSize::new(win_w, win_h))
        .with_resizable(false)
        .with_decorations(false)
        .with_transparent(false);

    #[cfg(target_os = "windows")]
    {
        use tao::platform::windows::WindowBuilderExtWindows;
        wb = wb.with_undecorated_shadow(true);
    }

    let window = wb.build(&event_loop).expect("Nie udało się utworzyć okna instalatora");

    if let Some(mon) = event_loop
        .primary_monitor()
        .or_else(|| event_loop.available_monitors().next())
    {
        let scale = mon.scale_factor();
        let ms = mon.size();
        let mp = mon.position();
        let w = (win_w * scale) as i32;
        let h = (win_h * scale) as i32;
        let x = mp.x + ((ms.width as i32 - w) / 2).max(0);
        let y = mp.y + ((ms.height as i32 - h) / 2).max(0);
        window.set_outer_position(PhysicalPosition::new(x, y));
    }

    let html_bytes = build_html(&opts, &install_dir, already_installed).into_bytes();
    let ipc_proxy = proxy.clone();
    let webview = WebViewBuilder::new()
        .with_background_color((0x13, 0x13, 0x16, 0xFF))
        .with_focused(true)
        .with_custom_protocol("setup".into(), move |_webview_id, req| {
            if req.uri().path() == "/icon.png" {
                return Response::builder()
                    .header(CONTENT_TYPE, "image/png")
                    .body(Cow::Borrowed(APP_ICON_PNG))
                    .unwrap();
            }
            Response::builder()
                .header(CONTENT_TYPE, "text/html; charset=utf-8")
                .body(Cow::Owned(html_bytes.clone()))
                .unwrap()
        })
        .with_url("http://setup.localhost/")
        .with_ipc_handler(move |req| {
            let msg = req.body().as_str();
            let ev = match msg {
                "drag" => Some(UserEvent::Drag),
                "minimize" => Some(UserEvent::Minimize),
                "close" => Some(UserEvent::Close),
                "ready" => Some(UserEvent::Ready),
                "start" => Some(UserEvent::StartInstall { auto_launch: true }),
                "start:no_launch" => Some(UserEvent::StartInstall { auto_launch: false }),
                _ => None,
            };
            if let Some(e) = ev {
                let _ = ipc_proxy.send_event(e);
            }
        })
        .build(&window)?;

    let busy = Arc::new(AtomicBool::new(false));
    let worker_proxy = proxy.clone();

    event_loop.run(move |event, _, control_flow| {
        *control_flow = ControlFlow::Wait;
        match event {
            Event::WindowEvent {
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if !busy.load(Ordering::SeqCst) {
                    *control_flow = ControlFlow::Exit;
                }
            }
            Event::UserEvent(ev) => match ev {
                UserEvent::Drag => {
                    let _ = window.drag_window();
                }
                UserEvent::Minimize => {
                    window.set_minimized(true);
                }
                UserEvent::Close => {
                    if !busy.load(Ordering::SeqCst) {
                        *control_flow = ControlFlow::Exit;
                    }
                }
                UserEvent::Ready => {
                    if opts.update_mode && !busy.swap(true, Ordering::SeqCst) {
                        start_install_worker(
                            worker_proxy.clone(),
                            opts.clone(),
                            true,
                            busy.clone(),
                        );
                    }
                }
                UserEvent::StartInstall { auto_launch } => {
                    if !busy.swap(true, Ordering::SeqCst) {
                        start_install_worker(
                            worker_proxy.clone(),
                            opts.clone(),
                            auto_launch,
                            busy.clone(),
                        );
                    }
                }
                UserEvent::Progress { pct, title, detail } => {
                    let t = serde_json::to_string(&title).unwrap_or_else(|_| "\"\"".into());
                    let d = serde_json::to_string(&detail).unwrap_or_else(|_| "\"\"".into());
                    let js = format!("window.__setProgress({pct},{t},{d});");
                    let _ = webview.evaluate_script(&js);
                }
                UserEvent::Error { title, detail } => {
                    let t = serde_json::to_string(&title).unwrap_or_else(|_| "\"\"".into());
                    let d = serde_json::to_string(&detail).unwrap_or_else(|_| "\"\"".into());
                    let js = format!("window.__setError({t},{d});");
                    let _ = webview.evaluate_script(&js);
                }
                UserEvent::Finished { .. } => {
                    let _ = webview.evaluate_script("window.__setFinished();");
                }
                UserEvent::ExitNow => {
                    *control_flow = ControlFlow::Exit;
                }
            },
            _ => {}
        }
    });
}