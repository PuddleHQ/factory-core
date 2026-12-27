//! Which lines of a journal can hold a secret (flow 8 §5, F8-J24). The event log
//! forgets nothing, and what it holds reaches the prompts of runs. So a line goes
//! whole, whatever part of it is the secret, and a line in doubt goes too.
//!
//! A secret is known by its value, when the config has it or names its file, or by its
//! form. Both are looked for in each line and over the ends of the lines, and as the
//! text is written and with its escapes undone, with the codes of a terminal and without.

use super::codes;
use crate::config::token_hash;
use std::collections::{HashMap, HashSet};
use std::fmt;
use std::iter::repeat_n;
use std::time::Instant;

/// A line that has so many bytes in a row of a known secret holds a part of it. A
/// shorter secret counts whole.
const PIECE: usize = 8;
/// How often escapes are undone: a URL in a JSON string in the debug form of an error.
const DEPTH: usize = 3;

/// How each message of the core on stderr begins.
const OWN: &str = "factory-core: ";

/// What each token of its kind starts with: those of GitHub, of Claude, of an operator
/// and of a host, and each JSON web token.
const TOKENS: &[&[u8]] = &[
    b"ghp_",
    b"gho_",
    b"ghu_",
    b"ghs_",
    b"ghr_",
    b"github_pat_",
    b"sk-ant-",
    b"fco_",
    b"fch_",
    b"eyJ",
];

/// What stands in front of a secret, in small letters.
/// More of the name can follow, as in `password`, `secret_key` and `tokens`.
const NAMES: &[&[u8]] = &[
    b"pass",
    b"pwd",
    b"secret",
    b"token",
    b"api_key",
    b"api-key",
    b"apikey",
    b"private_key",
    b"authorization",
    b"credential",
];

/// So many letters and digits, with so many changes between them, are no words.
const RANDOM: usize = 16;
const RANDOM_CHANGES: usize = 4;

/// The digits of the name of a commit, and of the parts of a UUID. A token of GitHub from
/// before 2021 has the form of a commit, and one that a person made can have either.
const COMMIT: usize = 40;
const UUID: [usize; 5] = [8, 4, 4, 4, 12];

/// So many numbers of a byte in a row, each between two commas, are a text.
const BYTES: usize = 4;

/// The secrets that are known by their value.
#[derive(Default)]
pub struct Secrets {
    pieces: Pieces,
    /// The same of its letters and digits alone, which no quoting changes.
    bare_pieces: Pieces,
    short: Vec<Vec<u8>>,
    /// Whether there is a token of GitHub that is not among the values.
    pub has_unknown_token: bool,
    /// What `token_hash` gives for the token of each operator.
    pub operators: HashSet<String>,
    /// Whether the tokens of the operators have hashes that are not in `operators`.
    has_unknown_operators: bool,
}

impl fmt::Debug for Secrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Secrets(not shown)")
    }
}

impl Secrets {
    /// Each line of `values` is a secret of its own.
    pub fn new(values: &[String]) -> Self {
        let mut known = Self::default();
        for line in values.iter().flat_map(|value| value.lines()) {
            known.add_line(line);
        }
        known
    }

    /// Nothing is known by its value then, and no word can be told from a token.
    pub fn without_a_config() -> Self {
        Self {
            has_unknown_token: true,
            has_unknown_operators: true,
            ..Self::default()
        }
    }

    /// The lines of a file with a private key, without the first and the last one, which
    /// are the same in every key.
    pub fn add_key(&mut self, file: &str) {
        let is_end = |line: &str| line.starts_with("-----BEGIN ") || line.starts_with("-----END ");
        for line in file.lines().filter(|line| !is_end(line)) {
            self.add_line(line);
        }
    }

    /// A secret from a URL can have percents in it, and is known without them too.
    fn add_line(&mut self, line: &str) {
        let written: Text = line.trim().bytes().map(|b| (b, 0)).collect();
        let meant = written.without_percents();
        for secret in [Some(written), meant].into_iter().flatten() {
            self.add(secret.bytes);
        }
    }

    fn add(&mut self, secret: Vec<u8>) {
        let bare: Vec<u8> = secret.iter().copied().filter(|b| is_bare(*b)).collect();
        self.bare_pieces.add(&bare);
        if secret.get(..PIECE).is_some() {
            self.pieces.add(&secret);
        } else {
            self.short.push(secret);
        }
    }

    /// For each of `lines`, whether it can hold a secret or a part of one. `None` when
    /// that is not known at the time `until`: a text can be made to take long.
    pub fn found_in(&self, lines: &[String], until: Instant) -> Option<Vec<bool>> {
        let clock = Clock(until);
        if clock.is_over() {
            return None;
        }
        let mut found = Marks::none(lines.len());
        // A code can stand in a name, and `ESC[password=x` is no code.
        let plain: Vec<String> = lines.iter().map(|line| codes::plain(line)).collect();
        let is_shown = |c: &char| *c == '\t' || !c.is_control();
        let with_codes = lines
            .iter()
            .map(|line| line.chars().filter(is_shown).collect());
        let with_codes: Vec<String> = with_codes.collect();
        let of = |lines: &[String], has_codes: bool| {
            let apart = Text::of(lines, "\n", |line| line);
            let joined = Text::of(lines, "", |line| line);
            [apart, joined, Text::of(lines, "", message)].map(|text| Text { has_codes, ..text })
        };
        let mut forms: Vec<Text> = of(&plain, false).into();
        if with_codes != plain {
            forms.extend(of(&with_codes, true));
        }
        // All forms of one depth together: one that comes again has had its own forms.
        let (mut searched, mut hashed) = (HashSet::new(), HashMap::new());
        for is_decoded in repeat_n(true, DEPTH).chain([false]) {
            let mut next = Vec::new();
            for text in forms {
                if searched.contains(&text) {
                    continue;
                }
                self.mark(&text, &mut found, &mut hashed, &clock);
                if clock.is_over() {
                    return None;
                }
                if is_decoded {
                    next.extend(text.without_percents());
                    next.extend(text.without_escapes());
                    next.extend(text.without_codes());
                }
                searched.insert(text);
            }
            forms = next;
        }
        Some(found.lines())
    }

