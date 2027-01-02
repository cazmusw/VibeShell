use super::*;
fn https_origin(url: &str) -> bool {
    url.strip_prefix("https://")
        .and_then(|u| u.split_once('/'))
        .is_some_and(|(host, path)| {
            matches!(
                host,
                "api.github.com"
                    | "github.com"
                    | "data.services.jetbrains.com"
                    | "download.jetbrains.com"
                    | "download-cdn.jetbrains.com"
            ) && !path.is_empty()
                && path
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"-._/=&?".contains(&b) || b == b'+')
                && !path.split('/').any(|p| matches!(p, "." | ".."))
        })
}
pub(super) struct Response {
    pub(super) body: String,
    pub(super) code: u16,
    pub(super) remaining: String,
    pub(super) effective: String,
}
pub(super) fn fetch(url: &str, c: &AtomicBool) -> Result<Response> {
    // Constructed from constants and checked tag/title components only. No
    // credentials/.curlrc, no cross-scheme redirects, no header/debug logs.
    if !https_origin(url) {
        return Err("unsupported HTTPS provider".into());
    }
    let mut next = url.to_owned();
    let deadline = std::time::Instant::now() + Duration::from_secs(22);
    for hop in 0..=4 {
        running(c)?;
        let remaining_time = deadline.saturating_duration_since(std::time::Instant::now());
        if remaining_time.is_zero() {
            return Err("curl: timed out".into());
        }
        let s = command::run_cancel(
            "curl",
            &[
                "--disable",
                "--silent",
                "--show-error",
                "--proto",
                "=https",
                "--proto-redir",
                "=https",
                "--connect-timeout",
                "7",
                "--max-time",
                "18",
                "--max-filesize",
                "2097152",
                "--user-agent",
                "Mosaic-Updater/0.1",
                "--write-out",
                "
%{http_code}\t%header{x-ratelimit-remaining}\t%{redirect_url}",
                "--",
                &next,
            ],
            None,
            remaining_time,
            c,
        )?;
        let (body, tail) = s.rsplit_once('\n').ok_or("invalid provider response")?;
        let fields = tail.split('\t').collect::<Vec<_>>();
        if fields.len() != 3 || body.len() > 2 * 1024 * 1024 {
            return Err("invalid provider response".into());
        }
        let code = fields[0].parse().map_err(|_| "invalid provider status")?;
        if matches!(code, 301 | 302 | 303 | 307 | 308) {
            let redirect = fields[2];
            if hop == 4 || !https_origin(redirect) {
                return Err("unapproved provider redirect".into());
            }
            next = redirect.into();
            continue;
        }
        return Ok(Response {
            body: body.into(),
            code,
            remaining: fields[1].trim().into(),
            effective: next,
        });
    }
    Err("too many redirects".into())
}
pub(super) fn ok(r: Response) -> Result<String> {
    if r.code == 200 {
        Ok(r.body)
    } else {
        Err(format!("release provider: HTTP {}", r.code))
    }
}
