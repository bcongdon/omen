//! CSV and TSV files as providers: reading the text, choosing the hook it
//! feeds and typing its cells. Hosts send the file's own text, so every host
//! shares each byte of this. The rules are in `docs/spec/HOST_ABI.md`, "Tables".

use super::{
    Decoded, Decoder, Entry, Standing, data_error, decimal, encode, exact, history_problem, string,
};
use omen_diag::{Diagnostic, closest};
use omen_mir::{Domain, Hook, HookId, Layout, Module, TypeId};
use omen_types::{Rational, parse_date};
use omen_vm::{Num, Val, Version};
use serde_json::Value;
use std::collections::{BTreeSet, HashSet};
use std::iter::Peekable;
use std::str::Chars;
use std::sync::Arc;

const FIELDS: [&str; 4] = ["hook", "format", "file", "text"];
const WEEKDAYS: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/// Where a text stops being a table. Rows and cells count from one.
#[derive(Debug, PartialEq, Eq)]
struct Broken {
    row: usize,
    cell: usize,
    problem: &'static str,
}

/// RFC 4180 with either delimiter, and LF as good as CRLF. A byte order mark
/// and a final line break are dropped. Cells are not trimmed.
fn records(text: &str, delimiter: char) -> Result<Vec<Vec<String>>, Broken> {
    let mut chars = text.strip_prefix('\u{feff}').unwrap_or(text).chars().peekable();
    let mut rows = Vec::new();
    let mut row = Vec::new();
    while chars.peek().is_some() {
        let cell = cell(&mut chars, delimiter).map_err(|problem| Broken {
            row: rows.len() + 1,
            cell: row.len() + 1,
            problem,
        })?;
        row.push(cell.0);
        if cell.1 {
            rows.push(std::mem::take(&mut row));
        }
    }
    // A delimiter at the very end leaves one empty cell to come.
    if !row.is_empty() {
        row.push(String::new());
        rows.push(row);
    }
    Ok(rows)
}

/// One cell, and whether its row ends with it.
fn cell(chars: &mut Peekable<Chars>, delimiter: char) -> Result<(String, bool), &'static str> {
    let mut text = String::new();
    if chars.next_if_eq(&'"').is_some() {
        loop {
            match chars.next() {
                None => return Err("a quoted cell never closes"),
                Some('"') if chars.next_if_eq(&'"').is_none() => break,
                Some(c) => text.push(c),
            }
        }
    } else {
        while let Some(c) = chars.next_if(|c| *c != delimiter && *c != '\n') {
            if c == '"' {
                return Err("a quote inside an unquoted cell: quote the whole cell and double it");
            }
            text.push(c);
        }
        if chars.peek() == Some(&'\n') && text.ends_with('\r') {
            text.pop();
        }
    }
    match chars.next() {
        None | Some('\n') => Ok((text, true)),
        Some(c) if c == delimiter => Ok((text, false)),
        Some('\r') if chars.next_if_eq(&'\n').is_some() => Ok((text, true)),
        Some(_) => Err("text follows a closing quote"),
    }
}

/// The declaration name of a qualified hook ID.
fn bare(id: &str) -> &str {
    id.rsplit('.').next().unwrap_or(id)
}

fn loose(name: &str) -> String {
    name.chars().filter(|c| !matches!(c, '_' | '-')).flat_map(char::to_lowercase).collect()
}

/// The hook a table feeds: the one the host names, or else the one the file is
/// named after, or else the only one there is to feed.
fn resolve(
    module: &Module,
    reachable: &BTreeSet<HookId>,
    named: Option<&str>,
    file: &str,
) -> Result<HookId, String> {
    let all = || module.hooks.iter().enumerate().map(|(i, h)| (HookId(i as u32), h.id.as_str()));
    let only = |fits: &dyn Fn(&str) -> bool| {
        let mut found = all().filter(|(_, id)| fits(id));
        found.next().filter(|_| found.next().is_none()).map(|(hook, _)| hook)
    };
    let exactly = |name: &str| only(&|id| id == name).or_else(|| only(&|id| bare(id) == name));
    let readable = || {
        let read = all().filter(|(hook, _)| reachable.contains(hook));
        let read: Vec<&str> = read.map(|(_, id)| id).collect();
        match read.is_empty() {
            true => "Nothing here reads a hook.".to_string(),
            false => format!("Hooks read here: {}.", read.join(", ")),
        }
    };
    if let Some(name) = named {
        return exactly(name)
            .ok_or_else(|| format!("`{name}` does not name one hook. {}", readable()));
    }
    let stem = file.rsplit_once('.').map_or(file, |(stem, _)| stem);
    let close = loose(stem);
    exactly(stem)
        .or_else(|| only(&|id| loose(id) == close || loose(bare(id)) == close))
        .or_else(|| reachable.first().copied().filter(|_| reachable.len() == 1))
        .ok_or_else(|| {
            format!(
                "Cannot tell which hook `{file}` feeds. {} Name the file after its hook, or \
                 write `--data Hook={file}`.",
                readable()
            )
        })
}