    fn mark(
        &self,
        text: &Text,
        found: &mut Marks,
        hashed: &mut HashMap<Vec<u8>, bool>,
        clock: &Clock,
    ) {
        let mut mark = |from: usize, to: usize| {
            let to = to.min(text.line_of.len());
            let lines = text.line_of.get(from..to).unwrap_or_default();
            if let ([first, ..], [.., last]) = (lines, lines) {
                found.add(*first, *last);
            }
        };
        self.values(&text.bytes, clock, &mut mark);
        self.hashes(text, hashed, clock, &mut mark);
        tokens(&text.bytes, clock, &mut mark);
        named(&text.bytes, clock, &mut mark);
        urls(&text.bytes, clock, &mut mark);
        keys(&text.bytes, clock, &mut mark);
        numbers(&text.bytes, &mut mark);
        // `[32m` and the commit after it look like one word that nobody wrote.
        if !text.has_codes {
            self.random(text, &mut mark);
        }
    }

    fn values(&self, text: &[u8], clock: &Clock, mark: &mut impl FnMut(usize, usize)) {
        for (at, piece) in text.windows(PIECE).enumerate() {
            if self.pieces.contains(piece) {
                mark(at, at + PIECE);
            }
        }
        for (at, length) in found(text, &self.short, clock) {
            mark(at, at + length);
        }
        let bare = text.iter().copied().enumerate();
        let (places, bare): (Vec<usize>, Vec<u8>) = bare.filter(|(_, b)| is_bare(*b)).unzip();
        for (piece, places) in bare.windows(PIECE).zip(places.windows(PIECE)) {
            if let ([first, .., last], true) = (places, self.bare_pieces.contains(piece)) {
                mark(*first, last + 1);
            }
        }
    }

    fn is_operator(&self, word: &[u8], hashed: &mut HashMap<Vec<u8>, bool>) -> bool {
        if let Some(is_known) = hashed.get(word) {
            return *is_known;
        }
        let hash = token_hash(&String::from_utf8_lossy(word));
        let is_known = self.operators.contains(&hash);
        hashed.insert(word.to_vec(), is_known);
        is_known
    }

    /// The tokens of the operators, each as a word of letters, digits and `-`, or with
    /// other characters between two spaces or quotes. `hashed` has the words of the
    /// texts before this one.
    fn hashes(
        &self,
        text: &Text,
        hashed: &mut HashMap<Vec<u8>, bool>,
        clock: &Clock,
        mark: &mut impl FnMut(usize, usize),
    ) {
        if self.operators.is_empty() {
            return;
        }
        let whole = |a: &u8, b: &u8| !(ends_a_value(*a) || ends_a_value(*b));
        let whole = text.bytes.chunk_by(whole);
        for words in [text.words().collect::<Vec<_>>(), whole.collect()] {
            let mut at = 0;
            for word in words.into_iter().take_while(|_| !clock.is_over()) {
                if self.is_operator(word, hashed) {
                    mark(at, at + word.len());
                }
                at += word.len();
            }
        }
    }

    /// What no person wrote: letters and digits without the shape of words. The name of a
    /// commit and a UUID stay, but not when one can be a token that is not known.
    fn random(&self, text: &Text, mark: &mut impl FnMut(usize, usize)) {
        // The place of each letter and digit since the last other character, and how many
        // changes there are up to it.
        let mut run: Vec<(usize, usize)> = Vec::new();
        let mut before = b' ';
        let mut is_random = false;
        let mut at = 0;
        for word in text.words() {
            let (is_commit, is_uuid) = (is_commit(word), is_uuid(word));
            if (self.has_unknown_token && is_commit) || (self.has_unknown_operators && is_uuid) {
                mark(at, at + word.len());
            }
            for b in word.iter().copied() {
                if is_commit || is_uuid || !(b.is_ascii_alphanumeric() || b"_-+/=".contains(&b)) {
                    run.clear();
                    is_random = false;
                } else if b.is_ascii_alphanumeric() {
                    let changes = run.last().map_or(0, |(last, changes)| {
                        let is_change = before.is_ascii_digit() != b.is_ascii_digit()
                            || (before.is_ascii_lowercase() && b.is_ascii_uppercase());
                        changes + usize::from(last + 1 == at && is_change)
                    });
                    run.push((at, changes));
                    let first = run.len().checked_sub(RANDOM).and_then(|no| run.get(no));
                    is_random |= first.is_some_and(|(_, old)| changes - old >= RANDOM_CHANGES);
                }
                if let (true, Some((from, _))) = (is_random, run.first()) {
                    mark(*from, at + 1);
                }
                before = b;
                at += 1;
            }
        }
    }
}

/// A letter or a digit, or a part of a letter that is not ASCII.
fn is_bare(b: u8) -> bool {
    b.is_ascii_alphanumeric() || !b.is_ascii()
}

/// When a search gives up. Each loop over what a text has looks at it, so the time that
/// a text takes has a limit whatever stands in it.
struct Clock(Instant);

impl Clock {
    fn is_over(&self) -> bool {
        Instant::now() >= self.0
    }
}

