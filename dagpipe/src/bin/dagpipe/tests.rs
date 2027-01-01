use crate::policy::{
    package_field, render_cargo_path, resolve_command, rewrite_table_engine_manifest,
    sdk_target_for, CommandId,
};
use crate::sha256::{hex, sha256_file, sha256_reader, Sha256};
use std::{
    env,
    fs::{self, File},
    path::{Path, PathBuf},
    process,
};

#[test]
fn resolves_cli_commands_from_table() {
    assert_eq!(resolve_command(&["--version"]), Some(CommandId::Version));
    assert_eq!(resolve_command(&["-V"]), Some(CommandId::Version));
    assert_eq!(resolve_command(&["--help"]), Some(CommandId::Help));
    assert_eq!(
        resolve_command(&["graph", "validate", "g.json"]),
        Some(CommandId::GraphValidate)
    );
    assert_eq!(
        resolve_command(&["install", "--source", "."]),
        Some(CommandId::InstallSource)
    );
    assert_eq!(resolve_command(&["graph", "validate"]), None);
    assert_eq!(resolve_command(&["unknown"]), None);
}

#[test]
fn rewrites_table_engine_path_for_standalone_sdk() {
    let manifest =
        "table_engine = { package = \"appsdk-table-engine\", version = \"0.2.0\", path = \"../table-engine\" }\n";
    let rewritten = rewrite_table_engine_manifest(manifest);
    assert!(rewritten.contains("path = \"vendor/table-engine\""));
    assert!(!rewritten.contains("../table-engine"));
    assert_eq!(rewrite_table_engine_manifest(&rewritten), rewritten);
}

#[test]
fn renders_native_and_cargo_paths() {
    assert_eq!(
        render_cargo_path(Path::new("/home/jane/.local/share/dagpipe/sdk"), false),
        "/home/jane/.local/share/dagpipe/sdk"
    );
    assert_eq!(
        render_cargo_path(
            Path::new(r"C:\Users\Jane Doe\AppData\Local\dagpipe\sdk"),
            true
        ),
        "C:/Users/Jane Doe/AppData/Local/dagpipe/sdk"
    );
}

#[test]
fn selects_platform_sdk_roots() {
    let home = Path::new("/home/jane");
    assert_eq!(
        sdk_target_for(home, None, false),
        PathBuf::from("/home/jane/.local/share/dagpipe/sdk")
    );
    assert_eq!(
        sdk_target_for(home, Some(Path::new("C:/Users/Jane/AppData/Local")), true),
        PathBuf::from("C:/Users/Jane/AppData/Local/dagpipe/sdk")
    );
    assert_eq!(
        sdk_target_for(home, None, true),
        PathBuf::from(r"/home/jane/AppData/Local/dagpipe/sdk")
    );
}

#[test]
fn reads_package_identity_fields() {
    let manifest = "[package]\nname = \"pipeline_runtime\"\nrepository = \"https://github.com/Jasonzhangf/appsdk\"\n\n[dependencies]\nname = \"ignored\"\n";
    assert_eq!(package_field(manifest, "name"), Some("pipeline_runtime"));
    assert_eq!(
        package_field(manifest, "repository"),
        Some("https://github.com/Jasonzhangf/appsdk")
    );
}

#[test]
fn computes_sha256_for_manifest_hashes() {
    let mut hasher = Sha256::new();
    hasher.update(b"abc");
    assert_eq!(
        hex(&hasher.finalize()),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );

    let mut hasher = Sha256::new();
    hasher.update(b"");
    assert_eq!(
        hex(&hasher.finalize()),
        "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
    );

    let mut hasher = Sha256::new();
    hasher.update(&[b'a'; 64]);
    assert_eq!(
        hex(&hasher.finalize()),
        "ffe054fe7ae0cb6dc65c3af9b61d5209f439851db43d0ba5997337df154668eb"
    );

    let mut hasher = Sha256::new();
    hasher.update(b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq");
    assert_eq!(
        hex(&hasher.finalize()),
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1"
    );
}

fn digest_chunks(chunks: &[&[u8]]) -> String {
    let mut hasher = Sha256::new();
    for chunk in chunks {
        hasher.update(chunk);
    }
    hex(&hasher.finalize())
}

#[test]
fn computes_sha256_across_update_boundaries() {
    assert_eq!(
        digest_chunks(&[b"a".as_slice(), b"bc".as_slice()]),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );

    let mut one_byte_chunks = Sha256::new();
    for _ in 0..64 {
        one_byte_chunks.update(b"a");
    }
    assert_eq!(
        hex(&one_byte_chunks.finalize()),
        "ffe054fe7ae0cb6dc65c3af9b61d5209f439851db43d0ba5997337df154668eb"
    );

    let bytes = [b'a'; 130];
    let mut multiple_blocks = Sha256::new();
    for chunk in bytes.chunks(63) {
        multiple_blocks.update(chunk);
    }
    assert_eq!(
        hex(&multiple_blocks.finalize()),
        "1e3c4f4750c8c29bbfa9ced317788176b156d342e57f7777f62fd7221a44312f"
    );
}

struct OneByteReader<R> {
    inner: R,
}

impl<R: std::io::Read> std::io::Read for OneByteReader<R> {
    fn read(&mut self, buffer: &mut [u8]) -> std::io::Result<usize> {
        if buffer.is_empty() {
            return Ok(0);
        }
        self.inner.read(&mut buffer[..1])
    }
}

#[test]
fn hashes_real_files_through_repeated_short_reads() {
    static NEXT_SHA_FILE: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);

    let path = env::temp_dir().join(format!(
        "dagpipe-sha256-{}-{}.tmp",
        process::id(),
        NEXT_SHA_FILE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    ));
    let contents = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
    fs::write(&path, contents).expect("write SHA fixture");
    let file = File::open(&path).expect("open SHA fixture");
    let digest = sha256_reader(OneByteReader { inner: file }).expect("hash short reads");
    let expected = "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1";
    assert_eq!(hex(&digest), expected);
    assert_eq!(sha256_file(&path).expect("hash fixture file"), expected);
    let _ = fs::remove_file(path);
}
