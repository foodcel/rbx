//! Plays one job in the game that is on: sends its pieces, follows its words in the log, takes the pictures, builds the answer.
//! `main.rs` calls `go_on` for `rbx do` and for `rbx wait`: both go on from `now.json` and the log alone, so either may be cut off.
//!
//! The one idea: an answer is never a guess. Every word of the guest carries the TOKEN of this start and the number of this call; a job
//! is OK only when its `end` was read and each of its parts has said how it ended.

use crate::answer::{Answer, Ended, No, Verdict, bad};
use crate::app::{self, Home, Now, Seen, State, state};
use crate::cloud::{self, Cloud};
use crate::job::{self, Kind, Part, Target};
use crate::log::{self, Log, Row, now as clock};
use crate::{login, luau, wall, win};
use base64::Engine;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::thread::sleep;
use std::time::{Duration, Instant};

/// A model pays for pixels, and at this width text of 12 points can still be read. A picture with a file name of its own keeps its size.
const WIDE: f64 = 1280.0;
/// Milliseconds without a word, on top of what the part may take: the guest gives the player's side 10 s more, and 5 s to stand there.
const SILENT: u64 = 45_000;

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// The condition a part waits for.
fn until(part: &Part) -> Option<&str> {
    match &part.kind {
        Kind::Server { until } | Kind::Client { until } => until.as_deref(),
        _ => None,
    }
}

/// The job as the guest reads it (docs/DESIGN.md), packed. An error is the agent's spelling, with his line.
pub fn packed(parts: &[Part]) -> Result<String, String> {
    let (mut all, mut wrong) = (vec![], vec![]);
    for (n, p) in (1..).zip(parts) {
        match wire(n, p) {
            Ok(v) => all.push(v),
            Err(e) => wrong.push(e),
        }
    }
    if !wrong.is_empty() {
        return Err(wrong.join("\n"));
    }
    let text = json!({ "parts": all }).to_string();
    // `bulk` writes the size into the head: Roblox's side needs it to unpack
    let small = zstd::bulk::compress(text.as_bytes(), 19).map_err(|e| e.to_string())?;
    Ok(b64(&small))
}

fn wire(n: usize, p: &Part) -> Result<Value, String> {
    // Only these wait for the character, and what the player sees comes with it (a menu game says that it spawns nobody by itself)
    let needs = ["Character", "Humanoid", "PlayerGui", "Backpack", "CurrentCamera", "onscreen"];
    let asks = |w: &&str| p.code.contains(*w) || until(p).is_some_and(|u| u.contains(*w));
    let hand = matches!(
        p.kind,
        Kind::Shot { .. }
            | Kind::Click { .. }
            | Kind::Type { .. }
            | Kind::Key { .. }
            | Kind::Mouse { .. }
            | Kind::Press { .. }
    );
    let max = p.max.as_secs_f64();
    let act = |act: Value| json!({ "kind": "act", "act": act });
    let client = |line, code: &str, until| -> Result<Value, String> {
        let [code, ready] = luau::part(line, code, until)?;
        let mut v = json!({ "kind": "client", "code": b64(&code) });
        if until.is_some() {
            v["until"] = b64(&ready).into();
        }
        Ok(v)
    };
    let mut v = match &p.kind {
        Kind::Server { until } => {
            luau::part(p.line, &p.code, until.as_deref())?;
            let mut v = json!({ "kind": "server", "code": p.code });
            if let Some(until) = until {
                v["until"] = until.as_str().into();
            }
            v
        }
        Kind::Client { until } => client(p.line, &p.code, until.as_deref())?,
        Kind::Key { key, hold } => act(json!(["key", key, hold.as_secs_f64()])),
        Kind::Type { text } => act(json!(["type", text])),
        Kind::Mouse { x, y } => act(json!(["mouse", x, y])),
        Kind::Press { button, hold } => act(json!(["press", button, hold.as_secs_f64()])),
        Kind::Click { target, hover } => {
            let (how, what) = match target {
                Target::Words(w) => ("words", w),
                Target::Path(p) => ("path", p),
            };
            act(json!(["click", how, what, hover, max]))
        }
        Kind::Tree { of: None } => act(json!(["tree"])),
        Kind::Tree { of: Some(of) } => act(json!(["tree", of])),
        // The player's frames are measured on his side; the guest's own `wait` runs on the server
        Kind::Wait { time } if p.measure => {
            client(p.line, &format!("task.wait({})", time.as_secs_f64()), None)?
        }
        Kind::Wait { time } => json!({ "kind": "wait", "seconds": time.as_secs_f64() }),
        // Out here, and nothing in the game waits for it: `Story::hear`, `serve`, `go_on`
        Kind::NoErrors | Kind::Log { .. } | Kind::Stop => json!({ "kind": "wait", "seconds": 0 }),
        Kind::Shot { of, .. } => json!({ "kind": "shot", "of": of }),
        // The window is out here: `serve` gives it the size once the part has begun, and the guest sees that by itself
        Kind::Size { wide, high } => act(json!(["size", wide, high, max])),
    };
    v["n"] = n.into();
    v["max"] = max.into();
    v["try"] = p.go_on.into();
    v["measure"] = p.measure.into();
    v["stand"] = (hand || needs.iter().any(asks)).into();
    v["line"] = p.line.into();
    Ok(v)
}

// ---- what the game says

#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub call: u32,
    pub n: usize,
    pub word: String,
    pub text: String,
}

/// Puts the guest's words together. Only rows with our TOKEN are words of ours.
#[derive(Default)]
pub struct Words {
    token: String,
    open: BTreeMap<(u32, usize, String), Vec<Option<String>>>,
}

impl Words {
    pub fn new(token: &str) -> Words {
        Words { token: token.into(), open: BTreeMap::new() }
    }

    /// `None`: the game said this. `Some(None)`: a word of ours that is not whole yet, or broken.
    pub fn hear(&mut self, text: &str) -> Option<Option<Word>> {
        let rest = text.strip_prefix(&self.token)?.strip_prefix('|')?;
        let mut cut = rest.splitn(6, '|');
        let mut field = || cut.next().unwrap_or_default();
        let (call, n, word, k, of, text) = (field(), field(), field(), field(), field(), field());
        let (Ok(call), Ok(n), Ok(k), Ok(of)) =
            (call.parse(), n.parse(), k.parse::<usize>(), of.parse::<usize>())
        else {
            return Some(None);
        };
        if !(1..=1000).contains(&of) || !(1..=of).contains(&k) {
            return Some(None);
        }
        let key = (call, n, word.to_string());
        let mine = self.open.entry(key.clone()).or_default();
        // A new word of the same name, while one before it never came to its end
        if mine.len() != of || mine[k - 1].is_some() {
            *mine = vec![None; of];
        }
        mine[k - 1] = Some(text.into());
        if mine.iter().any(Option::is_none) {
            return Some(None);
        }
        let whole: String = self.open.remove(&key)?.into_iter().flatten().collect();
        Some(Some(Word { call, n, word: key.2, text: unescaped(&whole) }))
    }
}

/// `%0A` is a line break.
fn unescaped(text: &str) -> String {
    let mut parts = text.split('%');
    let mut out = Vec::from(parts.next().unwrap_or_default());
    for part in parts {
        let sign = part.get(..2).and_then(|hex| u8::from_str_radix(hex, 16).ok());
        out.push(sign.unwrap_or(b'%'));
        out.extend(part.bytes().skip(if sign.is_some() { 2 } else { 0 }));
    }
    String::from_utf8_lossy(&out).into_owned()
}

struct Over {
    good: bool,
    text: String,
    at: u64,
}

