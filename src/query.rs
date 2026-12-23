//! The seat API's query encodings (docs/seat-api.txt §3), parsed into the
//! engine's types. Every problem is a `BadRequest` naming the parameter, which
//! the handlers return as a non-2xx `{"error": ...}` (§6): never a guessed
//! call.

use std::collections::HashMap;
use std::fmt;

use bridge_types::{Auction, Call, Direction, Hand, ScoringMethod, Strain, Vulnerability};

/// A malformed request, with the message for the `error` field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BadRequest(pub String);

impl fmt::Display for BadRequest {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl std::error::Error for BadRequest {}

type Result<T> = std::result::Result<T, BadRequest>;

fn bad<T>(message: impl Into<String>) -> Result<T> {
    Err(BadRequest(message.into()))
}

/// The raw query parameters, decoded.
pub type Params = HashMap<String, String>;

fn required<'a>(params: &'a Params, name: &str) -> Result<&'a str> {
    match params.get(name) {
        Some(v) => Ok(v),
        None => bad(format!("Missing '{name}' parameter")),
    }
}

/// The first of several aliases that is present (`board` / `dealno`).
fn first_of<'a>(params: &'a Params, names: &[&str]) -> Option<&'a str> {
    names
        .iter()
        .find_map(|n| params.get(*n).map(String::as_str))
}

/// A `/bid` request.
#[derive(Debug, Clone, PartialEq)]
pub struct BidQuery {
    pub hand: Hand,
    pub seat: Direction,
    pub dealer: Direction,
    /// The calls so far, from the dealer; legal, and not a finished auction.
    pub calls: Vec<Call>,
    pub vul: Vulnerability,
    /// `IMP` or `Matchpoints`.
    pub scoring: ScoringMethod,
    /// Opaque, for the logs (`board`, or BEN's `dealno`).
    pub board: Option<String>,
    /// A stock card name, overriding the service's default (our extra, §11).
    pub card: Option<String>,
    /// ABRA's `ourSystem` (seat-api, "Be told the systems"): one of the
    /// names `GET /` lists as `playsSystems`; the bidder answers 400 to any
    /// other. Wins over `card`.
    pub our_system: Option<String>,
    /// The opponents' announced meanings (§3, §5), one per `ctx` call, `""`
    /// where none was given or it was withheld. All blank when the parameter
    /// is absent (the host sends it only when some entry has text). Empty
    /// when it is unreadable: unknown.
    pub meanings: Vec<String>,
    /// Who sits where, and the event (§3, *Players*), when the host sends
    /// them: we ask for them in `GET /` (`"players": true`).
    pub players: Players,
}

/// The players by compass seat and the event (§3, *Players*): the names a
/// PBN puts in `[North]`..`[West]` and `[Event]`. Free-text labels, not
/// identifiers; a seat the host cannot name is `None`. Allowed information
/// at the table, like the opponents' card: kept for the records now, and
/// for reading each opponent by who it is (its doubling skill) later.
#[derive(Debug, Clone, Default, PartialEq, Eq, serde::Serialize)]
pub struct Players {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub north: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub east: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub south: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub west: Option<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub event: Option<String>,
}

impl Players {
    /// From a request's `north`, `east`, `south`, `west` and `event`
    /// (trimmed; empty is absent). Never an error: they only label.
    pub fn parse(params: &Params) -> Self {
        let get = |name: &str| {
            params
                .get(name)
                .map(|v| v.trim().to_string())
                .filter(|v| !v.is_empty())
        };
        Players {
            north: get("north"),
            east: get("east"),
            south: get("south"),
            west: get("west"),
            event: get("event"),
        }
    }

    /// The name in `seat`, if the host sent one.
    pub fn at(&self, seat: Direction) -> Option<&str> {
        match seat {
            Direction::North => self.north.as_deref(),
            Direction::East => self.east.as_deref(),
            Direction::South => self.south.as_deref(),
            Direction::West => self.west.as_deref(),
        }
    }

