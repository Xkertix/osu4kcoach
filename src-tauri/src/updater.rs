use crate::catalog::{import_catalog_gz_bytes, DEFAULT_CATALOG_URL};
use crate::db::Database;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use std::time::Duration;

pub const GITHUB_REPO: &str = "Xkertix/osu4kcoach";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct UpdateInfo {
    pub has_update: bool,
    pub current_version: String,
    pub latest_version: String,
    pub download_url: Option<String>,
    pub release_url: String,
    pub notes: String,
}

fn parse_semver(s: &str) -> (u64, u64, u64) {
    let clean = s
        .trim()
        .trim_start_matches(['v', 'V'])
        .split(['-', '+'])
        .next()
        .unwrap_or("");
    let mut parts = clean.split('.').map(|p| p.parse::<u64>().unwrap_or(0));
    (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    )
}

fn is_newer(latest: &str, current: &str) -> bool {
    parse_semver(latest) > parse_semver(current)
}

pub async fn check_for_update(current_version: &str) -> Result<UpdateInfo, String> {
    let release_page = format!("https://github.com/{GITHUB_REPO}/releases/latest");
    let api_url = format!("https://api.github.com/repos/{GITHUB_REPO}/releases/latest");
    let http = reqwest::Client::builder()
        .user_agent("osu-mania-4k-coach")
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| format!("Błąd HTTP: {e}"))?;

    let resp = http
        .get(&api_url)
        .send()
        .await
        .map_err(|e| format!("Brak połączenia z GitHub: {e}"))?;

    if resp.status().as_u16() == 404 {
        return Ok(UpdateInfo {
            has_update: false,
            current_version: current_version.to_string(),
            latest_version: current_version.to_string(),
            download_url: None,
            release_url: release_page,
            notes: String::new(),
        });
    }
    if !resp.status().is_success() {
        return Err(format!("GitHub API HTTP {}", resp.status()));
    }

    let v: Value = resp.json().await.map_err(|e| format!("Błąd JSON: {e}"))?;
    let tag = v
        .get("tag_name")
        .and_then(|x| x.as_str())
        .unwrap_or(current_version)
        .to_string();
    let html_url = v
        .get("html_url")
        .and_then(|x| x.as_str())
        .unwrap_or(&release_page)
        .to_string();
    let notes = v
        .get("body")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .to_string();

    let mut exe_url: Option<String> = None;
    let mut best_prio: u8 = 0;
    if let Some(assets) = v.get("assets").and_then(|x| x.as_array()) {
        for a in assets {
            let name = a
                .get("name")
                .and_then(|x| x.as_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            let dl = a
                .get("browser_download_url")
                .and_then(|x| x.as_str())
                .unwrap_or("");
            if name.ends_with(".exe") && !dl.is_empty() {
                let prio: u8 = if name.contains("installer") {
                    3
                } else if name.contains("setup") {
                    2
                } else {
                    1
                };
                if prio > best_prio {
                    best_prio = prio;
                    exe_url = Some(dl.to_string());
                    if prio == 3 {
                        break;
                    }
                }
            }
        }
    }

    let has_update = is_newer(&tag, current_version);
    Ok(UpdateInfo {
        has_update,
        current_version: current_version.to_string(),
        latest_version: tag,
        download_url: exe_url,
        release_url: html_url,
        notes,
    })
}

pub async fn download_and_launch_installer(url: &str, version: &str) -> Result<(String, bool), String> {
    let trimmed = url.trim();
    let allowed_prefix = format!("https://github.com/{GITHUB_REPO}/");
    if !trimmed.starts_with(&allowed_prefix)
        && !trimmed.starts_with("https://objects.githubusercontent.com/")
    {
        return Err("Niedozwolony adres pobierania aktualizacji.".to_string());
    }

    let http = reqwest::Client::builder()
        .user_agent("osu-mania-4k-coach")
        .timeout(Duration::from_secs(120))
        .build()
        .map_err(|e| format!("Błąd HTTP: {e}"))?;

    let resp = http
        .get(trimmed)
        .send()
        .await
        .map_err(|e| format!("Nie udało się pobrać aktualizacji: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("Błąd pobierania: HTTP {}", resp.status()));
    }
    let bytes = resp
        .bytes()
        .await
        .map_err(|e| format!("Błąd odczytu instalatora: {e}"))?;
    if bytes.len() < 100_000 {
        return Err("Pobrany plik jest podejrzanie mały — pobierz ręcznie z GitHub.".to_string());
    }

    let safe_ver: String = version
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-' || *c == '_')
        .collect();
    let is_custom_installer = trimmed.to_ascii_lowercase().contains("installer");
    let filename = if is_custom_installer {
        if safe_ver.is_empty() {
            "osu4kcoach-installer-update.exe".to_string()
        } else {
            format!("osu4kcoach-installer-{safe_ver}.exe")
        }
    } else if safe_ver.is_empty() {
        "osu-mania-4k-coach-update-setup.exe".to_string()
    } else {
        format!("osu-mania-4k-coach-{safe_ver}-setup.exe")
    };
    let dest = std::env::temp_dir().join(filename);
    std::fs::write(&dest, &bytes).map_err(|e| format!("Błąd zapisu instalatora: {e}"))?;

    let dest_str = dest.to_string_lossy().to_string();
    if is_custom_installer {
        let mut cmd = std::process::Command::new(&dest);
        cmd.args([
            "--update",
            "--pid",
            &std::process::id().to_string(),
            "--version",
            &safe_ver,
        ]);
        cmd.spawn()
            .map_err(|e| format!("Nie udało się uruchomić aktualizatora: {e}"))?;
    } else {
        std::process::Command::new("cmd")
            .args(["/C", "start", "", &dest_str])
            .spawn()
            .map_err(|e| format!("Nie udało się uruchomić instalatora: {e}"))?;
    }

    Ok((dest_str, is_custom_installer))
}

pub async fn sync_remote_catalog_if_newer(db: &Database, data_dir: &Path) -> Option<usize> {
    if DEFAULT_CATALOG_URL.trim().is_empty() {
        return None;
    }
    let http = reqwest::Client::builder()
        .user_agent("osu-mania-4k-coach")
        .timeout(Duration::from_secs(60))
        .build()
        .ok()?;

    let head = http.head(DEFAULT_CATALOG_URL).send().await.ok()?;
    if !head.status().is_success() {
        return None;
    }
    let etag = head
        .headers()
        .get("etag")
        .and_then(|v| v.to_str().ok())
        .map(|s| s.to_string())
        .or_else(|| {
            head.headers()
                .get("content-length")
                .and_then(|v| v.to_str().ok())
                .map(|s| format!("len:{s}"))
        })?;

    let etag_file = data_dir.join("remote_catalog_etag.txt");
    if let Ok(prev) = std::fs::read_to_string(&etag_file) {
        if prev.trim() == etag.trim() {
            return None;
        }
    }

    let resp = http.get(DEFAULT_CATALOG_URL).send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let bytes = resp.bytes().await.ok()?;
    if bytes.is_empty() {
        return None;
    }
    let local_copy = data_dir.join("catalog_4k.json.gz");
    let _ = std::fs::write(&local_copy, &bytes);
    let summary = import_catalog_gz_bytes(db, &bytes).ok()?;
    let _ = std::fs::write(&etag_file, etag.trim());
    Some(summary.beatmaps_inserted)
}