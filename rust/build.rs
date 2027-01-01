use std::{
    env,
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
};

fn copy_dir_recursive(src: &Path, dst: &Path) {
    fs::create_dir_all(dst).expect("create OUT_DIR asset directory");
    for entry in fs::read_dir(src).expect("read asset directory") {
        let entry = entry.expect("read asset entry");
        let file_type = entry.file_type().expect("stat asset entry");
        let src_path = entry.path();
        let dst_path = dst.join(entry.file_name());
        if file_type.is_dir() {
            copy_dir_recursive(&src_path, &dst_path);
        } else {
            fs::copy(&src_path, &dst_path).expect("copy asset into OUT_DIR");
        }
    }
}

fn copy_file(src: &Path, dst: &Path) {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).expect("create OUT_DIR asset parent");
    }
    fs::copy(src, dst).expect("copy asset file into OUT_DIR");
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let version_path = manifest_dir.join("release-version");
    let mut version = String::new();
    File::open(&version_path)
        .and_then(|mut file| file.read_to_string(&mut version))
        .expect("read rust/release-version");
    let version = version.trim();
    assert!(
        version.split('.').count() == 3
            && version
                .split('.')
                .all(|part| !part.is_empty() && part.bytes().all(|b| b.is_ascii_digit()))
            && version.split('.').nth(2).unwrap_or("").len() == 4,
        "release-version must be semver-style with a four-digit patch: {version}"
    );
    println!("cargo:rustc-env=APPSDK_VERSION={version}");
    println!("cargo:rerun-if-changed=release-version");

    // Prefer repo-root single-source files when building inside the workspace;
    // fall back to bundled `rust/assets/` when packaged standalone.
    let bundled_root = manifest_dir.join("assets");
    let out_assets = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR")).join("assets");
    let workspace_root = manifest_dir
        .parent()
        .filter(|root| root.join("docs/dagpipe/manifest.json").is_file());
    let src_root = workspace_root.unwrap_or(&bundled_root);

    let single_files = [
        "templates/minimal/AGENTS.md",
        "templates/minimal/src/skeleton/README.md",
        "templates/minimal/src/operators/README.md",
        "templates/minimal/src/config/README.md",
        "memory/index.md",
        "contracts/dagpipe/fix-lifecycle.graph.json",
        "contracts/dagpipe/notification.graph.json",
        "contracts/project.schema.json",
        "docs/dagpipe/manifest.json",
    ];

    for rel in single_files {
        let src = src_root.join(rel);
        let fallback = bundled_root.join(rel);
        let chosen = if src.is_file() { src } else { fallback };
        println!("cargo:rerun-if-changed={}", chosen.display());
        copy_file(&chosen, &out_assets.join(rel));
    }

    // Stage all graph files referenced by the manifest (or present in assets/docs/dagpipe).
    let docs_dagpipe = if src_root.join("docs/dagpipe").is_dir() {
        src_root.join("docs/dagpipe")
    } else {
        bundled_root.join("docs/dagpipe")
    };
    println!("cargo:rerun-if-changed={}", docs_dagpipe.display());
    copy_dir_recursive(&docs_dagpipe, &out_assets.join("docs/dagpipe"));
}
