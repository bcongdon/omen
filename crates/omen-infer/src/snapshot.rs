//! What a host hands a run: snapshot entries and options, validated before any
//! world starts. The rules are in `docs/spec/HOST_ABI.md`, "Hooks and fixtures".

mod table;

use crate::Options;
use omen_diag::{Code, Diagnostic, Op, Phase};
use omen_mir::{CodeId, Domain, Hook, HookId, Layout, Module, TypeId};
use omen_types::{Rational, parse_date, show_date};
use omen_vm::{Num, Val, Version};
use serde::de::{DeserializeSeed, Error as _, MapAccess, SeqAccess, Visitor};
use serde_json::{Map, Value};
use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::sync::Arc;

/// Largest accepted `--worlds`.
pub const MAX_WORLDS: u64 = 10_000_000;

const DAY: i64 = 86_400;
/// Largest integer every JSON reader keeps exact.
const SAFE: i64 = (1 << 53) - 1;
const FIELDS: [&str; 8] =
    ["hook", "schema", "standing", "source_uri", "synced_at", "max_age_days", "n", "value"];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Standing {
    Fact,
    /// Fitted from `n` observations.
    Calibrated {
        n: u64,
    },
}

/// The provider chosen for one hook.
#[derive(Clone, Debug, PartialEq)]
pub struct Entry {
    pub hook: String,
    pub value: Val,
    pub standing: Standing,
    pub source_uri: String,
    /// A table says nothing about when it was read, so it never goes stale.
    pub synced_at: Option<String>,
    pub stale: bool,
    pub max_age_days: Option<u64>,
}

/// Frozen data for one run. Both lists are indexed by [`HookId`] and hold
/// nothing for hooks that are not reachable.
#[derive(Clone, Debug, PartialEq)]
pub struct Bound {
    pub values: Vec<Option<Val>>,
    pub entries: Vec<Option<Entry>>,
    /// Absent when no hook is reachable.
    pub digest: Option<String>,
    pub warnings: Vec<Diagnostic>,
}

/// Runs a refinement predicate on a decoded base value.
pub type Refine<'a> = &'a dyn Fn(CodeId, Val) -> Result<bool, String>;

fn data_error(message: impl Into<String>, path: &str) -> Diagnostic {
    Diagnostic::in_phase(Code::EData, Phase::Data, message).context("path", path)
}

/// Chooses a provider for every reachable hook: the host's entry or table, or
/// else the fixture. `as_of` counts days since 1970-01-01. `ignore_unused` skips
/// what is supplied for hooks that are not reachable, which then reach neither values nor digest.
///
/// # Errors
/// Returns every independent problem, at most one per entry.
pub fn bind(
    module: &Module,
    reachable: &[HookId],
    as_of: i64,
    data: &[Value],
    ignore_unused: bool,
    refine: Refine,
) -> Result<Bound, Vec<Diagnostic>> {
    let reachable: BTreeSet<HookId> = reachable.iter().copied().collect();
    let mut entries: Vec<Option<Entry>> = vec![None; module.hooks.len()];
    let mut offered = BTreeSet::new();
    let mut ignored = BTreeSet::new();
    let mut problems = Vec::new();
    let decoder = Decoder { module, refine };
    for (index, item) in data.iter().enumerate() {
        let path = format!("/{index}");
        if item.get("format").is_some() {
            let found =
                decoder.table(&reachable, &mut offered, &mut ignored, ignore_unused, item, &path);
            match found {
                Ok(Some((id, entry))) => entries[id.index()] = Some(entry),
                Ok(None) => {}
                Err(problem) => problems.push(*problem),
            }
            continue;
        }
        if ignore_unused {
            match decoder.unused(&reachable, &mut ignored, item, &path) {
                Ok(false) => {}
                Ok(true) => continue,
                Err(problem) => {
                    problems.push(*problem);
                    continue;
                }
            }
        }
        match decoder.entry(&reachable, &mut offered, as_of, item, &path) {
            Ok((id, entry)) => entries[id.index()] = Some(entry),
            Err(problem) => problems.push(*problem),
        }
    }
    for id in &reachable {
        if offered.contains(id) {
            continue;
        }
        match decoder.fixture(&module.hooks[id.index()], as_of) {
            Ok(entry) => entries[id.index()] = Some(entry),
            Err(problem) => problems.push(*problem),
        }
    }
    let warnings: Vec<Diagnostic> =
        entries.iter().flatten().filter(|e| e.stale).map(stale_warning).collect();
    if !problems.is_empty() {
        problems.extend(warnings);
        return Err(problems);
    }
    let values = entries.iter().map(|e| e.as_ref().map(|e| e.value.clone())).collect();
    let digest = digest(module, &entries);
    Ok(Bound { values, entries, digest, warnings })
}

fn stale_warning(entry: &Entry) -> Diagnostic {
    let limit = entry.max_age_days.unwrap_or_default();
    let message = format!("`{}` is older than its limit of {limit} days.", entry.hook);
    Diagnostic::new(Code::WStaleFact, message)
        .context("hook", entry.hook.clone())
        .context("synced_at", entry.synced_at.clone().unwrap_or_default())
        .context("max_age_days", limit.to_string())
}

type Decoded<T> = Result<T, Box<Diagnostic>>;

struct Decoder<'a> {
    module: &'a Module,
    refine: Refine<'a>,
}

