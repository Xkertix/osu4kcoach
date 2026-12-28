import React, { createContext, useCallback, useContext, useMemo, useState } from "react";

export type Language = "pl" | "en";

const STORAGE_KEY = "app_language";

function readInitialLanguage(): Language {
  try {
    const saved = window.localStorage.getItem(STORAGE_KEY);
    if (saved === "en" || saved === "pl") return saved;
  } catch {
    // ignore storage errors
  }
  return "pl";
}

export const translations = {
  pl: {
    langNamePl: "Polski",
    langNameEn: "English",
    languageLabel: "Język / Language",

    // Tabs & topbar
    tabWarmup: "Rozgrzewka",
    tabDiscover: "Odkrywaj",
    tabPushPp: "Push & PP",
    tabPushPpTitle: "PP Farm, Push (nowe) oraz Rate Adjust",
    tabLucky: "Lucky Map",
    tabQueue: "Szukaj i kolejka",
    searchAllMapsBtn: "Szukaj map",
    searchingAllMapsBtn: "Szukam...",
    searchAllMapsTitle: "Pobiera mapy do wszystkich zakładek (120 mapsetów z API + gracze jeśli >7 dni + najnowsze wyniki)",
    searchAllDonePrefix: "Gotowe! Pobrano łącznie",
    scanLazerLibraryTitle: "Skanuj bibliotekę osu!lazer",
    fullViewTitle: "Pełny widok",
    compactModeTitle: "Tryb kompaktowy",
    pinWindowTitle: "Przypnij okno (Always on Top)",
    settingsTitle: "Ustawienia",
    windowPinned: "Okno przypięte na wierzchu.",
    windowUnpinned: "Odpięto okno.",

    // Missing API keys & scan progress
    missingApiKeysBanner:
      "Brak kluczy osu! API v2 (Client ID / Secret). Uzupełnij je w Ustawieniach (zapis wyłącznie w backendzie).",
    setKeysBtn: "Ustaw klucze",
    configureKeysToast: "Skonfiguruj klucze osu! API w Ustawieniach.",
    shardProgressPrefix: "Shard",
    shardDownloadedPrefix: "pobrano",
    stopScanBtn: "Zatrzymaj",
    toastScanStopping: "Zatrzymywanie skanu...",

    // Start / Auth Onboarding (before login)
    onboardingSubtitle:
      "Jednorazowa konfiguracja — podłącz swoje konto osu!, aby wyszukiwać nowe mapy pod Twój aktualny poziom.",
    osuUsernameLabel: "Nick z osu!",
    osuUsernamePlaceholder: "np. TwojNick",
    clientIdLabel: "Client ID",
    clientIdPlaceholder: "np. 12345",
    clientSecretLabel: "Client Secret",
    clientSecretPlaceholder: "Wklej Client Secret",
    oauthHintToggle: "Skąd wziąć Client ID i Client Secret?",
    oauthHintStep1Prefix: "1. Zaloguj się na",
    oauthHintStep1Mid: "i wejdź w",
    oauthHintStep1Bold: "Ustawienia konta → OAuth",
    oauthHintStep1Suffix: "(na dole strony).",
    oauthHintStep2Prefix: "2. Kliknij",
    oauthHintStep2Bold: "New OAuth Application",
    oauthHintStep3Prefix: "3. Wpisz dowolną nazwę (np.",
    oauthHintStep3Em: "Mania Coach",
    oauthHintStep3Suffix: "), pole Callback URL możesz zostawić puste.",
    oauthHintStep4Prefix: "4. Skopiuj wygenerowany",
    oauthHintStep4Mid: "oraz",
    oauthHintStep4Suffix: "i wklej powyżej.",
    connecting: "Łączenie...",
    connectAndStart: "Połącz i zacznij",
    connectErrorDefault: "Nie udało się połączyć z kontem osu!.",

    // In-app Getting Started / Onboarding Banner
    guideTitle: "Jak zacząć / Pierwsze kroki",
    guideSubtitle:
      "Twoja baza map 4K jest jeszcze pusta lub bardzo mała — wykonaj te 2 kroki, aby uruchomić pełne rekomendacje:",
    guideStep1Title: "Krok 1: Zeskanuj lokalne mapy",
    guideStep1Desc:
      "Wczyta lokalne mapy 4K z osu!lazer i wyliczy Twój poziom dla stylów (TECH, STAMINA, SPEED, CJ) oraz etapy rozgrzewki.",
    guideStep1Btn: "Skanuj osu!lazer",
    guideStep2Title: "Krok 2: Pobierz mapy 4K z sieci",
    guideStep2Desc:
      "Pobierze nowe mapy 4K z osu! API dopasowane do Twojego aktualnego poziomu.",
    guideStep2Btn: "Szukaj głębiej / Pobierz mapy 4K",
    guidePpTipPrefix: "Wskazówka do PP Farm:",
    guidePpTipBody:
      "Jeśli widzisz mapy z +0.0 ΔPP, zaznacz „Tylko nowe (niegrane)”, aby pokazywać wyłącznie mapy dające realny zysk PP.",
    guideDismiss: "Rozumiem",

    // Settings modal
    settingsHeading: "Ustawienia",
    clientSecretSavedNote: "(zapisano wyłącznie w backendzie)",
    clientSecretKeepPlaceholder: "•••••••• (pozostaw puste, aby zachować obecny)",
    lazerDirLabel: "Katalog osu!lazer (opcjonalnie)",
    autoScanLazerLabel: "Automatycznie sprawdzaj bibliotekę osu!lazer w tle (przy starcie i co 10 min)",
    scanOsuLazerBtn: "Skanuj osu!lazer",
    downloadMissingTop100Btn: "Pobierz brakujące Top 100",
    refreshProfileBtn: "Odśwież profil",
    refreshScoresBtn: "Odśwież wyniki",
    refreshingScoresBtn: "Odświeżanie...",
    exportSeedPackBtn: "Eksportuj Seed Pack 4K",
    exportingSeedPackBtn: "Eksportuję Seed Pack...",
    seedPackExportedPrefix: "Wyeksportowano Seed Pack 4K:",
    resetDismissedBtn: "Resetuj pominięte",
    saveAndConnectBtn: "Zapisz i połącz",

    // Moods & Styles
    moodChill: "Luz (-0.3★)",
    moodNormal: "Normalnie",
    moodTryhard: "Tryhard (+0.25★)",
    styleAll: "Wszystkie",

    // Profile & Skill strip
    comfortLevelLabel: "Aktualny poziom komfortu",
    comfortTooltipPrefix: "Mediana ostatnich wyników >=90%",
    comfortTooltipMaps: "map",
    comfortTooltipPeak: "Szczyt",
    skillTooltipComfort: "Komfort",
    skillTooltipEstimated: "(szacowany)",

    // Warmup tab
    warmupTitle: "Rozgrzewka (etapy 1–3):",
    checking: "Sprawdzam...",
    checkNow: "Sprawdź teraz",
    resetWarmupBtn: "Resetuj rozgrzewkę",
    resettingWarmupBtn: "Resetuję...",
    warmupResetsInLabel: "Odnowienie za:",
    warmupTargetStyleTooltip: "Docelowy styl w Etapie 3",
    warmupWeakestStyle: "Etap 3: Najsłabszy styl",
    warmupStageOptionPrefix: "Etap 3:",
    warmupSmallLibNotice:
      "Mała lokalna biblioteka 4K — brakuje map w części przedziałów SR/czasu dla wszystkich 3 etapów rozgrzewki. Zeskanuj folder osu!lazer lub dociągnij mapy z sieci.",
    download4kMapsBtn: "Pobierz mapy 4K",
    warmupEmptyText:
      "Brak zindeksowanych map 4K w lokalnej bazie do ułożenia 3-etapowej rozgrzewki.",
    scanDefaultLazerBtn: "Skanuj %APPDATA%\\osu",
    refreshBtn: "Odśwież",
    stage1Title: "Etap 1 — Rozruch",
    stage2Title: "Etap 2 — Różne style",
    stage3TitlePrefix: "Etap 3 — Aktywacja",
    gateLabel: "Bramka:",
    stageDoneBadge: "Uko\u0144czone",
    stageLockedPrefix: "Zablokowany — ukończ najpierw Etap",
    stageLockedSuffix: "",
    stageLockedBtn: "Etap zablokowany",
    stageBadge: "Etap",
    goalBadge: "Cel",
    localLibraryFallback: "Lokalna biblioteka",
    bestAccLabel: "Najlepsze acc:",
    achievedAccLabel: "Uzyskane acc:",
    openInOsuBtn: "Otwórz w osu!",
    openInOsuLazerBtn: "Otwórz w osu!lazer",
    downloadingBtn: "Pobieranie...",
    densityWaveTooltip: "Podgląd gęstości nut",

    // Discover tab
    onlyNewUnplayed: "Tylko nowe (niegrane)",
    filtersBtn: "Filtry",
    deepSearchBtn: "Szukaj głębiej",
    discoverEmptyText:
      "Brak map w lokalnym cache spełniających obecne kryteria (lub wszystkie odfiltrowane jako grane).",
    deepSearchApiBtn: "Szukaj głębiej w osu! API",
    newBadge: "NOWA",
    unknownArtist: "Nieznany wykonawca",

    // FilterPanel
    filterMapStatus: "Status mapy",
    filterStatusRankedLoved: "Ranked + Loved",
    filterStatusRankedOnly: "Tylko Ranked",
    filterStatusLovedOnly: "Tylko Loved",
    filterStatusUnranked: "Unranked / Pending",
    filterStatusAll: "Wszystkie",
    filterMusicVibe: "Klimat muzyki",
    filterVibeAll: "Wszystkie",
    filterVibeElectronic: "Elektronika / Hardcore",
    filterVibeAnime: "Anime / J-pop",
    filterVibeRock: "Rock / Metal",
    filterVibeInstrumental: "Instrumental",
    filterJackSubtype: "Podtyp jacków",
    filterJackAll: "Wszystkie (Chordjack + Speedjack)",
    filterJackChord: "Chordjack",
    filterJackSpeed: "Speedjack / Minijack",
    filterBpmRange: "Zakres BPM",
    filterLengthSec: "Długość (sekundy)",
    filterLnRange: "Zakres % LN (Long Notes)",
    filterMinLnTitle: "Minimalny % LN",
    filterMaxLnTitle: "Maksymalny % LN",
    filterChordjackDensity: "Gęstość chordjacków",
    filterMinCjTitle: "Minimalna gęstość chordjacków",
    filterMaxCjTitle: "Maksymalna gęstość chordjacków",
    filterOnlyPopular:
      "Preferuj popularne / wysoko oceniane kawałki (sortuj wyżej, gdy są statystyki)",
    applyFiltersBtn: "Zastosuj filtry",

    // Push & PP tab
    subTabPpFarm: "PP Farm",
    subTabPushNew: "Push (nowe)",
    subTabRateAdjust: "Rate Adjust",
    showStaminaTraps: "Pokaż mapy stamina trap",
    stylePrefix: "Styl:",
    maxLnLabel: "Maks. % LN:",
    weakestStyleOption: "Najsłabszy styl",
    targetPpLabel: "Cel PP:",
    baseSrDtLabel: "Base SR pod DT (1.5x):",
    baseSrHtLabel: "Base SR pod HT (0.75x):",
    ppFarmEmptyText: "Brak kandydatów PP Farm w lokalnym cache dla bieżących filtrów.",
    ppFarmEmptyOnlyNewHint:
      "Włączono filtr „Tylko nowe (niegrane)”, ale wszystkie pasujące mapy z cache były już grane. Kliknij „Szukaj głębiej”, aby pobrać świeże mapy 4K.",
    deepSearchPpBtn: "Szukaj głębiej (Nomod + DT + HT)",
    pushEmptyText: "Brak rekomendacji Push / Rate Adjust dla wybranego stylu w lokalnej bazie.",
    goalLabel: "Cel",
    minPpLabel: "Min PP:",
    maxPpLabel: "Max PP:",
    ppAutoBtn: "Auto",
    ppCustomRangeTitle: "Własny zakres PP (kliknij Auto, aby wrócić do automatycznego)",
    maxDurationLabel: "Maks. długość:",
    noLimitLabel: "Bez limitu",
    mapsLimitLabel: "Ilość map:",
    ppFarmEmptyMinMax:
      "Brak map spełniających wybrane Min/Max PP przy zachowaniu ≥ 95.0% oczekiwanej celności. Obniż Min PP lub przejdź do zakładki Push.",
    ppFarmEmptyFilters:
      "Brak map spełniających aktualne filtry (spróbuj zwiększyć limit długości lub zmienić styl).",
    peerBadgeSingular: "gracz",
    peerBadgePlural: "graczy",
    peerBadgeTitle: "Grane przez graczy o podobnym poziomie w Peer Meta",
    hideMapBtn: "Ukryj tę mapę",
    toastMapHidden: "Ukryto mapę z rekomendacji.",
    toastHideMapError: "Nie udało się ukryć mapy.",
    refreshPeersBtn: "Odśwież z graczy",
    refreshingPeersBtn: "Pobieram od graczy...",
    toastPeersSynced: "Zsynchronizowano graczy:",
    toastPeersEntries: "wpisów",
    toastPeersSkippedTtl: "Dane graczy są świeże (TTL 7 dni).",
    toastPeersError: "Błąd synchronizacji rekomendacji graczy.",
    restoreHiddenMapsBtn: "Przywróć ukryte mapy",
    toastRestoredHiddenPrefix: "Przywrócono",
    toastRestoredHiddenSuffix: "ukrytych map.",

    // Queue tab & MapCard
    queueEmptyText: "Kolejka „Na później” jest pusta.",
    stopAudioPreviewTitle: "Zatrzymaj podgląd audio",
    playAudioPreviewTitle: "Odsłuchaj fragment utworu",
    previewVolumeTitle: "Głośność podglądu",
    likeMusicTitle: "Podoba mi się ten klimat muzyki — podbij podobne utwory",
    likeMusicBtn: "Dobra nuta",
    dislikeMusicTitle: "Nie mój klimat muzyczny — ogranicz podobne utwory",
    dislikeMusicBtn: "Nie mój klimat",
    removeFromQueueTitle: "Usuń z kolejki Na później",
    addToQueueTitle: "Zapisz do kolejki Na później",
    dismissMapTitle:
      "Już grałem / Pomiń (mapy unranked/graveyard bez tabeli wyników online mogą wymagać jednorazowego kliknięcia)",

    // Lucky Map tab
    luckySourceLibrary: "Z biblioteki",
    luckySourceNew: "Nowe niegrane",
    luckyChaosMode: "Tryb chaosu",
    luckyIncludeLoved: "Uwzględnij Loved",
    luckyDrawing: "Losuję...",
    luckyDrawBtn: "Wylosuj Lucky Map",
    luckyClearedFailed: "Cleared / Failed:",
    luckyWinRate: "Skuteczność:",
    luckyStreak: "Streak:",
    luckyBest: "Rekord:",
    luckyAutoCheck: "Auto-check co 10 s",
    luckyRatePaused: "(wstrzymany: 429)",
    luckyMissingKeys:
      "Brak kluczy osu! API v2 — automatyczne sprawdzanie wyników i tryb „Nowe niegrane” wymagają zapisania Client ID/Secret w backendzie.",
    luckyEmptyPrefix: "Brak aktywnego wyzwania Lucky Map. Wybierz źródło (",
    luckyEmptySuffix: ") i kliknij „Wylosuj Lucky Map”.",
    luckySourceNewBadge: "Nowa niegrana",
    luckyChances: "Szanse:",
    luckyGoalClearPrefix: "Cel: Clear \u2265",
    luckyCheckResultBtn: "Sprawdź wynik",
    luckyAbandonBtn: "Poddaj / Pomiń (Failed)",
    luckyManualHint: "Mapa unranked / graveyard / lokalna — możesz potwierdzić wynik ręcznie:",
    luckyManualPassBtn: "Zalicz (Clear \u2265 96%)",
    luckyManualFailBtn: "Nie zaliczone",
    luckyWaveTooltip: "Podgląd fali gęstości nut",

    // Toasts & errors
    toastStartupError: "Błąd startu aplikacji.",
    toastWarmupFail: "Nie udało się wygenerować rozgrzewki.",
    toastWarmupComplete: "Rozgrzewka zaliczona (3/3)!",
    toastWarmupProgressPrefix: "Postęp rozgrzewki:",
    toastWarmupReset: "Wylosowano nową rozgrzewkę (0/3).",
    toastWarmupResetError: "Nie udało się zresetować rozgrzewki.",
    toastRecentCheckError: "Nie udało się sprawdzić ostatnich wyników.",
    toastShardsIndexedPrefix: "Pobrano i zindeksowano",
    toastShardsIndexedSuffix: "map 4K.",
    toastShardsFinished: "Skan shardów zakończony.",
    toastShardsError: "Błąd skanowania shardów API v2.",
    toastPpFarmError: "Błąd ładowania PP Farm.",
    toastPushError: "Błąd ładowania Push / Rate Adjust.",
    toastDiscoverError: "Nie udało się załadować map z cache.",
    toastConnectedAs: "Połączono jako",
    toastProfileUpdated: "Zaktualizowano profil i skill_profile.",
    toastProfileError: "Nie udało się odświeżyć profilu.",
    toastLazerScannedPrefix: "Zeskanowano osu!lazer:",
    toastLazerScannedMid: "map 4K (",
    toastLazerScannedSuffix: "z cache).",
    toastLazerScanError: "Błąd skanowania osu!lazer.",
    toastAutoLazerScannedPrefix: "Auto-skan osu!lazer: dodano",
    toastAutoLazerScannedSuffix: "nowych map 4K.",
    toastAutoLazerEnabled: "Włączono auto-sprawdzanie biblioteki osu!lazer.",
    toastAutoLazerDisabled: "Wyłączono auto-sprawdzanie biblioteki osu!lazer.",
    toastTop100Prefix: "Pobrano",
    toastTop100Suffix: "z Top 100 i odświeżono profile.",
    toastTop100Error: "Błąd pobierania map Top 100.",
    toastOpeningNamedPrefix: "Otwieranie",
    toastOpeningNamedSuffix: "w osu!lazer...",
    toastOpeningGeneric: "Otwieranie mapy w osu!lazer...",
    toastOpenError: "Nie udało się otworzyć mapy w osu!lazer.",
    toastQueueAdded: "Zapisano w kolejce Na później.",
    toastQueueRemoved: "Usunięto z kolejki.",
    toastQueueError: "Błąd aktualizacji kolejki.",
    toastVoteError: "Nie udało się zapisać oceny utworu.",
    toastRestoredDismissedPrefix: "Przywrócono",
    toastRestoredDismissedSuffix: "ręcznie pominiętych map.",
    toastLuckyStateError: "Nie udało się pobrać stanu Lucky Map.",
    toastLuckyDisqualifiedPrefix: "Odrzucono próbę (mod:",
    toastLuckyCleared: "Lucky Map zaliczona! Streak +1.",
    toastLuckyFailed: "Wykorzystano 3/3 szans — run oznaczony jako Failed.",
    toastLuckyNoNewAttempts: "Brak nowych podejść od uruchomienia runu.",
    toastLuckyCheckError: "Błąd sprawdzania wyniku Lucky Map.",
    toastLuckyDrawn: "Wylosowano nową mapę Lucky Map!",
    toastLuckyDrawError: "Nie udało się wylosować mapy.",
    toastLuckyAbandoned: "Run poddany / pominięty (Failed).",
    toastLuckyAbandonError: "Nie udało się poddać runu.",
    toastLuckyManualCleared: "Lucky Map zaliczona ręcznie!",
    toastLuckyManualFailed: "Run zakończony jako Failed.",
    toastLuckyManualSaved: "Zapisano próbę ręczną.",
    toastLuckyManualError: "Błąd zapisu próby ręcznej.",
    toastLuckyOpenError: "Nie udało się otworzyć mapy.",
  },
  en: {
    langNamePl: "Polski",
    langNameEn: "English",
    languageLabel: "Language / Język",

    // Tabs & topbar
    tabWarmup: "Warmup",
    tabDiscover: "Discover",
    tabPushPp: "Push & PP",
    tabPushPpTitle: "PP Farm, Push (new) and Rate Adjust",
    tabLucky: "Lucky Map",
    tabQueue: "Search & Queue",
    searchAllMapsBtn: "Find maps",
    searchingAllMapsBtn: "Searching...",
    searchAllMapsTitle: "Fetches maps for all tabs (120 mapsets from API + peers if >7 days + recent scores)",
    searchAllDonePrefix: "Done! Fetched",
    scanLazerLibraryTitle: "Scan osu!lazer library",
    fullViewTitle: "Full view",
    compactModeTitle: "Compact mode",
    pinWindowTitle: "Pin window (Always on Top)",
    settingsTitle: "Settings",
    windowPinned: "Window pinned on top.",
    windowUnpinned: "Window unpinned.",

    // Missing API keys & scan progress
    missingApiKeysBanner:
      "Missing osu! API v2 keys (Client ID / Secret). Add them in Settings (stored only in backend).",
    setKeysBtn: "Set keys",
    configureKeysToast: "Configure osu! API keys in Settings.",
    shardProgressPrefix: "Shard",
    shardDownloadedPrefix: "downloaded",
    stopScanBtn: "Stop",
    toastScanStopping: "Stopping scan...",

    // Start / Auth Onboarding (before login)
    onboardingSubtitle:
      "One-time setup — connect your osu! account to find new maps matched to your current skill level.",
    osuUsernameLabel: "osu! Username",
    osuUsernamePlaceholder: "e.g. YourNick",
    clientIdLabel: "Client ID",
    clientIdPlaceholder: "e.g. 12345",
    clientSecretLabel: "Client Secret",
    clientSecretPlaceholder: "Paste Client Secret",
    oauthHintToggle: "Where do I get Client ID & Client Secret?",
    oauthHintStep1Prefix: "1. Log in to",
    oauthHintStep1Mid: "and go to",
    oauthHintStep1Bold: "Account Settings → OAuth",
    oauthHintStep1Suffix: "(at the bottom of the page).",
    oauthHintStep2Prefix: "2. Click",
    oauthHintStep2Bold: "New OAuth Application",
    oauthHintStep3Prefix: "3. Enter any name (e.g.",
    oauthHintStep3Em: "Mania Coach",
    oauthHintStep3Suffix: "), you can leave Callback URL empty.",
    oauthHintStep4Prefix: "4. Copy the generated",
    oauthHintStep4Mid: "and",
    oauthHintStep4Suffix: "and paste them above.",
    connecting: "Connecting...",
    connectAndStart: "Connect & Start",
    connectErrorDefault: "Failed to connect to your osu! account.",

    // In-app Getting Started / Onboarding Banner
    guideTitle: "Getting Started / First Steps",
    guideSubtitle:
      "Your 4K map database is empty or very small — follow these 2 steps to unlock full recommendations:",
    guideStep1Title: "Step 1: Scan local maps",
    guideStep1Desc:
      "Loads local 4K maps from osu!lazer and calculates your skill levels (TECH, STAMINA, SPEED, CJ) plus warmup stages.",
    guideStep1Btn: "Scan osu!lazer",
    guideStep2Title: "Step 2: Download 4K maps online",
    guideStep2Desc:
      "Fetches new 4K beatmaps from the osu! API matched to your current skill level.",
    guideStep2Btn: "Search deeper / Download 4K maps",
    guidePpTipPrefix: "PP Farm tip:",
    guidePpTipBody:
      "If you see maps with +0.0 ΔPP, check “Only new (unplayed)” to show only maps that give real PP gain.",
    guideDismiss: "Got it",

    // Settings modal
    settingsHeading: "Settings",
    clientSecretSavedNote: "(stored only in backend)",
    clientSecretKeepPlaceholder: "•••••••• (leave empty to keep current)",
    lazerDirLabel: "osu!lazer directory (optional)",
    autoScanLazerLabel: "Auto-check osu!lazer library in background (on startup & every 10 min)",
    scanOsuLazerBtn: "Scan osu!lazer",
    downloadMissingTop100Btn: "Download missing Top 100",
    refreshProfileBtn: "Refresh profile",
    refreshScoresBtn: "Refresh scores",
    refreshingScoresBtn: "Refreshing...",
    exportSeedPackBtn: "Export Seed Pack 4K",
    exportingSeedPackBtn: "Exporting Seed Pack...",
    seedPackExportedPrefix: "Exported Seed Pack 4K:",
    resetDismissedBtn: "Reset dismissed",
    saveAndConnectBtn: "Save & Connect",

    // Moods & Styles
    moodChill: "Chill (-0.3★)",
    moodNormal: "Normal",
    moodTryhard: "Tryhard (+0.25★)",
    styleAll: "All",

    // Profile & Skill strip
    comfortLevelLabel: "Current comfort level",
    comfortTooltipPrefix: "Median of recent scores >=90%",
    comfortTooltipMaps: "maps",
    comfortTooltipPeak: "Peak",
    skillTooltipComfort: "Comfort",
    skillTooltipEstimated: "(estimated)",

    // Warmup tab
    warmupTitle: "Warmup (stages 1–3):",
    checking: "Checking...",
    checkNow: "Check now",
    resetWarmupBtn: "Reset Warmup",
    resettingWarmupBtn: "Resetting...",
    warmupResetsInLabel: "Resets in:",
    warmupTargetStyleTooltip: "Target style in Stage 3",
    warmupWeakestStyle: "Stage 3: Weakest style",
    warmupStageOptionPrefix: "Stage 3:",
    warmupSmallLibNotice:
      "Small local 4K library — missing maps in some SR/length ranges for all 3 warmup stages. Scan your osu!lazer folder or download maps online.",
    download4kMapsBtn: "Download 4K maps",
    warmupEmptyText:
      "No indexed 4K maps in the local database to build a 3-stage warmup.",
    scanDefaultLazerBtn: "Scan %APPDATA%\\osu",
    refreshBtn: "Refresh",
    stage1Title: "Stage 1 — Wake-up",
    stage2Title: "Stage 2 — Mixed styles",
    stage3TitlePrefix: "Stage 3 — Activation",
    gateLabel: "Gate:",
    stageDoneBadge: "Cleared",
    stageLockedPrefix: "Locked — complete Stage",
    stageLockedSuffix: "first",
    stageLockedBtn: "Stage locked",
    stageBadge: "Stage",
    goalBadge: "Goal",
    localLibraryFallback: "Local library",
    bestAccLabel: "Best acc:",
    achievedAccLabel: "Achieved acc:",
    openInOsuBtn: "Open in osu!",
    openInOsuLazerBtn: "Open in osu!lazer",
    downloadingBtn: "Downloading...",
    densityWaveTooltip: "Note density preview",

    // Discover tab
    onlyNewUnplayed: "Only new (unplayed)",
    filtersBtn: "Filters",
    deepSearchBtn: "Search deeper",
    discoverEmptyText:
      "No maps in local cache match the current criteria (or all were filtered out as played).",
    deepSearchApiBtn: "Search deeper in osu! API",
    newBadge: "NEW",
    unknownArtist: "Unknown artist",

    // FilterPanel
    filterMapStatus: "Map status",
    filterStatusRankedLoved: "Ranked + Loved",
    filterStatusRankedOnly: "Ranked only",
    filterStatusLovedOnly: "Loved only",
    filterStatusUnranked: "Unranked / Pending",
    filterStatusAll: "All",
    filterMusicVibe: "Music vibe",
    filterVibeAll: "All",
    filterVibeElectronic: "Electronic / Hardcore",
    filterVibeAnime: "Anime / J-pop",
    filterVibeRock: "Rock / Metal",
    filterVibeInstrumental: "Instrumental",
    filterJackSubtype: "Jack subtype",
    filterJackAll: "All (Chordjack + Speedjack)",
    filterJackChord: "Chordjack",
    filterJackSpeed: "Speedjack / Minijack",
    filterBpmRange: "BPM range",
    filterLengthSec: "Length (seconds)",
    filterLnRange: "% LN range (Long Notes)",
    filterMinLnTitle: "Minimum % LN",
    filterMaxLnTitle: "Maximum % LN",
    filterChordjackDensity: "Chordjack density",
    filterMinCjTitle: "Minimum chordjack density",
    filterMaxCjTitle: "Maximum chordjack density",
    filterOnlyPopular:
      "Prefer highly rated / popular maps (boost sorting when stats exist)",
    applyFiltersBtn: "Apply filters",

    // Push & PP tab
    subTabPpFarm: "PP Farm",
    subTabPushNew: "Push (new)",
    subTabRateAdjust: "Rate Adjust",
    showStaminaTraps: "Show stamina trap maps",
    stylePrefix: "Style:",
    maxLnLabel: "Max % LN:",
    weakestStyleOption: "Weakest style",
    targetPpLabel: "Target PP:",
    baseSrDtLabel: "Base SR for DT (1.5x):",
    baseSrHtLabel: "Base SR for HT (0.75x):",
    ppFarmEmptyText: "No PP Farm candidates in local cache for the current filters.",
    ppFarmEmptyOnlyNewHint:
      "“Only new (unplayed)” is enabled, and all matching cached maps have already been played. Click “Search deeper” to fetch fresh 4K maps.",
    deepSearchPpBtn: "Search deeper (Nomod + DT + HT)",
    pushEmptyText: "No Push / Rate Adjust recommendations for the selected style in local DB.",
    goalLabel: "Target",
    minPpLabel: "Min PP:",
    maxPpLabel: "Max PP:",
    ppAutoBtn: "Auto",
    ppCustomRangeTitle: "Custom PP range (click Auto to reset)",
    maxDurationLabel: "Max length:",
    noLimitLabel: "No limit",
    mapsLimitLabel: "Maps shown:",
    ppFarmEmptyMinMax:
      "No maps match the selected Min/Max PP while keeping ≥ 95.0% expected accuracy. Lower Min PP or switch to Push.",
    ppFarmEmptyFilters:
      "No maps match the current filters (try increasing max length or changing style).",
    peerBadgeSingular: "peer",
    peerBadgePlural: "peers",
    peerBadgeTitle: "Played by similar-skill players in Peer Meta",
    hideMapBtn: "Hide map",
    toastMapHidden: "Map hidden from recommendations.",
    toastHideMapError: "Failed to hide map.",
    refreshPeersBtn: "Refresh peer picks",
    refreshingPeersBtn: "Syncing peers...",
    toastPeersSynced: "Synced peers:",
    toastPeersEntries: "entries",
    toastPeersSkippedTtl: "Peer data is up to date (7-day TTL).",
    toastPeersError: "Failed to sync peer recommendations.",
    restoreHiddenMapsBtn: "Restore hidden maps",
    toastRestoredHiddenPrefix: "Restored",
    toastRestoredHiddenSuffix: "hidden maps.",

    // Queue tab & MapCard
    queueEmptyText: "Your “Later” queue is empty.",
    stopAudioPreviewTitle: "Stop audio preview",
    playAudioPreviewTitle: "Play song preview",
    previewVolumeTitle: "Preview volume",
    likeMusicTitle: "I like this music vibe — boost similar tracks",
    likeMusicBtn: "Good track",
    dislikeMusicTitle: "Not my music vibe — reduce similar tracks",
    dislikeMusicBtn: "Not my vibe",
    removeFromQueueTitle: "Remove from Later queue",
    addToQueueTitle: "Save to Later queue",
    dismissMapTitle:
      "Already played / Skip (unranked/graveyard maps without online leaderboards may need one click)",

    // Lucky Map tab
    luckySourceLibrary: "From library",
    luckySourceNew: "New unplayed",
    luckyChaosMode: "Chaos mode",
    luckyIncludeLoved: "Include Loved",
    luckyDrawing: "Drawing...",
    luckyDrawBtn: "Draw Lucky Map",
    luckyClearedFailed: "Cleared / Failed:",
    luckyWinRate: "Win rate:",
    luckyStreak: "Streak:",
    luckyBest: "Best:",
    luckyAutoCheck: "Auto-check every 10s",
    luckyRatePaused: "(paused: 429)",
    luckyMissingKeys:
      "Missing osu! API v2 keys — automatic score checking and “New unplayed” mode require saving Client ID/Secret in backend.",
    luckyEmptyPrefix: "No active Lucky Map challenge. Choose a source (",
    luckyEmptySuffix: ") and click “Draw Lucky Map”.",
    luckySourceNewBadge: "New unplayed",
    luckyChances: "Chances:",
    luckyGoalClearPrefix: "Goal: Clear \u2265",
    luckyCheckResultBtn: "Check score",
    luckyAbandonBtn: "Give up / Skip (Failed)",
    luckyManualHint: "Unranked / graveyard / local map — you can confirm the result manually:",
    luckyManualPassBtn: "Clear (\u2265 96%)",
    luckyManualFailBtn: "Failed",
    luckyWaveTooltip: "Note density wave preview",

    // Toasts & errors
    toastStartupError: "Application startup error.",
    toastWarmupFail: "Failed to generate warmup plan.",
    toastWarmupComplete: "Warmup completed (3/3)!",
    toastWarmupProgressPrefix: "Warmup progress:",
    toastWarmupReset: "Generated a fresh warmup (0/3).",
    toastWarmupResetError: "Failed to reset warmup.",
    toastRecentCheckError: "Failed to check recent scores.",
    toastShardsIndexedPrefix: "Downloaded and indexed",
    toastShardsIndexedSuffix: "4K maps.",
    toastShardsFinished: "Shard scan finished.",
    toastShardsError: "API v2 shard scan error.",
    toastPpFarmError: "Failed to load PP Farm.",
    toastPushError: "Failed to load Push / Rate Adjust.",
    toastDiscoverError: "Failed to load maps from cache.",
    toastConnectedAs: "Connected as",
    toastProfileUpdated: "Updated profile and skill_profile.",
    toastProfileError: "Failed to refresh profile.",
    toastLazerScannedPrefix: "Scanned osu!lazer:",
    toastLazerScannedMid: "4K maps (",
    toastLazerScannedSuffix: "from cache).",
    toastLazerScanError: "osu!lazer scan error.",
    toastAutoLazerScannedPrefix: "osu!lazer auto-scan: added",
    toastAutoLazerScannedSuffix: "new 4K maps.",
    toastAutoLazerEnabled: "Auto-checking osu!lazer library enabled.",
    toastAutoLazerDisabled: "Auto-checking osu!lazer library disabled.",
    toastTop100Prefix: "Downloaded",
    toastTop100Suffix: "from Top 100 and refreshed profiles.",
    toastTop100Error: "Failed to download Top 100 maps.",
    toastOpeningNamedPrefix: "Opening",
    toastOpeningNamedSuffix: "in osu!lazer...",
    toastOpeningGeneric: "Opening beatmap in osu!lazer...",
    toastOpenError: "Failed to open beatmap in osu!lazer.",
    toastQueueAdded: "Saved to Later queue.",
    toastQueueRemoved: "Removed from queue.",
    toastQueueError: "Failed to update queue.",
    toastVoteError: "Failed to save music vote.",
    toastRestoredDismissedPrefix: "Restored",
    toastRestoredDismissedSuffix: "manually dismissed maps.",
    toastLuckyStateError: "Failed to load Lucky Map state.",
    toastLuckyDisqualifiedPrefix: "Attempt disqualified (mod:",
    toastLuckyCleared: "Lucky Map cleared! Streak +1.",
    toastLuckyFailed: "Used 3/3 chances — run marked as Failed.",
    toastLuckyNoNewAttempts: "No new attempts since the run started.",
    toastLuckyCheckError: "Failed to check Lucky Map score.",
    toastLuckyDrawn: "Drew a new Lucky Map!",
    toastLuckyDrawError: "Failed to draw a map.",
    toastLuckyAbandoned: "Run abandoned / skipped (Failed).",
    toastLuckyAbandonError: "Failed to abandon run.",
    toastLuckyManualCleared: "Lucky Map cleared manually!",
    toastLuckyManualFailed: "Run finished as Failed.",
    toastLuckyManualSaved: "Manual attempt saved.",
    toastLuckyManualError: "Failed to save manual attempt.",
    toastLuckyOpenError: "Failed to open beatmap.",
  },
} as const;

