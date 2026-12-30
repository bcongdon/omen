//! The inventory canaries of ADR 0005. Reuse of a token does not compile, so
//! these cover what the types cannot.

use omen_diag::{Code, Phase};
use omen_vm::inventory::*;
use omen_vm::{Fault, Num, Val};

fn lot(name: &str, quantity: i64, basis: i64) -> Description {
    Description {
        ledger: "main".into(),
        asset: "ACME".into(),
        lot: name.into(),
        quantity,
        basis,
        attributes: vec![("acquired".into(), Val::Date(10))],
    }
}

fn open(lots: &[Description]) -> (Ledger, Vec<Token>) {
    let mut ledger = Ledger::new(0);
    let tokens = ledger.issue("opening", lots).unwrap();
    (ledger, tokens)
}

fn one(lot: Description) -> (Ledger, Token) {
    let (ledger, mut tokens) = open(&[lot]);
    (ledger, tokens.pop().unwrap())
}

fn is(fault: &Fault, code: Code, phase: Phase) {
    assert_eq!((fault.code, fault.phase), (code, phase), "{}", fault.message);
}

fn names(ledger: &Ledger, tokens: &[Token]) -> Vec<String> {
    tokens.iter().map(|t| ledger.peek(t).id.lot.to_string()).collect()
}

#[test]
fn a_snapshot_is_issued_once() {
    let (mut ledger, tokens) = open(&[lot("a", 3, 10)]);
    is(&ledger.issue("opening", &[lot("b", 1, 1)]).unwrap_err(), Code::EData, Phase::Data);
    // Another alias for the same lots.
    is(&ledger.issue("alias", &[lot("a", 3, 10)]).unwrap_err(), Code::EData, Phase::Data);
    ledger.close(tokens).unwrap();
}

#[test]
fn a_bad_snapshot_issues_nothing() {
    let mut ledger = Ledger::new(0);
    for bad in [
        vec![lot("a", 1, 1), lot("a", 1, 1)],
        vec![lot("a", 1, 1), lot("b", 0, 1)],
        vec![lot("a", 1, -1)],
    ] {
        is(&ledger.issue("s", &bad).unwrap_err(), Code::EData, Phase::Data);
    }
    let mut twice = lot("a", 1, 1);
    twice.attributes.push(("acquired".into(), Val::Unit));
    is(&ledger.issue("s", &[twice]).unwrap_err(), Code::EData, Phase::Data);
    let tokens = ledger.issue("s", &[lot("a", 1, 1)]).unwrap();
    ledger.close(tokens).unwrap();
}

#[test]
fn peek_leaves_the_lot_and_disposal_ends_it() {
    let (mut ledger, token) = one(lot("a", 3, 10));
    assert_eq!(ledger.peek(&token).basis, 10);
    assert_eq!(ledger.peek(&token).basis, 10);
    assert_eq!(ledger.dispose(token).unwrap(), (3, 10));
    ledger.close(vec![]).unwrap();
}

#[test]
fn a_dropped_lot_fails_reconciliation() {
    let (ledger, tokens) = open(&[lot("a", 3, 10), lot("b", 2, 4)]);
    let mut tokens = tokens.into_iter();
    let kept = tokens.next().unwrap();
    drop(tokens);
    let fault = ledger.close(vec![kept]).unwrap_err();
    assert_eq!((&fault.context["issued"], &fault.context["accounted"]), (&"5".into(), &"3".into()));
    is(&fault, Code::ELinear, Phase::Vm);
}

#[test]
fn splitting_floors_the_first_basis_and_merging_restores_it() {
    let (mut ledger, token) = one(lot("a", 3, 10));
    let (first, second) = ledger.split(token, 1).unwrap();
    let (x, y) = (ledger.peek(&first), ledger.peek(&second));
    assert_eq!(((x.quantity, x.basis), (y.quantity, y.basis)), ((1, 3), (2, 7)));
    assert_eq!((x.id.path, y.id.path), (vec![0], vec![1]));
    let whole = ledger.merge(first, second).unwrap();
    let data = ledger.peek(&whole);
    assert_eq!((data.quantity, data.basis, data.id.path), (3, 10, vec![0, 2]));
    assert_eq!(data.origins, ["a".into()]);
    ledger.close(vec![whole]).unwrap();
}

#[test]
fn a_split_takes_a_proper_part() {
    for first in [0, -1, 100, 101] {
        let (mut ledger, token) = one(lot("a", 100, 5));
        let fault = ledger.split(token, first).unwrap_err();
        assert!(fault.context.contains_key("predicate"));
        is(&fault, Code::ENumeric, Phase::Vm);
    }
    let (mut ledger, token) = one(lot("a", i64::MAX, i64::MAX));
    let (first, second) = ledger.split(token, i64::MAX - 1).unwrap();
    assert_eq!(ledger.peek(&first).basis, i64::MAX - 1);
    ledger.close(vec![first, second]).unwrap();
}

#[test]
fn merging_needs_compatible_lots() {
    let mut other = lot("b", 1, 1);
    other.attributes[0].1 = Val::Date(11);
    let (mut ledger, mut tokens) = open(&[lot("a", 1, 1), other]);
    let (b, a) = (tokens.pop().unwrap(), tokens.pop().unwrap());
    is(&ledger.merge(a, b).unwrap_err(), Code::ELinear, Phase::Vm);

    let (mut ledger, mut tokens) = open(&[lot("a", i64::MAX, 1), lot("b", 1, 1)]);
    let (b, a) = (tokens.pop().unwrap(), tokens.pop().unwrap());
    is(&ledger.merge(a, b).unwrap_err(), Code::ENumeric, Phase::Vm);
}

#[test]
fn tokens_stay_in_their_execution() {
    // A replay of the same world is another execution.
    let (mut ledger, _kept) = one(lot("a", 3, 10));
    let foreign = || one(lot("a", 3, 10)).1;
    is(&ledger.split(foreign(), 1).unwrap_err(), Code::ELinear, Phase::Vm);
    is(&ledger.merge(foreign(), foreign()).unwrap_err(), Code::ELinear, Phase::Vm);
    is(&ledger.dispose(foreign()).unwrap_err(), Code::ELinear, Phase::Vm);
    is(&ledger.close(vec![foreign()]).unwrap_err(), Code::ELinear, Phase::Vm);
}

#[test]
fn sorting_permutes_and_taking_removes_one() {
    let (mut ledger, tokens) = open(&[lot("c", 1, 5), lot("b", 1, 9), lot("a", 1, 5)]);
    let by_basis = |m: &Metadata| Ok(Val::Num(Num::int(m.basis)));
    let sorted = ledger.sort_by(tokens, by_basis).unwrap();
    assert_eq!(names(&ledger, &sorted), ["a", "c", "b"]);
    let id = ledger.peek(&sorted[1]).id;
    let (chosen, rest) = ledger.take(sorted, &id);
    assert_eq!(names(&ledger, &rest), ["a", "b"]);
    let (none, rest) = ledger.take(rest, &id);
    assert!(none.is_none());
    assert_eq!(rest.len(), 2);
    ledger.dispose(chosen.unwrap()).unwrap();
    ledger.close(rest).unwrap();
}

#[test]
fn sort_keys_must_be_orderable() {
    let (mut ledger, tokens) = open(&[lot("a", 1, 1)]);
    is(&ledger.sort_by(tokens, |_| Ok(Val::Unit)).unwrap_err(), Code::EInternal, Phase::Vm);
}