    /// Whether the host named anyone.
    pub fn is_empty(&self) -> bool {
        self == &Players::default()
    }
}

impl BidQuery {
    /// Reads a `/bid` query. `meanings` is read leniently (an unreadable
    /// value is dropped with a warning, never a 400: it only makes the
    /// answer better); `partnerMeanings` is ignored, since partner's
    /// entries are never used.
    pub fn parse(params: &Params) -> Result<Self> {
        let hand = parse_hand(required(params, "hand")?, "hand")?;
        let seat = parse_seat(required(params, "seat")?, "seat")?;
        let dealer = parse_seat(required(params, "dealer")?, "dealer")?;
        let calls = parse_ctx(required(params, "ctx")?, dealer)?;
        let vul = parse_vul(required(params, "vul")?)?;
        let scoring = parse_matchtype(params);

        let mut auction = Auction::new(dealer);
        for c in &calls {
            auction.add_call(c.clone());
        }
        if auction.is_complete() {
            return bad("ctx: the auction is already over");
        }
        let due = auction.next_caller();
        if seat != due {
            return bad(format!(
                "seat {} disagrees with dealer {} and ctx ({} calls): {} is to call",
                seat.to_char(),
                dealer.to_char(),
                calls.len(),
                due.to_char()
            ));
        }

        Ok(Self {
            hand,
            seat,
            dealer,
            vul,
            scoring,
            board: first_of(params, &["board", "dealno"]).map(str::to_string),
            card: params
                .get("card")
                .map(|c| c.trim().to_string())
                .filter(|c| !c.is_empty()),
            our_system: params
                .get("ourSystem")
                .map(|c| c.trim().to_string())
                .filter(|c| !c.is_empty()),
            // Absent means the host had no text for any call (seat-api §3):
            // the opponents announced nothing, so a full blank array, not
            // "unknown". The engine then reads a bare runout as natural.
            meanings: params.get("meanings").map_or_else(
                || vec![String::new(); calls.len()],
                |m| parse_meanings(m, calls.len()),
            ),
            players: Players::parse(params),
            calls,
        })
    }
}

/// `meanings`: a JSON array of strings index-aligned with `ctx`. Kept
/// aligned: a short array is padded with `""`, a long one cut, a non-string
/// entry read as `""`. Not an array at all: nothing.
pub fn parse_meanings(text: &str, calls: usize) -> Vec<String> {
    let Ok(serde_json::Value::Array(items)) = serde_json::from_str::<serde_json::Value>(text)
    else {
        tracing::warn!(event = "meanings_unreadable", meanings = %text);
        return Vec::new();
    };
    let mut out: Vec<String> = items
        .into_iter()
        .map(|v| v.as_str().map(|s| s.trim().to_string()).unwrap_or_default())
        .take(calls)
        .collect();
    out.resize(calls, String::new());
    out
}

/// `N`, `E`, `S` or `W` (lowercase accepted).
pub fn parse_seat(text: &str, name: &str) -> Result<Direction> {
    let mut chars = text.trim().chars();
    match (chars.next(), chars.next()) {
        (Some(c), None) => Direction::from_char(c.to_ascii_uppercase())
            .map_or_else(|| bad(format!("{name}: {text:?} is not N, E, S or W")), Ok),
        _ => bad(format!("{name}: {text:?} is not N, E, S or W")),
    }
}

/// The original 13 cards, `S.H.D.C`, ranks `AKQJT98765432`, a void an empty
/// run. `_` is accepted for `.`.
pub fn parse_hand(text: &str, name: &str) -> Result<Hand> {
    let pbn = text.trim().replace('_', ".");
    if pbn.split('.').count() != 4 {
        return bad(format!(
            "{name}: {text:?} is not four suits S.H.D.C separated by '.'"
        ));
    }
    let Some(hand) = Hand::from_pbn(&pbn) else {
        return bad(format!(
            "{name}: {text:?} is not a hand (ranks are AKQJT98765432)"
        ));
    };
    let cards = hand.cards();
    for (i, c) in cards.iter().enumerate() {
        if cards[..i].contains(c) {
            return bad(format!("{name}: {c} appears twice"));
        }
    }
    if hand.len() != 13 {
        return bad(format!("{name}: {} cards, not 13", hand.len()));
    }
    Ok(hand)
}

