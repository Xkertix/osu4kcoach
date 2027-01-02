# Podsumowanie zmian (Etapy 1–4 + QA)

Krótki, czytelny opis wszystkiego, co zmieniliśmy w aplikacji **taktix-4k-mania (`v0.9.5`)** bez zmiany surowych danych `player_scores` i bez ruszania biblioteki `src/vendor/replay-judge/mania-replay-judgement.ts`.

---

## 1. Co dokładnie zmieniliśmy

- **Tło aplikacji (`src/styles.css`):**
  - Wydzielono `#root { min-height: 100%; background: transparent; }`, dodano ciemne, czytelne style `.rdiag-*` dla nowego panelu diagnostyki powtórek i rozwijanego inspektora osi czasu.

- **Bezpieczniejsza adaptacja w `Treningu` (`practice_plan.rs`):**
  - Jednolity limit `ADAPT_MAX_ABS = 0.25` Dan (wcześniej potrafiła się rozjechać nawet do ok. `-0.60 / +0.98`).
  - Wykładnicze wygaszanie starych korekt (czas połowicznego zaniku `14` dni), żeby pojedynczy słabszy tydzień nie ciągnął poziomu w nieskończoność.
  - Migracja `adaptive_training.json` do `schema_version = 2` (kopia zapasowa `adaptive_training.v1.bak`).
  - Wagi MSD i przypisywanie błędów liczone tylko dla **dokładnej** pary `(beatmap_id, rate_pct)` z `dan_estimates_cache`, z osobną krzywą dla map LN (`ln_ratio >= 0.25`).
  - Naprawiony potencjalny deadlock `db.conn.lock()` w `load_replay_analyzer_cue`.

- **Silnik analizy powtórek `v3` (`replaySegmentMetrics.ts`, `replayAnalyzerWorker.ts`, `replay_diag.rs`, `db.rs`):**
  - Każda powtórka jest dzielona na **6-sekundowe okna** czasu rzeczywistego (z oznaczeniem pauz/przerw, NPS i dominującego patternu).
  - **Skalibrowany `speedjack`:** liczy wyłącznie realne powtórzenia tej samej kolumny w singlach (`<= 185 ms`), bez mylenia akordów CJ ani 1/2-beat anchorów w JS/Stream.
  - **Skalibrowane `miss_bursts`:** wymagają co najmniej 2 różnych rzędów czasowych (`> 12 ms` tolerancji) i rozpiętości `>= 45 ms`, więc pojedynczy puszczony akord 3–4K nie jest liczony jako burst.
  - **Równa gęstość dla staminy:** porównuje końcowe okna (`>= 55%` długości) z wczesnymi (`<= 50%`) o podobnym NPS (`±15%`), oddzielając realne zmęczenie od diffspike'a.
  - **Szczegóły LN i kolumn:** podział na `early` / `late bad`, krótkie (`<= 250 ms`) vs długie (`> 250 ms`) holdy oraz offset, mediana, rozrzut i zbędne kliknięcia osobno dla `K1–K4`.
  - **Waga trudności i dnia zmęczenia (`Etap 4`):** błędy na grubym pushu nie psują statystyk stylu, a gry z „luźnego dnia” mają obniżoną wagę przy liczeniu ważonych burstów i priorytetów (z zachowaniem surowej liczby burstów do podglądu).

