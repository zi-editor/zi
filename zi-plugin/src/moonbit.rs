use std::collections::BTreeMap;
use std::path::Path;
use std::process::Command;

use anyhow::{Context as _, bail};
use wit_bindgen_core::Files;
use wit_component::StringEncoding;
use wit_parser::{Resolve, WorldId};

use crate::process::run;
use crate::{PluginName, WIT, WORLD};

pub(crate) const MODULE_FILE: &str = "moon.mod";

const GEN_DIR: &str = "gen";

/// Where the bindings the plugin doesn't implement go: zi's imports and the entry package.
const BINDINGS_DIR: &str = "zi";

// wit-bindgen's packages disable 44 (inline wasm); its signatures return `Result`, which 78 flags.
const GENERATED_WARNINGS: (&str, &str) = ("warnings = \"-44\"", "warnings = \"-44-78\"");

pub(crate) fn module_name(project: &Path) -> anyhow::Result<PluginName> {
    let path = project.join(MODULE_FILE);
    let module = std::fs::read_to_string(&path)
        .with_context(|| format!("failed to read `{}`", path.display()))?;
    for line in module.lines() {
        let Some((key, value)) = line.split_once('=') else { continue };
        if key.trim() != "name" {
            continue;
        }
        let Some(name) = value.trim().strip_prefix('"').and_then(|v| v.strip_suffix('"')) else {
            bail!("`{}` has a name that is not a string: {}", path.display(), value.trim());
        };
        return name.parse();
    }
    bail!("`{}` has no module name", path.display())
}

fn resolve() -> anyhow::Result<(Resolve, WorldId)> {
    let mut resolve = Resolve::default();
    let package = resolve.push_str("zi.wit", WIT)?;
    let world = resolve.select_world(&[package], Some(WORLD))?;
    Ok((resolve, world))
}

/// Where a package wit-bindgen generates at `dir` goes in the project: each package the plugin
/// implements at the top, the rest under [`BINDINGS_DIR`].
fn package_dir(dir: &str) -> anyhow::Result<String> {
    if let Some(export) = dir.strip_prefix("gen/interface/zi/api/") {
        Ok(export.to_owned())
    } else if let Some(import) = dir.strip_prefix("interface/zi/api/") {
        Ok(format!("{BINDINGS_DIR}/{import}"))
    } else if dir == format!("world/{WORLD}") {
        Ok(format!("{BINDINGS_DIR}/world"))
    } else if dir == GEN_DIR {
        Ok(format!("{BINDINGS_DIR}/{GEN_DIR}"))
    } else {
        bail!("wit-bindgen generated an unexpected package `{dir}`")
    }
}

/// Moves a generated file to its package's place, rewriting the imports of a `moon.pkg` to match.
fn relocate(name: &PluginName, path: &str, contents: &[u8]) -> anyhow::Result<(String, Vec<u8>)> {
    if path == MODULE_FILE {
        return Ok((path.to_owned(), contents.to_owned()));
    }
    let (dir, file) = path.rsplit_once('/').context("generated file outside a package")?;
    let dest = format!("{}/{file}", package_dir(dir)?);
    if file != "moon.pkg" {
        return Ok((dest, contents.to_owned()));
    }
    let prefix = format!("\"{name}/");
    let pkg = std::str::from_utf8(contents)?
        .lines()
        .map(|line| {
            let import = line.trim_start();
            match import.strip_prefix(&prefix).and_then(|rest| rest.split_once('"')) {
                Some((dir, rest)) => {
                    let indent = &line[..line.len() - import.len()];
                    Ok(format!("{indent}{prefix}{}\"{rest}\n", package_dir(dir)?))
                }
                None => Ok(format!("{line}\n")),
            }
        })
        .collect::<anyhow::Result<String>>()?;
    Ok((dest, pkg.into_bytes()))
}

fn generate(name: &PluginName, ignore_stub: bool) -> anyhow::Result<BTreeMap<String, Vec<u8>>> {
    let (mut resolve, world) = resolve()?;
    let opts = wit_bindgen_moonbit::Opts {
        derive: wit_bindgen_moonbit::DeriveOpts { derive_error: true, ..Default::default() },
        ignore_stub,
        gen_dir: GEN_DIR.to_owned(),
        project_name: Some(name.as_str().to_owned()),
        ..Default::default()
    };
    let mut files = Files::default();
    opts.build().generate(&mut resolve, world, &mut files)?;
    files
        .iter()
        // The READMEs are the WIT's docs on its interfaces, for zi's authors.
        .filter(|(path, _)| !path.ends_with("/README.md"))
        .map(|(path, contents)| relocate(name, path, contents))
        .collect()
}

/// Writes the bindings. `moon.mod` and the `moon.pkg` of each package the plugin implements are
/// the plugin's own: they are written only when missing. The rest go under [`BINDINGS_DIR`] and
/// beside the plugin's code, as `top.mbt` and `ffi.mbt`.
pub(crate) fn types(project: &Path) -> anyhow::Result<()> {
    let name = module_name(project)?;
    let generated = generate(&name, true)?;
    for (path, contents) in generate(&name, false)? {
        let dest = project.join(&path);
        let contents = if generated.contains_key(&path) {
            if path.ends_with("moon.pkg") {
                let (from, to) = GENERATED_WARNINGS;
                String::from_utf8(contents)?.replace(from, to).into_bytes()
            } else {
                contents
            }
        } else if dest.exists() {
            continue;
        } else {
            contents
        };
        if std::fs::read(&dest).is_ok_and(|old| old == contents) {
            continue;
        }
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent)?;
        }
        std::fs::write(&dest, contents)
            .with_context(|| format!("failed to write `{}`", dest.display()))?;
    }
    Ok(())
}

/// Builds the plugin's core module and embeds zi's WIT in it, ready to encode as a component.
pub(crate) fn build(project: &Path) -> anyhow::Result<Vec<u8>> {
    let target_dir = std::path::absolute(project)?.join("_build");
    run(Command::new("moon")
        .args(["build", "--target", "wasm", "--release", "--target-dir"])
        .arg(&target_dir)
        .current_dir(project))?;
    let path =
        target_dir.join(format!("wasm/release/build/{BINDINGS_DIR}/{GEN_DIR}/{GEN_DIR}.wasm"));
    let mut module =
        std::fs::read(&path).with_context(|| format!("failed to read `{}`", path.display()))?;
    let (resolve, world) = resolve()?;
    wit_component::embed_component_metadata(
        &mut module,
        &resolve,
        world,
        StringEncoding::UTF16,
        false,
    )?;
    Ok(module)
}