/// One `ctx` token: `1C`..`7N`, `--`, `Db`, `Rd` (case-insensitive).
fn parse_call_token(token: &str) -> Option<Call> {
    match token.to_ascii_uppercase().as_str() {
        "--" => return Some(Call::Pass),
        "DB" => return Some(Call::Double),
        "RD" => return Some(Call::Redouble),
        _ => {}
    }
    let mut chars = token.chars();
    let level = chars.next()?.to_digit(10)? as u8;
    if !(1..=7).contains(&level) {
        return None;
    }
    let strain = match chars.next()?.to_ascii_uppercase() {
        'C' => Strain::Clubs,
        'D' => Strain::Diamonds,
        'H' => Strain::Hearts,
        'S' => Strain::Spades,
        'N' => Strain::NoTrump,
        _ => return None,
    };
    Some(Call::bid(level, strain))
}

/// A call as a `ctx` token: `1S`, `1N`, `--`, `Db`, `Rd`.
pub fn ctx_token(call: &Call) -> String {
    match call {
        Call::Pass => "--".into(),
        Call::Double => "Db".into(),
        Call::Redouble => "Rd".into(),
        Call::Bid { level, strain } => {
            let s = match strain {
                Strain::Clubs => 'C',
                Strain::Diamonds => 'D',
                Strain::Hearts => 'H',
                Strain::Spades => 'S',
                Strain::NoTrump => 'N',
            };
            format!("{level}{s}")
        }
        // Not calls a seat makes.
        other => other.to_pbn(),
    }
}

/// The auction: two-character tokens from the dealer, no separators, each
/// call legal where it stands. The empty string is no calls yet.
pub fn parse_ctx(text: &str, dealer: Direction) -> Result<Vec<Call>> {
    let text = text.trim();
    if !text.is_ascii() || !text.len().is_multiple_of(2) {
        return bad(format!(
            "ctx: {text:?} is not two-character tokens (1S, 1N, --, Db, Rd)"
        ));
    }
    let mut auction = Auction::new(dealer);
    let mut calls = Vec::with_capacity(text.len() / 2);
    for (i, token) in text.as_bytes().chunks(2).enumerate() {
        // ASCII, so every chunk is a str.
        let token = std::str::from_utf8(token).unwrap();
        let n = i + 1;
        let Some(call) = parse_call_token(token) else {
            return bad(format!(
                "ctx: call {n} {token:?} is not a call (1C..7N, --, Db, Rd)"
            ));
        };
        if auction.is_complete() {
            return bad(format!(
                "ctx: call {n} {token:?} follows the end of the auction"
            ));
        }
        if !auction.is_legal(&call) {
            return bad(format!(
                "ctx: call {n} {token:?} is not legal there ({} to call)",
                auction.next_caller().to_char()
            ));
        }
        auction.add_call(call.clone());
        calls.push(call);
    }
    Ok(calls)
}

/// `None`, `NS`, `EW`, `All`; `Both` for `All` and the empty value for `None`.
pub fn parse_vul(text: &str) -> Result<Vulnerability> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(Vulnerability::None);
    }
    match text.to_ascii_uppercase().as_str() {
        "NONE" => Ok(Vulnerability::None),
        "NS" => Ok(Vulnerability::NorthSouth),
        "EW" => Ok(Vulnerability::EastWest),
        "ALL" | "BOTH" => Ok(Vulnerability::Both),
        _ => bad(format!("vul: {text:?} is not None, NS, EW or All")),
    }
}

