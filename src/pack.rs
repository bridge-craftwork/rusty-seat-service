//! The rule pack the service bids with: the snapshot compiled into
//! `rbb-assets` (the default), or a snapshot file read at start-up
//! (`RBB_PACK`), so a change to the rules reaches the service with a release
//! of this repository alone, without a new rusty-bidding-bot release
//! (docs/combined-image.md, "Pack-only release").
//!
//! A runtime pack is all or nothing: if `RBB_PACK` is set and the file is
//! missing, unreadable, not a pack snapshot, written in a rule language this
//! engine does not read (`rbb_engine::LANGUAGE_VERSION`), or does not
//! compile, start-up fails with the reason. There is no fallback to the
//! compiled-in rules: a host must never silently bid with other rules than
//! the ones it was released with. The pack's stock cards are played ahead of
//! the compiled-in copies (as rbb does); a name the pack lacks falls back on
//! the compiled-in card.

use std::path::Path;

use anyhow::{anyhow, Context};
use rbb_engine::RuleSet;

/// Where the rules came from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PackOrigin {
    /// A snapshot file read at start-up (`RBB_PACK`).
    Runtime,
    /// The snapshot built into the binary (`rbb_assets::PACK`).
    CompiledIn,
}

impl PackOrigin {
    /// As `/version` and the deployments table write it.
    pub fn as_str(self) -> &'static str {
        match self {
            PackOrigin::Runtime => "runtime",
            PackOrigin::CompiledIn => "compiled-in",
        }
    }
}

/// Which pack this is: what `/version` and the deployment history record.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PackInfo {
    pub origin: PackOrigin,
    /// The rules number and a hash of the text, as `rbb_assets::PACK_ID`.
    pub id: String,
    pub rules_number: i64,
    /// The bridge-common-conventions commit the snapshot was built from.
    pub source_commit: String,
}

/// A compiled rule set and where it came from.
pub struct LoadedPack {
    pub rules: RuleSet,
    pub info: PackInfo,
}

/// The pack the binary was built with.
pub fn compiled_in() -> anyhow::Result<LoadedPack> {
    let rules = compile(rbb_assets::PACK.1, rbb_assets::PACK.0)?;
    Ok(LoadedPack {
        rules,
        info: PackInfo {
            origin: PackOrigin::CompiledIn,
            id: rbb_assets::PACK_ID.into(),
            rules_number: rbb_assets::PACK_RULES_NUMBER as i64,
            source_commit: source_commit(rbb_assets::PACK.1),
        },
    })
}

/// The snapshot file at `path`, refused with the reason if it is not a pack
/// this engine reads.
pub fn from_file(path: &Path) -> anyhow::Result<LoadedPack> {
    let text = std::fs::read_to_string(path)
        .with_context(|| format!("RBB_PACK={}: cannot read the rule pack", path.display()))?;
    from_text(&text, &path.display().to_string())
        .with_context(|| format!("RBB_PACK={}", path.display()))
}

/// A snapshot's text, named `name` in diagnostics.
pub fn from_text(text: &str, name: &str) -> anyhow::Result<LoadedPack> {
    // `compile_snapshot` checks the rule language first
    // (`rbb_engine::LANGUAGE_VERSION`) and says so in its diagnostic.
    let rules = compile(text, name)?;
    let doc: serde_json::Value = serde_json::from_str(text).context("not JSON")?;
    let rules_number = doc
        .get("rules_number")
        .and_then(|n| n.as_i64())
        .ok_or_else(|| {
            anyhow!(
                "{name} has no `rules_number`: it is the pack's published pack.json, not the \
                 snapshot scripts/fetch_pack.py writes (it adds `rules_number` and `source_commit`)"
            )
        })?;
    Ok(LoadedPack {
        rules,
        info: PackInfo {
            origin: PackOrigin::Runtime,
            id: pack_id(rules_number, text),
            rules_number,
            source_commit: source_commit(text),
        },
    })
}

fn compile(text: &str, name: &str) -> anyhow::Result<RuleSet> {
    rbb_engine::compile_snapshot(text, name).map_err(|errors| {
        let lines: Vec<String> = errors.iter().map(|e| e.to_string()).collect();
        anyhow!(
            "the rule pack {name} does not load (this engine is rbb {} and reads rule language \
             {}..={}):\n{}",
            env!("SEAT_RBB_TAG"),
            rbb_engine::OLDEST_LANGUAGE_VERSION,
            rbb_engine::LANGUAGE_VERSION,
            lines.join("\n")
        )
    })
}

/// The bridge-common-conventions commit a snapshot was built from.
pub fn source_commit(text: &str) -> String {
    serde_json::from_str::<serde_json::Value>(text)
        .ok()
        .and_then(|v| v.get("source_commit")?.as_str().map(str::to_string))
        .unwrap_or_else(|| "unknown".into())
}

/// `rbb_assets::PACK_ID`'s form: the rules number and the FNV-1a hash of the
/// text, so the same snapshot has the same id compiled in or read from a file.
fn pack_id(rules_number: i64, text: &str) -> String {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in text.as_bytes() {
        h ^= u64::from(*b);
        h = h.wrapping_mul(0x0100_0000_01b3);
    }
    format!("{rules_number}-{h:016x}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_of_the_compiled_in_text_has_the_compiled_in_id() {
        let l = from_text(rbb_assets::PACK.1, "x").unwrap();
        assert_eq!(l.info.id, rbb_assets::PACK_ID);
        assert_eq!(l.info.origin, PackOrigin::Runtime);
    }
}
