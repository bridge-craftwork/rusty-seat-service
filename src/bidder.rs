//! `/bid`: the engine's call for a seat, with its alert and explanation.
//!
//! The rules and stock cards are embedded (rbb-assets) and compiled once at
//! start-up. An engine is made for each pair of cards asked for and kept:
//! the side that is to call plays the request's `card` (the service's
//! default when it names none), the other side the default, which is Brill's
//! 2/1. Engines carry caches but no position, so one serves every seat and
//! every request (§6).

use std::collections::HashMap;
use std::sync::{Arc, Mutex};

use anyhow::{anyhow, Context};
use bridge_card::Card;
use bridge_types::Auction;
use rbb_engine::explain::{self, Audience};
use rbb_engine::meanings::Meanings;
use rbb_engine::{side, Engine, Regulator, RuleSet};
use serde::Serialize;

use crate::pack::{self, LoadedPack, PackInfo};
use crate::query::{ctx_token, BadRequest, BidQuery};

/// Candidates kept in an answer's `candidates`, best first.
const CANDIDATES_SHOWN: usize = 6;

/// How the explanation of a call is written (`RUSTY_EXPLANATIONS`): the
/// robot explanation standard's line (`<ranges> :: <text>`, Thorvald
/// Aagaard's draft; rusty-bidding-bot docs/drafts/explanation-standard-plan.md
/// D12) or the free text Brill's heuristic parser read until v0.12.2. The
/// service reads `RUSTY_EXPLANATIONS` with `standard` as its default
/// (src/config.rs, since v0.12.2); `brill` is the rollback. The library
/// default below stays `Brill`, so `Bidder::new` and the tests are unchanged.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Explanations {
    Standard,
    /// The library default (`Bidder::new`); the service's own default is
    /// `standard` (src/config.rs).
    #[default]
    Brill,
}

impl Explanations {
    fn audience(self) -> Audience {
        match self {
            Explanations::Standard => Audience::Standard,
            Explanations::Brill => Audience::Brill,
        }
    }
}

impl std::str::FromStr for Explanations {
    type Err = String;

    /// `standard` or `brill`, in any case; empty is the default (`brill`).
    fn from_str(s: &str) -> Result<Self, String> {
        match s.trim().to_ascii_lowercase().as_str() {
            "" => Ok(Explanations::default()),
            "standard" => Ok(Explanations::Standard),
            "brill" => Ok(Explanations::Brill),
            other => Err(format!(
                "RUSTY_EXPLANATIONS must be standard or brill, not {other:?}"
            )),
        }
    }
}

/// A published card of ours (seat-api §3, Names) and what it is behind.
pub struct PublicCard {
    /// The name `GET /` lists and `/cc` serves.
    pub public: &'static str,
    /// The stock card that plays it.
    pub internal: &'static str,
    /// The generic system it belongs to (§3, Several cards).
    pub generic: &'static str,
    /// The published cards most like it, best first (§3, Names).
    pub nearest: &'static [&'static str],
}

/// Rusty's cards, the default first. Rick's table row for Rusty lists one
/// card; these are the ones we ask to be entered with.
pub const PUBLIC_CARDS: [PublicCard; 3] = [
    PublicCard {
        public: "Rusty",
        internal: "Brill-GIB-BBO",
        generic: "GIB-BBO",
        nearest: &["GIB-BBO", "21GF"],
    },
    PublicCard {
        public: "Rusty-21GF",
        internal: "21GF-DEFAULT",
        generic: "21GF",
        nearest: &["21GF", "GIB-BBO"],
    },
    PublicCard {
        public: "Rusty-Precision",
        internal: "Standard-Modern-Precision-KK",
        generic: "PRECISION",
        nearest: &["PRECISION"],
    },
];

/// Internal names a request's `ourSystem` may still carry: what `GET /`
/// listed before the published names. Accepted, never listed.
const LEGACY_SYSTEMS: [&str; 4] = [
    "Brill-GIB-BBO",
    "21GF-DEFAULT",
    "21GF-GIB",
    "Standard-Modern-Precision-KK",
];

/// The published card behind an internal stock card name.
pub fn public_card_for_internal(internal: &str) -> Option<&'static PublicCard> {
    PUBLIC_CARDS.iter().find(|pc| pc.internal == internal)
}

pub struct Bidder {
    rules: RuleSet,
    pack: PackInfo,
    default_card: String,
    explanations: Explanations,
    /// By (North-South card, East-West card).
    engines: Mutex<HashMap<(String, String), Arc<Engine>>>,
}

/// A `/bid` answer (§4).
#[derive(Debug, Clone, Serialize)]
pub struct Answer {
    pub bid: String,
    pub alert: bool,
    pub explanation: String,
    /// The rule that chose the call, `file:line` (absent when none did).
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rule: Option<String>,
    /// The card the caller's side played.
    pub card: String,
    pub candidates: Vec<Candidate>,
}

/// A call the engine considered and the hand qualified for.
#[derive(Debug, Clone, Serialize)]
pub struct Candidate {
    pub bid: String,
    pub explanation: String,
    /// `chosen` or `outranked`.
    pub outcome: String,
}

