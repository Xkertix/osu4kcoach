import { listen as listenTauriEvent } from "@tauri-apps/api/event";
import { useCallback, useEffect, useMemo, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { getVersion } from "@tauri-apps/api/app";
import { LogicalSize, getCurrentWindow } from "@tauri-apps/api/window";
import {
  Activity,
  Target,
  AlertTriangle,
  Calendar,
  Bookmark,
  Check,
  Dices,
  ExternalLink,
  Flame,
  FolderSearch,
  Info,
  Loader2,
  Lock,
  Maximize2,
  Minimize2,
  Pin,
  RefreshCw,
  RotateCcw,
  Search,
  Settings,
  SlidersHorizontal,
  Sparkles,
  Square,
  TrendingUp,
  Trophy,
} from "lucide-react";
import {
  BeatmapWithMetrics,
  DailyWarmupState,
  FilterParams,
  InitialStateResponse,
  LazerScanSummary,
  MainTab,
  MapCardData,
  PeerSyncSummary,
  PlayerProfile,
  PpFarmItem,
  PpFarmResult,
  PublicAppConfig,
  PushItem,
  PushResult,
  PushSubTab,
  ScanProgress,
  SkillProfileRecord,
  ToastItem,
  WarmupPlan,
  WarmupSessionResponse,
  WarmupStageItem,
} from "./types";
import { AudioProvider, MiniAudioPreview } from "./components/AudioContext";
import { BeforeAfterModal, ProgressTab, SimilarMapsModal, WeeklyNewTab } from "./components/InsightsTabs";
import { MapDetailsModal } from "./components/MapDetailsModal";
import { StyleMixBar } from "./components/StyleMixBar";
import { MapDetailsPayload, MapDetailsTarget, shouldIgnoreCardClick } from "./utils/styleMix";
import { useReplayDiagnosticsBackground } from "./components/ReplayDiagnosticsPanel";
import { PracticePlanTab } from "./components/PracticePlanTab";
import { Onboarding } from "./components/Onboarding";
import { MapCard } from "./components/MapCard";
import { FilterPanel } from "./components/FilterPanel";
import { SettingsModal } from "./components/SettingsModal";
import { WhatsNewModal } from "./components/WhatsNewModal";
import { LAST_SEEN_VERSION_KEY, evaluateWhatsNew } from "./changelog";
import { LuckyMapTab } from "./components/LuckyMapTab";
import { useI18n } from "./i18n";

const DEFAULT_FILTERS: FilterParams = {
  tab: "discover",
  style: "all",
  jack_type: "all",
  mood: "normal",
  status: "ranked_loved",
  bpm_min: 100,
  bpm_max: 240,
  length_min: 45,
  length_max: 0,
  min_ln_percent: 0,
  max_ln_percent: 100,
  min_chordjack: 0,
  max_chordjack: 100,
  music_vibe: "all",
  only_popular: false,
  batch_size: 24,
  page_offset: 0,
};

const STYLE_IDS = [
  { id: "all", label: "all" },
  { id: "stream", label: "Stream / Speed" },
  { id: "js", label: "JS" },
  { id: "hs", label: "HS" },
  { id: "tech", label: "Tech" },
  { id: "cj", label: "CJ" },
  { id: "speedjack", label: "Speedjack" },
  { id: "ln", label: "LN" },
];

const GUIDE_DISMISSED_KEY = "taktix_onboarding_guide_dismissed";

type ExtendedTab = MainTab | "dans" | "weekly" | "progress" | "practice";
const TAB_ORDER: ExtendedTab[] = ["warmup", "discover", "weekly", "push", "dans", "progress", "practice", "lucky", "queue"];
const LOCKED_UNTIL_WARMUP: ExtendedTab[] = ["discover", "weekly", "push", "dans", "practice", "lucky"];
const WARMUP_SKIP_KEY = "taktix_warmup_skip_date";
function todayLocalKey(): string {
  const d = new Date();
  return `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, "0")}-${String(d.getDate()).padStart(2, "0")}`;
}

interface DanBrowserItem {
  beatmap_id: number;
  beatmapset_id: number;
  ranked_status: string;
  rate_pct: number;
  family: string;
  dan_label: string;
  raw_dan: number;
  primary_tile: string;
  all_tiles: string[];
  rosu_sr: number;
  effective_bpm: number;
  drain_sec: number;
  ln_ratio: number;
  is_new_unplayed: boolean;
  in_lazer_library: boolean;
  peer_count: number;
  meta: BeatmapWithMetrics["meta"];
}

interface DanBrowserResult {
  items: DanBrowserItem[];
  total_matched?: number;
  total_analyzed: number;
  total_with_osu: number;
  newly_analyzed: number;
  player_dan_regular: string | null;
  player_dan_ln: string | null;
  suggested_dan_lvl: number | null;
}

const RC_DAN_TIERS = [
  { lvl: 1, label: "1st" }, { lvl: 2, label: "2nd" }, { lvl: 3, label: "3rd" },
  { lvl: 4, label: "4th" }, { lvl: 5, label: "5th" }, { lvl: 6, label: "6th" },
  { lvl: 7, label: "7th" }, { lvl: 8, label: "8th" }, { lvl: 9, label: "9th" },
  { lvl: 10, label: "10th" }, { lvl: 11, label: "Alpha" }, { lvl: 12, label: "Beta" },
  { lvl: 13, label: "Gamma" }, { lvl: 14, label: "Delta" }, { lvl: 15, label: "Epsilon" },
  { lvl: 16, label: "Zeta" }, { lvl: 17, label: "Eta" }, { lvl: 18, label: "Theta" },
  { lvl: 19, label: "Iota" }, { lvl: 20, label: "Kappa" },
];

const LN_DAN_TIERS = [
  { lvl: 1, label: "1st" }, { lvl: 2, label: "2nd" }, { lvl: 3, label: "3rd" },
  { lvl: 4, label: "4th" }, { lvl: 5, label: "5th" }, { lvl: 6, label: "6th" },
  { lvl: 7, label: "7th" }, { lvl: 8, label: "8th" }, { lvl: 9, label: "9th" },
  { lvl: 10, label: "10th" }, { lvl: 11, label: "Yoake" }, { lvl: 12, label: "Yuugure" },
  { lvl: 13, label: "Yoru" }, { lvl: 14, label: "Yami" }, { lvl: 15, label: "Yume" },
  { lvl: 16, label: "Yokaze" },
];

const RC_DAN_SKILLS = [
  { id: "all", label: "Wszystkie" },
  { id: "jack", label: "Jack" },
  { id: "tech", label: "Tech" },
  { id: "speed", label: "Speed" },
  { id: "stamina", label: "Stamina" },
];

const LN_DAN_SKILLS = [
  { id: "all", label: "Wszystkie" },
  { id: "lnhybrid", label: "LN Hybrid" },
  { id: "lntechnical", label: "LN Tech" },
  { id: "lnwalls", label: "LN Walls" },
  { id: "lnspeed", label: "LN Speed" },
];

interface SearchResultItem {
  beatmap_id: number;
  beatmapset_id: number;
  title: string;
  artist: string;
  version: string;
  creator: string;
  status: string;
  rosu_sr: number;
  bpm: number;
  drain_sec: number;
  ln_ratio: number;
  style: string;
  dan_label: string | null;
  density_profile: number[];
  source: string;
  similarity: number;
  in_lazer_library: boolean;
  peer_count: number;
  genre_name: string;
  language_name: string;
  tags: string;
  favourite_count: number;
  play_count: number;
  chordjack_score: number;
  speedjack_score: number;
}

interface SearchMapsResponse {
  items: SearchResultItem[];
  downloaded_count: number;
  used_online: boolean;
  note: string | null;
}

interface RateAccEntry {
  rate: number;
  acc: number;
}

interface LiveSyncSnapshot {
  changed: boolean;
  throttled: boolean;
  new_scores_count: number;
  completed_beatmap_ids: number[];
  best_acc_by_beatmap: Record<string, number>;
  rate_acc_by_beatmap: Record<string, RateAccEntry[]>;
  warmup_progress: DailyWarmupState | null;
  lucky_status: string | null;
  lucky_attempts_used: number | null;
  api_ok?: boolean;
}

interface UpdateInfo {
  has_update: boolean;
  current_version: string;
  latest_version: string;
  download_url: string | null;
  release_url: string;
  notes: string;
}
const DISCOVER_MAPS_LIMIT_KEY = "taktix_discover_maps_limit";
const PUSH_MAPS_LIMIT_KEY = "taktix_push_maps_limit";

function readInitialMapsLimitFor(key: string, fallback = 24): number {
  try {
    const raw = window.localStorage.getItem(key);
    const n = raw ? Number(raw) : fallback;
    if (Number.isFinite(n) && n >= 12 && n <= 120) {
      return Math.round(n / 12) * 12;
    }
  } catch {
    // ignore storage errors
  }
  return fallback;
}

function formatLength(seconds: number): string {
  const s = Math.max(0, Math.round(seconds));
  const m = Math.floor(s / 60);
  const rem = s % 60;
  return `${m}:${rem.toString().padStart(2, "0")}`;
}

function parseOptionalPp(raw: string): number | null {
  const trimmed = raw.trim();
  if (!trimmed) return null;
  const n = Number(trimmed);
  return Number.isFinite(n) && n >= 0 ? n : null;
}

function statusLabel(status: string): string {
  const s = status.trim().toLowerCase();
  if (s === "ranked" || s === "approved" || s === "1" || s === "2") return "Ranked";
  if (s === "loved" || s === "4") return "Loved";
  return "Unranked";
}

const RC_TIER_NAMES = [
  "", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10",
  "Alpha", "Beta", "Gamma", "Delta", "Epsilon", "Zeta", "Eta", "Theta", "Iota", "Kappa",
];
const LN_TIER_NAMES = [
  "", "1", "2", "3", "4", "5", "6", "7", "8", "9", "10",
  "Yoake", "Yuugure", "Yoru", "Yami", "Yume", "Yokaze",
];
function getDanTierProgress(rawLvl: number, isLn = false) {
  const maxTier = isLn ? 16 : 20;
  const clamped = Math.max(1, Math.min(maxTier + 0.499, rawLvl));
  const tier = Math.max(1, Math.min(maxTier, Math.round(clamped)));
  const names = isLn ? LN_TIER_NAMES : RC_TIER_NAMES;
  const frac = clamped - tier; // [-0.5, +0.5)
  const pct = Math.max(2, Math.min(100, Math.round((frac + 0.5) * 100)));
  const suf = frac >= 0.30 ? "++" : frac >= 0.09 ? "+" : frac <= -0.30 ? "--" : frac <= -0.09 ? "-" : "";
  const prefix = isLn ? "LN" : "RC";
  const curName = names[tier] ?? String(tier);
  const nextName = tier < maxTier ? (names[tier + 1] ?? String(tier + 1)) : curName;
  return {
    tier,
    label: `${prefix} ${curName}${suf}`,
    startLabel: `${curName}--`,
    endLabel: tier < maxTier ? `${nextName}--` : `${curName}++`,
    pct,
    raw: rawLvl,
  };
}

function normStyleKey(s?: string | null): string {
  const v = (s || "").trim().toLowerCase();
  if (v === "jumpstream") return "js";
  if (v === "handstream") return "hs";
  if (v === "chordjack") return "cj";
  return v || "hybrid";
}

function MiniWave({ profile, title }: { profile?: number[] | null; title?: string }) {
  const pts = profile && profile.length > 0 ? profile : [2, 4, 3, 5, 4, 6, 4, 3];
  const maxVal = Math.max(...pts, 1);
  return (
    <div className="sparkline-wrap" title={title}>
      {pts.map((val, i) => {
        const pct = Math.max(12, Math.round((val / maxVal) * 100));
        const ratio = val / maxVal;
        const background =
          ratio >= 0.72
            ? "linear-gradient(180deg, #f472b6 0%, #c084fc 100%)"
            : ratio >= 0.45
              ? "linear-gradient(180deg, rgba(244, 114, 182, 0.62) 0%, rgba(139, 92, 246, 0.68) 100%)"
              : "linear-gradient(180deg, rgba(167, 139, 250, 0.36) 0%, rgba(139, 92, 246, 0.24) 100%)";
        return (
          <div
            key={i}
            style={{
              flex: 1,
              height: `${pct}%`,
              background,
            }}
          />
        );
      })}
    </div>
  );
}

function InnerApp() {
  const { lang, setLang, t, formatMapsets, translateBackend } = useI18n();
  const [booting, setBooting] = useState(true);
  const [configured, setConfigured] = useState(false);
  const [hasApiKeys, setHasApiKeys] = useState(false);
  const [config, setConfig] = useState<PublicAppConfig | null>(null);
  const [profile, setProfile] = useState<PlayerProfile | null>(null);
  const [skillProfiles, setSkillProfiles] = useState<SkillProfileRecord[]>([]);
  const [avatarSrc, setAvatarSrc] = useState<string | null>(null);
  const [avatarTriedProxy, setAvatarTriedProxy] = useState(false);
  const [dismissedCount, setDismissedCount] = useState(0);
  const [totalBeatmaps, setTotalBeatmaps] = useState<number | null>(null);

  const [activeTab, setActiveTab] = useState<ExtendedTab>("warmup");
  const navRef = useRef<HTMLElement | null>(null);
  const [navIndicator, setNavIndicator] = useState({ x: 0, y: 0, w: 0, h: 0, ready: false });
  const prevTabIdxRef = useRef<number>(0);
  const [tabDir, setTabDir] = useState<"left" | "right">("right");
  const [todayKey, setTodayKey] = useState<string>(() => todayLocalKey());
  const [skippedDate, setSkippedDate] = useState<string>(() => {
    try { return window.localStorage.getItem(WARMUP_SKIP_KEY) ?? ""; } catch { return ""; }
  });
  const prevWarmupCountRef = useRef<number | null>(null);
  const prevTabsUnlockedRef = useRef<boolean | null>(null);
  const [similarTargetId, setSimilarTargetId] = useState<number | null>(null);
  const [compareTargetId, setCompareTargetId] = useState<number | null>(null);
  const [detailsTarget, setDetailsTarget] = useState<MapDetailsTarget | null>(null);
  const [playedBeatmapIds, setPlayedBeatmapIds] = useState<Set<number>>(() => new Set());
  const [bestAccByBeatmap, setBestAccByBeatmap] = useState<Record<string, number>>({});
  const [rateAccByBeatmap, setRateAccByBeatmap] = useState<Record<string, RateAccEntry[]>>({});
  const [playedIdsLoaded, setPlayedIdsLoaded] = useState<boolean>(false);
  const [liveSyncVersion, setLiveSyncVersion] = useState<number>(0);
  const replayDiag = useReplayDiagnosticsBackground(liveSyncVersion);
  const [retriedIds, setRetriedIds] = useState<Set<number>>(() => new Set());
  const playedIdsLoadedRef = useRef<boolean>(false);
  const livePollInFlightRef = useRef<boolean>(false);
  const livePollInFlightPromiseRef = useRef<Promise<boolean> | null>(null);
  const fastModeUntilRef = useRef<number>(0);
  const lastFocusPollRef = useRef<number>(0);
  const prevLuckyStatusRef = useRef<string | null>(null);
  const [autoWeakestStyle, setAutoWeakestStyle] = useState<string>("");
  const danReqSeqRef = useRef<number>(0);
  const discoverReqSeqRef = useRef<number>(0);
  const ppReqSeqRef = useRef<number>(0);
  const pushReqSeqRef = useRef<number>(0);
  const [danFamily, setDanFamily] = useState<"rice" | "ln">("rice");
  const [danTier, setDanTier] = useState<number>(11);
  const [danWide, setDanWide] = useState<boolean>(false);
  const [danSkill, setDanSkill] = useState<string>("all");
  const [danRate, setDanRate] = useState<number | null>(null);
  const [danOnlyNew, setDanOnlyNew] = useState<boolean>(false);
  const [danResult, setDanResult] = useState<DanBrowserResult | null>(null);
  const [loadingDans, setLoadingDans] = useState<boolean>(false);
  const [pushSubTab, setPushSubTab] = useState<PushSubTab>("pp_farm");
  const [formMode, setFormMode] = useState<"recent" | "top100">("recent");
  const [ppRankMode, setPpRankMode] = useState<"personal" | "max_pp">("personal");
  const [showPpAdvanced, setShowPpAdvanced] = useState(false);
  const [showFilters, setShowFilters] = useState(false);
  const [filters, setFilters] = useState<FilterParams>(DEFAULT_FILTERS);
  const [filtersDirty, setFiltersDirty] = useState(false);

  // Etap C filters & controls (separate onlyNew state per tab)
  const [discoverOnlyNew, setDiscoverOnlyNew] = useState(false);
  const [ppOnlyNew, setPpOnlyNew] = useState(false);
  const [pushOnlyNew, setPushOnlyNew] = useState(false);
  const [includeStaminaTraps, setIncludeStaminaTraps] = useState(false);
  const [maxLnPercent, setMaxLnPercent] = useState<number>(100);
  const [ppStyleFilter, setPpStyleFilter] = useState<string>("all");
  const [ppMinInput, setPpMinInput] = useState<string>("");
  const [ppMaxInput, setPpMaxInput] = useState<string>("");
  const [ppMaxDurationSec, setPpMaxDurationSec] = useState<number>(195);
  const [pushMaxDurationSec, setPushMaxDurationSec] = useState<number>(0);
  const [discoverMapsLimit, setDiscoverMapsLimit] = useState<number>(() =>
    readInitialMapsLimitFor(DISCOVER_MAPS_LIMIT_KEY, 24)
  );
  const [pushMapsLimit, setPushMapsLimit] = useState<number>(() =>
    readInitialMapsLimitFor(PUSH_MAPS_LIMIT_KEY, 24)
  );
  const [pushTargetStyle, setPushTargetStyle] = useState<string>("");
  const [warmupTargetStyle, setWarmupTargetStyle] = useState<string>("");
  const [syncingPeers, setSyncingPeers] = useState(false);
  const [searchingAll, setSearchingAll] = useState(false);

  // Etap B+C payloads
  const [warmupPlan, setWarmupPlan] = useState<WarmupPlan | null>(null);
  const [warmupProgress, setWarmupProgress] = useState<DailyWarmupState | null>(null);
  const [danSummary, setDanSummary] = useState<{ rc_dan: number; rc_dan_label: string; ln_dan: number; ln_dan_label: string } | null>(null);
  const [ppFarmResult, setPpFarmResult] = useState<PpFarmResult | null>(null);
  const [pushResult, setPushResult] = useState<PushResult | null>(null);
  const [discoverItems, setDiscoverItems] = useState<BeatmapWithMetrics[]>([]);
  const [sessionOpenedIds, setSessionOpenedIds] = useState<Set<number>>(() => new Set());
  const [queueCards, setQueueCards] = useState<MapCardData[]>([]);
  const [selectedSearchDiff, setSelectedSearchDiff] = useState<Record<string, number>>({});
  const [queueIds, setQueueIds] = useState<Set<number>>(() => new Set());
  const [searchQuery, setSearchQuery] = useState<string>("");
  const [searchResp, setSearchResp] = useState<SearchMapsResponse | null>(null);
  const [searchingMaps, setSearchingMaps] = useState<boolean>(false);
  const [noticesOpen, setNoticesOpen] = useState<boolean>(false);
  const [noticesText, setNoticesText] = useState<string>("");
  const [appVersion, setAppVersion] = useState<string>("");
  const [whatsNewOpen, setWhatsNewOpen] = useState<boolean>(false);
  const [updateInfo, setUpdateInfo] = useState<UpdateInfo | null>(null);
  const [updatingApp, setUpdatingApp] = useState<boolean>(false);
  const [updateDismissed, setUpdateDismissed] = useState<boolean>(false);

  useEffect(() => {
    void getVersion()
      .then((ver) => {
        setAppVersion(ver);
        try {
          const stored = window.localStorage.getItem(LAST_SEEN_VERSION_KEY);
          const decision = evaluateWhatsNew(ver, stored);
          if (decision.persistVersion) {
            window.localStorage.setItem(LAST_SEEN_VERSION_KEY, decision.persistVersion);
          }
          if (decision.shouldShow) {
            setWhatsNewOpen(true);
          }
        } catch {
          // ignore storage errors
        }
      })
      .catch(() => {});
  }, []);

  const handleCloseWhatsNew = useCallback(() => {
    setWhatsNewOpen(false);
    if (!appVersion) return;
    try {
      window.localStorage.setItem(LAST_SEEN_VERSION_KEY, appVersion);
    } catch {
      // ignore storage errors
    }
  }, [appVersion]);

  useEffect(() => {
    void invoke<UpdateInfo>("check_app_update")
      .then((info) => {
        if (info.has_update) setUpdateInfo(info);
      })
      .catch(() => {});
  }, []);

  const [loadingWarmup, setLoadingWarmup] = useState(false);
  const [loadingDiscover, setLoadingDiscover] = useState(false);
  const [loadingPush, setLoadingPush] = useState(false);
  const [checkingProgress, setCheckingProgress] = useState(false);
  const [scanProgress, setScanProgress] = useState<ScanProgress | null>(null);
  const [scanningDeep, setScanningDeep] = useState(false);
  const [cancellingScan, setCancellingScan] = useState(false);
  const [resettingWarmup, setResettingWarmup] = useState(false);
  const [refreshingScores, setRefreshingScores] = useState(false);
  const lastRecentRefreshRef = useRef<number>(0);
  const [openingMapIds, setOpeningMapIds] = useState<Record<number, boolean>>({});
  const [nowSec, setNowSec] = useState<number>(() => Math.floor(Date.now() / 1000));
  const [tabError, setTabError] = useState<string | null>(null);

  const [alwaysOnTop, setAlwaysOnTop] = useState(false);
  const [compactMode, setCompactMode] = useState(false);
  const [settingsOpen, setSettingsOpen] = useState(false);
  const [guideDismissed, setGuideDismissed] = useState<boolean>(() => {
    try {
      return window.localStorage.getItem(GUIDE_DISMISSED_KEY) === "1";
    } catch {
      return false;
    }
  });
  const [toasts, setToasts] = useState<ToastItem[]>([]);
  const toastSeq = useRef(1);
  const autoNomodStartedRef = useRef(false);

  const styleOptions = useMemo(
    () =>
      STYLE_IDS.map((s) => ({
        id: s.id,
        label: s.id === "all" ? t("styleAll") : s.label,
      })),
    [t]
  );

  const dismissGuide = useCallback(() => {
    setGuideDismissed(true);
    try {
      window.localStorage.setItem(GUIDE_DISMISSED_KEY, "1");
    } catch {
      // ignore storage errors
    }
  }, []);

  const updateDiscoverMapsLimit = useCallback((nextLimit: number) => {
    setDiscoverMapsLimit(nextLimit);
    try {
      window.localStorage.setItem(DISCOVER_MAPS_LIMIT_KEY, String(nextLimit));
    } catch {
      // ignore storage errors
    }
  }, []);

  const updatePushMapsLimit = useCallback((nextLimit: number) => {
    setPushMapsLimit(nextLimit);
    try {
      window.localStorage.setItem(PUSH_MAPS_LIMIT_KEY, String(nextLimit));
    } catch {
      // ignore storage errors
    }
  }, []);

  const pushToast = useCallback((message: string, tone: ToastItem["tone"] = "info") => {
    const id = toastSeq.current++;
    setToasts((prev) => [...prev.slice(-3), { id, message, tone }]);
    setTimeout(() => {
      setToasts((prev) => prev.filter((t) => t.id !== id));
    }, 4200);
  }, []);

  const syncAvatar = useCallback((p: PlayerProfile | null) => {
    setAvatarTriedProxy(false);
    setAvatarSrc(p?.avatar_url ? p.avatar_url : null);
  }, []);

  const handleAvatarError = async () => {
    if (!avatarTriedProxy && profile?.avatar_url) {
      setAvatarTriedProxy(true);
      try {
        const dataUrl = await invoke<string>("fetch_media_data_url", {
          url: profile.avatar_url,
          fallbackMime: "image/jpeg",
        });
        setAvatarSrc(dataUrl);
        return;
      } catch {
        // fall back to initial badge
      }
    }
    setAvatarSrc(null);
  };

  const warmupCount =
    (warmupProgress?.stage1_done ? 1 : 0) +
    (warmupProgress?.stage2_done ? 1 : 0) +
    (warmupProgress?.stage3_done ? 1 : 0);

  const loadSkillProfiles = useCallback(async () => {
    try {
      const list = await invoke<SkillProfileRecord[]>("get_skill_profiles");
      setSkillProfiles(list);
    } catch {
      // ignore
    }
  }, []);

  const loadQueue = useCallback(async () => {
    try {
      const q = await invoke<MapCardData[]>("get_queue");
      setQueueCards(q);
      setQueueIds(new Set(q.map((c) => c.beatmap_id)));
    } catch {
      // ignore
    }
  }, []);

  const loadWarmupPlan = useCallback(
    async (styleOverride?: string) => {
      setLoadingWarmup(true);
      setTabError(null);
      try {
        const plan = await invoke<WarmupPlan>("get_warmup_plan", {
          targetStyle: (styleOverride ?? warmupTargetStyle) || null,
        });
        setWarmupPlan(plan);
      } catch (err) {
        const msg = typeof err === "string" ? translateBackend(err) : t("toastWarmupFail");
        setTabError(msg);
      } finally {
        setLoadingWarmup(false);
      }
    },
    [warmupTargetStyle, t, translateBackend]
  );

  const loadWarmupState = useCallback(async () => {
    try {
      const prog = await invoke<DailyWarmupState>("get_warmup_state");
      setWarmupProgress(prog);
    } catch {
      // ignore
    }
  }, []);

  const handleResetWarmup = useCallback(async () => {
    setResettingWarmup(true);
    setTabError(null);
    try {
      const res = await invoke<WarmupSessionResponse>("reset_warmup", {
        targetStyle: warmupTargetStyle || null,
      });
      setWarmupPlan(res.plan);
      setWarmupProgress(res.progress);
      pushToast(t("toastWarmupReset"), "success");
    } catch (err) {
      const msg = typeof err === "string" ? translateBackend(err) : t("toastWarmupResetError");
      setTabError(msg);
      pushToast(msg, "error");
    } finally {
      setResettingWarmup(false);
    }
  }, [warmupTargetStyle, pushToast, t, translateBackend]);

  const checkWarmupProgress = useCallback(
    async (silent = false) => {
      if (!silent) setCheckingProgress(true);
      try {
        const prog = await invoke<DailyWarmupState>("check_warmup_progress");
        setWarmupProgress(prog);
        const cnt =
          (prog.stage1_done ? 1 : 0) + (prog.stage2_done ? 1 : 0) + (prog.stage3_done ? 1 : 0);
        if (!silent) {
          pushToast(
            cnt >= 3
              ? t("toastWarmupComplete")
              : `${t("toastWarmupProgressPrefix")} ${cnt}/3.`,
            cnt >= 3 ? "success" : "info"
          );
        }
      } catch (err) {
        if (!silent) {
          pushToast(
            typeof err === "string" ? translateBackend(err) : t("toastRecentCheckError"),
            "error"
          );
        }
      } finally {
        if (!silent) setCheckingProgress(false);
      }
    },
    [pushToast, t, translateBackend]
  );

  const handleCancelScan = useCallback(async () => {
    setCancellingScan(true);
    try {
      await invoke("cancel_scan");
      pushToast(t("toastScanStopping"), "info");
    } catch {
      setCancellingScan(false);
    }
  }, [pushToast, t]);

  const runShardScan = useCallback(
    async (deep: boolean, maxLnOverride?: number) => {
      if (!hasApiKeys) {
        pushToast(t("configureKeysToast"), "error");
        return 0;
      }
      setScanningDeep(true);
      setCancellingScan(false);
      setTabError(null);
      const effectiveMaxLn = maxLnOverride ?? maxLnPercent;
      try {
        const count = await invoke<number>("scan_pp_farm_shards", {
          deep,
          maxLnPercent: effectiveMaxLn < 100 ? effectiveMaxLn : null,
          includeStaminaTraps,
        });
        pushToast(
          count > 0
            ? `${t("toastShardsIndexedPrefix")} ${count} ${t("toastShardsIndexedSuffix")}`
            : t("toastShardsFinished"),
          "success"
        );
        return count;
      } catch (err) {
        const msg = typeof err === "string" ? translateBackend(err) : t("toastShardsError");
        setTabError(msg);
        pushToast(msg, "error");
        return 0;
      } finally {
        setScanningDeep(false);
        setCancellingScan(false);
      }
    },
    [hasApiKeys, includeStaminaTraps, maxLnPercent, pushToast, t, translateBackend]
  );

  const loadPpFarm = useCallback(
    async (
      onlyNew = ppOnlyNew,
      withTraps = includeStaminaTraps,
      style = ppStyleFilter,
      lnMax = maxLnPercent,
      allowAutoPriorityScan = true,
      minPpArg: number | null = parseOptionalPp(ppMinInput),
      maxPpArg: number | null = parseOptionalPp(ppMaxInput),
      maxDurArg: number = ppMaxDurationSec,
      limitArg: number = pushMapsLimit,
      formArg: "recent" | "top100" = formMode,
      rankArg: "personal" | "max_pp" = ppRankMode
    ) => {
      const reqId = ++ppReqSeqRef.current;
      setLoadingPush(true);
      setTabError(null);
      try {
        const res = await invoke<PpFarmResult>("get_pp_farm_recommendations", {
          onlyNewUnplayed: onlyNew,
          includeStaminaTraps: withTraps,
          styleFilter: style === "all" ? null : style,
          maxLnPercent: lnMax < 100 ? lnMax : null,
          minPp: minPpArg,
          maxPp: maxPpArg,
          maxDurationSec: maxDurArg,
          limit: limitArg,
          formMode: formArg,
          rankMode: rankArg,
          mood: "normal",
        });
        if (reqId !== ppReqSeqRef.current) return;
        setPpFarmResult(res);

        if (
          allowAutoPriorityScan &&
          (res.needs_scan || res.items.length === 0) &&
          hasApiKeys &&
          !autoNomodStartedRef.current
        ) {
          autoNomodStartedRef.current = true;
          await runShardScan(false);
          const refreshed = await invoke<PpFarmResult>("get_pp_farm_recommendations", {
            onlyNewUnplayed: onlyNew,
            includeStaminaTraps: withTraps,
            styleFilter: style === "all" ? null : style,
            maxLnPercent: lnMax < 100 ? lnMax : null,
            minPp: minPpArg,
            maxPp: maxPpArg,
            maxDurationSec: maxDurArg,
            limit: limitArg,
            formMode: formArg,
            rankMode: rankArg,
            mood: "normal",
          });
          if (reqId !== ppReqSeqRef.current) return;
          setPpFarmResult(refreshed);
        }
      } catch (err) {
        if (reqId !== ppReqSeqRef.current) return;
        const msg = typeof err === "string" ? translateBackend(err) : t("toastPpFarmError");
        setTabError(msg);
      } finally {
        if (reqId === ppReqSeqRef.current) {
          setLoadingPush(false);
        }
      }
    },
    [
      ppOnlyNew,
      includeStaminaTraps,
      ppStyleFilter,
      maxLnPercent,
      ppMinInput,
      ppMaxInput,
      ppMaxDurationSec,
      pushMapsLimit,
      formMode,
      ppRankMode,
      hasApiKeys,
      runShardScan,
      t,
      translateBackend,
    ]
  );

  const loadPushMode = useCallback(
    async (
      onlyNew = pushOnlyNew,
      style = pushTargetStyle,
      maxDurArg: number = pushMaxDurationSec,
      limitArg: number = pushMapsLimit,
      nomodOnlyArg: boolean = pushSubTab === "push"
    ) => {
      const reqId = ++pushReqSeqRef.current;
      setLoadingPush(true);
      setTabError(null);
      try {
        const res = await invoke<PushResult>("get_push_recommendations", {
          targetStyle: style || null,
          onlyNewUnplayed: onlyNew,
          maxDurationSec: maxDurArg > 0 ? maxDurArg : null,
          limit: limitArg,
          nomodOnly: nomodOnlyArg,
        });
        if (reqId !== pushReqSeqRef.current) return;
        setPushResult(res);
        if (!style && res.target_style) setAutoWeakestStyle(res.target_style);
      } catch (err) {
        if (reqId !== pushReqSeqRef.current) return;
        const msg = typeof err === "string" ? translateBackend(err) : t("toastPushError");
        setTabError(msg);
      } finally {
        if (reqId === pushReqSeqRef.current) {
          setLoadingPush(false);
        }
      }
    },
    [pushOnlyNew, pushTargetStyle, pushMaxDurationSec, pushMapsLimit, pushSubTab, t, translateBackend]
  );

  const loadDiscoverCached = useCallback(
    async (
      f = filters,
      onlyNew = discoverOnlyNew,
      limitArg: number = discoverMapsLimit
    ) => {
      const reqId = ++discoverReqSeqRef.current;
      setLoadingDiscover(true);
      setTabError(null);
      try {
        // Prefer non-LN (RC) comfort SR for mixed/RC Discover so LN ratings don't skew SR window upward.
        const rcLevels = skillProfiles
          .filter((s) => !s.is_estimated && s.comfort_level > 0 && s.skill_name.toLowerCase() !== "ln")
          .map((s) => s.comfort_level);
        rcLevels.sort((a, b) => a - b);
        const rcComfortSr = rcLevels.length >= 2 ? rcLevels[Math.floor(rcLevels.length / 2)] : null;
        const fallbackSr = profile?.comfort_sr && profile.comfort_sr > 0 ? profile.comfort_sr : 4.5;
        const srBase = f.style.toLowerCase() === "ln" ? fallbackSr : (rcComfortSr ?? fallbackSr);
        const srMin = Math.max(0.5, srBase - 1.2);
        const srMax = srBase + 1.2;
        const rows = await invoke<BeatmapWithMetrics[]>("get_discover_cached_recommendations", {
          onlyNewUnplayed: onlyNew,
          statusFilter: f.status,
          styleFilter: f.style,
          jackType: f.jack_type !== "all" ? f.jack_type : null,
          srMin,
          srMax,
          bpmMin: f.bpm_min,
          bpmMax: f.bpm_max,
          lengthMin: f.length_min,
          lengthMax: f.length_max > 0 ? f.length_max : 9999,
          minLnPercent: f.min_ln_percent > 0 ? f.min_ln_percent : null,
          maxLnPercent: f.max_ln_percent < 100 ? f.max_ln_percent : null,
          minChordjack: f.min_chordjack > 0 ? f.min_chordjack : null,
          maxChordjack: f.max_chordjack < 100 ? f.max_chordjack : null,
          onlyPopular: f.only_popular,
          mood: "normal",
          maxDurationSec: null,
          limit: limitArg,
        });
        if (reqId !== discoverReqSeqRef.current) return;
        setDiscoverItems(rows);
        setFiltersDirty(false);
      } catch (err) {
        if (reqId !== discoverReqSeqRef.current) return;
        const msg = typeof err === "string" ? translateBackend(err) : t("toastDiscoverError");
        setTabError(msg);
      } finally {
        if (reqId === discoverReqSeqRef.current) {
          setLoadingDiscover(false);
        }
      }
    },
    [filters, discoverOnlyNew, discoverMapsLimit, profile, skillProfiles, t, translateBackend]
  );

  // Poll shard / scan progress (focus-aware to keep CPU at ~0% while playing osu!)
  useEffect(() => {
    let cancelled = false;
    let timer: number | undefined;
    let isRunning = false;

    const schedule = (delayMs: number) => {
      if (cancelled) return;
      if (timer !== undefined) window.clearTimeout(timer);
      timer = window.setTimeout(() => { void poll(); }, delayMs);
    };

    const poll = async () => {
      if (cancelled) return;
      const activeWindow = !document.hidden && document.hasFocus();
      if (!activeWindow && !isRunning) {
        return;
      }
      try {
        const p = await invoke<ScanProgress>("get_scan_progress");
        if (!cancelled) {
          isRunning = p.is_running;
          setScanProgress(p);
          if (!p.is_running) {
            setCancellingScan(false);
          }
        }
      } catch {
        // ignore
      }
      schedule(isRunning ? (activeWindow ? 900 : 3000) : 1800);
    };

    const onWake = () => {
      if (!cancelled && !document.hidden && document.hasFocus()) {
        void poll();
      }
    };

    window.addEventListener("focus", onWake);
    document.addEventListener("visibilitychange", onWake);
    void poll();

    return () => {
      cancelled = true;
      if (timer !== undefined) window.clearTimeout(timer);
      window.removeEventListener("focus", onWake);
      document.removeEventListener("visibilitychange", onWake);
    };
  }, []);

  // Pause animations & heavy blurs when window is unfocused/hidden (0% GPU usage during gameplay)
  useEffect(() => {
    const syncActive = () => {
      document.body.classList.toggle("app-inactive", document.hidden || !document.hasFocus());
    };
    syncActive();
    window.addEventListener("focus", syncActive);
    window.addEventListener("blur", syncActive);
    document.addEventListener("visibilitychange", syncActive);
    return () => {
      window.removeEventListener("focus", syncActive);
      window.removeEventListener("blur", syncActive);
      document.removeEventListener("visibilitychange", syncActive);
      document.body.classList.remove("app-inactive");
    };
  }, []);

  // Tick clock for 24h warmup countdown & auto-rollover
  useEffect(() => {
    const timer = window.setInterval(() => {
      setNowSec(Math.floor(Date.now() / 1000));
    }, 15_000);
    return () => window.clearInterval(timer);
  }, []);

  const warmupExpiresAt = warmupProgress?.expires_at || warmupPlan?.expires_at || 0;
  useEffect(() => {
    if (!configured || warmupExpiresAt <= 0 || nowSec < warmupExpiresAt) return;
    if (loadingWarmup || resettingWarmup) return;
    void loadWarmupPlan().then(() => loadWarmupState());
  }, [configured, warmupExpiresAt, nowSec, loadingWarmup, resettingWarmup, loadWarmupPlan, loadWarmupState]);

  useEffect(() => {
    (async () => {
      try {
        const init = await invoke<InitialStateResponse>("get_initial_state");
        setConfigured(init.configured);
        setHasApiKeys(init.has_api_keys);
        setConfig(init.config);
        setProfile(init.profile);
        syncAvatar(init.profile);
        setDismissedCount(init.dismissed_count);
        setTotalBeatmaps(init.beatmaps_count);
        if (init.configured) {
          await loadQueue();
          await loadSkillProfiles();
          if (!init.profile) {
            const p = await invoke<PlayerProfile>("refresh_profile");
            setProfile(p);
            syncAvatar(p);
          }
          await loadWarmupPlan("");
          await loadWarmupState();
          await checkWarmupProgress(true);
          void invoke<number>("run_silent_auto_sync").catch(() => 0);
          if (init.config?.auto_scan_lazer !== false) {
            void invoke<LazerScanSummary | null>("run_silent_lazer_scan")
              .then((sum) => {
                if (sum && sum.indexed_4k > 0) {
                  void loadSkillProfiles();
                  void invoke<InitialStateResponse>("get_initial_state")
                    .then((s) => setTotalBeatmaps(s.beatmaps_count))
                    .catch(() => null);
                  pushToast(
                    `${t("toastAutoLazerScannedPrefix")} ${sum.indexed_4k} ${t("toastAutoLazerScannedSuffix")}`,
                    "success"
                  );
                }
              })
              .catch(() => null);
          }
        }
      } catch (err) {
        pushToast(
          typeof err === "string" ? translateBackend(err) : t("toastStartupError"),
          "error"
        );
      } finally {
        setBooting(false);
      }
    })();
  }, [checkWarmupProgress, loadQueue, loadSkillProfiles, loadWarmupPlan, loadWarmupState, pushToast, syncAvatar, t, translateBackend]);

  useEffect(() => {
    let cancelled = false;
    let unlisten: (() => void) | undefined;
    listenTauriEvent<number>("catalog-synced", (event) => {
      const inserted = event.payload;
      if (inserted > 0) {
        pushToast(
          lang === "en"
            ? `Catalog updated: added ${inserted} new 4K maps!`
            : `Zaktualizowano katalog: dodano ${inserted} nowych map 4K!`,
          "success"
        );
      }
    })
      .then((fn) => {
        if (cancelled) fn();
        else unlisten = fn;
      })
      .catch(() => {});
    return () => {
      cancelled = true;
      if (unlisten) unlisten();
    };
  }, [pushToast, lang]);

  const activateFastPoll = useCallback(() => {
    fastModeUntilRef.current = Date.now() + 10 * 60 * 1000;
  }, []);

  const hasPassedAtRate = useCallback(
    (beatmapId: number, requiredRatePct = 100): boolean => {
      const list = rateAccByBeatmap[String(beatmapId)];
      if (!list || list.length === 0) return false;
      return list.some((e) => e.rate >= requiredRatePct);
    },
    [rateAccByBeatmap]
  );

  const bestAccAtRate = useCallback(
    (beatmapId: number, requiredRatePct = 100): number | undefined => {
      const list = rateAccByBeatmap[String(beatmapId)];
      if (!list || list.length === 0) return undefined;
      let best: number | undefined;
      for (const e of list) {
        if (e.rate >= requiredRatePct && (best === undefined || e.acc > best)) best = e.acc;
      }
      return best;
    },
    [rateAccByBeatmap]
  );

  const loadPlayedIds = useCallback(async () => {
    try {
      const [ids, accMap, rateMap] = await Promise.all([
        invoke<number[]>("get_played_beatmap_ids"),
        invoke<Record<string, number>>("get_best_acc_by_beatmap"),
        invoke<Record<string, RateAccEntry[]>>("get_rate_acc_by_beatmap"),
      ]);
      setPlayedBeatmapIds(new Set(ids));
      setBestAccByBeatmap(accMap);
      setRateAccByBeatmap(rateMap);
      playedIdsLoadedRef.current = true;
      setPlayedIdsLoaded(true);
      try {
        const rep = await invoke<{ retry_summaries?: { beatmap_id: number }[] }>("get_progress_report");
        if (rep?.retry_summaries) setRetriedIds(new Set(rep.retry_summaries.map((r) => r.beatmap_id)));
      } catch {}
    } catch {
      // ignore transient errors
    }
  }, []);

  const pollLiveProgress = useCallback(
    async (forceApi = false): Promise<boolean> => {
      if (!configured) return false;
      if (livePollInFlightRef.current) {
        return livePollInFlightPromiseRef.current ?? false;
      }
      livePollInFlightRef.current = true;
      const task = (async (): Promise<boolean> => {
        try {
          const snap = await invoke<LiveSyncSnapshot>("poll_live_progress", { forceApi });
          if (snap.throttled) return Boolean(snap.api_ok);
          if (snap.changed || !playedIdsLoadedRef.current) {
            setPlayedBeatmapIds(new Set(snap.completed_beatmap_ids));
            setBestAccByBeatmap(snap.best_acc_by_beatmap);
            setRateAccByBeatmap(snap.rate_acc_by_beatmap ?? {});
            playedIdsLoadedRef.current = true;
            setPlayedIdsLoaded(true);
            if (snap.warmup_progress) {
              setWarmupProgress(snap.warmup_progress);
            }
            if (prevLuckyStatusRef.current === "active") {
              if (snap.lucky_status === "cleared") pushToast(t("toastLuckyCleared"), "success");
              else if (snap.lucky_status === "failed") pushToast(t("toastLuckyFailed"), "error");
            }
            prevLuckyStatusRef.current = snap.lucky_status;
            if (snap.changed) {
              setLiveSyncVersion((v) => v + 1);
              try {
                const rep = await invoke<{ retry_summaries?: { beatmap_id: number }[] }>("get_progress_report");
                if (rep?.retry_summaries) setRetriedIds(new Set(rep.retry_summaries.map((r) => r.beatmap_id)));
              } catch {}
            }
          }
          return Boolean(snap.api_ok);
        } catch {
          // ignore transient offline / rate-limit errors
          return false;
        } finally {
          livePollInFlightRef.current = false;
          livePollInFlightPromiseRef.current = null;
        }
      })();
      livePollInFlightPromiseRef.current = task;
      return task;
    },
    [configured, pushToast, t]
  );

  const syncScoresBeforeNewSession = useCallback(async (): Promise<boolean> => {
    if (!configured) return false;
    let timer: number | undefined;
    try {
      const timeoutPromise = new Promise<boolean>((resolve) => {
        timer = window.setTimeout(() => resolve(false), 5_000);
      });
      return await Promise.race([pollLiveProgress(true), timeoutPromise]);
    } catch {
      return false;
    } finally {
      if (timer !== undefined) window.clearTimeout(timer);
    }
  }, [configured, pollLiveProgress]);

  useEffect(() => {
    if (!configured) return;
    let disposed = false;
    let timer: number | undefined;

    void loadPlayedIds();

    const schedule = (delayMs: number) => {
      if (disposed) return;
      timer = window.setTimeout(() => {
        if (disposed) return;
        void pollLiveProgress(false).finally(() => {
          const isFast = Date.now() < fastModeUntilRef.current;
          const nextDelay = isFast ? 5_000 : document.visibilityState === "hidden" ? 18_000 : 10_000;
          schedule(nextDelay);
        });
      }, delayMs);
    };

    void pollLiveProgress(false).finally(() => schedule(10_000));

    const onFocusOrVisible = () => {
      if (document.visibilityState === "hidden") return;
      const now = Date.now();
      if (now - lastFocusPollRef.current < 2_500) return;
      lastFocusPollRef.current = now;
      void pollLiveProgress(false);
    };

    window.addEventListener("focus", onFocusOrVisible);
    document.addEventListener("visibilitychange", onFocusOrVisible);

    return () => {
      disposed = true;
      if (timer !== undefined) window.clearTimeout(timer);
      window.removeEventListener("focus", onFocusOrVisible);
      document.removeEventListener("visibilitychange", onFocusOrVisible);
    };
  }, [configured, loadPlayedIds, pollLiveProgress]);

  const autoScanLazerEnabled = config?.auto_scan_lazer ?? true;
  useEffect(() => {
    if (!configured) return;
    void invoke<{ rc_dan: number; rc_dan_label: string; ln_dan: number; ln_dan_label: string } | null>("get_dan_summary")
      .then((res) => {
        if (res && Number.isFinite(res.rc_dan) && res.rc_dan > 0) {
          setDanSummary({
            rc_dan: res.rc_dan,
            rc_dan_label: res.rc_dan_label,
            ln_dan: res.ln_dan,
            ln_dan_label: res.ln_dan_label,
          });
        }
      })
      .catch(() => {});
  }, [configured, liveSyncVersion]);

  useEffect(() => {
    if (!configured || !autoScanLazerEnabled) return;
    const timer = window.setInterval(() => {
      if (document.hidden || !document.hasFocus()) return;
      void invoke<LazerScanSummary | null>("run_silent_lazer_scan")
        .then((sum) => {
          if (sum && sum.indexed_4k > 0) {
            void loadSkillProfiles();
            pushToast(
              `${t("toastAutoLazerScannedPrefix")} ${sum.indexed_4k} ${t("toastAutoLazerScannedSuffix")}`,
              "success"
            );
          }
        })
        .catch(() => null);
    }, 600_000);
    return () => window.clearInterval(timer);
  }, [configured, autoScanLazerEnabled, loadSkillProfiles, pushToast, t]);

  const handleConnect = async (
    username: string,
    clientId: string,
    clientSecret: string,
    lazerPath = ""
  ) => {
    const p = await invoke<PlayerProfile>("save_and_connect", {
      username,
      clientId,
      clientSecret: clientSecret || null,
      lazerPath: lazerPath || null,
    });
    const init = await invoke<InitialStateResponse>("get_initial_state");
    setConfigured(init.configured);
    setHasApiKeys(init.has_api_keys);
    setConfig(init.config);
    setTotalBeatmaps(init.beatmaps_count);
    setProfile(p);
    syncAvatar(p);
    pushToast(`${t("toastConnectedAs")} ${p.username}!`, "success");
    await loadQueue();
    await loadSkillProfiles();
    await loadWarmupPlan("");
    await loadWarmupState();
    await checkWarmupProgress(true);
    void invoke<number>("run_silent_auto_sync").catch(() => 0);
    if (init.config?.auto_scan_lazer !== false) {
      void invoke<LazerScanSummary | null>("run_silent_lazer_scan")
        .then((sum) => {
          if (sum && sum.indexed_4k > 0) {
            void loadSkillProfiles();
            pushToast(
              `${t("toastAutoLazerScannedPrefix")} ${sum.indexed_4k} ${t("toastAutoLazerScannedSuffix")}`,
              "success"
            );
          }
        })
        .catch(() => null);
    }
  };

  const handleRefreshProfile = async () => {
    try {
      const p = await invoke<PlayerProfile>("refresh_profile");
      setProfile(p);
      syncAvatar(p);
      await loadSkillProfiles();
      pushToast(t("toastProfileUpdated"), "success");
      if (activeTab === "warmup") {
        await loadWarmupPlan();
      }
    } catch (err) {
      pushToast(
        typeof err === "string" ? translateBackend(err) : t("toastProfileError"),
        "error"
      );
    }
  };

  const handleToggleAutoScanLazer = async (enabled: boolean) => {
    try {
      const saved = await invoke<boolean>("set_auto_scan_lazer", { enabled });
      setConfig((prev) => (prev ? { ...prev, auto_scan_lazer: saved } : prev));
      pushToast(
        saved ? t("toastAutoLazerEnabled") : t("toastAutoLazerDisabled"),
        "info"
      );
      if (saved) {
        void invoke<LazerScanSummary | null>("run_silent_lazer_scan")
          .then((sum) => {
            if (sum && sum.indexed_4k > 0) {
              void loadSkillProfiles();
              pushToast(
                `${t("toastAutoLazerScannedPrefix")} ${sum.indexed_4k} ${t("toastAutoLazerScannedSuffix")}`,
                "success"
              );
            }
          })
          .catch(() => null);
      }
    } catch (err) {
      pushToast(
        typeof err === "string" ? translateBackend(err) : t("toastLazerScanError"),
        "error"
      );
    }
  };

  const handleSyncLazerLibrary = async () => {
    try {
      const sum = await invoke<LazerScanSummary>("sync_lazer_library");
      await loadSkillProfiles();
      void invoke<InitialStateResponse>("get_initial_state")
        .then((s) => setTotalBeatmaps(s.beatmaps_count))
        .catch(() => null);
      pushToast(
        `${t("toastLazerScannedPrefix")} ${sum.indexed_4k} ${t("toastLazerScannedMid")}${sum.skipped_cached} ${t("toastLazerScannedSuffix")}`,
        "success"
      );
      if (activeTab === "warmup") await loadWarmupPlan();
      if (activeTab === "discover") await loadDiscoverCached();
    } catch (err) {
      pushToast(
        typeof err === "string" ? translateBackend(err) : t("toastLazerScanError"),
        "error"
      );
    }
  };

  const handleSyncMissingTop100 = async () => {
    try {
      const cnt = await invoke<number>("sync_missing_top100");
      await loadSkillProfiles();
      pushToast(
        `${t("toastTop100Prefix")} ${formatMapsets(cnt)} ${t("toastTop100Suffix")}`,
        "success"
      );
    } catch (err) {
      pushToast(
        typeof err === "string" ? translateBackend(err) : t("toastTop100Error"),
        "error"
      );
    }
  };

  const markBeatmapInLazerLocal = (beatmapId: number) => {
    setSessionOpenedIds((prev) => {
      if (prev.has(beatmapId)) return prev;
      const next = new Set(prev);
      next.add(beatmapId);
      return next;
    });
    const knownSetId =
      discoverItems.find((x) => x.beatmap.beatmap_id === beatmapId)?.beatmap.beatmapset_id ||
      ppFarmResult?.items.find((x) => x.beatmap_id === beatmapId)?.beatmapset_id ||
      pushResult?.items.find((x) => x.beatmap_id === beatmapId)?.beatmapset_id ||
      danResult?.items.find((x) => x.beatmap_id === beatmapId)?.beatmapset_id ||
      0;
    const matchesTarget = (bmid: number, setId: number) =>
      bmid === beatmapId || (knownSetId > 0 && setId === knownSetId);

    setDiscoverItems((prev) =>
      prev.map((x) =>
        matchesTarget(x.beatmap.beatmap_id, x.beatmap.beatmapset_id)
          ? { ...x, beatmap: { ...x.beatmap, in_lazer_library: true } }
          : x
      )
    );
    setPpFarmResult((prev) =>
      prev
        ? {
            ...prev,
            items: prev.items.map((x) =>
              matchesTarget(x.beatmap_id, x.beatmapset_id)
                ? { ...x, in_lazer_library: true }
                : x
            ),
          }
        : prev
    );
    setPushResult((prev) =>
      prev
        ? {
            ...prev,
            items: prev.items.map((x) =>
              matchesTarget(x.beatmap_id, x.beatmapset_id)
                ? { ...x, in_lazer_library: true }
                : x
            ),
          }
        : prev
    );
    setDanResult((prev) =>
      prev
        ? {
            ...prev,
            items: prev.items.map((x) =>
              matchesTarget(x.beatmap_id, x.beatmapset_id)
                ? { ...x, in_lazer_library: true }
                : x
            ),
          }
        : prev
    );
  };

  const handleOpenBeatmap = async (beatmapId: number, title?: string) => {
    activateFastPoll();
    setOpeningMapIds((prev) => ({ ...prev, [beatmapId]: true }));
    try {
      await invoke("open_beatmap_in_lazer", { beatmapId });
      markBeatmapInLazerLocal(beatmapId);
      pushToast(
        title
          ? `${t("toastOpeningNamedPrefix")} "${title}" ${t("toastOpeningNamedSuffix")}`
          : t("toastOpeningGeneric"),
        "info"
      );
    } catch (err) {
      pushToast(
        typeof err === "string" ? translateBackend(err) : t("toastOpenError"),
        "error"
      );
    } finally {
      setOpeningMapIds((prev) => ({ ...prev, [beatmapId]: false }));
    }
  };

  const handleToggleQueue = async (card: MapCardData) => {
    try {
      const added = await invoke<boolean>("toggle_queue", {
        card,
        add: !card.in_queue,
      });
      await loadQueue();
      pushToast(added ? t("toastQueueAdded") : t("toastQueueRemoved"), "success");
    } catch (err) {
      pushToast(
        typeof err === "string" ? translateBackend(err) : t("toastQueueError"),
        "error"
      );
    }
  };

  const handleVoteMusic = async (card: MapCardData, vote: 1 | -1) => {
    try {
      await invoke<number>("vote_music", {
        beatmapsetId: card.beatmapset_id,
        genreName: card.genre_name,
        languageName: card.language_name,
        artist: card.artist,
        tags: card.tags,
        vote,
      });
      await loadQueue();
    } catch (err) {
      pushToast(
        typeof err === "string" ? translateBackend(err) : t("toastVoteError"),
        "error"
      );
    }
  };

  const handleDismissBeatmap = async (beatmapId: number) => {
    try {
      await invoke("dismiss_beatmap", { beatmapId });
      setDismissedCount((c) => c + 1);
      setPpFarmResult((prev) =>
        prev ? { ...prev, items: prev.items.filter((x) => x.beatmap_id !== beatmapId) } : prev
      );
      setPushResult((prev) =>
        prev ? { ...prev, items: prev.items.filter((x) => x.beatmap_id !== beatmapId) } : prev
      );
      setDiscoverItems((prev) => prev.filter((x) => x.beatmap.beatmap_id !== beatmapId));
      setDanResult((prev) =>
        prev ? { ...prev, items: prev.items.filter((x) => x.beatmap_id !== beatmapId) } : prev
      );
      setQueueCards((prev) => prev.filter((x) => x.beatmap_id !== beatmapId));
      pushToast(t("toastMapHidden"), "info");
    } catch (err) {
      pushToast(
        typeof err === "string" ? translateBackend(err) : t("toastHideMapError"),
        "error"
      );
    }
  };

  const buildQueueCard = useCallback(
    (p: {
      beatmap_id: number;
      beatmapset_id: number;
      status: string;
      sr: number;
      bpm: number;
      drain_sec: number;
      ln_ratio: number;
      style: string;
      rate_pct?: number;
      in_lazer_library?: boolean;
      peer_count?: number;
      meta?: BeatmapWithMetrics["meta"];
      direct?: {
        title: string;
        artist: string;
        version: string;
        creator: string;
        genre_name: string;
        language_name: string;
        tags: string;
        favourite_count: number;
        play_count: number;
        chordjack_score: number;
        speedjack_score: number;
        density_profile: number[];
      };
    }): MapCardData => {
      const m = p.direct ?? p.meta;
      return {
        beatmap_id: p.beatmap_id,
        beatmapset_id: p.beatmapset_id,
        title: m?.title || `Beatmap #${p.beatmap_id}`,
        artist: m?.artist || t("unknownArtist"),
        version: m?.version || "4K",
        creator: m?.creator || "",
        status: p.status,
        star_rating: p.sr,
        effective_sr: p.sr,
        bpm: p.bpm,
        total_length: Math.round(p.drain_sec),
        hit_length: Math.round(p.drain_sec),
        avg_nps: 0,
        peak_nps: 0,
        ln_percent: Math.round(p.ln_ratio * 100),
        chordjack_score: m?.chordjack_score ?? 0,
        speedjack_score: m?.speedjack_score ?? 0,
        style_label: p.style.toUpperCase(),
        density_profile: m?.density_profile ?? [],
        genre_name: m?.genre_name ?? "",
        language_name: m?.language_name ?? "",
        tags: m?.tags ?? "",
        favourite_count: m?.favourite_count ?? 0,
        play_count: m?.play_count ?? 0,
        cover_url: p.beatmapset_id > 0 ? `https://assets.ppy.sh/beatmaps/${p.beatmapset_id}/covers/card@2x.jpg` : "",
        preview_url: p.beatmapset_id > 0 ? `https://b.ppy.sh/preview/${p.beatmapset_id}.mp3` : "",
        is_new: !p.in_lazer_library,
        in_queue: queueIds.has(p.beatmap_id),
        music_vote: 0,
        recommended_rate: p.rate_pct && p.rate_pct !== 100 ? p.rate_pct / 100 : null,
        recommendation_tag: null,
        warmup_stage: null,
        warmup_done: false,
        taste_match_score: 0,
        peer_count: p.peer_count ?? 0,
      };
    },
    [queueIds, t]
  );

  const runMapSearch = useCallback(
    async (forceOnline = false) => {
      const q = searchQuery.trim();
      if (!q) return;
      setSearchingMaps(true);
      setTabError(null);
      try {
        const res = await invoke<SearchMapsResponse>("search_and_fetch_maps", {
          query: q,
          forceOnline,
          limit: 30,
        });
        setSearchResp(res);
        if (res.downloaded_count > 0) {
          pushToast(
            lang === "en"
              ? `Downloaded ${res.downloaded_count} 4K maps into the app!`
              : `Pobrano ${res.downloaded_count} map 4K prosto do apki!`,
            "success"
          );
        }
      } catch (err) {
        const msg = typeof err === "string" ? translateBackend(err) : (lang === "en" ? "Map search error" : "Błąd wyszukiwania map");
        setTabError(msg);
        pushToast(msg, "error");
      } finally {
        setSearchingMaps(false);
      }
    },
    [searchQuery, pushToast, translateBackend, lang]
  );

  const openNotices = useCallback(async () => {
    try {
      if (!noticesText) {
        const txt = await invoke<string>("get_third_party_notices");
        setNoticesText(txt);
      }
    } catch {
      setNoticesText("MIT License - aleju03/mania-tracker, LeoBlackMT/osumania_map_analyser, etternagame/etterna (MinaCalc)");
    }
    setNoticesOpen(true);
  }, [noticesText]);

  const handleSyncPeerRecommendations = async () => {
    if (syncingPeers) return;
    setSyncingPeers(true);
    try {
      const res = await invoke<PeerSyncSummary>("sync_peer_recommendations", { force: true });
      if (res.skipped_ttl) {
        pushToast(t("toastPeersSkippedTtl"), "info");
      } else {
        pushToast(
          `${t("toastPeersSynced")} ${res.peers_fetched} (${res.entries_saved} ${t("toastPeersEntries")}, ${res.osu_files_fetched} .osu)`,
          "success"
        );
      }
      if (activeTab === "discover") {
        await loadDiscoverCached();
      } else if (activeTab === "push") {
        if (pushSubTab === "pp_farm") {
          await loadPpFarm(
            ppOnlyNew,
            includeStaminaTraps,
            ppStyleFilter,
            maxLnPercent,
            false
          );
        } else {
          await loadPushMode();
        }
      }
    } catch (err) {
      pushToast(
        typeof err === "string" ? translateBackend(err) : t("toastPeersError"),
        "error"
      );
    } finally {
      setSyncingPeers(false);
    }
  };

  const handleTogglePin = async () => {
    const next = !alwaysOnTop;
    setAlwaysOnTop(next);
    try {
      await getCurrentWindow().setAlwaysOnTop(next);
      pushToast(next ? t("windowPinned") : t("windowUnpinned"), "info");
    } catch {
      // ignore in browser preview
    }
  };

  const handleToggleCompact = async () => {
    const next = !compactMode;
    setCompactMode(next);
    try {
      const win = getCurrentWindow();
      await win.setSize(new LogicalSize(next ? 560 : 1240, 780));
    } catch {
      // ignore in browser preview
    }
  };

  const handleRefreshRecentScores = useCallback(
    async (force = false, subTab: PushSubTab = pushSubTab) => {
      const now = Date.now();
      if (!force && now - lastRecentRefreshRef.current < 20_000) {
        return;
      }
      lastRecentRefreshRef.current = now;
      setRefreshingScores(true);
      try {
        await invoke<number>("refresh_recent_scores");
        if (subTab === "pp_farm") {
          await loadPpFarm(ppOnlyNew, includeStaminaTraps, ppStyleFilter, maxLnPercent, false);
        } else {
          await loadPushMode(pushOnlyNew, pushTargetStyle);
        }
      } catch {
        // silent fallback if offline/rate-limited on auto-refresh
      } finally {
        setRefreshingScores(false);
      }
    },
    [
      includeStaminaTraps,
      loadPpFarm,
      loadPushMode,
      maxLnPercent,
      ppOnlyNew,
      pushOnlyNew,
      ppStyleFilter,
      pushSubTab,
      pushTargetStyle,
    ]
  );

  const loadDanBrowser = useCallback(
    async (
      fam: "rice" | "ln" = danFamily,
      tier: number = danTier,
      wide: boolean = danWide,
      sk: string = danSkill,
      rf: number | null = danRate,
      onlyNew: boolean = danOnlyNew,
      budget = 40
    ) => {
      setLoadingDans(true);
      setTabError(null);
      const seq = ++danReqSeqRef.current;
      try {
        const res = await invoke<DanBrowserResult>("get_dan_browser_recommendations", {
          family: fam,
          targetDan: tier,
          wideRange: wide,
          skillTile: sk === "all" ? null : sk,
          rateFilter: rf,
          onlyNewUnplayed: onlyNew,
          analyzeBudget: budget,
          limit: 60,
        });
        if (seq !== danReqSeqRef.current) return;
        setDanResult(res);
      } catch (err) {
        if (seq !== danReqSeqRef.current) return;
        const msg = typeof err === "string" ? translateBackend(err) : (lang === "en" ? "Failed to load Dan maps" : "Błąd ładowania map Dan");
        setTabError(msg);
      } finally {
        if (seq === danReqSeqRef.current) setLoadingDans(false);
      }
    },
    [danFamily, danTier, danWide, danSkill, danRate, danOnlyNew, translateBackend, lang]
  );

  const warmupSkippedToday = skippedDate === todayKey;
  const tabsUnlocked = warmupCount >= 3 || warmupSkippedToday;
  const isTabLocked = (tab: ExtendedTab) => !tabsUnlocked && LOCKED_UNTIL_WARMUP.includes(tab);
  const lockIcon = (tab: ExtendedTab) => isTabLocked(tab) ? <Lock size={12} style={{ opacity: 0.72, marginLeft: 2 }} /> : null;

  const switchTab = (tab: ExtendedTab) => {
    const curDay = todayLocalKey();
    if (curDay !== todayKey) setTodayKey(curDay);
    const nextIdx = TAB_ORDER.indexOf(tab);
    if (nextIdx !== -1 && nextIdx !== prevTabIdxRef.current) {
      setTabDir(nextIdx > prevTabIdxRef.current ? "right" : "left");
      prevTabIdxRef.current = nextIdx;
    }
    setActiveTab(tab);
    const lockedNow = !(warmupCount >= 3 || skippedDate === curDay) && LOCKED_UNTIL_WARMUP.includes(tab);
    if (lockedNow) return;
    setTabError(null);
    if (tab === "warmup") {
      void loadWarmupPlan();
    } else if (tab === "discover") {
      void loadDiscoverCached();
    } else if (tab === "push") {
      if (pushSubTab === "pp_farm") {
        void loadPpFarm();
      } else {
        void loadPushMode();
      }
      void handleRefreshRecentScores(false, pushSubTab);
    } else if (tab === "dans") {
      void loadDanBrowser();
    } else if (tab === "queue") {
      void loadQueue();
    }
  };

  const handleSkillClick = (skillName: string) => {
    const next = { ...filters, style: skillName, page_offset: 0 };
    setFilters(next);
    setActiveTab("discover");
    void loadDiscoverCached(next, discoverOnlyNew);
  };

  const handleDeepSearch = async () => {
    const lnOverride = activeTab === "discover" ? filters.max_ln_percent : maxLnPercent;
    await runShardScan(true, lnOverride);
    if (activeTab === "push") {
      if (pushSubTab === "pp_farm") await loadPpFarm(ppOnlyNew, includeStaminaTraps, ppStyleFilter, maxLnPercent, false);
      else await loadPushMode();
    } else if (activeTab === "discover") {
      await loadDiscoverCached();
    }
  };

  const handleSearchAllMaps = async () => {
    if (searchingAll || scanningDeep || syncingPeers) return;
    if (!hasApiKeys) {
      pushToast(t("configureKeysToast"), "error");
      setSettingsOpen(true);
      return;
    }
    setSearchingAll(true);
    setCancellingScan(false);
    setTabError(null);
    let peerCount = 0;
    let shardCount = 0;
    try {
      let cancelledByUser = false;
      try {
        setSyncingPeers(true);
        const peerRes = await invoke<PeerSyncSummary>("sync_peer_recommendations", { force: false });
        if (!peerRes.skipped_ttl) {
          peerCount = peerRes.osu_files_fetched;
        }
      } catch (err) {
        if (typeof err === "string" && err.includes("Anulowano")) {
          cancelledByUser = true;
        }
      } finally {
        setSyncingPeers(false);
      }
      if (cancelledByUser) return;

      shardCount = await runShardScan(true, 100);

      try {
        await invoke<number>("refresh_recent_scores");
      } catch {
        // ignore offline/rate limit on recent scores
      }

      if (activeTab === "warmup") {
        await loadWarmupPlan();
      } else if (activeTab === "discover") {
        await loadDiscoverCached();
      } else if (activeTab === "push") {
        if (pushSubTab === "pp_farm") {
          await loadPpFarm(ppOnlyNew, includeStaminaTraps, ppStyleFilter, maxLnPercent, false);
        } else {
          await loadPushMode();
        }
      } else if (activeTab === "queue") {
        await loadQueue();
      }

      pushToast(
        `${t("searchAllDonePrefix")} ${shardCount + peerCount} ${t("toastShardsIndexedSuffix")}`,
        "success"
      );
    } finally {
      setSearchingAll(false);
      setCancellingScan(false);
    }
  };

  // In "personal" mode preserve backend order strictly (fit + smoothness multipliers).
  // In "max_pp" mode keep legacy grouping (+ΔPP >= 0.05 before 0.0 ΔPP sorted by potential_pp).
  // Must stay above any conditional returns to preserve React hook call order.
  const sortedPpFarmItems: PpFarmItem[] = useMemo(() => {
    const items = ppFarmResult?.items ?? [];
    if (items.length <= 1) return items;
    if (ppRankMode === "personal") return items;
    const positive: PpFarmItem[] = [];
    const zeroOrNegative: PpFarmItem[] = [];
    for (const item of items) {
      if (item.delta_pp >= 0.05) {
        positive.push(item);
      } else {
        zeroOrNegative.push(item);
      }
    }
    zeroOrNegative.sort((a, b) => b.potential_pp - a.potential_pp);
    return [...positive, ...zeroOrNegative];
  }, [ppFarmResult?.items, ppRankMode]);

  // Must stay above any conditional returns to preserve React hook call order.
  const displayedDiscoverItems = useMemo(() => {
    if (!discoverOnlyNew) return discoverItems;
    const blockedSets = new Set<number>();
    for (const row of discoverItems) {
      const bmid = row.beatmap.beatmap_id;
      const setId = row.beatmap.beatmapset_id;
      const isOwnedOrPlayed =
        row.beatmap.in_lazer_library ||
        sessionOpenedIds.has(bmid) ||
        (playedIdsLoaded && playedBeatmapIds.has(bmid));
      if (setId > 0 && isOwnedOrPlayed) {
        blockedSets.add(setId);
      }
    }
    return discoverItems.filter((row) => {
      const bmid = row.beatmap.beatmap_id;
      const setId = row.beatmap.beatmapset_id;
      if (row.beatmap.in_lazer_library || sessionOpenedIds.has(bmid)) return false;
      if (playedIdsLoaded && playedBeatmapIds.has(bmid)) return false;
      if (setId > 0 && blockedSets.has(setId)) return false;
      return true;
    });
  }, [discoverItems, discoverOnlyNew, sessionOpenedIds, playedIdsLoaded, playedBeatmapIds]);

  useEffect(() => {
    const syncDay = () => {
      const cur = todayLocalKey();
      setTodayKey((prev) => (prev === cur ? prev : cur));
      try {
        const stored = window.localStorage.getItem(WARMUP_SKIP_KEY) ?? "";
        setSkippedDate((prev) => (prev === stored ? prev : stored));
      } catch {}
    };
    window.addEventListener("focus", syncDay);
    document.addEventListener("visibilitychange", syncDay);
    const timer = window.setInterval(syncDay, 60_000);
    return () => {
      window.removeEventListener("focus", syncDay);
      document.removeEventListener("visibilitychange", syncDay);
      window.clearInterval(timer);
    };
  }, []);

  useEffect(() => {
    if (booting) return;
    if (prevTabsUnlockedRef.current === false && tabsUnlocked && LOCKED_UNTIL_WARMUP.includes(activeTab)) {
      switchTab(activeTab);
    }
    prevTabsUnlockedRef.current = tabsUnlocked;
  }, [booting, tabsUnlocked, activeTab]);

  useEffect(() => {
    if (!warmupProgress) return;
    if (prevWarmupCountRef.current !== null && prevWarmupCountRef.current < 3 && warmupCount >= 3) {
      pushToast(lang === "en" ? "Warm-up 3/3 complete! All tabs unlocked." : "Rozgrzewka 3/3 uko\u0144czona! Wszystkie zak\u0142adki odblokowane.", "success");
    }
    prevWarmupCountRef.current = warmupCount;
  }, [warmupProgress, warmupCount, lang, pushToast]);

  useEffect(() => {
    const idx = TAB_ORDER.indexOf(activeTab);
    if (idx !== -1 && idx !== prevTabIdxRef.current) {
      setTabDir(idx > prevTabIdxRef.current ? "right" : "left");
      prevTabIdxRef.current = idx;
    }
    const nav = navRef.current;
    if (!nav) return;
    const measure = () => {
      const el = nav.querySelector<HTMLButtonElement>(".nav-tab.active");
      if (!el) return;
      setNavIndicator({ x: el.offsetLeft, y: el.offsetTop, w: el.offsetWidth, h: el.offsetHeight, ready: true });
    };
    measure();
    const raf = window.requestAnimationFrame(measure);
    const ro = new ResizeObserver(measure);
    ro.observe(nav);
    window.addEventListener("resize", measure);
    return () => { window.cancelAnimationFrame(raf); ro.disconnect(); window.removeEventListener("resize", measure); };
  }, [activeTab, lang, queueCards.length, warmupCount, configured, booting, compactMode, warmupSkippedToday]);

  if (booting) {
    return (
      <div className="app-shell">
        <div className="skeleton-card" style={{ height: 64 }} />
        <div className="skeleton-card" style={{ height: 96 }} />
        <div className="cards-grid three">
          <div className="skeleton-card" />
          <div className="skeleton-card" />
          <div className="skeleton-card" />
        </div>
      </div>
    );
  }

  if (!configured) {
    return <Onboarding onConnect={(u, cid, sec) => handleConnect(u, cid, sec, "")} />;
  }

  const effectiveComfort = profile ? Math.max(1.0, profile.comfort_sr) : 3.0;

  const displayedSkillPills = (() => {
    const core = ["tech", "stamina", "speed", "cj", "ln", "stream", "js", "hs"];
    const byName = new Map(skillProfiles.map((s) => [s.skill_name.toLowerCase(), s]));
    const picked = core
      .map((k) => byName.get(k))
      .filter((x): x is SkillProfileRecord => Boolean(x));
    if (picked.length >= 4) return picked;
    if (profile) {
      return [
        { skill_name: "tech", comfort_level: profile.skills.tech / 12, comfort_bpm: profile.comfort_bpm, median_acc_305: 96, misses_per_1k: 0, sample_count: 0, is_estimated: true, updated_at: 0 },
        { skill_name: "stamina", comfort_level: profile.skills.stamina / 12, comfort_bpm: profile.comfort_bpm, median_acc_305: 96, misses_per_1k: 0, sample_count: 0, is_estimated: true, updated_at: 0 },
        { skill_name: "speed", comfort_level: profile.skills.speed / 12, comfort_bpm: profile.comfort_bpm, median_acc_305: 96, misses_per_1k: 0, sample_count: 0, is_estimated: true, updated_at: 0 },
        { skill_name: "cj", comfort_level: profile.skills.jack / 12, comfort_bpm: profile.comfort_bpm, median_acc_305: 96, misses_per_1k: 0, sample_count: 0, is_estimated: true, updated_at: 0 },
      ];
    }
    return [];
  })();

  const parsedMinPp = parseOptionalPp(ppMinInput);
  const parsedMaxPp = parseOptionalPp(ppMaxInput);

  const pushBaseFiltered: PushItem[] = (pushResult?.items ?? []).filter((item) => {
    if (parsedMinPp !== null && item.potential_pp < parsedMinPp) return false;
    if (parsedMaxPp !== null && item.potential_pp > parsedMaxPp) return false;
    return true;
  });
  const pushVisibleItems: PushItem[] = pushBaseFiltered;

  const coreSkillsAllZero =
    displayedSkillPills.length > 0 &&
    displayedSkillPills.every((s) => s.comfort_level <= 0.001);
  const noWarmupStages = !loadingWarmup && (!warmupPlan || warmupPlan.stages.length === 0);
  const isCompletelyEmptyDb =
    totalBeatmaps !== null ? totalBeatmaps === 0 : noWarmupStages && coreSkillsAllZero;
  const isSmallDb =
    totalBeatmaps !== null
      ? totalBeatmaps < 20
      : noWarmupStages || Boolean(warmupPlan?.library_too_small) || coreSkillsAllZero;
  const showOnboardingGuide =
    (activeTab === "warmup" || activeTab === "discover" || activeTab === "push") &&
    (isCompletelyEmptyDb || (!guideDismissed && isSmallDb));

  return (
    <div className={`app-shell ${compactMode ? "compact" : ""}`}>
      {/* Top navigation & window controls */}
      <header className="topbar">
        <nav className="nav-tabs" ref={navRef}>
          <span className="nav-active-pill" aria-hidden="true" style={{ transform: `translate3d(${navIndicator.x}px, ${navIndicator.y}px, 0)`, width: `${navIndicator.w}px`, height: `${navIndicator.h}px`, opacity: navIndicator.ready ? 1 : 0 }} />
          <button
            type="button"
            className={`nav-tab ${activeTab === "warmup" ? "active" : ""}`}
            onClick={() => switchTab("warmup")}
          >
            <Flame size={15} />
            {t("tabWarmup")}
            <span className="tab-badge">{warmupCount}/3</span>
          </button>

          <button
            type="button"
            className={`nav-tab ${activeTab === "discover" ? "active" : ""}`}
            onClick={() => switchTab("discover")}
          >
            <Sparkles size={15} />
            {t("tabDiscover")}{lockIcon("discover")}
          </button>

          <button
            type="button"
            className={`nav-tab ${activeTab === "weekly" ? "active" : ""}`}
            onClick={() => switchTab("weekly")}
            title={lang === "en" ? "New 4K maps ranked this week (auto-checks & downloads)" : "Nowe mapy 4K z tego tygodnia (auto-sprawdzanie i pobieranie)"}
          >
            <Calendar size={15} />
            {lang === "en" ? "New" : "Nowe"}{lockIcon("weekly")}
          </button>

          <button
            type="button"
            className={`nav-tab ${activeTab === "push" ? "active" : ""}`}
            onClick={() => switchTab("push")}
            title={t("tabPushPpTitle")}
          >
            <TrendingUp size={15} />
            {t("tabPushPp")}{lockIcon("push")}
          </button>

          <button
            type="button"
            className={`nav-tab ${activeTab === "dans" ? "active" : ""}`}
            onClick={() => switchTab("dans")}
            title={lang === "en" ? "Browse maps by exact skill and Dan tier" : "Szukaj map po dokładnym skillu i poziomie Dan"}
          >
            <Trophy size={15} />
            {lang === "en" ? "Dans" : "Dany"}{lockIcon("dans")}
          </button>

          <button
            type="button"
            className={`nav-tab ${activeTab === "progress" ? "active" : ""}`}
            onClick={() => switchTab("progress")}
            title={lang === "en" ? "Weekly improvement & Before -> Now" : "Wykres post\u0119pu i por\u00f3wnania Przed \u2192 Teraz"}
          >
            <Activity size={15} />
            {lang === "en" ? "Progress" : "Post\u0119p"}
          </button>

          <button
            type="button"
            className={`nav-tab ${activeTab === "practice" ? "active" : ""}`}
            onClick={() => switchTab("practice")}
            title={lang === "en" ? "Daily Dan training session (auto-rotating weak skills)" : "Dzienna sesja treningowa pod s\u0142absze skille (auto-rotacja, dan-calc)"}
          >
            <Target size={15} />
            {lang === "en" ? "Train" : "Trening"}{lockIcon("practice")}
          </button>

          <button
            type="button"
            className={`nav-tab ${activeTab === "lucky" ? "active" : ""}`}
            onClick={() => switchTab("lucky")}
          >
            <Dices size={15} />
            {t("tabLucky")}{lockIcon("lucky")}
          </button>

          <button
            type="button"
            className={`nav-tab ${activeTab === "queue" ? "active" : ""}`}
            onClick={() => switchTab("queue")}
          >
            <Bookmark size={15} />
            {t("tabQueue")}
            {queueCards.length > 0 && <span className="tab-badge">{queueCards.length}</span>}
          </button>
        </nav>

        <div className="window-actions">
          <button
            type="button"
            className={`icon-btn ${compactMode ? "active" : ""}`}
            onClick={handleToggleCompact}
            title={compactMode ? t("fullViewTitle") : t("compactModeTitle")}
          >
            {compactMode ? <Maximize2 size={15} /> : <Minimize2 size={15} />}
          </button>
          <button
            type="button"
            className={`icon-btn ${alwaysOnTop ? "active" : ""}`}
            onClick={handleTogglePin}
            title={t("pinWindowTitle")}
          >
            <Pin size={15} />
          </button>
          <div className="lang-switch" role="group" aria-label={t("languageLabel")}>
            <button
              type="button"
              className={`lang-switch-btn ${lang === "pl" ? "active" : ""}`}
              onClick={() => setLang("pl")}
            >
              PL
            </button>
            <button
              type="button"
              className={`lang-switch-btn ${lang === "en" ? "active" : ""}`}
              onClick={() => setLang("en")}
            >
              EN
            </button>
          </div>
          <button
            type="button"
            className="icon-btn"
            onClick={() => setSettingsOpen(true)}
            title={t("settingsTitle")}
          >
            <Settings size={15} />
          </button>
        </div>
      </header>

      {updateInfo && updateInfo.has_update && !updateDismissed && (
        <div
          className="warmup-bar"
          style={{
            borderColor: "rgba(116, 224, 152, 0.45)",
            justifyContent: "space-between",
            gap: 10,
            flexWrap: "wrap",
          }}
        >
          <span style={{ fontSize: 13 }}>
            {lang === "en" ? "New update available:" : "Dostępna nowa wersja:"}{" "}
            <strong style={{ color: "var(--text)" }}>{updateInfo.latest_version}</strong>{" "}
            <span style={{ color: "var(--text-muted)" }}>
              ({lang === "en" ? "current" : "obecna"}: v{updateInfo.current_version})
            </span>
          </span>
          <div style={{ display: "flex", gap: 8, alignItems: "center" }}>
            <button
              type="button"
              className="btn-primary"
              disabled={updatingApp}
              onClick={() => {
                if (updateInfo.download_url) {
                  setUpdatingApp(true);
                  void invoke<string>("download_app_update", {
                    url: updateInfo.download_url,
                    version: updateInfo.latest_version,
                  })
                    .then(() => {
                      pushToast(
                        lang === "en"
                          ? "Updater launched — installing & restarting..."
                          : "Aktualizator uruchomiony — instaluję i restartuję...",
                        "success"
                      );
                    })
                    .catch((err) => {
                      pushToast(
                        typeof err === "string"
                          ? err
                          : lang === "en"
                            ? "Update download failed"
                            : "Nie udało się pobrać aktualizacji",
                        "error"
                      );
                    })
                    .finally(() => setUpdatingApp(false));
                } else {
                  window.open(updateInfo.release_url, "_blank");
                }
              }}
            >
              {updatingApp ? (
                <Loader2 size={14} style={{ animation: "spin 1s linear infinite" }} />
              ) : (
                <ExternalLink size={14} />
              )}
              {updatingApp
                ? lang === "en"
                  ? "Downloading..."
                  : "Pobieram..."
                : lang === "en"
                  ? "Download & install"
                  : "Pobierz i zainstaluj"}
            </button>
            <button
              type="button"
              className="btn-secondary"
              onClick={() => setUpdateDismissed(true)}
            >
              {lang === "en" ? "Later" : "Później"}
            </button>
          </div>
        </div>
      )}

      {/* Shared shard scan / rate-limit / missing API keys banner */}
      {!hasApiKeys && (
        <div className="hint-box" style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 10 }}>
          <span>{t("missingApiKeysBanner")}</span>
          <button type="button" className="btn-secondary" onClick={() => setSettingsOpen(true)}>
            {t("setKeysBtn")}
          </button>
        </div>
      )}

      {scanProgress && (scanProgress.is_running || scanProgress.is_rate_limited) && (
        <div
          className="warmup-bar"
          style={{
            borderColor: scanProgress.is_rate_limited ? "rgba(233, 117, 117, 0.45)" : undefined,
          }}
        >
          <div style={{ display: "flex", alignItems: "center", gap: 10, flexWrap: "wrap" }}>
            {scanProgress.is_running ? (
              <Loader2 size={15} style={{ color: "var(--accent)", animation: "spin 1s linear infinite" }} />
            ) : (
              <AlertTriangle size={15} style={{ color: "#f4a4a4" }} />
            )}
            <span style={{ fontSize: 13 }}>{translateBackend(scanProgress.message)}</span>
          </div>
          <div style={{ display: "flex", alignItems: "center", gap: 8, flexWrap: "wrap" }}>
            {scanProgress.total_shards > 0 && (
              <span className="badge">
                {t("shardProgressPrefix")} {scanProgress.current_shard}/{scanProgress.total_shards} · {t("shardDownloadedPrefix")}{" "}
                {formatMapsets(scanProgress.downloaded_sets)}
              </span>
            )}
            {scanProgress.is_running && (
              <button
                type="button"
                className="btn-stop"
                disabled={cancellingScan}
                onClick={() => void handleCancelScan()}
              >
                <Square size={12} fill="currentColor" />
                {t("stopScanBtn")}
              </button>
            )}
          </div>
        </div>
      )}

      {tabError && (
        <div
          className="hint-box"
          style={{
            borderColor: "rgba(233, 117, 117, 0.45)",
            color: "#f4a4a4",
            display: "flex",
            alignItems: "center",
            gap: 8,
          }}
        >
          <AlertTriangle size={15} />
          <span>{tabError}</span>
        </div>
      )}

      {/* Getting Started / Onboarding guide banner */}
      {showOnboardingGuide && (
        <section className="guide-banner">
          <div className="guide-header">
            <div>
              <h2 style={{ fontSize: 15.5, fontWeight: 700, color: "#fff" }}>
                {t("guideTitle")}
              </h2>
              <p style={{ fontSize: 13, color: "var(--text-muted)", marginTop: 2 }}>
                {t("guideSubtitle")}
              </p>
            </div>
            {!isCompletelyEmptyDb && (
              <button type="button" className="btn-secondary" onClick={dismissGuide}>
                {t("guideDismiss")}
              </button>
            )}
          </div>

          <div className="guide-steps">
            <div className="guide-step">
              <div>
                <div style={{ fontWeight: 600, fontSize: 13.5, color: "#fff" }}>
                  {t("guideStep1Title")}
                </div>
                <p style={{ fontSize: 12.5, color: "var(--text-muted)", marginTop: 4 }}>
                  {t("guideStep1Desc")}
                </p>
              </div>
              <div>
                <button
                  type="button"
                  className="btn-primary"
                  onClick={() => void handleSyncLazerLibrary()}
                >
                  <FolderSearch size={14} />
                  {t("guideStep1Btn")}
                </button>
              </div>
            </div>

            <div className="guide-step">
              <div>
                <div style={{ fontWeight: 600, fontSize: 13.5, color: "#fff" }}>
                  {t("guideStep2Title")}
                </div>
                <p style={{ fontSize: 12.5, color: "var(--text-muted)", marginTop: 4 }}>
                  {t("guideStep2Desc")}
                </p>
              </div>
              <div>
                <button
                  type="button"
                  className="btn-secondary"
                  disabled={scanningDeep}
                  onClick={() => void handleDeepSearch()}
                >
                  {scanningDeep ? (
                    <Loader2 size={14} style={{ animation: "spin 1s linear infinite" }} />
                  ) : (
                    <Search size={14} />
                  )}
                  {t("guideStep2Btn")}
                </button>
              </div>
            </div>
          </div>

          <div className="guide-tip">
            <strong style={{ color: "var(--text)" }}>{t("guidePpTipPrefix")}</strong>{" "}
            {t("guidePpTipBody")}
          </div>
        </section>
      )}

      <div key={activeTab} className={`tab-stage tab-from-${tabDir}`}>
      {isTabLocked(activeTab) ? (
        <div className="warmup-gate-card">
          <Lock size={28} color="#f472b6" />
          <strong style={{ fontSize: 17 }}>{lang === "en" ? "Finish your warm-up first (3/3)" : "Najpierw zr\u00f3b rozgrzewk\u0119 (3/3)"}</strong>
          <div className="progress-dots" style={{ justifyContent: "center" }}>
            <span className={`progress-dot ${warmupProgress?.stage1_done ? "done" : ""}`} />
            <span className={`progress-dot ${warmupProgress?.stage2_done ? "done" : ""}`} />
            <span className={`progress-dot ${warmupProgress?.stage3_done ? "done" : ""}`} />
          </div>
          <p style={{ fontSize: 13, color: "var(--text-muted)", maxWidth: 440, lineHeight: 1.5, margin: 0 }}>{lang === "en" ? `Progress: ${warmupCount}/3. Clearing all 3 warm-up stages unlocks Discover, New, Push & PP, Dans, Train and Lucky Map. Progress and Queue stay open.` : `Post\u0119p: ${warmupCount}/3. Uko\u0144czenie 3 etap\u00f3w odblokuje Odkrywaj, Nowe, Push & PP, Dany, Trening i Lucky Map. Post\u0119p i Kolejka s\u0105 zawsze otwarte.`}</p>
          <div style={{ display: "flex", gap: 10, flexWrap: "wrap", justifyContent: "center", marginTop: 4 }}>
            <button type="button" className="btn-primary" onClick={() => switchTab("warmup")}><Flame size={15} />{lang === "en" ? "Go to Warm-up" : "Przejd\u017a do Rozgrzewki"}</button>
            <button type="button" className="btn-secondary" onClick={() => { const k = todayLocalKey(); setTodayKey(k); setSkippedDate(k); try { window.localStorage.setItem(WARMUP_SKIP_KEY, k); } catch {} pushToast(lang === "en" ? "Tabs unlocked for today!" : "Odblokowano zak\u0142adki na dzi\u015b!", "info"); }}>{lang === "en" ? "Skip for today" : "Pomi\u0144 na dzi\u015b"}</button>
          </div>
        </div>
      ) : (
      <>
      {/* WARMUP TAB */}
      {activeTab === "warmup" && (
        <>
          {profile && (
            <section className="level-strip">
              <div className="level-summary" style={{ flex: "1 1 320px", minWidth: 260 }}>
                <div className="avatar-ring">
                  {avatarSrc ? (
                    <img
                      className="avatar-img"
                      src={avatarSrc}
                      alt={profile.username}
                      onError={handleAvatarError}
                    />
                  ) : (
                    <div className="avatar-fallback" title={profile.username}>
                      {profile.username.slice(0, 1).toUpperCase()}
                    </div>
                  )}
                </div>
                <div style={{ flex: 1, minWidth: 0 }}>
                  <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", gap: 10, flexWrap: "wrap" }}>
                    <div
                      style={{ display: "flex", alignItems: "center", gap: 6 }}
                      title={`${t("comfortTooltipPrefix")} (${profile.recent_valid_count} ${t("comfortTooltipMaps")}: ${profile.recent_median_sr.toFixed(2)}★) + Top 100 (${profile.top_mid_sr.toFixed(2)}★). ${t("comfortTooltipPeak")}: ${profile.top_peak_sr.toFixed(2)}★. ${lang === "en" ? "Warmup blends recent & Top 100 across all styles; Discover uses RC-only comfort when filtering Rice/All, and New uses Top 100 median." : "Rozgrzewka \u0142\u0105czy ostatnie gry i Top 100 ze wszystkich styl\u00f3w; Odkrywaj u\u017cywa komfortu RC (gdy nie filtrujesz LN), a Nowe mediany Top 100."}`}
                    >
                      <span className="comfort-value">★ {effectiveComfort.toFixed(2)}</span>
                      <Info size={14} style={{ color: "var(--text-dim)" }} />
                    </div>
                    {danSummary && (() => {
                      const dp = getDanTierProgress(danSummary.rc_dan, false);
                      return (
                        <span
                          className="dan-badge"
                          title={`RC: ${danSummary.rc_dan_label} (${danSummary.rc_dan.toFixed(2)})${danSummary.ln_dan > 0 ? ` · LN: ${danSummary.ln_dan_label} (${danSummary.ln_dan.toFixed(2)})` : ""}`}
                        >
                          {danSummary.rc_dan_label || dp.label}
                        </span>
                      );
                    })()}
                  </div>
                  <div className="comfort-sub">
                    {t("comfortLevelLabel")} · {profile.username} · {Math.round(profile.comfort_bpm)} BPM
                  </div>
                  {danSummary && (() => {
                    const dp = getDanTierProgress(danSummary.rc_dan, false);
                    return (
                      <div
                        className="dan-progress-wrap"
                        title={
                          lang === "en"
                            ? `Current Dan progress: ${dp.label} (${dp.raw.toFixed(2)} / ${dp.pct}% of tier)${danSummary.ln_dan > 0 ? ` · LN: ${danSummary.ln_dan_label} (${danSummary.ln_dan.toFixed(2)})` : ""}`
                            : `Post\u0119p w aktualnym Dan: ${dp.label} (${dp.raw.toFixed(2)} / ${dp.pct}% tieru)${danSummary.ln_dan > 0 ? ` · LN: ${danSummary.ln_dan_label} (${danSummary.ln_dan.toFixed(2)})` : ""}`
                        }
                      >
                        <div className="dan-track">
                          <div className="dan-fill" style={{ width: `${dp.pct}%` }} />
                        </div>
                        <div className="dan-labels">
                          <span>{dp.startLabel}</span>
                          <span style={{ color: "var(--text-muted)", fontWeight: 600 }}>{dp.raw.toFixed(2)}</span>
                          <span>{dp.endLabel}</span>
                        </div>
                      </div>
                    );
                  })()}
                </div>
              </div>

              <div className="skills-grid">
                {displayedSkillPills.map((s) => (
                  <button
                    key={s.skill_name}
                    type="button"
                    className="skill-pill"
                    data-style={normStyleKey(s.skill_name)}
                    onClick={() => handleSkillClick(s.skill_name)}
                    title={`${t("skillTooltipComfort")} ${s.skill_name}: ★${s.comfort_level.toFixed(2)} · ${Math.round(s.comfort_bpm)} BPM${s.is_estimated ? ` ${t("skillTooltipEstimated")}` : ""}`}
                  >
                    <div className="skill-pill-top">
                      <span style={{ textTransform: "uppercase" }}>{s.skill_name}</span>
                      <strong>★{s.comfort_level.toFixed(2)}</strong>
                    </div>
                    <div className="skill-track">
                      <div
                        className="skill-fill"
                        style={{ width: `${Math.min(100, Math.max(8, s.comfort_level * 12))}%` }}
                      />
                    </div>
                  </button>
                ))}
              </div>
            </section>
          )}

          <div className="warmup-bar">
            <div style={{ display: "flex", alignItems: "center", gap: 12, flexWrap: "wrap" }}>
              <div className="progress-dots">
                <span className={`progress-dot ${warmupProgress?.stage1_done ? "done" : ""}`} />
                <span className={`progress-dot ${warmupProgress?.stage2_done ? "done" : ""}`} />
                <span className={`progress-dot ${warmupProgress?.stage3_done ? "done" : ""}`} />
              </div>
              <span style={{ fontSize: 13.5, fontWeight: 500 }}>
                {t("warmupTitle")} <strong>{warmupCount}/3</strong>
              </span>
              {warmupExpiresAt > 0 && (() => {
                const remSec = Math.max(0, warmupExpiresAt - nowSec);
                const hrs = Math.floor(remSec / 3600);
                const mins = Math.floor((remSec % 3600) / 60);
                return (
                  <span className="badge">
                    {t("warmupResetsInLabel")} {hrs}h {mins}m
                  </span>
                );
              })()}
              <button
                type="button"
                className="btn-secondary"
                disabled={checkingProgress}
                onClick={() => void checkWarmupProgress(false)}
              >
                <RefreshCw size={13} />
                {checkingProgress ? t("checking") : t("checkNow")}
              </button>
              <button
                type="button"
                className="btn-secondary"
                disabled={resettingWarmup || loadingWarmup}
                onClick={() => void handleResetWarmup()}
              >
                <RotateCcw size={13} />
                {resettingWarmup ? t("resettingWarmupBtn") : t("resetWarmupBtn")}
              </button>
              <select
                className="filter-select"
                value={warmupTargetStyle}
                onChange={(e) => {
                  const st = e.target.value;
                  setWarmupTargetStyle(st);
                  void loadWarmupPlan(st).then(() => loadWarmupState());
                }}
                title={t("warmupTargetStyleTooltip")}
              >
                <option value="">
                  {t("warmupWeakestStyle")} ({warmupPlan?.target_style ? (["speed", "stamina"].includes(warmupPlan.target_style.toLowerCase()) ? "stream" : warmupPlan.target_style) : "auto"})
                </option>
                {styleOptions.filter((s) => s.id !== "all").map((s) => (
                  <option key={s.id} value={s.id}>
                    {t("warmupStageOptionPrefix")} {s.label}
                  </option>
                ))}
              </select>
            </div>
          </div>

          {warmupPlan?.library_too_small && (
            <div className="hint-box" style={{ display: "flex", justifyContent: "space-between", alignItems: "center", gap: 12, flexWrap: "wrap" }}>
              <span>{t("warmupSmallLibNotice")}</span>
              <div style={{ display: "flex", gap: 8 }}>
                <button type="button" className="btn-secondary" onClick={handleSyncLazerLibrary}>
                  <FolderSearch size={14} />
                  {t("scanOsuLazerBtn")}
                </button>
                <button type="button" className="btn-secondary" onClick={() => void runShardScan(false)}>
                  <Search size={14} />
                  {t("download4kMapsBtn")}
                </button>
              </div>
            </div>
          )}

          {loadingWarmup ? (
            <div className="cards-grid three">
              <div className="skeleton-card" />
              <div className="skeleton-card" />
              <div className="skeleton-card" />
            </div>
          ) : !warmupPlan || warmupPlan.stages.length === 0 ? (
            <div className="empty-state">
              <p>{t("warmupEmptyText")}</p>
              <div style={{ display: "flex", gap: 8, flexWrap: "wrap" }}>
                <button type="button" className="btn-primary" onClick={handleSyncLazerLibrary}>
                  <FolderSearch size={14} />
                  {t("scanDefaultLazerBtn")}
                </button>
                <button type="button" className="btn-secondary" onClick={() => void loadWarmupPlan()}>
                  {t("refreshBtn")}
                </button>
              </div>
            </div>
          ) : (
            <div style={{ display: "flex", flexDirection: "column", gap: 14 }}>
              {[
                { stage: 1, title: t("stage1Title"), gate: "\u2265 98.0%" },
                { stage: 2, title: t("stage2Title"), gate: "\u2265 96.5%" },
                { stage: 3, title: `${t("stage3TitlePrefix")} (${(["speed", "stamina"].includes(warmupPlan.target_style.toLowerCase()) ? "stream" : warmupPlan.target_style).toUpperCase()})`, gate: "\u2265 95.0%" },
              ].map((sec) => {
                const items: WarmupStageItem[] = warmupPlan.stages.filter((s) => s.stage === sec.stage);
                if (items.length === 0) return null;
                const stageDone =
                  (sec.stage === 1 && warmupProgress?.stage1_done) ||
                  (sec.stage === 2 && warmupProgress?.stage2_done) ||
                  (sec.stage === 3 && warmupProgress?.stage3_done);
                const stageLocked =
                  (sec.stage === 2 && !warmupProgress?.stage1_done) ||
                  (sec.stage === 3 && (!warmupProgress?.stage1_done || !warmupProgress?.stage2_done));
                const prevStage = sec.stage - 1;
                return (
                  <div key={sec.stage} style={{ display: "flex", flexDirection: "column", gap: 10 }}>
                    <div style={{ display: "flex", alignItems: "center", gap: 10, flexWrap: "wrap" }}>
                      <strong style={{ fontSize: 14 }}>{sec.title}</strong>
                      <span className="badge pp">{t("gateLabel")} {sec.gate}</span>
                      {stageDone && (
                        <span className="badge done">
                          <Check size={11} style={{ display: "inline", marginRight: 3 }} />
                          {t("stageDoneBadge")}
                        </span>
                      )}
                      {stageLocked && (
                        <span className="badge locked">
                          <Lock size={11} style={{ display: "inline", marginRight: 4 }} />
                          {t("stageLockedPrefix")} {prevStage}
                          {t("stageLockedSuffix") ? ` ${t("stageLockedSuffix")}` : ""}
                        </span>
                      )}
                    </div>
                    <div className={`cards-grid ${items.length === 2 ? "two" : "three"}`}>
                      {items.map((item) => {
                        const cardDone = Boolean(
                          warmupProgress?.completed_map_ids?.includes(item.beatmap_id)
                        );
                        const achievedAcc =
                          warmupProgress?.card_achieved_acc?.[String(item.beatmap_id)];
                        const isOpening = Boolean(openingMapIds[item.beatmap_id]);
                        return (
                        <div
                          key={`${item.stage}-${item.beatmap_id}`}
                          className={`map-card is-clickable ${cardDone ? "done" : ""} ${stageLocked ? "locked" : ""}`}
                          onClick={(e) => { if (shouldIgnoreCardClick(e)) return; setDetailsTarget({ beatmapId: item.beatmap_id, ratePct: item.rate_pct, title: item.meta?.title }); }}
                        >
                          {item.beatmapset_id > 0 && (
                            <div className="card-bg">
                              <img
                                src={`https://assets.ppy.sh/beatmaps/${item.beatmapset_id}/covers/card@2x.jpg`}
                                alt=""
                                loading="lazy"
                              />
                              <div className="card-bg-gradient" />
                            </div>
                          )}
                          {stageLocked && (
                            <Lock size={54} strokeWidth={1.6} className="locked-watermark" aria-hidden="true" />
                          )}
                          <div className="card-content">
                            <div className="card-top-badges">
                              <div className="badge-row">
                                <span className="badge">{t("stageBadge")} {item.stage}</span>
                                <span className="badge pp">{t("goalBadge")} &ge; {item.gate_acc.toFixed(1)}%</span>
                                {item.rate_pct !== 100 && (
                                  <span className="badge rate">{(item.rate_pct / 100).toFixed(2)}x</span>
                                )}
                                {cardDone && (
                                  <span className="badge done">
                                    <Check size={11} style={{ display: "inline", marginRight: 3 }} />
                                    {t("stageDoneBadge")}
                                  </span>
                                )}
                              </div>
                            </div>
                            <div>
                              <div className="card-title">
                                {item.meta?.title || `Beatmap #${item.beatmap_id}`}
                              </div>
                              <div className="card-subtitle">
                                {item.meta?.artist || t("localLibraryFallback")} · [{item.meta?.version || "4K"}]
                              </div>
                            </div>
                            <div className="card-stats-line">
                              <span>★ {item.rosu_sr.toFixed(2)}</span>
                              <span className="stat-dot">•</span>
                              <span>{Math.round(item.effective_bpm)} BPM</span>
                              <span className="stat-dot">•</span>
                              <span>{formatLength(item.effective_drain_sec)}</span>
                              <span className="stat-dot">•</span>
                              <span className="style-badge" data-style={normStyleKey(item.dominant_style)}>{item.dominant_style.toUpperCase()}</span>
                            </div>
                            <StyleMixBar beatmapId={item.beatmap_id} ratePct={item.rate_pct} fallbackStyle={item.dominant_style} />
                            <MiniWave profile={item.meta?.density_profile} title={t("densityWaveTooltip")} />
                            {cardDone && achievedAcc !== undefined ? (
                              <div style={{ fontSize: 12, color: "var(--success)" }}>
                                {t("achievedAccLabel")} <strong>{achievedAcc.toFixed(2)}%</strong>
                              </div>
                            ) : item.best_acc_305 !== null ? (
                              <div style={{ fontSize: 12, color: "var(--text-muted)" }}>
                                {t("bestAccLabel")} <strong>{item.best_acc_305.toFixed(2)}%</strong>
                              </div>
                            ) : null}
                            <MiniAudioPreview beatmapsetId={item.beatmapset_id} />
                            <div className="card-actions" style={{ display: "flex", gap: 6, marginTop: "auto" }}>
                              <button
                                type="button"
                                className="btn-primary"
                                style={{ flex: 1 }}
                                disabled={stageLocked || isOpening}
                                onClick={() => void handleOpenBeatmap(item.beatmap_id, item.meta?.title)}
                              >
                                {stageLocked ? (
                                  <>
                                    <Lock size={15} />
                                    {t("stageLockedBtn")}
                                  </>
                                ) : isOpening ? (
                                  <>
                                    <Loader2 size={15} style={{ animation: "spin 1s linear infinite" }} />
                                    {t("downloadingBtn")}
                                  </>
                                ) : (
                                  <>
                                    <ExternalLink size={15} />
                                    {t("openInOsuBtn")}
                                  </>
                                )}
                              </button>
                              <button
                                type="button"
                                className="btn-secondary"
                                style={{ padding: "8px 10px" }}
                                onClick={() => setSimilarTargetId(item.beatmap_id)}
                                title={lang === "en" ? "Similar maps" : "Podobne mapy"}
                              >
                                <Sparkles size={14} />
                              </button>
                            </div>
                          </div>
                        </div>
                        );
                      })}
                    </div>
                  </div>
                );
              })}
            </div>
          )}
        </>
      )}

      {/* DISCOVER TAB */}
      {activeTab === "discover" && (
        <>
          <div className="controls-row">
            <div className="pill-group">
              {styleOptions.map((s) => (
                <button
                  key={s.id}
                  type="button"
                  className={`pill-btn ${filters.style === s.id ? "active" : ""}`}
                  onClick={() => {
                    const next = { ...filters, style: s.id, page_offset: 0 };
                    setFilters(next);
                    void loadDiscoverCached(next, discoverOnlyNew);
                  }}
                >
                  {s.label}
                </button>
              ))}
            </div>

            <div style={{ display: "flex", alignItems: "center", gap: 10, flexWrap: "wrap" }}>
              <label className="checkbox-row" style={{ paddingTop: 0 }}>
                <input
                  type="checkbox"
                  className="dark-checkbox"
                  checked={discoverOnlyNew}
                  onChange={(e) => {
                    const nextNew = e.target.checked;
                    setDiscoverOnlyNew(nextNew);
                    void loadDiscoverCached(filters, nextNew);
                  }}
                />
                <span>{t("onlyNewUnplayed")}</span>
              </label>

              <div className="duration-slider-group">
                <span>
                  {t("mapsLimitLabel")} <strong>{discoverMapsLimit}</strong>
                </span>
                <input
                  type="range"
                  min={12}
                  max={120}
                  step={12}
                  style={{ width: 84 }}
                  value={discoverMapsLimit}
                  onChange={(e) => {
                    const nextLimit = Number(e.target.value);
                    updateDiscoverMapsLimit(nextLimit);
                    void loadDiscoverCached(
                      filters,
                      discoverOnlyNew,
                      nextLimit
                    );
                  }}
                />
              </div>

              <button
                type="button"
                className="btn-secondary"
                style={{ padding: "5px 10px", fontSize: 12.5 }}
                disabled={syncingPeers || !hasApiKeys}
                onClick={() => void handleSyncPeerRecommendations()}
              >
                <RefreshCw size={13} className={syncingPeers ? "spin" : ""} />
                {syncingPeers ? t("refreshingPeersBtn") : t("refreshPeersBtn")}
              </button>

              <button
                type="button"
                className={`btn-secondary ${showFilters ? "active" : ""}`}
                onClick={() => setShowFilters((v) => !v)}
              >
                <SlidersHorizontal size={14} />
                {t("filtersBtn")}{filtersDirty ? " •" : ""}
              </button>

              <button
                type="button"
                className="btn-primary"
                disabled={scanningDeep}
                onClick={() => void handleDeepSearch()}
              >
                {scanningDeep ? <Loader2 size={14} style={{ animation: "spin 1s linear infinite" }} /> : <Search size={14} />}
                {t("deepSearchBtn")}
              </button>
            </div>
          </div>

          {showFilters && (
            <FilterPanel
              filters={filters}
              dirty={filtersDirty}
              onChange={(next) => {
                setFilters(next);
                setFiltersDirty(true);
              }}
              onApply={() => {
                void loadDiscoverCached(filters, discoverOnlyNew);
              }}
            />
          )}

          {loadingDiscover ? (
            <div className="cards-grid">
              <div className="skeleton-card" />
              <div className="skeleton-card" />
              <div className="skeleton-card" />
            </div>
          ) : displayedDiscoverItems.length === 0 ? (
            <div className="empty-state">
              <p>{t("discoverEmptyText")}</p>
              <button type="button" className="btn-secondary" onClick={() => void handleDeepSearch()}>
                <Search size={14} />
                {t("deepSearchApiBtn")}
              </button>
            </div>
          ) : (
            <div className="cards-grid">
              {displayedDiscoverItems.map((row) => (
                <div
                  key={row.beatmap.beatmap_id}
                  className="map-card is-clickable"
                  onClick={(e) => { if (shouldIgnoreCardClick(e)) return; setDetailsTarget({ beatmapId: row.beatmap.beatmap_id, ratePct: row.metrics.rate_pct ?? 100, title: row.meta?.title }); }}
                >
                  {row.beatmap.beatmapset_id > 0 && (
                    <div className="card-bg">
                      <img
                        src={`https://assets.ppy.sh/beatmaps/${row.beatmap.beatmapset_id}/covers/card@2x.jpg`}
                        alt=""
                        loading="lazy"
                      />
                      <div className="card-bg-gradient" />
                    </div>
                  )}
                  <div className="card-content">
                    <div className="card-top-badges">
                      <div className="badge-row">
                        <span className="badge">{statusLabel(row.beatmap.ranked_status)}</span>
                        {row.dan_label && (
                          <span className="badge pp" title={lang === "en" ? "Dan estimate from mania-tracker dan-calc" : "Ocena Dan z mania-tracker dan-calc"}>
                            {row.dan_label}
                          </span>
                        )}
                        {playedIdsLoaded && playedBeatmapIds.has(row.beatmap.beatmap_id) ? <span className="badge done">{"\u2713"} {lang === "en" ? "Cleared" : "Uko\u0144czone"}</span> : (row.beatmap.in_lazer_library || sessionOpenedIds.has(row.beatmap.beatmap_id)) ? <span className="badge done" title={lang === "en" ? "Already in your osu!lazer library" : "Mapa jest ju\u017c w bibliotece osu!lazer"}>{"\u2713"} {lang === "en" ? "Downloaded" : "Pobrana"}</span> : <span className="badge new">{t("newBadge")}</span>}
                        <span className="badge ln">LN {Math.round(row.beatmap.ln_ratio * 100)}%</span>
                      </div>
                      <div style={{ display: "flex", alignItems: "center", gap: 4 }}>
                        <button
                          type="button"
                          className="card-dismiss-btn"
                          style={queueIds.has(row.beatmap.beatmap_id) ? { color: "var(--accent)" } : undefined}
                          onClick={() =>
                            void handleToggleQueue(
                              buildQueueCard({
                                beatmap_id: row.beatmap.beatmap_id,
                                beatmapset_id: row.beatmap.beatmapset_id,
                                status: row.beatmap.ranked_status,
                                sr: row.metrics.rosu_sr,
                                bpm: row.beatmap.bpm_mode,
                                drain_sec: row.beatmap.drain_sec,
                                ln_ratio: row.beatmap.ln_ratio,
                                style: row.beatmap.dominant_style,
                                in_lazer_library: row.beatmap.in_lazer_library,
                                peer_count: row.peer_count ?? 0,
                                meta: row.meta,
                              })
                            )
                          }
                          title={queueIds.has(row.beatmap.beatmap_id) ? (lang === "en" ? "Remove from queue" : "Usuń z kolejki") : (lang === "en" ? "Add to queue" : "Dodaj do kolejki")}
                        >
                          <Bookmark size={13} fill={queueIds.has(row.beatmap.beatmap_id) ? "currentColor" : "none"} />
                        </button>
                        <button
                          type="button"
                          className="card-dismiss-btn"
                          onClick={() => void handleDismissBeatmap(row.beatmap.beatmap_id)}
                          title={t("hideMapBtn")}
                          aria-label={t("hideMapBtn")}
                        >
                          ✕
                        </button>
                      </div>
                    </div>
                    <div>
                      <div className="card-title">
                        {row.meta?.title || `Beatmap #${row.beatmap.beatmap_id}`}
                      </div>
                      <div className="card-subtitle">
                        {row.meta?.artist || t("unknownArtist")} · [{row.meta?.version || "4K"}]
                      </div>
                    </div>
                    <div className="card-stats-line">
                      <span>★ {row.metrics.rosu_sr.toFixed(2)}</span>
                      <span className="stat-dot">•</span>
                      <span>{Math.round(row.beatmap.bpm_mode)} BPM</span>
                      <span className="stat-dot">•</span>
                      <span>{formatLength(row.beatmap.drain_sec)}</span>
                      <span className="stat-dot">•</span>
                      <span className="style-badge" data-style={normStyleKey(row.beatmap.dominant_style)}>
                        {row.beatmap.dominant_style.toUpperCase()}
                        {row.beatmap.is_stamina_trap && row.beatmap.dominant_style.toLowerCase() !== "stamina" ? " \u2022 Stamina" : ""}
                      </span>
                    </div>
                    <StyleMixBar
                      beatmapId={row.beatmap.beatmap_id}
                      fallbackStyle={row.beatmap.dominant_style}
                      isStaminaTrap={row.beatmap.is_stamina_trap}
                    />
                    <MiniWave profile={row.meta?.density_profile} title={t("densityWaveTooltip")} />
                    <MiniAudioPreview beatmapsetId={row.beatmap.beatmapset_id} />
                    <div style={{ display: "flex", gap: 6, marginTop: "auto", paddingTop: 2 }}>
                      <button type="button" className="btn-secondary" style={{ padding: "3px 8px", fontSize: 11 }} onClick={() => setSimilarTargetId(row.beatmap.beatmap_id)}>{lang === "en" ? "Similar" : "Podobne"}</button>
                      {retriedIds.has(row.beatmap.beatmap_id) && <button type="button" className="btn-secondary" style={{ padding: "3px 8px", fontSize: 11 }} onClick={() => setCompareTargetId(row.beatmap.beatmap_id)}>{lang === "en" ? "Before \u2192 Now" : "Przed \u2192 Teraz"}</button>}
                    </div>
                    <div className="card-actions">
                      <button
                        type="button"
                        className="btn-primary"
                        disabled={Boolean(openingMapIds[row.beatmap.beatmap_id])}
                        onClick={() => void handleOpenBeatmap(row.beatmap.beatmap_id, row.meta?.title)}
                      >
                        {openingMapIds[row.beatmap.beatmap_id] ? (
                          <Loader2 size={15} style={{ animation: "spin 1s linear infinite" }} />
                        ) : (
                          <ExternalLink size={15} />
                        )}
                        {openingMapIds[row.beatmap.beatmap_id] ? t("downloadingBtn") : t("openInOsuBtn")}
                      </button>
                    </div>
                  </div>
                </div>
              ))}
            </div>
          )}
        </>
      )}

      {/* PUSH & PP TAB */}
      {activeTab === "push" && (
        <>
          <div className="controls-row">
            <div className="pill-group">
              {[
                { id: "pp_farm" as PushSubTab, label: t("subTabPpFarm") },
                { id: "push" as PushSubTab, label: t("subTabPushNew") },
                { id: "rate_adjust" as PushSubTab, label: t("subTabRateAdjust") },
              ].map((sub) => (
                <button
                  key={sub.id}
                  type="button"
                  className={`pill-btn ${pushSubTab === sub.id ? "active" : ""}`}
                  onClick={() => {
                    setPushSubTab(sub.id);
                    if (sub.id === "pp_farm") {
                      void loadPpFarm();
                    } else {
                      void loadPushMode(pushOnlyNew, pushTargetStyle, pushMaxDurationSec, pushMapsLimit, sub.id === "push");
                    }
                  }}
                >
                  {sub.label}
                </button>
              ))}
            </div>

            <div style={{ display: "flex", alignItems: "center", gap: 10, flexWrap: "wrap" }}>
              {pushSubTab === "pp_farm" && (
                <>
                  <div className="pill-group" title={lang === "en" ? "Sort by your cleanest replay strengths or raw Max PP" : "Sortuj pod Twoje najczystsze skille z powtórek albo po Max PP"}>
                    <button
                      type="button"
                      className={`pill-btn ${ppRankMode === "personal" ? "active" : ""}`}
                      onClick={() => {
                        setPpRankMode("personal");
                        void loadPpFarm(ppOnlyNew, includeStaminaTraps, ppStyleFilter, maxLnPercent, false, parsedMinPp, parsedMaxPp, ppMaxDurationSec, pushMapsLimit, formMode, "personal");
                      }}
                    >
                      {lang === "en" ? "For me" : "Pode mnie"}
                    </button>
                    <button
                      type="button"
                      className={`pill-btn ${ppRankMode === "max_pp" ? "active" : ""}`}
                      onClick={() => {
                        setPpRankMode("max_pp");
                        void loadPpFarm(ppOnlyNew, includeStaminaTraps, ppStyleFilter, maxLnPercent, false, parsedMinPp, parsedMaxPp, ppMaxDurationSec, pushMapsLimit, formMode, "max_pp");
                      }}
                    >
                      Max PP
                    </button>
                  </div>
                  <div className="pill-group" title={lang === "en" ? "Match recent plays or peak Top 100" : "Dopasuj do ostatnich zagrań albo do rekordów Top 100"}>
                    <button
                      type="button"
                      className={`pill-btn ${formMode === "recent" ? "active" : ""}`}
                      onClick={() => {
                        setFormMode("recent");
                        const nextDur = ppMaxDurationSec === 300 ? 195 : ppMaxDurationSec;
                        if (nextDur !== ppMaxDurationSec) setPpMaxDurationSec(nextDur);
                        void loadPpFarm(ppOnlyNew, includeStaminaTraps, ppStyleFilter, maxLnPercent, false, parsedMinPp, parsedMaxPp, nextDur, pushMapsLimit, "recent", ppRankMode);
                      }}
                    >
                      {lang === "en" ? "Current form" : "Aktualna forma"}
                    </button>
                    <button
                      type="button"
                      className={`pill-btn ${formMode === "top100" ? "active" : ""}`}
                      onClick={() => {
                        setFormMode("top100");
                        const nextDur = ppMaxDurationSec === 195 ? 300 : ppMaxDurationSec;
                        if (nextDur !== ppMaxDurationSec) setPpMaxDurationSec(nextDur);
                        void loadPpFarm(ppOnlyNew, includeStaminaTraps, ppStyleFilter, maxLnPercent, false, parsedMinPp, parsedMaxPp, nextDur, pushMapsLimit, "top100", ppRankMode);
                      }}
                    >
                      {lang === "en" ? "Top 100" : "Rekordy"}
                    </button>
                  </div>
                </>
              )}

              <label className="checkbox-row" style={{ paddingTop: 0 }}>
                <input
                  type="checkbox"
                  className="dark-checkbox"
                  checked={pushSubTab === "pp_farm" ? ppOnlyNew : pushOnlyNew}
                  onChange={(e) => {
                    const nextNew = e.target.checked;
                    if (pushSubTab === "pp_farm") {
                      setPpOnlyNew(nextNew);
                      void loadPpFarm(nextNew, includeStaminaTraps, ppStyleFilter, maxLnPercent, false);
                    } else {
                      setPushOnlyNew(nextNew);
                      void loadPushMode(nextNew, pushTargetStyle);
                    }
                  }}
                />
                <span>{lang === "en" ? "Unplayed only" : "Tylko nowe"}</span>
              </label>

              {pushSubTab === "pp_farm" ? (
                <select
                  className="filter-select"
                  value={ppStyleFilter}
                  onChange={(e) => {
                    const st = e.target.value;
                    setPpStyleFilter(st);
                    void loadPpFarm(ppOnlyNew, includeStaminaTraps, st, maxLnPercent, false);
                  }}
                >
                  {styleOptions.map((s) => (
                    <option key={s.id} value={s.id}>
                      {t("stylePrefix")} {s.label}
                    </option>
                  ))}
                </select>
              ) : (
                <select
                  className="filter-select"
                  value={pushTargetStyle}
                  onChange={(e) => {
                    const st = e.target.value;
                    setPushTargetStyle(st);
                    void loadPushMode(pushOnlyNew, st);
                  }}
                >
                  <option value="">{t("weakestStyleOption")} ({autoWeakestStyle || pushResult?.target_style || "auto"})</option>
                  {styleOptions.filter((s) => s.id !== "all").map((s) => (
                    <option key={s.id} value={s.id}>
                      {t("stylePrefix")} {s.label}
                    </option>
                  ))}
                </select>
              )}

              <button
                type="button"
                className={`btn-secondary ${showPpAdvanced ? "active" : ""}`}
                onClick={() => setShowPpAdvanced((v) => !v)}
              >
                <SlidersHorizontal size={14} />
                {lang === "en" ? "Filters" : "Filtry"} {showPpAdvanced ? "▴" : "▾"}
              </button>

              <button
                type="button"
                className="btn-primary"
                disabled={searchingAll || scanningDeep || syncingPeers}
                onClick={() => void handleSearchAllMaps()}
                title={lang === "en" ? "Updates recent scores and searches for fresh maps matching your level" : "Aktualizuje ostatnie wyniki i pobiera nowe mapy pod Twój poziom"}
              >
                {searchingAll || scanningDeep || syncingPeers ? (
                  <Loader2 size={14} style={{ animation: "spin 1s linear infinite" }} />
                ) : (
                  <Search size={14} />
                )}
                {searchingAll ? (lang === "en" ? "Searching..." : "Szukam...") : (lang === "en" ? "Find new maps" : "Szukaj nowych map")}
              </button>
            </div>
          </div>

          {showPpAdvanced && (
            <div className="warmup-bar" style={{ flexDirection: "column", alignItems: "stretch", gap: 12 }}>
              <div style={{ display: "flex", alignItems: "center", gap: 14, flexWrap: "wrap" }}>
                {pushSubTab === "pp_farm" && (
                  <label style={{ display: "inline-flex", alignItems: "center", gap: 6, fontSize: 12.5, color: "var(--text-muted)" }} title={lang === "en" ? "0% = rice only, 100% = include LN charts" : "0% = same zwykłe nutki, 100% = także holdy (LN)"}>
                    <span>{lang === "en" ? "Max LN:" : "Maks. holdy (LN):"} <strong>{maxLnPercent}%</strong></span>
                    <input
                      type="range"
                      min={0}
                      max={100}
                      step={5}
                      style={{ width: 92 }}
                      value={maxLnPercent}
                      onChange={(e) => {
                        const ln = Number(e.target.value);
                        setMaxLnPercent(ln);
                        void loadPpFarm(ppOnlyNew, includeStaminaTraps, ppStyleFilter, ln, false);
                      }}
                    />
                  </label>
                )}

                <div className="duration-slider-group">
                  {(() => {
                    const curDur = pushSubTab === "pp_farm" ? ppMaxDurationSec : pushMaxDurationSec;
                    const sliderVal = curDur > 0 && curDur < 600 ? curDur : 600;
                    return (
                      <>
                        <span>
                          {t("maxDurationLabel")}{" "}
                          <strong>{sliderVal >= 600 ? "\u221e" : formatLength(sliderVal)}</strong>
                        </span>
                        <input
                          type="range"
                          min={90}
                          max={600}
                          step={15}
                          style={{ width: 108 }}
                          value={sliderVal}
                          onChange={(e) => {
                            const v = Number(e.target.value);
                            const dur = v >= 600 ? 0 : v;
                            if (pushSubTab === "pp_farm") {
                              setPpMaxDurationSec(dur);
                              void loadPpFarm(ppOnlyNew, includeStaminaTraps, ppStyleFilter, maxLnPercent, false, parsedMinPp, parsedMaxPp, dur);
                            } else {
                              setPushMaxDurationSec(dur);
                              void loadPushMode(pushOnlyNew, pushTargetStyle, dur);
                            }
                          }}
                        />
                      </>
                    );
                  })()}
                </div>

                {pushSubTab === "pp_farm" && (<div className="pp-range-group" title={t("ppCustomRangeTitle")}>
                  <span>{t("minPpLabel")}</span>
                  <input
                    type="number"
                    min={0}
                    step={10}
                    placeholder={t("ppAutoBtn")}
                    className="pp-range-input"
                    value={ppMinInput}
                    onChange={(e) => {
                      const val = e.target.value;
                      setPpMinInput(val);
                      if (pushSubTab === "pp_farm") {
                        void loadPpFarm(ppOnlyNew, includeStaminaTraps, ppStyleFilter, maxLnPercent, false, parseOptionalPp(val), parsedMaxPp, ppMaxDurationSec);
                      }
                    }}
                  />
                  <span>{t("maxPpLabel")}</span>
                  <input
                    type="number"
                    min={0}
                    step={10}
                    placeholder={t("ppAutoBtn")}
                    className="pp-range-input"
                    value={ppMaxInput}
                    onChange={(e) => {
                      const val = e.target.value;
                      setPpMaxInput(val);
                      if (pushSubTab === "pp_farm") {
                        void loadPpFarm(ppOnlyNew, includeStaminaTraps, ppStyleFilter, maxLnPercent, false, parsedMinPp, parseOptionalPp(val), ppMaxDurationSec);
                      }
                    }}
                  />
                  <button
                    type="button"
                    className={`pp-auto-btn ${parsedMinPp === null && parsedMaxPp === null ? "active" : ""}`}
                    onClick={() => {
                      setPpMinInput("");
                      setPpMaxInput("");
                      if (pushSubTab === "pp_farm") {
                        void loadPpFarm(ppOnlyNew, includeStaminaTraps, ppStyleFilter, maxLnPercent, false, null, null, ppMaxDurationSec);
                      }
                    }}
                  >
                    {t("ppAutoBtn")}
                  </button>
                </div>)}

                <div className="duration-slider-group">
                  <span>{t("mapsLimitLabel")} <strong>{pushMapsLimit}</strong></span>
                  <input
                    type="range"
                    min={12}
                    max={120}
                    step={12}
                    style={{ width: 84 }}
                    value={pushMapsLimit}
                    onChange={(e) => {
                      const nextLimit = Number(e.target.value);
                      updatePushMapsLimit(nextLimit);
                      if (pushSubTab === "pp_farm") {
                        void loadPpFarm(ppOnlyNew, includeStaminaTraps, ppStyleFilter, maxLnPercent, false, parsedMinPp, parsedMaxPp, ppMaxDurationSec, nextLimit);
                      } else {
                        void loadPushMode(pushOnlyNew, pushTargetStyle, pushMaxDurationSec, nextLimit);
                      }
                    }}
                  />
                </div>

                {pushSubTab === "pp_farm" && (
                  <label className="checkbox-row" style={{ paddingTop: 0 }} title={lang === "en" ? "Include long dense maps with few breaks" : "Pokazuje też długie, męczące mapy bez przerw"}>
                    <input
                      type="checkbox"
                      className="dark-checkbox"
                      checked={includeStaminaTraps}
                      onChange={(e) => {
                        const nextTrap = e.target.checked;
                        setIncludeStaminaTraps(nextTrap);
                        void loadPpFarm(ppOnlyNew, nextTrap, ppStyleFilter, maxLnPercent, false);
                      }}
                    />
                    <span>{lang === "en" ? "Include long stamina maps" : "Pokaż długie mapy stamina"}</span>
                  </label>
                )}
              </div>

              <div style={{ display: "flex", alignItems: "center", gap: 10, flexWrap: "wrap", fontSize: 12, color: "var(--text-muted)" }}>
                <button
                  type="button"
                  className="btn-secondary"
                  style={{ padding: "5px 10px", fontSize: 12.5 }}
                  disabled={refreshingScores}
                  onClick={() => void handleRefreshRecentScores(true, pushSubTab)}
                >
                  <RefreshCw size={13} className={refreshingScores ? "spin" : ""} />
                  {refreshingScores ? (lang === "en" ? "Updating scores..." : "Pobieram wyniki...") : (lang === "en" ? "Update recent scores" : "Aktualizuj ostatnie wyniki")}
                </button>
                <button
                  type="button"
                  className="btn-secondary"
                  style={{ padding: "5px 10px", fontSize: 12.5 }}
                  disabled={syncingPeers || !hasApiKeys}
                  onClick={() => void handleSyncPeerRecommendations()}
                >
                  <RefreshCw size={13} className={syncingPeers ? "spin" : ""} />
                  {syncingPeers ? (lang === "en" ? "Checking players..." : "Sprawdzam graczy...") : (lang === "en" ? "Maps from similar players" : "Mapy od podobnych graczy")}
                </button>
                <span>
                  {pushSubTab === "pp_farm"
                    ? (lang === "en"
                      ? "Leave PP on Auto to match your current level."
                      : "Zostaw PP na Auto, żeby apka sama dobrała zakres pod Twoją formę.")
                    : null}
                </span>
              </div>
            </div>
          )}

          {pushSubTab !== "pp_farm" && pushResult && (
            <div className="warmup-bar" style={{ fontSize: 12.5, color: "var(--text-muted)" }}>
              <span>
                {lang === "en" ? "Focus style:" : "Styl Push:"}{" "}
                <strong style={{ color: "var(--text)" }}>
                  {(pushResult.target_style || "").toUpperCase()}
                </strong>
                {" \u2022 "}
                <strong style={{ color: "var(--text)" }}>
                  {pushVisibleItems.length} {lang === "en" ? "maps" : "map"}
                </strong>
                {(() => {
                  if (pushVisibleItems.length === 0) return null;
                  const srs = pushVisibleItems.map((x) => x.rosu_sr);
                  return (
                    <>
                      {" \u2022 "}
                      <strong style={{ color: "var(--text)" }}>
                        {Math.min(...srs).toFixed(2)}{"\u2013"}{Math.max(...srs).toFixed(2)}{"\u2605"}
                      </strong>
                    </>
                  );
                })()}
                {ppFarmResult && (
                  <>
                    {(ppFarmResult as PpFarmResult & { player_dan_regular?: string | null }).player_dan_regular && (
                      <>{" \u2022 "}<strong>{(ppFarmResult as PpFarmResult & { player_dan_regular?: string | null }).player_dan_regular}</strong></>
                    )}
                    {(ppFarmResult as PpFarmResult & { player_dan_ln?: string | null }).player_dan_ln && (
                      <>{" \u2022 "}<strong>{(ppFarmResult as PpFarmResult & { player_dan_ln?: string | null }).player_dan_ln}</strong></>
                    )}
                  </>
                )}
              </span>
            </div>
          )}
          {pushSubTab === "pp_farm" && ppFarmResult && (
            <div
              className="warmup-bar"
              style={{ fontSize: 12.5, color: "var(--text-muted)" }}
              title={`Nomod: ${ppFarmResult.windows.nomod_sr_min.toFixed(2)}–${ppFarmResult.windows.nomod_sr_max.toFixed(2)}★ (${lang === "en" ? "SQL/Dan buffer up to" : "bufor SQL/Dan do"} +0.85★) · Base DT (1.5x): ${ppFarmResult.windows.dt_sr_min.toFixed(2)}–${ppFarmResult.windows.dt_sr_max.toFixed(2)}★ · Base HT (0.75x): ${ppFarmResult.windows.ht_sr_min.toFixed(2)}–${ppFarmResult.windows.ht_sr_max.toFixed(2)}★`}
            >
              <span>
                {lang === "en" ? "Mode:" : "Poziom:"}{" "}
                <strong style={{ color: "var(--text)" }}>
                  {formMode === "recent"
                    ? (lang === "en" ? "Current form" : "Aktualna forma")
                    : (lang === "en" ? "Peak Top 100" : "Rekordy Top 100")}
                </strong>
                {" • "}
                <strong style={{ color: "var(--text)" }}>
                  {ppFarmResult.windows.nomod_sr_min.toFixed(2)}–{ppFarmResult.windows.nomod_sr_max.toFixed(2)}★
                </strong>
                {(() => {
                  const effMax = (ppFarmResult.windows as typeof ppFarmResult.windows & { eff_sr_max?: number }).eff_sr_max;
                  if (typeof effMax !== "number" || !Number.isFinite(effMax)) return null;
                  const bufMax = effMax + 0.85;
                  if (bufMax <= ppFarmResult.windows.nomod_sr_max + 0.05) return null;
                  return (
                    <span style={{ color: "var(--text-dim)", fontSize: 11.5 }}>
                      {" "}({lang === "en" ? `Dan buffer up to ${bufMax.toFixed(2)}\u2605` : `bufor Dan do ${bufMax.toFixed(2)}\u2605`})
                    </span>
                  );
                })()}
                {" • "}
                <strong style={{ color: "var(--text)" }}>
                  {ppFarmResult.windows.target_pp_min.toFixed(0)}–{ppFarmResult.windows.target_pp_max.toFixed(0)} PP
                </strong>
                {(() => {
                  const resDan = ppFarmResult as PpFarmResult & { player_dan_regular?: string | null; player_dan_ln?: string | null };
                  if (!resDan.player_dan_regular && !resDan.player_dan_ln) return null;
                  return (
                    <>
                      {resDan.player_dan_regular && (<>{" • "}<strong title={lang === "en" ? "Mania Tracker Dan rating (rice)" : "Prawdziwy poziom Dan wg mania-tracker (zwykłe nutki)"}>{resDan.player_dan_regular}</strong></>)}
                      {resDan.player_dan_ln && (<>{" • "}<strong title={lang === "en" ? "Mania Tracker Dan rating (LN)" : "Prawdziwy poziom Dan wg mania-tracker (holdy / LN)"}>{resDan.player_dan_ln}</strong></>)}
                    </>
                  );
                })()}
              </span>
            </div>
          )}
          {loadingPush ? (
            <div className="cards-grid">
              <div className="skeleton-card" />
              <div className="skeleton-card" />
              <div className="skeleton-card" />
            </div>
          ) : pushSubTab === "pp_farm" ? (
            !ppFarmResult || sortedPpFarmItems.length === 0 ? (
              <div className="empty-state">
                <p>
                  {ppFarmResult?.empty_reason
                    ? parsedMinPp !== null ||
                      parsedMaxPp !== null ||
                      ppFarmResult.empty_reason.includes("Min/Max PP")
                      ? t("ppFarmEmptyMinMax")
                      : t("ppFarmEmptyFilters")
                    : ppOnlyNew
                      ? t("ppFarmEmptyOnlyNewHint")
                      : t("ppFarmEmptyText")}
                </p>
                <div style={{ display: "flex", gap: 8 }}>
                  <button
                    type="button"
                    className="btn-primary"
                    disabled={scanningDeep}
                    onClick={() => void handleDeepSearch()}
                  >
                    <Search size={14} />
                    {t("deepSearchPpBtn")}
                  </button>
                </div>
              </div>
            ) : (
              <div className="cards-grid">
                {sortedPpFarmItems.map((item: PpFarmItem) => (
                  <div
                    key={`${item.beatmap_id}-${item.rate_pct}`}
                    className="map-card is-clickable"
                    onClick={(e) => { if (shouldIgnoreCardClick(e)) return; setDetailsTarget({ beatmapId: item.beatmap_id, ratePct: item.rate_pct, title: item.meta?.title }); }}
                  >
                    {item.beatmapset_id > 0 && (
                      <div className="card-bg">
                        <img
                          src={`https://assets.ppy.sh/beatmaps/${item.beatmapset_id}/covers/card@2x.jpg`}
                          alt=""
                          loading="lazy"
                        />
                        <div className="card-bg-gradient" />
                      </div>
                    )}
                    <div className="card-content">
                      <div className="card-top-badges">
                        <div className="badge-row pp-farm-badge-row">
                          <span className="badge pp" title={lang === "en" ? "Estimated PP at expected accuracy" : "Szacowane PP przy przewidywanym wyniku"}>{item.potential_pp.toFixed(0)} PP</span>
                          <span className={item.delta_pp >= 0.05 ? "badge done" : "badge"} style={item.delta_pp >= 0.05 ? undefined : { color: "var(--text-dim)" }} title={lang === "en" ? "Estimated gain to your total profile PP" : "Ile realnie doda Ci do łącznego PP na profilu"}>+{item.delta_pp.toFixed(1)} ΔPP</span>
                          {item.rate_pct !== 100 && (
                            <span className="badge rate">{item.rate_pct === 150 ? "DT 1.50x" : item.rate_pct === 75 ? "HT 0.75x" : `${(item.rate_pct / 100).toFixed(2)}x`}</span>
                          )}
                          {playedIdsLoaded && hasPassedAtRate(item.beatmap_id, item.rate_pct) ? <span className="badge done">{"\u2713"} {lang === "en" ? "Cleared" : "Uko\u0144czone"}{bestAccAtRate(item.beatmap_id, item.rate_pct) !== undefined ? ` (${bestAccAtRate(item.beatmap_id, item.rate_pct)!.toFixed(1)}%)` : ""}</span> : (item.in_lazer_library || sessionOpenedIds.has(item.beatmap_id)) ? <span className="badge done" title={lang === "en" ? "Already in your osu!lazer library" : "Mapa jest ju\u017c w bibliotece osu!lazer"}>{"\u2713"} {lang === "en" ? "Downloaded" : "Pobrana"}</span> : <span className="badge new">{t("newBadge")}</span>}
                          <span className="badge ln" title={lang === "en" ? "Share of hold (long) notes" : "Udział nut typu hold (przytrzymywanych)"}>LN {Math.round(item.ln_ratio * 100)}%</span>
                          {(() => {
                            const dl = (item as PpFarmItem & { dan_label?: string | null }).dan_label;
                            return dl ? <span className="badge" title={lang === "en" ? "Dan estimate from mania-tracker dan-calc" : "Poziom Dan policzony prawdziwym silnikiem mania-tracker"}>{dl}</span> : null;
                          })()}
                          {ppRankMode === "personal" && (item.replay_fit_mult ?? 1) >= 1.12 && (
                            <span
                              className="badge"
                              style={{ background: "rgba(52, 211, 153, 0.14)", color: "#6ee7b7", borderColor: "rgba(52, 211, 153, 0.35)" }}
                              title={lang === "en" ? `Cleanest fit from your 30d replays (×${(item.replay_fit_mult ?? 1).toFixed(2)})` : `Najczystsze dopasowanie z Twoich powtórek 30d (×${(item.replay_fit_mult ?? 1).toFixed(2)})`}
                            >
                              {lang === "en" ? "Your strength" : "Pod Twój skill"}
                            </span>
                          )}
                        </div>
                        <div style={{ display: "flex", alignItems: "center", gap: 4 }}>
                          <button
                            type="button"
                            className="card-dismiss-btn"
                            style={queueIds.has(item.beatmap_id) ? { color: "var(--accent)" } : undefined}
                            onClick={() =>
                              void handleToggleQueue(
                                buildQueueCard({
                                  beatmap_id: item.beatmap_id,
                                  beatmapset_id: item.beatmapset_id,
                                  status: item.ranked_status,
                                  sr: item.rosu_sr,
                                  bpm: item.effective_bpm,
                                  drain_sec: item.drain_sec,
                                  ln_ratio: item.ln_ratio,
                                  style: item.dominant_style,
                                  rate_pct: item.rate_pct,
                                  in_lazer_library: item.in_lazer_library,
                                  peer_count: item.peer_count ?? 0,
                                  meta: item.meta,
                                })
                              )
                            }
                            title={queueIds.has(item.beatmap_id) ? (lang === "en" ? "Remove from queue" : "Usuń z kolejki") : (lang === "en" ? "Add to queue" : "Dodaj do kolejki")}
                          >
                            <Bookmark size={13} fill={queueIds.has(item.beatmap_id) ? "currentColor" : "none"} />
                          </button>
                          <button
                            type="button"
                            className="card-dismiss-btn"
                            onClick={() => void handleDismissBeatmap(item.beatmap_id)}
                            title={t("hideMapBtn")}
                            aria-label={t("hideMapBtn")}
                          >
                            ✕
                          </button>
                        </div>
                      </div>
                      <div>
                        <div className="card-title">
                          {item.meta?.title || `Beatmap #${item.beatmap_id}`}
                        </div>
                        <div className="card-subtitle">
                          {item.meta?.artist || "Ranked PP"} · [{item.meta?.version || "4K"}]
                        </div>
                      </div>
                      <div className="card-stats-line">
                        <span>★ {item.rosu_sr.toFixed(2)}</span>
                        <span className="stat-dot">•</span>
                        <span>{Math.round(item.effective_bpm)} BPM</span>
                        <span className="stat-dot">•</span>
                        <span>{formatLength(item.drain_sec)}</span>
                        <span className="stat-dot">•</span>
                        <span>Exp. {item.expected_acc.toFixed(1)}%</span>
                        <span className="stat-dot">•</span>
                        <span className="style-badge" data-style={normStyleKey(item.dominant_style)}>
                          {item.dominant_style.toUpperCase()}
                        </span>
                        {item.is_stamina_trap && (
                          <span className="badge push">Stamina</span>
                        )}
                      </div>
                      <StyleMixBar
                        beatmapId={item.beatmap_id}
                        ratePct={item.rate_pct}
                        fallbackStyle={item.dominant_style}
                        isStaminaTrap={item.is_stamina_trap}
                      />
                      <MiniWave profile={item.meta?.density_profile} title={t("densityWaveTooltip")} />
                      <MiniAudioPreview beatmapsetId={item.beatmapset_id} />
                      <div style={{ display: "flex", gap: 6, marginTop: "auto", paddingTop: 2 }}>
                        <button type="button" className="btn-secondary" style={{ padding: "3px 8px", fontSize: 11 }} onClick={() => setSimilarTargetId(item.beatmap_id)}>{lang === "en" ? "Similar" : "Podobne"}</button>
                        {retriedIds.has(item.beatmap_id) && <button type="button" className="btn-secondary" style={{ padding: "3px 8px", fontSize: 11 }} onClick={() => setCompareTargetId(item.beatmap_id)}>{lang === "en" ? "Before \u2192 Now" : "Przed \u2192 Teraz"}</button>}
                      </div>
                      <div className="card-actions">
                        <button
                          type="button"
                          className="btn-primary"
                          disabled={Boolean(openingMapIds[item.beatmap_id])}
                          onClick={() => void handleOpenBeatmap(item.beatmap_id, item.meta?.title)}
                        >
                          {openingMapIds[item.beatmap_id] ? (
                            <Loader2 size={15} style={{ animation: "spin 1s linear infinite" }} />
                          ) : (
                            <ExternalLink size={15} />
                          )}
                          {openingMapIds[item.beatmap_id] ? t("downloadingBtn") : t("openInOsuBtn")}
                        </button>
                      </div>
                    </div>
                  </div>
                ))}
              </div>
            )
          ) : pushVisibleItems.length === 0 ? (
            <div className="empty-state">
              <p>{t("pushEmptyText")}</p>
              <button type="button" className="btn-secondary" onClick={() => void handleDeepSearch()}>
                <Search size={14} />
                {t("deepSearchBtn")}
              </button>
            </div>
          ) : (
            <div className="cards-grid">
              {pushVisibleItems.map((item) => (
                <div
                  key={`${item.beatmap_id}-${item.rate_pct}`}
                  className="map-card is-clickable"
                  onClick={(e) => { if (shouldIgnoreCardClick(e)) return; setDetailsTarget({ beatmapId: item.beatmap_id, ratePct: item.rate_pct, title: item.meta?.title }); }}
                >
                  {item.beatmapset_id > 0 && (
                    <div className="card-bg">
                      <img
                        src={`https://assets.ppy.sh/beatmaps/${item.beatmapset_id}/covers/card@2x.jpg`}
                        alt=""
                        loading="lazy"
                      />
                      <div className="card-bg-gradient" />
                    </div>
                  )}
                  <div className="card-content">
                    <div className="card-top-badges">
                      <div className="badge-row">
                        <span className="badge rate">Rate {(item.rate_pct / 100).toFixed(2)}×</span>
                        {playedIdsLoaded && hasPassedAtRate(item.beatmap_id, item.rate_pct) ? <span className="badge done">{"\u2713"} {lang === "en" ? "Cleared" : "Uko\u0144czone"}{bestAccAtRate(item.beatmap_id, item.rate_pct) !== undefined ? ` (${bestAccAtRate(item.beatmap_id, item.rate_pct)!.toFixed(1)}%)` : ""}</span> : (item.in_lazer_library || sessionOpenedIds.has(item.beatmap_id)) ? <span className="badge done" title={lang === "en" ? "Already in your osu!lazer library" : "Mapa jest ju\u017c w bibliotece osu!lazer"}>{"\u2713"} {lang === "en" ? "Downloaded" : "Pobrana"}</span> : <span className="badge new">{t("newBadge")}</span>}
                        {typeof item.ln_ratio === "number" && <span className="badge ln">LN {Math.round(item.ln_ratio * 100)}%</span>}
                        {item.dan_label && <span className="badge">{item.dan_label}</span>}
                        {item.is_ranked_pp === false && (() => {
                          const st = statusLabel(item.ranked_status);
                          if (st === "Loved") {
                            return <span className="badge" style={{ color: "#f9a8d4" }}>Loved</span>;
                          }
                          return item.rate_pct === 100 ? <span className="badge">Unranked</span> : null;
                        })()}
                        {item.stamina_warning && (
                          <span className="badge" style={{ color: "#ffd0ab" }}>Acc &lt; 93%</span>
                        )}
                      </div>
                      <div style={{ display: "flex", alignItems: "center", gap: 4 }}>
                        <button
                          type="button"
                          className="card-dismiss-btn"
                          style={queueIds.has(item.beatmap_id) ? { color: "var(--accent)" } : undefined}
                          onClick={() =>
                            void handleToggleQueue(
                              buildQueueCard({
                                beatmap_id: item.beatmap_id,
                                beatmapset_id: item.beatmapset_id,
                                status: item.ranked_status,
                                sr: item.rosu_sr,
                                bpm: item.effective_bpm,
                                drain_sec: item.drain_sec,
                                ln_ratio: item.ln_ratio ?? 0,
                                style: item.dominant_style,
                                rate_pct: item.rate_pct,
                                in_lazer_library: item.in_lazer_library,
                                peer_count: item.peer_count ?? 0,
                                meta: item.meta,
                              })
                            )
                          }
                          title={queueIds.has(item.beatmap_id) ? (lang === "en" ? "Remove from queue" : "Usuń z kolejki") : (lang === "en" ? "Add to queue" : "Dodaj do kolejki")}
                        >
                          <Bookmark size={13} fill={queueIds.has(item.beatmap_id) ? "currentColor" : "none"} />
                        </button>
                        <button
                          type="button"
                          className="card-dismiss-btn"
                          onClick={() => void handleDismissBeatmap(item.beatmap_id)}
                          title={t("hideMapBtn")}
                          aria-label={t("hideMapBtn")}
                        >
                          ✕
                        </button>
                      </div>
                    </div>
                    <div>
                      <div className="card-title">
                        {item.meta?.title || `Beatmap #${item.beatmap_id}`}
                      </div>
                      <div className="card-subtitle">
                        {item.meta?.artist || "Practice"} · [{item.meta?.version || "4K"}]
                      </div>
                    </div>
                    <div className="card-stats-line">
                      <span>★ {item.rosu_sr.toFixed(2)}</span>
                      <span className="stat-dot">•</span>
                      <span>{Math.round(item.effective_bpm)} BPM</span>
                      <span className="stat-dot">•</span>
                      <span>{formatLength(item.drain_sec)}</span>
                      <span className="stat-dot">•</span>
                      <span>{t("goalLabel")} {item.expected_acc.toFixed(1)}%</span>
                      <span className="stat-dot">•</span>
                      <span className="style-badge" data-style={normStyleKey(item.dominant_style)}>
                        {item.dominant_style.toUpperCase()}
                      </span>
                      {item.is_stamina_trap && item.dominant_style.toLowerCase() !== "stamina" && (
                        <span className="badge push">Stamina</span>
                      )}
                    </div>
                    <StyleMixBar
                      beatmapId={item.beatmap_id}
                      ratePct={item.rate_pct}
                      fallbackStyle={item.dominant_style}
                      isStaminaTrap={item.is_stamina_trap}
                    />
                    <MiniWave profile={item.meta?.density_profile} title={t("densityWaveTooltip")} />
                    <MiniAudioPreview beatmapsetId={item.beatmapset_id} />
                    <div style={{ display: "flex", gap: 6, marginTop: "auto", paddingTop: 2 }}>
                      <button type="button" className="btn-secondary" style={{ padding: "3px 8px", fontSize: 11 }} onClick={() => setSimilarTargetId(item.beatmap_id)}>{lang === "en" ? "Similar" : "Podobne"}</button>
                      {retriedIds.has(item.beatmap_id) && <button type="button" className="btn-secondary" style={{ padding: "3px 8px", fontSize: 11 }} onClick={() => setCompareTargetId(item.beatmap_id)}>{lang === "en" ? "Before \u2192 Now" : "Przed \u2192 Teraz"}</button>}
                    </div>
                    <div className="card-actions">
                      <button
                        type="button"
                        className="btn-primary"
                        disabled={Boolean(openingMapIds[item.beatmap_id])}
                        onClick={() => void handleOpenBeatmap(item.beatmap_id, item.meta?.title)}
                      >
                        {openingMapIds[item.beatmap_id] ? (
                          <Loader2 size={15} style={{ animation: "spin 1s linear infinite" }} />
                        ) : (
                          <ExternalLink size={15} />
                        )}
                        {openingMapIds[item.beatmap_id] ? t("downloadingBtn") : t("openInOsuBtn")}
                      </button>
                    </div>
                  </div>
                </div>
              ))}
            </div>
          )}
        </>
      )}

      {/* DANS BROWSER TAB */}
      {activeTab === "dans" && (
        <>
          <div className="controls-row">
            <div className="pill-group">
              <button
                type="button"
                className={`pill-btn ${danFamily === "rice" ? "active" : ""}`}
                onClick={() => {
                  setDanFamily("rice");
                  setDanSkill("all");
                  void loadDanBrowser("rice", danTier, danWide, "all", danRate, danOnlyNew, 40);
                }}
              >
                {lang === "en" ? "4K Rice" : "4K Zwykłe (Rice)"}
              </button>
              <button
                type="button"
                className={`pill-btn ${danFamily === "ln" ? "active" : ""}`}
                onClick={() => {
                  const clamped = Math.min(danTier, 16);
                  setDanFamily("ln");
                  setDanTier(clamped);
                  setDanSkill("all");
                  void loadDanBrowser("ln", clamped, danWide, "all", danRate, danOnlyNew, 40);
                }}
              >
                {lang === "en" ? "4K LN (Holds)" : "4K LN (Holdy)"}
              </button>
            </div>

            <div style={{ display: "flex", alignItems: "center", gap: 10, flexWrap: "wrap" }}>
              <select
                className="filter-select"
                value={danTier}
                onChange={(e) => {
                  const nextTier = Number(e.target.value);
                  setDanTier(nextTier);
                  void loadDanBrowser(danFamily, nextTier, danWide, danSkill, danRate, danOnlyNew, 40);
                }}
                title={lang === "en" ? "Pick exact Dan tier" : "Wybierz dokładny poziom Dan"}
              >
                {(danFamily === "ln" ? LN_DAN_TIERS : RC_DAN_TIERS).map((d) => (
                  <option key={d.lvl} value={d.lvl}>
                    Dan: {d.label}
                  </option>
                ))}
              </select>

              <select
                className="filter-select"
                value={danSkill}
                onChange={(e) => {
                  const nextSk = e.target.value;
                  setDanSkill(nextSk);
                  void loadDanBrowser(danFamily, danTier, danWide, nextSk, danRate, danOnlyNew, 40);
                }}
                title={lang === "en" ? "Filter by skill pattern" : "Filtruj po rodzaju skilla"}
              >
                {(danFamily === "ln" ? LN_DAN_SKILLS : RC_DAN_SKILLS).map((sk) => (
                  <option key={sk.id} value={sk.id}>
                    Skill: {sk.id === "all" && lang === "en" ? "All" : sk.label}
                  </option>
                ))}
              </select>

              <select
                className="filter-select"
                value={danRate === null ? "all" : String(danRate)}
                onChange={(e) => {
                  const rf = e.target.value === "all" ? null : Number(e.target.value);
                  setDanRate(rf);
                  void loadDanBrowser(danFamily, danTier, danWide, danSkill, rf, danOnlyNew, 40);
                }}
              >
                <option value="all">{lang === "en" ? "Rate: All" : "Rate: Wszystkie"}</option>
                <option value="100">Nomod (1.00x)</option>
                <option value="75">HT (0.75x)</option>
                <option value="150">DT (1.50x)</option>
              </select>

              <label className="checkbox-row" style={{ paddingTop: 0 }} title={lang === "en" ? "Include neighboring Dan levels (±1)" : "Pokaż też mapy z sąsiednich Danów (±1)"}>
                <input
                  type="checkbox"
                  className="dark-checkbox"
                  checked={danWide}
                  onChange={(e) => {
                    const nw = e.target.checked;
                    setDanWide(nw);
                    void loadDanBrowser(danFamily, danTier, nw, danSkill, danRate, danOnlyNew, 0);
                  }}
                />
                <span>{lang === "en" ? "Wider (±1)" : "Szerszy (±1)"}</span>
              </label>

              <label className="checkbox-row" style={{ paddingTop: 0 }}>
                <input
                  type="checkbox"
                  className="dark-checkbox"
                  checked={danOnlyNew}
                  onChange={(e) => {
                    const nn = e.target.checked;
                    setDanOnlyNew(nn);
                    void loadDanBrowser(danFamily, danTier, danWide, danSkill, danRate, nn, 0);
                  }}
                />
                <span>{lang === "en" ? "Unplayed only" : "Tylko nowe"}</span>
              </label>

              <button
                type="button"
                className="btn-primary"
                disabled={loadingDans}
                onClick={() => void loadDanBrowser(danFamily, danTier, danWide, danSkill, danRate, danOnlyNew, 120)}
                title={lang === "en" ? "Analyze up to 120 more local .osu files with mania-tracker dan-calc" : "Przelicza kolejne lokalne pliki .osu prawdziwym silnikiem mania-tracker i zapisuje na stałe"}
              >
                {loadingDans ? (
                  <Loader2 size={14} style={{ animation: "spin 1s linear infinite" }} />
                ) : (
                  <RefreshCw size={14} />
                )}
                {loadingDans
                  ? (lang === "en" ? "Analyzing..." : "Przeliczam...")
                  : (lang === "en" ? "Analyze more maps" : "Przelicz więcej map")}
              </button>
            </div>
          </div>

          {danResult && (
            <div className="warmup-bar" style={{ fontSize: 12.5, color: "var(--text-muted)", flexWrap: "wrap", gap: 10 }}>
              <span>
                {lang === "en" ? "Found:" : "Znaleziono:"}{" "}
                <strong style={{ color: "var(--text)" }}>
                  {danResult.total_matched && danResult.total_matched > danResult.items.length
                    ? `${danResult.items.length} ${lang === "en" ? "of" : "z"} ${danResult.total_matched}`
                    : danResult.items.length}
                </strong>
                {" • "}
                {danFamily === "ln"
                  ? (lang === "en" ? "Analyzed LN:" : "Przeliczone LN:")
                  : (lang === "en" ? "Analyzed Rice:" : "Przeliczone Rice:")}{" "}
                <strong>{danResult.total_analyzed}</strong> ({danResult.total_with_osu} {lang === "en" ? "total .osu" : "wszystkich .osu"})
                {danResult.player_dan_regular && (
                  <>{" • "}<strong title={lang === "en" ? "Your Rice Dan rating (mania-tracker)" : "Twój poziom Rice wg mania-tracker"}>{danResult.player_dan_regular}</strong></>
                )}
                {danResult.player_dan_ln && (
                  <>{" • "}<strong title={lang === "en" ? "Your LN Dan rating (mania-tracker)" : "Twój poziom LN wg mania-tracker"}>{danResult.player_dan_ln}</strong></>
                )}
              </span>
              {danResult.suggested_dan_lvl !== null && (() => {
                const maxT = danFamily === "ln" ? 16 : 20;
                const myLvl = Math.min(maxT, Math.max(1, Math.round(danResult.suggested_dan_lvl!)));
                const onMyDan = danTier === myLvl;
                return (
                  <button
                    type="button"
                    className="btn-secondary"
                    disabled={onMyDan}
                    style={{ padding: "4px 10px", fontSize: 12, opacity: onMyDan ? 0.45 : 1, cursor: onMyDan ? "default" : "pointer" }}
                    onClick={() => {
                      setDanTier(myLvl);
                      void loadDanBrowser(danFamily, myLvl, danWide, danSkill, danRate, danOnlyNew, 40);
                    }}
                  >
                    {lang === "en" ? "Jump to my Dan" : "Skocz na mój Dan"}
                  </button>
                );
              })()}
            </div>
          )}

          {loadingDans ? (
            <div className="cards-grid">
              <div className="skeleton-card" />
              <div className="skeleton-card" />
              <div className="skeleton-card" />
            </div>
          ) : !danResult || danResult.items.length === 0 ? (
            <div className="empty-state">
              <p>
                {lang === "en"
                  ? "No analyzed maps match this Dan & skill yet. Click below to analyze more local .osu files, or turn on Wider (±1)."
                  : "Brak przeliczonych map dla tego Dana i skilla. Kliknij przycisk niżej, żeby przeanalizować więcej lokalnych plików .osu, albo zaznacz Szerszy (±1)."}
              </p>
              <button
                type="button"
                className="btn-primary"
                onClick={() => void loadDanBrowser(danFamily, danTier, danWide, danSkill, danRate, danOnlyNew, 150)}
              >
                <RefreshCw size={14} />
                {lang === "en" ? "Analyze more maps" : "Przelicz więcej map"}
              </button>
            </div>
          ) : (
            <div className="cards-grid">
              {danResult.items.map((item: DanBrowserItem) => (
                <div
                  key={`${item.beatmap_id}-${item.rate_pct}`}
                  className="map-card is-clickable"
                  onClick={(e) => { if (shouldIgnoreCardClick(e)) return; setDetailsTarget({ beatmapId: item.beatmap_id, ratePct: item.rate_pct, title: item.meta?.title }); }}
                >
                  {item.beatmapset_id > 0 && (
                    <div className="card-bg">
                      <img
                        src={`https://assets.ppy.sh/beatmaps/${item.beatmapset_id}/covers/card@2x.jpg`}
                        alt=""
                        loading="lazy"
                      />
                      <div className="card-bg-gradient" />
                    </div>
                  )}
                  <div className="card-content">
                    <div className="card-top-badges">
                      <div className="badge-row">
                        <span className="badge pp" title={lang === "en" ? "Dan rating from mania-tracker dan-calc" : "Dokładna ocena mania-tracker dan-calc"}>{item.dan_label}</span>
                        <span className="badge">{statusLabel(item.ranked_status)}</span>
                        {item.rate_pct !== 100 && (
                          <span className="badge rate">{item.rate_pct === 150 ? "DT 1.50x" : item.rate_pct === 75 ? "HT 0.75x" : `${(item.rate_pct / 100).toFixed(2)}x`}</span>
                        )}
                        {playedIdsLoaded && hasPassedAtRate(item.beatmap_id, item.rate_pct) ? <span className="badge done">{"\u2713"} {lang === "en" ? "Cleared" : "Uko\u0144czone"}{bestAccAtRate(item.beatmap_id, item.rate_pct) !== undefined ? ` (${bestAccAtRate(item.beatmap_id, item.rate_pct)!.toFixed(1)}%)` : ""}</span> : (item.in_lazer_library || sessionOpenedIds.has(item.beatmap_id)) ? <span className="badge done" title={lang === "en" ? "Already in your osu!lazer library" : "Mapa jest ju\u017c w bibliotece osu!lazer"}>{"\u2713"} {lang === "en" ? "Downloaded" : "Pobrana"}</span> : <span className="badge new">{t("newBadge")}</span>}
                        <span className="badge ln">LN {Math.round(item.ln_ratio * 100)}%</span>
                      </div>
                      <div style={{ display: "flex", alignItems: "center", gap: 4 }}>
                        <button
                          type="button"
                          className="card-dismiss-btn"
                          style={queueIds.has(item.beatmap_id) ? { color: "var(--accent)" } : undefined}
                          onClick={() =>
                            void handleToggleQueue(
                              buildQueueCard({
                                beatmap_id: item.beatmap_id,
                                beatmapset_id: item.beatmapset_id,
                                status: item.ranked_status,
                                sr: item.rosu_sr,
                                bpm: item.effective_bpm,
                                drain_sec: item.drain_sec,
                                ln_ratio: item.ln_ratio,
                                style: item.primary_tile,
                                rate_pct: item.rate_pct,
                                in_lazer_library: item.in_lazer_library,
                                peer_count: item.peer_count,
                                meta: item.meta,
                              })
                            )
                          }
                          title={queueIds.has(item.beatmap_id) ? (lang === "en" ? "Remove from queue" : "Usuń z kolejki") : (lang === "en" ? "Add to queue" : "Dodaj do kolejki")}
                        >
                          <Bookmark size={13} fill={queueIds.has(item.beatmap_id) ? "currentColor" : "none"} />
                        </button>
                        <button
                          type="button"
                          className="card-dismiss-btn"
                          onClick={() => void handleDismissBeatmap(item.beatmap_id)}
                          title={t("hideMapBtn")}
                          aria-label={t("hideMapBtn")}
                        >
                          ✕
                        </button>
                      </div>
                    </div>
                    <div>
                      <div className="card-title">
                        {item.meta?.title || `Beatmap #${item.beatmap_id}`}
                      </div>
                      <div className="card-subtitle">
                        {item.meta?.artist || t("unknownArtist")} · [{item.meta?.version || "4K"}]
                      </div>
                    </div>
                    <div className="card-stats-line">
                      {item.rosu_sr > 0 && (
                        <>
                          <span>★ {item.rosu_sr.toFixed(2)}</span>
                          <span className="stat-dot">•</span>
                        </>
                      )}
                      <span>{Math.round(item.effective_bpm)} BPM</span>
                      <span className="stat-dot">•</span>
                      <span>{formatLength(item.drain_sec)}</span>
                      <span className="stat-dot">•</span>
                      <span className="style-badge" data-style={normStyleKey(item.primary_tile)}>
                        {(item.all_tiles.length > 0 ? item.all_tiles.map((tl) => (tl.toLowerCase() === "jack" ? item.primary_tile : tl)) : [item.primary_tile]).filter((v, i, a) => v && a.indexOf(v) === i).map((v) => { const k = v.toLowerCase(); if (k === "lnhybrid") return "LN Hybrid"; if (k === "lnwalls") return "LN Walls"; if (k === "lntechnical" || k === "lntech") return "LN Tech"; if (k === "lnspeed") return "LN Speed"; if (k === "lnrelease") return "LN Release"; if (k === "lninverse" || k === "lninv") return "LN Inverse"; if (k === "lndensity") return "LN Density"; if (k === "lnpattern") return "LN Pattern"; return k.startsWith("ln") && k.length > 2 ? `LN ${v.slice(2).toUpperCase()}` : v.toUpperCase(); }).join(" \u2022 ")}
                      </span>
                    </div>
                    <StyleMixBar beatmapId={item.beatmap_id} ratePct={item.rate_pct} fallbackStyle={item.primary_tile} />
                    <MiniWave profile={item.meta?.density_profile} title={t("densityWaveTooltip")} />
                    <MiniAudioPreview beatmapsetId={item.beatmapset_id} />
                    <div style={{ display: "flex", gap: 6, marginTop: "auto", paddingTop: 2 }}>
                      <button type="button" className="btn-secondary" style={{ padding: "3px 8px", fontSize: 11 }} onClick={() => setSimilarTargetId(item.beatmap_id)}>{lang === "en" ? "Similar" : "Podobne"}</button>
                      {retriedIds.has(item.beatmap_id) && <button type="button" className="btn-secondary" style={{ padding: "3px 8px", fontSize: 11 }} onClick={() => setCompareTargetId(item.beatmap_id)}>{lang === "en" ? "Before \u2192 Now" : "Przed \u2192 Teraz"}</button>}
                    </div>
                    <div className="card-actions">
                      <button
                        type="button"
                        className="btn-primary"
                        disabled={Boolean(openingMapIds[item.beatmap_id])}
                        onClick={() => void handleOpenBeatmap(item.beatmap_id, item.meta?.title)}
                      >
                        {openingMapIds[item.beatmap_id] ? (
                          <Loader2 size={15} style={{ animation: "spin 1s linear infinite" }} />
                        ) : (
                          <ExternalLink size={15} />
                        )}
                        {openingMapIds[item.beatmap_id] ? t("downloadingBtn") : t("openInOsuBtn")}
                      </button>
                    </div>
                  </div>
                </div>
              ))}
            </div>
          )}
        </>
      )}

      {/* WEEKLY NEW TAB */}
      {activeTab === "weekly" && (
        <WeeklyNewTab
          lang={lang}
          openingMapIds={openingMapIds}
          queueIds={queueIds}
          playedBeatmapIds={playedBeatmapIds}
          playedIdsLoaded={playedIdsLoaded}
          openedIds={sessionOpenedIds}
          onOpenBeatmap={(id, title) => void handleOpenBeatmap(id, title)}
          onOpenSimilar={(id) => setSimilarTargetId(id)}
          onOpenDetails={(id, ratePct, title) => setDetailsTarget({ beatmapId: id, ratePct, title })}
          onToggleQueueById={(_id, seed) => {
            if (!seed) {
              pushToast(t("toastQueueError"), "error");
              return;
            }
            void handleToggleQueue(buildQueueCard(seed));
          }}
          onNotify={pushToast}
        />
      )}

      {/* PROGRESS TAB */}
      {activeTab === "progress" && (
        <ProgressTab
          lang={lang}
          liveSyncVersion={liveSyncVersion}
                replayDiag={replayDiag}
          onOpenCompare={(id) => setCompareTargetId(id)}
          onOpenSimilar={(id) => setSimilarTargetId(id)}
          onOpenBeatmap={(id, title) => void handleOpenBeatmap(id, title)}
        />
      )}

      {/* PRACTICE PLAN TAB (kept mounted so switching tabs is instant and preserves focus/state) */}
      <div style={{ display: activeTab === "practice" ? "contents" : "none" }}>
        <PracticePlanTab
          lang={lang}
          openingMapIds={openingMapIds}
          queueIds={queueIds}
          playedBeatmapIds={playedBeatmapIds}
          bestAccByBeatmap={bestAccByBeatmap}
          rateAccByBeatmap={rateAccByBeatmap}
          playedIdsLoaded={playedIdsLoaded}
          liveSyncVersion={liveSyncVersion}
          onSyncBeforeNewSession={syncScoresBeforeNewSession}
          onOpenBeatmap={(id, title) => void handleOpenBeatmap(id, title)}
          onOpenSimilar={(id) => setSimilarTargetId(id)}
          onOpenDetails={(id, ratePct, title) => setDetailsTarget({ beatmapId: id, ratePct, title })}
          onToggleQueueById={(_id, seed) => {
            if (!seed) {
              pushToast(t("toastQueueError"), "error");
              return;
            }
            void handleToggleQueue(buildQueueCard(seed));
          }}
          onNotify={pushToast}
        />
      </div>

      {/* LUCKY MAP TAB */}
      {activeTab === "lucky" && (
        <LuckyMapTab
          isActiveTab={activeTab === "lucky"}
          hasApiKeys={hasApiKeys}
          liveSyncVersion={liveSyncVersion}
          onOpenedMap={activateFastPoll}
          onOpenSettings={() => setSettingsOpen(true)}
          onOpenDetails={(id, ratePct, title) => setDetailsTarget({ beatmapId: id, ratePct, title })}
          onNotify={pushToast}
        />
      )}

      {/* QUEUE TAB */}
      {activeTab === "queue" && (
        <div style={{ display: "flex", flexDirection: "column", gap: 16 }}>
          <form
            className="warmup-bar"
            style={{ gap: 10, flexWrap: "wrap", alignItems: "center" }}
            onSubmit={(e) => {
              e.preventDefault();
              void runMapSearch(false);
            }}
          >
            <div style={{ flexBasis: "100%", display: "flex", flexDirection: "column", gap: 2 }}>
              <strong style={{ fontSize: 14.5, display: "inline-flex", alignItems: "center", gap: 7 }}>
                <Search size={15} color="var(--accent)" />
                {lang === "en" ? "Search any 4K map on osu!" : "Wyszukiwarka map 4K z ca\u0142ego osu!"}
              </strong>
              <span style={{ fontSize: 12, color: "var(--text-muted)" }}>
                {lang === "en"
                  ? "Search locally or click \"Download from osu!\" to fetch by title, artist, mapper, link, or ID — and save favorites to your queue below."
                  : "Szukaj lokalnie albo kliknij \u201ePobierz z osu!\u201d, aby doci\u0105gn\u0105\u0107 map\u0119 po tytule, arty\u015bcie, maperze, linku lub ID — a wybrane zapiszesz w kolejce poni\u017cej."}
              </span>
            </div>
            <input
              type="text"
              value={searchQuery}
              onChange={(e) => setSearchQuery(e.target.value)}
              placeholder={
                lang === "en"
                  ? "Search by title, artist, mapper, or osu! link/ID..."
                  : "Szukaj po nazwie, artyście, maperze albo linku/ID z osu!..."
              }
              style={{
                flex: "1 1 280px",
                padding: "9px 12px",
                borderRadius: 10,
                border: "1px solid rgba(255,255,255,0.12)",
                background: "rgba(0,0,0,0.28)",
                color: "var(--text)",
                fontSize: 13.5,
                outline: "none",
              }}
            />
            <button
              type="submit"
              className="btn-primary"
              disabled={searchingMaps || !searchQuery.trim()}
            >
              {searchingMaps ? (
                <Loader2 size={14} style={{ animation: "spin 1s linear infinite" }} />
              ) : (
                <Search size={14} />
              )}
              {searchingMaps
                ? (lang === "en" ? "Searching..." : "Szukam...")
                : (lang === "en" ? "Search" : "Szukaj")}
            </button>
            <button
              type="button"
              className="btn-secondary"
              disabled={searchingMaps || !searchQuery.trim() || !hasApiKeys}
              onClick={() => void runMapSearch(true)}
              title={
                lang === "en"
                  ? "Force download matching 4K maps from osu! directly into the app"
                  : "Pobierz pasujące mapy 4K z osu! prosto do apki (nie otwiera gry)"
              }
            >
              <FolderSearch size={14} />
              {lang === "en" ? "Download from osu!" : "Pobierz z osu!"}
            </button>
          </form>

          {searchResp && (() => {
            const groups: { key: string; items: SearchResultItem[] }[] = [];
            const byKey = new Map<string, { key: string; items: SearchResultItem[] }>();
            for (const it of searchResp.items) {
              const k = it.beatmapset_id > 0
                ? `set:${it.beatmapset_id}`
                : `meta:${it.title.toLowerCase()}||${it.artist.toLowerCase()}`;
              let g = byKey.get(k);
              if (!g) {
                g = { key: k, items: [] };
                byKey.set(k, g);
                groups.push(g);
              }
              g.items.push(it);
            }
            const totalDiffs = searchResp.items.length;
            const songWord = (n: number) =>
              lang === "en"
                ? (n === 1 ? "song" : "songs")
                : (n === 1 ? "piosenka" : (n % 10 >= 2 && n % 10 <= 4 && (n % 100 < 12 || n % 100 > 14) ? "piosenki" : "piosenek"));
            const diffWord = (n: number) =>
              lang === "en"
                ? (n === 1 ? "diff" : "diffs")
                : (n === 1 ? "diff" : (n % 10 >= 2 && n % 10 <= 4 && (n % 100 < 12 || n % 100 > 14) ? "diffy" : "diff\u00f3w"));
            return (
              <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
                <div style={{ display: "flex", alignItems: "center", justifyContent: "space-between", flexWrap: "wrap", gap: 8 }}>
                  <strong style={{ fontSize: 14 }}>
                    {lang === "en" ? "Search results" : "Wyniki wyszukiwania"}:{" "}
                    {groups.length < totalDiffs
                      ? `${groups.length} ${songWord(groups.length)} (${totalDiffs} ${diffWord(totalDiffs)})`
                      : `(${totalDiffs})`}
                    {searchResp.note && (
                      <span style={{ fontWeight: 400, color: "var(--text-muted)", fontSize: 12.5, marginLeft: 10 }}>
                        {lang === "en"
                          ? searchResp.note
                              .replace(/^Pobrano (\d+) map 4K prosto do apki!$/, "Downloaded $1 4K maps into the app!")
                              .replace("Nie znaleziono pasujących map 4K w osu!.", "No matching 4K maps found on osu!.")
                              .replace("Wpisz nazwę mapy, artystę lub link z osu!.", "Enter a map title, artist, or osu! link.")
                              .replace("Brak Client ID / Client Secret w Ustawieniach.", "Missing Client ID / Client Secret in Settings.")
                              .replace("Najpierw skonfiguruj konto osu! w Ustawieniach.", "Configure your osu! account in Settings first.")
                          : searchResp.note}
                      </span>
                    )}
                  </strong>
                  <button
                    type="button"
                    className="btn-secondary"
                    style={{ padding: "4px 10px", fontSize: 12 }}
                    onClick={() => {
                      setSearchResp(null);
                      setSearchQuery("");
                      setSelectedSearchDiff({});
                    }}
                  >
                    {lang === "en" ? "Clear" : "Wyczyść"}
                  </button>
                </div>
                {groups.length === 0 ? (
                  <div className="empty-state">
                    <p>
                      {lang === "en"
                        ? "No matching maps found locally. Try \"Download from osu!\" above."
                        : "Brak pasuj\u0105cych map w lokalnej bazie. Spr\u00f3buj klikn\u0105\u0107 \u201ePobierz z osu!\u201d wy\u017cej."}
                    </p>
                  </div>
                ) : (
                  <div className="cards-grid">
                    {groups.map((g) => {
                      const sortedDiffs = [...g.items].sort((a, b) => b.rosu_sr - a.rosu_sr);
                      const pickedId = selectedSearchDiff[g.key];
                      const item = g.items.find((x) => x.beatmap_id === pickedId) ?? g.items[0];
                      const inQ = queueIds.has(item.beatmap_id);
                      return (
                        <div
                          key={g.key}
                          className="map-card is-clickable"
                          onClick={(e) => { if (shouldIgnoreCardClick(e)) return; setDetailsTarget({ beatmapId: item.beatmap_id, ratePct: 100, title: item.title }); }}
                        >
                          {item.beatmapset_id > 0 && (
                            <div className="card-bg">
                              <img
                                src={`https://assets.ppy.sh/beatmaps/${item.beatmapset_id}/covers/card@2x.jpg`}
                                alt=""
                                loading="lazy"
                              />
                              <div className="card-bg-gradient" />
                            </div>
                          )}
                          <div className="card-content">
                            <div className="card-top-badges">
                              <div className="badge-row">
                                {item.dan_label && <span className="badge pp">{item.dan_label}</span>}
                                <span className="badge">{statusLabel(item.status)}</span>
                                {item.source === "downloaded" && (
                                  <span className="badge done">
                                    {lang === "en" ? "Downloaded" : "Pobrana"}
                                  </span>
                                )}
                                <span className="badge ln">LN {Math.round(item.ln_ratio * 100)}%</span>
                                {g.items.length > 1 && (
                                  <span className="badge">{g.items.length} {diffWord(g.items.length)}</span>
                                )}
                              </div>
                              <button
                                type="button"
                                className="card-dismiss-btn"
                                style={inQ ? { color: "var(--accent)" } : undefined}
                                onClick={() =>
                                  void handleToggleQueue(
                                    buildQueueCard({
                                      beatmap_id: item.beatmap_id,
                                      beatmapset_id: item.beatmapset_id,
                                      status: item.status,
                                      sr: item.rosu_sr,
                                      bpm: item.bpm,
                                      drain_sec: item.drain_sec,
                                      ln_ratio: item.ln_ratio,
                                      style: item.style,
                                      in_lazer_library: item.in_lazer_library,
                                      peer_count: item.peer_count,
                                      direct: {
                                        title: item.title,
                                        artist: item.artist,
                                        version: item.version,
                                        creator: item.creator,
                                        genre_name: item.genre_name,
                                        language_name: item.language_name,
                                        tags: item.tags,
                                        favourite_count: item.favourite_count,
                                        play_count: item.play_count,
                                        chordjack_score: item.chordjack_score,
                                        speedjack_score: item.speedjack_score,
                                        density_profile: item.density_profile,
                                      },
                                    })
                                  )
                                }
                                title={inQ ? (lang === "en" ? "Remove from queue" : "Usuń z kolejki") : (lang === "en" ? "Add to queue" : "Dodaj do kolejki")}
                              >
                                <Bookmark size={14} fill={inQ ? "currentColor" : "none"} />
                              </button>
                            </div>
                            <div>
                              <div className="card-title">
                                {item.title}
                              </div>
                              <div className="card-subtitle">
                                {g.items.length > 1 ? item.artist : `${item.artist} \u00b7 [${item.version}]`}
                              </div>
                              {g.items.length > 1 && (
                                <select
                                  value={item.beatmap_id}
                                  onClick={(e) => e.stopPropagation()}
                                  onChange={(e) => {
                                    e.stopPropagation();
                                    const nextId = Number(e.target.value);
                                    setSelectedSearchDiff((prev) => ({ ...prev, [g.key]: nextId }));
                                  }}
                                  style={{
                                    width: "100%",
                                    marginTop: 6,
                                    padding: "5px 8px",
                                    borderRadius: 8,
                                    border: "1px solid rgba(255,255,255,0.14)",
                                    background: "rgba(18,16,28,0.92)",
                                    color: "var(--text)",
                                    fontSize: 12,
                                    outline: "none",
                                    cursor: "pointer",
                                  }}
                                >
                                  {sortedDiffs.map((d) => (
                                    <option key={d.beatmap_id} value={d.beatmap_id}>
                                      {`[${d.version}] \u00b7 \u2605${d.rosu_sr.toFixed(2)}${d.dan_label ? ` \u00b7 ${d.dan_label}` : ""} \u00b7 ${d.style.toUpperCase()}`}
                                    </option>
                                  ))}
                                </select>
                              )}
                            </div>
                            <div className="card-stats-line">
                              <span>★ {item.rosu_sr.toFixed(2)}</span>
                              <span className="stat-dot">•</span>
                              <span>{Math.round(item.bpm)} BPM</span>
                              <span className="stat-dot">•</span>
                              <span>{formatLength(item.drain_sec)}</span>
                              <span className="stat-dot">•</span>
                              <span className="style-badge" data-style={normStyleKey(item.style)}>{item.style.toUpperCase()}</span>
                            </div>
                            <StyleMixBar beatmapId={item.beatmap_id} fallbackStyle={item.style} />
                            <MiniWave profile={item.density_profile} title={t("densityWaveTooltip")} />
                            <MiniAudioPreview beatmapsetId={item.beatmapset_id} />
                            <div className="card-actions" style={{ display: "flex", gap: 8, marginTop: "auto" }}>
                              <button
                                type="button"
                                className="btn-primary"
                                disabled={Boolean(openingMapIds[item.beatmap_id])}
                                onClick={(e) => { e.stopPropagation(); void handleOpenBeatmap(item.beatmap_id, item.title); }}
                              >
                                {openingMapIds[item.beatmap_id] ? (
                                  <Loader2 size={15} style={{ animation: "spin 1s linear infinite" }} />
                                ) : (
                                  <ExternalLink size={15} />
                                )}
                                {openingMapIds[item.beatmap_id] ? t("downloadingBtn") : t("openInOsuBtn")}
                              </button>
                            </div>
                          </div>
                        </div>
                      );
                    })}
                  </div>
                )}
              </div>
            );
          })()}

          <div style={{ display: "flex", flexDirection: "column", gap: 10 }}>
            <strong style={{ fontSize: 14 }}>
              {lang === "en" ? "Saved queue" : "Twoja kolejka"} ({queueCards.length})
            </strong>
            {queueCards.length === 0 ? (
              <div className="empty-state">
                <p>
                  {lang === "en"
                    ? "Your queue is empty. Click the bookmark icon on any card or search above to add maps."
                    : "Kolejka jest pusta — kliknij ikonkę zakładki na dowolnej karcie albo wyszukaj mapę wyżej."}
                </p>
              </div>
            ) : (
              <div className="cards-grid">
                {queueCards.map((card) => (
                  <MapCard
                    key={card.beatmap_id}
                    card={{
                      ...card,
                      is_new: playedIdsLoaded ? !hasPassedAtRate(card.beatmap_id, card.recommended_rate ? Math.round(card.recommended_rate * 100) : 100) : card.is_new,
                    }}
                    isPassed={playedIdsLoaded && hasPassedAtRate(card.beatmap_id, card.recommended_rate ? Math.round(card.recommended_rate * 100) : 100)}
                    bestAcc={bestAccAtRate(card.beatmap_id, card.recommended_rate ? Math.round(card.recommended_rate * 100) : 100)}
                    onOpenSimilar={(c) => setSimilarTargetId(c.beatmap_id)}
                    onOpenDetails={(id, ratePct, title) => setDetailsTarget({ beatmapId: id, ratePct, title })}
                    isOpening={Boolean(openingMapIds[card.beatmap_id])}
                    onOpenInOsu={(c) => void handleOpenBeatmap(c.beatmap_id, c.title)}
                    onToggleQueue={handleToggleQueue}
                    onVoteMusic={handleVoteMusic}
                    onDismiss={(c) => void handleDismissBeatmap(c.beatmap_id)}
                    showDismiss={true}
                  />
                ))}
              </div>
            )}
          </div>
        </div>
      )}
      
      </>
      )}
      </div>
{settingsOpen && config && (
        <SettingsModal
          config={config}
          dismissedCount={dismissedCount}
          onDismissedCountChange={(cnt) => setDismissedCount(cnt)}
          onClose={() => setSettingsOpen(false)}
          onOpenWhatsNew={() => {
            setSettingsOpen(false);
            setWhatsNewOpen(true);
          }}
          onSaveConfig={handleConnect}
          onRefreshProfile={handleRefreshProfile}
          onSyncLazerLibrary={handleSyncLazerLibrary}
          onToggleAutoScanLazer={handleToggleAutoScanLazer}
          onSyncMissingTop100={handleSyncMissingTop100}
          onExportSeedPack={async () => {
            try {
              const summary = await invoke<{
                beatmaps_count: number;
                metrics_count: number;
                fetched_new: number;
                output_path: string;
              }>("build_and_export_seed_pack", { fetchMissing: true });
              pushToast(
                `${t("seedPackExportedPrefix")} ${summary.beatmaps_count} map (${summary.metrics_count} rate'ów)`,
                "success"
              );
            } catch (err) {
              pushToast(
                typeof err === "string" ? translateBackend(err) : "Błąd eksportu Seed Pack 4K",
                "error"
              );
            }
          }}
          onClearDismissedBeatmaps={async () => {
            const removed = await invoke<number>("clear_dismissed_beatmaps");
            setDismissedCount(0);
            pushToast(
              `${t("toastRestoredHiddenPrefix")} ${removed} ${t("toastRestoredHiddenSuffix")}`,
              "success"
            );
            if (activeTab === "discover") {
              await loadDiscoverCached();
            } else if (activeTab === "push") {
              if (pushSubTab === "pp_farm") {
                await loadPpFarm(ppOnlyNew, includeStaminaTraps, ppStyleFilter, maxLnPercent, false);
              } else {
                await loadPushMode();
              }
            } else if (activeTab === "warmup") {
              await loadWarmupPlan();
            }
          }}
        />
      )}

      <div style={{ display: "flex", justifyContent: "flex-end", alignItems: "center", gap: 10, padding: "4px 2px 2px", opacity: 0.55 }}>
        <span style={{ color: "var(--text-muted)", fontSize: 11 }}>
          by{" "}
          <a
            href="https://github.com/Xkertix/taktix-4k-mania"
            target="_blank"
            rel="noreferrer"
            style={{ color: "var(--text-muted)", textDecoration: "underline" }}
          >
            Xkertix
          </a>
        </span>
        <span style={{ color: "var(--text-muted)", fontSize: 11 }}>|</span>
        <button
          type="button"
          onClick={() => setWhatsNewOpen(true)}
          style={{
            background: "transparent",
            border: "none",
            color: "var(--text-muted)",
            fontSize: 11,
            cursor: "pointer",
            textDecoration: "underline",
          }}
        >
          {appVersion
            ? `v${appVersion} · ${lang === "en" ? "What's new" : "Co nowego"}`
            : lang === "en" ? "What's new" : "Co nowego"}
        </button>
        <span style={{ color: "var(--text-muted)", fontSize: 11 }}>|</span>
        <button
          type="button"
          onClick={() => void openNotices()}
          style={{
            background: "transparent",
            border: "none",
            color: "var(--text-muted)",
            fontSize: 11,
            cursor: "pointer",
            textDecoration: "underline",
          }}
        >
          {lang === "en" ? "Open-source licenses (MIT)" : "Licencje open-source (MIT)"}
        </button>
      </div>

      {whatsNewOpen && (
        <WhatsNewModal
          currentVersion={appVersion}
          onClose={handleCloseWhatsNew}
        />
      )}

      {noticesOpen && (
        <div
          style={{
            position: "fixed",
            inset: 0,
            zIndex: 9999,
            background: "rgba(0,0,0,0.68)",
            display: "flex",
            alignItems: "center",
            justifyContent: "center",
            padding: 20,
          }}
          onClick={() => setNoticesOpen(false)}
        >
          <div
            style={{
              background: "#181822",
              border: "1px solid rgba(255,255,255,0.14)",
              borderRadius: 14,
              maxWidth: 680,
              width: "100%",
              maxHeight: "80vh",
              padding: 18,
              display: "flex",
              flexDirection: "column",
              gap: 12,
            }}
            onClick={(e) => e.stopPropagation()}
          >
            <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center" }}>
              <strong style={{ fontSize: 15 }}>{lang === "en" ? "Open-source licenses (MIT)" : "Licencje open-source (MIT)"}</strong>
              <button type="button" className="btn-secondary" onClick={() => setNoticesOpen(false)}>
                {lang === "en" ? "Close" : "Zamknij"}
              </button>
            </div>
            <pre
              style={{
                whiteSpace: "pre-wrap",
                fontSize: 11.5,
                lineHeight: 1.45,
                color: "var(--text-muted)",
                overflowY: "auto",
                background: "rgba(0,0,0,0.3)",
                padding: 12,
                borderRadius: 8,
                margin: 0,
              }}
            >
              {noticesText}
            </pre>
          </div>
        </div>
      )}

      {compareTargetId !== null && (
        <BeforeAfterModal
          beatmapId={compareTargetId}
          lang={lang}
          onClose={() => setCompareTargetId(null)}
        />
      )}

      {similarTargetId !== null && (
        <SimilarMapsModal
          beatmapId={similarTargetId}
          lang={lang}
          openingMapIds={openingMapIds}
          queueIds={queueIds}
          onOpenBeatmap={(id, title) => void handleOpenBeatmap(id, title)}
          onSelectAnother={(id) => setSimilarTargetId(id)}
          onToggleQueueById={(_id, seed) => {
            if (!seed) {
              pushToast(t("toastQueueError"), "error");
              return;
            }
            void handleToggleQueue(buildQueueCard(seed));
          }}
          onClose={() => setSimilarTargetId(null)}
        />
      )}

      {detailsTarget !== null && (
        <MapDetailsModal
          target={detailsTarget}
          lang={lang}
          isOpening={Boolean(openingMapIds[detailsTarget.beatmapId])}
          openingMapIds={openingMapIds}
          inQueue={queueIds.has(detailsTarget.beatmapId)}
          queueIds={queueIds}
          onOpenBeatmap={(id, title) => void handleOpenBeatmap(id, title)}
          onOpenSimilar={(id) => {
            setDetailsTarget(null);
            setSimilarTargetId(id);
          }}
          onToggleQueue={(payload: MapDetailsPayload) => {
            const bm = payload.beatmap;
            const cache = payload.cache;
            const m = payload.rate_metrics.find((x) => x.rate_pct === payload.selected_rate_pct) ?? payload.rate_metrics[0];
            void handleToggleQueue(
              buildQueueCard({
                beatmap_id: payload.beatmap_id,
                beatmapset_id: bm?.beatmapset_id || cache?.beatmapset_id || 0,
                status: bm?.ranked_status || cache?.status || "",
                sr: m?.rosu_sr ?? cache?.star_rating ?? 0,
                bpm: bm?.bpm_mode ?? cache?.bpm ?? 120,
                drain_sec: bm?.drain_sec ?? cache?.hit_length ?? cache?.total_length ?? 0,
                ln_ratio: bm?.ln_ratio ?? (cache ? cache.ln_percent / 100 : 0),
                style: payload.resolved_style,
                rate_pct: payload.selected_rate_pct,
                in_lazer_library: bm?.in_lazer_library ?? false,
                direct: cache
                  ? {
                      title: cache.title,
                      artist: cache.artist,
                      version: cache.version,
                      creator: cache.creator,
                      genre_name: "",
                      language_name: "",
                      tags: "",
                      favourite_count: cache.favourite_count,
                      play_count: cache.play_count,
                      chordjack_score: cache.chordjack_score,
                      speedjack_score: cache.speedjack_score,
                      density_profile: cache.density_profile,
                    }
                  : undefined,
              })
            );
          }}
          onClose={() => setDetailsTarget(null)}
        />
      )}

      <div className="toast-stack">
        {toasts.map((tItem) => (
          <div key={tItem.id} className={`toast ${tItem.tone}`}>
            {tItem.message}
          </div>
        ))}
      </div>
    </div>
  );
}

export default function App() {
  return (
    <AudioProvider>
      <InnerApp />
    </AudioProvider>
  );
}
