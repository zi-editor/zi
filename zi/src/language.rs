use std::collections::{BTreeMap, HashMap};
use std::fmt;
use std::path::Path;
use std::sync::OnceLock;

use anyhow::bail;
use ustr::{Ustr, ustr};

use crate::{LanguageServiceConfig, Result};

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct FileType(Ustr);

impl fmt::Display for FileType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl fmt::Debug for FileType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{self}")
    }
}

#[doc(hidden)]
pub struct KnownFileTypes {
    pub text: FileType,
    pub gqlt: FileType,
    pub javascript: FileType,
    pub typescript: FileType,
    pub c: FileType,
    pub rust: FileType,
    pub fsharp: FileType,
    pub go: FileType,
    pub haskell: FileType,
    pub toml: FileType,
    pub json: FileType,
    pub picker: FileType,
    pub explorer: FileType,
    pub zig: FileType,
    pub python: FileType,
    pub yaml: FileType,
    pub nix: FileType,
    pub bash: FileType,
    pub c_sharp: FileType,
    pub cmake: FileType,
    pub cpp: FileType,
    pub css: FileType,
    pub dart: FileType,
    pub diff: FileType,
    pub dockerfile: FileType,
    pub elixir: FileType,
    pub graphql: FileType,
    pub groovy: FileType,
    pub html: FileType,
    pub ini: FileType,
    pub java: FileType,
    pub kotlin: FileType,
    pub lua: FileType,
    pub make: FileType,
    pub markdown: FileType,
    pub objc: FileType,
    pub ocaml: FileType,
    pub perl: FileType,
    pub php: FileType,
    pub powershell: FileType,
    pub proto: FileType,
    pub r: FileType,
    pub ruby: FileType,
    pub scala: FileType,
    pub sql: FileType,
    pub svelte: FileType,
    pub swift: FileType,
    pub tsx: FileType,
    pub vue: FileType,
    pub xml: FileType,
}

fn ft(ft: &str) -> FileType {
    FileType(ustr(ft))
}

#[macro_export]
macro_rules! filetype {
    ($ft:ident) => {
        $crate::FileType::known().$ft
    };
}