/// Why `/bid` could not answer.
#[derive(Debug)]
pub enum BidError {
    /// The request is at fault (an unknown card name).
    BadRequest(BadRequest),
    /// The engine is: never answered with a substitute call (§6).
    Engine(String),
}

impl From<BadRequest> for BidError {
    fn from(e: BadRequest) -> Self {
        BidError::BadRequest(e)
    }
}

impl Bidder {
    /// Compiles the embedded rules and makes the default engine, so the
    /// first request does not pay for it.
    pub fn new(default_card: &str) -> anyhow::Result<Self> {
        Self::with_explanations(default_card, Explanations::default())
    }

    /// [`Bidder::new`] writing explanations as `explanations` says.
    pub fn with_explanations(
        default_card: &str,
        explanations: Explanations,
    ) -> anyhow::Result<Self> {
        let loaded = pack::compiled_in().context("the compiled-in rules")?;
        Self::with_pack(default_card, explanations, loaded)
    }

    /// [`Bidder::with_explanations`] bidding with `pack`: the compiled-in
    /// rules ([`pack::compiled_in`]) or a snapshot file ([`pack::from_file`]).
    pub fn with_pack(
        default_card: &str,
        explanations: Explanations,
        pack: LoadedPack,
    ) -> anyhow::Result<Self> {
        let bidder = Bidder {
            rules: pack.rules,
            pack: pack.info,
            default_card: default_card.to_string(),
            explanations,
            engines: Mutex::new(HashMap::new()),
        };
        bidder
            .engine(default_card, default_card)
            .map_err(|e| anyhow!("RBB_CARD: {e}"))
            .context("making the default engine")?;
        Ok(bidder)
    }

    /// The rule pack in force and where it came from.
    pub fn pack(&self) -> &PackInfo {
        &self.pack
    }

    pub fn explanations(&self) -> Explanations {
        self.explanations
    }

    pub fn default_card(&self) -> &str {
        &self.default_card
    }

    /// The cards `GET /` lists as `playsSystems` (seat-api §3, Several
    /// cards): the published names, [`PUBLIC_CARDS`], each whose internal
    /// stock card this build bundles, the public name of the service's
    /// default first. The internal names are not published and not listed.
    /// A default card with no public name (an `RBB_CARD` override) is
    /// listed first under its own name, so the list still says what is
    /// played when nobody chooses.
    pub fn plays_systems(&self) -> Vec<String> {
        let stock = self.stock_cards();
        let mut out = vec![self.default_system()];
        for pc in PUBLIC_CARDS {
            if stock.iter().any(|s| s == pc.internal) && !out.iter().any(|o| o == pc.public) {
                out.push(pc.public.to_string());
            }
        }
        out
    }

    /// `defaults.ourSystem`: the public name of the default card, or its
    /// own name when it has none.
    pub fn default_system(&self) -> String {
        public_card_for_internal(&self.default_card)
            .map(|pc| pc.public.to_string())
            .unwrap_or_else(|| self.default_card.clone())
    }

    /// The internal stock card a request's `ourSystem` names: a listed name
    /// (any case), or, for compatibility, an old internal name that was
    /// listed before the published names (`Brill-GIB-BBO`, `21GF-DEFAULT`,
    /// `21GF-GIB`, `Standard-Modern-Precision-KK`). `None` when it is
    /// neither.
    pub fn resolve_system(&self, name: &str) -> Option<String> {
        if name.eq_ignore_ascii_case(&self.default_system()) {
            return Some(self.default_card.clone());
        }
        if let Some(pc) = PUBLIC_CARDS
            .iter()
            .find(|pc| pc.public.eq_ignore_ascii_case(name))
        {
            return Some(pc.internal.to_string());
        }
        LEGACY_SYSTEMS
            .iter()
            .find(|l| **l == name)
            .map(|l| l.to_string())
    }

    /// The card `GET /cc?system=` answers: the `.bbsa` of the stock card
    /// behind a listed name (`None` for a name we do not play).
    pub fn card_bbsa(&self, name: &str) -> Option<String> {
        let internal = self.resolve_system(name)?;
        self.stock_card_texts(&internal)?.0
    }

    /// The stock card names a request may give as `card`: the pack's, then
    /// the compiled-in ones it lacks (as `rbb` lists them).
    pub fn stock_cards(&self) -> Vec<String> {
        let mut names: Vec<String> = self.rules.stock_cards.names().map(String::from).collect();
        for (n, _) in rbb_assets::CARDS {
            if !names.iter().any(|x| x == n) {
                names.push(n.to_string());
            }
        }
        names
    }

    /// A stock card's `.bbsa` and JSON texts: the pack's own first, the
    /// compiled-in copy for a name the pack lacks (rbb's `stock_card_texts`).
    fn stock_card_texts(&self, name: &str) -> Option<(Option<String>, Option<String>)> {
        if let Some(c) = self.rules.stock_cards.get(name) {
            return Some((c.bbsa.clone(), c.json.clone()));
        }
        let (bbsa, json) = (rbb_assets::card(name), rbb_assets::card_json(name));
        (bbsa.is_some() || json.is_some()).then(|| (bbsa.map(String::from), json.map(String::from)))
    }