impl Decoder<'_> {
    /// Whether a well-formed entry names a hook that nothing here reads. Its
    /// value has no type to check against, but it may not be named twice.
    fn unused(
        &self,
        reachable: &BTreeSet<HookId>,
        ignored: &mut BTreeSet<String>,
        item: &Value,
        path: &str,
    ) -> Decoded<bool> {
        let fields = exact(item, &FIELDS, path)?;
        let name = string(&fields["hook"], &format!("{path}/hook"))?;
        if self
            .module
            .hooks
            .iter()
            .enumerate()
            .any(|(i, h)| h.id == name && reachable.contains(&HookId(i as u32)))
        {
            return Ok(false);
        }
        if !ignored.insert(name.to_string()) {
            let d = data_error(format!("`{name}` is supplied twice."), &format!("{path}/hook"));
            return Err(Box::new(d.context("hook", name)));
        }
        Ok(true)
    }

    fn entry(
        &self,
        reachable: &BTreeSet<HookId>,
        offered: &mut BTreeSet<HookId>,
        as_of: i64,
        item: &Value,
        path: &str,
    ) -> Decoded<(HookId, Entry)> {
        let fields = exact(item, &FIELDS, path)?;
        let at = |name: &str| format!("{path}/{name}");
        let name = string(&fields["hook"], &at("hook"))?;
        let found = self.module.hooks.iter().position(|h| h.id == name);
        let id = found.map(|i| HookId(i as u32)).filter(|id| reachable.contains(id));
        let Some(id) = id else {
            let d = data_error(format!("Nothing here reads a hook `{name}`."), &at("hook"));
            return Err(Box::new(d.context("hook", name)));
        };
        if !offered.insert(id) {
            let d = data_error(format!("`{name}` is supplied twice."), &at("hook"));
            return Err(Box::new(d.context("hook", name)));
        }
        let hook = &self.module.hooks[id.index()];
        self.provider(hook, as_of, fields, path)
            .map(|entry| (id, entry))
            .map_err(|d| Box::new(d.context("hook", name)))
    }

    /// Everything about an entry except which hook it names.
    fn provider(
        &self,
        hook: &Hook,
        as_of: i64,
        fields: &Map<String, Value>,
        path: &str,
    ) -> Decoded<Entry> {
        let at = |name: &str| format!("{path}/{name}");
        let want = &self.module.types[hook.ty.index()].schema;
        let schema = string(&fields["schema"], &at("schema"))?;
        if schema != want {
            let d = data_error("The schema does not match the hook.", &at("schema"));
            return Err(Box::new(d.context("expected", want.clone()).context("found", schema)));
        }
        let standing = standing(&fields["standing"], &fields["n"], path)?;
        let source_uri = string(&fields["source_uri"], &at("source_uri"))?;
        if !absolute_uri(source_uri) {
            let message = "`source_uri` is an absolute URI without credentials.";
            return Err(Box::new(data_error(message, &at("source_uri"))));
        }
        let synced_at = string(&fields["synced_at"], &at("synced_at"))?;
        let Some((seconds, fraction)) = timestamp(synced_at) else {
            let message = "`synced_at` is a UTC time such as `2029-12-31T00:00:00Z`.";
            return Err(Box::new(data_error(message, &at("synced_at"))));
        };
        let cutoff = as_of.saturating_mul(DAY);
        if seconds > cutoff || seconds == cutoff && fraction {
            let message = format!("The snapshot is later than {}.", show_date(as_of));
            return Err(Box::new(data_error(message, &at("synced_at"))));
        }
        let max_age_days = match &fields["max_age_days"] {
            Value::Null => None,
            other => Some(other.as_u64().ok_or_else(|| {
                let message = "`max_age_days` is a nonnegative integer or null.";
                Box::new(data_error(message, &at("max_age_days")))
            })?),
        };
        let stale = max_age_days.is_some_and(|days| {
            i128::from(cutoff) - i128::from(seconds) > i128::from(days) * i128::from(DAY)
        });
        let value = match &self.module.types[hook.ty.index()].layout {
            Layout::Series(item) => self.series(*item, &fields["value"], &at("value"))?,
            _ => self.value(hook.ty, &fields["value"], &at("value"))?,
        };
        Ok(Entry {
            hook: hook.id.clone(),
            value,
            standing,
            source_uri: source_uri.into(),
            synced_at: Some(synced_at.into()),
            stale,
            max_age_days,
        })
    }

    fn fixture(&self, hook: &Hook, as_of: i64) -> Decoded<Entry> {
        let refuse =
            |message: String| Box::new(data_error(message, "").context("hook", hook.id.clone()));
        let Some(constant) = hook.fixture else {
            return Err(Box::new(
                data_error(format!("Nothing provides `{}`.", hook.id), "")
                    .context("hook", hook.id.clone())
                    .help("Pass a snapshot with `--data`, or add a `provide` fixture."),
            ));
        };
        let mut value = Val::constant(&self.module.constants[constant.index()]);
        if matches!(self.module.types[hook.ty.index()].layout, Layout::Series(_)) {
            let versions = fixture_versions(&value)
                .ok_or_else(|| refuse("The series fixture is malformed.".into()))?;
            if let Some((_, problem)) = history_problem(&versions) {
                return Err(refuse(format!("The series fixture is invalid: {problem}.")));
            }
            value = Val::Series(versions.into());
        }
        Ok(Entry {
            hook: hook.id.clone(),
            value,
            standing: Standing::Fact,
            source_uri: format!("urn:fixture:{}", hook.id),
            synced_at: Some(format!("{}T00:00:00Z", show_date(as_of))),
            stale: false,
            max_age_days: None,
        })
    }

    fn series(&self, item: TypeId, json: &Value, path: &str) -> Decoded<Val> {
        let records = array(json, path)?;
        let mut versions = Vec::with_capacity(records.len());
        for (index, record) in records.iter().enumerate() {
            versions.push(self.version(item, record, &format!("{path}/{index}"))?);
        }
        if let Some((index, problem)) = history_problem(&versions) {
            let message = format!("The series is invalid: {problem}.");
            return Err(Box::new(data_error(message, &format!("{path}/{index}"))));
        }
        Ok(Val::Series(versions.into()))
    }

    fn version(&self, item: TypeId, record: &Value, path: &str) -> Decoded<Version> {
        let names = ["id", "event", "available", "revision", "value"];
        let fields = exact(record, &names, path)?;
        let at = |name: &str| format!("{path}/{name}");
        let value = match &fields["value"] {
            Value::Null => None,
            some => {
                let inner = &exact(some, &["some"], &at("value"))?["some"];
                Some(self.value(item, inner, &format!("{path}/value/some"))?)
            }
        };
        Ok(Version {
            id: string(&fields["id"], &at("id"))?.into(),
            event: date(&fields["event"], &at("event"))?,
            available: date(&fields["available"], &at("available"))?,
            revision: integer(&fields["revision"], &at("revision"))?,
            value,
        })
    }

    fn value(&self, ty: TypeId, json: &Value, path: &str) -> Decoded<Val> {
        let kind = &self.module.types[ty.index()];
        let fail = |message: &str| {
            let d = data_error(message, path).context("expected", kind.schema.clone());
            Box::new(d)
        };
        Ok(match &kind.layout {
            Layout::Unit if json.is_null() => Val::Unit,
            Layout::Bool => Val::Bool(json.as_bool().ok_or_else(|| fail("Expected a Boolean."))?),
            Layout::Int => Val::Num(Num::int(integer(json, path)?)),
            Layout::Str => Val::Str(string(json, path)?.into()),
            Layout::Date => Val::Date(date(json, path)?),
            Layout::Weekday => weekday(json).ok_or_else(|| fail("Expected `Mon` to `Sun`."))?,
            Layout::Number(domain) => self.quantity(*domain, &kind.schema, json, path)?,
            Layout::Prob(domain) => probability(*domain, json, path)?,
            Layout::Refined { base, predicate } => {
                let value = self.value(*base, json, path)?;
                match (self.refine)(*predicate, value.clone()) {
                    Ok(true) => value,
                    Ok(false) => return Err(fail("The value fails its refinement.")),
                    Err(why) => return Err(fail(&format!("The refinement cannot run: {why}"))),
                }
            }
            Layout::List(item) => Val::List(self.items(*item, array(json, path)?, path)?.into()),
            Layout::Vec(item, n) => {
                let items = sized(json, *n as usize, path)?;
                Val::List(self.items(*item, items, path)?.into())
            }
            Layout::Simplex(n) => self.simplex(*n as usize, json, path)?,
            Layout::Map(key, value) => self.map(*key, *value, json, path)?,
            Layout::Tuple(types) => {
                let items = sized(json, types.len(), path)?;
                let parts = items.iter().zip(types).enumerate();
                let parts =
                    parts.map(|(i, (item, ty))| self.value(*ty, item, &format!("{path}/{i}")));
                Val::Product(parts.collect::<Decoded<Vec<_>>>()?.into())
            }
            Layout::Option(_) if json.is_null() => Val::NONE,
            Layout::Option(item) => {
                let inner = &exact(json, &["some"], path)?["some"];
                Val::some(self.value(*item, inner, &format!("{path}/some"))?)
            }
            Layout::Struct { fields, .. } => self.record(fields, json, path)?,
            Layout::Enum { variants, .. } => self.variant(variants, json, path)?,
            _ => return Err(fail("A snapshot cannot hold a value of this type.")),
        })
    }

    fn items(&self, item: TypeId, json: &[Value], path: &str) -> Decoded<Vec<Val>> {
        let each = json.iter().enumerate();
        each.map(|(i, value)| self.value(item, value, &format!("{path}/{i}"))).collect()
    }

    /// A plain number, or `{"amount":x,"unit":U}` when the type has a unit.
    fn quantity(&self, domain: Domain, schema: &str, json: &Value, path: &str) -> Decoded<Val> {
        let unit = schema.strip_prefix("Rat*").or_else(|| schema.strip_prefix("Real*"));
        let unit = unit.unwrap_or(schema);
        if matches!(unit, "Number" | "Rat" | "Real") {
            return number(domain, json, path);
        }
        let fields = exact(json, &["amount", "unit"], path)?;
        if string(&fields["unit"], &format!("{path}/unit"))? != unit {
            let d = data_error("The unit does not match.", &format!("{path}/unit"));
            return Err(Box::new(d.context("expected", unit)));
        }
        number(domain, &fields["amount"], &format!("{path}/amount"))
    }

    fn simplex(&self, n: usize, json: &Value, path: &str) -> Decoded<Val> {
        let items = sized(json, n, path)?;
        let weights = items.iter().enumerate();
        let weights = weights.map(|(i, w)| probability(Domain::Open, w, &format!("{path}/{i}")));
        let weights = weights.collect::<Decoded<Vec<_>>>()?;
        if !sum_to_one(&weights) {
            return Err(Box::new(data_error("The weights do not sum to one.", path)));
        }
        Ok(Val::List(weights.into()))
    }

    /// Ordered `[key, value]` pairs with distinct keys.
    fn map(&self, key: TypeId, value: TypeId, json: &Value, path: &str) -> Decoded<Val> {
        let pairs = array(json, path)?;
        let mut seen = HashSet::new();
        let mut out = Vec::with_capacity(pairs.len());
        for (i, pair) in pairs.iter().enumerate() {
            let at = format!("{path}/{i}");
            let pair = sized(pair, 2, &at)?;
            let k = self.value(key, &pair[0], &format!("{at}/0"))?;
            let mut bytes = Vec::new();
            encode(&k, &mut bytes);
            if !seen.insert(bytes) {
                return Err(Box::new(data_error("This key appears twice.", &format!("{at}/0"))));
            }
            let v = self.value(value, &pair[1], &format!("{at}/1"))?;
            out.push(Val::Product(Arc::from([k, v])));
        }
        Ok(Val::List(out.into()))
    }

    fn record(&self, fields: &[(String, TypeId)], json: &Value, path: &str) -> Decoded<Val> {
        let names: Vec<&str> = fields.iter().map(|(n, _)| n.as_str()).collect();
        let object = exact(json, &names, path)?;
        let parts = fields.iter().map(|(name, ty)| {
            self.value(*ty, &object[name.as_str()], &format!("{path}/{}", escape(name)))
        });
        Ok(Val::Product(parts.collect::<Decoded<Vec<_>>>()?.into()))
    }

    fn variant(
        &self,
        variants: &[(String, Vec<TypeId>)],
        json: &Value,
        path: &str,
    ) -> Decoded<Val> {
        let object = exact(json, &["tag", "args"], path)?;
        let tag = string(&object["tag"], &format!("{path}/tag"))?;
        let Some(index) = variants.iter().position(|(n, _)| n == tag) else {
            let d = data_error(format!("`{tag}` is not a member."), &format!("{path}/tag"));
            return Err(Box::new(d));
        };
        let types = &variants[index].1;
        let args = sized(&object["args"], types.len(), &format!("{path}/args"))?;
        let parts = args.iter().zip(types).enumerate();
        let parts = parts.map(|(i, (a, ty))| self.value(*ty, a, &format!("{path}/args/{i}")));
        let parts = parts.collect::<Decoded<Vec<_>>>()?;
        let payload = (!parts.is_empty()).then(|| parts.into());
        Ok(Val::Variant(index as u32, payload))
    }
}

