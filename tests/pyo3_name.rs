//! PyO3 extension and workspace-library regressions (#1091 and #2176).
//!
//! `#[pyfunction] fn slug` also defines a module called `slug`, so with the crate's library named
//! `slug` too, rustdoc's doctest build passes `--extern slug` and the unqualified `wrap_pyfunction!`
//! is ambiguous (`error[E0659]`). `cargo build` and `cargo test --lib` pass, which is why it only
//! shows up here.

mod common;

use std::path::{Path, PathBuf};
use std::process::Command;

use rust_anything::bridge::{self, Kind};
use rust_anything::process;

fn project(name: &str, files: &[(&str, &str)]) -> PathBuf {
    let root = std::env::temp_dir().join(format!(
        "rust-anything-pyo3-name-{name}-{}",
        std::process::id()
    ));
    let _ = std::fs::remove_dir_all(&root);
    for (path, text) in files {
        let path = root.join(path);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, text).unwrap();
    }
    root
}

fn port(dir: &Path, text: &str) {
    std::fs::write(dir.join("src/port.rs"), text).unwrap();
}

fn bridged(root: &Path, name: &str) -> PathBuf {
    let dir = root.join("rust").join(name);
    bridge::bridge(&bridge::Options {
        root,
        unit: &format!("{name}.py"),
        kind: Some(Kind::Pyo3),
        out: Some(dir.clone()),
        name: Some(name.to_string()),
        force: false,
        keep: Vec::new(),
        lang: None,
        batch: Vec::new(),
        as_json: Vec::new(),
        allocator: Default::default(),
    })
    .unwrap();
    dir
}

#[test]
fn a_crate_named_like_its_export_still_passes_cargo_test() {
    let Some(_python) = common::python() else {
        return;
    };
    let root = project(
        "slug",
        &[
            (
                "pyproject.toml",
                "[project]\nname = \"slug\"\nversion = \"0.1.0\"\n",
            ),
            (
                "slug.py",
                "def slug(s: str) -> str:\n    return s.lower()\n",
            ),
        ],
    );
    let dir = bridged(&root, "slug");
    port(
        &dir,
        "pub fn slug(s: String) -> Result<String, String> {\n    Ok(s.to_lowercase())\n}\n",
    );
    bridge::refresh(&dir).unwrap();

    let lib = std::fs::read_to_string(dir.join("src/lib.rs")).unwrap();
    assert!(
        lib.contains("wrap_pyfunction!(crate::slug_py, m)"),
        "the registration is qualified: {lib}"
    );

    // The check that fails without the qualification: rustdoc builds the doctest with `--extern slug`.
    let test = Command::new("cargo")
        .args(["test", "--features", "python-module"])
        .current_dir(&dir)
        .output()
        .unwrap();
    let out = format!(
        "{}{}",
        String::from_utf8_lossy(&test.stdout),
        String::from_utf8_lossy(&test.stderr)
    );
    assert!(!out.contains("E0659"), "{out}");
    assert!(test.status.success(), "{out}");
    let _ = std::fs::remove_dir_all(&root);
}

#[test]
fn workspace_libraries_link_and_the_front_unit_builds_as_a_python_extension() {
    let Some(python) = common::python() else {
        return;
    };
    let root = project(
        "workspace",
        &[
            (
                "Cargo.toml",
                "[workspace]\nresolver = \"3\"\nmembers = [\"rust/leaf\", \"rust/front\"]\n",
            ),
            (
                "pyproject.toml",
                "[project]\nname = \"app\"\nversion = \"0.1.0\"\n",
            ),
            (
                "leaf.py",
                "def upper(x: str) -> str:\n    return x.upper()\n",
            ),
            (
                "front.py",
                "def shout(x: str) -> str:\n    return x.upper()\n",
            ),
        ],
    );
    let leaf = bridged(&root, "leaf");
    let front = bridged(&root, "front");
    port(
        &leaf,
        "pub fn upper(x: String) -> Result<String, String> { Ok(x.to_uppercase()) }\n",
    );
    port(
        &front,
        "pub fn shout(x: String) -> Result<String, String> { leaf::port::upper(x) }\n",
    );
    let cargo = front.join("Cargo.toml");
    let manifest = std::fs::read_to_string(&cargo).unwrap()
        + "\n[dependencies.leaf]\npath = \"../leaf\"\ndefault-features = false\n";
    std::fs::write(cargo, manifest).unwrap();
    bridge::refresh(&leaf).unwrap();
    bridge::refresh(&front).unwrap();

    // Detect feature unification even on linkers that discard the duplicate initializer.
    let tests = front.join("tests");
    std::fs::create_dir_all(&tests).unwrap();
    std::fs::write(
        tests.join("workspace.rs"),
        r#"#[test]
fn front_uses_leaf_as_a_library() {
    const { assert!(!cfg!(feature = "python-module")) };
    assert_eq!(front::port::shout("hi".into()).unwrap(), "HI");
}
"#,
    )
    .unwrap();
    let workspace = process::output(
        Command::new("cargo")
            .args(["test", "--workspace"])
            .current_dir(&root)
            .env("CARGO_INCREMENTAL", "0")
            .env("CARGO_PROFILE_TEST_CODEGEN_UNITS", "1"),
        process::TESTS,
    )
    .unwrap();
    assert!(
        workspace.status.success(),
        "{}{}",
        String::from_utf8_lossy(&workspace.stdout),
        String::from_utf8_lossy(&workspace.stderr)
    );

    let package = rust_anything::harness::build(&front).unwrap();
    let import = process::output(
        Command::new(python)
            .args([
                "-c",
                "from _native import shout; assert shout('hi') == 'HI'",
            ])
            .current_dir(package),
        process::QUICK,
    )
    .unwrap();
    assert!(
        import.status.success(),
        "{}",
        String::from_utf8_lossy(&import.stderr)
    );
    let _ = std::fs::remove_dir_all(root);
}
