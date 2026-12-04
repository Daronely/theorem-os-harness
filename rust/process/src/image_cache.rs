use napi::{Error, Result};
use napi_derive::napi;
use serde_json::Value;
use theoremos_lean::image_cache::Cache;

#[napi]
pub struct ProofImageCache(Cache);
#[napi]
impl ProofImageCache {
    #[napi]
    pub fn read(&self, fingerprint: String) -> Option<Value> {
        self.0.read(&fingerprint)
    }
    #[napi]
    pub fn image_path(&self, entry: Value) -> Result<String> {
        self.0
            .image_path(&entry)
            .map(|p| p.to_string_lossy().into_owned())
            .map_err(Error::from_reason)
    }
    #[napi]
    pub fn create_image_path(&self, fingerprint: String) -> Result<String> {
        self.0
            .create_image_path(&fingerprint)
            .map(|p| p.to_string_lossy().into_owned())
            .map_err(Error::from_reason)
    }
    #[napi]
    pub fn publish(&self, entry: Value) -> Result<()> {
        self.0.publish(&entry).map_err(Error::from_reason)
    }
    #[napi]
    pub fn invalidate(&self, fingerprint: String) -> Result<()> {
        self.0.invalidate(&fingerprint).map_err(Error::from_reason)
    }
}
#[napi]
pub fn open_proof_image_cache(root: String) -> Result<ProofImageCache> {
    Cache::open(root.as_ref())
        .map(ProofImageCache)
        .map_err(Error::from_reason)
}

#[napi]
pub fn read_proof_image_seed(
    path: String,
    helper_digest: String,
    config: Value,
    contents: String,
) -> Result<Option<Value>> {
    theoremos_lean::image::seed::read(path.as_ref(), &helper_digest, &config, &contents)
        .map_err(Error::from_reason)
}

#[napi]
pub fn proof_image_content_digest(files: Vec<Value>) -> Result<String> {
    theoremos_lean::image::content_digest(&files).map_err(Error::from_reason)
}
