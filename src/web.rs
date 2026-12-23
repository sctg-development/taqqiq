//! Serves the single-page application, embedded in the executable at build time.

use rocket::{
    Route,
    fairing::AdHoc,
    get,
    http::{ContentType, Header, Status},
    routes,
};
use rust_embed::RustEmbed;
use std::{borrow::Cow, path::PathBuf};

/// Output of `npm run build`. In debug builds the files are read from disk, so a
/// front-end rebuild does not require recompiling the server.
#[derive(RustEmbed)]
#[folder = "web/dist"]
struct Assets;

/// Returns the application's routes.
pub fn routes() -> Vec<Route> {
    routes![page]
}

/// Serves a file, or the application itself for any other address: pages such as
/// `/composant` only exist in the browser, but must survive a reload.
///
/// The high rank lets every API route take precedence.
#[get("/<path..>", rank = 20)]
fn page(path: PathBuf) -> Result<(ContentType, Cow<'static, [u8]>), Status> {
    // An unknown API address must be an error, not a page the caller can't parse.
    if path.starts_with("api") {
        return Err(Status::NotFound);
    }
    let name = path.to_string_lossy();
    let (name, file) = match Assets::get(&name) {
        Some(file) => (name.into_owned(), file),
        None => ("index.html".to_owned(), Assets::get("index.html").ok_or(Status::NotFound)?),
    };
    let kind = name.rsplit('.').next().and_then(ContentType::from_extension).unwrap_or(ContentType::Binary);
    Ok((kind, file.data))
}

/// Adds a content security policy: even if ERP data contained a script, the
/// browser would refuse to run it. `blob:` is needed for product pictures, which
/// are downloaded with the session token before being displayed.
pub fn security_headers() -> AdHoc {
    AdHoc::on_response("Security headers", |_, response| Box::pin(async move {
        response.set_header(Header::new(
            "Content-Security-Policy",
            "default-src 'self'; img-src 'self' blob: data:; style-src 'self' 'unsafe-inline'; frame-ancestors 'none'",
        ));
        response.set_header(Header::new("Referrer-Policy", "same-origin"));
        // Business data must not remain in the cache of a shared computer.
        if response.content_type().is_some_and(|t| t.is_json() || t.is_csv()) {
            response.set_header(Header::new("Cache-Control", "no-store"));
        }
    }))
}
