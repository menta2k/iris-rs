//! Serve the embedded Vue SPA (built into the binary with the `embed-ui`
//! feature) for any path the API router did not handle.
//!
//! The router mounts [`static_handler`] as its `fallback`, so `/health`,
//! `/openapi.json` and everything under `/api/v1` keep their own routes; only
//! the remaining paths reach here. A request for a concrete file (a path whose
//! last segment has an extension, e.g. `/assets/index-abc123.js`) serves that
//! embedded file or `404`s if it is missing; any other path is treated as a
//! client-side route and served `index.html`, so the SPA's router can take over.
//!
//! [`resolve`] (the path → lookup decision) is plain logic with no dependency on
//! the embed machinery, so it is unit-tested in ordinary (feature-off) CI.

/// What an incoming request path maps to in the embedded asset set.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Lookup {
    /// Serve exactly this embedded file key (or 404 if it is absent).
    File(String),
    /// A client-side route: serve `index.html` so the SPA router handles it.
    Spa,
}

/// Decide how to serve `path` (the request URI path, with leading `/`).
///
/// A trailing segment containing a `.` is taken to be a real asset request; an
/// empty path or an extensionless path is a client-side route.
pub(crate) fn resolve(path: &str) -> Lookup {
    let p = path.trim_start_matches('/');
    if p.is_empty() {
        return Lookup::File("index.html".to_string());
    }
    let last = p.rsplit('/').next().unwrap_or(p);
    if last.contains('.') {
        Lookup::File(p.to_string())
    } else {
        Lookup::Spa
    }
}

#[cfg(feature = "embed-ui")]
mod embed {
    use super::{resolve, Lookup};
    use axum::http::{header, StatusCode, Uri};
    use axum::response::{IntoResponse, Response};
    use rust_embed::RustEmbed;

    /// The built SPA bundle. In release builds the files are embedded in the
    /// binary; in debug builds rust-embed reads them from disk at runtime.
    #[derive(RustEmbed)]
    #[folder = "../../frontend/dist/"]
    struct Assets;

    fn serve(key: &str) -> Option<Response> {
        let asset = Assets::get(key)?;
        // Hashed bundles under `assets/` are content-addressed, so cache them
        // hard; everything else (index.html, favicon) must revalidate.
        let cache = if key.starts_with("assets/") {
            "public, max-age=31536000, immutable"
        } else {
            "no-cache"
        };
        Some(
            (
                [
                    (header::CONTENT_TYPE, asset.metadata.mimetype()),
                    (header::CACHE_CONTROL, cache),
                ],
                asset.data.into_owned(),
            )
                .into_response(),
        )
    }

    /// Router fallback: serve the embedded SPA for any non-API path. A concrete
    /// asset that is missing is a genuine 404; a client-side route is served the
    /// `index.html` shell so the SPA router can take over.
    pub async fn static_handler(uri: Uri) -> Response {
        let key = match resolve(uri.path()) {
            Lookup::File(k) => k,
            Lookup::Spa => "index.html".to_string(),
        };
        serve(&key).unwrap_or_else(|| StatusCode::NOT_FOUND.into_response())
    }
}

#[cfg(feature = "embed-ui")]
pub use embed::static_handler;

#[cfg(test)]
mod tests {
    use super::{resolve, Lookup};

    #[test]
    fn root_serves_index() {
        assert_eq!(resolve("/"), Lookup::File("index.html".into()));
    }

    #[test]
    fn empty_path_serves_index() {
        assert_eq!(resolve(""), Lookup::File("index.html".into()));
    }

    #[test]
    fn concrete_asset_is_a_file_lookup() {
        assert_eq!(
            resolve("/assets/index-abc123.js"),
            Lookup::File("assets/index-abc123.js".into())
        );
        assert_eq!(resolve("/favicon.ico"), Lookup::File("favicon.ico".into()));
    }

    #[test]
    fn client_route_falls_back_to_spa() {
        assert_eq!(resolve("/dashboard"), Lookup::Spa);
        assert_eq!(resolve("/dashboard/listeners"), Lookup::Spa);
    }
}
