//! What is running: this service's commit and image tag, the
//! rusty-bidding-bot engine and rule pack it bids with, the card, and the
//! card player (BEN or CardBot, whatever answers `BEN_URL`). Served by `/version` (and in `/`), and recorded
//! in the `deployments` table at start-up whenever it changes
//! (`db::deployments`), so the Brill results can be read against the
//! versions in force on each day.

use serde::{Deserialize, Serialize};

/// The versions in force. Every field is part of a deployment's identity:
/// a start-up that changes any of them records a new `deployments` row.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, sqlx::FromRow)]
pub struct Versions {
    /// `git describe --tags --always --dirty` of this service (CI build arg).
    pub git_describe: String,
    /// The service's commit (CI build arg `GIT_SHA`).
    pub git_sha: String,
    /// The image tag the container was pulled as (`IMAGE_TAG`: baked in by
    /// CI, set by compose to the tag it pulls), "unknown" outside Docker.
    pub image_tag: String,
    /// rusty-bidding-bot's version (`rbb-engine` in Cargo.lock), its tag and
    /// commit.
    pub rbb_version: String,
    pub rbb_tag: String,
    pub rbb_commit: String,
    /// convention-card (the `bridge-card` crate): its tag and commit.
    pub convention_card_tag: String,
    pub convention_card_commit: String,
    /// The compiled-in rule pack: `rbb_assets::PACK_ID` (rules number and a
    /// hash of the snapshot) and the pack commit it was synced from.
    ///
    /// With a runtime pack (`RBB_PACK`) these name that pack, not the
    /// compiled-in one, so the fields older readers use stay true.
    pub pack_id: String,
    pub pack_source_commit: String,
    /// Where the pack came from: `runtime` (a snapshot file, `RBB_PACK`) or
    /// `compiled-in` (`rbb_assets`). A release whose `rbb_tag` is the same as
    /// the last one's and whose `pack_origin` is `runtime` with a new
    /// `pack_id` is a pack-only release. Empty in rows written before the
    /// field existed.
    pub pack_origin: String,
    /// The pack's rules number (0 in rows from before the field).
    pub pack_rules_number: i64,
    /// The card every seat plays unless a request names another (`RBB_CARD`).
    pub card: String,
    /// The card player, which answers `/lead` and `/play` (BEN, now
    /// CardBot): its image (`PLAYER_IMAGE`) and version (`PLAYER_VERSION`,
    /// else the image's tag). Compose sets the image from the one reference
    /// the `ben` service runs.
    ///
    /// Stored in the `deployments` table's `ben_image`/`ben_version`
    /// columns, as before the rename, so an image from before it can still
    /// be rolled back to on the same database.
    #[serde(alias = "ben_image")]
    #[sqlx(rename = "ben_image")]
    pub player_image: String,
    #[serde(alias = "ben_version")]
    #[sqlx(rename = "ben_version")]
    pub player_version: String,
}

/// The names before the card player was renamed (2026-12-07), as JSON keys
/// and environment variables. Read and written beside the new ones for one
/// release: remove them, with `add_legacy_aliases` and the `BEN_IMAGE` /
/// `BEN_VERSION` fallbacks, in the release after the one that renamed them,
/// once rusty-bidding-bot's `probes/tools/brill_deployments.py` and the
/// platform compose use the player names.
pub const LEGACY_ALIASES: [(&str, &str); 2] = [
    ("ben_image", "player_image"),
    ("ben_version", "player_version"),
];

/// Adds the old keys (`LEGACY_ALIASES`) beside the new ones in a JSON object
/// holding the versions (`/version`, `/`, each `/deployments` row).
pub fn add_legacy_aliases(v: &mut serde_json::Value) {
    if let Some(map) = v.as_object_mut() {
        for (old, new) in LEGACY_ALIASES {
            if let Some(value) = map.get(new).cloned() {
                map.insert(old.into(), value);
            }
        }
    }
}

