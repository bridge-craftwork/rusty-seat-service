#!/usr/bin/env python3
"""The seat API's §9 conformance checklist (docs/seat-api.txt), run against a
server the way Brill drives one: every seat asked in turn, the opponents'
explanations sent as `meanings`, then the play card by card, dummy's cards
asked of declarer.

    scripts/conformance.py http://localhost:8006
    scripts/conformance.py https://rusty-seat.bridge-craftwork.com --boards 4

Exits non-zero on the first failed check. Standard library only.
"""

import argparse
import json
import random
import sys
import time
import urllib.error
import urllib.parse
import urllib.request

SEATS = "NESW"
SUITS = "SHDC"
RANKS = "AKQJT98765432"
ORIGIN = "https://brill.aalborgdata.dk"
VULS = ["None", "NS", "EW", "All"]


class Fail(Exception):
    pass


def check(cond, what):
    if not cond:
        raise Fail(what)


def get(base, path, params):
    """GET with Brill's Origin: (status, json body, CORS header)."""
    url = f"{base}{path}?{urllib.parse.urlencode(params)}" if params else f"{base}{path}"
    req = urllib.request.Request(url, headers={"Origin": ORIGIN})
    try:
        with urllib.request.urlopen(req, timeout=300) as r:
            status, headers, body = r.status, r.headers, r.read()
    except urllib.error.HTTPError as e:
        status, headers, body = e.code, e.headers, e.read()
    try:
        data = json.loads(body) if body else None
    except json.JSONDecodeError:
        data = None
    return status, data, headers.get("Access-Control-Allow-Origin")


def deal(rng):
    deck = [s + r for s in SUITS for r in RANKS]
    rng.shuffle(deck)
    return {seat: deck[13 * i: 13 * i + 13] for i, seat in enumerate(SEATS)}


def pbn(cards):
    return ".".join(
        "".join(r for r in RANKS if s + r in cards) for s in SUITS
    )


def seat_at(start, offset):
    return SEATS[(SEATS.index(start) + offset) % 4]


def same_side(a, b):
    return SEATS.index(a) % 2 == SEATS.index(b) % 2


def legal_call(calls, call, caller):
    """Whether `call` is legal after `calls` (dealer first); caller's seat
    is given by the caller."""
    bids = [(i, c) for i, c in enumerate(calls) if c not in ("--", "Db", "Rd")]
    if call == "--":
        return True
    if call == "Db" or call == "Rd":
        if not bids:
            return False
        last = len(calls) - 1
        while last >= 0 and calls[last] == "--":
            last -= 1
        if last < 0:
            return False
        last_call = calls[last]
        last_caller_is_opp = (len(calls) - 1 - last) % 2 == 0
        if call == "Db":
            return last_call not in ("Db", "Rd", "--") and last_caller_is_opp
        return last_call == "Db" and last_caller_is_opp
    level, strain = int(call[0]), "CDHSN".index(call[1])
    if not bids:
        return 1 <= level <= 7
    _, last = bids[-1]
    return (level, strain) > (int(last[0]), "CDHSN".index(last[1]))


def auction_over(calls):
    if len(calls) == 4 and all(c == "--" for c in calls):
        return True
    return len(calls) >= 4 and any(c != "--" for c in calls) and calls[-3:] == ["--"] * 3


def contract(calls, dealer):
    """(level, strain, declarer) or None when passed out."""
    last = None
    for i, c in enumerate(calls):
        if c not in ("--", "Db", "Rd"):
            last = (i, c)
    if last is None:
        return None
    i, c = last
    side = seat_at(dealer, i)
    for j, d in enumerate(calls):
        caller = seat_at(dealer, j)
        if d not in ("--", "Db", "Rd") and d[1] == c[1] and same_side(caller, side):
            return int(c[0]), c[1], caller
    raise AssertionError("no declarer")


def meanings_for(seat, dealer, explanations):
    """The opponents' explanations, partner's and our own blank (§3); None
    when no entry carries text."""
    out = [
        "" if same_side(seat_at(dealer, i), seat) else e
        for i, e in enumerate(explanations)
    ]
    return json.dumps(out) if any(out) else None


def bid_board(base, board, dealer, vul, hands, matchtype, log):
    calls, explanations = [], []
    while not auction_over(calls):
        seat = seat_at(dealer, len(calls))
        params = {
            "seat": seat, "dealer": dealer, "vul": vul, "matchtype": matchtype,
            "board": board, "ctx": "".join(calls), "hand": pbn(hands[seat]),
        }
        m = meanings_for(seat, dealer, explanations)
        if m:
            params["meanings"] = m
        status, body, cors = get(base, "/bid", params)
        check(status == 200, f"/bid {params}: {status} {body}")
        check(cors, "/bid: no Access-Control-Allow-Origin")
        call = body["bid"]
        check(legal_call(calls, call, seat), f"/bid {params}: illegal {call}")
        explanation = body.get("explanation") or ""
        if call != "--":
            check(explanation, f"/bid {params}: {call} without explanation")
        log(f"  {seat} {call:3} {'!' if body.get('alert') else ' '} {explanation}")
        calls.append(call)
        explanations.append(explanation)
    return calls, explanations


