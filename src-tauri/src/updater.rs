use crate::catalog::{import_catalog_gz_bytes, DEFAULT_CATALOG_URL, MAX_CATALOG_GZ_BYTES};
use crate::db::Database;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::time::Duration;

pub const GITHUB_REPO: &str = "Xkertix/osu4kcoach";
const MAX_INSTALLER_BYTES: usize = 250 * 1024 * 1024;
const MAX_SUMS_BYTES: usize = 1024 * 1024;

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

fn build_api_client(timeout_secs: u64) -> Result<reqwest::Client, String> {
    let redirect_policy = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 5 {
            return attempt.error("Zbyt wiele przekierowa\u{0144} podczas pobierania.");
        }
        let host = attempt.url().host_str().unwrap_or("");
        if attempt.url().scheme() == "https" && host.eq_ignore_ascii_case("api.github.com") {
            attempt.follow()
        } else {
            attempt.error("Zablokowano przekierowanie na niedozwolony adres.")
        }
    });

    reqwest::Client::builder()
        .user_agent("osu-mania-4k-coach")
        .timeout(Duration::from_secs(timeout_secs))
        .redirect(redirect_policy)
        .build()
        .map_err(|e| format!("B\u{0142}\u{0105}d HTTP: {e}"))
}

fn build_download_client(timeout_secs: u64) -> Result<reqwest::Client, String> {
    let redirect_policy = reqwest::redirect::Policy::custom(|attempt| {
        if attempt.previous().len() >= 5 {
            return attempt.error("Zbyt wiele przekierowa\u{0144} podczas pobierania.");
        }
        let host = attempt.url().host_str().unwrap_or("");
        let ok_host = host.eq_ignore_ascii_case("github.com")
            || host.eq_ignore_ascii_case("objects.githubusercontent.com")
            || host.eq_ignore_ascii_case("release-assets.githubusercontent.com");
        if attempt.url().scheme() == "https" && ok_host {
            attempt.follow()
        } else {
            attempt.error("Zablokowano przekierowanie na niedozwolony adres.")
        }
    });

    reqwest::Client::builder()
        .user_agent("osu-mania-4k-coach")
        .timeout(Duration::from_secs(timeout_secs))
        .redirect(redirect_policy)
        .build()
        .map_err(|e| format!("B\u{0142}\u{0105}d HTTP: {e}"))
}

async fn download_bytes_limited(
    mut resp: reqwest::Response,
    max_bytes: usize,
) -> Result<Vec<u8>, String> {
    if let Some(len) = resp.content_length() {
        if len > max_bytes as u64 {
            return Err("Pobierany plik przekracza dozwolony rozmiar.".to_string());
        }
    }
    let mut out = Vec::new();
    while let Some(chunk) = resp
        .chunk()
        .await
        .map_err(|e| format!("B\u{0142}\u{0105}d odczytu strumienia: {e}"))?
    {
        if out.len().saturating_add(chunk.len()) > max_bytes {
            return Err("Pobierany plik przekracza dozwolony rozmiar.".to_string());
        }
        out.extend_from_slice(&chunk);
    }
    Ok(out)
}

