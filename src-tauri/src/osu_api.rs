use crate::db::Database;
use reqwest::{Client, StatusCode};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const USER_AGENT: &str = "OsuManiaCoach/0.1.1";
const DOWNLOAD_USER_AGENT: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
pub const MAX_OSZ_DOWNLOAD_BYTES: usize = 200 * 1024 * 1024;
pub const MAX_OSU_DOWNLOAD_BYTES: usize = 10 * 1024 * 1024;
pub const OAUTH_WORKER_URL: &str = "https://osu4kcoach-auth.xkertix.workers.dev";
pub const PUBLIC_OSU_CLIENT_ID: &str = "79736";
const API_MAX_TOKENS: f64 = 15.0;
const API_REFILL_PER_SEC: f64 = 1.0; // <= 60 req/min
const MIRROR_MAX_TOKENS: f64 = 24.0;
const MIRROR_REFILL_PER_SEC: f64 = 2.0; // <= 120 downloads/min
const OSU_FILE_MAX_TOKENS: f64 = 10.0;
const OSU_FILE_REFILL_PER_SEC: f64 = 1.5; // <= 90 raw .osu req/min

#[derive(Debug)]
struct TokenBucket {
    tokens: f64,
    capacity: f64,
    refill_per_sec: f64,
    last_refill: Instant,
}

impl TokenBucket {
    fn new(capacity: f64, refill_per_sec: f64) -> Self {
        Self {
            tokens: capacity,
            capacity,
            refill_per_sec,
            last_refill: Instant::now(),
        }
    }

