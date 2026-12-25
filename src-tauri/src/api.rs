//! The few Immich endpoints this app needs. Checked against v3.0.2 and v4.0.1.

use crate::msg::Msg;
use crate::scan::MediaFile;
use chrono::{DateTime, Datelike, SecondsFormat, Utc};
use futures_util::TryStreamExt;
use reqwest::multipart::{Form, Part};
use reqwest::{Client, Method, RequestBuilder, StatusCode};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::HashSet;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use tokio::io::AsyncReadExt;
use tokio_util::io::ReaderStream;

const STALL_LIMIT: Duration = Duration::from_secs(5 * 60);
const NEEDED_PERMISSIONS: [&str; 4] = [
    "asset.upload",
    "album.read",
    "album.create",
    "albumAsset.create",
];

#[derive(Debug, Clone)]
pub enum ApiError {
    /// Key rejected or lacking a permission: retrying is pointless.
    Auth(Msg),
    /// The local file could not be read.
    File(Msg),
    Other(Msg),
}

impl From<ApiError> for Msg {
    fn from(e: ApiError) -> Self {
        let (ApiError::Auth(m) | ApiError::File(m) | ApiError::Other(m)) = e;
        m
    }
}

impl From<reqwest::Error> for ApiError {
    fn from(e: reqwest::Error) -> Self {
        // The useful part ("connection refused", "certificate ...") is the innermost error.
        let e = e.without_url();
        let mut cause: &dyn std::error::Error = &e;
        while let Some(inner) = cause.source() {
            cause = inner;
        }
        Self::Other(Msg::new("no_answer", cause))
    }
}

#[derive(Clone)]
pub struct Api {
    http: Client,
    base: String,
    key: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckResult {
    pub id: String,
    pub action: String,
    pub asset_id: Option<String>,
    #[serde(default)]
    pub is_trashed: Option<bool>,
}

/// An album this account may add files to.
#[derive(Serialize, Clone)]
pub struct Album {
    pub id: String,
    pub name: String,
    pub count: u64,
    /// Belongs to someone else who shared it.
    pub shared: bool,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct AlbumDto {
    id: String,
    album_name: String,
    asset_count: u64,
    album_users: Vec<AlbumUserDto>,
}

#[derive(Deserialize)]
struct AlbumUserDto {
    role: String,
}

/// Damaged disks carry absurd dates that would panic here or be refused by the server.
fn iso_date(time: SystemTime) -> String {
    let millis = match time.duration_since(UNIX_EPOCH) {
        Ok(d) => i64::try_from(d.as_millis()).ok(),
        Err(e) => i64::try_from(e.duration().as_millis()).ok().map(|m| -m),
    };
    millis
        .and_then(DateTime::<Utc>::from_timestamp_millis)
        .filter(|d| (1..=9999).contains(&d.year()))
        .unwrap_or(DateTime::UNIX_EPOCH)
        .to_rfc3339_opts(SecondsFormat::Millis, true)
}

pub fn normalize_address(input: &str) -> Result<String, Msg> {
    let input = input.trim();
    let with_scheme = if input.contains("://") {
        input.to_string()
    } else {
        format!("http://{input}")
    };
    let url = reqwest::Url::parse(&with_scheme)
        .ok()
        .filter(|u| matches!(u.scheme(), "http" | "https") && u.has_host())
        .ok_or("bad_address")?;
    let base = format!("{}{}", url.origin().ascii_serialization(), url.path());
    let base = base.trim_end_matches('/');
    Ok(base.strip_suffix("/api").unwrap_or(base).to_string())
}

impl Api {
    pub fn new(address: &str, key: &str) -> Result<Self, Msg> {
        // No total or read timeout: a long video would hit it. See STALL_LIMIT.
        // No redirects: http -> https would silently turn a POST into a GET.
        let http = Client::builder()
            // The server is on the home network; a system proxy could only get in the way.
            .no_proxy()
            .connect_timeout(Duration::from_secs(10))
            .redirect(reqwest::redirect::Policy::none())
            .build()
            .map_err(|e| Msg::new("internal", e))?;
        Ok(Self {
            http,
            base: format!("{address}/api"),
            key: key.to_string(),
        })
    }

    fn request(&self, method: Method, path: &str) -> RequestBuilder {
        self.http
            .request(method, format!("{}{path}", self.base))
            .header("x-api-key", &self.key)
    }

