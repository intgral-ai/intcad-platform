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
use solidcraft_doc::render_resources::HdrId;

/// The most a supplied catalog may be, before parsing or copying it.
pub const MAX_CATALOG_BYTES: u64 = 16 * 1024 * 1024;

/// A catalog a provider supplies instead of the public catalog of that kind.
#[derive(Clone, Debug)]
pub enum CatalogPayload {
    /// Catalog bytes and the SHA-256 they were verified against.
    Bytes { bytes: Arc<[u8]>, sha256: String },
    /// An explicit catalog file path (never joined to anything) and its expected SHA-256.
    /// The engine reads the bounded file itself before accepting it.
    VerifiedPath { path: String, sha256: String },
}

impl CatalogPayload {
    /// Bytes whose SHA-256 is computed here, for a provider that has no separate manifest.
    pub fn bytes(bytes: impl Into<Vec<u8>>) -> Self {
        let bytes = bytes.into();
        let sha256 = HdrId::of(&bytes).to_string();
        Self::Bytes { bytes: bytes.into(), sha256 }
    }

    /// An explicit path the provider already selected, with the digest it expects.
    pub fn verified_path(path: impl Into<String>, sha256: impl Into<String>) -> Self {
        Self::VerifiedPath { path: path.into(), sha256: sha256.into() }
    }
}

/// The bytes for one catalog asset key, such as `HDR-001` or `SURF-001/base_color`.
#[derive(Clone, Debug)]
pub struct AssetPayload {
    pub bytes: Arc<[u8]>,
}

impl AssetPayload {
    pub fn new(bytes: impl Into<Vec<u8>>) -> Self {
        Self { bytes: bytes.into().into() }
    }
}

/// A host's authored render-library source.
///
/// Implementations are immutable for a session's life and shared through `Arc`. A missing
/// catalog (`Ok(None)`) falls back to the public catalog of that kind; an invalid supplied
/// payload (`Err` or a payload that fails engine validation) refuses the command and is never
/// replaced by the fallback.
pub trait RenderProvider: Send + Sync {
    /// `kind`'s catalog, or `None` to use the public catalog of that kind.
    fn catalog(&self, kind: &str) -> Result<Option<CatalogPayload>, String>;

    /// The bytes for the catalog `key`, or `None` when this provider does not supply it.
    /// `key` is an opaque catalog key, never a filesystem path.
    fn asset(&self, key: &str) -> Result<Option<AssetPayload>, String>;

    /// Whether [`Self::asset`] would return bytes, for command metadata that must not load
    /// or copy them. Defaults to asking [`Self::asset`].
    fn has_asset(&self, key: &str) -> bool {
        matches!(self.asset(key), Ok(Some(_)))
    }
}

/// Parsed catalogs owned by one session. It is never process-global, so a provider's data
/// cannot leak into another session.
pub(crate) type CatalogCache = Mutex<BTreeMap<&'static str, Result<Arc<Vec<Value>>, String>>>;

pub(crate) fn empty_catalogs() -> Arc<CatalogCache> {
    Arc::new(Mutex::new(BTreeMap::new()))
}