/// `urn:omen:file:` and the name, with all but unreserved bytes percent-encoded.
fn source_uri(file: &str) -> String {
    let mut uri = String::from("urn:omen:file:");
    for byte in file.bytes() {
        match byte {
            b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                uri.push(char::from(byte));
            }
            _ => uri.push_str(&format!("%{byte:02X}")),
        }
    }
    uri
}

/// What is wrong with a table and, where it is one place, which.
struct Fault<'a> {
    file: &'a str,
    path: &'a str,
}

impl Fault<'_> {
    fn at(&self, row: Option<usize>, column: Option<&str>, message: &str) -> Box<Diagnostic> {
        let mut place = self.file.to_string();
        if let Some(row) = row {
            place.push_str(&format!(" row {row}"));
        }
        if let Some(column) = column {
            place.push_str(&format!(", column `{column}`"));
        }
        let mut d = data_error(format!("{place}: {message}"), self.path).context("file", self.file);
        if let Some(row) = row {
            d = d.context("row", row.to_string());
        }
        if let Some(column) = column {
            d = d.context("column", column);
        }
        Box::new(d)
    }
}

/// A column the type calls for. The one column of a scalar has no name.
struct Column<'m> {
    name: String,
    unit: Option<&'m str>,
}

/// A table whose header has been matched to the columns of a type.
struct Sheet<'a> {
    fault: Fault<'a>,
    /// The data rows. The first is row 2, as a spreadsheet shows it.
    rows: &'a [Vec<String>],
    /// The name each column goes by and where it sits, in type order.
    columns: Vec<(String, usize)>,
}

/// The cells of one row, taken in type order.
struct Cursor<'a> {
    sheet: &'a Sheet<'a>,
    row: usize,
    next: usize,
}

impl<'a> Cursor<'a> {
    fn take(&mut self) -> (&'a str, &'a str) {
        let (name, at) = &self.sheet.columns[self.next];
        self.next += 1;
        (name, &self.sheet.rows[self.row][*at])
    }

    fn fail(&self, column: Option<&str>, message: &str) -> Box<Diagnostic> {
        self.sheet.fault.at(Some(self.row + 2), column, message)
    }
}

impl<'a> Sheet<'a> {
    fn row(&'a self, row: usize) -> Cursor<'a> {
        Cursor { sheet: self, row, next: 0 }
    }
}

impl Decoder<'_> {
    /// One table item: its hook and provider, or nothing when nothing reads it.
    pub(super) fn table(
        &self,
        reachable: &BTreeSet<HookId>,
        offered: &mut BTreeSet<HookId>,
        ignored: &mut BTreeSet<String>,
        ignore_unused: bool,
        item: &Value,
        path: &str,
    ) -> Decoded<Option<(HookId, Entry)>> {
        let fields = exact(item, &FIELDS, path)?;
        let at = |name: &str| format!("{path}/{name}");
        let named = match &fields["hook"] {
            Value::Null => None,
            other => Some(string(other, &at("hook"))?),
        };
        let delimiter = match fields["format"].as_str() {
            Some("csv") => ',',
            Some("tsv") => '\t',
            _ => {
                let message = "`format` is `csv` or `tsv`.";
                return Err(Box::new(data_error(message, &at("format"))));
            }
        };
        let file = string(&fields["file"], &at("file"))?;
        if file.is_empty() || file.contains(['/', '\\']) {
            let message = "`file` is a file name without directories.";
            return Err(Box::new(data_error(message, &at("file"))));
        }
        let text = string(&fields["text"], &at("text"))?;
        let fault = Fault { file, path };
        let id = resolve(self.module, reachable, named, file)
            .map_err(|message| Box::new(data_error(message, path).context("file", file)))?;
        let hook = &self.module.hooks[id.index()];
        let twice = || {
            let d = data_error(format!("`{}` is supplied twice.", hook.id), path);
            Box::new(d.context("hook", hook.id.clone()).context("file", file))
        };
        if !reachable.contains(&id) {
            if !ignore_unused {
                let d = data_error(format!("Nothing here reads a hook `{}`.", hook.id), path);
                return Err(Box::new(d.context("hook", hook.id.clone()).context("file", file)));
            }
            return if ignored.insert(hook.id.clone()) { Ok(None) } else { Err(twice()) };
        }
        if !offered.insert(id) {
            return Err(twice());
        }
        self.tabular(hook, fault, text, delimiter)
            .map(|entry| Some((id, entry)))
            .map_err(|d| Box::new(d.context("hook", hook.id.clone())))
    }

    fn tabular(&self, hook: &Hook, fault: Fault, text: &str, delimiter: char) -> Decoded<Entry> {
        let rows = records(text, delimiter).map_err(|b| {
            fault.at(Some(b.row), None, &format!("cell {}: {}.", b.cell, b.problem))
        })?;
        let Some((header, rows)) = rows.split_first() else {
            return Err(fault.at(
                None,
                None,
                "The file is empty. A table starts with a header row.",
            ));
        };
        if let Some((row, cells)) = rows.iter().enumerate().find(|(_, r)| r.len() != header.len()) {
            let message = format!("{} cells, but the header has {}.", cells.len(), header.len());
            return Err(fault.at(Some(row + 2), None, &message));
        }
        let file = fault.file;
        let value = self.contents(hook.ty, fault, header, rows)?;
        Ok(Entry {
            hook: hook.id.clone(),
            value,
            standing: Standing::Fact,
            source_uri: source_uri(file),
            synced_at: None,
            stale: false,
            max_age_days: None,
        })
    }