/// Exactly when the weights are exact, and else within rounding.
fn sum_to_one(weights: &[Val]) -> bool {
    let numbers = || weights.iter().filter_map(Val::number);
    let exact =
        numbers().try_fold(Rational::ZERO, |sum, w| w.exact().ok().and_then(|w| sum.add(w)));
    match exact {
        Some(sum) => sum == Rational::ONE,
        None => (numbers().map(Num::to_f64).sum::<f64>() - 1.0).abs() <= 1e-12,
    }
}

fn escape(key: &str) -> String {
    key.replace('~', "~0").replace('/', "~1")
}

/// An object with exactly these keys.
fn exact<'v>(json: &'v Value, names: &[&str], path: &str) -> Decoded<&'v Map<String, Value>> {
    let Some(object) = json.as_object() else {
        let message = format!("Expected an object with {}.", names.join(", "));
        return Err(Box::new(data_error(message, path)));
    };
    if let Some(extra) = object.keys().find(|k| !names.contains(&k.as_str())) {
        let at = format!("{path}/{}", escape(extra));
        return Err(Box::new(data_error(format!("Unknown field `{extra}`."), &at)));
    }
    if let Some(missing) = names.iter().find(|n| !object.contains_key(**n)) {
        return Err(Box::new(data_error(format!("Missing field `{missing}`."), path)));
    }
    Ok(object)
}

