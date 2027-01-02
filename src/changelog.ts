export interface ChangelogEntry {
  version: string;
  date: string;
  titlePl: string;
  titleEn: string;
  itemsPl: string[];
  itemsEn: string[];
}

export const LAST_SEEN_VERSION_KEY = "taktix_last_seen_version";
export const RELEASES_URL = "https://github.com/Xkertix/taktix-4k-mania/releases";

export const CHANGELOG_ENTRIES: ChangelogEntry[] = [
  {
    version: "0.9.9",
    date: "2027-01-02",
    titlePl: "Dokładny Dan/SR na rate'ach, atomowy zapis i poprawki trenera",
    titleEn: "Exact rate Dan/SR, atomic saves & coach accuracy fixes",
    itemsPl: [
      "Usunięto przybliżenie +0.055 Dan dla rate'ów != 100% — Trening, Odkrywaj, Push i PP Farm liczą dokładny Dan/SR z cache lub lokalnego pliku .osu (a w razie braku oznaczają wynik prefiksem ~ lub pomijają go).",
      "Wyrównano progi RC na skali acc_305 (95.50%) i domknięto filtrowanie modów dyskwalifikujących (NF/EZ/HO itp.) w rekomendacjach, Rozgrzewce i Postępie.",
      "Nowy atomowy zapis plików JSON z automatyczną kopią .corrupt-* chroni historię sesji i adaptacji przed uszkodzeniem przy nagłym zamknięciu.",
      "Lepsza rotacja Auto, pomijanie ręcznie odrzuconych map, poprawna obsługa zmiany dnia (z odroczonym rozliczeniem offline) oraz reakcja na >=3 porażki na jednej mapie w sesji.",
      "Rozgrzewka Stage 3 nie nakłada już rate'ów na mapy już oznaczone rate'em (w tym wolniejsze <1.00×); dodano dokładne etykiety rate'ów na kartach, utrzymywanie stanu zakładki Trening oraz czytelną obsługę błędu w „Przed → Teraz”.",
    ],
    itemsEn: [
      "Removed the +0.055 Dan fallback for rate_pct != 100% — Train, Discover, Push, and PP Farm now use exact cached or lazily computed .osu Dan/SR (explicitly prefixing rare fallbacks with ~).",
      "Aligned RC pass thresholds to acc_305 (95.50%) and enforced disqualifying mod filtering (NF/EZ/HO, etc.) consistently across recommendations, Warm-up, and Progress.",
      "Added atomic JSON writes with automatic .corrupt-* backups to protect session and adaptive training files from truncation on abrupt shutdown.",
      "Improved Auto focus rotation, respected manually dismissed maps, handled day changes cleanly (with deferred offline settlement), and adjusted skill rating on >=3 fails on the same session map.",
      "Warm-up Stage 3 now blocks stacking rates onto already-rated maps (including <1.00×); fixed non-standard rate badges, kept the Train tab mounted, and added proper error handling in Before → Now.",
    ],
  },
  {
    version: "0.9.8",
    date: "2027-01-01",
    titlePl: "Poprawka Push dla silnych stylów i okno „Co nowego”",
    titleEn: "Push fix for strong styles & What's New popup",
    itemsPl: [
      "Blok Push utrzymuje teraz poprawny zakres trudności powyżej Twojego komfortu również dla najmocniejszych stylów (np. Jumpstream powyżej średniego poziomu).",
      "Dodano okienko „Co nowego po aktualizacji” (dostępne też ręcznie ze stopki i Ustawień).",
      "Uzupełniono angielskie etykiety paska timingu (early / on-beat / late) w analizie powtórek.",
    ],
    itemsEn: [
      "The Push block now keeps a valid difficulty window above your comfort level even for your strongest styles (e.g. Jumpstream above your overall average).",
      "Added this offline “What's new after updating” popup (also accessible anytime from the footer and Settings).",
      "Translated the remaining timing bar labels (early / on-beat / late) in Replay Diagnostics.",
    ],
  },
  {
    version: "0.9.7",
    date: "2027-01-01",
    titlePl: "Celniejszy Fokus dnia i czystszy cooldown",
    titleEn: "More accurate Daily Focus & cleaner cooldown",
    itemsPl: [
      "Fokus dnia trzyma najpierw właściwy poziom trudności zamiast wypychać łatwe mapy przez 14-dniowy cooldown.",
      "Do cooldownu trafiają wyłącznie faktycznie zagrane lub odhaczone mapy — sam podgląd nowej sesji nie blokuje puli.",
      "W ciasnym oknie trudności aplikacja sięga najpierw po najdawniej użyte mapy zamiast schodzić dużo poniżej celu.",
    ],
    itemsEn: [
      "Daily Focus now prioritizes matching your target difficulty before applying the 14-day cooldown.",
      "Only played or manually checked-off maps enter the cooldown — generating a new session no longer shrinks your pool.",
      "When the pool is tight, the oldest-used maps inside your target window are picked first instead of dropping far below it.",
    ],
  },
  {
    version: "0.9.6",
    date: "2026-12-31",
    titlePl: "Analiza powtórek v3, Inspektor osi czasu i PP Farm „Pode mnie”",
    titleEn: "Replay Diagnostics v3, Timeline Inspector & personal PP Farm",
    itemsPl: [
      "Nowy Inspektor powtórki: kliknij dowolną grę, aby zobaczyć oś czasu w oknach 6 s (gęstość, celność, pauzy, bursty i K1–K4).",
      "Analiza powtórek v3 lepiej rozróżnia style, wykrywa prawdziwe serie missów i porównuje staminę na odcinkach o równej gęstości.",
      "W zakładce PP Farm pojawił się domyślny tryb „Pode mnie” obok klasycznego „Max PP”, uwzględniający Twój styl i płynność mapy.",
      "Uczciwe oznaczenie „(z 1.00×)” w oknie szczegółów mapy, gdy dla wybranego rate'u nie ma jeszcze przeliczonego rozkładu stylów.",
    ],
    itemsEn: [
      "New Replay Inspector: click any play to explore a 6-second timeline (density, accuracy, pauses, miss bursts, and K1–K4).",
      "Replay analysis v3 separates patterns more cleanly, detects multi-row miss bursts, and normalizes stamina across equal density.",
      "PP Farm now defaults to “For me” alongside classic “Max PP”, factoring in your replay profile and map smoothness.",
      "Added an honest “(from 1.00×)” note in the map details modal when exact-rate style ratings aren't cached yet.",
    ],
  },
];