/// Which lines are marked. A mark costs the same for one line and for thousands, or a
/// text made for it would keep the boot busy for minutes.
struct Marks {
    /// How many marks begin with each line.
    begin: Vec<usize>,
    end: Vec<usize>,
}

impl Marks {
    fn none(lines: usize) -> Self {
        let none = vec![0; lines];
        Self {
            begin: none.clone(),
            end: none,
        }
    }

    fn add(&mut self, first: usize, last: usize) {
        for (counts, line) in [(&mut self.begin, first), (&mut self.end, last)] {
            if let Some(count) = counts.get_mut(line) {
                *count += 1;
            }
        }
    }

    fn lines(self) -> Vec<bool> {
        let mut open = 0;
        let lines = self.begin.into_iter().zip(self.end);
        lines
            .map(|(begin, end)| {
                open += begin;
                let is_marked = open > 0;
                open -= end;
                is_marked
            })
            .collect()
    }
}

/// Every `PIECE` bytes in a row of the secrets, by the first of them: most places of a
/// journal begin with a byte that no piece begins with, and need no other look.
struct Pieces(Vec<HashSet<Vec<u8>>>);

impl Default for Pieces {
    fn default() -> Self {
        Self((0..=u8::MAX).map(|_| HashSet::new()).collect())
    }
}

impl Pieces {
    fn add(&mut self, secret: &[u8]) {
        for piece in secret.windows(PIECE) {
            let same = piece.first().and_then(|b| self.0.get_mut(usize::from(*b)));
            if let Some(same) = same {
                same.insert(piece.to_vec());
            }
        }
    }

    fn contains(&self, piece: &[u8]) -> bool {
        let same = piece.first().and_then(|b| self.0.get(usize::from(*b)));
        same.is_some_and(|same| same.contains(piece))
    }
}

/// Lines as one text, with the line of each byte.
#[derive(PartialEq, Eq, Hash)]
struct Text {
    bytes: Vec<u8>,
    line_of: Vec<usize>,
    /// Whether the codes of a terminal are left in it, each without its ESC.
    has_codes: bool,
}

impl Text {
    /// The `part` of each line, with `end` after it. A line of the core's own begins a
    /// message, so it goes on with nothing.
    fn of<'l>(lines: &'l [String], end: &str, part: impl Fn(&'l str) -> &'l str) -> Self {
        let whole = lines.iter().enumerate().flat_map(|(no, line)| {
            let line = part(line);
            let start = if line.starts_with(OWN) { "\n" } else { "" };
            let line = start.bytes().chain(line.bytes()).chain(end.bytes());
            line.map(move |b| (b, no))
        });
        whole.collect()
    }

    /// Its words of letters, digits and `-`, each in one line, and what is between them.
    fn words(&self) -> impl Iterator<Item = &[u8]> {
        let of_word = |b: Option<&u8>| b.is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'-');
        let goes_on = move |at: &usize| {
            let next = at + 1;
            of_word(self.bytes.get(*at))
                && of_word(self.bytes.get(next))
                && self.line_of.get(*at) == self.line_of.get(next)
        };
        let mut from = 0;
        std::iter::from_fn(move || {
            let start = from;
            let more = (start..self.bytes.len()).take_while(goes_on).count();
            from = start + more + 1;
            self.bytes.get(start..from)
        })
    }

    /// With each `%2F` as the byte that it stands for. `None` without one.
    fn without_percents(&self) -> Option<Self> {
        self.decoded(|rest| match rest {
            [b'%', digits @ ..] => match hex(digits, 2) {
                (byte, 2) => Some((vec![u8::try_from(byte).ok()?], 3)),
                _ => None,
            },
            _ => None,
        })
    }

    /// With the escapes of JSON, of Rust and of a shell undone. The end of a line
    /// becomes nothing, as at the end of a real one. `None` without an escape.
    fn without_escapes(&self) -> Option<Self> {
        let character = |digits: &[u8], most, around| {
            let (number, length) = hex(digits, most);
            let text = char::from_u32(number).map(String::from);
            Some((text.unwrap_or_default().into_bytes(), length + around))
        };
        self.decoded(|rest| match rest {
            [b'\\', b'n' | b'r' | b't', ..] => Some((vec![], 2)),
            [b'\\', b'x', digits @ ..] => match hex(digits, 2) {
                (byte, 2) => Some((vec![u8::try_from(byte).ok()?], 4)),
                _ => None,
            },
            [b'\\', b'u', b'{', digits @ ..] => character(digits, 6, 4),
            [b'\\', b'u', digits @ ..] => character(digits, 4, 2),
            [b'\\', b, ..] => Some((vec![*b], 2)),
            _ => None,
        })
    }

    /// Without the codes of a terminal that an escape stood for.
    fn without_codes(&self) -> Option<Self> {
        self.decoded(|rest| Some((vec![], codes::length(rest)?)))
    }

    /// `decode` gives the bytes that an escape at the start of a text stands for, and
    /// the length of the escape.
    fn decoded(&self, decode: impl Fn(&[u8]) -> Option<(Vec<u8>, usize)>) -> Option<Self> {
        let (mut rest, mut lines) = (self.bytes.as_slice(), self.line_of.as_slice());
        let mut out = Vec::new();
        let mut has_one = false;
        while let ([b, ..], [line, ..]) = (rest, lines) {
            let length = if let Some((decoded, length)) = decode(rest) {
                has_one = true;
                out.extend(decoded.into_iter().map(|b| (b, *line)));
                length
            } else {
                out.push((*b, *line));
                1
            };
            rest = rest.get(length..).unwrap_or_default();
            lines = lines.get(length..).unwrap_or_default();
        }
        has_one.then(|| Self {
            has_codes: self.has_codes,
            ..out.into_iter().collect()
        })
    }
}

