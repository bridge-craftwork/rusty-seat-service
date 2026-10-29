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
use bridge_types::{Auction, Strain};
use rbb_engine::explain::{self, Shown};
use rbb_engine::{side, Engine, Forcing, RuleSet};
use serde::Serialize;

use crate::query::{ctx_token, BadRequest, BidQuery};

/// Candidates kept in an answer's `candidates`, best first.
const CANDIDATES_SHOWN: usize = 6;

pub struct Bidder {
    rules: RuleSet,
    default_card: String,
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
        let rules = rbb_engine::compile_rules(
            rbb_assets::MANIFEST,
            rbb_assets::FIELDS,
            rbb_assets::BBSA_MAP,
            rbb_assets::RULE_FILES.iter().copied(),
        )
        .map_err(|errors| {
            let lines: Vec<String> = errors.iter().map(|e| e.to_string()).collect();
            anyhow!("embedded rules do not compile:\n{}", lines.join("\n"))
        })?;
        let bidder = Bidder {
            rules,
            default_card: default_card.to_string(),
            engines: Mutex::new(HashMap::new()),
        };
        bidder
            .engine(default_card, default_card)
            .map_err(|e| anyhow!("RBB_CARD: {e}"))
            .context("making the default engine")?;
        Ok(bidder)
    }

    pub fn default_card(&self) -> &str {
        &self.default_card
    }

    /// The stock card names a request may give as `card`.
    pub fn stock_cards() -> Vec<&'static str> {
        rbb_assets::CARDS.iter().map(|(n, _)| *n).collect()
    }

    fn load_card(&self, name: &str) -> Result<Card, BadRequest> {
        // A stock card that also comes as card JSON plays the JSON, as rbb
        // does (rbb_assets::card_json): it carries what a .bbsa cannot, such
        // as the Brill card's `general.system = brill` and its ranges.
        if let Some(json) = rbb_assets::card_json(name) {
            return bridge_card::Card::from_json(&self.rules.vocab, json)
                .map(|(card, _)| card)
                .map_err(|e| BadRequest(format!("card: {name}: {e}")));
        }
        let Some(text) = rbb_assets::card(name) else {
            return Err(BadRequest(format!(
                "card: no stock card called {name:?} (stock cards: {})",
                Self::stock_cards().join(", ")
            )));
        };
        bridge_card::bbsa::import(&self.rules.vocab, text, Some(name))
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
        let engine = Arc::new(Engine::new(&ns_card, &ew_card, &self.rules));
        engines.insert(key, engine.clone());
        Ok(engine)
    }

    /// The call for `q.seat`. CPU-bound: call it off the async runtime.
    pub fn bid(&self, q: &BidQuery) -> Result<Answer, BidError> {
        let own = q.card.as_deref().unwrap_or(&self.default_card);
        let (ns, ew) = match side(q.seat) {
            0 => (own, self.default_card.as_str()),
            _ => (self.default_card.as_str(), own),
        };
        let engine = self.engine(ns, ew)?;

        let d = engine.bid(&q.hand, q.dealer, q.vul, q.scoring, &q.calls);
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

        // What the call shows to the table: the auction read with it.
        let mut calls = q.calls.clone();
        calls.push(d.call.clone());
        let read = engine.interpret(q.dealer, q.vul, q.scoring, &calls);
        let Some(step) = read.steps.last() else {
            return Err(BidError::Engine("the engine read no calls".into()));
        };
        let before = &d.auction.position;
        let after = &read.position;
        let seat = q.seat.to_index();
        let others = [1, 2, 3].map(|k| &after.knowledge[(seat + k) % 4]);
        let (was, now) = (before.side_state(q.seat), after.side_state(q.seat));
        let forcing = if now.forcing_by == Some(q.seat)
            && (was.forcing_by != Some(q.seat) || was.forcing != now.forcing)
        {
            now.forcing
        } else {
            Forcing::None
        };
        // With no rule for the hand the engine passes, and its text for that
        // ("No rule applies") is about the engine, not the hand: the
        // opponents are told "Pass" and what the pass shows.
        let description = if d.rule.is_none() && d.call.is_pass() {
            "Pass"
        } else {
            d.explanation.as_str()
        };
        let explanation = explain::explanation(&Shown {
            description,
            before: &before.knowledge[seat],
            after: &after.knowledge[seat],
            others,
            artificial: step.artificial,
            forcing,
            trump: now.trump.and_then(|t| match t {
                Strain::Clubs => Some(0),
                Strain::Diamonds => Some(1),
                Strain::Hearts => Some(2),
                Strain::Spades => Some(3),
                Strain::NoTrump => None,
            }),
        });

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