fn string<'v>(json: &'v Value, path: &str) -> Decoded<&'v str> {
    json.as_str().ok_or_else(|| Box::new(data_error("Expected a string.", path)))
}

fn array<'v>(json: &'v Value, path: &str) -> Decoded<&'v [Value]> {
    match json.as_array() {
        Some(items) => Ok(items),
        None => Err(Box::new(data_error("Expected an array.", path))),
    }
}

fn sized<'v>(json: &'v Value, n: usize, path: &str) -> Decoded<&'v [Value]> {
    let items = array(json, path)?;
    if items.len() == n {
        return Ok(items);
    }
    let message = format!("Expected {n} elements, found {}.", items.len());
    Err(Box::new(data_error(message, path)))
}

fn date(json: &Value, path: &str) -> Decoded<i64> {
    let found = json.as_str().and_then(parse_date);
    found.ok_or_else(|| Box::new(data_error("Expected a date as `YYYY-MM-DD`.", path)))
}

fn integer(json: &Value, path: &str) -> Decoded<i64> {
    let whole = json.as_i64().or_else(|| {
        let real = json.as_f64()?;
        (real.fract() == 0.0 && real.abs() <= SAFE as f64).then_some(real as i64)
    });
    whole
        .filter(|n| (-SAFE..=SAFE).contains(n))
        .ok_or_else(|| Box::new(data_error("Expected an integer within 2^53.", path)))
}

fn weekday(json: &Value) -> Option<Val> {
    let names = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
    let index = names.iter().position(|n| json.as_str() == Some(n))?;
    Some(Val::Variant(index as u32, None))
}

/// Exact when the shortest decimal for the number fits a rational.
fn decimal(json: &Value) -> Option<Num> {
    if let Some(whole) = json.as_i64() {
        return Some(Num::int(whole));
    }
    if let Some(whole) = json.as_u64() {
        return Rational::new(whole.into(), 1).map(Num::Rat);
    }
    let real = json.as_f64()?;
    // `Display` for floats is the shortest round trip, with no exponent.
    match Rational::parse(&real.abs().to_string()) {
        Some(r) => Some(Num::Rat(if real < 0.0 { r.neg() } else { r })),
        None => Num::real(real).ok(),
    }
}

fn number(domain: Domain, json: &Value, path: &str) -> Decoded<Val> {
    let fail = |message: &str| Box::new(data_error(message, path));
    let value = decimal(json).ok_or_else(|| fail("Expected a finite number."))?;
    match (domain, value) {
        (Domain::Int | Domain::Rat, Num::Real(_)) => Err(fail("This number has no exact form.")),
        _ => Ok(Val::Num(value)),
    }
}

fn probability(domain: Domain, json: &Value, path: &str) -> Decoded<Val> {
    let value = number(domain, json, path)?;
    let inside =
        value.number().is_some_and(|p| p.order(Num::ZERO).is_ge() && p.order(Num::ONE).is_le());
    if inside {
        Ok(value)
    } else {
        Err(Box::new(data_error("A probability lies between 0 and 1.", path)))
    }
}

fn standing(standing: &Value, n: &Value, path: &str) -> Decoded<Standing> {
    let fail =
        |message: &str, field: &str| Box::new(data_error(message, &format!("{path}/{field}")));
    match standing.as_str() {
        Some("Fact") if n.is_null() => Ok(Standing::Fact),
        Some("Fact") => Err(fail("A Fact has `n` null.", "n")),
        Some("Calibrated") => match n.as_u64() {
            Some(n) if n > 0 => Ok(Standing::Calibrated { n }),
            _ => Err(fail("Calibrated data needs a positive integer `n`.", "n")),
        },
        _ => Err(fail("`standing` is `Fact` or `Calibrated`.", "standing")),
    }
}

/// `scheme:rest`, with no spaces and no user information.
fn absolute_uri(text: &str) -> bool {
    let Some((scheme, rest)) = text.split_once(':') else { return false };
    let named = scheme.starts_with(|c: char| c.is_ascii_alphabetic())
        && scheme.chars().all(|c| c.is_ascii_alphanumeric() || "+-.".contains(c));
    let clean = !text.chars().any(|c| c.is_whitespace() || c.is_control());
    let authority = rest.strip_prefix("//").map(|a| a.split(['/', '?', '#']).next().unwrap_or(""));
    named && clean && !rest.is_empty() && !authority.is_some_and(|a| a.contains('@'))
}

