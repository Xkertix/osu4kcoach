export type MainTab = "warmup" | "discover" | "push" | "lucky" | "queue";
export type MoodMode = "chill" | "normal" | "tryhard";
export type PushSubTab = "pp_farm" | "push" | "rate_adjust";
export type MusicVibe = "all" | "electronic" | "anime" | "rock" | "instrumental";
export type JackType = "all" | "chordjack" | "speedjack";

export interface PublicAppConfig {
  username: string;
  client_id: string;
  has_client_secret: boolean;
  user_id?: number | null;
  avatar_url?: string | null;
  country_code?: string | null;
  pp?: number | null;
  global_rank?: number | null;
  lazer_path?: string | null;
  resolved_lazer_path?: string | null;
  auto_scan_lazer?: boolean;
}

export interface SkillBars {
  tech: number;
  stamina: number;
  speed: number;
  jack: number;
}

export interface PlayerProfile {
  user_id: number;
  username: string;
  avatar_url: string;
  country_code: string;
  pp: number;
  global_rank: number | null;
  comfort_sr: number;
  comfort_pp: number;
  comfort_bpm: number;
  top_peak_sr: number;
  recent_valid_count: number;
  recent_median_sr: number;
  top_mid_sr: number;
  skills: SkillBars;
  known_played_beatmap_ids: number[];
  known_played_set_ids: number[];
  updated_at: number;
}

export interface InitialStateResponse {
  configured: boolean;
  has_api_keys: boolean;
  config: PublicAppConfig | null;
  profile: PlayerProfile | null;
  dismissed_count: number;
  beatmaps_count: number;
}

export interface ScanProgress {
  is_running: boolean;
  phase: string;
  message: string;
  current_shard: number;
  total_shards: number;
  scanned_files: number;
  indexed_4k: number;
  downloaded_sets: number;
  last_error: string | null;
  is_rate_limited: boolean;
}

export interface LazerScanSummary {
  lazer_path: string;
  scanned_files: number;
  osu_files_seen: number;
  indexed_4k: number;
  skipped_cached: number;
}

export interface SkillProfileRecord {
  skill_name: string;
  comfort_level: number;
  comfort_bpm: number;
  median_acc_305: number;
  misses_per_1k: number;
  sample_count: number;
  is_estimated: boolean;
  updated_at: number;
}

export interface BeatmapRecord {
  beatmap_id: number;
  beatmapset_id: number;
  key_count: number;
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
  p50_nps: number;
  p90_nps: number;
  max_nps: number;
  active_drain_sec: number;
  active_drain_ratio: number;
  max_cont_sec: number;
  half_split_ratio: number;
  is_stamina_trap: boolean;
  dominant_style: string;
  style_tags_json: string;
  is_vibro_base: boolean;
  in_lazer_library: boolean;
  sha256_hash: string;
  md5_hash: string;
  osu_file_path: string;
  indexed_at: number;
}