def play_board(base, board, dealer, vul, hands, calls, explanations, matchtype, log):
    level, strain, declarer = contract(calls, dealer)
    dummy = seat_at(declarer, 2)
    trump = None if strain == "N" else strain
    ctx = "".join(calls)
    held = {s: set(h) for s, h in hands.items()}
    played, leader, trick, tricks = [], seat_at(declarer, 1), [], {"NS": 0, "EW": 0}
    log(f"  contract {level}{strain} by {declarer}, {matchtype}")

    for n in range(52):
        player = seat_at(leader, len(trick))
        asked = declarer if player == dummy else player
        params = {
            "seat": asked, "dealer": dealer, "vul": vul, "matchtype": matchtype,
            "board": board, "ctx": ctx, "hand": pbn(hands[asked]),
        }
        m = meanings_for(asked, dealer, explanations)
        if m:
            params["meanings"] = m
        if n == 0:
            status, body, cors = get(base, "/lead", params)
            path = "/lead"
        else:
            params["dummy"] = pbn(hands[dummy])
            params["played"] = "".join(played)
            status, body, cors = get(base, "/play", params)
            path = "/play"
        check(status == 200, f"{path} card {n + 1}: {status} {body}")
        check(cors, f"{path}: no Access-Control-Allow-Origin")
        card = body.get("card")
        check(card in held[player], f"{path} card {n + 1}: {card} not held by {player}")
        if trick:
            led = trick[0][1][0]
            if any(c[0] == led for c in held[player]):
                check(card[0] == led, f"{path} card {n + 1}: {player} revoked {card}")
        held[player].discard(card)
        played.append(card)
        trick.append((player, card))
        if len(trick) == 4:
            def power(pc):
                _, c = pc
                if trump and c[0] == trump:
                    return 100 - RANKS.index(c[1])
                if c[0] == trick[0][1][0]:
                    return 50 - RANKS.index(c[1])
                return -1
            winner = max(trick, key=power)[0]
            tricks["NS" if winner in "NS" else "EW"] += 1
            leader, trick = winner, []
    side = "NS" if declarer in "NS" else "EW"
    log(f"  declarer took {tricks[side]} tricks (needed {level + 6})")
    return played


def checks_once(base, log):
    log("GET /")
    status, _, cors = get(base, "/", None)
    check(status == 200, f"GET /: {status}")
    check(cors, "GET /: no Access-Control-Allow-Origin")

    s8 = {"seat": "S", "dealer": "N", "vul": "NS", "board": "7", "ctx": "1S--",
          "hand": "T73.762.A54.Q985"}
    log("same request twice; meanings and partnerMeanings; matchtype variants")
    first = get(base, "/bid", s8)[1]
    check(get(base, "/bid", s8)[1] == first, "same /bid twice gave different answers")
    for extra in [{"matchtype": "MP"}, {"matchtype": "IMP"}, {},
                  {"meanings": '["","",""]'},
                  {"meanings": '["","x"]', "partnerMeanings": "true"}]:
        status, body, _ = get(base, "/bid", {**s8, **extra})
        check(status == 200, f"/bid with {extra}: {status} {body}")

    log("malformed requests")
    for params in [
        {k: v for k, v in s8.items() if k != "hand"},
        {**s8, "seat": "W"},
        {**s8, "ctx": "1S-"},
        {**s8, "hand": "T73.762.A54.Q98"},
        {**s8, "vul": "Sometimes"},
    ]:
        status, body, cors = get(base, "/bid", params)
        check(400 <= status < 600, f"/bid {params}: {status}, expected an error")
        check(isinstance(body, dict) and body.get("error"), f"/bid {params}: no error field")
        check(cors, "/bid error: no Access-Control-Allow-Origin")


def main():
    ap = argparse.ArgumentParser(description=__doc__.split("\n")[0])
    ap.add_argument("base", help="the server's base URL")
    ap.add_argument("--boards", type=int, default=2)
    ap.add_argument("--seed", type=int, default=7)
    ap.add_argument("--quiet", action="store_true")
    args = ap.parse_args()
    base = args.base.rstrip("/")
    log = (lambda *_: None) if args.quiet else print
    rng = random.Random(args.seed)

    started = time.time()
    try:
        checks_once(base, log)
        board, played_boards = 0, 0
        while played_boards < args.boards:
            board += 1
            dealer, vul = SEATS[(board - 1) % 4], VULS[(board - 1) % 4]
            matchtype = "MP" if played_boards % 2 else "IMP"
            hands = deal(rng)
            log(f"board {board}: dealer {dealer}, vul {vul}")
            calls, explanations = bid_board(base, board, dealer, vul, hands, matchtype, log)
            if contract(calls, dealer) is None:
                log("  passed out")
                continue
            play_board(base, board, dealer, vul, hands, calls, explanations, matchtype, log)
            played_boards += 1
    except Fail as e:
        print(f"FAIL: {e}", file=sys.stderr)
        sys.exit(1)
    print(f"PASS: {args.boards} boards bid and played, {time.time() - started:.0f}s")


if __name__ == "__main__":
    main()
