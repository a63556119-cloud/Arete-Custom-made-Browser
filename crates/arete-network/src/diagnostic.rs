//! Opt-in observations of the request actually sent. Never dump headers, URLs,
//! request bodies, certificate material or arbitrary error strings.
use super::*;
use reqwest::{
    blocking::Response,
    dns::{Addrs, Name, Resolve, Resolving},
    header::{CONTENT_ENCODING, CONTENT_LENGTH},
    tls::{TlsInfo, Version},
};
use std::sync::atomic::{AtomicU64, AtomicUsize};

#[derive(Clone)]
pub(super) struct Trace {
    id: u64,
    start: Instant,
    hop: Arc<AtomicUsize>,
}

impl Trace {
    pub fn new() -> Self {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        Self {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            start: Instant::now(),
            hop: Arc::new(AtomicUsize::new(0)),
        }
    }
    pub fn event(&self, msg: fmt::Arguments<'_>) {
        use std::io::Write;
        let _ = writeln!(
            std::io::stderr().lock(),
            "arete-net request={} hop={} elapsed_ms={} {}",
            self.id,
            self.hop.load(Ordering::Relaxed),
            self.start.elapsed().as_millis(),
            msg
        );
    }
    pub fn begin(&self, url: &Url, hop: usize) {
        self.hop.store(hop, Ordering::Relaxed);
        // One resolver per request keeps concurrent traces unambiguous. No out-of-band
        // lookups (in particular, no origin DNS lookups behind a system proxy).
        if let Some(ip) = url
            .host_str()
            .and_then(|h| h.trim_matches(['[', ']']).parse::<std::net::IpAddr>().ok())
        {
            self.event(format_args!("dns=literal ip={ip}"));
        }
        self.event(format_args!(
            "request scheme={} transport=pending",
            url.scheme()
        ));
    }
    pub fn client(&self) -> Result<Client, NetworkError> {
        if rustls::crypto::CryptoProvider::get_default().is_none() {
            // Reuse the existing ring provider for this optional diagnostic build.
            #[allow(deprecated)]
            let _ = rustls::crypto::ring::default_provider().install_default();
        }

        // reqwest's native backend does not expose the TLS version. Use its
        // platform-verified rustls backend only for an explicit diagnostic build.
        Client::builder()
            .user_agent(USER_AGENT)
            .redirect(reqwest::redirect::Policy::none())
            .referer(false)
            .dns_resolver(Arc::new(self.clone()))
            .tls_backend_rustls()
            .tls_info(true)
            .no_gzip()
            .no_brotli()
            .no_deflate()
            .build()
            .map_err(|e| NetworkError::Request(e.to_string()))
    }
    pub fn response(&self, r: &Response) {
        let tls = if r.url().scheme() != "https" {
            "n/a"
        } else {
            match r.extensions().get::<TlsInfo>().and_then(TlsInfo::version) {
                Some(Version::TLS_1_3) => "1.3",
                Some(Version::TLS_1_2) => "1.2",
                Some(Version::TLS_1_1) => "1.1",
                Some(Version::TLS_1_0) => "1.0",
                _ => "unavailable",
            }
        };
        let alpn = if tls == "n/a" {
            "n/a"
        } else if r.version() == reqwest::Version::HTTP_2 {
            "h2"
        } else {
            "unavailable"
        };
        self.event(format_args!(
            "tcp=connected peer={:?} tls={tls} alpn={alpn} http={:?} status={} content-encoding={}",
            r.remote_addr(),
            r.version(),
            r.status().as_u16(),
            encoding(r)
        ));
    }
}
impl Resolve for Trace {
    fn resolve(&self, name: Name) -> Resolving {
        let trace = self.clone();
        Box::pin(async move {
            let started = Instant::now();
            let addrs = tokio::net::lookup_host((name.as_str(), 0))
                .await
                .inspect_err(|_| trace.event(format_args!("dns=failed")))?;
            let addrs: Vec<_> = addrs.collect();
            trace.event(format_args!(
                "dns={:?} dns_ms={}",
                addrs.iter().map(|a| a.ip()).collect::<Vec<_>>(),
                started.elapsed().as_millis()
            ));
            Ok(Box::new(addrs.into_iter()) as Addrs)
        })
    }
}
fn encoding(r: &Response) -> &'static str {
    match r.headers().get(CONTENT_ENCODING).map(|h| h.as_bytes()) {
        Some(b"gzip") => "gzip",
        Some(b"br") => "br",
        Some(b"deflate") => "deflate",
        Some(b"identity") => "identity",
        Some(b"zstd") => "zstd",
        None => "absent",
        _ => "other",
    }
}
// The default automatic decoder strips the encoding before the caller sees it.
// Decode only after tracing, retaining the normal decompressed size limit.
pub(super) fn decode(mut r: Response) -> (reqwest::header::HeaderMap, Box<dyn Read>) {
    let kind = encoding(&r);
    let mut headers = std::mem::take(r.headers_mut());
    if matches!(kind, "gzip" | "br" | "deflate") {
        headers.remove(CONTENT_ENCODING);
        headers.remove(CONTENT_LENGTH);
    }
    let reader: Box<dyn Read> = match kind {
        "gzip" => Box::new(flate2::read::MultiGzDecoder::new(r)),
        "br" => Box::new(brotli::Decompressor::new(r, 8192)),
        "deflate" => Box::new(flate2::read::ZlibDecoder::new(r)),
        _ => Box::new(r),
    };
    (headers, reader)
}