impl FileType {
    #[doc(hidden)]
    pub fn known() -> &'static KnownFileTypes {
        static KNOWN_FILE_TYPES: OnceLock<KnownFileTypes> = OnceLock::new();
        KNOWN_FILE_TYPES.get_or_init(|| KnownFileTypes {
            text: ft("text"),
            gqlt: ft("gqlt"),
            javascript: ft("javascript"),
            typescript: ft("typescript"),
            c: ft("c"),
            rust: ft("rust"),
            fsharp: ft("fsharp"),
            go: ft("go"),
            haskell: ft("haskell"),
            toml: ft("toml"),
            json: ft("json"),
            zig: ft("zig"),
            picker: ft("picker"),
            explorer: ft("explorer"),
            python: ft("python"),
            yaml: ft("yaml"),
            nix: ft("nix"),
            bash: ft("bash"),
            c_sharp: ft("c_sharp"),
            cmake: ft("cmake"),
            cpp: ft("cpp"),
            css: ft("css"),
            dart: ft("dart"),
            diff: ft("diff"),
            dockerfile: ft("dockerfile"),
            elixir: ft("elixir"),
            graphql: ft("graphql"),
            groovy: ft("groovy"),
            html: ft("html"),
            ini: ft("ini"),
            java: ft("java"),
            kotlin: ft("kotlin"),
            lua: ft("lua"),
            make: ft("make"),
            markdown: ft("markdown"),
            objc: ft("objc"),
            ocaml: ft("ocaml"),
            perl: ft("perl"),
            php: ft("php"),
            powershell: ft("powershell"),
            proto: ft("proto"),
            r: ft("r"),
            ruby: ft("ruby"),
            scala: ft("scala"),
            sql: ft("sql"),
            svelte: ft("svelte"),
            swift: ft("swift"),
            tsx: ft("tsx"),
            vue: ft("vue"),
            xml: ft("xml"),
        })
    }

    pub fn from_name(name: &str) -> Self {
        ft(name)
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl AsRef<Path> for FileType {
    #[inline]
    fn as_ref(&self) -> &Path {
        self.as_str().as_ref()
    }
}

/// Maps file extensions and file names to file types.
#[derive(Debug, Clone)]
pub struct FileTypes {
    extensions: HashMap<Box<str>, FileType>,
    filenames: HashMap<Box<str>, FileType>,
    /// In the order they were added; the last match wins.
    patterns: Vec<(Pattern, FileType)>,
}

#[derive(Debug, Clone)]
struct Pattern {
    source: Box<str>,
    matcher: globset::GlobMatcher,
    /// Match against the whole path rather than the file name, as the pattern contains a `/`.
    whole_path: bool,
}

impl Pattern {
    fn new(source: &str) -> Result<Self, FileTypeError> {
        let invalid = |reason| FileTypeError::InvalidPattern { pattern: source.into(), reason };
        if source.is_empty() {
            return Err(invalid(None));
        }
        let glob = globset::GlobBuilder::new(source)
            .literal_separator(true)
            .build()
            .map_err(|err| invalid(Some(err)))?;
        Ok(Self {
            source: source.into(),
            matcher: glob.compile_matcher(),
            whole_path: source.contains('/'),
        })
    }

    fn is_match(&self, path: &Path, filename: &str) -> bool {
        if self.whole_path { self.matcher.is_match(path) } else { self.matcher.is_match(filename) }
    }
}

impl Default for FileTypes {
    /// The file types zi detects without any configuration.
    fn default() -> Self {
        let mut fts =
            Self { extensions: HashMap::new(), filenames: HashMap::new(), patterns: Vec::new() };
        fts.builtin("bash").extensions(&["bash", "sh"]).filenames(&[
            ".bash_profile",
            ".bashrc",
            ".profile",
        ]);
        fts.builtin("c").extensions(&["c", "h"]);
        fts.builtin("cpp").extensions(&["C", "cc", "cpp", "cxx", "hh", "hpp", "hxx"]);
        fts.builtin("cmake").extensions(&["cmake"]).filenames(&["CMakeLists.txt"]);
        fts.builtin("c_sharp").extensions(&["cs"]);
        fts.builtin("css").extensions(&["css"]);
        fts.builtin("dart").extensions(&["dart"]);
        fts.builtin("diff").extensions(&["diff", "patch"]);
        fts.builtin("dockerfile")
            .extensions(&["dockerfile", "containerfile"])
            .filenames(&["Containerfile", "Dockerfile"])
            .patterns(&["Containerfile.*", "Dockerfile.*"]);
        fts.builtin("elixir").extensions(&["ex", "exs"]);
        fts.builtin("fsharp").extensions(&["fs", "fsi", "fsx"]);
        fts.builtin("go").extensions(&["go"]);
        fts.builtin("graphql").extensions(&["gql", "graphql", "graphqls"]);
        fts.builtin("groovy").extensions(&["gradle", "groovy"]);
        fts.builtin("gqlt").extensions(&["gqlt"]);
        fts.builtin("haskell").extensions(&["hs"]);
        fts.builtin("html").extensions(&["htm", "html"]);
        fts.builtin("ini").extensions(&["ini"]);
        fts.builtin("java").extensions(&["java"]);
        fts.builtin("javascript").extensions(&["cjs", "js", "jsx", "mjs"]);
        fts.builtin("json").extensions(&["json"]);
        fts.builtin("kotlin").extensions(&["kt", "kts"]);
        fts.builtin("lua").extensions(&["lua"]);
        fts.builtin("make").extensions(&["mk"]).filenames(&["GNUmakefile", "Makefile", "makefile"]);
        fts.builtin("objc").extensions(&["m"]);
        fts.builtin("markdown").extensions(&["markdown", "md"]);
        fts.builtin("nix").extensions(&["nix"]);
        fts.builtin("ocaml").extensions(&["ml"]);
        fts.builtin("perl").extensions(&["pl", "pm"]);
        fts.builtin("php").extensions(&["php"]);
        fts.builtin("proto").extensions(&["proto"]);
        fts.builtin("powershell").extensions(&["ps1", "psd1", "psm1"]);
        fts.builtin("python").extensions(&["py", "pyi"]);
        fts.builtin("r").extensions(&["R", "r"]);
        fts.builtin("ruby").extensions(&["rb"]).filenames(&["Gemfile", "Rakefile"]);
        fts.builtin("rust").extensions(&["rs"]);
        fts.builtin("scala").extensions(&["scala", "sc"]);
        fts.builtin("sql").extensions(&["sql"]);
        fts.builtin("svelte").extensions(&["svelte"]);
        fts.builtin("swift").extensions(&["swift"]);
        fts.builtin("toml").extensions(&["toml"]);
        fts.builtin("typescript").extensions(&["cts", "mts", "ts"]);
        fts.builtin("tsx").extensions(&["tsx"]);
        fts.builtin("vue").extensions(&["vue"]);
        fts.builtin("xml").extensions(&["xml", "xsd", "xsl", "xslt"]);
        fts.builtin("yaml").extensions(&["yaml", "yml"]);
        fts.builtin("zig").extensions(&["zig"]);
        fts
    }
}

/// Adds a built-in file type's mappings to [`FileTypes`].
struct Builtin<'a> {
    file_types: &'a mut FileTypes,
    ft: FileType,
}