    /// The layout under any refinements.
    fn base(&self, mut ty: TypeId) -> TypeId {
        while let Layout::Refined { base, .. } = &self.module.types[ty.index()].layout {
            ty = *base;
        }
        ty
    }

    /// Whether one cell can hold a value of this type.
    fn scalar(&self, ty: TypeId) -> bool {
        match &self.module.types[self.base(ty).index()].layout {
            Layout::Bool
            | Layout::Int
            | Layout::Str
            | Layout::Date
            | Layout::Weekday
            | Layout::Number(_)
            | Layout::Prob(_) => true,
            Layout::Enum { variants, .. } => variants.iter().all(|(_, args)| args.is_empty()),
            _ => false,
        }
    }

    fn unit(&self, ty: TypeId) -> Option<&str> {
        let kind = &self.module.types[self.base(ty).index()];
        match &kind.layout {
            Layout::Option(item) => self.unit(*item),
            Layout::Number(_) => {
                let unit = kind.schema.strip_prefix("Rat*").or(kind.schema.strip_prefix("Real*"));
                let unit = unit.unwrap_or(&kind.schema);
                (!matches!(unit, "Number" | "Rat" | "Real")).then_some(unit)
            }
            _ => None,
        }
    }

    /// The columns of one row. Fields of nested records are dotted.
    fn columns<'s>(
        &'s self,
        ty: TypeId,
        name: &str,
        out: &mut Vec<Column<'s>>,
        fault: &Fault,
    ) -> Decoded<()> {
        let base = &self.module.types[self.base(ty).index()];
        let cell = match &base.layout {
            Layout::Struct { fields, .. } => {
                return fields.iter().try_for_each(|(field, ty)| {
                    let dot = if name.is_empty() { "" } else { "." };
                    self.columns(*ty, &format!("{name}{dot}{field}"), out, fault)
                });
            }
            Layout::Option(item) => self.scalar(*item),
            _ => self.scalar(ty),
        };
        if !cell {
            let message = format!(
                "`{}` has no table form. Give this hook in a JSON snapshot.",
                self.module.types[ty.index()].schema
            );
            return Err(fault.at(None, None, &message));
        }
        out.push(Column { name: name.into(), unit: self.unit(ty) });
        Ok(())
    }

    /// Matches a header to the wanted columns, in any order. `optional` is one
    /// more column that may be there, and comes last when it is.
    fn sheet<'a>(
        &self,
        wanted: &[Column],
        optional: Option<&str>,
        fault: Fault<'a>,
        header: &[String],
        rows: &'a [Vec<String>],
    ) -> Decoded<Sheet<'a>> {
        let mut found: Vec<Option<(String, usize)>> = vec![None; wanted.len()];
        let mut extra = None;
        let unnamed = matches!(wanted, [only] if only.name.is_empty());
        for (at, cell) in header.iter().enumerate() {
            let (name, unit) = match cell.strip_suffix(']').and_then(|c| c.split_once(" [")) {
                Some((name, unit)) => (name, Some(unit)),
                None => (cell.as_str(), None),
            };
            let place = wanted.iter().position(|c| c.name == name);
            let place = if unnamed && header.len() == 1 { Some(0) } else { place };
            let slot = match place {
                Some(i) => {
                    if let Some(unit) = unit
                        && wanted[i].unit != Some(unit)
                    {
                        let message = match wanted[i].unit {
                            Some(want) => format!("The unit is {want}, not {unit}."),
                            None => format!("This column has no unit, not {unit}."),
                        };
                        return Err(fault.at(Some(1), Some(name), &message));
                    }
                    &mut found[i]
                }
                None if optional == Some(name) => &mut extra,
                None if unnamed => {
                    let message = format!("Expected one column, found {}.", header.len());
                    return Err(fault.at(Some(1), None, &message));
                }
                None => {
                    let names = wanted.iter().map(|c| c.name.as_str()).chain(optional);
                    let mut message = "No such column in this type.".to_string();
                    match closest(name, names.clone()).first() {
                        Some(near) => message.push_str(&format!(" Did you mean `{near}`?")),
                        None => {
                            let names: Vec<&str> = names.collect();
                            message.push_str(&format!(" Columns: {}.", names.join(", ")));
                        }
                    }
                    return Err(fault.at(Some(1), Some(name), &message));
                }
            };
            if slot.replace((name.to_string(), at)).is_some() {
                return Err(fault.at(Some(1), Some(name), "This column appears twice."));
            }
        }
        let mut columns = Vec::with_capacity(found.len() + 1);
        for (column, place) in wanted.iter().zip(found) {
            let Some(place) = place else {
                let message = format!("The column `{}` is missing.", column.name);
                return Err(fault.at(Some(1), None, &message));
            };
            columns.push(place);
        }
        columns.extend(extra);
        Ok(Sheet { fault, rows, columns })
    }

    /// One row per item of a list, map or series, or one row for one value.
    fn contents(
        &self,
        ty: TypeId,
        fault: Fault,
        header: &[String],
        rows: &[Vec<String>],
    ) -> Decoded<Val> {
        let kind = &self.module.types[ty.index()];
        match &kind.layout {
            Layout::Refined { base, predicate } => {
                let (file, path) = (fault.file, fault.path);
                let value = self.contents(*base, fault, header, rows)?;
                self.holds(*predicate, value)
                    .map_err(|why| Fault { file, path }.at(None, None, &why))
            }
            Layout::List(item) => Ok(Val::List(self.list(*item, fault, header, rows)?.into())),
            Layout::Vec(item, n) => {
                sized(&fault, rows, *n)?;
                Ok(Val::List(self.list(*item, fault, header, rows)?.into()))
            }
            Layout::Simplex(n) => {
                sized(&fault, rows, *n)?;
                let column = [Column { name: String::new(), unit: None }];
                let sheet = self.sheet(&column, None, fault, header, rows)?;
                let weights = (0..rows.len()).map(|row| {
                    let mut cursor = sheet.row(row);
                    let (name, text) = cursor.take();
                    let weight = probability(Domain::Open, text);
                    weight.map_err(|why| cursor.fail(Some(name), &why))
                });
                let weights = weights.collect::<Decoded<Vec<_>>>()?;
                if !super::sum_to_one(&weights) {
                    return Err(sheet.fault.at(None, None, "The weights do not sum to one."));
                }
                Ok(Val::List(weights.into()))
            }
            Layout::Map(key, value) => self.pairs(*key, *value, fault, header, rows),
            Layout::Series(item) => self.history(*item, fault, header, rows),
            _ => {
                let mut columns = Vec::new();
                self.columns(ty, "", &mut columns, &fault)?;
                if rows.len() != 1 {
                    let message = format!("One value takes one data row, found {}.", rows.len());
                    return Err(fault.at(None, None, &message));
                }
                self.header_is_not_data(ty, &fault, header)?;
                let sheet = self.sheet(&columns, None, fault, header, rows)?;
                self.item(ty, &mut sheet.row(0))
            }
        }
    }

    /// A single column goes by any name, so a first value in its place would
    /// be lost without a word.
    fn header_is_not_data(&self, ty: TypeId, fault: &Fault, header: &[String]) -> Decoded<()> {
        let text = matches!(
            &self.module.types[self.base(ty).index()].layout,
            Layout::Str | Layout::Struct { .. }
        );
        match header {
            [name] if !text && !name.is_empty() && self.cell(ty, name).is_ok() => {
                let message = format!("`{name}` is a value: the header row is missing.");
                Err(fault.at(Some(1), None, &message))
            }
            _ => Ok(()),
        }
    }

    fn list(
        &self,
        item: TypeId,
        fault: Fault,
        header: &[String],
        rows: &[Vec<String>],
    ) -> Decoded<Vec<Val>> {
        let mut columns = Vec::new();
        self.columns(item, "", &mut columns, &fault)?;
        self.header_is_not_data(item, &fault, header)?;
        let sheet = self.sheet(&columns, None, fault, header, rows)?;
        (0..rows.len()).map(|row| self.item(item, &mut sheet.row(row))).collect()
    }

    fn pairs(
        &self,
        key: TypeId,
        value: TypeId,
        fault: Fault,
        header: &[String],
        rows: &[Vec<String>],
    ) -> Decoded<Val> {
        let mut columns = Vec::new();
        self.columns(key, "key", &mut columns, &fault)?;
        self.columns(value, "value", &mut columns, &fault)?;
        let sheet = self.sheet(&columns, None, fault, header, rows)?;
        let mut seen = HashSet::new();
        let pairs = (0..rows.len()).map(|row| {
            let mut cursor = sheet.row(row);
            let k = self.item(key, &mut cursor)?;
            let mut bytes = Vec::new();
            encode(&k, &mut bytes);
            if !seen.insert(bytes) {
                return Err(cursor.fail(None, "This key appears twice."));
            }
            Ok(Val::Product(Arc::from([k, self.item(value, &mut cursor)?])))
        });
        Ok(Val::List(pairs.collect::<Decoded<Vec<_>>>()?.into()))
    }

    fn history(
        &self,
        item: TypeId,
        fault: Fault,
        header: &[String],
        rows: &[Vec<String>],
    ) -> Decoded<Val> {
        let named = |name: &str| Column { name: name.into(), unit: None };
        let mut columns = Vec::from(["id", "event", "available", "revision"].map(named));
        self.columns(item, "value", &mut columns, &fault)?;
        let always = columns.len();
        let sheet = self.sheet(&columns, Some("deleted"), fault, header, rows)?;
        let mut versions = Vec::with_capacity(rows.len());
        for (row, cells) in rows.iter().enumerate() {
            let mut cursor = sheet.row(row);
            let (_, id) = cursor.take();
            let mut date = || {
                let (name, text) = cursor.take();
                parse_date(text).ok_or((name, text))
            };
            let (event, available) = (date(), date());
            let day = |found: Result<i64, (&str, &str)>| {
                found.map_err(|(name, text)| cursor.fail(Some(name), &not_a(text, "Date")))
            };
            let (event, available) = (day(event)?, day(available)?);
            let (name, text) = cursor.take();
            let revision = integer(text).map_err(|why| cursor.fail(Some(name), &why))?;
            let deleted = match sheet.columns.get(always) {
                Some((name, at)) => boolean(&cells[*at])
                    .ok_or_else(|| cursor.fail(Some(name), &not_a(&cells[*at], "Bool")))?,
                None => false,
            };
            let value = if deleted {
                for (name, at) in &sheet.columns[cursor.next..always] {
                    if !cells[*at].is_empty() {
                        return Err(cursor.fail(Some(name), "A deletion has no value."));
                    }
                }
                None
            } else {
                Some(self.item(item, &mut cursor)?)
            };
            versions.push(Version { id: id.into(), event, available, revision, value });
        }
        if let Some((row, problem)) = history_problem(&versions) {
            let message = format!("The series is invalid: {problem}.");
            return Err(sheet.fault.at(Some(row + 2), None, &message));
        }
        Ok(Val::Series(versions.into()))
    }

    /// A record from as many cells as it has columns, or a scalar from one.
    fn item(&self, ty: TypeId, cursor: &mut Cursor) -> Decoded<Val> {
        match &self.module.types[ty.index()].layout {
            Layout::Struct { fields, .. } => {
                let parts = fields.iter().map(|(_, ty)| self.item(*ty, cursor));
                Ok(Val::Product(parts.collect::<Decoded<Vec<_>>>()?.into()))
            }
            Layout::Refined { base, predicate }
                if matches!(
                    self.module.types[self.base(*base).index()].layout,
                    Layout::Struct { .. }
                ) =>
            {
                let value = self.item(*base, cursor)?;
                self.holds(*predicate, value).map_err(|why| cursor.fail(None, &why))
            }
            _ => {
                let (name, text) = cursor.take();
                let column = Some(name).filter(|n| !n.is_empty());
                self.cell(ty, text).map_err(|why| cursor.fail(column, &why))
            }
        }
    }

    fn holds(&self, predicate: omen_mir::CodeId, value: Val) -> Result<Val, String> {
        match (self.refine)(predicate, value.clone()) {
            Ok(true) => Ok(value),
            Ok(false) => Err("The value fails its refinement.".into()),
            Err(why) => Err(format!("The refinement cannot run: {why}")),
        }
    }

    fn cell(&self, ty: TypeId, text: &str) -> Result<Val, String> {
        let kind = &self.module.types[ty.index()];
        match &kind.layout {
            Layout::Refined { base, predicate } => self.holds(*predicate, self.cell(*base, text)?),
            Layout::Option(_) if text.is_empty() => Ok(Val::NONE),
            Layout::Option(item) => Ok(Val::some(self.cell(*item, text)?)),
            Layout::Bool => boolean(text).map(Val::Bool).ok_or_else(|| not_a(text, "Bool")),
            Layout::Int => Ok(Val::Num(Num::int(integer(text)?))),
            Layout::Str => Ok(Val::Str(text.into())),
            Layout::Date => parse_date(text).map(Val::Date).ok_or_else(|| not_a(text, "Date")),
            Layout::Weekday => WEEKDAYS
                .iter()
                .position(|d| *d == text)
                .map(|i| Val::Variant(i as u32, None))
                .ok_or_else(|| not_a(text, "Weekday")),
            Layout::Number(domain) => match self.unit(ty) {
                Some(unit) => number(*domain, text, &format!("number of {unit}")),
                None => number(*domain, text, &kind.schema),
            }
            .map(Val::Num),
            Layout::Prob(domain) => probability(*domain, text),
            Layout::Enum { name, variants } => variants
                .iter()
                .position(|(v, args)| v == text && args.is_empty())
                .map(|i| Val::Variant(i as u32, None))
                .ok_or_else(|| not_a(text, name)),
            _ => Err("A table cannot hold a value of this type.".into()),
        }
    }
}

