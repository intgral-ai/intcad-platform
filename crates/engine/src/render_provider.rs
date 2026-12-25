//! The host's authored render-library source, attached to a [session](crate::Session) at
//! construction.
//!
//! The engine ships the public catalog metadata and no binary texture/HDR assets. A host that
//! has an authored render pack attaches an immutable [`RenderProvider`]: `Session::default`
//! has none, and no process-global source exists. The engine validates every supplied catalog
//! and asset, never joins an asset key to a filesystem path, and never treats a compiled
//! feature as proof that resources are available.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

use serde_json::Value;

/// The most a supplied catalog may be, before parsing or copying it.
pub const MAX_CATALOG_BYTES: u64 = 16 * 1024 * 1024;

/// A host's authored render-library source.
///
/// Implementations are immutable for a session's life and shared through `Arc`. Catalogues and
/// assets are embedded, statically borrowed bytes: the engine can check admission and digests
/// before it copies or parses anything. A missing catalog (`Ok(None)`) falls back to the public
/// catalog of that kind; an invalid supplied payload (`Err` or a payload that fails engine
/// validation) refuses the command and is never replaced by the fallback.
pub trait RenderProvider: Send + Sync {
    /// `kind`'s embedded catalog bytes and the independently supplied SHA-256 expected for
    /// them, or `None` to use the public catalog of that kind. The engine checks the size and
    /// digest before parsing or copying. This is a catalog kind, never a filesystem path.
    fn catalog(&self, kind: &str) -> Result<Option<(&'static [u8], &'static str)>, String>;

    /// Embedded bytes for catalog `key`, or `None` when this provider does not supply it.
    /// `key` is an opaque catalog key, never a filesystem path.
    fn asset(&self, key: &str) -> Result<Option<&'static [u8]>, String>;

    /// Whether [`Self::asset`] would return bytes, by key only.
    ///
    /// This must be cheap: no loading, copying, hashing or decoding of asset bytes. The engine
    /// uses it to advertise mapped variants and to refuse a binding before reading a request.
    fn has_asset(&self, key: &str) -> bool;
}

/// Parsed catalogs owned by one session. It is never process-global, so a provider's data
/// cannot leak into another session.
pub(crate) type CatalogCache = Mutex<BTreeMap<&'static str, Result<Arc<Vec<Value>>, String>>>;

pub(crate) fn empty_catalogs() -> Arc<CatalogCache> {
    Arc::new(Mutex::new(BTreeMap::new()))
}
