//! Offline guide cards, embedded so `omen guide` needs no filesystem.

use crate::{Code, Diagnostic, Op, Response, closest};

/// Core topics in the order the overview lists them.
pub const TOPICS: &[&str] =
    &["syntax", "std", "effects", "keys", "time", "policies", "testing", "host"];

/// One screen of commands and a tiny model, shown without a topic.
pub const OVERVIEW: &str = include_str!("../guide/overview.md");

/// Looks a card up by topic or registered code.
pub fn card(name: &str) -> Option<&'static str> {
    match name {
        "syntax" => return Some(include_str!("../guide/syntax.md")),
        "std" => return Some(include_str!("../guide/std.md")),
        "effects" => return Some(include_str!("../guide/effects.md")),
        "keys" => return Some(include_str!("../guide/keys.md")),
        "time" => return Some(include_str!("../guide/time.md")),
        "policies" => return Some(include_str!("../guide/policies.md")),
        "testing" => return Some(include_str!("../guide/testing.md")),
        "host" => return Some(include_str!("../guide/host.md")),
        _ => {}
    }
    Code::parse(name).map(code_card)
}

/// Exhaustive by construction: a new code does not compile without a card.
fn code_card(code: Code) -> &'static str {
    match code {
        Code::ESyntax => include_str!("../guide/E-SYNTAX.md"),
        Code::EName => include_str!("../guide/E-NAME.md"),
        Code::EType => include_str!("../guide/E-TYPE.md"),
        Code::EUnit => include_str!("../guide/E-UNIT.md"),
        Code::ERefinement => include_str!("../guide/E-REFINEMENT.md"),
        Code::EProvenance => include_str!("../guide/E-PROVENANCE.md"),
        Code::EEffect => include_str!("../guide/E-EFFECT.md"),
        Code::EScenario => include_str!("../guide/E-SCENARIO.md"),
        Code::EClairvoyance => include_str!("../guide/E-CLAIRVOYANCE.md"),
        Code::ELinear => include_str!("../guide/E-LINEAR.md"),
        Code::EHorizon => include_str!("../guide/E-HORIZON.md"),
        Code::EKey => include_str!("../guide/E-KEY.md"),
        Code::ECycle => include_str!("../guide/E-CYCLE.md"),
        Code::EPolicy => include_str!("../guide/E-POLICY.md"),
        Code::EData => include_str!("../guide/E-DATA.md"),
        Code::ESupport => include_str!("../guide/E-SUPPORT.md"),
        Code::ENumeric => include_str!("../guide/E-NUMERIC.md"),
        Code::EBudget => include_str!("../guide/E-BUDGET.md"),
        Code::EReplay => include_str!("../guide/E-REPLAY.md"),
        Code::ECheck => include_str!("../guide/E-CHECK.md"),
        Code::ERequest => include_str!("../guide/E-REQUEST.md"),
        Code::EInternal => include_str!("../guide/E-INTERNAL.md"),
        Code::WLowEss => include_str!("../guide/W-LOW-ESS.md"),
        Code::WSurprise => include_str!("../guide/W-SURPRISE.md"),
        Code::WStaleFact => include_str!("../guide/W-STALE-FACT.md"),
        Code::WNontermination => include_str!("../guide/W-NONTERMINATION.md"),
        Code::WVacuousCheck => include_str!("../guide/W-VACUOUS-CHECK.md"),
        Code::WInconclusive => include_str!("../guide/W-INCONCLUSIVE.md"),
        Code::WDeclassify => include_str!("../guide/W-DECLASSIFY.md"),
        Code::WOracle => include_str!("../guide/W-ORACLE.md"),
        Code::WUnpaired => include_str!("../guide/W-UNPAIRED.md"),
    }
}

/// All card names, topics first.
pub fn names() -> impl Iterator<Item = &'static str> {
    TOPICS.iter().copied().chain(Code::ALL.iter().map(|c| c.as_str()))
}

/// Runs `omen guide`.
pub fn respond(topic: Option<&str>) -> Response {
    let Some(topic) = topic else {
        return Response::new(Op::Guide, Vec::new(), Some(OVERVIEW.to_string()));
    };
    if let Some(text) = card(topic) {
        return Response::new(Op::Guide, Vec::new(), Some(text.to_string()));
    }
    // Codes are often typed in lower case.
    if let Some(text) =
        card(&topic.to_ascii_uppercase()).or_else(|| card(&topic.to_ascii_lowercase()))
    {
        return Response::new(Op::Guide, Vec::new(), Some(text.to_string()));
    }
    let near = closest(topic, names());
    let mut diagnostic =
        Diagnostic::new(Code::ERequest, format!("No guide card is named `{topic}`."))
            .context("topic", topic)
            .context("topics", TOPICS.join(", "));
    if !near.is_empty() {
        diagnostic = diagnostic.context("candidates", near.join(", "));
        diagnostic = diagnostic.help(format!("Did you mean `{}`?", near.join("` or `")));
    }
    diagnostic = diagnostic
        .help(format!("Topics: {}. Every diagnostic code also has a card.", TOPICS.join(", ")));
    Response::new(Op::Guide, vec![diagnostic], None)
}
