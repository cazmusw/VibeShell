//! Public metadata only. Account state and subscription changes belong to Steam.
use serde_json::Value;
use std::{
    io,
    process::{Command, Stdio},
};

pub const APP_ID: u64 = 431960;
const ENDPOINT: &str =
    "https://api.steampowered.com/ISteamRemoteStorage/GetPublishedFileDetails/v1/";
pub fn item_id(input: &str) -> Option<u64> {
    let s = input.trim();
    let id = if let Some(rest) =
        s.strip_prefix("https://steamcommunity.com/sharedfiles/filedetails/?")
    {
        rest.split('&').find_map(|p| p.strip_prefix("id="))?
    } else {
        s
    };
    if id.is_empty() || id.len() > 20 || !id.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    id.parse().ok().filter(|&id| id != 0)
}
pub fn item_url(id: u64) -> String {
    format!("https://steamcommunity.com/sharedfiles/filedetails/?id={id}")
}
pub fn browse_url(query: &str, newest: bool) -> String {
    let encoded: String = query
        .trim()
        .chars()
        .take(128)
        .collect::<String>()
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                (b as char).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect();
    format!(
        "https://steamcommunity.com/workshop/browse/?appid={APP_ID}&browsesort={}&section=readytouseitems&searchtext={encoded}",
        if newest { "mostrecent" } else { "trend" }
    )
}
#[derive(Clone, Debug)]
pub struct Details {
    pub id: u64,
    pub title: String,
    pub preview: Option<String>,
    pub creator: String,
    pub bytes: Option<u64>,
    pub updated: Option<i64>,
    pub subscriptions: Option<u64>,
    pub tags: Vec<String>,
}
fn limited(s: Option<&str>, n: usize) -> String {
    s.unwrap_or("")
        .chars()
        .filter(|c| !c.is_control())
        .take(n)
        .collect()
}
fn number(v: &Value) -> Option<u64> {
    v.as_u64().or_else(|| v.as_str()?.parse().ok())
}
impl Details {
    pub fn from_response(id: u64, json: &[u8]) -> io::Result<Self> {
        if json.len() > 1024 * 1024 {
            return Err(io::Error::other("Workshop response is too large"));
        }
        let v: Value = serde_json::from_slice(json).map_err(io::Error::other)?;
        let d = v
            .pointer("/response/publishedfiledetails/0")
            .ok_or_else(|| io::Error::other("No Workshop item in response"))?;
        Self::from_item(id, d)
    }
    fn from_item(id: u64, d: &Value) -> io::Result<Self> {
        if number(&d["result"]) != Some(1) || number(&d["publishedfileid"]) != Some(id) {
            return Err(io::Error::other("Workshop item unavailable or private"));
        }
        if number(&d["consumer_app_id"]) != Some(APP_ID) {
            return Err(io::Error::other(
                "This item does not belong to Wallpaper Engine",
            ));
        }
        let title = limited(d["title"].as_str(), 192);
        if title.trim().is_empty() {
            return Err(io::Error::other("Workshop returned an empty title"));
        }
        Ok(Self {
            id,
            title,
            preview: d["preview_url"]
                .as_str()
                .filter(|s| is_poster_url(s))
                .map(str::to_owned),
            creator: limited(d["creator"].as_str(), 32),
            bytes: number(&d["file_size"]),
            updated: d["time_updated"].as_i64(),
            subscriptions: number(&d["subscriptions"]),
            tags: d["tags"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|t| t["tag"].as_str())
                .take(30)
                .map(|s| limited(Some(s), 48))
                .collect(),
        })
    }
}
/// Fixed HTTPS destination, no cookies/tokens/user configuration, bounded time and response size.
pub fn lookup(id: u64) -> io::Result<Details> {
    let data = format!("itemcount=1&publishedfileids%5B0%5D={id}");
    Details::from_response(id, &post(ENDPOINT, &data)?)
}
fn post(endpoint: &str, data: &str) -> io::Result<Vec<u8>> {
    let out = Command::new(option_env!("MOSAIC_CURL").unwrap_or("curl"))
        .args([
            "--disable",
            "--silent",
            "--show-error",
            "--fail",
            "--proto",
            "=https",
            "--connect-timeout",
            "4",
            "--max-time",
            "12",
            "--max-filesize",
            "1048576",
            "--data",
            data,
            endpoint,
        ])
        .stdin(Stdio::null())
        .output()?;
    if !out.status.success() {
        return Err(io::Error::other(
            "Steam Web API unavailable; retry when online",
        ));
    }
    Ok(out.stdout)
}

