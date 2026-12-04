//! The compiled-component cache, with `XDG_CACHE_HOME` in a temp dir.

use std::path::PathBuf;

use super::super::cache::{Lookup, load_component};
use super::super::runtime::engine;
use super::util::*;
use crate::test_util::build_plugin;

fn cached_components(cache_home: &std::path::Path) -> anyhow::Result<Vec<PathBuf>> {
    let dir = cache_home.join("zi/plugins");
    Ok(std::fs::read_dir(dir)?
        .map(|entry| entry.map(|entry| entry.path()))
        .collect::<Result<_, _>>()?)
}

#[tokio::test]
#[cfg_attr(test, mutants::skip)]
async fn compiled_components_are_cached() -> anyhow::Result<()> {
    let cache_home = tempfile::tempdir()?;
    std::env::set_var("XDG_CACHE_HOME", cache_home.path());
    let plugins = tempfile::tempdir()?;
    let wasm_path = plugins.path().join("example.wasm");
    std::fs::write(&wasm_path, build_plugin("example")?)?;

    let (_, lookup) = load_component(engine(), &wasm_path)?;
    assert_eq!(lookup, Lookup::Miss);
    let [cwasm] = &cached_components(cache_home.path())?[..] else {
        panic!("expected one cached component");
    };
    assert_eq!(cwasm.extension(), Some("cwasm".as_ref()));
    let compiled = std::fs::read(cwasm)?;

    let (component, lookup) = load_component(engine(), &wasm_path)?;
    assert_eq!(lookup, Lookup::Hit);
    with_editor(async |client| {
        let mut store = store(&client);
        let plugin = instantiate_component(&mut store, &component).await?;
        assert_eq!(plugin.zi_api_dependency().call_get_name(&mut store).await?, "example");
        Ok(())
    })
    .await?;
    drop(component);

    std::fs::write(cwasm, b"not a compiled component")?;
    let (_, lookup) = load_component(engine(), &wasm_path)?;
    assert_eq!(lookup, Lookup::Invalid);
    assert_eq!(cached_components(cache_home.path())?, std::slice::from_ref(cwasm));
    assert_eq!(std::fs::read(cwasm)?, compiled);

    let (_, lookup) = load_component(engine(), &wasm_path)?;
    assert_eq!(lookup, Lookup::Hit);
    Ok(())
}