/// What the game has said of one job. The same log gives the same story again.
#[derive(Default)]
struct Story<'a> {
    parts: &'a [Part],
    call: u32,
    words: Words,
    got: bool,
    /// By the part's place in `parts`.
    begun: Vec<Option<u64>>,
    over: Vec<Option<Over>>,
    looks: BTreeMap<usize, String>,
    /// `--@ noerrors` came to nothing: by the part's place, the error that the game had logged by then.
    dirty: BTreeMap<usize, String>,
    /// `good` or `bad`
    end: Option<bool>,
    /// When the guest said its last word.
    last: u64,
    /// The job did not reach the guest whole.
    broken: Option<String>,
    errors: Vec<String>,
    warnings: Vec<String>,
    /// The next line may belong to the last error.
    open_error: bool,
    /// The place it runs in, if a teleport has led there from the one that the call names.
    elsewhere: Option<u64>,
}

impl<'a> Story<'a> {
    fn new(parts: &'a [Part], token: &str, call: u32) -> Story<'a> {
        let (begun, over) = parts.iter().map(|_| (None, None)).unzip();
        Story { parts, call, words: Words::new(token), begun, over, ..Story::default() }
    }

    fn hear(&mut self, row: &Row) {
        let open = std::mem::take(&mut self.open_error);
        match row.kind {
            log::Kind::More if open => {
                let frame = !row.text.starts_with("Stack ");
                if let Some(e) = self.errors.last_mut().filter(|e| frame && e.lines().count() < 6) {
                    *e += &format!("\n{}", row.text);
                }
                self.open_error = true;
            }
            log::Kind::More => {}
            _ => match self.words.hear(&row.text) {
                Some(None) => {}
                Some(Some(word)) => self.word(word, row.at),
                None if row.theirs => {}
                None if row.kind == log::Kind::Error => {
                    self.open_error = note(&mut self.errors, own_lines(&row.text).0);
                }
                None if row.kind == log::Kind::Warning => {
                    note(&mut self.warnings, row.text.clone());
                }
                None => {}
            },
        }
    }

    fn word(&mut self, w: Word, at: u64) {
        if w.word == "server" {
            if let Some(e) = w.text.strip_prefix("error: ").filter(|t| !log::theirs(t)) {
                let e: Vec<&str> = e
                    .lines()
                    .filter(|l| !matches!(l.trim(), "Stack Begin" | "Stack End"))
                    .collect();
                note(&mut self.errors, format!("(server) {}", own_lines(&e.join("\n")).0));
            } else if let Some(t) = w.text.strip_prefix("warning: ").filter(|t| !log::theirs(t)) {
                note(&mut self.warnings, format!("(server) {t}"));
            }
            return;
        }
        if w.call != self.call {
            return; // of an old job
        }
        self.last = at;
        let i = w.n.wrapping_sub(1); // 0: it belongs to no part
        match &*w.word {
            "got" => self.got = true,
            "end" => self.end = Some(w.text == "good"),
            "bad" if w.n == 0 => self.broken = Some(w.text.replace('\0', "")),
            "begins" if i < self.parts.len() => {
                self.begun[i] = Some(at);
                // All that the game has said before this part began stands in the log before this word
                if let (Kind::NoErrors, Some(e)) = (&self.parts[i].kind, self.errors.first()) {
                    self.dirty.insert(i, format!("the game has logged an error: {e}"));
                }
            }
            "look" if i < self.parts.len() => _ = self.looks.insert(w.n, w.text),
            "good" | "bad" if i < self.parts.len() => {
                self.over[i] = Some(Over { good: w.word == "good", text: w.text, at });
            }
            _ => {}
        }
    }

    /// The part that runs now.
    fn runs(&self) -> Option<usize> {
        (0..self.parts.len()).find(|i| self.begun[*i].is_some() && self.over[*i].is_none())
    }

    /// Why this part is no success: what the guest says, or what went wrong out here.
    fn error(&self, i: usize, seen: &BTreeMap<usize, Seen>) -> Option<String> {
        let over = self.over[i].as_ref();
        let own = over.filter(|o| !o.good).map(|o| explained(&o.text).1);
        // The guest knows ours only cut short
        let ours = seen.get(&(i + 1)).and_then(|s| s.error.as_ref()).or(self.dirty.get(&i));
        ours.cloned().or(own)
    }

    /// The whole answer. Only `end` says that a job is over, and only when all parts have said the same it is OK.
    fn answer(&self, now: &Now) -> Answer {
        let mut a = Answer::short(Verdict::Ok, "");
        a.errors = self.errors.clone();
        a.warnings = self.warnings.clone();
        a.ms = clock().saturating_sub(now.began);
        let mut why = None;
        for (i, p) in self.parts.iter().enumerate() {
            let (n, seen) = (i + 1, now.seen.get(&(i + 1)));
            let error = self.error(i, &now.seen);
            if self.over[i].is_none() && error.is_none() {
                continue;
            }
            let mut value = match &self.over[i] {
                Some(o) if o.good && matches!(p.kind, Kind::Shot { .. }) => {
                    // Behind the first line stand its frame times
                    let look = self.looks.get(&n).and_then(|l| l.split_once('\n'));
                    look.map_or(String::new(), |l| l.1.into())
                }
                Some(o) if o.good => own_lines(&o.text).0,
                Some(o) => explained(&o.text).0,
                None => String::new(),
            };
            if let Some(said) = seen.map(|s| &s.say).filter(|s| !s.is_empty() && error.is_none()) {
                value = [said.clone(), value].join("\n").trim_end().into();
            }
            let picture = seen.and_then(|s| s.file.clone());
            a.pictures.extend(picture.clone());
            if let Some(e) = error.as_ref().filter(|_| !p.go_on && why.is_none()) {
                why = Some(format!("part {n}, {e}"));
            }
            let ms = match (&self.over[i], self.begun[i]) {
                (Some(o), Some(from)) => o.at.saturating_sub(from),
                _ => 0,
            };
            a.parts.push(Ended {
                n,
                line: p.line,
                what: p.what.clone(),
                ms,
                value: Some(value).filter(|v| !v.is_empty()),
                error,
                picture,
            });
        }
        let open = self.over.iter().position(Option::is_none);
        (a.verdict, a.why) = match (why, &self.broken, self.end, open) {
            (_, Some(e), ..) => (Verdict::Broken, e.clone()),
            (Some(e), ..) => (Verdict::Fail, e),
            (None, _, Some(true), None) => (Verdict::Ok, String::new()),
            (None, _, Some(true), Some(i)) => {
                let why = format!(
                    "the game says the job is over, and has said nothing of part {}",
                    i + 1
                );
                (Verdict::Broken, why)
            }
            (None, _, Some(false), _) => {
                (Verdict::Fail, "the job was ended before its last part".into())
            }
            (None, _, None, _) => (Verdict::Wait, self.stands()),
        };
        a
    }

    /// Where the job is, for WAIT.
    fn stands(&self) -> String {
        match self.runs() {
            Some(i) => {
                let since = clock().saturating_sub(self.begun[i].unwrap_or(0)) / 1000;
                format!(
                    "part {} of {} runs since {since} s. Make the same call again: it goes on",
                    i + 1,
                    self.parts.len()
                )
            }
            None => "the job is on its way. Make the same call again: it goes on".into(),
        }
    }
}

/// Adds it once: is it new?
fn note(all: &mut Vec<String>, text: String) -> bool {
    let new = !all.iter().any(|e| e.lines().next() == text.lines().next());
    if new && all.len() < 50 {
        all.push(text);
        return true;
    }
    false
}

/// The names our code has in the game's words. What stands there is not the agent's.
const OURS: [&str; 2] = ["ServerScriptService.live", "ReplicatedFirst.live"];

/// `[string "job"]:12:` and `job:12:` are the agent's own lines: `line 12:`. Gives the first such line, too.
fn own_lines(text: &str) -> (String, Option<usize>) {
    let (mut out, mut rest, mut first) = (String::new(), text, None);
    while let Some(at) = rest.find("job") {
        let (head, tail) = (&rest[..at], &rest[at + 3..]);
        let named = [("[string \"", "\"]"), ("[string \\\"", "\\\"]")]
            .iter()
            .find_map(|(a, b)| Some((head.strip_suffix(a)?, tail.strip_prefix(b)?)));
        let bare = !head.ends_with(|c: char| c.is_alphanumeric() || "_.".contains(c));
        let (before, after) = named.unwrap_or((head, tail));
        let number = after.strip_prefix(':').map_or("", |t| {
            &t[..t.len() - t.trim_start_matches(|c: char| c.is_ascii_digit()).len()]
        });
        let next = after.get(1 + number.len()..).unwrap_or_default();
        match number.parse() {
            Ok(line) if named.is_some() || bare && next.starts_with(':') => {
                out += before;
                out += &format!("line {line}");
                first = first.or(Some(line));
                rest = next;
            }
            _ => {
                out += &rest[..at + 3];
                rest = tail;
            }
        }
    }
    (out + rest, first)
}

/// `prints NUL error NUL traceback` to prints and one sentence: what, and where it came from.
fn explained(text: &str) -> (String, String) {
    let mut cut = text.splitn(3, '\0');
    let first = cut.next().unwrap_or_default();
    let (prints, error) = cut.next().map_or(("", first), |e| (first, e));
    let (error, line) = own_lines(error);
    // The agent's own lines and the game's modules, our own frames left out
    let frames = cut.next().unwrap_or_default().lines().map(|l| own_lines(l).0.trim().to_string());
    let mut frames: Vec<String> =
        frames.filter(|l| !l.is_empty() && !OURS.iter().any(|o| l.contains(o))).collect();
    frames.dedup();
    let told = |l: usize| matches!(&frames[..], [one] if *one == format!("line {l}"));
    let error = if frames.is_empty() || line.is_some_and(told) {
        error
    } else {
        format!("{error} (from {})", frames.join(" < "))
    };
    (own_lines(prints).0, error)
}

// ---- the game itself

/// Why a call ends before its job does.
pub enum Stop {
    /// The game goes on.
    Say(No),
    /// Nothing can be played in this game any more: it is closed.
    Dead(No),
}

impl<T: Into<No>> From<T> for Stop {
    fn from(why: T) -> Stop {
        Stop::Say(why.into())
    }
}

fn dead(why: impl Into<No>) -> Stop {
    Stop::Dead(why.into())
}

/// Goes on with the job of `now.json` until it is over, or `end`. Who calls holds `do.lock`.
pub fn go_on(home: &Home, cloud: &Cloud, now: &mut Now, end: Instant) -> Answer {
    let parts = match job::read(&now.text) {
        Ok(parts) => parts,
        Err(e) => return Answer::short(Verdict::Broken, format!("the job kept in now.json: {e}")),
    };
    let mut story = Story::new(&parts, &now.token, now.call);
    let stop = play(home, cloud, now, &mut story, end);
    let mut answer = story.answer(now);
    let dead = matches!(stop, Err(Stop::Dead(_)));
    if let Err(Stop::Say(no) | Stop::Dead(no)) = stop {
        No(answer.verdict, answer.why) = no;
    }
    if let Some(place) = story.elsewhere {
        let gap = if answer.why.is_empty() { "" } else { "; " };
        answer.why += &format!("{gap}it ran in place {place}, where a teleport has led");
    }
    now.last = clock();
    now.done = answer.verdict != Verdict::Wait;
    // The answer first: a call that is killed between the two finds the job open, and reads it from the log again. A WAIT, too: what it has
    // to cut short names this file
    let kept = home.save("answer.json", &answer);
    if let Err(why) = kept.and_then(|()| home.save("now.json", now)) {
        (answer.verdict, answer.why) = (Verdict::Broken, why);
    }
    let ends = now.done && parts.last().is_some_and(|p| p.kind == Kind::Stop);
    if (dead || ends)
        && let Err(No(verdict, e)) = app::close(home)
    {
        // Busy: it is closed, and only takes its time to go. That says nothing against the job
        if answer.verdict == Verdict::Ok && verdict != Verdict::Busy {
            (answer.verdict, answer.why) = (Verdict::Broken, e);
        } else {
            let gap = if answer.why.is_empty() { "" } else { "; " };
            answer.why += &format!("{gap}{e}");
        }
        if now.done {
            let _ = home.save("answer.json", &answer);
        }
    }
    if now.done {
        wall::note(home, now, &answer);
    }
    answer
}

fn play(
    home: &Home,
    cloud: &Cloud,
    now: &mut Now,
    story: &mut Story,
    end: Instant,
) -> Result<(), Stop> {
    if now.sent.is_none() {
        if now.universe == 0 {
            // Only now: the way to the game is long, and goes on meanwhile
            now.universe = cloud.universe(now.place).map_err(|(status, e)| match status {
                200 | 400 | 404 => dead(bad(e)),
                _ => dead(e),
            })?;
        }
        let hello = ready(home, now, end)?;
        // Kept before it is done: a job must never run twice
        now.sent = Some(clock());
        now.server = hello.server;
        home.save("now.json", now)?;
        send_job(cloud, now, story, end)?;
    }
    let mut run =
        Run { home, cloud, now, told: BTreeMap::new(), stopped: false, again: false, end };
    run.listen(story)
}

fn send_job(cloud: &Cloud, now: &mut Now, story: &Story, end: Instant) -> Result<(), Stop> {
    let packed = packed(story.parts).map_err(bad)?;
    now.tries += 1;
    let head = format!("{}|{}|{}", now.server, now.token, now.call);
    let pieces = cloud::pieces(&head, &packed).map_err(bad)?;
    // shortcut: a call that goes on sends all pieces again, keep which ones went out when a job no longer gets through at the limit
    cloud.send(now.universe, &pieces, end)?;
    // At Roblox's limit this takes a while. From before it, the job would count as lost at once, and go out a second time for nothing
    now.sent = Some(clock());
    Ok(())
}

/// Waits until the guest is up in a server. `now.log` is found on the way.
pub fn ready(home: &Home, now: &mut Now, end: Instant) -> Result<log::Hello, Stop> {
    let mut logs: BTreeMap<PathBuf, Log> = BTreeMap::new();
    let mut asked = None::<Instant>;
    loop {
        home.goes(&now.token)?;
        if now.log.is_some() && !home.is_on() {
            return Err(dead("the Roblox app has ended by itself, or was closed"));
        }
        // Not once only: whoever ends the host in Task Manager ends the start with it
        if now.log.is_none() && !home.is_on() && asked.is_none_or(|at| at.elapsed().as_secs() > 5) {
            asked = Some(Instant::now());
            app::hosted(home)?;
        }
        let mut joined = None;
        let paths = now.log.clone().map_or_else(log::newest, |p| vec![p]);
        for path in paths {
            if !logs.contains_key(&path) {
                let Ok(log) = Log::from(&path, now.start) else {
                    if now.log.is_some() {
                        return Err(dead(format!("the game's log is gone: {}", path.display())));
                    }
                    continue;
                };
                logs.insert(path.clone(), log);
            }
            let Some(log) = logs.get_mut(&path) else { continue };
            log.more();
            let Some(game) = &log.game else { continue };
            let hello = game.hello.as_ref().filter(|h| h.token == now.token);
            if now.log.is_none() && hello.is_some() {
                now.log = Some(path.clone());
                (now.start, now.from) = (game.offset, game.offset);
                home.save("now.json", now)?;
            }
            if now.log.is_some() {
                match state(Some(game), now, clock()) {
                    State::Ours => {
                        let hello = hello.cloned().unwrap_or_default();
                        if home.player != Some(hello.user) {
                            return Err(dead("the wrong account is in the game: it is closed"));
                        }
                        login::is_in_game(home);
                        other_build(home, now, hello.place, &hello.version).map_err(dead)?;
                        return Ok(hello);
                    }
                    State::Lost => {
                        if game.left.is_none() {
                            app::not_up(home, game.place);
                        }
                        return Err(dead(gone(game)));
                    }
                    State::Coming => {}
                }
                break;
            }
            let new = game.joined + 5000 > now.opened && game.left.is_none();
            // Another player of ours has said whose it is
            if game.place == now.place && new && game.hello.is_none() {
                joined = Some(game.joined);
            }
        }
        if joined.is_some_and(|at| clock().saturating_sub(at) > 60_000) {
            app::not_up(home, now.place);
            return Err(dead(format!("the game runs, and {}", no_helper(now.place))));
        }
        if Instant::now() > end {
            return Err(No(
                Verdict::Wait,
                "the game starts. Make the same call again: it goes on".into(),
            )
            .into());
        }
        sleep(Duration::from_millis(100));
    }
}

/// Waits until this account is in the game that the owner has sent it to. It has no helper of ours in it: only its log says so, once the game
/// has loaded, with the account's number.
pub fn joined(home: &Home, now: &mut Now, end: Instant) -> Result<(), No> {
    let mut asked = None::<Instant>;
    loop {
        home.goes(&now.token)?;
        if !home.is_on() && asked.is_none_or(|at| at.elapsed().as_secs() > 5) {
            asked = Some(Instant::now());
            app::hosted(home)?;
        }
        for path in log::newest() {
            if let Some(game) = log::played(&path, home.player.unwrap_or(0), now.opened) {
                // From its first row: only there it shows whose a disconnect is, the old game's or this one's
                (now.log, now.start, now.from) = (Some(path), 0, game.offset);
                (now.place, now.first, now.done) = (game.place, game.place, true);
                now.last = clock(); // `opened` stays: his pictures lie under that number (`wall.rs`)
                return home.save("now.json", now).map_err(No::from);
            }
        }
        if Instant::now() > end {
            let why = "Roblox has not let this account into the game: is the link still good, and is the server full?";
            return Err(No(Verdict::Fail, why.into()));
        }
        now.last = clock(); // the host takes an older wish for one that nobody has any more
        home.save("now.json", now)?;
        sleep(Duration::from_millis(500));
    }
}

/// Is it another build than the one that we put up last? A test of the wrong one must never look like a result.
fn other_build(home: &Home, now: &Now, place: u64, runs: &str) -> Result<(), String> {
    let named = now.made_of != 0 && place == now.place;
    let up = match app::builds(home)?.get(&place) {
        // After `not_up` nobody knows what runs there. A call that has named its build still wants that one
        Some(up) if named || up.made_of != 0 => up.clone(),
        None if named => {
            return Err(format!("no build record for {place}. Repeat the call with the build"));
        }
        _ => return Ok(()),
    };
    if up.made_of != 0 && named && up.made_of != now.made_of {
        return Err(format!(
            "another call has put up another build, version {}, after yours. Make the same call again: yours goes up once more",
            up.version
        ));
    }
    let (up, runs) = (up.version, runs.parse().unwrap_or(0)); // 0: older than any
    if runs > up {
        app::not_up(home, place);
        return Err(format!(
            "version {runs} is up, and not {up} that `rbx` put up: make the same call again to play what is up, or, only in a private game, name the build to put it up again"
        ));
    }
    if runs < up {
        app::old_server(home, place)?;
        return Err(format!(
            "an old server still runs version {runs}, and {up} is up. Make the same call again: it waits until that server is gone"
        ));
    }
    Ok(())
}

fn gone(game: &log::Game) -> String {
    match game.left {
        Some(at) => {
            format!("Roblox has left the game at {} UTC and did not come back", log::clock(at))
        }
        None => {
            let place = game.place;
            format!("the game has teleported to place {place}, and {}", no_helper(place))
        }
    }
}

/// Never only "name the build": a public game takes none.
fn no_helper(place: u64) -> String {
    format!(
        "there is no helper in it. In a private game rbx {place} game.rbxl puts it up. A public game gets none, for real players would get it, too: \
         test the same build in a private game. One that is not yours: `rbx join {place}` only watches it"
    )
}

struct Run<'a> {
    home: &'a Home,
    cloud: &'a Cloud,
    now: &'a mut Now,
    /// Parts whose `over` went out, and when.
    told: BTreeMap<usize, Instant>,
    stopped: bool,
    again: bool,
    /// Until then this call may take.
    end: Instant,
}