const COLLECTION_ENDPOINT: &str =
    "https://api.steampowered.com/ISteamRemoteStorage/GetCollectionDetails/v1/";
pub const PAGE_SIZE: usize = 24;
pub fn collection_ids(id: u64, json: &[u8]) -> io::Result<Vec<u64>> {
    if json.len() > 1024 * 1024 {
        return Err(io::Error::other("Collection response is too large"));
    }
    let v: Value = serde_json::from_slice(json).map_err(io::Error::other)?;
    let v = v
        .pointer("/response/collectiondetails/0")
        .ok_or_else(|| io::Error::other("Not a public collection"))?;
    if number(&v["result"]) != Some(1) || number(&v["publishedfileid"]) != Some(id) {
        return Err(io::Error::other("Private or unavailable collection"));
    }
    let children = v["children"]
        .as_array()
        .ok_or_else(|| io::Error::other("No collection items"))?;
    let mut seen = std::collections::BTreeSet::new();
    Ok(children
        .iter()
        .filter_map(|v| number(&v["publishedfileid"]))
        .filter(|&id| id != 0 && seen.insert(id))
        .take(1024)
        .collect())
}
pub fn collection(id: u64, page: usize) -> io::Result<(Vec<Details>, usize)> {
    let ids = collection_ids(
        id,
        &post(
            COLLECTION_ENDPOINT,
            &format!("collectioncount=1&publishedfileids%5B0%5D={id}"),
        )?,
    )?;
    let start = page.saturating_mul(PAGE_SIZE).min(ids.len());
    let selected = &ids[start..(start + PAGE_SIZE).min(ids.len())];
    if selected.is_empty() {
        return Ok((Vec::new(), ids.len()));
    }
    let mut form = format!("itemcount={}", selected.len());
    for (n, id) in selected.iter().enumerate() {
        form.push_str(&format!("&publishedfileids%5B{n}%5D={id}"));
    }
    let v: Value = serde_json::from_slice(&post(ENDPOINT, &form)?).map_err(io::Error::other)?;
    let items = v
        .pointer("/response/publishedfiledetails")
        .and_then(Value::as_array)
        .ok_or_else(|| io::Error::other("No metadata for collection items"))?;
    let mut details = Vec::new();
    for id in selected {
        if let Some(row) = items
            .iter()
            .find(|r| number(&r["publishedfileid"]) == Some(*id))
            && let Ok(d) = Details::from_item(*id, row)
        {
            details.push(d);
        }
    }
    Ok((details, ids.len()))
}

/// Thumbnails are opt-in. Accept only Steam's known HTTPS UGC image hosts; no redirects.
pub fn is_poster_url(url: &str) -> bool {
    url.len() <= 2048
        && !url.contains(['\\', '#'])
        && url.bytes().all(|c| c.is_ascii_graphic())
        && [
            "https://images.steamusercontent.com/ugc/",
            "https://steamuserimages-a.akamaihd.net/ugc/",
            "https://images.akamai.steamusercontent.com/ugc/",
        ]
        .iter()
        .any(|base| url.strip_prefix(base).is_some_and(|s| !s.is_empty()))
}
pub fn poster_bytes(url: &str) -> io::Result<Vec<u8>> {
    if !is_poster_url(url) {
        return Err(io::Error::other("Unsupported Steam image host"));
    }
    let r = Command::new(option_env!("MOSAIC_CURL").unwrap_or("curl"))
        .args([
            "--disable",
            "--silent",
            "--show-error",
            "--fail",
            "--proto",
            "=https",
            "--connect-timeout",
            "4",
            "--max-time",
            "12",
            "--max-filesize",
            "2097152",
            "--",
            url,
        ])
        .stdin(Stdio::null())
        .output()?;
    if !r.status.success() || r.stdout.len() > 2 * 1024 * 1024 {
        return Err(io::Error::other("Image unavailable or too large"));
    }
    Ok(r.stdout)
}