impl FromIterator<(u8, usize)> for Text {
    fn from_iter<T: IntoIterator<Item = (u8, usize)>>(bytes: T) -> Self {
        let (bytes, line_of) = bytes.into_iter().unzip();
        Self {
            bytes,
            line_of,
            has_codes: false,
        }
    }
}

/// The number that `text` starts with, of at most `most` hex digits, and how many it has.
fn hex(text: &[u8], most: usize) -> (u32, usize) {
    let digits = text.iter().take(most);
    let digits = digits.map_while(|b| char::from(*b).to_digit(16));
    digits.fold((0, 0), |(number, length), digit| {
        (number * 16 + digit, length + 1)
    })
}

/// A line without what `journalctl` puts in front of it, as in
/// `Dec 26 14:00:01 host factory-core[123]: `.
fn message(line: &str) -> &str {
    line.split_once("]: ").map_or(line, |(_, message)| message)
}

/// Each place of one of `wanted` in `text` and the length of that one, until the time is
/// over.
fn found<W: AsRef<[u8]>>(text: &[u8], wanted: &[W], clock: &Clock) -> Vec<(usize, usize)> {
    let begin_with = |b: u8| {
        let all = wanted.iter().map(AsRef::as_ref);
        all.filter(|w: &&[u8]| w.first() == Some(&b)).collect()
    };
    let by_first: Vec<Vec<&[u8]>> = (0..=u8::MAX).map(begin_with).collect();
    let mut places = Vec::new();
    for (at, b) in text.iter().enumerate() {
        for wanted in by_first.get(usize::from(*b)).into_iter().flatten() {
            if clock.is_over() {
                return places;
            }
            if has(text, at, wanted) {
                places.push((at, wanted.len()));
            }
        }
    }
    places
}

/// Whether `wanted` stands at that place.
fn has(text: &[u8], at: usize, wanted: &[u8]) -> bool {
    text.get(at..).is_some_and(|rest| rest.starts_with(wanted))
}

/// For each place in a text, how many bytes in a row are so from there on. Many names can
/// stand in or before one run: to count it again for each of them takes minutes.
struct Runs(Vec<usize>);

impl Runs {
    fn of(text: &[u8], is_so: impl Fn(u8) -> bool) -> Self {
        let mut run = 0;
        let from_the_end = text.iter().rev().map(|b| {
            run = if is_so(*b) { run + 1 } else { 0 };
            run
        });
        let mut runs: Vec<usize> = from_the_end.collect();
        runs.reverse();
        Self(runs)
    }

    fn at(&self, place: usize) -> usize {
        self.0.get(place).copied().unwrap_or_default()
    }
}

fn is_space(b: u8) -> bool {
    b.is_ascii_whitespace()
}

fn is_quote(b: u8) -> bool {
    b"\"'`\\".contains(&b)
}

fn ends_a_value(b: u8) -> bool {
    is_space(b) || is_quote(b)
}

fn of_token(b: u8) -> bool {
    b.is_ascii_alphanumeric() || b"_-.+/=".contains(&b)
}

fn tokens(text: &[u8], clock: &Clock, mark: &mut impl FnMut(usize, usize)) {
    let runs = Runs::of(text, of_token);
    for (at, length) in found(text, TOKENS, clock) {
        let rest = at + length;
        mark(at, rest + runs.at(rest));
    }
}

/// What has a name in front that says what it is: `password=x`, `"token": "x"`,
/// `PASSWORD 'x'`, `Secret("x")`, `--password x` and `Bearer x`. Not `password
/// authentication failed`.
fn named(text: &[u8], clock: &Clock, mark: &mut impl FnMut(usize, usize)) {
    let small = text.to_ascii_lowercase();
    let (spaces, quotes) = (Runs::of(text, is_space), Runs::of(text, is_quote));
    let between = Runs::of(text, |b| ends_a_value(b) || b"=:>{[(".contains(&b));
    let of_names = Runs::of(text, |b| b.is_ascii_alphanumeric() || b"_-".contains(&b));
    let of_values = Runs::of(text, |b| !is_space(b));
    for (at, length) in found(&small, NAMES, clock) {
        let rest = at + length;
        let end = rest + of_names.at(rest);
        let closed = end + quotes.at(end);
        let closed = closed + spaces.at(closed);
        let is_set = match small.get(closed..).unwrap_or_default() {
            [b'=' | b':', ..] => true,
            [b'(', b, ..] | [b, ..] => is_quote(*b),
            [] => false,
        };
        let is_option = small
            .get(..at)
            .is_some_and(|before| before.ends_with(b"--"));
        if is_set || is_option {
            let mut value = end + between.at(end);
            if has(&small, value, b"some(") {
                value += 5;
                value += between.at(value);
            }
            mark(at, value + of_values.at(value));
        }
    }
    let of_tokens = Runs::of(text, of_token);
    for (at, length) in found(&small, &["bearer ", "basic "], clock) {
        let rest = at + length;
        let value = of_tokens.at(rest);
        if value >= PIECE {
            mark(at, rest + value);
        }
    }
}

