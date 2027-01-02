use crate::config::FORBIDDEN_LAYER_DIRS;
use crate::skeleton::project::DIRECTORY_KEYS;
use serde_json::Value;
use std::path::{Path, PathBuf};

pub(super) fn validate(
    root: &Path,
    config: &Value,
    observation: Option<&Path>,
) -> Result<(), String> {
    let resolve = |path: &std::path::Path| {
        path.canonicalize()
            .map_err(|error| format!("PROJECT_LAYOUT_RESOLVE_FAILED: {}: {error}", path.display()))
    };
    let project_root = resolve(root)?;
    let mut source_roots = std::collections::BTreeSet::new();
    for (key, validated) in DIRECTORY_KEYS
        .into_iter()
        .map(|key| (key, None))
        .chain(observation.map(|path| ("observation", Some(path))))
    {
        let declared = root.join(config[key].as_str().ok_or("PROJECT_CONFIG_MISSING_FIELD")?);
        let resolved = validated.map_or_else(|| resolve(&declared), |path| Ok(path.to_owned()))?;
        // A project root can itself have several spellings, e.g. /var and /private/var.
        let declared_root = declared
            .ancestors()
            .filter(|p| !p.as_os_str().is_empty())
            .filter(|p| p.canonicalize().is_ok_and(|dir| dir == project_root))
            .last();
        for (path, boundary) in [
            (declared.as_path(), declared_root),
            (resolved.as_path(), Some(project_root.as_path())),
        ] {
            if let Some(parent) = path.parent() {
                source_roots.insert(parent.to_owned());
            }
            let Some(base) = boundary.filter(|base| path.starts_with(base)) else {
                continue;
            };
            for ancestor in path.ancestors().take_while(|p| *p != base) {
                if is_forbidden_component(ancestor)?
                    && !declared_observation(ancestor, observation)?
                {
                    return Err(forbidden_layer(ancestor));
                }
            }
        }
    }
    validate_sibling_layers(&source_roots, observation)
}

fn validate_sibling_layers(
    source_roots: &std::collections::BTreeSet<PathBuf>,
    observation: Option<&Path>,
) -> Result<(), String> {
    let forbidden = source_roots
        .iter()
        .flat_map(|source_root| {
            FORBIDDEN_LAYER_DIRS
                .iter()
                .map(move |name| source_root.join(name))
        })
        .filter(|path| path.is_dir())
        .map(|path| declared_observation(&path, observation).map(|allowed| (path, allowed)))
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .find_map(|(path, allowed)| (!allowed).then_some(path));
    if let Some(path) = forbidden {
        return Err(forbidden_layer(&path));
    }
    Ok(())
}

#[cfg(unix)]
fn is_distinct_hardlinked_symlink(
    path: &std::path::Path,
    component: &std::ffi::OsStr,
    name: &str,
    ino: u64,
) -> Result<bool, String> {
    use std::os::unix::fs::DirEntryExt;
    let error = |e| format!("PROJECT_LAYOUT_RESOLVE_FAILED: {}: {e}", path.display());
    let parent = path.parent().ok_or("PROJECT_LAYOUT_PARENT_MISSING")?;
    let mut names = Vec::new();
    for entry in std::fs::read_dir(parent).map_err(error)? {
        let entry = entry.map_err(error)?;
        if entry.ino() == ino {
            names.push(entry.file_name());
        }
    }
    let spelling = |part: &std::ffi::OsStr| {
        names.iter().position(|n| n == part).or_else(|| {
            let query = part.to_str()?;
            names.iter().position(|n| {
                n.to_str()
                    .is_some_and(|s| caseless::canonical_caseless_match_str(s, query))
            })
        })
    };
    Ok(matches!(
        (spelling(component), spelling(std::ffi::OsStr::new(name))),
        (Some(a), Some(b)) if a != b
    ))
}

fn matches_forbidden_alias(
    path: &std::path::Path,
    candidate: &std::path::Path,
    component: &std::ffi::OsStr,
    name: &str,
) -> Result<bool, String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        let error = |e| format!("PROJECT_LAYOUT_RESOLVE_FAILED: {}: {e}", path.display());
        let actual = path.symlink_metadata().map_err(error)?;
        let banned = candidate.symlink_metadata().map_err(error)?;
        if (actual.dev(), actual.ino()) != (banned.dev(), banned.ino()) {
            return Ok(false);
        }
        // A hard-linked symlink can have multiple independent names in this directory.
        if actual.is_symlink()
            && actual.nlink() > 1
            && is_distinct_hardlinked_symlink(path, component, name, actual.ino())?
        {
            return Ok(false);
        }
        Ok(true)
    }
    #[cfg(not(unix))]
    {
        let _path_identity = (path, candidate);
        Ok(component.eq_ignore_ascii_case(std::ffi::OsStr::new(name)))
    }
}

fn is_forbidden_component(path: &std::path::Path) -> Result<bool, String> {
    let Some(component) = path.file_name() else {
        return Ok(false);
    };
    for name in FORBIDDEN_LAYER_DIRS {
        if path.ends_with(name) {
            return Ok(true);
        }
        let candidate = path.with_file_name(name);
        if candidate.is_dir() && matches_forbidden_alias(path, &candidate, component, name)? {
            return Ok(true);
        }
    }
    Ok(false)
}

// The only role/name compatibility is an explicit observation boundary at adapters.
// All other forbidden layer names remain forbidden.
fn declared_observation(
    path: &std::path::Path,
    observation: Option<&std::path::Path>,
) -> Result<bool, String> {
    let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("");
    let role =
        pipeline_runtime::operators::lut::lookup_value(&[("adapters", "observation")], &name)
            .map_err(|error| error.to_string())?;
    Ok(role == Some("observation")
        && observation.is_some()
        && path
            .symlink_metadata()
            .is_ok_and(|metadata| metadata.is_dir())
        && path.canonicalize().ok().as_deref() == observation)
}

fn forbidden_layer(path: &std::path::Path) -> String {
    format!(
        "FORBIDDEN_LAYER_DIR: {} violates skeleton/operators/config layout",
        path.display()
    )
}

/// Optional typed IO observation role; never inferred from names or prose.
pub(crate) fn observation_root(root: &Path, config: &Value) -> Result<Option<PathBuf>, String> {
    config.get("observation").map(|value| {
        let invalid = || "PROJECT_OBSERVATION_INVALID: expected a distinct, project-relative observation directory without aliases".to_string();
        let relative = value.as_str().filter(|s| !s.trim().is_empty()).ok_or_else(invalid)?;
        // Path::components normalizes interior dots; reject their raw spelling first.
        if relative.split(std::path::is_separator).any(|part| part == ".") {
            return Err(invalid());
        }
        let path = Path::new(relative);
        if !path.components().all(|c| matches!(c, std::path::Component::Normal(_))) {
            return Err(invalid());
        }
        let full = root.join(path);
        if !full.is_dir() {
            return Err(format!("PROJECT_TOPOLOGY_DIR_MISSING: observation directory does not exist at {}", full.display()));
        }
        let base = root.canonicalize().map_err(|_| invalid())?;
        let resolved = full.canonicalize().map_err(|_| invalid())?;
        if resolved != base.join(path) {
            return Err(invalid());
        }
        for key in DIRECTORY_KEYS {
            let other = root.join(config[key].as_str().ok_or_else(invalid)?).canonicalize().map_err(|_| invalid())?;
            if resolved.starts_with(&other) || other.starts_with(&resolved) {
                return Err(invalid());
            }
        }
        Ok(resolved)
    }).transpose()
}