impl Versions {
    /// The versions of this build, with the run-time ones read through
    /// `env` (`IMAGE_TAG`, `PLAYER_IMAGE`, `PLAYER_VERSION`; the old
    /// `BEN_IMAGE`/`BEN_VERSION` when the new ones are not set).
    pub fn new(card: &str, env: impl Fn(&str) -> Option<String>) -> Self {
        let env = |key: &str| {
            env(key)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        // The old names are read as a pair, and only when PLAYER_IMAGE is
        // unset, so a leftover BEN_VERSION never labels a new image.
        let (player_image, old_version) = match env("PLAYER_IMAGE") {
            Some(image) => (Some(image), None),
            None => (env("BEN_IMAGE"), env("BEN_VERSION")),
        };
        let player_image = player_image.unwrap_or_else(|| "unknown".into());
        let player_version = env("PLAYER_VERSION")
            .or(old_version)
            .or_else(|| image_tag_of(&player_image))
            .unwrap_or_else(|| "unknown".into());
        Versions {
            git_describe: env!("SEAT_GIT_DESCRIBE").into(),
            git_sha: env!("SEAT_GIT_SHA").into(),
            image_tag: env("IMAGE_TAG").unwrap_or_else(|| "unknown".into()),
            rbb_version: env!("SEAT_RBB_VERSION").into(),
            rbb_tag: env!("SEAT_RBB_TAG").into(),
            rbb_commit: env!("SEAT_RBB_COMMIT").into(),
            convention_card_tag: env!("SEAT_CARD_CRATE_TAG").into(),
            convention_card_commit: env!("SEAT_CARD_CRATE_COMMIT").into(),
            pack_id: rbb_assets::PACK_ID.into(),
            pack_source_commit: crate::pack::source_commit(rbb_assets::PACK.1),
            pack_origin: crate::pack::PackOrigin::CompiledIn.as_str().into(),
            pack_rules_number: rbb_assets::PACK_RULES_NUMBER as i64,
            card: card.into(),
            player_image,
            player_version,
        }
    }

    /// These versions naming `pack` as the rules in force.
    pub fn with_pack(mut self, pack: &crate::pack::PackInfo) -> Self {
        self.pack_id = pack.id.clone();
        self.pack_source_commit = pack.source_commit.clone();
        self.pack_origin = pack.origin.as_str().into();
        self.pack_rules_number = pack.rules_number;
        self
    }

    /// From the process environment.
    pub fn from_env(card: &str) -> Self {
        Self::new(card, |k| std::env::var(k).ok())
    }
}

/// The tag of an image reference (`ghcr.io/lorserker/ben-play:0.8.8.7` ->
/// `0.8.8.7`); none for an untagged or digest-only reference.
pub fn image_tag_of(image: &str) -> Option<String> {
    let name = image.split('@').next()?;
    let last = name.rsplit('/').next()?;
    let (_, tag) = last.split_once(':')?;
    (!tag.is_empty()).then(|| tag.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_tags() {
        assert_eq!(
            image_tag_of("ghcr.io/lorserker/ben-play:0.8.8.7").as_deref(),
            Some("0.8.8.7")
        );
        assert_eq!(
            image_tag_of("localhost:5000/ben-play:1.2").as_deref(),
            Some("1.2")
        );
        assert_eq!(image_tag_of("localhost:5000/ben-play"), None);
        assert_eq!(image_tag_of("ben-play@sha256:abc"), None);
        assert_eq!(image_tag_of("unknown"), None);
    }

    #[test]
    fn player_version_comes_from_the_image_unless_given() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                pairs
                    .iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| v.to_string())
            }
        };
        let v = Versions::new(
            "Brill",
            env(&[("PLAYER_IMAGE", "ghcr.io/lorserker/ben-cardbot:0.9.0.7")]),
        );
        assert_eq!(v.player_version, "0.9.0.7");
        assert_eq!(v.image_tag, "unknown");
        assert_eq!(v.card, "Brill");
        let v = Versions::new(
            "Brill",
            env(&[
                ("PLAYER_IMAGE", "ghcr.io/lorserker/ben-play:0.8.8.7"),
                ("PLAYER_VERSION", "0.8.8.8"),
                ("IMAGE_TAG", "v0.4.0"),
            ]),
        );
        assert_eq!(v.player_version, "0.8.8.8");
        assert_eq!(v.image_tag, "v0.4.0");
        let v = Versions::new("Brill", env(&[]));
        assert_eq!(
            (v.player_image.as_str(), v.player_version.as_str()),
            ("unknown", "unknown")
        );
    }

    #[test]
    fn old_names_still_read_and_written() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |k: &str| {
                pairs
                    .iter()
                    .find(|(n, _)| *n == k)
                    .map(|(_, v)| v.to_string())
            }
        };
        // The old environment, as the platform compose sets it today.
        let v = Versions::new(
            "Brill",
            env(&[("BEN_IMAGE", "ghcr.io/lorserker/ben-play:0.9.0.5")]),
        );
        assert_eq!(v.player_image, "ghcr.io/lorserker/ben-play:0.9.0.5");
        assert_eq!(v.player_version, "0.9.0.5");
        let v = Versions::new(
            "Brill",
            env(&[
                ("BEN_IMAGE", "ghcr.io/lorserker/ben-play:0.9.0.5"),
                ("BEN_VERSION", "0.9.0.5-fix"),
            ]),
        );
        assert_eq!(v.player_version, "0.9.0.5-fix");
        // The new names win over the old, the old version included.
        let v = Versions::new(
            "Brill",
            env(&[
                ("PLAYER_IMAGE", "ghcr.io/lorserker/ben-cardbot:0.9.0.7"),
                ("BEN_IMAGE", "ghcr.io/lorserker/ben-play:0.9.0.5"),
                ("BEN_VERSION", "0.9.0.5"),
            ]),
        );
        assert_eq!(v.player_version, "0.9.0.7");
        // JSON: both keys out, the old ones read back.
        let mut json = serde_json::to_value(&v).unwrap();
        add_legacy_aliases(&mut json);
        assert_eq!(json["ben_image"], json["player_image"]);
        assert_eq!(json["ben_version"], "0.9.0.7");
        let mut old = json.clone();
        let map = old.as_object_mut().unwrap();
        map.remove("player_image");
        map.remove("player_version");
        let back: Versions = serde_json::from_value(old).unwrap();
        assert_eq!(back, v);
    }

    #[test]
    fn build_facts_are_filled() {
        let v = Versions::new("Brill", |_| None);
        assert!(v
            .pack_id
            .starts_with(&format!("{}-", rbb_assets::PACK_RULES_NUMBER)));
        assert_eq!(v.pack_source_commit.len(), 40, "{}", v.pack_source_commit);
        assert_ne!(v.rbb_version, "unknown");
        assert_ne!(v.convention_card_tag, "unknown");
    }
}