/// Reads `YYYY-MM-DDTHH:MM:SS[.f]Z` as whole seconds since 1970 and whether a
/// nonzero fraction follows.
fn timestamp(text: &str) -> Option<(i64, bool)> {
    let body = text.strip_suffix('Z')?;
    let day = parse_date(body.get(..10)?)?;
    let time = body.get(10..)?.strip_prefix('T')?;
    let (clock, fraction) = match time.split_once('.') {
        Some((clock, f)) if !f.is_empty() && f.bytes().all(|b| b.is_ascii_digit()) => {
            (clock, f.bytes().any(|b| b != b'0'))
        }
        Some(_) => return None,
        None => (time, false),
    };
    let bytes = clock.as_bytes();
    if bytes.len() != 8 || bytes[2] != b':' || bytes[5] != b':' {
        return None;
    }
    let two = |at: usize, limit: i64| {
        let (a, b) = (bytes[at], bytes[at + 1]);
        let value = i64::from(a.wrapping_sub(b'0')) * 10 + i64::from(b.wrapping_sub(b'0'));
        (a.is_ascii_digit() && b.is_ascii_digit() && value < limit).then_some(value)
    };
    let seconds = two(0, 24)? * 3600 + two(3, 60)? * 60 + two(6, 60)?;
    Some((day * DAY + seconds, fraction))
}

/// Versions from the constant form `(id, event, available, revision, value?)`.
fn fixture_versions(value: &Val) -> Option<Vec<Version>> {
    let Val::List(records) = value else { return None };
    let version = |record: &Val| {
        let Val::Product(fields) = record else { return None };
        match &fields[..] {
            [Val::Str(id), Val::Date(event), Val::Date(available), revision, value] => {
                let value = match value {
                    Val::Variant(_, Some(args)) => args.first().cloned(),
                    _ => None,
                };
                Some(Version {
                    id: id.clone(),
                    event: *event,
                    available: *available,
                    revision: revision.number()?.to_i64()?,
                    value,
                })
            }
            _ => None,
        }
    };
    records.iter().map(version).collect()
}

/// The first broken rule of a history and the record that breaks it. These are
/// the rules the checker applies to fixtures.
fn history_problem(versions: &[Version]) -> Option<(usize, String)> {
    let mut seen: BTreeMap<&str, BTreeMap<i64, (i64, usize)>> = BTreeMap::new();
    for (index, v) in versions.iter().enumerate() {
        let id: &str = &v.id;
        let problem = if id.is_empty() {
            "a version has an empty id".to_string()
        } else if v.event > v.available {
            format!("`{id}` is available before it happens")
        } else if v.revision < 0 {
            format!("`{id}` has a negative revision")
        } else if seen.entry(id).or_default().insert(v.revision, (v.available, index)).is_some() {
            format!("`{id}` has two versions with revision {}", v.revision)
        } else {
            continue;
        };
        return Some((index, problem));
    }
    for (id, revisions) in seen {
        let mut latest = i64::MIN;
        for (available, index) in revisions.into_values() {
            if available < latest {
                return Some((index, format!("a later revision of `{id}` was available earlier")));
            }
            latest = available;
        }
    }
    None
}

/// BLAKE3 over the chosen providers in hook ID order.
fn digest(module: &Module, entries: &[Option<Entry>]) -> Option<String> {
    let mut chosen: Vec<(&Entry, &str)> = entries
        .iter()
        .zip(&module.hooks)
        .filter_map(|(e, h)| Some((e.as_ref()?, module.types[h.ty.index()].schema.as_str())))
        .collect();
    if chosen.is_empty() {
        return None;
    }
    chosen.sort_by(|a, b| a.0.hook.cmp(&b.0.hook));
    let mut bytes = Vec::new();
    for (entry, schema) in chosen {
        let n = match entry.standing {
            Standing::Fact => 0,
            Standing::Calibrated { n } => n,
        };
        // No time frames as empty text, which no stated time is.
        let synced_at = entry.synced_at.as_deref().unwrap_or_default();
        for text in [&entry.hook, schema, &entry.source_uri, synced_at] {
            frame(text.as_bytes(), &mut bytes);
        }
        bytes.extend(n.to_le_bytes());
        encode(&entry.value, &mut bytes);
    }
    Some(blake3::hash(&bytes).to_hex().to_string())
}

fn frame(part: &[u8], out: &mut Vec<u8>) {
    out.extend((part.len() as u64).to_le_bytes());
    out.extend(part);
}

/// An unambiguous encoding of decoded data.
fn encode(value: &Val, out: &mut Vec<u8>) {
    let list = |tag: u8, items: &[Val], out: &mut Vec<u8>| {
        out.push(tag);
        out.extend((items.len() as u64).to_le_bytes());
        items.iter().for_each(|item| encode(item, out));
    };
    match value {
        Val::Unit => out.push(0),
        Val::Bool(b) => out.extend([1, u8::from(*b)]),
        Val::Num(Num::Rat(r)) => {
            out.push(2);
            out.extend(r.numerator().to_le_bytes());
            out.extend(r.denominator().to_le_bytes());
        }
        Val::Num(Num::Real(x)) => {
            out.push(3);
            out.extend(x.to_bits().to_le_bytes());
        }
        Val::Date(day) => {
            out.push(4);
            out.extend(day.to_le_bytes());
        }
        Val::Str(text) => {
            out.push(5);
            frame(text.as_bytes(), out);
        }
        Val::Variant(tag, args) => {
            out.push(6);
            out.extend(tag.to_le_bytes());
            list(7, args.as_deref().unwrap_or_default(), out);
        }
        Val::Product(items) => list(8, items, out),
        Val::List(items) => list(9, items, out),
        Val::Series(versions) => {
            out.push(10);
            out.extend((versions.len() as u64).to_le_bytes());
            for v in versions.iter() {
                frame(v.id.as_bytes(), out);
                for n in [v.event, v.available, v.revision] {
                    out.extend(n.to_le_bytes());
                }
                match &v.value {
                    Some(value) => list(11, std::slice::from_ref(value), out),
                    None => out.push(12),
                }
            }
        }
        // Snapshots hold no other kind.
        _ => out.push(255),
    }
}

/// Reads JSON, refusing an object that names a key twice.
///
/// # Errors
/// Returns the reader's message with its line and column.
pub fn parse_strict(bytes: &[u8]) -> Result<Value, String> {
    let mut reader = serde_json::Deserializer::from_slice(bytes);
    let value = Strict.deserialize(&mut reader).map_err(|e| e.to_string())?;
    reader.end().map_err(|e| e.to_string())?;
    Ok(value)
}

struct Strict;

impl<'de> DeserializeSeed<'de> for Strict {
    type Value = Value;