impl Builtin<'_> {
    fn extensions(self, extensions: &[&str]) -> Self {
        self.file_types.add(self.ft, extensions, &[], &[]).expect("invalid built-in extension");
        self
    }

    fn filenames(self, filenames: &[&str]) -> Self {
        self.file_types.add(self.ft, &[], filenames, &[]).expect("invalid built-in file name");
        self
    }

    fn patterns(self, patterns: &[&str]) -> Self {
        self.file_types.add(self.ft, &[], &[], patterns).expect("invalid built-in pattern");
        self
    }
}

impl FileTypes {
    fn builtin(&mut self, name: &str) -> Builtin<'_> {
        Builtin { file_types: self, ft: FileType::from_name(name) }
    }

    /// The file type of `path`: by file name, then by pattern, then by extension, otherwise
    /// `text`.
    pub fn detect(&self, path: &Path) -> FileType {
        if let Some(filename) = path.file_name().and_then(|name| name.to_str()) {
            if let Some(&ft) = self.filenames.get(filename) {
                return ft;
            }
            if let Some(&(_, ft)) =
                self.patterns.iter().rev().find(|(pattern, _)| pattern.is_match(path, filename))
            {
                return ft;
            }
        }

        path.extension()
            .and_then(|ext| ext.to_str())
            .and_then(|ext| self.extensions.get(ext))
            .copied()
            .unwrap_or(filetype!(text))
    }

    /// Detect files with any of `extensions`, `filenames` or `patterns` as `ft`.
    ///
    /// An extension may start with a `.`: `.rs` and `rs` are the same. A pattern is a glob,
    /// matched against the file name, or against the whole path if it contains a `/`, so
    /// `Dockerfile.*` or `**/.github/workflows/*.yml`. `*` doesn't match a `/`; `**` does.
    ///
    /// Replaces any earlier mapping of the same extension, file name or pattern. Adds nothing if
    /// any of them is invalid.
    pub fn add(
        &mut self,
        ft: FileType,
        extensions: &[&str],
        filenames: &[&str],
        patterns: &[&str],
    ) -> Result<(), FileTypeError> {
        let extensions = extensions
            .iter()
            .map(|&ext| {
                let normalized = ext.strip_prefix('.').unwrap_or(ext);
                if normalized.is_empty()
                    || normalized.contains('.')
                    || normalized.chars().any(std::path::is_separator)
                {
                    return Err(FileTypeError::InvalidExtension(ext.into()));
                }
                Ok(normalized)
            })
            .collect::<Result<Vec<_>, _>>()?;
        if let Some(&name) = filenames.iter().find(|name| {
            matches!(**name, "" | "." | "..") || name.chars().any(std::path::is_separator)
        }) {
            return Err(FileTypeError::InvalidFilename(name.into()));
        }
        let patterns =
            patterns.iter().map(|&pattern| Pattern::new(pattern)).collect::<Result<Vec<_>, _>>()?;

        self.extensions.extend(extensions.into_iter().map(|ext| (ext.into(), ft)));
        self.filenames.extend(filenames.iter().map(|&name| (name.into(), ft)));
        for pattern in patterns {
            self.patterns.retain(|(existing, _)| existing.source != pattern.source);
            self.patterns.push((pattern, ft));
        }
        Ok(())
    }
}