    async fn send<T: DeserializeOwned>(request: RequestBuilder) -> Result<T, ApiError> {
        let response = request.send().await?;
        let status = response.status();
        if status.is_success() {
            return response
                .json()
                .await
                .map_err(|e| ApiError::Other(Msg::new("bad_answer", e.without_url())));
        }
        if status.is_redirection() {
            let target = response
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .unwrap_or("?");
            return Err(ApiError::Other(Msg::new("redirect", target)));
        }
        let body = response.text().await.unwrap_or_default();
        let detail = serde_json::from_str::<serde_json::Value>(&body)
            .ok()
            .and_then(|v| v["message"].as_str().map(String::from))
            .unwrap_or_default();
        Err(match status {
            StatusCode::UNAUTHORIZED => ApiError::Auth("key_rejected".into()),
            StatusCode::FORBIDDEN => ApiError::Auth(Msg::new("permission", detail)),
            _ => ApiError::Other(Msg::new(
                "server_error",
                format!("{} {detail}", status.as_u16()).trim(),
            )),
        })
    }

    async fn call<T: DeserializeOwned>(request: RequestBuilder) -> Result<T, ApiError> {
        Self::send(request.timeout(Duration::from_secs(120))).await
    }

    pub async fn ping(&self) -> Result<(), ApiError> {
        #[derive(Deserialize)]
        struct Ping {
            res: String,
        }
        let request = self
            .http
            .get(format!("{}/server/ping", self.base))
            .timeout(Duration::from_secs(10));
        match Self::send::<Ping>(request).await?.res.as_str() {
            "pong" => Ok(()),
            _ => Err(ApiError::Other("not_immich".into())),
        }
    }

    pub async fn check_key(&self) -> Result<(), ApiError> {
        #[derive(Deserialize)]
        struct Key {
            permissions: Vec<String>,
        }
        let key: Key = Self::call(self.request(Method::GET, "/api-keys/me")).await?;
        let has = |p: &str| key.permissions.iter().any(|k| k == p || k == "all");
        let missing: Vec<_> = NEEDED_PERMISSIONS.into_iter().filter(|p| !has(p)).collect();
        if missing.is_empty() {
            Ok(())
        } else {
            Err(ApiError::Auth(Msg::new(
                "permissions_missing",
                missing.join(", "),
            )))
        }
    }

    pub async fn media_extensions(&self) -> Result<HashSet<String>, ApiError> {
        #[derive(Deserialize)]
        struct Types {
            image: Vec<String>,
            video: Vec<String>,
        }
        let types: Types = Self::call(self.request(Method::GET, "/server/media-types")).await?;
        Ok(types
            .image
            .into_iter()
            .chain(types.video)
            .map(|e| e.to_lowercase())
            .collect())
    }

    /// `items` are (client id, SHA-1 hex).
    pub async fn check(&self, items: &[(String, String)]) -> Result<Vec<CheckResult>, ApiError> {
        #[derive(Deserialize)]
        struct Response {
            results: Vec<CheckResult>,
        }
        let assets: Vec<_> = items
            .iter()
            .map(|(id, checksum)| json!({ "id": id, "checksum": checksum }))
            .collect();
        let request = self
            .request(Method::POST, "/assets/bulk-upload-check")
            .json(&json!({ "assets": assets }));
        Ok(Self::call::<Response>(request).await?.results)
    }

    pub async fn albums(&self) -> Result<Vec<Album>, ApiError> {
        let mut albums = Vec::new();
        for owned in ["true", "false"] {
            let request = self
                .request(Method::GET, "/albums")
                .query(&[("isOwned", owned)]);
            let found: Vec<AlbumDto> = Self::call(request).await?;
            let shared = owned == "false";
            // Immich lists the owner first and then the signed-in user.
            let may_add =
                |a: &AlbumDto| !shared || a.album_users.get(1).is_some_and(|u| u.role == "editor");
            albums.extend(found.into_iter().filter(may_add).map(|a| Album {
                id: a.id,
                name: a.album_name,
                count: a.asset_count,
                shared,
            }));
        }
        Ok(albums)
    }

    /// Returns the id of the new album.
    pub async fn create_album(&self, name: &str) -> Result<String, ApiError> {
        #[derive(Deserialize)]
        struct Created {
            id: String,
        }
        let request = self
            .request(Method::POST, "/albums")
            .json(&json!({ "albumName": name }));
        Ok(Self::call::<Created>(request).await?.id)
    }

