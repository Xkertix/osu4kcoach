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
  <img src="https://img.shields.io/badge/Download%20Latest%20Installer-v0.9.9-ec4899?style=for-the-badge&logo=windows&logoColor=white&labelColor=1b162d" alt="Download Latest Installer" />
</a>

[Screenshots](#screenshots) · [Features](#features) · [Installation](#installation) · [First Launch](#first-launch) · [Privacy](#privacy--anti-inflation) · [Tech Stack](#tech-stack)

</div>

---

## Screenshots

<div align="center">

<img width="100%" alt="Taktix 4K MANIA — Warm-up & Profile" src="docs/screenshots/warmup-hero.jpg" />
<br /><sub><b>Warm-up &amp; Profile</b> — Comfort SR/Dan overview, 8-style profile bars, Stage 1–3 progress gates &amp; live accuracy checks</sub>

<br /><br />

<table>
  <tr>
    <td width="50%" align="center">
      <img width="100%" alt="Training — Daily full session" src="docs/screenshots/train-session.jpg" />
      <br /><sub><b>Training</b> — Daily Focus → Push → Finisher, ±0.25 Dan cap &amp; Style Mix Bars</sub>
    </td>
    <td width="50%" align="center">
      <img width="100%" alt="Push & PP — PP Farm" src="docs/screenshots/pp-farm.jpg" />
      <br /><sub><b>PP Farm</b> — For me / Max PP, Current Form / Top 100 &amp; ΔPP</sub>
    </td>
  </tr>
  <tr>
    <td width="50%" align="center">
      <img width="100%" alt="Replay Diagnostics (.osr)" src="docs/screenshots/replay-diagnostics.jpg" />
      <br /><sub><b>Replay Diagnostics v3</b> — 6s windows, miss bursts, K1–K4 &amp; Replay Inspector</sub>
    </td>
    <td width="50%" align="center">
      <img width="100%" alt="Discover 4K maps" src="docs/screenshots/discover.jpg" />
      <br /><sub><b>Discover</b> — Multi-style filtering, density waves &amp; audio previews</sub>
    </td>
  </tr>
</table>

<br />

<img width="100%" alt="Replay Inspector — 6s window timeline SVG" src="docs/screenshots/replay-inspector.jpg" />
<br /><sub><b>Replay Inspector</b> — Interactive 6s window timeline (NPS by pattern, Acc%, equal-density stamina, push weight, miss bursts &amp; K1–K4)</sub>

<br /><br />

<img width="720" alt="Map Details Modal — sibling 4K diffs, 7x MSD & PP" src="docs/screenshots/map-details-modal.jpg" />
<br /><sub><b>Map Details Modal</b> — 2-column sibling 4K diff switcher, 7× MSD breakdown, live rate switching, <code>(from 1.00×)</code> fallback &amp; PP</sub>

</div>

---

## Features

| Area | What it does |
| --- | --- |
| **Warm-up** | 3-stage ramp-up matched to your comfort SR (low-LN Stage 1: `<25%` LN, no CJ or stamina traps) with live progress gates and per-skill badges (`JS`, `HS`, `STREAM`, `TECH`, `CJ`, `LN`). |
| **Training** | Daily full session (`FOCUS` → `PUSH` → `FINISHER`) with focus rotation, 14-day beatmapset deduplication, strict session timestamp tracking (`created_at`), unified **`±0.25 Dan`** adaptive form cap with **14-day exponential decay**, exact-rate MSD component weighting, dedicated LN baseline (`>=25%` LN), mashing/panic upward-bump brake, and improved style resolution (no false `CJ` tag when non-jack skills dominate). |
| **Map Details Modal** | Click anywhere on a map card to inspect cover art, 2-column sibling 4K difficulty switcher, `DAN EST.`, `OVERALL` + all 7 MSD values, `PP` (`95/97/98/99%`), live rate switching (`0.75×` / `1.00×` / `1.50×`), honest **`(from 1.00×)`** fallback note when exact-rate MSD isn't cached yet, note density chart, and your local score history. |
| **Style Mix Bars** | Multi-color 3px proportion bar with percentage breakdown (e.g. `JS 44% · Stam 38% · Tech 11%`) powered by real `msd_json` ratings with smart fallback when unavailable. |
| **PP Farm & Records** | *Current Form* and *Top 100* with **`For me`** *(personal fit, default — powered by 30d difficulty-weighted v3 replay diagnostics plus density-spike and missing-MSD smoothness guards)* alongside classic **`Max PP`**, `ΔPP` replacement estimates, resolved-style filtering, and `Unplayed only` filtering. |
| **Dans Browser** | Built-in `mania-tracker` / `dan-calc` & `MinaCalc` ratings with a consistent `45%` Rice/LN split and filterable difficulty tiers. |
| **Replay Diagnostics (`.osr`) v3** | `30d / 90d / All` filtering, 6-second real-time window slicing, per-window pattern classification (`Stream / JS / HS / CJ / Speedjack / Tech / LN`), multi-row miss-burst detection (`>=2` rows), equal-density stamina normalization (diffspike-proof), LN `early` vs `late` & short vs long hold analysis, full `K1–K4` metrics (`acc / miss / offset / std / unmatched`), difficulty & fatigue-day weighting (`push` / `easy` / `fatigue`), background auto-reanalysis, and the clickable **Replay Inspector** SVG timeline. |
| **Progress / Before → Now** | Weekly trends and attempt comparisons with read-only exact `.osr` rate override when the API omits `speed_change` (without mutating `player_scores`). |
| **Discovery & Tools** | *Discover* (`Only new (unplayed)`), *New* (`7d` / `14d`), *Push (new)* (`1.00×`), *Rate Adjust*, *Lucky Map*, *Similar Maps*, and *Search & Queue* with audio previews and live `NEW → Downloaded → Cleared` badges. |

---

## Installation

1. Download **`taktix-installer-0.9.9.exe`** from the [**Latest Release**](https://github.com/Xkertix/taktix-4k-mania/releases/latest).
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

1. Click **Connect with osu! (1 click)** for OAuth via your browser *(manual **Client ID / Client Secret** entry is still available as an optional fallback)*.
2. Let the app scan your local **`osu!lazer`** library and sync your recent/best 4K scores.
3. All keys, OAuth tokens, and SQLite data stay **locally on your PC**.

---

## Privacy & Anti-Inflation

- **Local-first storage:** no third-party tracking; OAuth credentials and `taktix_4k_mania.db` remain local. See [`SECURITY.md`](SECURITY.md) for details.
- **Play-friendly background usage:** automatically pauses CSS animations, heavy blurs, and polling when unfocused or hidden during `osu!lazer` gameplay.
- **Anti-inflation & denoising filters:** excludes failed/incomplete plays, `<90%` / paused replays from diagnostics, excessive-miss passes and mashing/panic windows from upward difficulty bumps, clamps adaptive form within **`±0.25 Dan`** (14-day exponential decay), down-weights over-reach `push` / `fatigue` days and diffspikes (equal-density stamina check + multi-row miss bursts `>=2` rows), never mutates raw `player_scores` (read-only `.osr` rate overrides only), and ignores non-representative mods (`NF`, `EZ`, `NR`, `HO`, `DA`, `AT`, `CN`, `RX`, `AP`, `WD`, `WU`).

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