fn sized(fault: &Fault, rows: &[Vec<String>], n: u32) -> Decoded<()> {
    if rows.len() == n as usize {
        return Ok(());
    }
    Err(fault.at(None, None, &format!("Expected {n} data rows, found {}.", rows.len())))
}

/// Says what a cell is not, and how to write what people often write instead.
fn not_a(text: &str, kind: &str) -> String {
    let mut shown: String = text.chars().take(40).collect();
    if shown.len() < text.len() {
        shown.push('…');
    }
    let article = if kind.starts_with(['I', 'A', 'E', 'O']) { "an" } else { "a" };
    let mut message = format!("`{shown}` is not {article} {kind}.");
    let digits = text.bytes().any(|b| b.is_ascii_digit());
    if digits && text.ends_with('%') {
        message.push_str(" Write a percentage as a fraction: `0.05`, not `5%`.");
    } else if digits && text.contains(['$', '€', '£', ',']) {
        message.push_str(" Write a plain number in the schema's unit: `1200`, not `$1,200`.");
    }
    message
}

fn boolean(text: &str) -> Option<bool> {
    match text {
        "true" | "TRUE" => Some(true),
        "false" | "FALSE" => Some(false),
        _ => None,
    }
}

/// The numbers JSON can write. A `Real` rounds as it does in JSON, and every
/// other domain keeps the decimal as written.
fn number(domain: Domain, text: &str, kind: &str) -> Result<Num, String> {
    let written = (!text.contains(|c: char| c.is_ascii_whitespace()))
        .then(|| serde_json::from_str::<serde_json::Number>(text).ok())
        .flatten();
    let Some(written) = written else { return Err(not_a(text, kind)) };
    let rounded = || decimal(&Value::Number(written)).ok_or_else(|| not_a(text, kind));
    match domain {
        Domain::Real => rounded(),
        _ => match exact_decimal(text) {
            Some(exact) => Ok(Num::Rat(exact)),
            None => match (domain, rounded()?) {
                (Domain::Open, real @ Num::Real(_)) => Ok(real),
                _ => Err(format!("`{text}` has no exact form.")),
            },
        },
    }
}