    /// Returns how many assets could not be added. Already being in the album is fine.
    pub async fn add_to_album(&self, album: &str, ids: &[String]) -> Result<usize, ApiError> {
        #[derive(Deserialize)]
        struct Added {
            success: bool,
            error: Option<String>,
        }
        let request = self
            .request(Method::PUT, &format!("/albums/{album}/assets"))
            .json(&json!({ "ids": ids }));
        let results: Vec<Added> = Self::call(request).await?;
        Ok(results
            .iter()
            .filter(|r| !r.success && r.error.as_deref() != Some("duplicate"))
            .count())
    }

    /// Streams one file. `sent` grows with every chunk handed to the network.
    /// `moved` does the same for this file alone and starts at zero.
    pub async fn upload(
        &self,
        file: &MediaFile,
        sent: Arc<AtomicU64>,
        moved: Arc<AtomicU64>,
    ) -> Result<(), ApiError> {
        moved.store(0, Ordering::Relaxed);
        let file_error = |e: std::io::Error| ApiError::File(Msg::new("unreadable", e));
        let name = |p: &std::path::Path| {
            p.file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_default()
        };

        let source = tokio::fs::File::open(&file.path)
            .await
            .map_err(file_error)?;
        // reqwest reports a failing disk like a failing network, so note it separately.
        let read_error = Arc::new(Mutex::new(None::<String>));
        let noted = read_error.clone();
        let counter = moved.clone();
        let stream = ReaderStream::with_capacity(source.take(file.size), 256 * 1024)
            .inspect_ok(move |chunk| {
                counter.fetch_add(chunk.len() as u64, Ordering::Relaxed);
                sent.fetch_add(chunk.len() as u64, Ordering::Relaxed);
            })
            .inspect_err(move |e| *noted.lock().unwrap() = Some(e.to_string()));

        let time = iso_date(file.mtime);
        // Do not add a "filename" field: the server would then judge the sidecar by
        // that name and reject it. Text fields must come before the files.
        let mut form = Form::new()
            .text("fileCreatedAt", time.clone())
            .text("fileModifiedAt", time)
            .text("isFavorite", "false");
        if let Some(sidecar) = &file.sidecar {
            let bytes = tokio::fs::read(sidecar).await.map_err(file_error)?;
            form = form.part("sidecarData", Part::bytes(bytes).file_name(name(sidecar)));
        }
        let body = reqwest::Body::wrap_stream(stream);
        form = form.part(
            "assetData",
            Part::stream_with_length(body, file.size).file_name(name(&file.path)),
        );

        let request = self.request(Method::POST, "/assets").multipart(form);
        let stalled = async {
            let mut last = 0;
            loop {
                tokio::time::sleep(STALL_LIMIT).await;
                let now = moved.load(Ordering::Relaxed);
                if now == last {
                    return;
                }
                last = now;
            }
        };
        let result = tokio::select! {
            r = Self::send::<serde_json::Value>(request) => r.map(|_| ()),
            _ = stalled => Err(ApiError::Other("stalled".into())),
        };
        match read_error.lock().unwrap().take() {
            Some(e) => Err(ApiError::File(Msg::new("unreadable", e))),
            None => result,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates() {
        let at = |secs| UNIX_EPOCH + Duration::from_secs(secs);
        assert_eq!(iso_date(at(1_072_310_400)), "2003-12-25T00:00:00.000Z");
        assert_eq!(
            // Year 15580. Windows cannot represent times far beyond year 30000.
            iso_date(at(u32::MAX as u64 * 100)),
            "1970-01-01T00:00:00.000Z"
        );
        let old = UNIX_EPOCH - Duration::from_secs(86_400);
        assert_eq!(iso_date(old), "1969-12-31T00:00:00.000Z");
    }

    #[test]
    fn addresses() {
        for input in [
            "192.168.1.5:2283",
            " http://192.168.1.5:2283/ ",
            "http://192.168.1.5:2283/api/",
        ] {
            assert_eq!(normalize_address(input).unwrap(), "http://192.168.1.5:2283");
        }
        assert_eq!(
            normalize_address("https://a.de/immich").unwrap(),
            "https://a.de/immich"
        );
        assert!(normalize_address("").is_err());
        assert!(normalize_address("ftp://a").is_err());
    }
}