impl Run<'_> {
    fn listen(&mut self, story: &mut Story) -> Result<(), Stop> {
        let path = self.now.log.clone().ok_or(dead("now.json names no log"))?;
        let mut log = Log::from(&path, self.now.start).map_err(dead)?;
        loop {
            for row in log.more() {
                if row.offset >= self.now.from {
                    story.hear(&row);
                }
            }
            // A final look may have arrived between calls, before the player teleported.
            let state = state(log.game.as_ref(), self.now, clock());
            let hello = log.game.as_ref().and_then(|g| g.hello.as_ref());
            let same_server =
                state == State::Ours && hello.is_some_and(|h| h.server == self.now.server);
            if let Some(h) = hello.filter(|h| same_server && h.place != self.now.place) {
                story.elsewhere = Some(h.place);
            }
            self.serve(story, same_server)?;
            if same_server {
                self.failures(story);
            }
            if story.end.is_some() || story.broken.is_some() {
                self.now.from = log.at;
                return Ok(());
            }
            match state {
                State::Lost => {
                    return Err(dead(log.game.as_ref().map_or(String::new(), gone)));
                }
                State::Ours => {
                    if let Some(h) = hello.filter(|h| h.server != self.now.server) {
                        self.now.from = log.at;
                        let at =
                            story.runs().map_or(String::new(), |i| format!("part {}, ", i + 1));
                        let why = format!(
                            "{at}the game has teleported to place {}, and the job does not come along. It is ready there: send the rest as a new job",
                            h.place
                        );
                        return Err(No(Verdict::Fail, why).into());
                    }
                }
                State::Coming => {}
            }
            self.home.goes(&self.now.token)?;
            if !self.home.is_on() {
                return Err(dead("the Roblox app has ended by itself, or was closed"));
            }
            // On its way to another server nobody hears the job, and `state` says when it takes too long, if the log names a game
            if state == State::Ours || log.game.is_none() {
                self.silence(story)?;
            }
            if Instant::now() > self.end {
                return Err(No(Verdict::Wait, story.stands()).into());
            }
            sleep(Duration::from_millis(20));
        }
    }

    /// A guest that is alive says something, or its part may still take its time.
    fn silence(&mut self, story: &Story) -> Result<(), Stop> {
        let sent = self.now.sent.unwrap_or(0);
        let quiet = clock().saturating_sub(story.last.max(sent));
        // Roblox may lose a message, and the guest takes no job twice
        if !story.got && quiet > 8_000 && !self.again {
            self.again = true;
            return send_job(self.cloud, self.now, story, self.end);
        }
        if !story.got && quiet > 20_000 {
            return Err(dead(
                "the game has not got the job within 20 s: Roblox's messages do not arrive",
            ));
        }
        let max = story.runs().map_or(0, |i| story.parts[i].max.as_millis() as u64);
        if quiet > max + SILENT {
            return Err(dead(format!("the game has not said a word for {} s", quiet / 1000)));
        }
        Ok(())
    }

    fn send(&self, word: &str, rest: &str) -> Result<(), Stop> {
        let now = &self.now;
        let text = format!("{}|{}|{}|{word}|{rest}", now.server, now.token, now.call);
        Ok(self.cloud.send(now.universe, &[text], self.end)?)
    }

    /// What is done out here: a picture, for which the guest holds still, a new size, the log. And it ends the job when something went wrong.
    fn serve(&mut self, story: &Story, same_server: bool) -> Result<(), Stop> {
        for (i, part) in story.parts.iter().enumerate().filter(|(i, _)| story.begun[*i].is_some()) {
            if self.now.seen.contains_key(&(i + 1)) {
                continue;
            }
            let seen = match part.kind {
                Kind::Size { wide, high } => {
                    self.now.size = Some((wide as i32, high as i32));
                    Seen::default()
                }
                Kind::Log { all } => told(self.home, self.now, all).unwrap_or_else(|e| failed(&e)),
                _ => continue,
            };
            self.now.seen.insert(i + 1, seen);
            self.home.save("now.json", self.now)?;
            // Written down first: the host gives the window the size that it reads there
            if let (Kind::Size { .. }, Some(window)) = (&part.kind, self.home.window()) {
                win::set_size(window, self.now.size, self.now.shown);
            }
        }
        for (n, text) in &story.looks {
            let (i, look) =
                (n - 1, serde_json::from_str::<Value>(text.lines().next().unwrap_or("")));
            // The last picture of a job is good before we have it: the guest does not wait for that one
            let over = story.over[i].as_ref();
            let taken = self.now.seen.contains_key(n);
            // Said once more when nothing comes of it: Roblox may lose a message, and the guest would wait until its time is up
            let said = self.told.get(n).is_some_and(|at| at.elapsed().as_secs() < 8);
            if over.is_some_and(|o| !o.good || taken) || said {
                continue;
            }
            let look = look.unwrap_or_else(
                |_| json!({ "error": format!("the camera could not be aimed: {text:.300}") }),
            );
            if !taken {
                let mut seen = if same_server {
                    self.see(*n, &story.parts[i], &look).unwrap_or_else(|e| failed(&e))
                } else {
                    failed("the player left this server before the picture could be taken")
                };
                // Only when the call before this one was killed at that very moment
                let late = over.map_or(0, |o| clock().saturating_sub(o.at) / 1000);
                if late > 2 && seen.error.is_none() {
                    seen.say += &format!("; taken {late} s after the job");
                }
                self.now.seen.insert(*n, seen);
                self.home.save("now.json", self.now)?;
            }
            if over.is_some() {
                continue;
            }
            self.told.insert(*n, Instant::now());
            let why: String = match &self.now.seen[n].error {
                Some(e) => e.replace('\0', " ").chars().take(200).collect(),
                None => String::new(),
            };
            self.send("over", &format!("{n} {why}"))?;
        }
        if story.end.is_some() {
            return Ok(()); // it waits for nothing any more
        }
        let wrong = (0..story.parts.len()).find(|i| {
            let n = i + 1;
            let ours = story.over[*i].as_ref().map_or(self.told.contains_key(&n), |o| o.good);
            let held = story.over[*i].is_none()
                && story.looks.get(&n).is_some_and(|l| l.contains("\"held\":true"));
            ours && !held && !story.parts[*i].go_on && story.error(*i, &self.now.seen).is_some()
        });
        if wrong.is_some() && !self.stopped {
            self.stopped = true;
            self.send("stop", "")?;
        }
        Ok(())
    }

    fn see(&mut self, n: usize, part: &Part, look: &Value) -> Result<Seen, String> {
        if let Some(e) = look["error"].as_str() {
            return Err(e.into());
        }
        let Kind::Shot { name, to, .. } = &part.kind else {
            return Err("the game asks for a picture that is not in the job".into());
        };
        let file = match to {
            Some(to) => self.now.cwd.join(to),
            None => self.file(n, name),
        };
        let piece = serde_json::from_value(look["piece"].clone()).ok();
        let most = if to.is_some() { f64::MAX } else { WIDE };
        if look["held"] == true {
            sleep(Duration::from_millis(100)); // the frame of the new view is drawn and shown
        }
        let said = take(self.home, piece, most, &file)?;
        let say = format!("{said}{}", look["say"].as_str().unwrap_or_default());
        Ok(Seen { say, file: Some(file), error: None })
    }

    fn file(&self, n: usize, name: &str) -> PathBuf {
        let name = if name.is_empty() { "shot" } else { name };
        let name: String =
            name.chars().map(|c| if c.is_alphanumeric() { c } else { '-' }).take(40).collect();
        // shortcut: nobody deletes old pictures, about 0.2 MB each; when the folder gets large
        self.home.path("shots").join(format!("{}-{}-{n}-{name}.jpg", self.now.token, self.now.call))
    }

    /// What did the screen show when a click or an `until` came to nothing? Only while it still shows it.
    fn failures(&mut self, story: &Story) {
        for (i, over) in story.over.iter().enumerate() {
            let Some(over) = over.as_ref().filter(|o| !o.good) else { continue };
            let looks = matches!(
                story.parts[i].kind,
                Kind::Click { .. }
                    | Kind::Key { .. }
                    | Kind::Type { .. }
                    | Kind::Press { .. }
                    | Kind::Mouse { .. }
            ) || over.text.contains("\0not true within");
            let n = i + 1;
            if !looks || self.now.seen.contains_key(&n) || clock().saturating_sub(over.at) > 5000 {
                continue;
            }
            let file = self.file(n, "failed");
            if take(self.home, None, WIDE, &file).is_ok() {
                self.now.seen.insert(n, Seen { file: Some(file), ..Seen::default() });
            }
        }
    }
}