/// A URL with a login in it, or with what can be the start of one.
fn urls(text: &[u8], clock: &Clock, mark: &mut impl FnMut(usize, usize)) {
    let whole = Runs::of(text, |b| !is_space(b));
    let without_login = Runs::of(text, |b| !is_space(b) && b != b'@');
    let of_host = Runs::of(text, |b| !is_space(b) && !b"/?#".contains(&b));
    for (at, length) in found(text, &["://"], clock) {
        let start = at + length;
        let host = text.get(start..start + of_host.at(start));
        let host = host.unwrap_or_default();
        // `127.0.0.1:7443,` has a port, and `factory:hunt` has not.
        let mut parts = host.rsplit(|b| *b == b':');
        let is_port = parts.next().is_some_and(|port| {
            let after = port.iter().skip_while(|b| b.is_ascii_digit());
            !after.copied().any(is_bare)
        });
        let has_port = parts.next().is_some();
        let has_login = without_login.at(start) != whole.at(start);
        if has_login || (has_port && !is_port) {
            mark(at, start + whole.at(start));
        }
    }
}

/// A private key, from its first line to its last. One of the two can be cut off.
fn keys(text: &[u8], clock: &Clock, mark: &mut impl FnMut(usize, usize)) {
    let mut begun = None;
    for (at, _) in found(text, &["PRIVATE KEY"], clock) {
        // `END ENCRYPTED PRIVATE KEY` is the longest.
        let before = text.get(at.saturating_sub(16)..at).unwrap_or_default();
        if before.windows(4).any(|b| b == b"END ") {
            mark(begun.take().unwrap_or(0), at + 1);
        } else {
            begun.get_or_insert(at);
        }
    }
    if let Some(begun) = begun {
        mark(begun, text.len());
    }
}

fn is_hex(word: &[u8]) -> bool {
    let is_digit = |b: &u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
    word.iter().all(is_digit)
}

fn is_commit(word: &[u8]) -> bool {
    word.len() == COMMIT && is_hex(word)
}

fn is_uuid(word: &[u8]) -> bool {
    let mut parts = word.split(|b| *b == b'-');
    parts.clone().map(<[u8]>::len).eq(UUID) && parts.all(is_hex)
}