    fn take_wait_duration(&mut self) -> Option<Duration> {
        let now = Instant::now();
        let elapsed = now.duration_since(self.last_refill).as_secs_f64();
        self.tokens = (self.tokens + elapsed * self.refill_per_sec).min(self.capacity);
        self.last_refill = now;
        if self.tokens >= 1.0 {
            self.tokens -= 1.0;
            None
        } else {
            let needed = 1.0 - self.tokens;
            let wait_secs = needed / self.refill_per_sec;
            self.tokens = 0.0;
            Some(Duration::from_secs_f64(wait_secs.max(0.05)))
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct OsuUser {
    pub id: i64,
    pub username: String,
    pub avatar_url: String,
    pub country_code: String,
    pub pp: f64,
    pub global_rank: Option<i64>,
    #[serde(default)]
    pub global_rank_4k: Option<i64>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiBeatmap {
    pub id: i64,
    pub beatmapset_id: i64,
    pub difficulty_rating: f64,
    pub bpm: f64,
    pub cs: f64,
    pub total_length: i64,
    pub hit_length: i64,
    pub mode: String,
    pub mode_int: i64,
    pub status: String,
    pub version: String,
    pub checksum: String,
    #[serde(default)]
    pub count_circles: i64,
    #[serde(default)]
    pub count_sliders: i64,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiBeatmapset {
    pub id: i64,
    pub title: String,
    pub artist: String,
    pub creator: String,
    pub status: String,
    pub genre_id: i64,
    pub genre_name: String,
    pub language_id: i64,
    pub language_name: String,
    pub tags: String,
    pub favourite_count: i64,
    pub play_count: i64,
    pub beatmaps: Vec<ApiBeatmap>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ApiScore {
    pub score_id: i64,
    pub beatmap_id: i64,
    pub beatmapset_id: i64,
    pub accuracy: f64,
    pub pp: Option<f64>,
    pub rank: String,
    pub passed: bool,
    pub is_lazer: bool,
    pub created_at: String,
    pub played_at: i64,
    pub mods: Vec<String>,
    pub mods_json: String,
    pub rate_pct: i32,
    pub n320: i64,
    pub n300: i64,
    pub n200: i64,
    pub n100: i64,
    pub n50: i64,
    pub n_miss: i64,
    pub star_rating: f64,
    pub bpm: f64,
    pub cs: f64,
    pub beatmap: Option<ApiBeatmap>,
    pub beatmapset: Option<ApiBeatmapset>,
}

pub struct OsuClient {
    http: Client,
    download_http: Client,
    db: Arc<Database>,
    search_cursors: Mutex<HashMap<String, Option<String>>>,
    api_bucket: Mutex<TokenBucket>,
    mirror_bucket: Mutex<TokenBucket>,
    osu_file_bucket: Mutex<TokenBucket>,
    mirror_cooldowns: Mutex<HashMap<&'static str, Instant>>,
}

impl OsuClient {
    pub fn new(db: Arc<Database>) -> Self {
        let http = Client::builder()
            .user_agent(USER_AGENT)
            .timeout(Duration::from_secs(15))
            .build()
            .expect("Failed to build reqwest client");
        let download_http = Client::builder()
            .user_agent(DOWNLOAD_USER_AGENT)
            .connect_timeout(Duration::from_secs(4))
            .timeout(Duration::from_secs(45))
            .build()
            .expect("Failed to build reqwest download client");
        Self {
            http,
            download_http,
            db,
            search_cursors: Mutex::new(HashMap::new()),
            api_bucket: Mutex::new(TokenBucket::new(API_MAX_TOKENS, API_REFILL_PER_SEC)),
            mirror_bucket: Mutex::new(TokenBucket::new(MIRROR_MAX_TOKENS, MIRROR_REFILL_PER_SEC)),
            osu_file_bucket: Mutex::new(TokenBucket::new(OSU_FILE_MAX_TOKENS, OSU_FILE_REFILL_PER_SEC)),
            mirror_cooldowns: Mutex::new(HashMap::new()),
        }
    }

    async fn wait_api_token(&self) {
        let wait = {
            let mut guard = self.api_bucket.lock().unwrap();
            guard.take_wait_duration()
        };
        if let Some(d) = wait {
            tokio::time::sleep(d).await;
        }
    }

    async fn wait_mirror_token(&self) {
        let wait = {
            let mut guard = self.mirror_bucket.lock().unwrap();
            guard.take_wait_duration()
        };
        if let Some(d) = wait {
            tokio::time::sleep(d).await;
        }
    }

    async fn wait_osu_file_token(&self) {
        let wait = {
            let mut guard = self.osu_file_bucket.lock().unwrap();
            guard.take_wait_duration()
        };
        if let Some(d) = wait {
            tokio::time::sleep(d).await;
        }
    }

    pub async fn exchange_worker_oauth_code(&self, code: &str) -> Result<(String, Option<String>, i64), String> {
        let url = format!("{OAUTH_WORKER_URL}/token");
        let resp = self
            .http
            .post(&url)
            .json(&serde_json::json!({ "code": code }))
            .send()
            .await
            .map_err(|e| format!("B\u{0142}\u{0105}d po\u{0142}\u{0105}czenia z serwerem logowania: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("Nie uda\u{0142}o si\u{0119} wymieni\u{0107} kodu logowania (HTTP {}).", resp.status()));
        }
        let json: Value = resp.json().await.map_err(|e| format!("B\u{0142}\u{0119}dna odpowied\u{017a} OAuth: {e}"))?;
        let access_token = json
            .get("access_token")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "Brak access_token z serwera logowania.".to_string())?
            .to_string();
        let refresh_token = json
            .get("refresh_token")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
        let expires_in = json.get("expires_in").and_then(|v| v.as_i64()).unwrap_or(86400);
        Ok((access_token, refresh_token, expires_in))
    }

    pub async fn refresh_worker_token(&self, refresh_token: &str) -> Result<(String, Option<String>, i64), String> {
        let url = format!("{OAUTH_WORKER_URL}/refresh");
        let resp = self
            .http
            .post(&url)
            .json(&serde_json::json!({ "refresh_token": refresh_token }))
            .send()
            .await
            .map_err(|e| format!("B\u{0142}\u{0105}d od\u{015b}wie\u{017c}ania sesji osu!: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("Sesja osu! wygas\u{0142}a (HTTP {}).", resp.status()));
        }
        let json: Value = resp.json().await.map_err(|e| format!("B\u{0142}\u{0119}dna odpowied\u{017a} od\u{015b}wie\u{017c}ania: {e}"))?;
        let access_token = json
            .get("access_token")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "Brak access_token przy od\u{015b}wie\u{017c}aniu.".to_string())?
            .to_string();
        let new_rt = json
            .get("refresh_token")
            .and_then(|v| v.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
        let expires_in = json.get("expires_in").and_then(|v| v.as_i64()).unwrap_or(86400);
        Ok((access_token, new_rt, expires_in))
    }

    pub async fn fetch_me_mania_identity(&self, bearer_token: &str) -> Result<(i64, String), String> {
        let resp = self
            .http
            .get("https://osu.ppy.sh/api/v2/me/mania")
            .bearer_auth(bearer_token)
            .send()
            .await
            .map_err(|e| format!("Nie uda\u{0142}o si\u{0119} odczyta\u{0107} profilu osu!: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("B\u{0142}\u{0105}d pobierania profilu /me (HTTP {}).", resp.status()));
        }
        let v: Value = resp.json().await.map_err(|e| format!("B\u{0142}\u{0119}dny JSON profilu: {e}"))?;
        let uid = v.get("id").and_then(|x| x.as_i64()).ok_or_else(|| "Brak ID gracza w profilu.".to_string())?;
        let uname = v.get("username").and_then(|x| x.as_str()).ok_or_else(|| "Brak nicku w profilu.".to_string())?.to_string();
        Ok((uid, uname))
    }
    async fn get_token(&self) -> Result<String, String> {
        if let Ok(Some(tok)) = self.db.get_valid_token() {
            return Ok(tok);
        }
        if let Ok(Some((_, _, Some(rt), mode))) = self.db.get_token_record() {
            if mode == "worker_oauth" && !rt.trim().is_empty() {
                match self.refresh_worker_token(rt.trim()).await {
                    Ok((new_at, new_rt, exp)) => {
                        let _ = self.db.save_worker_token(&new_at, new_rt.as_deref().or(Some(rt.trim())), exp);
                        return Ok(new_at);
                    }
                    Err(e) => {
                        let has_manual = self
                            .db
                            .get_config()
                            .ok()
                            .flatten()
                            .is_some_and(|c| !c.client_id.trim().is_empty() && !c.client_secret.trim().is_empty());
                        if !has_manual {
                            return Err(format!("{e} Kliknij ponownie 'Po\u{0142}\u{0105}cz z osu!' w Ustawieniach."));
                        }
                    }
                }
            }
        }
        let cfg = self
            .db
            .get_config()
            .map_err(|e| format!("Błąd odczytu konfiguracji SQLite: {e}"))?
            .ok_or_else(|| "Brak konfiguracji konta osu! (Client ID / Secret).".to_string())?;

        let cid_num = cfg.client_id.trim().parse::<u64>().ok();
        let body = if let Some(num) = cid_num {
            serde_json::json!({
                "client_id": num,
                "client_secret": cfg.client_secret.trim(),
                "grant_type": "client_credentials",
                "scope": "public"
            })
        } else {
            serde_json::json!({
                "client_id": cfg.client_id.trim(),
                "client_secret": cfg.client_secret.trim(),
                "grant_type": "client_credentials",
                "scope": "public"
            })
        };

        let resp = self
            .http
            .post("https://osu.ppy.sh/oauth/token")
            .json(&body)
            .send()
            .await
            .map_err(|e| format!("Nie udało się połączyć z osu! OAuth: {e}"))?;

        if resp.status() == StatusCode::UNAUTHORIZED || resp.status() == StatusCode::BAD_REQUEST {
            return Err("Nieprawidłowy Client ID lub Client Secret. Sprawdź dane z ustawień OAuth na stronie osu!.".to_string());
        }
        if !resp.status().is_success() {
            return Err(format!("Błąd autoryzacji osu! API (HTTP {}).", resp.status()));
        }

        let json: Value = resp
            .json()
            .await
            .map_err(|e| format!("Nieprawidłowa odpowiedź tokena osu!: {e}"))?;
        let token = json
            .get("access_token")
            .and_then(|v| v.as_str())
            .ok_or_else(|| "Brak access_token w odpowiedzi osu!.".to_string())?
            .to_string();
        let expires_in = json
            .get("expires_in")
            .and_then(|v| v.as_i64())
            .unwrap_or(86400);

        let _ = self.db.save_token(&token, expires_in);
        Ok(token)
    }

    async fn authed_get_json(&self, url: &str) -> Result<Value, String> {
        self.authed_get_json_internal(url, false).await
    }

    async fn authed_get_json_internal(&self, url: &str, allow_long_backoff: bool) -> Result<Value, String> {
        const BACKOFF_SECS: [u64; 4] = [2, 4, 8, 60];
        let mut token = self.get_token().await?;
        let mut refreshed_auth = false;
        let max_attempts = if allow_long_backoff { 5 } else { 3 };

        for attempt in 0..max_attempts {
            self.wait_api_token().await;
            let resp = self
                .http
                .get(url)
                .bearer_auth(&token)
                .header("Accept", "application/json")
                .send()
                .await
                .map_err(|e| format!("Błąd sieci podczas łączenia z osu! API: {e}"))?;

            if resp.status() == StatusCode::UNAUTHORIZED && !refreshed_auth {
                refreshed_auth = true;
                let _ = self.db.clear_token();
                token = self.get_token().await?;
                continue;
            }
            if resp.status() == StatusCode::NOT_FOUND {
                return Err("NOT_FOUND".to_string());
            }
            if resp.status() == StatusCode::TOO_MANY_REQUESTS
                || resp.status() == StatusCode::SERVICE_UNAVAILABLE
            {
                let status_code = resp.status().as_u16();
                let retry_after = resp
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.trim().parse::<u64>().ok());
                let fallback_wait = BACKOFF_SECS[attempt.min(BACKOFF_SECS.len() - 1)];
                let wait_secs = retry_after.unwrap_or(fallback_wait).clamp(1, 60);
                if attempt + 1 < max_attempts && (allow_long_backoff || wait_secs <= 10) {
                    tokio::time::sleep(Duration::from_secs(wait_secs)).await;
                    continue;
                }
                return Err(format!(
                    "Limit zapytań osu! API ({status_code}) — odczekaj {wait_secs}s przed ponowną próbą."
                ));
            }
            if !resp.status().is_success() {
                return Err(format!("Błąd osu! API (HTTP {}).", resp.status()));
            }
            return resp
                .json::<Value>()
                .await
                .map_err(|e| format!("Błąd parsowania JSON z osu! API: {e}"));
        }
        Err("Nie udało się uwierzytelnić w osu! API.".to_string())
    }

    pub async fn fetch_beatmap_by_id(&self, beatmap_id: i64) -> Result<ApiBeatmap, String> {
        let url = format!("https://osu.ppy.sh/api/v2/beatmaps/{beatmap_id}");
        let v = self.authed_get_json(&url).await?;
        let set_id = v.get("beatmapset_id").and_then(|x| x.as_i64()).unwrap_or(0);
        parse_beatmap(&v, set_id).ok_or_else(|| "Nieprawidłowa odpowiedź /beatmaps".to_string())
    }

    /// Official osu! API v2 `/beatmapsets/search` with `m=3`, `q=keys=4 stars>=... stars<...`, `cursor_string`.
    pub async fn search_beatmapsets_v2(
        &self,
        status: &str,
        stars_min: f64,
        stars_max: f64,
        sort: &str,
        cursor_string: Option<&str>,
    ) -> Result<(Vec<ApiBeatmapset>, Option<String>), String> {
        let query = format!("keys=4 stars>={stars_min:.2} stars<{stars_max:.2}");
        let mut url = format!(
            "https://osu.ppy.sh/api/v2/beatmapsets/search?m=3&s={status}&q={}&sort={sort}",
            url_encode(&query)
        );
        if let Some(cur) = cursor_string {
            if !cur.trim().is_empty() {
                url.push_str(&format!("&cursor_string={}", url_encode(cur.trim())));
            }
        }
        let v = self.authed_get_json_internal(&url, true).await?;
        let next_cursor = v
            .get("cursor_string")
            .and_then(|x| x.as_str())
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string());
        let mut sets = Vec::new();
        if let Some(arr) = v.get("beatmapsets").and_then(|x| x.as_array()) {
            for item in arr {
                if let Some(bs) = parse_beatmapset(item) {
                    sets.push(bs);
                }
            }
        }
        Ok((sets, next_cursor))
    }

    pub async fn search_recent_beatmapsets_with_dates(
        &self,
        status: &str,
        stars_min: f64,
        stars_max: f64,
    ) -> Result<Vec<(ApiBeatmapset, i64)>, String> {
        let query = format!("keys=4 stars>={stars_min:.2} stars<{stars_max:.2}");
        let url = format!(
            "https://osu.ppy.sh/api/v2/beatmapsets/search?m=3&s={status}&q={}&sort=ranked_desc",
            url_encode(&query)
        );
        let v = self.authed_get_json_internal(&url, true).await?;
        let mut out = Vec::new();
        if let Some(arr) = v.get("beatmapsets").and_then(|x| x.as_array()) {
            for item in arr {
                if let Some(bs) = parse_beatmapset(item) {
                    let ts = item
                        .get("ranked_date")
                        .or_else(|| item.get("approved_date"))
                        .or_else(|| item.get("submitted_date"))
                        .and_then(|x| x.as_str())
                        .map(parse_iso8601_utc)
                        .unwrap_or(0);
                    out.push((bs, ts));
                }
            }
        }
        Ok(out)
    }

    /// Downloads an `.osz` archive (no video) through the mirror cascade:
    /// `catboy.best/d/{id}n` -> `osu.direct/api/d/{id}?noVideo=1` -> `api.nerinyan.moe/d/{id}?nv=1` -> `dl.sayobot.cn/beatmaps/download/novideo/{id}`.
    /// Enforces `<= 120 downloads/min`, 45s timeout (4s connect, 6s chunk stall), 200 MB size cap, error MIME rejection, and ZIP header/footer validation.
    pub async fn download_osz_cascade(&self, beatmapset_id: i64) -> Result<Vec<u8>, String> {
        let now_utc = chrono::Utc::now().timestamp();
        if self
            .db
            .is_download_backed_off(beatmapset_id, now_utc)
            .unwrap_or(false)
        {
            return Err(format!(
                "Beatmapset {beatmapset_id} czeka w backoffie po poprzednim błędzie pobierania."
            ));
        }

        let candidates: [(&'static str, String); 4] = [
            ("catboy.best", format!("https://catboy.best/d/{beatmapset_id}n")),
            ("osu.direct", format!("https://osu.direct/api/d/{beatmapset_id}?noVideo=1")),
            ("api.nerinyan.moe", format!("https://api.nerinyan.moe/d/{beatmapset_id}?nv=1")),
            ("dl.sayobot.cn", format!("https://dl.sayobot.cn/beatmaps/download/novideo/{beatmapset_id}")),
        ];

        // Healthy mirrors first; cooled-down mirrors kept last sorted by soonest expiry.
        let now_inst = Instant::now();
        let (mut ordered, mut cooling): (Vec<(&'static str, &String)>, Vec<(Instant, &'static str, &String)>) =
            (Vec::with_capacity(4), Vec::new());
        {
            let mut guard = self.mirror_cooldowns.lock().unwrap();
            guard.retain(|_, until| *until > now_inst);
            for (host, url) in &candidates {
                if let Some(until) = guard.get(*host).copied() {
                    cooling.push((until, *host, url));
                } else {
                    ordered.push((*host, url));
                }
            }
        }
        cooling.sort_by_key(|(until, _, _)| *until);
        for (_, host, url) in cooling {
            ordered.push((host, url));
        }

        let mut last_err = String::new();
        for (host, url) in ordered {
            self.wait_mirror_token().await;
            let resp = match self.download_http.get(url).send().await {
                Ok(r) => r,
                Err(e) => {
                    self.mirror_cooldowns
                        .lock()
                        .unwrap()
                        .insert(host, Instant::now() + Duration::from_secs(45));
                    last_err = format!("{url}: {e}");
                    continue;
                }
            };
            if resp.status() == StatusCode::TOO_MANY_REQUESTS
                || resp.status() == StatusCode::SERVICE_UNAVAILABLE
            {
                let cooldown_secs = resp
                    .headers()
                    .get(reqwest::header::RETRY_AFTER)
                    .and_then(|v| v.to_str().ok())
                    .and_then(|s| s.trim().parse::<u64>().ok())
                    .unwrap_or(30)
                    .clamp(15, 120);
                self.mirror_cooldowns
                    .lock()
                    .unwrap()
                    .insert(host, Instant::now() + Duration::from_secs(cooldown_secs));
                last_err = format!("{url}: HTTP {}", resp.status());
                continue;
            }
            if !resp.status().is_success() {
                if resp.status().is_server_error() || resp.status() == StatusCode::FORBIDDEN {
                    self.mirror_cooldowns
                        .lock()
                        .unwrap()
                        .insert(host, Instant::now() + Duration::from_secs(45));
                }
                last_err = format!("{url}: HTTP {}", resp.status());
                continue;
            }
            if let Some(ct) = resp
                .headers()
                .get(reqwest::header::CONTENT_TYPE)
                .and_then(|v| v.to_str().ok())
            {
                let ct_low = ct.to_ascii_lowercase();
                if ct_low.starts_with("text/html")
                    || ct_low.starts_with("application/json")
                    || ct_low.starts_with("text/plain")
                {
                    last_err = format!("{url}: nieprawid\u{0142}owy Content-Type ({ct})");
                    continue;
                }
            }
            if let Some(cl) = resp.content_length() {
                if cl as usize > MAX_OSZ_DOWNLOAD_BYTES {
                    last_err = format!("{url}: przekroczono limit 200 MB ({cl} bajt\u{00f3}w)");
                    continue;
                }
            }

            let mut buf: Vec<u8> = Vec::new();
            let mut resp = resp;
            let mut stream_err: Option<String> = None;
            loop {
                match tokio::time::timeout(Duration::from_secs(6), resp.chunk()).await {
                    Ok(Ok(Some(chunk))) => {
                        if buf.len() + chunk.len() > MAX_OSZ_DOWNLOAD_BYTES {
                            stream_err = Some(format!("{url}: archiwum przekracza limit 200 MB"));
                            break;
                        }
                        buf.extend_from_slice(&chunk);
                    }
                    Ok(Ok(None)) => break,
                    Ok(Err(e)) => {
                        self.mirror_cooldowns
                            .lock()
                            .unwrap()
                            .insert(host, Instant::now() + Duration::from_secs(45));
                        stream_err = Some(format!("{url}: b\u{0142}\u{0105}d strumienia ({e})"));
                        break;
                    }
                    Err(_) => {
                        self.mirror_cooldowns
                            .lock()
                            .unwrap()
                            .insert(host, Instant::now() + Duration::from_secs(45));
                        stream_err = Some(format!("{url}: timeout podczas pobierania (.osz)"));
                        break;
                    }
                }
            }
            if let Some(err) = stream_err {
                last_err = err;
                continue;
            }
            let tail_start = buf.len().saturating_sub(65_557);
            if buf.len() < 22
                || !buf.starts_with(b"PK\x03\x04")
                || !buf[tail_start..].windows(4).any(|w| w == b"PK\x05\x06")
            {
                last_err = format!("{url}: odpowied\u{017a} nie jest prawid\u{0142}owym archiwum ZIP (.osz)");
                continue;
            }

            self.mirror_cooldowns.lock().unwrap().remove(host);
            let _ = self.db.clear_failed_download(beatmapset_id);
            return Ok(buf);
        }

        let err_msg = if last_err.is_empty() {
            format!("Wszystkie mirrory zawiod\u{0142}y dla beatmapset {beatmapset_id}")
        } else {
            last_err
        };
        let _ = self.db.record_failed_download(beatmapset_id, &err_msg, now_utc);
        Err(err_msg)
    }

    pub async fn fetch_user(&self, username: &str) -> Result<OsuUser, String> {
        let encoded = url_encode(username.trim());
        let url = format!("https://osu.ppy.sh/api/v2/users/{encoded}/mania?key=username");
        let v = self.authed_get_json(&url).await.map_err(|e| {
            if e == "NOT_FOUND" {
                format!("Nie znaleziono gracza \"{}\" w osu!.", username.trim())
            } else {
                e
            }
        })?;
        let id = v.get("id").and_then(|x| x.as_i64()).ok_or("Brak ID użytkownika.")?;
        let uname = v
            .get("username")
            .and_then(|x| x.as_str())
            .unwrap_or(username)
            .to_string();
        let avatar_url = v
            .get("avatar_url")
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let country_code = v
            .get("country_code")
            .and_then(|x| x.as_str())
            .unwrap_or("PL")
            .to_string();
        let pp = v
            .pointer("/statistics/pp")
            .and_then(|x| x.as_f64())
            .unwrap_or(0.0);
        let global_rank = v.pointer("/statistics/global_rank").and_then(|x| x.as_i64());
        let global_rank_4k = v
            .pointer("/statistics/variants")
            .and_then(|x| x.as_array())
            .and_then(|arr| {
                arr.iter().find(|var| {
                    var.get("variant")
                        .and_then(|s| s.as_str())
                        .is_some_and(|s| s.eq_ignore_ascii_case("4k"))
                })
            })
            .and_then(|var| var.get("global_rank").and_then(|r| r.as_i64()))
            .or(global_rank);

        Ok(OsuUser {
            id,
            username: uname,
            avatar_url,
            country_code,
            pp,
            global_rank,
            global_rank_4k,
        })
    }

    pub async fn fetch_mania_4k_ranking_page(&self, page: u32) -> Result<Vec<i64>, String> {
        let clamped_page = page.clamp(1, 200);
        let url = format!(
            "https://osu.ppy.sh/api/v2/rankings/mania/performance?variant=4k&page={clamped_page}"
        );
        let v = self.authed_get_json(&url).await?;
        let mut user_ids = Vec::new();
        if let Some(arr) = v.get("ranking").and_then(|x| x.as_array()) {
            for item in arr {
                if let Some(uid) = item.pointer("/user/id").and_then(|x| x.as_i64()) {
                    if uid > 0 {
                        user_ids.push(uid);
                    }
                }
            }
        }
        Ok(user_ids)
    }

    pub async fn fetch_user_best_scores(&self, user_id: i64, limit: usize) -> Result<Vec<ApiScore>, String> {
        let url = format!(
            "https://osu.ppy.sh/api/v2/users/{user_id}/scores/best?mode=mania&limit={limit}&offset=0"
        );
        let v = self.authed_get_json(&url).await?;
        let mut scores = parse_scores_array(&v);
        if limit > 50 && scores.len() == 50 {
            let rem = limit - 50;
            let url2 = format!(
                "https://osu.ppy.sh/api/v2/users/{user_id}/scores/best?mode=mania&limit={rem}&offset=50"
            );
            if let Ok(v2) = self.authed_get_json(&url2).await {
                let mut seen: std::collections::HashSet<i64> =
                    scores.iter().map(|s| s.score_id).filter(|&id| id != 0).collect();
                for s in parse_scores_array(&v2) {
                    if s.score_id == 0 || seen.insert(s.score_id) {
                        scores.push(s);
                    }
                }
            }
        }
        Ok(scores)
    }

    pub async fn fetch_user_recent_scores(&self, user_id: i64, limit: usize) -> Result<Vec<ApiScore>, String> {
        let url = format!(
            "https://osu.ppy.sh/api/v2/users/{user_id}/scores/recent?mode=mania&include_fails=1&limit={limit}"
        );
        let v = self.authed_get_json(&url).await?;
        Ok(parse_scores_array(&v))
    }

    pub async fn fetch_user_best_offset(
        &self,
        user_id: i64,
        limit: usize,
        offset: usize,
    ) -> Result<Vec<ApiScore>, String> {
        let url = format!(
            "https://osu.ppy.sh/api/v2/users/{user_id}/scores/best?mode=mania&limit={limit}&offset={offset}"
        );
        let v = self.authed_get_json(&url).await?;
        Ok(parse_scores_array(&v))
    }

    pub async fn fetch_user_recent_passes(
        &self,
        user_id: i64,
        limit: usize,
    ) -> Result<Vec<ApiScore>, String> {
        let url = format!(
            "https://osu.ppy.sh/api/v2/users/{user_id}/scores/recent?mode=mania&include_fails=0&limit={limit}"
        );
        let v = self.authed_get_json(&url).await?;
        Ok(parse_scores_array(&v))
    }

    pub async fn fetch_beatmap_statuses(
        &self,
        beatmap_ids: &[i64],
    ) -> Result<Vec<(i64, i64, String)>, String> {
        let mut out = Vec::new();
        let ids: Vec<i64> = beatmap_ids.iter().copied().filter(|&id| id > 0).collect();
        for chunk in ids.chunks(50) {
            let query = chunk.iter().map(|id| format!("ids[]={id}")).collect::<Vec<_>>().join("&");
            let url = format!("https://osu.ppy.sh/api/v2/beatmaps?{query}");
            if let Ok(v) = self.authed_get_json(&url).await {
                if let Some(arr) = v.get("beatmaps").and_then(|x| x.as_array()) {
                    for bm in arr {
                        let bmid = bm.get("id").and_then(|x| x.as_i64()).unwrap_or(0);
                        let set_id = bm.get("beatmapset_id").and_then(|x| x.as_i64()).unwrap_or(0);
                        let status = bm.get("status").and_then(|x| x.as_str()).unwrap_or("").trim().to_ascii_lowercase();
                        if bmid > 0 && !status.is_empty() {
                            out.push((bmid, set_id, status));
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    /// Fetches real beatmap statuses for a single batch (up to 50 IDs) using long 429 backoff.
    /// Returns a map `beatmap_id -> status` for maps found in the API response.
    /// Returns `Err` if the HTTP request fails so callers never confuse network errors with deleted maps.
    pub async fn fetch_beatmap_statuses_batch_with_backoff(
        &self,
        beatmap_ids: &[i64],
    ) -> Result<HashMap<i64, String>, String> {
        let mut out = HashMap::new();
        let ids: Vec<i64> = beatmap_ids.iter().copied().filter(|&id| id > 0).take(50).collect();
        if ids.is_empty() {
            return Ok(out);
        }
        let query = ids
            .iter()
            .map(|id| format!("ids[]={id}"))
            .collect::<Vec<_>>()
            .join("&");
        let url = format!("https://osu.ppy.sh/api/v2/beatmaps?{query}");
        let v = self.authed_get_json_internal(&url, true).await?;
        if let Some(arr) = v.get("beatmaps").and_then(|x| x.as_array()) {
            for bm in arr {
                let bmid = bm.get("id").and_then(|x| x.as_i64()).unwrap_or(0);
                let status = bm
                    .get("status")
                    .and_then(|x| x.as_str())
                    .unwrap_or("")
                    .trim()
                    .to_ascii_lowercase();
                if bmid > 0 && !status.is_empty() {
                    out.insert(bmid, status);
                }
            }
        }
        Ok(out)
    }

    pub async fn fetch_user_taste_beatmapsets(&self, user_id: i64) -> Vec<ApiBeatmapset> {
        let mut sets = Vec::new();
        let fav_url = format!(
            "https://osu.ppy.sh/api/v2/users/{user_id}/beatmapsets/favourite?limit=50"
        );
        if let Ok(v) = self.authed_get_json(&fav_url).await {
            if let Some(arr) = v.as_array() {
                for item in arr {
                    if let Some(bs) = parse_beatmapset(item) {
                        sets.push(bs);
                    }
                }
            }
        }
        let mp_url = format!(
            "https://osu.ppy.sh/api/v2/users/{user_id}/beatmapsets/most_played?limit=50"
        );
        if let Ok(v) = self.authed_get_json(&mp_url).await {
            if let Some(arr) = v.as_array() {
                for item in arr {
                    if let Some(bs_val) = item.get("beatmapset") {
                        if let Some(mut bs) = parse_beatmapset(bs_val) {
                            if let Some(bm_val) = item.get("beatmap") {
                                if let Some(bm) = parse_beatmap(bm_val, bs.id) {
                                    bs.beatmaps.push(bm);
                                }
                            }
                            sets.push(bs);
                        }
                    }
                }
            }
        }
        sets
    }

    pub async fn has_user_score_on_beatmap(&self, user_id: i64, beatmap_id: i64) -> Result<bool, String> {
        let url = format!(
            "https://osu.ppy.sh/api/v2/beatmaps/{beatmap_id}/scores/users/{user_id}?mode=mania"
        );
        match self.authed_get_json(&url).await {
            Ok(v) => Ok(v.get("score").is_some()),
            Err(e) if e == "NOT_FOUND" => Ok(false),
            Err(e) => Err(e),
        }
    }

    pub async fn search_candidates(
        &self,
        status: &str,
        query: &str,
        sort: &str,
        page: usize,
    ) -> Result<Vec<ApiBeatmapset>, String> {
        // Prefer official osu! API v2 beatmapsets/search first, then catboy.best, then nerinyan.moe
        let mut results = Vec::new();
        let mut last_err = String::new();

        // 1. Official osu! API v2 beatmapsets/search
        let osu_status = match status {
            "ranked" => "ranked",
            "loved" => "loved",
            "ranked_loved" => {
                if page % 3 == 0 {
                    "loved"
                } else {
                    "ranked"
                }
            }
            "unranked" => "pending",
            "graveyard" => "graveyard",
            _ => "any",
        };
        let osu_sort = match sort {
            "plays" => "plays_desc",
            "favourites" => "favourites_desc",
            "ranked_desc" => "ranked_desc",
            _ => "relevance_desc",
        };
        let mut osu_url = format!(
            "https://osu.ppy.sh/api/v2/beatmapsets/search?m=3&s={osu_status}&sort={osu_sort}"
        );
        if !query.trim().is_empty() {
            osu_url.push_str(&format!("&q={}", url_encode(query.trim())));
        }
        let cursor_key = format!("{osu_status}|{}|{osu_sort}", query.trim().to_lowercase());
        let cached_cursor = {
            let map = self.search_cursors.lock().unwrap();
            map.get(&cursor_key).cloned()
        };
        let should_query_osu = match (&cached_cursor, page) {
            // Already reached end of cursor results for this exact query+sort
            (Some(None), p) if p > 1 => false,
            _ => true,
        };
        if should_query_osu {
            if let Some(Some(cursor)) = cached_cursor {
                if page > 1 {
                    osu_url.push_str(&format!("&cursor_string={}", url_encode(&cursor)));
                }
            }
            match self.authed_get_json(&osu_url).await {
                Ok(v) => {
                    let next_cursor = v
                        .get("cursor_string")
                        .and_then(|x| x.as_str())
                        .filter(|s| !s.is_empty())
                        .map(|s| s.to_string());
                    {
                        let mut map = self.search_cursors.lock().unwrap();
                        map.insert(cursor_key, next_cursor);
                    }
                    if let Some(arr) = v.get("beatmapsets").and_then(|x| x.as_array()) {
                        for item in arr {
                            if let Some(bs) = parse_beatmapset(item) {
                                results.push(bs);
                            }
                        }
                    }
                }
                Err(e) => {
                    last_err = e;
                }
            }
        }

        if !results.is_empty() {
            return Ok(results);
        }

        // 2. Fallback mirror: catboy.best
        let catboy_status = match status {
            "ranked" => "&status=1",
            "loved" => "&status=4",
            "ranked_loved" => {
                if page % 3 == 0 {
                    "&status=4"
                } else {
                    "&status=1"
                }
            }
            "unranked" => "&status=0",
            "graveyard" => "&status=-2",
            _ => "",
        };
        let offset = (page.saturating_sub(1)) * 50;
        let mut catboy_url = format!(
            "https://catboy.best/api/v2/search?mode=3&limit=50&offset={offset}{catboy_status}"
        );
        if !query.trim().is_empty() {
            catboy_url.push_str(&format!("&query={}", url_encode(query.trim())));
        }
        if let Ok(resp) = self.http.get(&catboy_url).send().await {
            if resp.status().is_success() {
                if let Ok(v) = resp.json::<Value>().await {
                    if let Some(arr) = v.as_array() {
                        for item in arr {
                            if let Some(bs) = parse_beatmapset(item) {
                                results.push(bs);
                            }
                        }
                    }
                }
            }
        }

        if !results.is_empty() {
            return Ok(results);
        }

        // 3. Secondary fallback mirror: nerinyan.moe
        let neri_status = match status {
            "ranked" => "ranked",
            "loved" => "loved",
            "ranked_loved" => {
                if page % 3 == 0 {
                    "loved"
                } else {
                    "ranked"
                }
            }
            "unranked" => "pending",
            "graveyard" => "graveyard",
            _ => "all",
        };
        let mut neri_url = format!(
            "https://api.nerinyan.moe/search?m=3&s={neri_status}&p={}&nsfw=1",
            page.saturating_sub(1)
        );
        if !query.trim().is_empty() {
            neri_url.push_str(&format!("&q={}", url_encode(query.trim())));
        }
        if let Ok(resp) = self.http.get(&neri_url).send().await {
            if resp.status().is_success() {
                if let Ok(v) = resp.json::<Value>().await {
                    if let Some(arr) = v.as_array() {
                        for item in arr {
                            if let Some(bs) = parse_beatmapset(item) {
                                results.push(bs);
                            }
                        }
                    }
                }
            }
        }

        if results.is_empty() && !last_err.is_empty() {
            return Err(last_err);
        }
        Ok(results)
    }

    /// Downloads ONLY the raw `.osu` file (~30 KB) from:
    /// 1. `https://osu.ppy.sh/osu/{beatmap_id}` (with User-Agent, rate limit, and `429` / `Retry-After` handling)
    /// 2. `https://osu.direct/api/osu/{beatmap_id}` fallback
    pub async fn fetch_osu_file_bytes(&self, beatmap_id: i64) -> Result<Vec<u8>, String> {
        let urls = [
            format!("https://osu.ppy.sh/osu/{beatmap_id}"),
            format!("https://osu.direct/api/osu/{beatmap_id}"),
        ];
        self.fetch_osu_file_bytes_from_urls(beatmap_id, &urls).await
    }

    pub async fn fetch_osu_file_bytes_from_urls(
        &self,
        beatmap_id: i64,
        urls: &[String],
    ) -> Result<Vec<u8>, String> {
        let mut last_err = String::new();
        for url in urls {
            for attempt in 0..2 {
                self.wait_osu_file_token().await;
                let resp = match self.http.get(url).send().await {
                    Ok(r) => r,
                    Err(e) => {
                        last_err = format!("{url}: {e}");
                        break;
                    }
                };

                if resp.status() == StatusCode::TOO_MANY_REQUESTS
                    || resp.status() == StatusCode::SERVICE_UNAVAILABLE
                {
                    let status_code = resp.status().as_u16();
                    let wait_secs = resp
                        .headers()
                        .get(reqwest::header::RETRY_AFTER)
                        .and_then(|v| v.to_str().ok())
                        .and_then(|s| s.trim().parse::<u64>().ok())
                        .unwrap_or(2)
                        .clamp(1, 30);
                    last_err = format!("{url}: HTTP {status_code} (Retry-After {wait_secs}s)");
                    if attempt == 0 && wait_secs <= 10 {
                        tokio::time::sleep(Duration::from_secs(wait_secs)).await;
                        continue;
                    }
                    break;
                }

                if !resp.status().is_success() {
                    last_err = format!("{url}: HTTP {}", resp.status());
                    break;
                }

                if let Some(ct) = resp
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                {
                    let ct_low = ct.to_ascii_lowercase();
                    if ct_low.starts_with("text/html") || ct_low.starts_with("application/json") {
                        last_err = format!("{url}: nieprawidłowy Content-Type ({ct})");
                        break;
                    }
                }

                if let Some(cl) = resp.content_length() {
                    if cl as usize > MAX_OSU_DOWNLOAD_BYTES {
                        last_err = format!("{url}: plik .osu przekracza limit ({cl} B)");
                        break;
                    }
                }

                let bytes = match resp.bytes().await {
                    Ok(b) => b,
                    Err(e) => {
                        last_err = format!("{url}: {e}");
                        break;
                    }
                };
                if bytes.len() > MAX_OSU_DOWNLOAD_BYTES {
                    last_err = format!("{url}: plik .osu przekracza limit 10 MB");
                    break;
                }
                if is_valid_osu_file_bytes(&bytes) {
                    return Ok(bytes.to_vec());
                }
                last_err = format!("{url}: brak nagłówka osu file format");
                break;
            }
        }
        if last_err.is_empty() {
            Err(format!("Nie udało się pobrać pliku .osu dla mapy {beatmap_id}."))
        } else {
            Err(format!(
                "Nie udało się pobrać pliku .osu dla mapy {beatmap_id}: {last_err}"
            ))
        }
    }

    pub async fn fetch_osu_file(&self, beatmap_id: i64) -> Result<String, String> {
        let bytes = self.fetch_osu_file_bytes(beatmap_id).await?;
        Ok(String::from_utf8_lossy(&bytes).into_owned())
    }

    pub async fn fetch_data_url(&self, url: &str, fallback_mime: &str) -> Result<String, String> {
        use base64::{engine::general_purpose::STANDARD, Engine};
        let resp = self
            .http
            .get(url)
            .send()
            .await
            .map_err(|e| format!("Błąd pobierania zasobu: {e}"))?;
        if !resp.status().is_success() {
            return Err(format!("HTTP {}", resp.status()));
        }
        let mime = resp
            .headers()
            .get(reqwest::header::CONTENT_TYPE)
            .and_then(|v| v.to_str().ok())
            .unwrap_or(fallback_mime)
            .split(';')
            .next()
            .unwrap_or(fallback_mime)
            .to_string();
        let bytes = resp.bytes().await.map_err(|e| format!("Błąd odczytu bajtów: {e}"))?;
        let b64 = STANDARD.encode(&bytes);
        Ok(format!("data:{mime};base64,{b64}"))
    }
}

pub fn is_valid_osu_file_bytes(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.starts_with(b"PK\x03\x04") {
        return false;
    }
    let mut slice = bytes;
    if slice.starts_with(&[0xEF, 0xBB, 0xBF]) {
        slice = &slice[3..];
    }
    let text = String::from_utf8_lossy(slice);
    text.trim_start_matches(|c: char| c == '\u{feff}' || c.is_whitespace())
        .starts_with("osu file format")
}

fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for b in input.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(b as char);
            }
            b' ' => out.push_str("%20"),
            _ => out.push_str(&format!("%{:02X}", b)),
        }
    }
    out
}

fn parse_beatmap(v: &Value, default_set_id: i64) -> Option<ApiBeatmap> {
    let id = v.get("id")?.as_i64()?;
    let beatmapset_id = v
        .get("beatmapset_id")
        .and_then(|x| x.as_i64())
        .unwrap_or(default_set_id);
    let mode_int = v.get("mode_int").and_then(|x| x.as_i64()).unwrap_or_else(|| {
        match v.get("mode").and_then(|x| x.as_str()) {
            Some("mania") => 3,
            Some("fruits") => 2,
            Some("taiko") => 1,
            _ => 0,
        }
    });
    let mode = v
        .get("mode")
        .and_then(|x| x.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| match mode_int {
            3 => "mania".to_string(),
            2 => "fruits".to_string(),
            1 => "taiko".to_string(),
            _ => "osu".to_string(),
        });
    let checksum = v
        .get("checksum")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_ascii_lowercase();
    Some(ApiBeatmap {
        id,
        beatmapset_id,
        difficulty_rating: v.get("difficulty_rating").and_then(|x| x.as_f64()).unwrap_or(0.0),
        bpm: v.get("bpm").and_then(|x| x.as_f64()).unwrap_or(120.0),
        cs: v.get("cs").and_then(|x| x.as_f64()).unwrap_or(4.0),
        total_length: v.get("total_length").and_then(|x| x.as_i64()).unwrap_or(120),
        hit_length: v.get("hit_length").and_then(|x| x.as_i64()).unwrap_or(110),
        mode,
        mode_int,
        status: v
            .get("status")
            .and_then(|x| x.as_str())
            .unwrap_or("unranked")
            .to_string(),
        version: v
            .get("version")
            .and_then(|x| x.as_str())
            .unwrap_or("4K")
            .to_string(),
        checksum,
        count_circles: v.get("count_circles").and_then(|x| x.as_i64()).unwrap_or(0),
        count_sliders: v.get("count_sliders").and_then(|x| x.as_i64()).unwrap_or(0),
    })
}

pub fn parse_beatmapset(v: &Value) -> Option<ApiBeatmapset> {
    let id = v.get("id")?.as_i64()?;
    let title = v
        .get("title")
        .and_then(|x| x.as_str())
        .unwrap_or("Nieznany tytuł")
        .to_string();
    let artist = v
        .get("artist")
        .and_then(|x| x.as_str())
        .unwrap_or("Nieznany wykonawca")
        .to_string();
    let creator = v
        .get("creator")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let status = v
        .get("status")
        .and_then(|x| x.as_str())
        .unwrap_or("unranked")
        .to_string();
    let genre_id = v.pointer("/genre/id").and_then(|x| x.as_i64()).unwrap_or(0);
    let genre_name = v
        .pointer("/genre/name")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let language_id = v.pointer("/language/id").and_then(|x| x.as_i64()).unwrap_or(0);
    let language_name = v
        .pointer("/language/name")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let tags = v
        .get("tags")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();
    let favourite_count = v
        .get("favourite_count")
        .and_then(|x| x.as_i64())
        .unwrap_or(0);
    let play_count = v.get("play_count").and_then(|x| x.as_i64()).unwrap_or(0);

    let mut beatmaps = Vec::new();
    if let Some(arr) = v.get("beatmaps").and_then(|x| x.as_array()) {
        for bm_val in arr {
            if let Some(bm) = parse_beatmap(bm_val, id) {
                beatmaps.push(bm);
            }
        }
    }

    Some(ApiBeatmapset {
        id,
        title,
        artist,
        creator,
        status,
        genre_id,
        genre_name,
        language_id,
        language_name,
        tags,
        favourite_count,
        play_count,
        beatmaps,
    })
}

pub fn parse_iso8601_utc(ts: &str) -> i64 {
    let trimmed = ts.trim();
    if trimmed.is_empty() {
        return 0;
    }
    chrono::DateTime::parse_from_rfc3339(trimmed)
        .map(|dt| dt.timestamp())
        .unwrap_or(0)
}

pub fn parse_mods_and_rate_pct(mods_val: Option<&Value>) -> (Vec<String>, i32, String) {
    let mut mods = Vec::new();
    let mut speed_change: Option<f64> = None;

    let mods_json = match mods_val {
        Some(v) if v.is_array() => serde_json::to_string(v).unwrap_or_else(|_| "[]".to_string()),
        _ => "[]".to_string(),
    };

    if let Some(m_arr) = mods_val.and_then(|x| x.as_array()) {
        for m in m_arr {
            if let Some(s) = m.as_str() {
                mods.push(s.to_string());
            } else if let Some(acr) = m.get("acronym").and_then(|x| x.as_str()) {
                mods.push(acr.to_string());
                if let Some(sc) = m
                    .pointer("/settings/speed_change")
                    .and_then(|x| x.as_f64())
                {
                    if sc.is_finite() && sc > 0.0 {
                        speed_change = Some(sc);
                    }
                }
            }
        }
    }

    let rate_pct = if let Some(sc) = speed_change {
        (sc * 100.0).round().clamp(25.0, 300.0) as i32
    } else if mods
        .iter()
        .any(|m| m.eq_ignore_ascii_case("DT") || m.eq_ignore_ascii_case("NC"))
    {
        150
    } else if mods
        .iter()
        .any(|m| m.eq_ignore_ascii_case("HT") || m.eq_ignore_ascii_case("DC"))
    {
        75
    } else {
        100
    };

    (mods, rate_pct, mods_json)
}

pub fn parse_scores_array(v: &Value) -> Vec<ApiScore> {
    let Some(arr) = v.as_array() else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr {
        let bm_val = item.get("beatmap");
        let bs_val = item.get("beatmapset");
        let parsed_bs = bs_val.and_then(parse_beatmapset);
        let beatmapset_id = parsed_bs
            .as_ref()
            .map(|s| s.id)
            .or_else(|| bm_val.and_then(|b| b.get("beatmapset_id")).and_then(|x| x.as_i64()))
            .unwrap_or(0);
        let parsed_bm = bm_val.and_then(|b| parse_beatmap(b, beatmapset_id));
        let beatmap_id = item
            .get("beatmap_id")
            .and_then(|x| x.as_i64())
            .or_else(|| parsed_bm.as_ref().map(|b| b.id))
            .or_else(|| bm_val.and_then(|b| b.get("id")).and_then(|x| x.as_i64()))
            .unwrap_or(0);
        if beatmap_id == 0 {
            continue;
        }
        let score_id = item
            .get("id")
            .and_then(|x| x.as_i64())
            .or_else(|| item.get("best_id").and_then(|x| x.as_i64()))
            .unwrap_or(0);
        let accuracy = item.get("accuracy").and_then(|x| x.as_f64()).unwrap_or(0.0);
        let pp = item.get("pp").and_then(|x| x.as_f64());
        let rank = item
            .get("rank")
            .and_then(|x| x.as_str())
            .unwrap_or("F")
            .to_string();
        let passed = item
            .get("passed")
            .and_then(|x| x.as_bool())
            .unwrap_or_else(|| rank != "F");
        let created_at = item
            .get("ended_at")
            .or_else(|| item.get("created_at"))
            .and_then(|x| x.as_str())
            .unwrap_or("")
            .to_string();
        let played_at = parse_iso8601_utc(&created_at);

        let (mods, rate_pct, mods_json) = parse_mods_and_rate_pct(item.get("mods"));
        let is_lazer = item.get("build_id").is_some_and(|b| !b.is_null())
            && !mods.iter().any(|m| m.eq_ignore_ascii_case("CL"));

        let stats = item.get("statistics");
        let get_stat = |k1: &str, k2: &str| -> i64 {
            stats
                .and_then(|s| s.get(k1).or_else(|| s.get(k2)))
                .and_then(|x| x.as_i64())
                .unwrap_or(0)
        };
        let n320 = get_stat("count_geki", "perfect");
        let n300 = get_stat("count_300", "great");
        let n200 = get_stat("count_katu", "good");
        let n100 = get_stat("count_100", "ok");
        let n50 = get_stat("count_50", "meh");
        let n_miss = get_stat("count_miss", "miss");

        let star_rating = parsed_bm.as_ref().map(|b| b.difficulty_rating).unwrap_or(0.0);
        let bpm = parsed_bm.as_ref().map(|b| b.bpm).unwrap_or(120.0);
        let cs = parsed_bm.as_ref().map(|b| b.cs).unwrap_or(4.0);

        out.push(ApiScore {
            score_id,
            beatmap_id,
            beatmapset_id,
            accuracy,
            pp,
            rank,
            passed,
            is_lazer,
            created_at,
            played_at,
            mods,
            mods_json,
            rate_pct,
            n320,
            n300,
            n200,
            n100,
            n50,
            n_miss,
            star_rating,
            bpm,
            cs,
            beatmap: parsed_bm,
            beatmapset: parsed_bs,
        });
    }
    out
}