/// A decimal in JSON's grammar, if a rational holds it exactly.
fn exact_decimal(text: &str) -> Option<Rational> {
    let (sign, text) = text.strip_prefix('-').map_or((false, text), |rest| (true, rest));
    let (mut digits, exponent) = text.split_once(['e', 'E']).unwrap_or((text, "0"));
    if digits.contains('.') {
        digits = digits.trim_end_matches('0').trim_end_matches('.');
    }
    let mut value = Rational::parse(digits)?;
    if value != Rational::ZERO {
        let exponent: i32 = exponent.parse().ok()?;
        let power = 10i128.checked_pow(exponent.unsigned_abs())?;
        let (num, den) = if exponent < 0 { (1, power) } else { (power, 1) };
        value = value.mul(Rational::new(num, den)?)?;
    }
    Some(if sign { value.neg() } else { value })
}

fn integer(text: &str) -> Result<i64, String> {
    let value = number(Domain::Int, text, "Int")?;
    let whole = value.exact().ok().filter(|r| r.is_integer()).and_then(Rational::to_i64);
    match whole {
        Some(n) if (-super::SAFE..=super::SAFE).contains(&n) => Ok(n),
        Some(_) => Err(format!("`{text}` is not an Int within 2^53.")),
        None => Err(not_a(text, "Int")),
    }
}