    fn deserialize<D: serde::Deserializer<'de>>(self, from: D) -> Result<Value, D::Error> {
        from.deserialize_any(self)
    }
}

impl<'de> Visitor<'de> for Strict {
    type Value = Value;

    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a JSON value")
    }

    fn visit_unit<E>(self) -> Result<Value, E> {
        Ok(Value::Null)
    }

    fn visit_bool<E>(self, v: bool) -> Result<Value, E> {
        Ok(v.into())
    }

    fn visit_i64<E>(self, v: i64) -> Result<Value, E> {
        Ok(v.into())
    }

    fn visit_u64<E>(self, v: u64) -> Result<Value, E> {
        Ok(v.into())
    }

    fn visit_f64<E>(self, v: f64) -> Result<Value, E> {
        Ok(v.into())
    }

    fn visit_str<E>(self, v: &str) -> Result<Value, E> {
        Ok(v.into())
    }

    fn visit_seq<A: SeqAccess<'de>>(self, mut items: A) -> Result<Value, A::Error> {
        let mut out = Vec::new();
        while let Some(item) = items.next_element_seed(Strict)? {
            out.push(item);
        }
        Ok(out.into())
    }

    fn visit_map<A: MapAccess<'de>>(self, mut entries: A) -> Result<Value, A::Error> {
        let mut out = Map::new();
        while let Some(key) = entries.next_key::<String>()? {
            let value = entries.next_value_seed(Strict)?;
            if out.insert(key.clone(), value).is_some() {
                return Err(A::Error::custom(format!("the key `{key}` appears twice")));
            }
        }
        Ok(out.into())
    }
}

