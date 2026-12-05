use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Instant;

use sha2::{Digest, Sha256};
use wasmtime::Engine;
use wasmtime::component::Component;
use zi::dirs;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Lookup {
    Hit,
    Miss,
    Invalid,
}

pub(super) fn load_component(engine: &Engine, path: &Path) -> anyhow::Result<(Component, Lookup)> {
    let start = Instant::now();
    let wasm = std::fs::read(path)?;
    let cache_path = cache_path(engine, &wasm);

    let (component, lookup) = match read_cache(engine, &cache_path) {
        Ok(Some(component)) => (component, Lookup::Hit),
        Ok(None) => (compile_and_cache(engine, &wasm, &cache_path)?, Lookup::Miss),
        Err(err) => {
            tracing::warn!(
                path = %cache_path.display(),
                error = &*err,
                "couldn't load cached plugin component, compiling it"
            );
            (compile_and_cache(engine, &wasm, &cache_path)?, Lookup::Invalid)
        }
    };

    tracing::debug!(
        target: zi::STARTUP_TARGET,
        path = %path.display(),
        cache = ?lookup,
        elapsed = ?start.elapsed(),
        "loaded plugin component"
    );
    Ok((component, lookup))
}

fn cache_path(engine: &Engine, wasm: &[u8]) -> PathBuf {
    let digest = hex::encode(Sha256::digest(wasm));
    let mut hasher = DefaultHasher::new();
    engine.precompile_compatibility_hash().hash(&mut hasher);
    let engine_hash = hasher.finish();
    dirs::cache().join("plugins").join(format!("{digest}-{engine_hash:016x}.cwasm"))
}

fn read_cache(engine: &Engine, cache_path: &Path) -> wasmtime::Result<Option<Component>> {
    if !cache_path.is_file() {
        return Ok(None);
    }
    // SAFETY: the file is in zi's own cache directory, written by `Component::serialize` under a
    // key that includes the engine's precompile compatibility hash.
    unsafe { Component::deserialize_file(engine, cache_path) }.map(Some)
}

fn compile_and_cache(engine: &Engine, wasm: &[u8], cache_path: &Path) -> anyhow::Result<Component> {
    let component = Component::new(engine, wasm)?;
    match component.serialize() {
        Ok(bytes) => {
            if let Err(err) = write_atomic(cache_path, &bytes) {
                tracing::warn!(
                    path = %cache_path.display(),
                    error = &err as &dyn std::error::Error,
                    "couldn't write plugin component cache"
                );
            }
        }
        Err(err) => tracing::warn!(error = &*err, "couldn't serialize plugin component"),
    }
    Ok(component)
}

fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let dir = path.parent().expect("cache path has a parent");
    std::fs::create_dir_all(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(bytes)?;
    file.persist(path)?;
    Ok(())
}