fn probability(domain: Domain, text: &str) -> Result<Val, String> {
    let value = number(domain, text, "Prob")?;
    if value.order(Num::ZERO).is_ge() && value.order(Num::ONE).is_le() {
        Ok(Val::Num(value))
    } else {
        Err(format!("`{text}` is not a probability between 0 and 1."))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snapshot::{Bound, bind};
    use omen_mir::CodeId;
    use serde_json::json;

    fn module(source: &str) -> Module {
        let files = std::collections::BTreeMap::from([("m.omn".into(), source.to_string())]);
        let checked = omen_mir::check("m.omn", &files);
        checked.compiled.unwrap_or_else(|| panic!("{:#?}", checked.diagnostics)).module
    }

    fn try_bind(module: &Module, data: &[Value]) -> Result<Bound, Vec<Diagnostic>> {
        let all: Vec<HookId> = (0..module.hooks.len() as u32).map(HookId).collect();
        bind(module, &all, 21_915, data, false, &|_: CodeId, value: Val| {
            Ok(value.number().is_none_or(|n| n.order(Num::int(10)).is_lt()))
        })
    }

    fn table(format: &str, text: &str) -> Value {
        json!({"hook": null, "format": format, "file": "h.csv", "text": text})
    }

    /// The value of the one hook `H: ty`, or the message.
    fn read(ty: &str, text: &str) -> Result<Val, String> {
        let module = module(&format!("{ty}data H: T;\nreport r = H;\n"));
        match try_bind(&module, &[table("csv", text)]) {
            Ok(bound) => Ok(bound.values[0].clone().unwrap()),
            Err(problems) => Err(problems[0].message.clone()),
        }
    }

    fn of(ty: &str, text: &str) -> Result<Val, String> {
        read(&format!("type T = {ty};\n"), text)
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

    fn text(s: &str) -> Val {
        Val::Str(s.into())
    }

    #[test]
    fn reads_quoted_cells() {
        let rows = |text| records(text, ',').unwrap();
        let cells = |row: &[&str]| row.iter().map(ToString::to_string).collect::<Vec<_>>();
        assert_eq!(rows("\u{feff}a,b\r\n1, 2 \r\n"), [cells(&["a", "b"]), cells(&["1", " 2 "])]);
        assert_eq!(
            rows("\"x,\"\"y\"\"\r\nz\",\"\"\n3,"),
            [cells(&["x,\"y\"\r\nz", ""]), cells(&["3", ""])]
        );
        assert_eq!(rows("a\n\n"), [cells(&["a"]), cells(&[""])]);
        assert_eq!(rows(""), Vec::<Vec<String>>::new());
        assert_eq!(records("a\t\"b\tc\"", '\t').unwrap(), [cells(&["a", "b\tc"])]);
        for (bad, row, cell) in [("a\n\"b", 2, 1), ("a,\"b\"c", 1, 2), ("a\n1,x\"y", 2, 2)] {
            let broken = records(bad, ',').unwrap_err();
            assert_eq!((broken.row, broken.cell), (row, cell), "{bad}");
        }
    }

    #[test]
    fn types_cells_exactly() {
        assert_eq!(
            of("List<Bool>", "x\ntrue\nFALSE\n"),
            Ok(list(vec![Val::Bool(true), Val::Bool(false)]))
        );
        assert!(of("List<Bool>", "x\nTrue\n").is_err());
        assert_eq!(of("Int", "n\n9007199254740991"), Ok(rat((1 << 53) - 1, 1)));
        assert!(of("Int", "n\n9007199254740992").is_err());
        assert_eq!(of("Int", "n\n1.5e1"), Ok(rat(15, 1)));
        assert!(of("Int", "n\n1.5").is_err());
        for bad in ["+1", ".5", "05", " 1", "NaN", "1/2", ""] {
            assert!(of("Rat", &format!("n\n\"{bad}\"\n")).is_err(), "{bad}");
        }
        let long = "0.1000000000000000000000000001";
        let exact = Rational::new(10i128.pow(27) + 1, 10i128.pow(28)).unwrap();
        assert_eq!(of("Rat", &format!("n\n{long}")), Ok(Val::Num(Num::Rat(exact))));
        assert_eq!(of("Real", &format!("n\n{long}")), Ok(rat(1, 10)));
        assert_eq!(of("Rat", "n\n-25e-3"), Ok(rat(-1, 40)));
        // Whatever JSON would give, to the last bit.
        let json: f64 = serde_json::from_str("1e-60").unwrap();
        assert_eq!(of("Real", "n\n1e-60"), Ok(Val::Num(Num::Real(json))));
        assert!(of("Rat", "n\n1e-60").is_err());
        assert!(of("Prob", "p\n1.5").is_err());
        assert_eq!(of("List<String>", "name\n a \n"), Ok(list(vec![text(" a ")])));
        assert_eq!(
            of("List<Option<Int>>", "n\n\n2\n"),
            Ok(list(vec![Val::NONE, Val::some(rat(2, 1))]))
        );
        let colours = "enum C { Red, Blue }\ntype T = List<C>;\n";
        assert_eq!(read(colours, "c\nBlue\n"), Ok(list(vec![Val::Variant(1, None)])));
        assert!(read(colours, "c\nblue\n").is_err());
    }

    #[test]
    fn lays_out_containers() {
        let source = "struct C { low: Int, high: Int }\nstruct P { name: String, cost: C }\n";
        let row = |name: &str, a, b| product(vec![text(name), product(vec![rat(a, 1), rat(b, 1)])]);
        let many =
            read(&format!("{source}type T = List<P>;\n"), "cost.high,name,cost.low\n2,a,1\n");
        assert_eq!(many, Ok(list(vec![row("a", 1, 2)])));
        let one = format!("{source}type T = P;\n");
        assert_eq!(read(&one, "name,cost.low,cost.high\nb,3,4"), Ok(row("b", 3, 4)));
        assert!(read(&one, "name,cost.low,cost.high\nb,3,4\nc,5,6").is_err());
        let pair = |k: &str, v| product(vec![text(k), rat(v, 1)]);
        assert_eq!(of("Map<String, Int>", "value,key\n1,a\n"), Ok(list(vec![pair("a", 1)])));
        assert!(
            of("Map<String, Int>", "key,value\na,1\na,2\n")
                .unwrap_err()
                .contains("row 3: This key")
        );
        assert!(of("Simplex<2>", "w\n0.1\n0.9\n").is_ok());
        assert!(of("Simplex<2>", "w\n0.5\n0.6\n").is_err());
        assert!(of("Vec<Int, 2>", "n\n1\n").is_err());
        assert!(of("List<List<Int>>", "n\n1\n").unwrap_err().contains("JSON"));
    }

    #[test]
    fn names_the_place_of_a_problem() {
        let source = "struct R { bonds: Real }\ntype T = List<R>;\n";
        let why = |text| read(source, text).unwrap_err();
        assert_eq!(why("bonds\n1\nn/a\n"), "h.csv row 3, column `bonds`: `n/a` is not a Real.");
        assert!(why("bonds\n\"$1,200\"\n").contains("`1200`"));
        assert!(why("bonds\n5%\n").contains("`0.05`"));
        assert_eq!(
            why("bond\n1\n"),
            "h.csv row 1, column `bond`: No such column in this type. Did you mean `bonds`?"
        );
        assert_eq!(
            why("bonds,bonds\n1,2\n"),
            "h.csv row 1, column `bonds`: This column appears twice."
        );
        assert_eq!(why("bonds\n1,2\n"), "h.csv row 2: 2 cells, but the header has 1.");
        assert!(why("").contains("header row"));
        assert!(of("List<Int>", "1\n2\n").unwrap_err().contains("header row is missing"));
        // A quoted line break does not start a row.
        let two = of("Map<String, Int>", "key,value\n\"a\nb\",1\nc,x\n").unwrap_err();
        assert!(two.starts_with("h.csv row 3, column `value`"), "{two}");
        let small = "type Small = Int where self < 10;\ntype T = List<Small>;\n";
        assert!(read(small, "n\n12\n").unwrap_err().contains("row 2, column `n`: The value fails"));
    }

    #[test]
    fn headers_may_state_the_unit() {
        let ty = "unit Seat;\ntype T = List<Rat*USD/Seat>;\n";
        let value = Ok(list(vec![rat(5, 2)]));
        assert_eq!(read(ty, "price [USD/Seat]\n2.5\n"), value);
        assert_eq!(read(ty, "price\n2.5\n"), value);
        assert!(read(ty, "price [USD]\n2.5\n").unwrap_err().contains("USD/Seat, not USD"));
        assert!(of("List<Int>", "n [USD]\n1\n").is_err());
    }

    #[test]
    fn series_rows_are_versions() {
        let source = "data H: Series<Int>;\nreport r = as_of_cut(H, now);\n";
        let module = module(source);
        let load = |text: &str| try_bind(&module, &[table("csv", text)]);
        let head = "id,event,available,revision,value,deleted\n";
        let rows =
            format!("{head}a,2029-01-01,2029-01-02,0,1,false\na,2029-01-01,2029-01-03,1,,true\n");
        let bound = load(&rows).unwrap();
        let Some(Val::Series(versions)) = &bound.values[0] else { panic!() };
        assert_eq!((versions[0].value.clone(), versions[1].value.clone()), (Some(rat(1, 1)), None));
        let bad = |row: &str| load(&format!("{head}{row}\n")).unwrap_err()[0].message.clone();
        assert!(bad("a,2029-01-01,2029-01-02,0,1,true").contains("A deletion has no value"));
        assert!(bad("a,2029-02-01,2029-01-02,0,1,false").contains("row 2: The series is invalid"));
        assert!(bad("a,2029-13-01,2029-01-02,0,1,false").contains("column `event`"));
    }

    #[test]
    fn finds_the_hook_of_a_file() {
        let module = module(
            "data MonthlyReturns: List<Int>;\ndata Costs: List<Int>;\n\
             report r = (MonthlyReturns, Costs);\n",
        );
        let both: BTreeSet<HookId> = [HookId(0), HookId(1)].into();
        let id = |name: &str| {
            let found = module.hooks.iter().position(|h| bare(&h.id) == name).unwrap();
            Ok(HookId(found as u32))
        };
        let find = |named, file| resolve(&module, &both, named, file);
        for file in [
            "MonthlyReturns.csv",
            "m.MonthlyReturns.tsv",
            "monthly_returns.csv",
            "monthly-returns.v.csv",
        ] {
            let found = find(None, file);
            if file.ends_with(".v.csv") {
                assert!(found.unwrap_err().contains("m.Costs"));
            } else {
                assert_eq!(found, id("MonthlyReturns"), "{file}");
            }
        }
        assert_eq!(find(Some("Costs"), "x.csv"), id("Costs"));
        assert_eq!(find(Some("m.Costs"), "MonthlyReturns.csv"), id("Costs"));
        assert!(find(Some("costs"), "x.csv").is_err());
        let alone: BTreeSet<HookId> = [HookId(0)].into();
        assert_eq!(resolve(&module, &alone, None, "x.csv"), Ok(HookId(0)));
    }

    #[test]
    fn a_table_is_an_undated_fact() {
        let module = module("data H: List<Int>;\nreport r = H;\n");
        let item = json!({"hook": "H", "format": "tsv", "file": "my data%.tsv", "text": "n\n1\n"});
        let bound = try_bind(&module, std::slice::from_ref(&item)).unwrap();
        let entry = bound.entries[0].as_ref().unwrap();
        assert_eq!(entry.source_uri, "urn:omen:file:my%20data%25.tsv");
        assert_eq!((entry.standing, &entry.synced_at, entry.stale), (Standing::Fact, &None, false));
        assert!(bound.warnings.is_empty());
        assert!(try_bind(&module, &[item.clone(), item.clone()]).is_err());
        for (field, value) in
            [("format", json!("xls")), ("file", json!("a/b.csv")), ("n", json!(1))]
        {
            let mut bad = item.clone();
            bad[field] = value;
            assert!(try_bind(&module, &[bad]).is_err(), "{field}");
        }
    }
}