export interface BeatmapRateMetricsRecord {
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

export interface BeatmapCacheMeta {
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
}

export interface BeatmapWithMetrics {
  beatmap: BeatmapRecord;
  metrics: BeatmapRateMetricsRecord;
  meta: BeatmapCacheMeta | null;
  peer_count?: number;
  dan_label?: string | null;
}

export interface PeerSyncSummary {
  peers_fetched: number;
  entries_saved: number;
  osu_files_fetched: number;
  skipped_ttl: boolean;
}

export interface PpFarmSrWindows {
  top1_pp: number;
  target_pp_min: number;
  target_pp_max: number;
  median_acc_320: number;
  eff_sr_min: number;
  eff_sr_max: number;
  nomod_sr_min: number;
  nomod_sr_max: number;
  dt_sr_min: number;
  dt_sr_max: number;
  ht_sr_min: number;
  ht_sr_max: number;
}

export interface PpFarmItem {
  beatmap_id: number;
  beatmapset_id: number;
  ranked_status: string;
  dominant_style: string;
  rate_pct: number;
  rosu_sr: number;
  expected_acc: number;
  potential_pp: number;
  delta_pp: number;
  risk_mult: number;
  rank_score: number;
  drain_sec: number;
  effective_bpm: number;
  ln_ratio: number;
  is_stamina_trap: boolean;
  in_lazer_library: boolean;
  is_new_unplayed: boolean;
  peer_count?: number;
  replay_fit_mult?: number;
  smoothness_mult?: number;
  personal_badge?: string | null;
  meta: BeatmapCacheMeta | null;
}

export interface PpFarmResult {
  items: PpFarmItem[];
  windows: PpFarmSrWindows;
  needs_scan: boolean;
  empty_reason?: string | null;
}

export interface PushItem {
  beatmap_id: number;
  beatmapset_id: number;
  ranked_status: string;
  dominant_style: string;
  rate_pct: number;
  is_ranked_pp: boolean;
  push_direction: string;
  rosu_sr: number;
  expected_acc: number;
  ln_ratio?: number;
  is_new_unplayed?: boolean;
  dan_label?: string | null;
  potential_pp: number;
  drain_sec: number;
  effective_bpm: number;
  stamina_warning: boolean;
  is_stamina_trap: boolean;
  in_lazer_library: boolean;
  peer_count?: number;
  meta: BeatmapCacheMeta | null;
}

export interface PushResult {
  target_style: string;
  items: PushItem[];
  needs_scan: boolean;
}

export interface WarmupStageItem {
  stage: number;
  gate_acc: number;
  beatmap_id: number;
  beatmapset_id: number;
  dominant_style: string;
  rate_pct: number;
  rosu_sr: number;
  target_comfort: number;
  effective_drain_sec: number;
  effective_bpm: number;
  last_played_at: number | null;
  best_acc_305: number | null;
  peer_count?: number;
  meta: BeatmapCacheMeta | null;
}

export interface WarmupPlan {
  target_style: string;
  stages: WarmupStageItem[];
  library_too_small: boolean;
  started_at?: number;
  expires_at?: number;
}

export interface WarmupSessionResponse {
  plan: WarmupPlan;
  progress: DailyWarmupState;
}

export interface LuckyStats {
  cleared_count: number;
  failed_count: number;
  current_streak: number;
  best_streak: number;
}

export interface LuckyEvalOutcome {
  processed_count: number;
  disqualified_mods: string[];
  status_changed: boolean;
}

export interface LuckyRunRecord {
  run_id: number;
  beatmap_id: number;
  source_mode: string;
  target_acc: number;
  attempts_used: number;
  max_attempts: number;
  status: string;
  best_acc_305: number;
  seen_score_ids_json: string;
  started_at: number;
  finished_at: number | null;
}

export interface LuckyStatePayload {
  active_run: LuckyRunRecord | null;
  beatmap: BeatmapRecord | null;
  metrics: BeatmapRateMetricsRecord | null;
  meta: BeatmapCacheMeta | null;
  stats: LuckyStats;
  last_eval: LuckyEvalOutcome | null;
  peer_count?: number;
  dan_label?: string | null;
  display_style?: string | null;
}

export interface MapCardData {
  beatmap_id: number;
  beatmapset_id: number;
  title: string;
  artist: string;
  version: string;
  creator: string;
  status: string;
  star_rating: number;
  effective_sr: number;
  bpm: number;
  total_length: number;
  hit_length: number;
  avg_nps: number;
  peak_nps: number;
  ln_percent: number;
  chordjack_score: number;
  speedjack_score: number;
  style_label: string;
  density_profile: number[];
  genre_name: string;
  language_name: string;
  tags: string;
  favourite_count: number;
  play_count: number;
  cover_url: string;
  preview_url: string;
  is_new: boolean;
  in_queue: boolean;
  music_vote: number;
  recommended_rate: number | null;
  recommendation_tag: string | null;
  warmup_stage: number | null;
  warmup_done: boolean;
  taste_match_score: number;
  peer_count?: number;
}

export type CardSlot =
  | { kind: "card"; card: MapCardData }
  | { kind: "loading"; slotId: string }
  | { kind: "empty"; slotId: string };

export interface DailyWarmupState {
  date: string;
  started_at?: number;
  expires_at?: number;
  stage1_done: boolean;
  stage2_done: boolean;
  stage3_done: boolean;
  stage1_bmid: number | null;
  stage2_bmid: number | null;
  stage3_bmid: number | null;
  completed_map_ids: number[];
  card_achieved_acc?: Record<string, number>;
  target_style?: string;
}

export interface WarmupPayload {
  cards: MapCardData[];
  progress: DailyWarmupState;
}

export interface FilterParams {
  tab: "discover" | "pp_farm" | "push" | "rate_adjust";
  style: string;
  jack_type: JackType;
  mood: MoodMode;
  status: string;
  bpm_min: number;
  bpm_max: number;
  length_min: number;
  length_max: number;
  min_ln_percent: number;
  max_ln_percent: number;
  min_chordjack: number;
  max_chordjack: number;
  music_vibe: MusicVibe;
  only_popular: boolean;
  batch_size: number;
  page_offset: number;
  exclude_set_ids?: number[];
  deep_search?: boolean;
}

export interface ToastItem {
  id: number;
  message: string;
  tone: "info" | "success" | "error";
}