    fn load_card(&self, name: &str) -> Result<Card, BadRequest> {
        // A stock card that also comes as card JSON plays the JSON, as rbb
        // does (rbb_assets::card_json): it carries what a .bbsa cannot, such
        // as the Brill card's `general.system = brill` and its ranges.
        let Some((bbsa, json)) = self.stock_card_texts(name) else {
            return Err(BadRequest(format!(
                "card: no stock card called {name:?} (stock cards: {})",
                self.stock_cards().join(", ")
            )));
        };
        if let Some(json) = json {
            return bridge_card::Card::from_json(&self.rules.vocab, &json)
                .map(|(card, _)| card)
                .map_err(|e| BadRequest(format!("card: {name}: {e}")));
        }
        let Some(text) = bbsa else {
            return Err(BadRequest(format!("card: {name}: no .bbsa text")));
        };
        bridge_card::bbsa::import(&self.rules.vocab, &text, Some(name))
            .map(|(card, _)| card)
            .map_err(|e| BadRequest(format!("card: {name}: {e}")))
    }

    fn engine(&self, ns: &str, ew: &str) -> Result<Arc<Engine>, BadRequest> {
        let key = (ns.to_string(), ew.to_string());
        let mut engines = self.engines.lock().unwrap();
        if let Some(e) = engines.get(&key) {
            return Ok(e.clone());
        }
        let ns_card = self.load_card(ns)?;
        let ew_card = if ew == ns {
            ns_card.clone()
        } else {
            self.load_card(ew)?
        };
        // Alerts as the WBF has them (Rick, 2026-11-20): every artificial
        // call alerted, nothing announced. The robots read the text of
        // every call anyway; the flag follows the international rule.
        let engine =
            Arc::new(Engine::new(&ns_card, &ew_card, &self.rules).with_regulator(Regulator::Wbf));
        engines.insert(key, engine.clone());
        Ok(engine)
    }

    /// The call for `q.seat`. CPU-bound: call it off the async runtime.
    pub fn bid(&self, q: &BidQuery) -> Result<Answer, BidError> {
        let own_system = match q.our_system.as_deref() {
            Some(sys) => match self.resolve_system(sys) {
                Some(internal) => Some(internal),
                None => {
                    return Err(BidError::BadRequest(BadRequest(format!(
                        "ourSystem: {sys:?} is not one of playsSystems ({})",
                        self.plays_systems().join(", ")
                    ))));
                }
            },
            None => None,
        };
        let own = own_system
            .as_deref()
            .or(q.card.as_deref())
            .unwrap_or(&self.default_card);
        let (ns, ew) = match side(q.seat) {
            0 => (own, self.default_card.as_str()),
            _ => (self.default_card.as_str(), own),
        };
        let engine = self.engine(ns, ew)?;

        // The opponents' announced meanings (seat-api §5): a convention name
        // the rules know switches it on in their card, other text says what
        // an otherwise unread call shows. Partner's entries are never read.
        let d = engine.bid_with(&q.hand, q.dealer, q.vul, q.scoring, &q.calls, &q.meanings);
        let mut auction = Auction::new(q.dealer);
        for c in &q.calls {
            auction.add_call(c.clone());
        }
        if !auction.is_legal(&d.call) {
            return Err(BidError::Engine(format!(
                "the engine chose {}, which is not legal here",
                d.call.to_pbn()
            )));
        }

        // What the call shows to the table: the auction read with it, as
        // this seat heard it, written for the robots' parsers: the robot
        // explanation standard's line (`Audience::Standard`), or Brill's
        // free text (`Audience::Brill`: lengths in digits, the transfer's
        // suit, no negated "forcing"). The bare line: the `Infos.` / `Alert.`
        // marker belongs to a Table Manager, not to the seat API (§5), and
        // `alert` is the WBF regulator's rule flag either way.
        let mut calls = q.calls.clone();
        calls.push(d.call.clone());
        let mut heard = q.meanings.clone();
        if !heard.is_empty() {
            heard.push(String::new());
        }
        let read = engine.interpret_with(
            q.dealer,
            q.vul,
            q.scoring,
            &calls,
            &Meanings::heard_by(q.seat, heard),
        );
        let Some(step) = read.steps.last() else {
            return Err(BidError::Engine("the engine read no calls".into()));
        };
        let explanation = step.announcement_for(self.explanations.audience());

        Ok(Answer {
            bid: ctx_token(&d.call),
            alert: matches!(d.alert, Some(bidspec::ast::Alert::Alert { .. })),
            explanation,
            rule: d.rule.as_ref().map(|r| format!("{}:{}", r.file, r.line)),
            card: own.to_string(),
            candidates: d
                .candidates
                .iter()
                .filter(|c| c.outcome == "chosen" || c.outcome == "outranked")
                .take(CANDIDATES_SHOWN)
                .map(|c| Candidate {
                    bid: ctx_token(&c.call),
                    explanation: explain::words(&c.explanation),
                    outcome: c.outcome.clone(),
                })
                .collect(),
        })
    }
}
