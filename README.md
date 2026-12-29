<div align="center">

# Taktix 4K MANIA

**Personal osu!mania 4K training planner, `.osr` replay analyzer & 4K beatmap finder for `osu!lazer`.**

[![Release](https://img.shields.io/github/v/release/Xkertix/taktix-4k-mania?style=for-the-badge&color=f472b6&labelColor=1b162d&label=Release)](https://github.com/Xkertix/taktix-4k-mania/releases/latest)
[![Platform](https://img.shields.io/badge/Platform-Windows%2010%2F11-818cf8?style=for-the-badge&labelColor=1b162d)](https://github.com/Xkertix/taktix-4k-mania/releases/latest)
[![Mode](https://img.shields.io/badge/osu!mania-4K%20%C2%B7%20lazer-a855f7?style=for-the-badge&labelColor=1b162d)](#features)
[![Language](https://img.shields.io/badge/UI-PL%20%2F%20EN-38bdf8?style=for-the-badge&labelColor=1b162d)](#features)
[![Built With](https://img.shields.io/badge/Tauri%20v2-Rust%20%2B%20React-2dd4bf?style=for-the-badge&labelColor=1b162d)](#tech-stack)

<br />

<a href="https://github.com/Xkertix/taktix-4k-mania/releases/latest">
  <img src="https://img.shields.io/badge/Download%20Latest%20Installer-v0.9.5-ec4899?style=for-the-badge&logo=windows&logoColor=white&labelColor=1b162d" alt="Download Latest Installer" />
</a>

[Screenshots](#screenshots) · [Features](#features) · [Installation](#installation) · [First Launch](#first-launch) · [Privacy](#privacy--anti-inflation) · [Tech Stack](#tech-stack)

</div>

---

## Screenshots

<div align="center">

<img width="100%" alt="Taktix 4K MANIA — Warm-up & Profile" src="docs/screenshots/warmup-hero.jpg" />

<br /><br />

<table>
  <tr>
    <td width="50%" align="center">
      <img width="100%" alt="Training — Daily full session" src="docs/screenshots/train-session.jpg" />
      <br /><sub><b>Training</b> — Daily focus rotation, adaptive Dan &amp; Style Mix Bars</sub>
    </td>
    <td width="50%" align="center">
      <img width="100%" alt="Push & PP — PP Farm" src="docs/screenshots/pp-farm.jpg" />
      <br /><sub><b>PP Farm</b> — Current Form / Top 100, ΔPP &amp; comfort windows</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img width="100%" alt="Replay Diagnostics (.osr)" src="docs/screenshots/replay-diagnostics.jpg" />
      <br /><sub><b>Replay Diagnostics</b> — Timing offset, K1–K4 accuracy, stamina &amp; LN</sub>
    </td>
    <td width="50%" align="center">
      <img width="100%" alt="Discover 4K maps" src="docs/screenshots/discover.jpg" />
      <br /><sub><b>Discover</b> — Multi-style filtering, density waves &amp; audio previews</sub>
    </td>
  </tr>
</table>

<br />

<img width="720" alt="Map Details Modal — sibling 4K diffs, 7x MSD & PP" src="docs/screenshots/map-details-modal.jpg" />
<br /><sub><b>Map Details Modal</b> — 2-column sibling 4K diff switcher, 7× MSD breakdown, live rate switching &amp; PP</sub>

</div>

---

## Features

| Area | What it does |
| --- | --- |
| **Warm-up** | 3-stage ramp-up matched to your comfort SR (clean Stage 1 without LN) with live progress gates and per-skill badges (`JS`, `HS`, `STREAM`, `TECH`, `CJ`, `LN`). |
| **Training** | Daily full session (`FOCUS` → `PUSH` → `FINISHER`) with focus rotation, 14-day beatmapset deduplication, adaptive per-skill Dan progression, and strict session timestamp tracking (`created_at`). |
| **Map Details Modal** | Click anywhere on a map card to inspect cover art, 2-column sibling 4K difficulty switcher, `DAN EST.`, `OVERALL` + all 7 MSD values, `PP` (`95/97/98/99%`), live rate switching (`0.75×` / `1.00×` / `1.50×`), note density chart, and your local score history. |
| **Style Mix Bars** | Multi-color 3px proportion bar with percentage breakdown (e.g. `JS 44% · Stam 38% · Tech 11%`) powered by real `msd_json` ratings with smart fallback when unavailable. |
| **PP Farm & Records** | *Current Form* and *Top 100 Records* with *Chill / Normal / Tryhard*, balanced Rice/LN recommendations, `ΔPP` replacement estimates, and `Only new (unplayed)` filtering. |
| **Dans Browser** | Built-in `mania-tracker` / `dan-calc` & `MinaCalc` ratings with a consistent `45%` Rice/LN split and filterable difficulty tiers. |
| **Replay Diagnostics (`.osr`)** | Background analysis of the last 30 days — early/late offset, stamina drop on longer charts, LN press vs release timing, and denoised `<90%` / pause filtering — fed directly into Training. |
| **Discovery & Tools** | *Discover*, *Weekly New* (`7d` / `14d`), *Push* (`1.00×`), *Rate Adjust*, *Lucky Map*, *Similar Maps*, *Before → Now* compare, *Queue & Search* with audio previews and live `NEW → Downloaded → Cleared` badges. |

---

## Installation

1. Download **`taktix-installer-0.9.5.exe`** from the [**Latest Release**](https://github.com/Xkertix/taktix-4k-mania/releases/latest).
2. Run the installer — it installs locally for your Windows user (`%LOCALAPPDATA%\Taktix 4K MANIA`) and preserves your scores, cache, and settings across updates.
3. The 4K map catalog (`catalog_4k.json.gz`) is downloaded and updated automatically in the background.

<details>
<summary><b>Release files & auto-updates</b></summary>

- `taktix-installer-X.Y.Z.exe` — recommended standalone dark installer.
- `SHA256SUMS.txt` — SHA-256 checksums for verifying downloaded binaries.
- `catalog_4k.json.gz` — prebuilt 4K beatmap catalog fetched automatically by the app.
- In-app updates (from `v0.8.0+`) download the installer, verify its SHA-256 checksum, close the app, install silently, and relaunch automatically.

</details>

---

## First Launch

1. Click **Connect with osu!** for 1-click OAuth via your browser *(manual **Client ID / Client Secret** entry is still available as an optional fallback)*.
2. Let the app scan your local **`osu!lazer`** library and sync your recent/best 4K scores.
3. All keys, OAuth tokens, and SQLite data stay **locally on your PC**.

---

## Privacy & Anti-Inflation

- **Local-first storage:** no third-party tracking; OAuth credentials and `taktix_4k_mania.db` remain local. See [`SECURITY.md`](SECURITY.md) for details.
- **Play-friendly background usage:** automatically pauses CSS animations, heavy blurs, and polling when unfocused or hidden during `osu!lazer` gameplay.
- **Anti-inflation filters:** excludes failed/incomplete plays, paused replays from diagnostics, excessive-miss passes from upward difficulty bumps, and non-representative mods (`NF`, `EZ`, `NR`, `HO`, `DA`, `AT`, `CN`, `RX`, `AP`, `WD`, `WU`).

---

## Tech Stack

<p>
  <img src="https://img.shields.io/badge/Tauri-v2-24C8DB?style=flat-square&logo=tauri&logoColor=white&labelColor=1b162d" alt="Tauri v2" />
  <img src="https://img.shields.io/badge/Rust-Backend%20%26%20Installer-f97316?style=flat-square&logo=rust&logoColor=white&labelColor=1b162d" alt="Rust" />
  <img src="https://img.shields.io/badge/React-TypeScript-61DAFB?style=flat-square&logo=react&logoColor=black&labelColor=1b162d" alt="React + TypeScript" />
  <img src="https://img.shields.io/badge/SQLite-Local%20DB-38bdf8?style=flat-square&logo=sqlite&logoColor=white&labelColor=1b162d" alt="SQLite" />
  <img src="https://img.shields.io/badge/rosu--pp-4.0-c084fc?style=flat-square&labelColor=1b162d" alt="rosu-pp" />
</p>

Built with **Tauri v2**, **Rust**, **React / TypeScript**, **Vite**, **SQLite** (`rusqlite`), **rosu-pp**, and a standalone Rust installer wrapper (`tao` + `wry` over silent NSIS).

---

## Contact & Feedback

Found a bug, have a feature idea, or want to share feedback? Reach out on Discord or open a GitHub Issue:

<p>
  <img src="https://img.shields.io/badge/Discord-xkertix__-5865F2?style=flat-square&logo=discord&logoColor=white&labelColor=1b162d" alt="Discord: xkertix_" />
</p>

- **Discord:** `xkertix_`
- **Issues:** [github.com/Xkertix/taktix-4k-mania/issues](https://github.com/Xkertix/taktix-4k-mania/issues)

---
## License & Third-Party Notices

The source code of **Taktix 4K MANIA** is publicly viewable in this repository, **all rights reserved** (no open-source license is granted for the application code itself).

This project uses algorithms licensed under the **MIT License** from:
- [`aleju03/mania-tracker`](https://github.com/aleju03/mania-tracker) (`dan-calc`, `prism`)
- [`LeoBlackMT/osumania_map_analyser`](https://github.com/LeoBlackMT/osumania_map_analyser)
- [`etternagame/etterna`](https://github.com/etternagame/etterna) (`MinaCalc`)

Full license texts are available inside the app and in [`THIRD_PARTY_NOTICES.txt`](THIRD_PARTY_NOTICES.txt).
