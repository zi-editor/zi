use std::path::Path;

use super::{FileType, FileTypeError, FileTypes};

fn detect(file_types: &FileTypes, path: &str) -> FileType {
    file_types.detect(Path::new(path))
}

#[test]
fn builtin() {
    let file_types = FileTypes::default();
    for (path, expected) in [
        ("src/main.rs", filetype!(rust)),
        ("Makefile", filetype!(make)),
        ("CMakeLists.txt", filetype!(cmake)),
        ("notes.txt", filetype!(text)),
        ("Dockerfile.dev", filetype!(dockerfile)),
        (".bashrc", filetype!(bash)),
        ("main.C", filetype!(cpp)),
        ("main.c", filetype!(c)),
        ("noextension", filetype!(text)),
    ] {
        assert_eq!(detect(&file_types, path), expected, "{path}");
    }
}

#[test]
fn add_overrides_and_extends() {
    let mut file_types = FileTypes::default();
    let gleam = FileType::from_name("gleam");
    file_types.add(gleam, &["gleam"], &["gleam.toml"], &[]).unwrap();
    file_types.add(filetype!(cpp), &["h"], &[], &[]).unwrap();

    assert_eq!(detect(&file_types, "src/app.gleam"), gleam);
    assert_eq!(detect(&file_types, "gleam.toml"), gleam, "a file name wins over its extension");
    assert_eq!(detect(&file_types, "other.toml"), filetype!(toml));
    assert_eq!(detect(&file_types, "foo.h"), filetype!(cpp));
    assert_eq!(detect(&file_types, "foo.c"), filetype!(c), "c keeps its other extensions");
}

#[test]
fn add_strips_leading_dot() {
    let mut file_types = FileTypes::default();
    let ft = FileType::from_name("zitest");
    file_types.add(ft, &[".zt", "zu"], &[], &[]).unwrap();
    assert_eq!(detect(&file_types, "a.zt"), ft);
    assert_eq!(detect(&file_types, "a.zu"), ft);
}

#[test]
fn add_rejects_invalid_and_adds_nothing() {
    let mut file_types = FileTypes::default();
    let ft = FileType::from_name("zitest");
    for (extensions, filenames, err) in [
        (&["zt", "d.zt"][..], &[][..], FileTypeError::InvalidExtension("d.zt".into())),
        (&["zt", ".d.zt"], &[], FileTypeError::InvalidExtension(".d.zt".into())),
        (&["zt", ""], &[], FileTypeError::InvalidExtension("".into())),
        (&["zt", "."], &[], FileTypeError::InvalidExtension(".".into())),
        (&["zt", "a/b"], &[], FileTypeError::InvalidExtension("a/b".into())),
        (&["zt"], &["dir/Ztfile"], FileTypeError::InvalidFilename("dir/Ztfile".into())),
        (&["zt"], &[".."], FileTypeError::InvalidFilename("..".into())),
        (&["zt"], &[""], FileTypeError::InvalidFilename("".into())),
    ] {
        assert_eq!(file_types.add(ft, extensions, filenames, &[]), Err(err));
        assert_eq!(detect(&file_types, "a.zt"), filetype!(text));
    }
    for pattern in ["", "zt[", "{zt"] {
        let Err(FileTypeError::InvalidPattern { pattern: rejected, reason }) =
            file_types.add(ft, &["zt"], &[], &["*.zu", pattern])
        else {
            panic!("`{pattern}` should be rejected");
        };
        assert_eq!(&*rejected, pattern);
        assert_eq!(reason.is_none(), pattern.is_empty());
        assert_eq!(detect(&file_types, "a.zu"), filetype!(text));
        assert_eq!(detect(&file_types, "a.zt"), filetype!(text));
    }
}

#[test]
fn patterns() {
    let mut file_types = FileTypes::default();
    let workflow = FileType::from_name("workflow");
    let env = FileType::from_name("env");
    file_types.add(workflow, &[], &[], &["**/.github/workflows/*.yml"]).unwrap();
    file_types.add(env, &[], &[], &[".env.*", "*.rs.*"]).unwrap();

    for (path, expected) in [
        ("Dockerfile.dev", filetype!(dockerfile)),
        ("dir/Containerfile.prod", filetype!(dockerfile)),
        ("Dockerfile", filetype!(dockerfile)),
        ("/repo/.github/workflows/ci.yml", workflow),
        ("/repo/.github/workflows/nested/ci.yml", filetype!(yaml)),
        ("/repo/ci.yml", filetype!(yaml)),
        (".env.local", env),
        ("src/.env.local", env),
        ("main.rs.orig", env),
        // An exact file name wins over a pattern.
        ("dir/.env", filetype!(text)),
    ] {
        assert_eq!(detect(&file_types, path), expected, "{path}");
    }

    // The last pattern to match wins, and adding a pattern again moves it last.
    file_types.add(filetype!(rust), &[], &[], &["*.rs.*"]).unwrap();
    assert_eq!(detect(&file_types, "main.rs.orig"), filetype!(rust));
    file_types.add(env, &[], &[], &["*.rs.*"]).unwrap();
    assert_eq!(detect(&file_types, "main.rs.orig"), env);
    // A file name still wins over a later pattern.
    file_types.add(env, &[], &[], &["Make*"]).unwrap();
    assert_eq!(detect(&file_types, "Makefile"), filetype!(make));
}
