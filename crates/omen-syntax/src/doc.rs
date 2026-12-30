//! A small Wadler-style layout engine with first-class line comments.

pub(crate) const WIDTH: usize = 100;
const INDENT: usize = 4;

#[derive(Clone, Debug)]
pub(crate) enum Doc {
    Nil,
    Text(String),
    /// A space, or a line break when the enclosing group is broken.
    Line,
    /// Nothing, or a line break when the enclosing group is broken.
    Soft,
    Hard,
    /// At most one empty line between two lines of content.
    Blank,
    /// A comment ending the current line. Text printed after it goes before it.
    Trailing(String),
    /// A comment on a line of its own.
    Own(String),
    Indent(Box<Doc>),
    Group(Box<Doc>, bool),
    Concat(Vec<Doc>),
}

impl Doc {
    pub fn text(text: impl Into<String>) -> Doc {
        Doc::Text(text.into())
    }

    pub fn indent(doc: Doc) -> Doc {
        Doc::Indent(Box::new(doc))
    }

    /// Breaks as a unit when it does not fit or contains a mandatory break.
    pub fn group(doc: Doc) -> Doc {
        let broken = doc.must_break();
        Doc::Group(Box::new(doc), broken)
    }

    pub fn broken(doc: Doc) -> Doc {
        Doc::Group(Box::new(doc), true)
    }

    pub fn must_break(&self) -> bool {
        match self {
            Doc::Hard | Doc::Blank | Doc::Trailing(_) | Doc::Own(_) => true,
            Doc::Nil | Doc::Text(_) | Doc::Line | Doc::Soft => false,
            Doc::Group(_, broken) => *broken,
            Doc::Indent(doc) => doc.must_break(),
            Doc::Concat(docs) => docs.iter().any(Doc::must_break),
        }
    }

    pub fn print(&self) -> String {
        let mut printer = Printer { out: String::new(), column: 0, fresh: true, comment: None };
        printer.run(self);
        printer.finish()
    }
}

struct Printer {
    out: String,
    column: usize,
    /// Nothing is on the current line yet. Indentation is written lazily.
    fresh: bool,
    comment: Option<String>,
}

type Command<'a> = (usize, bool, &'a Doc);

impl Printer {
    fn run(&mut self, doc: &Doc) {
        let mut stack: Vec<Command> = vec![(0, true, doc)];
        while let Some((indent, broken, doc)) = stack.pop() {
            match doc {
                Doc::Nil => {}
                Doc::Text(text) => self.write(indent, text),
                Doc::Line if !broken => self.write(indent, " "),
                Doc::Soft if !broken => {}
                Doc::Line | Doc::Soft | Doc::Hard => self.newline(),
                Doc::Blank => {
                    self.newline();
                    if !self.out.is_empty() && !self.out.ends_with("\n\n") {
                        self.out.push('\n');
                    }
                }
                Doc::Trailing(text) if self.comment.is_none() && !self.fresh => {
                    self.comment = Some(text.clone());
                }
                Doc::Trailing(text) | Doc::Own(text) => {
                    self.newline();
                    self.write(indent, text);
                    self.newline();
                }
                Doc::Indent(doc) => stack.push((indent + 1, broken, doc)),
                Doc::Group(doc, forced) => {
                    let flat = !forced && self.fits(doc, indent, &stack);
                    stack.push((indent, !flat, doc));
                }
                Doc::Concat(docs) => stack.extend(docs.iter().rev().map(|d| (indent, broken, d))),
            }
        }
    }

    fn write(&mut self, indent: usize, text: &str) {
        if self.fresh {
            self.fresh = false;
            self.column = indent * INDENT;
            self.out.extend(std::iter::repeat_n(' ', self.column));
        }
        self.out.push_str(text);
        self.column += text.chars().count();
    }

    fn newline(&mut self) {
        if self.fresh {
            return;
        }
        self.end_line();
        self.out.push('\n');
        self.fresh = true;
        self.column = 0;
    }

    fn end_line(&mut self) {
        let len = self.out.trim_end_matches(' ').len();
        self.out.truncate(len);
        if let Some(comment) = self.comment.take() {
            self.out.push(' ');
            self.out.push_str(&comment);
        }
    }

    /// Whether `doc` fits flat, together with whatever follows it on the line.
    fn fits(&self, doc: &Doc, indent: usize, rest: &[Command]) -> bool {
        let used = if self.fresh { indent * INDENT } else { self.column };
        let Some(mut room) = WIDTH.checked_sub(used) else { return false };
        let mut rest = rest.iter().rev();
        let mut stack: Vec<(bool, &Doc)> = vec![(false, doc)];
        loop {
            let Some((broken, doc)) = stack.pop() else {
                match rest.next() {
                    Some((_, broken, doc)) => stack.push((*broken, doc)),
                    None => return true,
                }
                continue;
            };
            let width = match doc {
                Doc::Nil | Doc::Trailing(_) => 0,
                Doc::Text(text) => text.chars().count(),
                Doc::Line | Doc::Soft if broken => return true,
                Doc::Line => 1,
                Doc::Soft => 0,
                Doc::Hard | Doc::Blank | Doc::Own(_) => return true,
                Doc::Indent(doc) => {
                    stack.push((broken, doc));
                    0
                }
                Doc::Group(doc, forced) => {
                    stack.push((broken || *forced, doc));
                    0
                }
                Doc::Concat(docs) => {
                    stack.extend(docs.iter().rev().map(|d| (broken, d)));
                    0
                }
            };
            match room.checked_sub(width) {
                Some(left) => room = left,
                None => return false,
            }
        }
    }

    fn finish(mut self) -> String {
        self.newline();
        let len = self.out.trim_end_matches('\n').len();
        self.out.truncate(len);
        if !self.out.is_empty() {
            self.out.push('\n');
        }
        self.out
    }
}