fn is_valid_sha256_hex(s: &str) -> bool {
    s.len() == 64 && s.bytes().all(|b| b.is_ascii_hexdigit())
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

fn parse_sha256sums_for_file(text: &str, target_name: &str) -> Option<String> {
    for line in text.lines() {
        let mut parts = line.split_whitespace();
        let (Some(hash), Some(raw_name)) = (parts.next(), parts.next()) else {
            continue;
        };
        let hash_clean = hash.trim().to_ascii_lowercase();
        if !is_valid_sha256_hex(&hash_clean) {
            continue;
        }
        let name_clean = raw_name
            .trim_start_matches('*')
            .trim_start_matches(".\\")
            .trim_start_matches("./");
        if name_clean.eq_ignore_ascii_case(target_name) {
            return Some(hash_clean);
        }
    }
    None
}

pub async fn check_for_update(current_version: &str) -> Result<UpdateInfo, String> {
    let release_page = format!("https://github.com/{GITHUB_REPO}/releases/latest");
    let api_url = format!("https://api.github.com/repos/{GITHUB_REPO}/releases/latest");
    let http = build_api_client(10)?;

    let resp = http
        .get(&api_url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("Brak po\u{0142}\u{0105}czenia z GitHub: {e}"))?;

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

    let v: Value = resp
        .json()
        .await
        .map_err(|e| format!("B\u{0142}\u{0105}d JSON: {e}"))?;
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

async fn resolve_verified_release_asset(
    dl_http: &reqwest::Client,
    target_url: &str,
) -> Result<(String, Vec<String>), String> {
    let api_http = build_api_client(15)?;
    let api_url = format!("https://api.github.com/repos/{GITHUB_REPO}/releases/latest");
    let resp = api_http
        .get(&api_url)
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .map_err(|e| format!("Nie uda\u{0142}o si\u{0119} pobra\u{0107} metadanych wydania: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("GitHub API HTTP {}", resp.status()));
    }
    let v: Value = resp
        .json()
        .await
        .map_err(|e| format!("B\u{0142}\u{0105}d JSON metadanych wydania: {e}"))?;
    let assets = v
        .get("assets")
        .and_then(|x| x.as_array())
        .ok_or_else(|| "Brak listy plik\u{00f3}w w najnowszym wydaniu GitHub.".to_string())?;

    let mut matched_name: Option<String> = None;
    let mut expected_hashes: Vec<String> = Vec::new();
    let mut sums_url: Option<String> = None;

    for a in assets {
        let name = a.get("name").and_then(|x| x.as_str()).unwrap_or("");
        let dl = a
            .get("browser_download_url")
            .and_then(|x| x.as_str())
            .unwrap_or("");

        if name.eq_ignore_ascii_case("SHA256SUMS.txt") && !dl.is_empty() {
            sums_url = Some(dl.to_string());
        }

        if dl == target_url {
            if name.contains(['/', '\\', '\0']) || !name.to_ascii_lowercase().ends_with(".exe") {
                return Err("Nieprawid\u{0142}owa nazwa pliku instalatora.".to_string());
            }
            matched_name = Some(name.to_string());
            if let Some(d) = a.get("digest").and_then(|x| x.as_str()) {
                if let Some(hex) = d.strip_prefix("sha256:") {
                    let h = hex.trim().to_ascii_lowercase();
                    if is_valid_sha256_hex(&h) {
                        expected_hashes.push(h);
                    }
                }
            }
        }
    }

    let asset_name = matched_name.ok_or_else(|| {
        "Podany plik nie nale\u{017c}y do najnowszego oficjalnego wydania na GitHub.".to_string()
    })?;

    if let Some(s_url) = sums_url {
        let allowed_prefix = format!("https://github.com/{GITHUB_REPO}/releases/download/");
        if s_url.starts_with(&allowed_prefix) {
            if let Ok(r) = dl_http.get(&s_url).send().await {
                if r.status().is_success() {
                    if let Ok(sum_bytes) = download_bytes_limited(r, MAX_SUMS_BYTES).await {
                        if let Ok(text) = String::from_utf8(sum_bytes) {
                            if let Some(h) = parse_sha256sums_for_file(&text, &asset_name) {
                                if !expected_hashes.contains(&h) {
                                    expected_hashes.push(h);
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    if expected_hashes.is_empty() {
        return Err(
            "Brak sumy kontrolnej SHA-256 w wydaniu GitHub \u{2014} dla bezpiecze\u{0144}stwa pobierz aktualizacj\u{0119} r\u{0119}cznie."
                .to_string(),
        );
    }

    Ok((asset_name, expected_hashes))
}

pub async fn download_and_launch_installer(
    url: &str,
    version: &str,
) -> Result<(String, bool), String> {
    let trimmed = url.trim();
    let allowed_prefix = format!("https://github.com/{GITHUB_REPO}/releases/download/");
    if !trimmed.starts_with(&allowed_prefix) {
        return Err("Niedozwolony adres pobierania aktualizacji.".to_string());
    }

    let http = build_download_client(120)?;
    let (asset_name, expected_hashes) = resolve_verified_release_asset(&http, trimmed).await?;

    let resp = http
        .get(trimmed)
        .send()
        .await
        .map_err(|e| format!("Nie uda\u{0142}o si\u{0119} pobra\u{0107} aktualizacji: {e}"))?;
    if !resp.status().is_success() {
        return Err(format!("B\u{0142}\u{0105}d pobierania: HTTP {}", resp.status()));
    }
    let bytes = download_bytes_limited(resp, MAX_INSTALLER_BYTES).await?;
    if bytes.len() < 100_000 {
        return Err(
            "Pobrany plik jest podejrzanie ma\u{0142}y \u{2014} pobierz r\u{0119}cznie z GitHub."
                .to_string(),
        );
    }

    let actual_hash = sha256_hex(&bytes);
    if !expected_hashes.iter().all(|h| h == &actual_hash) {
        return Err(
            "Weryfikacja SHA-256 pobranego instalatora nie powiod\u{0142}a si\u{0119} \u{2014} przerwano aktualizacj\u{0119}."
                .to_string(),
        );
    }

    let safe_ver: String = version
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '.' || *c == '-' || *c == '_')
        .collect();
    let is_custom_installer = asset_name.to_ascii_lowercase().contains("installer");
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
    std::fs::write(&dest, &bytes)
        .map_err(|e| format!("B\u{0142}\u{0105}d zapisu instalatora: {e}"))?;

    let dest_str = dest.to_string_lossy().to_string();
    let mut cmd = std::process::Command::new(&dest);
    if is_custom_installer {
        cmd.args([
            "--update",
            "--pid",
            &std::process::id().to_string(),
            "--version",
            &safe_ver,
        ]);
    }
    cmd.spawn()
        .map_err(|e| format!("Nie uda\u{0142}o si\u{0119} uruchomi\u{0107} instalatora: {e}"))?;

    Ok((dest_str, is_custom_installer))
}

pub fn cleanup_stale_temp_installers() {
    let Ok(entries) = std::fs::read_dir(std::env::temp_dir()) else {
        return;
    };
    let cutoff = std::time::SystemTime::now().checked_sub(Duration::from_secs(300));
    for entry in entries.flatten() {
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            continue;
        };
        let lower = name.to_ascii_lowercase();
        let is_ours = lower.ends_with(".exe")
            && (lower.starts_with("osu4kcoach-installer-")
                || lower.starts_with("osu4kcoach-payload-")
                || lower.starts_with("osu-mania-4k-coach-"));
        if !is_ours {
            continue;
        }
        let old_enough = match (cutoff, entry.metadata().and_then(|m| m.modified()).ok()) {
            (Some(c), Some(mtime)) => mtime < c,
            _ => false,
        };
        if old_enough {
            let _ = std::fs::remove_file(path);
        }
    }
}

pub async fn sync_remote_catalog_if_newer(db: &Database, data_dir: &Path) -> Option<usize> {
    if DEFAULT_CATALOG_URL.trim().is_empty() {
        return None;
    }
    let http = build_download_client(60).ok()?;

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
    let bytes = download_bytes_limited(resp, MAX_CATALOG_GZ_BYTES).await.ok()?;
    if bytes.is_empty() {
        return None;
    }
    let summary = import_catalog_gz_bytes(db, &bytes).ok()?;
    let local_copy = data_dir.join("catalog_4k.json.gz");
    let _ = std::fs::write(&local_copy, &bytes);
    let _ = std::fs::write(&etag_file, etag.trim());
    Some(summary.beatmaps_inserted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_hex_known_value() {
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
    }

    #[test]
    fn valid_sha256_hex_check() {
        assert!(is_valid_sha256_hex(
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        ));
        assert!(!is_valid_sha256_hex("abc123"));
        assert!(!is_valid_sha256_hex(
            "z3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        ));
    }

    #[test]
    fn parses_sha256sums_formats() {
        let txt = "\nnot-a-hash file.exe\nAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA  other.exe\nE3B0C44298FC1C149AFBF4C8996FB92427AE41E4649B934CA495991B7852B855 *./osu4kcoach-installer-0.8.3.exe\n";
        assert_eq!(
            parse_sha256sums_for_file(txt, "osu4kcoach-installer-0.8.3.exe"),
            Some("e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".to_string())
        );
        assert_eq!(parse_sha256sums_for_file(txt, "missing.exe"), None);
    }
}