fn failed(e: &str) -> Seen {
    Seen { error: Some(e.into()), ..Seen::default() }
}

/// One picture of what the player sees; gives its size in words. One flat colour is taken again for up to 3 s: nothing is drawn yet.
fn take(home: &Home, piece: Option<[f64; 4]>, most: f64, to: &Path) -> Result<String, String> {
    if let Some(dir) = to.parent() {
        std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    }
    let began = Instant::now();
    loop {
        // Right after the start the host may not have it yet
        let raw = home.window().ok_or("the game's window is gone".into()).and_then(win::look);
        let late = began.elapsed() > Duration::from_secs(3);
        match raw {
            Ok(raw) if late || !raw.is_flat() => {
                let (wide, high) = win::picture(&raw, piece, most, to)?;
                let flat = if raw.is_flat() { "; it is one flat colour, for 3 s now" } else { "" };
                return Ok(format!("{wide} x {high}{flat}"));
            }
            Err(e) if late => return Err(e),
            _ => sleep(Duration::from_millis(100)),
        }
    }
}

/// `rbx shot [file]`: without the guest, so it also shows a game that hangs.
pub fn shot(home: &Home, to: Option<PathBuf>) -> Result<(String, PathBuf), String> {
    let most = if to.is_some() { f64::MAX } else { WIDE };
    let to = to.unwrap_or_else(|| home.path("shots").join(format!("{}.jpg", clock())));
    let to = std::path::absolute(&to).unwrap_or(to);
    take(home, None, most, &to).map(|said| (said, to))
}

