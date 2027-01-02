#[allow(dead_code)]
#[path = "../../src/config/ontology.rs"]
mod config_ontology;
mod config {
    pub(crate) use crate::config_ontology as ontology;
}
#[path = "../../src/skeleton/cargo_meta.rs"]
mod skeleton_cargo_meta;
#[path = "../../src/skeleton/git.rs"]
mod skeleton_git;
mod skeleton {
    pub(crate) use crate::skeleton_cargo_meta as cargo_meta;
    pub(crate) use crate::skeleton_git as git;
}
#[path = "../../src/operators/facts/mod.rs"]
mod facts;
mod operators {
    pub(crate) use crate::facts;
    pub(crate) use crate::netlist;
}
#[path = "../../src/operators/gate/mod.rs"]
mod gate;
#[path = "../../src/operators/netlist/mod.rs"]
mod netlist;
#[path = "../../src/operators/table/mod.rs"]
mod table;

mod gate_tests;
mod netlist_tests;
mod placeholder_tests;
mod table_tests;

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};

static COUNTER: AtomicU64 = AtomicU64::new(0);

pub(crate) struct TempDir(PathBuf);

impl TempDir {
    pub(crate) fn new(label: &str) -> Self {
        let id = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir =
            std::env::temp_dir().join(format!("appsdk-ngt-{label}-{}-{id}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    pub(crate) fn path(&self) -> &Path {
        &self.0
    }

    pub(crate) fn write(&self, rel: &str, content: &str) -> PathBuf {
        let p = self.0.join(rel);
        if let Some(parent) = p.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(&p, content).expect("write file");
        p
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub(crate) fn init_git(dir: &Path) {
    for args in [
        &["init", "-q"][..],
        &["config", "user.email", "test@appsdk.invalid"],
        &["config", "user.name", "AppSDK Test"],
        &["config", "commit.gpgsign", "false"],
    ] {
        let st = Command::new("git")
            .args(args)
            .current_dir(dir)
            .status()
            .expect("git init");
        assert!(st.success(), "git {args:?} failed");
    }
}

pub(crate) fn write_exec(path: &Path, body: &str) {
    if let Some(p) = path.parent() {
        fs::create_dir_all(p).expect("mkdir");
    }
    fs::write(path, body).expect("write script");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let mut perms = fs::metadata(path).expect("meta").permissions();
        perms.set_mode(0o755);
        fs::set_permissions(path, perms).expect("chmod");
    }
}
