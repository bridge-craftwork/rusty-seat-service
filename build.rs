//! Build-time version facts for `/version` (src/version.rs):
//!
//! - the service's own commit: `GIT_SHA` / `GIT_DESCRIBE` from the
//!   environment (the Docker build args CI passes), else `git` in the
//!   checkout, else "unknown";
//! - the rusty-bidding-bot and convention-card revisions this build links,
//!   read from `Cargo.lock` (version, tag and commit of `rbb-engine` and
//!   `bridge-card`). A local build through dev-build.sh's patches has path
//!   entries there, reported as "local".

use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    println!("cargo:rerun-if-changed=Cargo.lock");
    println!("cargo:rerun-if-env-changed=GIT_SHA");
    println!("cargo:rerun-if-env-changed=GIT_DESCRIBE");

    let sha = env_nonempty("GIT_SHA").or_else(|| {
        watch_git_head();
        git(&["rev-parse", "HEAD"])
    });
    let describe = env_nonempty("GIT_DESCRIBE")
        .or_else(|| git(&["describe", "--tags", "--always", "--dirty"]));
    emit("SEAT_GIT_SHA", sha.as_deref().unwrap_or("unknown"));
    emit(
        "SEAT_GIT_DESCRIBE",
        describe.as_deref().unwrap_or("unknown"),
    );

    let lock = std::fs::read_to_string("Cargo.lock").unwrap_or_default();
    for (crate_name, prefix) in [
        ("rbb-engine", "SEAT_RBB"),
        ("bridge-card", "SEAT_CARD_CRATE"),
    ] {
        let p = locked(&lock, crate_name);
        emit(&format!("{prefix}_VERSION"), &p.version);
        emit(&format!("{prefix}_TAG"), &p.tag);
        emit(&format!("{prefix}_COMMIT"), &p.commit);
    }
}

fn emit(key: &str, value: &str) {
    println!("cargo:rustc-env={key}={value}");
}

fn env_nonempty(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .map(|v| v.trim().to_string())
        .filter(|v| !v.is_empty())
}

fn git(args: &[&str]) -> Option<String> {
    let out = Command::new("git").args(args).output().ok()?;
    if !out.status.success() {
        return None;
    }
    let s = String::from_utf8(out.stdout).ok()?.trim().to_string();
    (!s.is_empty()).then_some(s)
}

/// Rebuild when the checkout moves to another commit (HEAD, the branch it
/// names, packed refs), so a local `git` answer does not go stale.
fn watch_git_head() {
    for path in [
        git(&["rev-parse", "--git-path", "HEAD"]),
        git(&["symbolic-ref", "-q", "HEAD"])
            .and_then(|r| git(&["rev-parse", "--git-path", r.as_str()])),
        git(&["rev-parse", "--git-path", "packed-refs"]),
    ]
    .into_iter()
    .flatten()
    {
        println!("cargo:rerun-if-changed={path}");
    }
}

struct Locked {
    version: String,
    tag: String,
    commit: String,
}

/// The `[[package]]` entry called `name` in Cargo.lock: its version, and
/// from `source = "git+URL?tag=vX#sha"` the tag and commit.
fn locked(lock: &str, name: &str) -> Locked {
    let mut found = Locked {
        version: "unknown".into(),
        tag: "unknown".into(),
        commit: "unknown".into(),
    };
    for block in lock.split("[[package]]") {
        let field = |key: &str| {
            block.lines().find_map(|l| {
                let rest = l.strip_prefix(key)?.trim_start().strip_prefix('=')?;
                Some(rest.trim().trim_matches('"').to_string())
            })
        };
        if field("name").as_deref() != Some(name) {
            continue;
        }
        if let Some(v) = field("version") {
            found.version = v;
        }
        match field("source") {
            Some(source) => {
                let (url, commit) = source.split_once('#').unwrap_or((source.as_str(), ""));
                found.commit = if commit.is_empty() { "unknown" } else { commit }.into();
                found.tag = url
                    .split_once("?tag=")
                    .map(|(_, t)| t.to_string())
                    .unwrap_or_else(|| "untagged".into());
            }
            None => {
                found.tag = "local".into();
                found.commit = "local".into();
            }
        }
        break;
    }
    found
}
