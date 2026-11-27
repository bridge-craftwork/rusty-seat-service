//! What is running: this service's commit and image tag, the
//! rusty-bidding-bot engine and rule pack it bids with, the card, and the
//! BEN that plays the cards. Served by `/version` (and in `/`), and recorded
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
    pub pack_id: String,
    pub pack_source_commit: String,
    /// The card every seat plays unless a request names another (`RBB_CARD`).
    pub card: String,
    /// BEN, which answers `/lead` and `/play`: its image (`BEN_IMAGE`) and
    /// version (`BEN_VERSION`, else the image's tag). Compose sets both from
    /// the one image reference the `ben` service runs.
    pub ben_image: String,
    pub ben_version: String,
}

impl Versions {
    /// The versions of this build, with the run-time ones read through
    /// `env` (`IMAGE_TAG`, `BEN_IMAGE`, `BEN_VERSION`).
    pub fn new(card: &str, env: impl Fn(&str) -> Option<String>) -> Self {
        let env = |key: &str| {
            env(key)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        let ben_image = env("BEN_IMAGE").unwrap_or_else(|| "unknown".into());
        let ben_version = env("BEN_VERSION")
            .or_else(|| image_tag_of(&ben_image))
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
            pack_source_commit: pack_source_commit(rbb_assets::PACK.1),
            card: card.into(),
            ben_image,
            ben_version,
        }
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

/// The bridge-common-conventions commit a pack snapshot was synced from
/// (`source_commit` in pack.json).
fn pack_source_commit(pack: &str) -> String {
    serde_json::from_str::<serde_json::Value>(pack)
        .ok()
        .and_then(|v| v.get("source_commit")?.as_str().map(str::to_string))
        .unwrap_or_else(|| "unknown".into())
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
    fn ben_version_comes_from_the_image_unless_given() {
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
            env(&[("BEN_IMAGE", "ghcr.io/lorserker/ben-play:0.8.8.7")]),
        );
        assert_eq!(v.ben_version, "0.8.8.7");
        assert_eq!(v.image_tag, "unknown");
        assert_eq!(v.card, "Brill");
        let v = Versions::new(
            "Brill",
            env(&[
                ("BEN_IMAGE", "ghcr.io/lorserker/ben-play:0.8.8.7"),
                ("BEN_VERSION", "0.8.8.8"),
                ("IMAGE_TAG", "v0.4.0"),
            ]),
        );
        assert_eq!(v.ben_version, "0.8.8.8");
        assert_eq!(v.image_tag, "v0.4.0");
        let v = Versions::new("Brill", env(&[]));
        assert_eq!(
            (v.ben_image.as_str(), v.ben_version.as_str()),
            ("unknown", "unknown")
        );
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