- **Nowy panel diagnostyki + Inspector osi czasu (`ReplayDiagnosticsPanel.tsx`, `ReplayInspector.tsx`):**
  - Kafelki „Diagnoza trenera”, 4 karty KPI (Timing z paskiem wcz./w punkt/póź., Stamina na równej gęstości, LN Release early/late bad, Palce K1–K4).
  - Tabela **„Gdzie tracisz punkty?”** (w tym wypełniony wiersz `Stamina`), posortowana wg **ważonych burstów / 100 okien 6s**, z filtrem listy gier po kliknięciu patternu.
  - Klikalny **Inspector** dla każdej powtórki: wykres SVG osi czasu 6s (NPS w kolorze patternu, linia `Acc%`, pauzy, czerwone markery burstów z tooltipem, K1–K4, LN, lista burstów).
  - Małe badge kontekstu trudności (`push +X.X`, `łatwa`, `luźny dzień` — bez badge'a w zakresie) i informacja o wadze w Inspektorze/tooltipie.
  - Poprawione stare etykiety `v2` → `v3` w komunikatach UI.

- **Spójność plakietki stylu i dokładnego rate'u (`Etap 4`):**
  - `dan_engine.rs`: gdy `dan_estimates_cache.primary_tile = "jack"`, ale co najmniej 2 inne skille (bez jacka) biją `max(CJ, SJ)` o `> 1.0` przy różnicy `> 2.5` do lidera, mapa nie dostaje już mylącego badge'a `CJ` (np. `edamame`).
  - `insights.rs`: w `Postęp` / `Przed → Teraz` / historii prób wyświetlamy dokładny `rate_pct` z dopasowanego `.osr` (po `online_id`) zamiast domyślnego `1.50x` z API — bez modyfikowania tabeli `player_scores`.

- **Tryb `Pode mnie` w `Push & PP → PP Farm` (`replay_diag.rs`, `pp_push.rs`, `lib.rs`, `App.tsx`, `MapDetailsModal.tsx`):**
  - Dodano przełącznik **`Pode mnie`** (domyślny, `rank_mode = "personal"`) | **`Max PP`** (`rank_mode = "max_pp"` = dotychczasowy `rank_score` i balansowanie rodzin bez zmian).
  - Read-only helper `replay_diag::load_personal_fit_profile` wczytuje z ostatnich `30` dni ważone trudnością `bursts_per_100_windows` (z `compute_family_base_comfort_dan`), `avg_windows_acc` oraz sygnał `ln_release_issue` — ściśle ograniczony `db.conn.lock()`.
  - `replay_fit_mult` (`[0.60, 1.30]`): bonus za czyste style gracza (niskie `bursts/100` + wysoki komfort/acc); delikatna kara za style z wysokimi `bursts/100` i `ln_release_issue` (dla `ln_ratio >= 0.25`) wyłącznie przy `style_filter == "all"`. Przy `replay_fit_mult >= 1.12` na karcie pojawia się dyskretny badge **`Pod Twój skill`**.
  - `comfort_smoothness_mult`: kara za ekstremalne kolce gęstości (`max_nps / p50_nps > 2.2`, np. `all 2s` `2.58×` → `~×0.78`) oraz za brak dokładnego wpisu `dan_estimates_cache` dla danego `rate_pct` (`×0.85`). W trybie `personal` wyłączony jest wymuszony przeplatacz `RC`/`LN`, a `App.tsx` zachowuje ścisłą kolejność z backendu.
  - Dwa fixy z audytu: filtr `Styl` w `pp_push.rs` uwzględnia `resolve_display_style` z `dan_estimates_cache`, a `MapDetailsModal.tsx` dopisuje `(z 1.00×)` przy `ROZKŁAD STYLÓW`, gdy dla wybranego rate'a brak MSD i używany jest fallback `1.00×`.

- **Fix priorytetu trudności i cooldownu w `Fokus dnia` (`practice_plan.rs`, lokalnie bez commita/pusha):**
  - W `pick_weakness_with_related_ids` / `pick_fs_budget_core` odwrócono kolejność: najpierw ciasne okno (`w = 0.00`, potem `w = 0.30`, `max_ln = 28%`) z pełnym cooldownem 14d, potem **poluzowanie cooldownu** w tym samym oknie `w <= 0.30` (z sortowaniem po najstarszym timestampie z `recent_fs_beatmapsets`, bez powtórki bieżącej sesji), a dopiero na końcu `w = 1.05 / 1.75`.
  - W `record_adaptive_from_fs` / `get_or_build_full_session_inner` do `recent_fs_beatmapsets` trafiają już wyłącznie faktycznie zagrane lub ręcznie ukończone mapy (nie wszystkie kliknięte przez `+ Nowa sesja`), a `force == true` wyklucza poprzednią dzisiejszą sesję tylko przez lokalne `used_cur`.
  - Testy: dodano 2 nowe testy unit (`focus_prefers_oldest_cooldown_in_tight_window_over_easy_map_and_blocks_ln34`, `recent_fs_cooldown_records_only_played_or_manual_done_maps`); **`cargo test --offline --lib` (87/87)** i **`cargo check --offline --bin taktix-4k-mania` (0 warningów)**.

---

## 2. Wszystkie najważniejsze progi w jednej tabelce

| Parametr / próg | Wartość | Co oznacza |
| --- | --- | --- |
| `CURRENT_ANALYZER_VERSION` | `3` | Aktualna wersja silnika analizy powtórek |
| `ADAPT_MAX_ABS` | `±0.25 Dan` | Twardy limit przesunięcia adaptacyjnego na styl |
| `ADAPT_HALF_LIFE_DAYS` | `14 dni` | Czas połowicznego wygaszania starych korekt adaptacji |
| `LN_ISSUE_MIN_RATIO` | `0.25` (25%) | Próg map LN dla osobnej krzywej Dan, wag i analizy LN Release |
| `STAMINA_NORM_NPS_TOL` | `±15%` | Tolerancja podobnej gęstości (NPS) między wczesnym a późnym oknem |
| `STAMINA_NORM_MIN_ELAPSED_RATIO` | `0.55` (55%) | Od którego momentu mapy okna traktowane są jako „późne” |
| `STAMINA_NORM_DROP_ACC_THRESHOLD` | `-1.2%` | Spadek acc na równej gęstości oznaczany jako spadek staminy |
| `MASH_SOFT_WARN_PCT` | `0.50%` | Lekki sygnał zbędnych tapów (`soft`) |
| `MASH_UNMATCHED_PCT_THRESHOLD` | `0.85%` | Twardy próg mashingu (`hard`) |
| `MASH_PANIC_SEG_MIN_TAPS / RATIO` | `>= 3` i `>= 2.5%` | Lokalne okno paniki w segmencie 6s bez pauzy |
| `speedjack` (w oknie 6s) | `<= 185 ms` | Maks. realny odstęp powtórzeń tej samej kolumny w singlach |
| `miss_burst` | `>= 2` rzędy (`>12 ms`), `>= 45 ms` | Minimalny rozkład czasowy, by seria missów była burstem |
| `difficulty_weight` — w zakresie | `1.00` | Gdy `-0.5 <= map_dan - base_dan <= +0.5` |
| `difficulty_weight` — push | `1.00 → 0.35` | Liniowo od `+0.5` do `+1.3+ Dan` powyżej `base_dan` |
| `difficulty_weight` — łatwa | `0.90` | Gdy `gap < -0.5` w normalny dzień |
| `difficulty_weight` — luźny dzień | `0.40` | Gdy `gap < -0.5` i `>= 3` gry miały śr. acc `>= 1.0%` poniżej średniej 30d rodziny |
| Brak dokładnego rate w `dan_estimates_cache` | `1.00` | Neutralna waga bez zgadywania z innego rate'u |

---

## 3. Ewentualne drobiazgi na przyszłość („kiedyś”)

- **Głębsze rozbicie `player_scores` dla custom rate:** obecnie widok `Postęp` / `Przed → Teraz` pokazuje dokładny `rate_pct` z `.osr` (np. `1.16x` dla `QiXiN MAdN3ss 2153`), ale sama tabela `player_scores` i przeliczenia API w `osu_api.rs` pozostają nietknięte. Gdyby kiedyś była potrzeba synchronizacji rate'u również dla starych wyników bez pliku `.osr`, wymagałoby to rozszerzenia parsera modów / cache API.
- **Dodatkowe dostrajanie etykiet hybryd:** jeśli pojawi się konkretna mapa z pogranicza `jack` vs `tech/js`, można sprawdzić ją w `dan_engine.rs` i dopisać przypadek testowy.
- **Ewentualne porządki stylowe:** rozbicie dużego chunku JS (`dist/assets/index-*.js` ~539 kB) przez code-splitting w Vite.

---

## 4. Krótka checklista sprawdzenia aplikacji

1. Uruchom aplikację (`npm run tauri dev`) i wejdź w **Postęp → Diagnostyka powtórek**:
   - Badge u góry powinien pokazywać `v3: 305/305 gier` (lub bieżącą liczbę wszystkich gier).
   - Przy grach mocno powyżej lub poniżej Twojego Dan powinny pojawić się badge'e `push +X.X` / `łatwa` / `luźny dzień` (w zakresie — brak badge'a).
   - Wiersz **Stamina** w tabeli „Gdzie tracisz punkty?” powinien pokazywać liczbę równych map, medianę i procent spadków.
2. Kliknij dowolną grę, żeby otworzyć **Inspector**:
   - Wykres 6s powinien wyświetlać słupki NPS, białą linię `Acc%`, czerwone markery burstów oraz tooltip z `miss · bad · zbędny tap` i ewentualną wagą trudności.
3. Wejdź w **Trening**:
   - Sprawdź, że mapy typu `edamame` nie mają mylącego badge'a `CJ` (są spójne z `Style Mix`).
   - Zobacz pasek wskazówek z powtórek i priorytety stylów (bez sztucznych skoków adaptacji).
4. Wejdź w **Postęp → Przed → Teraz**:
   - Dla `QiXiN MAdN3ss 2153` wynik z dopasowanym replayem `.osr` powinien wyświetlać `1.16x` zamiast `1.50x`.