/// The rows of F9 for an answer: their end is what matters, and a file holds them whole.
pub fn told(home: &Home, now: &Now, all: bool) -> Result<Seen, String> {
    let rows = rows(now, all)?;
    let (from, whole) = (tail(&rows, 6000), home.path("log.txt"));
    let mut say = format!("{} rows, times in UTC", rows.len());
    if from > 0 {
        std::fs::write(&whole, rows.join("\n")).map_err(|e| format!("{}: {e}", whole.display()))?;
        say += &format!("; whole: {}", whole.display());
    }
    Ok(Seen { say: [vec![say], rows[from..].to_vec()].concat().join("\n"), ..Seen::default() })
}

/// The first of the last rows that have room in so many letters.
fn tail(rows: &[String], mut room: usize) -> usize {
    let mut from = rows.len();
    while from > 0 && rows[from - 1].len() < room {
        from -= 1;
        room -= rows[from].len() + 1;
    }
    from
}

/// The rows of F9 since the start of our game. `all`: what Roblox's own scripts say, too.
pub fn rows(now: &Now, all: bool) -> Result<Vec<String>, String> {
    let path = now.log.as_ref().ok_or("the game has not said a word yet")?;
    let (mut log, mut words, mut out) =
        (Log::from(path, now.start)?, Words::new(&now.token), vec![]);
    let mut shown = false;
    for row in log.more() {
        let mark = match row.kind {
            log::Kind::Error => "ERROR ",
            log::Kind::Warning => "WARNING ",
            _ => "",
        };
        let time = log::clock(row.at);
        if row.kind == log::Kind::More {
            if shown {
                out.push(format!("           {}", row.text));
            }
            continue;
        }
        let heard = words.hear(&row.text);
        shown = heard.is_none() && (all || !row.theirs);
        if shown {
            out.push(format!("{time} {mark}{}", row.text));
        } else if let Some(Some(w)) =
            heard.filter(|w| w.as_ref().is_some_and(|w| w.word == "server"))
            && (all || !log::theirs(w.text.split_once(": ").map_or("", |t| t.1)))
        {
            out.push(format!("{time} server {}", w.text));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Red when a build of somebody else is tested as ours, or when ours never goes up again after it.
    #[test]
    fn only_our_build() {
        let all = std::env::temp_dir().join(format!("live-ours-{}", std::process::id()));
        let home = Home { all: all.clone(), player: None };
        std::fs::create_dir_all(&all).unwrap();
        let up = BTreeMap::from([(5u64, app::Up { version: 7, made_of: 1, ..Default::default() })]);
        app::save(home.shared("published.json"), &up).unwrap();
        let other_build = |of: u64, place, runs| {
            let now = Now { place: 5, made_of: of, ..Now::default() };
            other_build(&home, &now, place, runs).err()
        };
        assert!(other_build(0, 5, "7").is_none() && other_build(0, 6, "9").is_none());
        assert!(other_build(1, 5, "7").is_none() && other_build(2, 6, "9").is_none());
        assert!(other_build(2, 5, "7").unwrap().contains("another call"), "not what it named");
        assert!(other_build(0, 5, "6").unwrap().contains("old server"));
        assert!(app::builds(&home).unwrap()[&5].old > 0, "the next call goes right back to it");
        assert!(other_build(0, 5, "9").unwrap().contains("version 9 is up, and not 7"));
        assert!(app::builds(&home).unwrap()[&5].made_of == 0 && other_build(0, 5, "9").is_none());
        // Another player's call has just put it up, and must not take an old server for it
        assert!(other_build(1, 5, "7").is_none() && other_build(1, 6, "9").is_none());
        assert!(other_build(1, 5, "6").unwrap().contains("old server"));
        assert!(other_build(1, 5, "?").is_some());
        let lock = win::lock(&home.shared("published.lock")).unwrap();
        let wrote = app::note(&home, |all| all.clear()).is_ok();
        drop(lock);
        app::save(home.shared("published.json"), &up).unwrap();
        let file = win::shut(&home.shared("published.json")).unwrap();
        let accepted = other_build(1, 5, "6").is_none();
        drop(file);
        assert!(!wrote && !accepted, "wrote without lock={wrote}, accepted old server={accepted}");
        let path = home.shared("published.json");
        std::fs::write(&path, "{").unwrap();
        assert!(other_build(1, 5, "6").is_some() && other_build(0, 5, "6").is_none());
        assert!(app::note(&home, |all| all.extend(up)).is_ok() && other_build(1, 5, "7").is_none());
        std::fs::remove_dir_all(&all).unwrap();
    }

    const T: &str = "Ab3dEf7h";

    fn row(at: u64, kind: log::Kind, text: &str) -> Row {
        Row { at, offset: 0, kind, text: text.into(), theirs: false }
    }

    fn row_of(at: u64, text: &str) -> Row {
        match text.strip_prefix("ERROR ") {
            Some(e) => row(at, log::Kind::Error, e),
            None => row(at, log::Kind::Print, &text.replace("T|", &format!("{T}|"))),
        }
    }

    /// The answer to a job after these prints of the game, one a second.
    fn after(job: &str, said: &[&str]) -> Answer {
        after_with(job, said, BTreeMap::new())
    }

    fn after_with(job: &str, said: &[&str], seen: BTreeMap<usize, Seen>) -> Answer {
        let parts = job::read(job).unwrap();
        let mut story = Story::new(&parts, T, 3);
        for (k, text) in said.iter().enumerate() {
            story.hear(&row_of(k as u64 * 1000, text));
        }
        story.answer(&Now { seen, ..Now::default() })
    }

    /// Red when another start's rows, or the game's own, count as words of this one.
    #[test]
    fn only_rows_with_the_token() {
        let mut words = Words::new(T);
        assert_eq!(words.hear("Zz3dEf7h|3|1|good|1|1|x"), None);
        assert_eq!(words.hear("the game says Ab3dEf7h|3|1|good|1|1|x"), None);
        assert_eq!(words.hear("Ab3dEf7hh|3|1|good|1|1|x"), None);
        let word = Word { call: 3, n: 1, word: "good".into(), text: "a\nb|cé%".into() };
        assert_eq!(words.hear("Ab3dEf7h|3|1|good|1|1|a%0Ab|c%C3%A9%25"), Some(Some(word)));
        for broken in ["Ab3dEf7h|", "Ab3dEf7h|3|1|good|2|1|x", "Ab3dEf7h|3|x|good|1|1|x"] {
            assert_eq!(words.hear(broken), Some(None));
        }
        let old =
            after("--@ shot", &["Zz3dEf7h|3|1|good|1|1|", "T|2|1|good|1|1|", "T|2|0|end|1|1|good"]);
        assert_eq!((old.verdict, old.parts), (Verdict::Wait, vec![]));
    }

    /// Red when pieces are put together in the order they came, or when a word is taken before its last piece.
    #[test]
    fn pieces_out_of_order() {
        let mut words = Words::new(T);
        let mut say = |t: &str| words.hear(&format!("{T}|{t}")).unwrap().map(|w| w.text);
        assert_eq!(say("3|1|good|3|3|c"), None);
        assert_eq!(say("3|1|good|1|3|a%0"), None);
        assert_eq!(say("0|0|server|1|2|er"), None, "another word in between");
        assert_eq!(say("3|1|good|2|3|Ab"), Some("a\nbc".into()));
        // The first of these never came to its end
        assert_eq!(say("0|0|server|1|2|ror"), None);
        assert_eq!(say("0|0|server|2|2|!"), Some("ror!".into()));
    }

    const JOB: &str = "--@ server\nreturn 1\n--@ client try\nx()\n--@ wait 1s";

    #[test]
    fn each_result_names_only_its_part() {
        let said = ["T|3|1|good|1|1|1", "T|3|2|good|1|1|2", "T|3|0|end|1|1|good"];
        let a = after("--@ server return 1 --@ client return 2", &said);
        assert_eq!(a.parts[0].what, "server return 1");
        assert_eq!(a.parts[1].what, "client return 2");
        assert_eq!(a.parts[1].line, 1);
        assert_eq!(after("return 1", &said).parts[0].what, "return 1");
    }

    #[test]
    fn no_ok_without_an_end() {
        let all = [
            "T|3|0|got|1|1|",
            "T|3|1|begins|1|1|",
            "T|3|1|good|1|1|1",
            "T|3|2|begins|1|1|",
            "T|3|2|bad|1|1|said%00job:4: nil%00",
            "T|3|3|begins|1|1|",
            "T|3|3|good|1|1|",
        ];
        assert_eq!(after(JOB, &all).verdict, Verdict::Wait);
        let end = [&all[..], &["T|3|0|end|1|1|good"]].concat();
        let a = after(JOB, &end);
        assert_eq!((a.verdict, &*a.why, a.parts.len()), (Verdict::Ok, "", 3));
        assert_eq!((a.parts[0].value.as_deref(), a.parts[0].ms), (Some("1"), 1000));
        assert_eq!(a.parts[1].error.as_deref(), Some("line 4: nil"));
        assert_eq!((a.parts[1].value.as_deref(), &*a.parts[1].what), (Some("said"), "client try"));
        // It says good, and one part has never said how it ended
        let hole = [&all[..5], &["T|3|0|end|1|1|good"]].concat();
        assert_eq!(after(JOB, &hole).verdict, Verdict::Broken);
        let ended = [&all[..3], &["T|3|0|end|1|1|bad"]].concat();
        assert_eq!(after(JOB, &ended).verdict, Verdict::Fail);
        let lost = ["T|3|0|bad|1|1|%00the job did not arrive whole%00", "T|3|0|end|1|1|bad"];
        assert_eq!(after(JOB, &lost).verdict, Verdict::Broken);
    }

    /// Red when a picture that failed out here, or an error in the log, comes out as OK because the guest knows nothing of it.
    #[test]
    fn what_only_we_see() {
        let said =
            ["T|3|1|begins|1|1|", "T|3|1|look|1|1|{}", "T|3|1|good|1|1|", "T|3|0|end|1|1|good"];
        let seen = Seen { error: Some("the game's window is gone".into()), ..Seen::default() };
        let a = after_with("--@ shot", &said, [(1, seen)].into());
        assert_eq!((a.verdict, &*a.why), (Verdict::Fail, "part 1, the game's window is gone"));
        // `noerrors` judges what the game had said before it, not what comes later; and it needs no word from here to go on
        let (begins, good) = ("T|3|1|begins|1|1|", "T|3|1|good|1|1|");
        for error in ["ERROR Shop:4: nil", "T|0|0|server|1|1|error: Shop:4: nil"] {
            let a = after("--@ noerrors", &[error, begins, good, "T|3|0|end|1|1|good"]);
            assert!(a.verdict == Verdict::Fail && a.why.contains("Shop:4: nil"), "{}", a.why);
            let a = after("--@ noerrors", &[begins, error, good, "T|3|0|end|1|1|good"]);
            assert_eq!((a.verdict, a.errors.len()), (Verdict::Ok, 1));
        }
    }

    /// Red when a job is over before its last picture is taken, and the answer is OK without it.
    #[test]
    fn the_last_picture() {
        let all = std::env::temp_dir().join(format!("live-last-{}", std::process::id()));
        let home = Home { all: all.clone(), player: Some(u64::from(std::process::id()) << 35) };
        std::fs::create_dir_all(home.path("")).unwrap();
        let keys = all.join("keys.txt");
        std::fs::write(&keys, format!("mine\n{}", "k".repeat(44))).unwrap();
        app::save(home.shared("config.json"), &json!({ "keys": keys, "label": "mine" })).unwrap();
        win::enter(&home.desk()).unwrap();
        win::tests::roblox_window();
        let job = "--@ shot\n--@ stop";
        let parts = job::read(job).unwrap();
        let mut story = Story::new(&parts, T, 3);
        let look = "T|3|1|look|1|1|{\"held\":false}";
        let two = ["T|3|2|begins|1|1|", "T|3|2|good|1|1|", "T|3|0|end|1|1|good"];
        let one = ["T|3|1|begins|1|1|", look, "T|3|1|good|1|1|"];
        one.iter().chain(&two).for_each(|t| story.hear(&row_of(1000, t)));
        let mut now = Now { token: T.into(), call: 3, ..Now::default() };
        home.save("now.json", &now).unwrap();
        let (cloud, told) = (Cloud::new(&home).unwrap(), BTreeMap::new());
        let mut run = Run {
            home: &home,
            cloud: &cloud,
            now: &mut now,
            told,
            stopped: false,
            again: false,
            end: Instant::now(),
        };
        assert!(run.serve(&story, true).is_ok(), "it has sent a message that nobody waits for");
        // One that the game waits for. What was said 9 s ago is lost: it is said again, here to nobody
        let mut waits = Story::new(&parts, T, 3);
        let held = ["T|3|1|begins|1|1|", "T|3|1|look|1|1|{\"held\":true}"];
        held.iter().for_each(|t| waits.hear(&row_of(1000, t)));
        for (ago, again) in [(1, false), (9, true)] {
            run.told = [(1, Instant::now() - Duration::from_secs(ago))].into();
            assert_eq!(run.serve(&waits, true).is_err(), again, "said {ago} s ago");
        }
        let a = story.answer(&now);
        assert!(
            a.verdict == Verdict::Ok && a.pictures.len() == 1 && a.pictures[0].is_file(),
            "{a:?}"
        );
        // This job was over in 1970: a call was killed, and the next one says that its picture is late
        assert!(a.parts[0].value.as_ref().unwrap().contains(" s after the job"), "{a:?}");

        // A final look arrived between calls, then a teleport. The window now shows the next server.
        let row = |text: &str| {
            log::tests::now_row("FLog::CreatorOutput", &text.replace("T|", &format!("{T}|")))
        };
        let join = |id, place| {
            log::tests::now_row(
                "FLog::Output",
                &format!("! Joining game '{id}' place {place} at 1.1.1.1"),
            )
        };
        let mut log = join("a", 9) + &row("T|0|0|hello|1|1|a 9 7 5");
        for text in one.into_iter().chain(["T|3|0|end|1|1|good"]) {
            log += &row(text);
        }
        log += &join("b", 8);
        log += &row("T|0|0|hello|1|1|b 8 7 5");
        let path = all.join("a.log");
        std::fs::write(&path, log).unwrap();
        let mut late = Now {
            text: "--@ shot".into(),
            server: "a".into(),
            sent: Some(clock()),
            log: Some(path),
            seen: BTreeMap::new(),
            ..now
        };
        let mut taken = Now { seen: now.seen, ..late.clone() };
        let mut led = Now { server: "b".into(), place: 9, ..taken.clone() };
        let a = go_on(&home, &cloud, &mut late, Instant::now());
        assert!(a.verdict == Verdict::Fail && a.pictures.is_empty(), "{a:?}");
        let a = go_on(&home, &cloud, &mut taken, Instant::now());
        assert!(a.verdict == Verdict::Ok && a.pictures.len() == 1, "{a:?}");
        // Sent when the player had already come from 9 to 8: that is said, for the call names 9
        let a = go_on(&home, &cloud, &mut led, Instant::now());
        assert!(a.verdict == Verdict::Ok && a.why.contains("place 8"), "{a:?}");

        // Its job went to the server that it was just leaving: it is on its way, and no healthy game is closed for 21 s of silence
        let path = all.join("b.log");
        let text = join("a", 9) + &row("T|0|0|hello|1|1|a 9 7 5") + &join("b", 8);
        std::fs::write(&path, &text).unwrap();
        let _group = win::Group::make(&home.desk()).unwrap(); // his game is on
        let mut goes = Now {
            server: "a".into(),
            sent: Some(clock() - 21_000),
            log: Some(path.clone()),
            seen: BTreeMap::new(),
            ..led
        };
        let a = go_on(&home, &cloud, &mut goes, Instant::now());
        assert_eq!(a.verdict, Verdict::Wait, "{a:?}");
        std::fs::write(&path, text + &row("T|0|0|hello|1|1|b 8 7 5")).unwrap();
        let a = go_on(&home, &cloud, &mut goes, Instant::now());
        assert!(a.verdict == Verdict::Fail && a.why.contains("teleported to place 8"), "{a:?}");
        std::fs::remove_dir_all(&all).unwrap();
    }

    /// Red when a WAIT that is too long to show names a file that holds the answer of the job before.
    #[test]
    fn a_wait_has_its_own_file() {
        let all = std::env::temp_dir().join(format!("live-whole-{}", std::process::id()));
        let home = Home { all: all.clone(), player: Some(u64::from(std::process::id()) << 36) };
        std::fs::create_dir_all(home.path("")).unwrap();
        let keys = all.join("keys.txt");
        std::fs::write(&keys, format!("mine\n{}", "k".repeat(44))).unwrap();
        app::save(home.shared("config.json"), &json!({ "keys": keys, "label": "mine" })).unwrap();
        home.save("answer.json", &Answer::short(Verdict::Ok, "the job before")).unwrap();
        let row = |tag, text: &str| log::tests::now_row(tag, &text.replace("T|", &format!("{T}|")));
        let mut said = row("FLog::Output", "! Joining game 'job-1' place 9 at 1.1.1.1");
        said += &row("FLog::CreatorOutput", "T|0|0|hello|1|1|job-1 9 7 5");
        said += &row("FLog::CreatorOutput", "T|3|0|got|1|1|");
        for k in 1..=12 {
            let piece = format!("T|3|1|good|{k}|12|{}", "x".repeat(800));
            said += &row("FLog::CreatorOutput", &piece);
        }
        let path = all.join("a.log");
        std::fs::write(&path, said).unwrap();
        let job = "--@ tree\n--@ wait 60s".to_string();
        let mut now = Now { token: T.into(), call: 3, text: job, ..Now::default() };
        (now.log, now.server, now.sent) = (Some(path), "job-1".into(), Some(clock()));
        home.save("now.json", &now).unwrap();
        let _on = win::Group::make(&home.desk()).unwrap();
        let answer = go_on(&home, &Cloud::new(&home).unwrap(), &mut now, Instant::now());
        assert_eq!((answer.verdict, now.done), (Verdict::Wait, false), "{}", answer.why);
        assert!(answer.text("answer.json".as_ref()).contains("whole: answer.json"));
        assert_eq!(home.load::<Answer>("answer.json").unwrap(), answer);
        std::fs::remove_dir_all(&all).unwrap();
    }

    #[test]
    fn a_text_speaks_of_the_agents_own_lines() {
        let words = |t: &str| own_lines(t).0;
        assert_eq!(words("[string \"job\"]:4: nil"), "line 4: nil");
        assert_eq!(words(r#"[false,"[string \"job\"]:4: no"]"#), r#"[false,"line 4: no"]"#);
        assert_eq!(words("job:12: Shop:7: nil"), "line 12: Shop:7: nil");
        for same in ["my job:4 is done", "Workspace.job:4: nil", "a job", "job:", "job:x"] {
            assert_eq!(words(same), same);
        }
        let way = "[string \"job\"]:4\nReplicatedStorage.Shop:9 function buy\nServerScriptService.live.Play:88\n";
        let said = explained(&format!("hi\0[string \"job\"]:4: nil\0{way}"));
        let error = "line 4: nil (from line 4 < ReplicatedStorage.Shop:9 function buy)";
        assert_eq!(said, ("hi".into(), error.into()));
    }

    /// Red when the job for our own test room uses a form that is gone, or its Luau does not compile.
    #[test]
    fn the_job_of_the_test_room() {
        let parts = crate::job::read(include_str!("../tests/room/job.luau")).unwrap();
        packed(&parts).unwrap();
    }

    /// Red when the guest gets something else than docs/DESIGN.md says.
    #[test]
    fn the_contract() {
        let job = "--@ server until x.y max=5s\nreturn 1\n--@ client\nreturn R[1]\n--@ click \"Buy\" try\n--@ hover PlayerGui.A\n--@ key W 2s\n--@ mouse 3 -4\n--@ press left 1s\n--@ type a b\n--@ tree\n--@ shot of=Workspace.A\n--@ size 844x390\n--@ wait 2s\n--@ wait 2s measure";
        let text = packed(&job::read(job).unwrap()).unwrap();
        let bytes = base64::engine::general_purpose::STANDARD.decode(text).unwrap();
        let bytes = zstd::bulk::decompress(&bytes, 100_000).unwrap();
        let v: Value = serde_json::from_slice(&bytes).unwrap();
        let p = v["parts"].as_array().unwrap();
        let server = json!({"kind": "server", "code": "\nreturn 1\n", "until": "x.y", "n": 1, "max": 5.0,
                            "try": false, "measure": false, "stand": false, "line": 1});
        assert_eq!(p[0], server);
        assert_eq!(
            (&p[1]["kind"], &p[1]["line"], &p[1]["until"]),
            (&json!("client"), &json!(3), &Value::Null)
        );
        let acts: Vec<_> = p[2..9].iter().map(|p| p["act"].clone()).collect();
        let right = json!([
            ["click", "words", "Buy", false, 30.0],
            ["click", "path", "PlayerGui.A", true, 30.0],
            ["key", "W", 2.0],
            ["mouse", 3.0, -4.0],
            ["press", "MouseButton1", 1.0],
            ["type", "a b"],
            ["tree"]
        ]);
        assert_eq!(Value::from(acts), right);
        assert_eq!(
            (&p[9]["of"], &p[10]["act"]),
            (&json!(["Workspace.A"]), &json!(["size", 844, 390, 30.0]))
        );
        assert_eq!((&p[11]["seconds"], &p[12]["kind"]), (&json!(2.0), &json!("client")));
        assert_eq!((&p[2]["try"], &p[2]["stand"]), (&json!(true), &json!(true)));
        let wrong = packed(&job::read("--@ shot\n--@ server\nlocal = 1").unwrap()).unwrap_err();
        assert!(wrong.starts_with("line 3: "), "{wrong}");
    }

    /// Red when the host dies (`!is_on()`) while `now.log` is already set, and `ready` returns `Ok(hello)` for a dead game or hangs `WAIT` mid-teleport.
    #[test]
    fn ready_fails_fast_when_host_dies_with_open_log() {
        let all = std::env::temp_dir().join(format!("live-deadready-{}", std::process::id()));
        let home =
            Home { all: all.clone(), player: Some((u64::from(std::process::id()) << 37) + 2) };
        std::fs::create_dir_all(home.path("")).unwrap();
        let path = all.join("a.log");
        let join = log::tests::now_row("FLog::Output", "! Joining game 'job-1' place 9 at 1.1.1.1");
        let hello = log::tests::now_row(
            "FLog::CreatorOutput",
            &format!("{T}|0|0|hello|1|1|job-1 9 7 {}", home.player.unwrap()),
        );
        // Case 1: game was ours when host died (KILL_ON_JOB_CLOSE leaves no Client:Disconnect in the log).
        std::fs::write(&path, format!("{join}{hello}")).unwrap();
        let mut now = Now { token: T.into(), place: 9, log: Some(path.clone()), ..Now::default() };
        home.save("now.json", &now).unwrap();
        let end = Instant::now() + Duration::from_secs(2);
        let res = ready(&home, &mut now, end);
        assert!(
            matches!(res, Err(Stop::Dead(_))),
            "ready accepted a dead game (!is_on) as live (ok={})",
            res.is_ok()
        );
        // Case 2: game was mid-teleport (State::Coming) when host died; must fail immediately instead of waiting until `end`.
        let left = log::tests::now_row("DFLog::NetworkClient", "Client:Disconnect");
        std::fs::write(&path, format!("{join}{hello}{left}")).unwrap();
        let began = Instant::now();
        let res = ready(&home, &mut now, Instant::now() + Duration::from_secs(2));
        let took = began.elapsed();
        let _ = std::fs::remove_dir_all(&all);
        assert!(
            matches!(res, Err(Stop::Dead(_))) && took < Duration::from_millis(500),
            "ready waited {} ms or returned non-Dead during teleport after host death",
            took.as_millis()
        );
    }
}