/// A text as the debug form of its bytes: `[102, 99, 111, 95]`.
fn numbers(text: &[u8], mark: &mut impl FnMut(usize, usize)) {
    let (mut at, mut from, mut in_a_row) = (0_usize, 0_usize, 0);
    for part in text.split(|b| *b == b',') {
        let number = str::from_utf8(part.trim_ascii()).unwrap_or_default();
        if number.parse::<u8>().is_ok() {
            if in_a_row == 0 {
                from = at;
            }
            in_a_row += 1;
            if in_a_row >= BYTES {
                // With the comma in front, which ends the line of the number there.
                mark(from.saturating_sub(1), at + part.len());
            }
        } else {
            in_a_row = 0;
        }
        at += part.len() + 1;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PASSWORD: &str = "k9/Q\"v é+%z7\\m:Wd";

    /// Put together here, so that the scan for secrets finds no key in this file.
    fn ends_of_a_key() -> [String; 2] {
        ["BEGIN", "END"].map(|end| format!("-----{end} PRIVATE KEY-----"))
    }

    fn known(value: &str) -> Secrets {
        Secrets::new(&[value.to_owned()])
    }

    fn lines(text: &str) -> Vec<String> {
        text.lines().map(str::to_owned).collect()
    }

    /// The numbers of the lines of `text` that are left out.
    fn left_out(secrets: &Secrets, text: &str) -> Vec<usize> {
        let hour = std::time::Duration::from_secs(3_600);
        let found = secrets
            .found_in(&lines(text), Instant::now() + hour)
            .unwrap();
        (0..found.len()).filter(|no| found[*no]).collect()
    }

    fn percents(text: &str, is_kept: impl Fn(u8) -> bool) -> String {
        let one = |b: u8| {
            if is_kept(b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        };
        text.bytes().map(one).collect()
    }

    #[test]
    fn a_known_password_is_found_however_it_is_written() {
        let secrets = known(PASSWORD);
        let json = serde_json::to_string(PASSWORD).unwrap();
        let spellings = [
            PASSWORD.to_owned(),
            json.clone(),
            serde_json::to_string(&json).unwrap(),
            format!("{PASSWORD:?}"),
            format!("{:?}", format!("{PASSWORD:?}")),
            percents(PASSWORD, |b| b.is_ascii_alphanumeric()),
            percents(PASSWORD, |_| false),
            percents(PASSWORD, |_| false).to_lowercase(),
            percents(&percents(PASSWORD, |_| false), |b| b != b'%'),
            PASSWORD
                .chars()
                .map(|c| format!("\\u{:04x}", u32::from(c)))
                .collect::<Vec<_>>()
                .concat(),
            PASSWORD
                .chars()
                .map(|c| format!("\\u{{{:x}}}", u32::from(c)))
                .collect::<Vec<_>>()
                .concat(),
            PASSWORD
                .bytes()
                .map(|b| format!("\\x{b:02x}"))
                .collect::<Vec<_>>()
                .concat(),
            PASSWORD.replace('"', "'\\\"'"),
            PASSWORD.replace(' ', "+"),
            format!("{:?}", PASSWORD.as_bytes()),
            PASSWORD[..10].to_owned(),
            PASSWORD[10..].to_owned(),
        ];
        for spelling in spellings {
            let text = format!("it starts\nno login with {spelling} here\nit ends");
            assert_eq!(left_out(&secrets, &text), [1], "{spelling}");
        }
    }

    #[test]
    fn a_password_with_the_dashes_of_a_key_is_no_end_of_one() {
        for password in ["-----hunter-----", "-----BEGIN hunter", "-----END hunter"] {
            let text = format!("a\nno login with {password}\nb");
            assert_eq!(left_out(&known(password), &text), [1]);
        }
    }

    /// The core has only its hash.
    #[test]
    fn a_token_that_a_person_made_goes_whatever_its_form() {
        for token in [
            "0a1b2c3d4e5f60718293a4b5c6d7e8f901234567",
            "550e8400-e29b-41d4-a716-446655440000",
            "550E8400-E29B-41D4-A716-446655440000",
            // Nothing in its form tells that it is one.
            "1111111111111111111111111111111111111111",
            "11111111-1111-1111-1111-111111111111",
            "correct-horse",
        ] {
            let secrets = Secrets {
                operators: [token_hash(token)].into(),
                ..Secrets::default()
            };
            let escaped = percents(token, |_| false);
            let text = format!("a\nx {token}, y\n\"{token}\"\n{escaped}\n b");
            assert_eq!(left_out(&secrets, &text), [1, 2, 3], "{token}");
            let others = format!(
                "x {}\nx {}\nx correct horse",
                "2".repeat(40),
                "550e8400-e29b-41d4-a716-446655440001"
            );
            assert_eq!(left_out(&secrets, &others), [0_usize; 0]);
        }
    }

    /// A person can choose any characters, and then no word of letters and digits is it.
    #[test]
    fn a_token_with_other_characters_goes_when_it_stands_alone() {
        for token in ["correct_horse", "a.b!c$d", "(x@y#z)", "caf\u{e9}"] {
            let secrets = Secrets {
                operators: [token_hash(token)].into(),
                ..Secrets::default()
            };
            let text = format!("a\nx {token} y\n\"{token}\"\n{:?}\n'{token}'\n b", [token]);
            assert_eq!(left_out(&secrets, &text), [1, 2, 3, 4], "{token}");
            let others = format!("a\nx {token}2 y\nx 2{token} y");
            assert_eq!(left_out(&secrets, &others), [0_usize; 0], "{token}");
        }
    }

    #[test]
    fn a_commit_with_a_colour_stays() {
        let commit = "0a1b2c3d4e5f60718293a4b5c6d7e8f901234567";
        let text =
            format!("x \x1b[32m{commit}\x1b[0m\nx \x1b[1;33m{commit}\x1b[0m \\\"y\\\" z%20z");
        assert_eq!(left_out(&Secrets::default(), &text), [0_usize; 0]);
    }

    /// 16 letters and digits with 4 changes.
    #[test]
    fn a_long_word_with_few_changes_stays() {
        let none = Secrets::default();
        assert_eq!(left_out(&none, "x a1b2cdefghijklmn y"), [0]);
        for text in [
            "x a1b2cdefghijklm y",
            "x abc1defghijklmnopqrstuvwxyz2x y",
            "x ab_12_cd_34_ef_56_gh_78_ij y",
        ] {
            assert_eq!(left_out(&none, text), [0_usize; 0], "{text}");
        }
    }

    #[test]
    fn a_search_ends_at_its_time_without_a_result() {
        let secrets = known("p@s/1");
        let slow = lines(&"p@s/1 %5cu{25}41\n".repeat(20_000));
        for within in [0, 10] {
            let until = Instant::now() + std::time::Duration::from_millis(within);
            assert_eq!(secrets.found_in(&slow, until), None);
        }
    }

    /// The text that a terminal shows, and the one that it takes for a code.
    #[test]
    fn a_code_hides_no_secret() {
        for text in [
            "pass\x1b[0mword=x",
            "pass\x1b(Bword=x",
            "pass\x1b]0;title\x07word=x",
            "\x1b[password=x",
            "\x1b]password=x",
            "\x1b]8;;https://us:pw@host\x1b\\link",
            "pass\\u{1b}[0mword=x",
            "pass\\x1b[0mword=x",
            "pass\\u{9b}0mword=x",
            "pass\\u0000word=x",
            "\x1b[pass\0word=x",
        ] {
            let text = format!("a\n{text}\n b");
            assert_eq!(left_out(&Secrets::default(), &text), [1], "{text:?}");
        }
        // A tab is seen, so the two sides of it are two words.
        let words = "a1b2c3d4e\tf5g6h7i8j";
        assert_eq!(left_out(&Secrets::default(), words), [0_usize; 0]);
    }

    /// `gh` can have a token from before 2021, and the core does not know which one.
    #[test]
    fn the_name_of_a_commit_goes_when_a_token_can_have_its_form() {
        let mut secrets = Secrets::default();
        let commit = "0a1b2c3d4e5f60718293a4b5c6d7e8f901234567";
        let text = format!("x {commit}\nx {commit}0\nx 0A{commit}\nx {commit}, token: {commit}");
        assert_eq!(left_out(&secrets, &text), [1, 2, 3]);
        secrets.has_unknown_token = true;
        let text = format!("x\nx {commit} y\nx 550e8400-e29b-41d4-a716-446655440000");
        assert_eq!(left_out(&secrets, &text), [1]);
        let token = known(commit);
        assert_eq!(left_out(&token, &format!("a\nx {commit} y\nb")), [1]);
        // Only the digits of a UUID in its groups are one.
        let others = "550e8400e-29b-41d4-a716-446655440000\n550g8400-e29b-41d4-a716-4g6655440000";
        assert_eq!(left_out(&Secrets::default(), others), [0, 1]);
    }

    #[test]
    fn a_password_from_a_url_is_found_in_both_of_its_forms() {
        for (written, meant) in [("a%2Fb", "a/b"), ("%2B%2F%3D%2B%2F%3D%2B%2F", "+/=+/=+/")] {
            let text = format!("no\nx {written} y\nx {meant} y\nno");
            assert_eq!(left_out(&known(written), &text), [1, 2]);
        }
    }

    #[test]
    fn the_debug_form_shows_no_secret() {
        let shown = format!("{:?}", known("p@s/1"));
        assert_eq!(shown, "Secrets(not shown)");
    }

    #[test]
    fn a_short_password_is_found_whole_and_in_its_url_form() {
        let secrets = known("p@s/1");
        for text in ["x p@s/1.", "x p%40s%2f1.", "x \"p@s\\/1\"."] {
            assert_eq!(left_out(&secrets, text), [0], "{text}");
        }
        assert_eq!(left_out(&secrets, "p@s 1"), [0_usize; 0]);
        // An empty line of a file is nowhere.
        assert_eq!(left_out(&known("\n p@s/1 \n\n"), "x\np@s/1\ny"), [1]);
        // Of a name with nothing after it, nothing is known.
        assert_eq!(left_out(&secrets, "x\nno password"), [0_usize; 0]);
    }

    #[test]
    fn a_secret_over_the_ends_of_lines_takes_each_of_them() {
        let secrets = known("correct horse battery");
        let text = "a\nno corr\nect ho\nrse battery x\nb";
        assert_eq!(left_out(&secrets, text), [1, 2, 3]);
        let of_journal = "Dec 26 14:00:01 pc core[7]: no cor\nDec 26 14:00:01 pc core[7]: rect h\n\
                          Dec 26 14:00:01 pc core[7]: next";
        assert_eq!(left_out(&secrets, of_journal), [0, 1]);
        assert_eq!(left_out(&known("hunter2"), "x hun\nter2 y\nz"), [0, 1]);
        // Of a token that nobody knows by its value.
        let token = format!("a gh\no_{}\n{} b\nc", "ab".repeat(5), "cd".repeat(5));
        assert_eq!(left_out(&Secrets::default(), &token), [0, 1, 2]);
        let after_words = "the start of it\na gho_abcdefgh b\nc\nd";
        assert_eq!(left_out(&Secrets::default(), after_words), [1]);
        let own = "a gho_abcdefgh\nfactory-core: it goes on";
        assert_eq!(left_out(&Secrets::default(), own), [0]);
    }

    /// The part on the next line is not a secret when it stands alone.
    #[test]
    fn each_form_over_the_end_of_a_line_takes_both_lines() {
        let none = Secrets::default();
        for text in [
            "a\nx password:\nhunter y\nb",
            "a\nx password:     \nh y\nb",
            "a\nx Bearer \nabcdefghi y\nb",
            "a\nx https://us:pw\n@host y\nb",
            "a\nx a1b2c3d4e5f6g7h\n8 y\nb",
        ] {
            assert_eq!(left_out(&none, text), [1, 2], "{text}");
        }
        let numbers = "a, b\n[1,\n2,\n3,\n4,\n5,\n6]\nb";
        assert_eq!(left_out(&none, numbers), [1, 2, 3, 4, 5]);
        let key = "abc\n-----END \nPRIVATE KEY-----\nb";
        assert_eq!(left_out(&none, key), [0, 1, 2]);
        let bare = "a\nab cd ef g\nh x\nb";
        assert_eq!(left_out(&known("ab-cd-ef-gh"), bare), [1, 2]);
    }

    /// Nothing but the value of a short one finds it, so each escape is undone.
    #[test]
    fn each_escape_in_a_short_password_is_undone() {
        for text in [
            "p\\x40s/1",
            "p\\u0040s/1",
            "p\\u{40}s/1",
            "p@\\ns/1",
            "p%40s\\/1",
            "\\xg p@s\\/1",
        ] {
            assert_eq!(
                left_out(&known("p@s/1"), &format!("a\n{text}\nb")),
                [1],
                "{text}"
            );
        }
    }

    #[test]
    fn each_line_of_a_key_in_a_file_is_known() {
        let [begin, end] = ends_of_a_key();
        let key = format!("{begin}\nabcdefghijkl\nmnop\n{end}\n");
        let mut secrets = Secrets::default();
        secrets.add_key(&key);
        let text = "x cdefghij y\nthe PRIVATE part\nan mnop b\nabcdefg";
        assert_eq!(left_out(&secrets, text), [0, 2]);
    }

    #[test]
    fn a_secret_that_nobody_knows_is_found_by_its_form() {
        let word = "abcdefghij";
        let texts = [
            format!("x ghp_{word}"),
            format!("x gho_{word}"),
            format!("x ghu_{word}"),
            format!("x ghs_{word}"),
            format!("x ghr_{word}"),
            format!("x github_pat_{word}"),
            format!("x sk-ant-oat01-{word}"),
            format!("x fco_{word}"),
            format!("(fch_{word})"),
            format!("x eyJ{word}.{word}"),
            "x postgres://factory:hunter@db/f".into(),
            "x https://token@example.com/a.git".into(),
            "x y ://factory:hunter@db".into(),
            "x https://example.com/a?mail=b@c".into(),
            "x postgres://factory:hunt".into(),
            "x host=db user=f password=hunter".into(),
            "PGPASSWORD=hunter".into(),
            "x \"passwd\": \"hunter\"".into(),
            "x {\\\"token\\\" : \\\"hunter\\\"}".into(),
            "x Secret: hunter".into(),
            "alter role f PASSWORD 'hunter'".into(),
            "x --password hunter".into(),
            "x authorization: hunter".into(),
            "x Bearer hunterhunter".into(),
            "x basic aHVudGVyOmh1bnRlcg==".into(),
            "x [104, 117, 110, 116, 101, 114]".into(),
            "x secret_key=hunter".into(),
            "x passwords: hunter".into(),
            "x pass=hunter".into(),
            "x Secret(\"hunter\")".into(),
            "x client_secret_v2 = hunter".into(),
            format!("x {}", "aB3".repeat(6)),
            format!("x SCRAM-SHA-256$4096:{}", "Q1w".repeat(8)),
        ];
        for text in texts {
            let text = format!("before\n{text}\n. after");
            let found = left_out(&Secrets::default(), &text);
            assert_eq!(found.first(), Some(&1), "{text}");
        }
    }

    #[test]
    fn a_name_at_the_end_of_a_line_takes_the_value_on_the_next() {
        for text in [
            "x password:\n  hunter\n y",
            "x password: Some(\n  \"hunter\",\n y",
        ] {
            assert_eq!(left_out(&Secrets::default(), text), [0, 1], "{text}");
        }
    }

    #[test]
    fn a_private_key_goes_whole_also_when_an_end_of_it_is_cut_off() {
        let none = Secrets::default();
        let [begin, end] = ends_of_a_key();
        let whole = format!("a\n{begin}\nabc\ndef\n{end}\nb");
        assert_eq!(left_out(&none, &whole), [1, 2, 3, 4]);
        assert_eq!(left_out(&none, &format!("abc\n{end}\nb")), [0, 1]);
        assert_eq!(left_out(&none, &format!("a\n{begin}\nabc\ndef")), [1, 2, 3]);
        let two = format!("a\n{begin}\nabc\n{end}\nb\n{begin}\nabc\n{end}\nc");
        assert_eq!(left_out(&none, &two), [1, 2, 3, 5, 6, 7]);
        let encrypted = "a\n-----END ENCRYPTED PRIVATE KEY-----\nb";
        assert_eq!(left_out(&none, encrypted), [0, 1]);
        let in_json = format!("a\n{{\"x\":\"{begin}\\nabc\\n{end}\\n\"}}\nb");
        assert_eq!(left_out(&none, &in_json), [1]);
    }

    /// What a core that cannot start says, which is what the tail is for.
    #[test]
    fn the_lines_of_a_core_that_cannot_start_stay() {
        let text = "\
factory-core 0.1.0 listening on 127.0.0.1:7443
factory-core: the boot waits for Postgres, and tries again in 30 s: postgres: error connecting to server: Connection refused (os error 111)
factory-core: the boot begins again in 1 s: no answer from Postgres to the migration can come any more: Postgres has ended its session
factory-core: the boot begins again in 30 s: no answer from Postgres to the read of the state can come any more: Postgres has answered no new connection for 120 s
factory-core: postgres: db error: FATAL: password authentication failed for user \"factory\"
factory-core: the event store failed, stopping: stored event 4711 does not decode: unknown variant `core.crash_looped`
factory-core: the writer stopped, stopping: task 12 panicked with message \"index out of bounds: the len is 3 but the index is 7\"
thread 'tokio-runtime-worker' panicked at crates/fc-core/src/writer.rs:149:5:
factory-core: polling acme/widgets: GET /repos/acme/widgets/pulls/186: 502 Bad Gateway
factory-core: calling https://127.0.0.1:7443, no answer
factory-core: effect Arm { pr: PrRef { repo: RepoName(\"acme/widgets\"), number: 186 }, head_sha: \"0a1b2c3d4e5f60718293a4b5c6d7e8f901234567\" } failed: https://api.github.com/graphql: 401
factory-core: no run of 550e8400-e29b-41d4-a716-446655440000 is here, and T-7 waits
thread 'main' panicked at /rustc/0a1b2c3d4e5f60718293a4b5c6d7e8f901234567/library/core/src/option.rs:7:5:
the head is 0a1b2c3d4e5f60718293a4b5c6d7e8f901234567
factory-core: reading /etc/core.toml: No such file or directory (os error 2)
factory-core: parsing /etc/core.toml: line 6: unknown field, expected one of `credentials`, `token_file`, `operator_tokens`
factory-core: parsing /etc/core.toml: line 7: missing field `credentials`
factory-core: reading the file that `token_file` names: No such file or directory (os error 2)
factory-core: reading the file that `key_file` names: Permission denied (os error 13)
factory-core: `gh auth token` cannot be run: No such file or directory (os error 2)
factory-core: `gh auth token` cannot be run: no answer in 60 s
factory-core: `gh auth token` prints nothing. Log in with `gh auth login`, or set token_file in core.toml
factory-core: github backend http needs a [credentials] section
factory-core: the remote of `acme/widgets` in [remotes] has a login, a query or a fragment in its URL. A secret can stand there, and the URL goes into logs and events. Leave it out: the credential helper of the daemon gives git the token of the attempt. A server that does not take that token needs ssh with a key
factory-core: the hash of an operator token of `user` is not sha256:<hex>, as `factory-core token-hash` prints it
factory-core: the user and the driver have the same operator token, so the core cannot tell them apart. Make a new token for the user, and do not give it to the driver. Put its hash from `factory-core token-hash` in the entry of the user in operator_tokens. The driver keeps the old token
factory-core: the database URL does not parse (not shown, it can hold the password)
factory-core: /etc/core/tls/key.pem: Permission denied (os error 13)
factory-core: not supported: the GitHub App credential mode is not built yet; run with credentials mode dev
factory-core: Address already in use (os error 98)
factory-core: no pass for 28800 s, so the machine slept or the clock moved, stopping
factory-core.service: Main process exited, code=exited, status=70/n/a
dumped the events up to 123 into /dumps/factory-000000000123-20261226T031500Z.dump, 1, 2, 3 bytes
[3 x left out: a line that can hold a secret]
[the start is cut off]";
        assert_eq!(
            left_out(&known("correct horse battery"), text),
            [0_usize; 0]
        );
    }
}
