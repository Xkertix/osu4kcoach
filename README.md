# osu!mania 4K Coach

Personal coach, training planner, `.osr` replay analyzer and 4K beatmap finder for **osu!lazer** (Windows, PL/EN).

**[Download latest release (v0.8.2)](https://github.com/Xkertix/osu4kcoach/releases/latest)**

## Screenshots
<img width="1919" height="1079" alt="image" src="https://github.com/user-attachments/assets/0eb00c63-0ce4-4bcb-9cc9-862ec0045353" />
<img width="1919" height="1079" alt="image" src="https://github.com/user-attachments/assets/2e4a4443-05f9-45e7-9ba7-24aaded6064b" />
<img width="1489" height="904" alt="image" src="https://github.com/user-attachments/assets/8ab15d31-649d-4ccc-87b2-b4cda8bc287f" />
<img width="1919" height="1079" alt="image" src="https://github.com/user-attachments/assets/26a095bb-0521-4c80-a2d2-44c749215e95" />
<img width="1919" height="1079" alt="image" src="https://github.com/user-attachments/assets/86864e5d-0a95-41b3-ad3f-ae8937349959" />


## Installation
Download **`osu4kcoach-installer.exe`** from the latest release.
- Installs locally for the current user (`%LOCALAPPDATA%\osu!mania 4K Coach`) and preserves your scores and settings across updates.
- From **v0.8.0** onward, in-app updates download `osu4kcoach-installer.exe`, close the app, install silently, and automatically launch the new version.
- The classic `osu.mania.4K.Coach_*_x64-setup.exe` is also attached to releases for upgrading from older versions (`<= v0.7.5`).
- The 4K map catalog (`catalog_4k.json.gz`) is downloaded and updated automatically in the background.

## First launch
Click **Connect with osu!** (1-click OAuth via browser). Manual **Client ID / Client Secret** entry is still available as an optional fallback. Keys and tokens stay locally on your PC.

## Features
- **Warm-up** — 3-stage ramp-up matched to your comfort SR (clean Stage 1 without LN) plus per-skill indicators (`TECH`, `STAMINA`, `SPEED`, `CJ`, `LN`).
- **Training** — daily full session with focus rotation, 14-day beatmapset deduplication, adaptive per-skill Dan progression, and per-skill ceilings in Push.
- **Replay Diagnostics (`.osr`)** — background analysis of the last 30 days (early/late offset, stamina drop on longer maps, LN press vs release timing, denoised `<90%`, pause and incomplete-play filtering) fed directly into Training.
- **PP Farm & Records** — *Current Form* / *Top 100 Records* with *Chill / Normal / Tryhard*, balanced Rice/LN recommendations, and visible Dan buffer range.
- **Dans Browser** — built-in `mania-tracker` / `dan-calc` & `MinaCalc` ratings with a consistent `45%` Rice/LN split.
- **Discovery & Tools** — Discover, Weekly New (`7d` / `14d`), Push (`1.00x`), Rate Adjust, Lucky Map, Similar Maps, Queue & Search with audio previews and live `NEW → Downloaded → Cleared` badges.
- **Play-friendly background usage** — pauses CSS animations, heavy blurs, and background polling automatically while unfocused or hidden during osu!lazer gameplay.
- **Anti-inflation filters** — excludes failed/incomplete plays, paused replays from diagnostics, excessive-miss passes from upward difficulty bumps, and non-representative mods (`NF`, `EZ`, `NR`, `HO`, `DA`, `AT`, `CN`, `RX`, `AP`, `WD`, `WU`).

## Stack
Tauri v2 · Rust · React / TypeScript · SQLite · standalone Rust installer (`tao` + `wry` wrapping silent NSIS)

## License & Third-Party Notices
The source code of **osu!mania 4K Coach** is publicly viewable in this repository, **all rights reserved** (no open-source license is granted for the application code itself).

This project uses algorithms licensed under the **MIT License** from:
- `aleju03/mania-tracker` (`dan-calc`, `prism`)
- `LeoBlackMT/osumania_map_analyser`
- `etternagame/etterna` (`MinaCalc`)

Full license texts are available inside the app and in [`THIRD_PARTY_NOTICES.txt`](THIRD_PARTY_NOTICES.txt).