/// Validates the flags of `run`, `test` or `xray` the same way for every host.
/// `data` says whether the host supplied any.
///
/// # Errors
/// Returns E-REQUEST for a missing, malformed or misplaced option.
pub fn check_options(op: Op, options: &Options, data: bool) -> Result<(), Box<Diagnostic>> {
    let refuse = |message: String, option: &str| {
        let d = Diagnostic::new(Code::ERequest, message).context("option", option);
        Err(Box::new(d))
    };
    if options.no_sweeps && !matches!(op, Op::Run | Op::Xray) {
        return refuse(format!("`{}` does not take `noSweeps`.", op.as_str()), "noSweeps");
    }
    if options.replay.is_some() && op != Op::Test {
        return refuse(format!("`{}` does not take `replay`.", op.as_str()), "replay");
    }
    if options.root.is_some() && op != Op::Xray {
        return refuse(format!("`{}` does not take `root`.", op.as_str()), "root");
    }
    if let Some(date) = &options.as_of
        && parse_date(date).is_none()
    {
        return refuse(format!("`{date}` is not a date as `YYYY-MM-DD`."), "asOf");
    }
    if let Some(seed) = &options.seed
        && !(seed.bytes().all(|b| b.is_ascii_digit()) && seed.parse::<u64>().is_ok())
    {
        return refuse(format!("`{seed}` is not an unsigned 64-bit seed."), "seed");
    }
    if options.worlds.is_some_and(|n| !(1..=MAX_WORLDS).contains(&n)) {
        return refuse(format!("`worlds` is between 1 and {MAX_WORLDS}."), "worlds");
    }
    let simulates = options.no_sweeps || options.seed.is_some() || options.worlds.is_some() || data;
    if options.as_of.is_none() && (op == Op::Run || op == Op::Xray && simulates) {
        let message =
            format!("`{}` needs a date to simulate from: `--as-of DATE` or `asOf`.", op.as_str());
        return refuse(message, "asOf");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// 2030-01-01.
    const NOW: i64 = 21_915;

    fn module(source: &str) -> Module {
        let files = BTreeMap::from([("m.omn".to_string(), source.to_string())]);
        let checked = omen_mir::check("m.omn", &files);
        checked.compiled.unwrap_or_else(|| panic!("{:#?}", checked.diagnostics)).module
    }

    fn all(module: &Module) -> Vec<HookId> {
        (0..module.hooks.len() as u32).map(HookId).collect()
    }

    fn yes(_: CodeId, _: Val) -> Result<bool, String> {
        Ok(true)
    }

    fn try_bind(module: &Module, data: &[Value]) -> Result<Bound, Vec<Diagnostic>> {
        bind(module, &all(module), NOW, data, false, &yes)
    }

    /// A good entry for the first hook.
    fn entry(module: &Module, value: Value) -> Value {
        let hook = &module.hooks[0];
        json!({
            "hook": hook.id, "schema": module.types[hook.ty.index()].schema, "standing": "Fact",
            "source_uri": "urn:test:log", "synced_at": "2029-12-31T00:00:00Z",
            "max_age_days": 7, "n": null, "value": value
        })
    }

    fn decoded(source: &str, value: Value) -> Result<Val, String> {
        let module = module(source);
        let item = entry(&module, value);
        match try_bind(&module, &[item]) {
            Ok(bound) => Ok(bound.values[0].clone().unwrap()),
            Err(problems) => Err(problems[0].context["path"].clone()),
        }
    }

    fn rat(n: i128, d: i128) -> Val {
        Val::Num(Num::Rat(Rational::new(n, d).unwrap()))
    }

    fn list(items: Vec<Val>) -> Val {
        Val::List(items.into())
    }

    fn product(items: Vec<Val>) -> Val {
        Val::Product(items.into())
    }

    fn hook(ty: &str) -> String {
        format!("data H: {ty};\nreport r = H;\n")
    }

    #[test]
    fn decodes_scalars_without_coercion() {
        assert_eq!(decoded(&hook("Bool"), json!(true)), Ok(Val::Bool(true)));
        assert!(decoded(&hook("Bool"), json!(1)).is_err());
        assert_eq!(decoded(&hook("Int"), json!(-3)), Ok(rat(-3, 1)));
        assert!(decoded(&hook("Int"), json!(1.5)).is_err());
        assert!(decoded(&hook("Int"), json!(9_007_199_254_740_993_i64)).is_err());
        assert!(decoded(&hook("Int"), json!("3")).is_err());
        assert_eq!(decoded(&hook("Rat"), json!(-0.05)), Ok(rat(-1, 20)));
        assert_eq!(decoded(&hook("Real"), json!(1e-60)), Ok(Val::Num(Num::Real(1e-60))));
        assert!(decoded(&hook("Rat"), json!(1e-60)).is_err());
        assert_eq!(decoded(&hook("Prob"), json!(0.25)), Ok(rat(1, 4)));
        assert!(decoded(&hook("Prob"), json!(1.25)).is_err());
        assert_eq!(decoded(&hook("String"), json!("x")), Ok(Val::Str("x".into())));
        assert_eq!(decoded(&hook("Date"), json!("2030-01-01")), Ok(Val::Date(NOW)));
        assert!(decoded(&hook("Date"), json!("2030-02-30")).is_err());
    }

    #[test]
    fn decodes_containers_with_pointers() {
        let ints = hook("List<Int>");
        assert_eq!(decoded(&ints, json!([1, 2])), Ok(list(vec![rat(1, 1), rat(2, 1)])));
        assert_eq!(decoded(&ints, json!([1, "2"])), Err("/0/value/1".into()));
        assert!(decoded(&hook("Vec<Int, 2>"), json!([1])).is_err());
        let map = hook("Map<String, Int>");
        let pair = product(vec![Val::Str("a".into()), rat(1, 1)]);
        assert_eq!(decoded(&map, json!([["a", 1]])), Ok(list(vec![pair])));
        assert_eq!(decoded(&map, json!([["a", 1], ["a", 2]])), Err("/0/value/1/0".into()));
        let option = hook("Option<Int>");
        assert_eq!(decoded(&option, json!(null)), Ok(Val::NONE));
        assert_eq!(decoded(&option, json!({"some": 2})), Ok(Val::some(rat(2, 1))));
        assert!(decoded(&option, json!(2)).is_err());
        assert!(decoded(&option, json!({"some": 2, "x": 1})).is_err());
        let simplex = hook("Simplex<2>");
        assert_eq!(decoded(&simplex, json!([0.1, 0.9])), Ok(list(vec![rat(1, 10), rat(9, 10)])));
        assert!(decoded(&simplex, json!([0.5, 0.6])).is_err());
    }

    #[test]
    fn decodes_nominal_types() {
        let source = "struct P { a: Int, b: Bool }\ndata H: P;\nreport r = H;\n";
        let value = product(vec![rat(1, 1), Val::Bool(false)]);
        assert_eq!(decoded(source, json!({"b": false, "a": 1})), Ok(value));
        assert!(decoded(source, json!({"a": 1})).is_err());
        assert_eq!(decoded(source, json!({"a": 1, "b": true, "c": 0})), Err("/0/value/c".into()));
        let source = "enum E { A, B(Int) }\ndata H: E;\nreport r = H;\n";
        assert_eq!(decoded(source, json!({"tag": "A", "args": []})), Ok(Val::Variant(0, None)));
        let b = Val::Variant(1, Some(Arc::from([rat(4, 1)])));
        assert_eq!(decoded(source, json!({"tag": "B", "args": [4]})), Ok(b));
        assert!(decoded(source, json!({"tag": "C", "args": []})).is_err());
        assert!(decoded(source, json!({"tag": "B", "args": []})).is_err());
    }

    /// Layouts that no `data` annotation can spell, patched onto a hook.
    #[test]
    fn decodes_tuples_and_weekdays() {
        let mut module = module("data A: Int;\ndata B: Bool;\nreport r = (A, B);\n");
        let (int, truth) = (module.hooks[0].ty, module.hooks[1].ty);
        module.types[truth.index()].layout = Layout::Weekday;
        let refine: Refine = &yes;
        let decoder = Decoder { module: &module, refine };
        let day = decoder.value(truth, &json!("Wed"), "").unwrap();
        assert_eq!(day, Val::Variant(2, None));
        assert!(decoder.value(truth, &json!("wed"), "").is_err());
        module.types[truth.index()].layout = Layout::Tuple(vec![int, int]);
        let decoder = Decoder { module: &module, refine };
        let pair = decoder.value(truth, &json!([1, 2]), "").unwrap();
        assert_eq!(pair, product(vec![rat(1, 1), rat(2, 1)]));
        assert!(decoder.value(truth, &json!([1]), "").is_err());
    }

    #[test]
    fn quantities_name_their_unit() {
        let source = format!("{}unit Share;\n", hook("Rat*USD/Share"));
        let good = json!({"amount": 2.5, "unit": "USD/Share"});
        assert_eq!(decoded(&source, good), Ok(rat(5, 2)));
        let wrong = json!({"amount": 2.5, "unit": "USD"});
        assert_eq!(decoded(&source, wrong), Err("/0/value/unit".into()));
        assert!(decoded(&source, json!(2.5)).is_err());
    }

    #[test]
    fn refinements_run_through_the_caller() {
        let source = "type Small = Int where self < 10;\ndata H: Small;\nreport r = H;\n";
        let module = module(source);
        let item = entry(&module, json!(12));
        let small = |_, value: Val| Ok(value.number().unwrap().order(Num::int(10)).is_lt());
        let problems = bind(&module, &all(&module), NOW, &[item], false, &small).unwrap_err();
        assert_eq!(problems[0].code, Code::EData);
        assert_eq!(problems[0].context["path"], "/0/value");
    }

    #[test]
    fn series_keep_an_ordered_history() {
        let source = "data H: Series<Int>;\nreport r = as_of_cut(H, now);\n";
        let record = |id: &str, event: &str, available: &str, revision: i64, value: Value| json!({"id": id, "event": event, "available": available, "revision": revision, "value": value});
        let first = record("a", "2029-01-01", "2029-01-02", 0, json!({"some": 1}));
        let gone = record("a", "2029-01-01", "2029-01-03", 1, json!(null));
        let Ok(Val::Series(versions)) = decoded(source, json!([first, gone])) else { panic!() };
        assert_eq!((versions[0].value.clone(), versions[1].value.clone()), (Some(rat(1, 1)), None));
        for bad in [
            record("a", "2029-02-01", "2029-01-02", 0, json!(null)),
            record("a", "2029-01-01", "2029-01-03", 0, json!(null)),
            record("a", "2029-01-01", "2029-01-01", 1, json!(null)),
            record("a", "2029-01-01", "2029-01-03", -1, json!(null)),
            record("", "2029-01-01", "2029-01-03", 0, json!(null)),
        ] {
            assert!(decoded(source, json!([first, bad])).is_err(), "{bad}");
        }
        assert!(decoded(source, json!([{"id": "a"}])).is_err());
    }

    #[test]
    fn entry_fields_are_exact() {
        let module = module(&hook("Int"));
        let good = entry(&module, json!(1));
        assert!(try_bind(&module, std::slice::from_ref(&good)).is_ok());
        for (field, value) in [
            ("hook", json!("m.Other")),
            ("schema", json!("Rat")),
            ("standing", json!("Guess")),
            ("n", json!(3)),
            ("source_uri", json!("relative/path")),
            ("source_uri", json!("https://user:pw@example.invalid/x")),
            ("synced_at", json!("2029-12-31T00:00:00+00:00")),
            ("synced_at", json!("2029-12-31 00:00:00Z")),
            ("synced_at", json!("2029-12-31T24:00:00Z")),
            ("synced_at", json!("2030-01-01T00:00:01Z")),
            ("synced_at", json!("2030-01-01T00:00:00.5Z")),
            ("max_age_days", json!(-1)),
            ("extra", json!(1)),
        ] {
            let mut bad = good.clone();
            bad[field] = value;
            let problems = try_bind(&module, &[bad.clone()]).unwrap_err();
            assert!(problems.iter().all(|d| d.code == Code::EData), "{bad}");
        }
        let mut missing = good.clone();
        missing.as_object_mut().unwrap().remove("n");
        assert!(try_bind(&module, &[missing]).is_err());
        assert!(try_bind(&module, &[good.clone(), good]).is_err());
    }

    #[test]
    fn calibrated_data_needs_a_count() {
        let module = module(&hook("Int"));
        let mut item = entry(&module, json!(1));
        item["standing"] = json!("Calibrated");
        assert!(try_bind(&module, std::slice::from_ref(&item)).is_err());
        item["n"] = json!(0);
        assert!(try_bind(&module, std::slice::from_ref(&item)).is_err());
        item["n"] = json!(40);
        let bound = try_bind(&module, &[item]).unwrap();
        assert_eq!(bound.entries[0].as_ref().unwrap().standing, Standing::Calibrated { n: 40 });
    }

    #[test]
    fn old_snapshots_warn_to_the_second() {
        let module = module(&hook("Int"));
        let mut item = entry(&module, json!(1));
        item["synced_at"] = json!("2029-12-25T00:00:00Z");
        assert!(try_bind(&module, std::slice::from_ref(&item)).unwrap().warnings.is_empty());
        item["synced_at"] = json!("2029-12-24T23:59:59Z");
        let bound = try_bind(&module, &[item]).unwrap();
        assert_eq!(bound.warnings[0].code, Code::WStaleFact);
        assert!(bound.entries[0].as_ref().unwrap().stale);
    }

    #[test]
    fn fixtures_fill_what_the_host_leaves() {
        let source = "data H: Int;\nprovide H = 3;\nreport r = H;\n";
        let with = module(source);
        let bound = try_bind(&with, &[]).unwrap();
        let chosen = bound.entries[0].as_ref().unwrap();
        assert_eq!(chosen.value, rat(3, 1));
        assert_eq!(chosen.source_uri, format!("urn:fixture:{}", chosen.hook));
        assert_eq!(chosen.synced_at.as_deref(), Some("2030-01-01T00:00:00Z"));
        assert!(!chosen.stale);
        let host = try_bind(&with, &[entry(&with, json!(4))]).unwrap();
        assert_eq!(host.values[0], Some(rat(4, 1)));
        assert_ne!(host.digest, bound.digest);
        assert_eq!(bound.digest, try_bind(&with, &[]).unwrap().digest);
        let without = module(&hook("Int"));
        assert_eq!(try_bind(&without, &[]).unwrap_err()[0].code, Code::EData);
        // Unreachable hooks need nothing and accept nothing.
        let idle = bind(&without, &[], NOW, &[], false, &yes).unwrap();
        assert_eq!((idle.digest, idle.values), (None, vec![None]));
        assert!(bind(&without, &[], NOW, &[entry(&without, json!(1))], false, &yes).is_err());
    }

    #[test]
    fn series_fixtures_become_histories() {
        let source = "data H: Series<Int>;
provide H = [(\"a\", date(\"2029-01-01\"), date(\"2029-01-02\"), 0, Some(5))];
report r = as_of_cut(H, now);
";
        let bound = try_bind(&module(source), &[]).unwrap();
        let Some(Val::Series(versions)) = &bound.values[0] else { panic!() };
        assert_eq!(versions[0].value, Some(rat(5, 1)));
    }

    #[test]
    fn duplicate_keys_are_refused() {
        assert_eq!(parse_strict(b"{\"a\":[1,2.5,null]}"), Ok(json!({"a": [1, 2.5, null]})));
        assert!(parse_strict(b"{\"a\":1,\"a\":2}").is_err());
        assert!(parse_strict(b"[1] 2").is_err());
    }

    #[test]
    fn options_are_validated() {
        let options = |as_of: Option<&str>, seed: Option<&str>, worlds| Options {
            as_of: as_of.map(Into::into),
            seed: seed.map(Into::into),
            worlds,
            ..Options::default()
        };
        let day = Some("2030-01-01");
        assert!(check_options(Op::Run, &options(day, Some("7"), Some(1)), true).is_ok());
        assert!(check_options(Op::Test, &options(None, None, None), true).is_ok());
        assert!(check_options(Op::Xray, &options(None, None, None), false).is_ok());
        for (op, o, data) in [
            (Op::Run, options(None, None, None), false),
            (Op::Run, options(Some("2030-02-30"), None, None), false),
            (Op::Run, options(day, Some("-1"), None), false),
            (Op::Run, options(day, Some("+1"), None), false),
            (Op::Run, options(day, None, Some(0)), false),
            (Op::Run, options(day, None, Some(MAX_WORLDS + 1)), false),
            (Op::Xray, options(None, None, Some(5)), false),
            (Op::Xray, options(None, None, None), true),
        ] {
            assert_eq!(check_options(op, &o, data).unwrap_err().code, Code::ERequest, "{o:?}");
        }
    }
}
