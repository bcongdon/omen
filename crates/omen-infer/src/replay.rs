//! Tokens that name one result exactly, so that it can be reproduced.

use crate::session::{Session, Settings};
use omen_diag::{Code, Diagnostic, Phase};
use omen_types::parse_date;
use serde::{Deserialize, Serialize};
use serde_json::Value;

const PREFIX: &str = "om0_";
const DIGITS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// Fields in key order, which makes the JSON canonical.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct Token {
    pub as_of: String,
    pub data_digest: Option<String>,
    pub engine: String,
    pub mode: String,
    pub model_digest: String,
    /// `fail`, `witness` or `inconclusive`.
    pub outcome: String,
    /// Changed draws of a shrunken trace. Always empty so far.
    pub overrides: Vec<Value>,
    pub policy: Option<String>,
    pub root: String,
    pub seed: String,
    pub site: String,
    pub stratum: Vec<String>,
    pub trace_digest: String,
    /// `None` for a result about all worlds.
    pub world: Option<u64>,
    pub worlds: u64,
}

fn broken(message: &str, field: &str) -> Box<Diagnostic> {
    let d = Diagnostic::in_phase(Code::EReplay, Phase::Request, message);
    Box::new(d.context("field", field))
}

impl Token {
    pub fn encode(&self) -> String {
        let json = serde_json::to_string(self).expect("a token is plain data");
        let mut text = String::from(PREFIX);
        for chunk in json.as_bytes().chunks(3) {
            let bits = chunk.iter().fold(0u32, |n, b| n << 8 | u32::from(*b));
            let bits = bits << (8 * (3 - chunk.len()));
            for place in 0..=chunk.len() {
                text.push(DIGITS[(bits >> (18 - 6 * place) & 63) as usize] as char);
            }
        }
        text
    }

    /// # Errors
    /// Returns E-REPLAY for text that no encoder wrote.
    pub fn decode(text: &str) -> Result<Token, Box<Diagnostic>> {
        let malformed = || broken("This is not a replay token.", "token");
        let body = text.trim().strip_prefix(PREFIX).ok_or_else(malformed)?;
        let mut bytes = Vec::new();
        for chunk in body.as_bytes().chunks(4) {
            let digit = |b: &u8| DIGITS.iter().position(|d| d == b);
            let digits = chunk.iter().map(digit).collect::<Option<Vec<_>>>();
            let digits = digits.filter(|d| d.len() > 1).ok_or_else(malformed)?;
            let bits =
                digits.iter().fold(0u32, |n, d| n << 6 | *d as u32) << (6 * (4 - digits.len()));
            bytes.extend(&bits.to_be_bytes()[1..digits.len()]);
        }
        let token: Token = serde_json::from_slice(&bytes).map_err(|_| malformed())?;
        // One result has one token.
        if token.encode() != text.trim() {
            return Err(malformed());
        }
        Ok(token)
    }

    /// The run a token describes.
    ///
    /// # Errors
    /// Returns E-REPLAY when a field is out of range.
    pub fn settings(&self) -> Result<Settings, Box<Diagnostic>> {
        let invalid = |field| broken("This replay token holds an impossible value.", field);
        if !self.overrides.is_empty() {
            return Err(broken("This engine cannot replay a shrunken trace.", "overrides"));
        }
        if !(1..=crate::snapshot::MAX_WORLDS).contains(&self.worlds) {
            return Err(invalid("worlds"));
        }
        if self.world.is_some_and(|w| w >= self.worlds) {
            return Err(invalid("world"));
        }
        Ok(Settings {
            as_of: parse_date(&self.as_of).ok_or_else(|| invalid("asOf"))?,
            seed: self.seed.parse().map_err(|_| invalid("seed"))?,
            worlds: self.worlds,
            allow_unused_data: false,
            no_sweeps: false,
        })
    }

    /// Refuses a token from another engine, model or snapshot.
    ///
    /// # Errors
    /// Returns E-REPLAY naming the first field that differs.
    pub fn matches(&self, session: &Session) -> Result<(), Box<Diagnostic>> {
        let digest = |d: &Option<String>| d.clone().unwrap_or_else(|| "none".into());
        let pairs = [
            ("engine", self.engine.clone(), omen_mir::ENGINE.to_string()),
            ("modelDigest", self.model_digest.clone(), session.compiled.digest.clone()),
            ("dataDigest", digest(&self.data_digest), digest(&session.bound.digest)),
        ];
        for (field, recorded, current) in pairs {
            differs(field, &recorded, &current)?;
        }
        Ok(())
    }
}

/// Refuses a value that is not the recorded one.
pub fn differs(field: &str, recorded: &str, current: &str) -> Result<(), Box<Diagnostic>> {
    if recorded == current {
        return Ok(());
    }
    let message = format!("The replay differs from the recorded run in `{field}`.");
    let d = broken(&message, field).context("recorded", recorded).context("current", current);
    Err(Box::new(d))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn token(root: &str) -> Token {
        Token {
            as_of: "2030-01-01".into(),
            data_digest: None,
            engine: "omen".into(),
            mode: "always".into(),
            model_digest: "ab".into(),
            outcome: "fail".into(),
            overrides: vec![],
            policy: None,
            root: root.into(),
            seed: "18446744073709551615".into(),
            site: root.into(),
            stratum: vec!["Mix=A".into()],
            trace_digest: "cd".into(),
            world: Some(3),
            worlds: 10,
        }
    }

    #[test]
    fn tokens_round_trip() {
        for root in ["", "a", "ab", "abc", "check:m.é"] {
            let text = token(root).encode();
            assert!(text.starts_with("om0_") && !text.contains(['=', '+', '/']));
            assert_eq!(Token::decode(&text).unwrap(), token(root));
        }
        let json = serde_json::to_value(token("a")).unwrap();
        let keys: Vec<_> = serde_json::to_string(&token("a")).unwrap().into();
        // `Value` sorts its keys, so equal text means canonical order.
        assert_eq!(serde_json::to_vec(&json).unwrap(), keys);
    }

    #[test]
    fn old_rng_bundle_cannot_replay() {
        let mut old = token("check:m.fail");
        old.engine = "omen 0.1.0".into();
        let files = std::collections::BTreeMap::from([(
            "m.omn".into(),
            "check always fail { false }".into(),
        )]);
        let options = crate::Options { replay: Some(old.encode()), ..Default::default() };
        let response = crate::respond_test("m.omn", &files, &options, &[]);
        assert_eq!(response.exit as u8, 2);
        assert_eq!(response.diagnostics[0].code, Code::EReplay);
        assert_eq!(response.diagnostics[0].context["field"], "engine");
    }

    #[test]
    fn damaged_tokens_are_refused() {
        let text = token("a").encode();
        let bad = [
            "om0_".to_string(),
            "hello".into(),
            text[..text.len() - 3].into(),
            text.clone() + "A",
            text.replace("om0_", "om1_"),
            format!("{text}="),
        ];
        for text in bad {
            assert_eq!(Token::decode(&text).unwrap_err().code, Code::EReplay, "{text}");
        }
        let far = Token { world: Some(10), ..token("a") };
        assert_eq!(far.settings().unwrap_err().context["field"], "world");
    }
}