export type TranslationKey = keyof typeof translations.pl;

export function formatMapsetsCount(count: number, lang: Language): string {
  const n = Math.max(0, Math.floor(count));
  if (lang === "en") {
    return n === 1 ? "1 mapset" : `${n} mapsets`;
  }
  if (n === 1) return "1 mapset";
  const mod10 = n % 10;
  const mod100 = n % 100;
  if (mod10 >= 2 && mod10 <= 4 && (mod100 < 10 || mod100 >= 20)) {
    return `${n} mapsety`;
  }
  return `${n} mapsetów`;
}

export function translateBackendMessage(msg: string, lang: Language): string {
  if (!msg || lang === "pl") return msg;

  let m = msg.match(
    /^Skanowanie biblioteki osu!lazer:\s*sprawdzono\s*(\d+)\s*plików,\s*zindeksowano\s*(\d+)\s*map 4K\.\.\.$/
  );
  if (m) {
    return `Scanning osu!lazer library: checked ${m[1]} files, indexed ${m[2]} 4K maps...`;
  }

  m = msg.match(/^Pobieranie brakujących map z Top 100 \((\d+)\/(\d+)\)\.\.\.$/);
  if (m) {
    return `Downloading missing Top 100 maps (${m[1]}/${m[2]})...`;
  }

  m = msg.match(/^Pobieranie brakujących plików \.osu z Top 100 \((\d+)\/(\d+)\)\.\.\.$/);
  if (m) {
    return `Downloading missing Top 100 .osu files (${m[1]}/${m[2]})...`;
  }

  if (msg === "Zatrzymywanie skanu...") {
    return "Stopping scan...";
  }

  m = msg.match(/^Skan zatrzymany \(zindeksowano (\d+) map z (\d+) mapsetów\)\.$/);
  if (m) {
    return `Scan stopped (indexed ${m[1]} maps from ${m[2]} ${m[2] === "1" ? "mapset" : "mapsets"}).`;
  }

  m = msg.match(/^Przeliczono kolejkę shardów dla nowego okna SR \((\d+)\)\.\.\.$/);
  if (m) {
    return `Recalculated shard queue for new SR window (${m[1]})...`;
  }

  m = msg.match(/^Rozpoczynam skan shardów \((\d+)\)\.\.\.$/);
  if (m) {
    return `Starting shard scan (${m[1]})...`;
  }

  m = msg.match(/^Skan zakończony \(zindeksowano (\d+) map z (\d+) mapsetów\)\.$/);
  if (m) {
    return `Scan finished (indexed ${m[1]} maps from ${m[2]} ${m[2] === "1" ? "mapset" : "mapsets"}).`;
  }

  m = msg.match(
    /^Pobrano partię (\d+) mapsetów \((\d+) map 4K\)\. Kliknij „Szukaj głębiej”, aby pobrać kolejną\.$/
  );
  if (m) {
    return `Downloaded batch of ${m[1]} ${m[1] === "1" ? "mapset" : "mapsets"} (${m[2]} 4K maps). Click “Search deeper” to fetch the next batch.`;
  }

  m = msg.match(/^Nie znaleziono katalogu plików osu!lazer:\s*(.+)$/);
  if (m) {
    return `osu!lazer files directory not found: ${m[1]}`;
  }

  return msg;
}

