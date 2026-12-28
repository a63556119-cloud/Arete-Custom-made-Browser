//! Per-session cache for anonymous GET resources only. A fragment is local
//! navigation state, and never part of the HTTP request or its cache key.
use super::{Duration, FetchResponse, Instant, Url};
use std::collections::VecDeque;
use std::sync::Arc;

const MAX_ENTRIES: usize = 128;
const MAX_BYTES: usize = 32 * 1024 * 1024;
const MAX_ENTRY_BYTES: usize = 4 * 1024 * 1024;

#[derive(Default)]
pub(super) struct Cache {
    entries: VecDeque<Entry>,
    bytes: usize,
}

struct Entry {
    expires: Instant,
    partition: String,
    url: String,
    response: Arc<FetchResponse>,
    cost: usize,
}

fn key(url: &Url) -> &str {
    url.as_str().split('#').next().unwrap_or_default()
}

impl Cache {
    pub(super) fn lookup(
        &mut self,
        partition: &str,
        url: &Url,
        now: Instant,
    ) -> Option<Arc<FetchResponse>> {
        let url = key(url);
        let index = self
            .entries
            .iter()
            .rposition(|e| e.partition == partition && e.url == url)?;
        let hit = self.entries.remove(index)?;
        if hit.expires <= now {
            self.bytes -= hit.cost;
            return None;
        }
        let result = Arc::clone(&hit.response);
        self.entries.push_back(hit);
        Some(result)
    }

    pub(super) fn store(
        &mut self,
        partition: String,
        url: &Url,
        response: Arc<FetchResponse>,
        expires: Instant,
        now: Instant,
    ) {
        let url = key(url);
        let cost = response.body.len()
            + response.requested_url.len()
            + response.final_url.len()
            + url.len()
            + partition.len()
            + response
                .headers
                .iter()
                .map(|(k, v)| k.len() + v.len())
                .sum::<usize>();
        if expires <= now || cost > MAX_BYTES {
            return;
        }
        // Concurrent requests may complete in either order. Keep one entry
        // for the key and evict expired entries before evicting live ones.
        self.entries.retain(|e| {
            let keep = e.expires > now && (e.partition != partition || e.url != url);
            if !keep {
                self.bytes -= e.cost;
            }
            keep
        });
        while self.entries.len() >= MAX_ENTRIES || self.bytes + cost > MAX_BYTES {
            let Some(old) = self.entries.pop_front() else {
                return;
            };
            self.bytes -= old.cost;
        }
        self.bytes += cost;
        self.entries.push_back(Entry {
            expires,
            partition,
            url: url.to_owned(),
            response,
            cost,
        });
    }
}

fn seconds(input: &str) -> Option<u64> {
    let input = input.trim();
    if input.is_empty() || !input.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    input.parse().ok()
}

/// Err on the side of fetching again if the policy is ambiguous. Accept-Encoding
/// is stable within this session. Other Vary dimensions are not represented.
pub(super) fn lifetime(response: &FetchResponse) -> Option<Duration> {
    if response.status != 200 || response.body.len() > MAX_ENTRY_BYTES {
        return None;
    }
    let mut age = None;
    let mut max_age = None;
    for (name, value) in &response.headers {
        match name.as_str() {
            "set-cookie" | "content-range" => return None,
            "vary"
                if !value
                    .split(',')
                    .all(|v| v.trim().eq_ignore_ascii_case("accept-encoding")) =>
            {
                return None;
            }
            "age" if age.is_some() => return None,
            "age" => age = Some(seconds(value)?),
            "cache-control" => {
                for field in value.split(',') {
                    let (key, raw) = field.split_once('=').unwrap_or((field, ""));
                    match key.trim().to_ascii_lowercase().as_str() {
                        "no-store" | "no-cache" | "private" => return None,
                        "max-age" if max_age.is_some() => return None,
                        "max-age" => {
                            let v = raw.trim();
                            let n = v
                                .strip_prefix('"')
                                .and_then(|s| s.strip_suffix('"'))
                                .unwrap_or(v);
                            max_age = Some(seconds(n)?);
                        }
                        _ => {}
                    }
                }
            }
            _ => {}
        }
    }
    let remaining = max_age?.saturating_sub(age.unwrap_or(0));
    (remaining > 0).then(|| Duration::from_secs(remaining.min(3600)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn resource() -> FetchResponse {
        FetchResponse {
            requested_url: "https://example.org/a".into(),
            final_url: "https://example.org/a".into(),
            status: 200,
            headers: vec![
                ("cache-control".into(), r#"public, MAX-age = "90""#.into()),
                ("age".into(), "5".into()),
                ("vary".into(), "Accept-Encoding".into()),
            ],
            body: vec![1, 2, 3],
        }
    }

    #[test]
    fn repeated_header_fields_cannot_override_cache_restrictions() {
        assert_eq!(lifetime(&resource()), Some(Duration::from_secs(85)));
        for (field, value) in [
            ("cache-control", "Private = \"x\""),
            ("cache-control", "no-cache"),
            ("cache-control", "max-age=90"),
            ("cache-control", "no-store"),
            ("age", "0"),
            ("vary", "Cookie"),
            ("set-cookie", "session=abc"),
            ("content-range", "bytes 0-2/10"),
        ] {
            let mut response = resource();
            response.headers.push((field.into(), value.into()));
            assert_eq!(lifetime(&response), None, "{field}: {value}");
        }
    }

    #[test]
    fn cache_partitions_recency_and_exact_expiry() {
        let mut c = Cache::default();
        let now = Instant::now();
        let expiry = now + Duration::from_secs(1);
        let url = |i| Url::parse(&format!("https://example.org/{i}")).unwrap();
        let insert = |cache: &mut Cache, i| {
            cache.store("a".into(), &url(i), Arc::new(resource()), expiry, now)
        };
        for i in 0..MAX_ENTRIES {
            insert(&mut c, i);
        }
        assert!(c.lookup("b", &url(0), now).is_none());
        assert!(c.lookup("a", &url(0), now).is_some());
        insert(&mut c, MAX_ENTRIES);
        assert!(c.lookup("a", &url(1), now).is_none());
        assert!(c.lookup("a", &url(0), now).is_some());
        let size = c.bytes;
        insert(&mut c, MAX_ENTRIES);
        assert_eq!(c.bytes, size);
        assert!(c.lookup("a", &url(0), expiry).is_none());
        assert_eq!(c.entries.len(), MAX_ENTRIES - 1);
    }
}