/// Why [`FileTypes::add`] rejected a mapping.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileTypeError {
    /// Without its leading `.`, the extension is empty or contains a `.` or a path separator.
    InvalidExtension(Box<str>),
    /// The file name is empty, `.`, `..`, or contains a path separator.
    InvalidFilename(Box<str>),
    /// The pattern is empty (no `reason`) or not a valid glob.
    InvalidPattern { pattern: Box<str>, reason: Option<globset::Error> },
}

impl fmt::Display for FileTypeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            FileTypeError::InvalidExtension(ext) => {
                write!(f, "invalid extension `{ext}`: give one extension, such as `rs`, not a path")
            }
            FileTypeError::InvalidFilename(name) => {
                write!(f, "invalid file name `{name}`: give a file name, not a path")
            }
            FileTypeError::InvalidPattern { pattern, reason: _ } => {
                write!(f, "invalid pattern `{pattern}`")
            }
        }
    }
}

impl std::error::Error for FileTypeError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            FileTypeError::InvalidExtension(_) | FileTypeError::InvalidFilename(_) => None,
            FileTypeError::InvalidPattern { reason, .. } => {
                reason.as_ref().map(|err| err as &(dyn std::error::Error + 'static))
            }
        }
    }
}

#[derive(Debug, Copy, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct LanguageServiceId(Ustr);

impl From<&str> for LanguageServiceId {
    fn from(id: &str) -> Self {
        Self(ustr(id))
    }
}

impl LanguageServiceId {
    pub fn new(id: impl Into<Ustr>) -> Self {
        Self(id.into())
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }
}

impl fmt::Display for LanguageServiceId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

#[derive(Default)]
pub struct Config {
    pub languages: BTreeMap<FileType, LanguageConfig>,
    pub(crate) file_types: FileTypes,
    pub(crate) language_services:
        BTreeMap<LanguageServiceId, Box<dyn LanguageServiceConfig + Send>>,
}

impl Config {
    pub fn new(
        languages: BTreeMap<FileType, LanguageConfig>,
        language_servers: BTreeMap<LanguageServiceId, Box<dyn LanguageServiceConfig + Send>>,
    ) -> Result<Self> {
        for (lang, config) in &languages {
            for server in &*config.language_services {
                if !language_servers.contains_key(server) {
                    bail!("language server `{server}` for language `{lang}` is not defined")
                }
            }
        }

        Ok(Self {
            languages,
            file_types: FileTypes::default(),
            language_services: language_servers,
        })
    }

    pub fn add_language(
        &mut self,
        file_type: impl Into<FileType>,
        config: LanguageConfig,
    ) -> &mut Self {
        self.languages.insert(file_type.into(), config);
        self
    }

    pub fn file_types(&self) -> &FileTypes {
        &self.file_types
    }

    pub fn has_language_service(&self, id: LanguageServiceId) -> bool {
        self.language_services.contains_key(&id)
    }

    pub fn language_service_config(
        &self,
        id: LanguageServiceId,
    ) -> Option<&(dyn LanguageServiceConfig + Send)> {
        self.language_services.get(&id).map(|config| &**config)
    }

    pub fn add_language_service(
        &mut self,
        id: impl Into<LanguageServiceId>,
        config: impl LanguageServiceConfig + Send + 'static,
    ) -> &mut Self {
        self.language_services.insert(id.into(), Box::new(config));
        self
    }
}

#[derive(Debug, Default)]
pub struct LanguageConfig {
    pub language_services: Box<[LanguageServiceId]>,
}

impl LanguageConfig {
    pub fn new(language_servers: impl IntoIterator<Item = LanguageServiceId>) -> Self {
        Self { language_services: language_servers.into_iter().collect() }
    }
}

#[cfg(test)]
mod tests;