function parseSemver(raw: string): [number, number, number] | null {
  const cleaned = raw.trim().replace(/^v/i, "").split(/[-+]/)[0];
  if (!cleaned) return null;
  const parts = cleaned.split(".");
  if (parts.length < 2 || parts.length > 3) return null;
  const nums = parts.map((p) => (/^\d+$/.test(p) ? Number(p) : NaN));
  if (nums.some((n) => !Number.isFinite(n) || n < 0)) return null;
  return [nums[0], nums[1], nums[2] ?? 0];
}

/**
 * Compares two semver strings (`-1` if a < b, `0` if equal/unparseable, `1` if a > b).
 */
export function compareSemver(a: string, b: string): number {
  const pa = parseSemver(a);
  const pb = parseSemver(b);
  if (!pa || !pb) return 0;
  for (let i = 0; i < 3; i++) {
    if (pa[i] < pb[i]) return -1;
    if (pa[i] > pb[i]) return 1;
  }
  return 0;
}

export interface WhatsNewDecision {
  shouldShow: boolean;
  /** Non-null when caller should silently persist this version without opening the modal (fresh install). */
  persistVersion: string | null;
}

/**
 * Decides whether to auto-open the "What's new" modal on startup:
 * - No stored version (fresh install): stay silent and store `currentVersion`.
 * - Stored version older than `currentVersion`: show modal once; persist on close.
 * - Equal or newer stored version: stay silent.
 */
export function evaluateWhatsNew(
  currentVersion: string,
  storedVersion: string | null
): WhatsNewDecision {
  const cur = currentVersion.trim();
  if (!cur) return { shouldShow: false, persistVersion: null };
  const prev = storedVersion?.trim() ?? "";
  if (!prev) {
    return { shouldShow: false, persistVersion: cur };
  }
  if (compareSemver(prev, cur) < 0) {
    return { shouldShow: true, persistVersion: null };
  }
  return { shouldShow: false, persistVersion: null };
}