interface I18nContextValue {
  lang: Language;
  setLang: (lang: Language) => void;
  t: (key: TranslationKey) => string;
  formatMapsets: (count: number) => string;
  translateBackend: (msg: string) => string;
}

const I18nContext = createContext<I18nContextValue | null>(null);

export const LanguageProvider: React.FC<{ children: React.ReactNode }> = ({ children }) => {
  const [lang, setLangState] = useState<Language>(readInitialLanguage);

  const setLang = useCallback((next: Language) => {
    setLangState(next);
    try {
      window.localStorage.setItem(STORAGE_KEY, next);
    } catch {
      // ignore storage errors
    }
  }, []);

  const t = useCallback(
    (key: TranslationKey): string => translations[lang][key] ?? translations.pl[key],
    [lang]
  );

  const formatMapsets = useCallback(
    (count: number) => formatMapsetsCount(count, lang),
    [lang]
  );

  const translateBackend = useCallback(
    (msg: string) => translateBackendMessage(msg, lang),
    [lang]
  );

  const value = useMemo(
    () => ({ lang, setLang, t, formatMapsets, translateBackend }),
    [lang, setLang, t, formatMapsets, translateBackend]
  );

  return React.createElement(I18nContext.Provider, { value }, children);
};

export function useI18n(): I18nContextValue {
  const ctx = useContext(I18nContext);
  if (!ctx) {
    throw new Error("useI18n must be used within LanguageProvider");
  }
  return ctx;
}