/// `matchtype`, or its aliases `tournament` (BEN) and `scoring` (Lia):
/// matchpoints for `MP`, `matchpoint(s)` or `pairs`, IMPs for anything else
/// and when absent.
pub fn parse_matchtype(params: &Params) -> ScoringMethod {
    match first_of(params, &["matchtype", "tournament", "scoring"])
        .map(|s| s.trim().to_ascii_lowercase())
        .as_deref()
    {
        Some("mp" | "matchpoint" | "matchpoints" | "pairs") => ScoringMethod::Matchpoints,
        _ => ScoringMethod::IMP,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(pairs: &[(&str, &str)]) -> Params {
        pairs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect()
    }

    fn calls(pbn: &str) -> Vec<Call> {
        pbn.split_whitespace()
            .map(|c| Call::from_pbn(c).unwrap())
            .collect()
    }

    // ── hand ──

    #[test]
    fn hand_plain() {
        let h = parse_hand("AKQ2.J54.T98.762", "hand").unwrap();
        assert_eq!(h.len(), 13);
        assert_eq!(h.to_pbn(), "AKQ2.J54.T98.762");
    }

    #[test]
    fn hand_voids() {
        let h = parse_hand("AKQJT98765432...", "hand").unwrap();
        assert_eq!(h.to_pbn(), "AKQJT98765432...");
        // The spec's own void example (.KQJ.AKQJ.AKQJT) has 12 cards.
        let h = parse_hand(".KQJ2.AKQJ.AKQJT", "hand").unwrap();
        assert_eq!(h.to_pbn(), ".KQJ2.AKQJ.AKQJT");
    }

    #[test]
    fn hand_underscores() {
        let h = parse_hand("AKQ2_J54_T98_762", "hand").unwrap();
        assert_eq!(h.to_pbn(), "AKQ2.J54.T98.762");
    }

    #[test]
    fn hand_lowercase() {
        let h = parse_hand("akq2.j54.t98.762", "hand").unwrap();
        assert_eq!(h.to_pbn(), "AKQ2.J54.T98.762");
    }

    #[test]
    fn hand_errors() {
        let err = |t: &str| parse_hand(t, "hand").unwrap_err().0;
        assert!(err("AKQ2.J54.T98.76").contains("12 cards"));
        assert!(err("AKQ2.J54.T98.7622").contains("appears twice"));
        assert!(err("AKQ2.J54.T98").contains("four suits"));
        assert!(err("AKQ2.J54.T98.762.").contains("four suits"));
        assert!(err("AKQ2.J54.T98.76X").contains("not a hand"));
        assert!(err("").contains("four suits"));
    }

    // ── seat ──

    #[test]
    fn seats() {
        assert_eq!(parse_seat("N", "seat").unwrap(), Direction::North);
        assert_eq!(parse_seat("w", "seat").unwrap(), Direction::West);
        assert!(parse_seat("", "seat").is_err());
        assert!(parse_seat("NS", "seat").is_err());
        assert!(parse_seat("X", "seat").is_err());
    }

    // ── ctx ──

    #[test]
    fn ctx_empty() {
        assert!(parse_ctx("", Direction::North).unwrap().is_empty());
    }

    #[test]
    fn ctx_tokens() {
        assert_eq!(
            parse_ctx("1S--2H--2S----Db", Direction::North).unwrap(),
            calls("1S Pass 2H Pass 2S Pass Pass X")
        );
        assert_eq!(
            parse_ctx("1N--2CDbRd", Direction::South).unwrap(),
            calls("1NT Pass 2C X XX")
        );
        // Case-insensitive.
        assert_eq!(
            parse_ctx("1s--2hDB", Direction::East).unwrap(),
            calls("1S Pass 2H X")
        );
    }

    #[test]
    fn ctx_errors() {
        let err = |t: &str| parse_ctx(t, Direction::North).unwrap_err().0;
        assert!(err("1S-").contains("two-character"));
        assert!(err("1S--2X").contains("call 3 \"2X\" is not a call"));
        assert!(err("8S").contains("not a call"));
        assert!(err("1NT-").contains("not a call"));
        assert!(err("1S1C").contains("not legal"));
        assert!(err("Db").contains("not legal"));
        assert!(err("1S--Rd").contains("not legal"));
        assert!(err("1S------1N").contains("follows the end"));
        assert!(err("1S−−").contains("two-character"));
    }

    #[test]
    fn ctx_tokens_round_trip() {
        let text = "1S--2NDbRd--3C--4H--7N";
        let calls = parse_ctx(text, Direction::North).unwrap();
        let back: String = calls.iter().map(ctx_token).collect();
        assert_eq!(back, text);
    }

    // ── vul ──

    #[test]
    fn vul_synonyms() {
        assert_eq!(parse_vul("None").unwrap(), Vulnerability::None);
        assert_eq!(parse_vul("").unwrap(), Vulnerability::None);
        assert_eq!(parse_vul("NS").unwrap(), Vulnerability::NorthSouth);
        assert_eq!(parse_vul("ew").unwrap(), Vulnerability::EastWest);
        assert_eq!(parse_vul("All").unwrap(), Vulnerability::Both);
        assert_eq!(parse_vul("Both").unwrap(), Vulnerability::Both);
        assert!(parse_vul("Love").is_err());
        assert!(parse_vul("N-S").is_err());
    }

    // ── matchtype ──

    #[test]
    fn matchtype_aliases() {
        let mt = |pairs: &[(&str, &str)]| parse_matchtype(&params(pairs));
        assert_eq!(mt(&[]), ScoringMethod::IMP);
        assert_eq!(mt(&[("matchtype", "IMP")]), ScoringMethod::IMP);
        assert_eq!(mt(&[("matchtype", "MP")]), ScoringMethod::Matchpoints);
        assert_eq!(mt(&[("matchtype", "mp")]), ScoringMethod::Matchpoints);
        for v in ["matchpoint", "Matchpoints", "pairs"] {
            assert_eq!(mt(&[("matchtype", v)]), ScoringMethod::Matchpoints, "{v}");
        }
        assert_eq!(mt(&[("tournament", "MP")]), ScoringMethod::Matchpoints);
        assert_eq!(mt(&[("scoring", "MP")]), ScoringMethod::Matchpoints);
        assert_eq!(mt(&[("matchtype", "teams")]), ScoringMethod::IMP);
        assert_eq!(mt(&[("matchtype", "")]), ScoringMethod::IMP);
        // `matchtype` wins over the aliases.
        assert_eq!(
            mt(&[("matchtype", "IMP"), ("tournament", "MP")]),
            ScoringMethod::IMP
        );
    }

    // ── a whole /bid query ──

    /// §8: South's first call, board 7.
    fn s8_south() -> Params {
        params(&[
            ("seat", "S"),
            ("dealer", "N"),
            ("vul", "NS"),
            ("matchtype", "IMP"),
            ("board", "7"),
            ("ctx", "1S--"),
            ("hand", "T73.762.A54.Q985"),
        ])
    }

    #[test]
    fn bid_query_worked_example() {
        let q = BidQuery::parse(&s8_south()).unwrap();
        assert_eq!(q.seat, Direction::South);
        assert_eq!(q.dealer, Direction::North);
        assert_eq!(q.calls, calls("1S Pass"));
        assert_eq!(q.vul, Vulnerability::NorthSouth);
        assert_eq!(q.scoring, ScoringMethod::IMP);
        assert_eq!(q.board.as_deref(), Some("7"));
        assert_eq!(q.card, None);
        assert_eq!(q.hand.to_pbn(), "T73.762.A54.Q985");
    }

    #[test]
    fn bid_query_meanings_unreadable() {
        let mut p = s8_south();
        p.insert("meanings".into(), r#"["","not json"#.into());
        p.insert("partnerMeanings".into(), "true".into());
        let q = BidQuery::parse(&p).unwrap();
        assert!(q.meanings.is_empty());
    }

    #[test]
    fn bid_query_meanings_aligned() {
        let mut p = s8_south();
        p.insert("meanings".into(), r#"["5+ spades, 12-21 HCP"]"#.into());
        let q = BidQuery::parse(&p).unwrap();
        assert_eq!(
            q.meanings,
            vec!["5+ spades, 12-21 HCP".to_string(), String::new()]
        );
        assert_eq!(
            parse_meanings(r#"["a", 3, "b", "c"]"#, 2),
            vec!["a".to_string(), String::new()]
        );
    }

    #[test]
    fn bid_query_meanings_absent_is_all_blank() {
        // s8_south has two calls (1S Pass) and no `meanings`.
        let q = BidQuery::parse(&s8_south()).unwrap();
        assert_eq!(q.meanings, vec![String::new(); 2]);
    }

    #[test]
    fn bid_query_extras() {
        let mut p = s8_south();
        p.remove("board");
        p.insert("dealno".into(), "12".into());
        p.insert("card".into(), " 21GF-GIB ".into());
        let q = BidQuery::parse(&p).unwrap();
        assert_eq!(q.board.as_deref(), Some("12"));
        assert_eq!(q.card.as_deref(), Some("21GF-GIB"));
        p.insert("card".into(), "".into());
        assert_eq!(BidQuery::parse(&p).unwrap().card, None);
    }

    #[test]
    fn bid_query_seat_must_agree() {
        let mut p = s8_south();
        p.insert("seat".into(), "W".into());
        let e = BidQuery::parse(&p).unwrap_err().0;
        assert_eq!(
            e,
            "seat W disagrees with dealer N and ctx (2 calls): S is to call"
        );
        // Dealer to call on an empty auction.
        let mut p = s8_south();
        p.insert("ctx".into(), "".into());
        p.insert("seat".into(), "N".into());
        assert!(BidQuery::parse(&p).is_ok());
    }

    #[test]
    fn bid_query_auction_over() {
        let mut p = s8_south();
        p.insert("ctx".into(), "1S------".into());
        p.insert("seat".into(), "N".into());
        assert_eq!(
            BidQuery::parse(&p).unwrap_err().0,
            "ctx: the auction is already over"
        );
    }

    #[test]
    fn bid_query_missing() {
        for name in ["hand", "seat", "dealer", "ctx", "vul"] {
            let mut p = s8_south();
            p.remove(name);
            assert_eq!(
                BidQuery::parse(&p).unwrap_err().0,
                format!("Missing '{name}' parameter")
            );
        }
        // matchtype and board are optional.
        let mut p = s8_south();
        p.remove("matchtype");
        p.remove("board");
        let q = BidQuery::parse(&p).unwrap();
        assert_eq!(q.scoring, ScoringMethod::IMP);
        assert_eq!(q.board, None);
    }

    #[test]
    fn bid_query_players() {
        let q = BidQuery::parse(&s8_south()).unwrap();
        assert!(q.players.is_empty());
        let mut p = s8_south();
        for (k, v) in [
            ("north", "Brill"),
            ("east", " WBridge5 "),
            ("south", "Rusty"),
            ("west", ""),
            ("event", "Robot match"),
        ] {
            p.insert(k.into(), v.into());
        }
        let q = BidQuery::parse(&p).unwrap();
        assert_eq!(q.players.at(Direction::North), Some("Brill"));
        assert_eq!(q.players.at(Direction::East), Some("WBridge5"));
        assert_eq!(q.players.at(Direction::South), Some("Rusty"));
        // An empty name is a seat the host could not name.
        assert_eq!(q.players.at(Direction::West), None);
        assert_eq!(q.players.event.as_deref(), Some("Robot match"));
        assert_eq!(
            serde_json::to_value(&q.players).unwrap(),
            serde_json::json!({"north": "Brill", "east": "WBridge5", "south": "Rusty", "event": "Robot match"})
        );
    }
}
