export interface StyleMixEntry {
  key: string;
  pct: number;
}

export interface MapDetailsBeatmapInfo {
  beatmap_id: number;
  beatmapset_id: number;
  ranked_status: string;
  total_notes: number;
  ln_count: number;
  ln_ratio: number;
  drain_sec: number;
  bpm_mode: number;
  bpm_max: number;
  sv_change_count: number;
  sv_multiplier_std: number;
  has_bpm_gimmick: boolean;
  is_stamina_trap: boolean;
  dominant_style: string;
  style_tags: string[];
  in_lazer_library: boolean;
}

export interface MapDetailsCacheInfo {
  beatmapset_id: number;
  title: string;
  artist: string;
  version: string;
  creator: string;
  status: string;
  star_rating: number;
  bpm: number;
  total_length: number;
  hit_length: number;
  play_count: number;
  favourite_count: number;
  avg_nps: number;
  peak_nps: number;
  ln_percent: number;
  chordjack_score: number;
  speedjack_score: number;
  stream_score: number;
  tech_score: number;
  style_label: string;
  density_profile: number[];
}

export interface MapDetailsRateMetrics {
  beatmap_id: number;
  rate_pct: number;
  is_ranked_rate: boolean;
  rosu_sr: number;
  rosu_pp_92: number;
  rosu_pp_94: number;
  rosu_pp_95: number;
  rosu_pp_96: number;
  rosu_pp_97: number;
  rosu_pp_98: number;
  rosu_pp_99: number;
  is_vibro_at_rate: boolean;
  max_combo: number;
  n_objects: number;
  n_hold_notes: number;
  is_convert: boolean;
}

export interface MapDetailsDanRate {
  rate_pct: number;
  family: string;
  display_name: string;
  raw_dan: number;
  confidence: number;
  rice_raw_dan: number | null;
  rice_display_name: string | null;
  ln_raw_dan: number | null;
  ln_display_name: string | null;
  is_hybrid: boolean;
  primary_tile: string;
  tiles: string[];
  msd_entries: [string, number][];
  ln_ratio: number;
  resolved_style: string;
  style_mix: StyleMixEntry[];
}

export interface MapDetailsPlayerScore {
  score_id: number;
  beatmap_id: number;
  is_lazer: boolean;
  passed: boolean;
  mods_json: string;
  rate_pct: number;
  n320: number;
  n300: number;
  n200: number;
  n100: number;
  n50: number;
  n_miss: number;
  acc_305: number;
  acc_320: number;
  pp_official: number | null;
  played_at: number;
  is_top100: boolean;
}

export interface SiblingDiffSummary {
  beatmap_id: number;
  version: string;
  star_rating: number;
  in_lazer_library: boolean;
}

export interface MapDetailsPayload {
  beatmap_id: number;
  selected_rate_pct: number;
  available_rates: number[];
  resolved_style: string;
  style_mix: StyleMixEntry[];
  beatmap: MapDetailsBeatmapInfo | null;
  cache: MapDetailsCacheInfo | null;
  rate_metrics: MapDetailsRateMetrics[];
  dan_estimates: MapDetailsDanRate[];
  player_scores: MapDetailsPlayerScore[];
  diffs: SiblingDiffSummary[];
}

export interface MapDetailsTarget {
  beatmapId: number;
  ratePct?: number;
  title?: string;
}

export function shouldIgnoreCardClick(e: { target: EventTarget | null }): boolean {
  const el = e.target as HTMLElement | null;
  if (!el || typeof el.closest !== "function") return false;
  return Boolean(
    el.closest("button, a, input, select, label, .card-audio-row, .audio-row, .mini-audio-preview")
  );
}

export function normStyleKey(raw: string): string {
  const s = (raw || "").trim().toLowerCase();
  if (s === "jumpstream" || s === "js") return "js";
  if (s === "handstream" || s === "hs") return "hs";
  if (s === "chordjack" || s === "cj") return "cj";
  if (s === "jackspeed" || s === "speedjack" || s === "sj") return "speedjack";
  if (s === "technical" || s === "tech") return "tech";
  if (s === "stamina") return "stamina";
  if (s === "stream") return "stream";
  if (s === "speed") return "speed";
  if (s === "ln" || s.startsWith("ln")) return "ln";
  if (s === "sv") return "sv";
  if (s === "hybrid") return "hybrid";
  if (s === "dump") return "dump";
  return s || "stream";
}

export function styleShortLabel(key: string): string {
  switch (normStyleKey(key)) {
    case "js": return "JS";
    case "hs": return "HS";
    case "cj": return "CJ";
    case "speedjack": return "SJ";
    case "stamina": return "Stam";
    case "stream": return "Stream";
    case "speed": return "Speed";
    case "tech": return "Tech";
    case "ln": return "LN";
    case "sv": return "SV";
    case "hybrid": return "Hyb";
    case "dump": return "Dump";
    default: return key.toUpperCase();
  }
}

export function styleFullLabel(key: string): string {
  switch (normStyleKey(key)) {
    case "js": return "Jumpstream";
    case "hs": return "Handstream";
    case "cj": return "Chordjack";
    case "speedjack": return "JackSpeed";
    case "stamina": return "Stamina";
    case "stream": return "Stream";
    case "speed": return "Speed";
    case "tech": return "Technical";
    case "ln": return "LN";
    case "sv": return "SV";
    case "hybrid": return "Hybrid";
    case "dump": return "Dump";
    default: return key.toUpperCase();
  }
}
