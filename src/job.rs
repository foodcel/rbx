//! A job's text to its parts. Everything that can be wrong with a call before Roblox is asked is found here, and is `BAD`.
//! Called by `main.rs`, and by `play.rs` when `rbx wait` goes on. What agents may write is `PAGE.md`. From kit, same job language.
//!
//! The one idea: be generous. An option may stand anywhere on its line, also behind `until <Luau>`; quotes are optional
//! where nothing gets unclear; a wrong word gets the nearest right one back. Agents write what looks natural, and every
//! refusal costs them a turn.

use std::path::PathBuf;
use std::time::Duration;

/// One part. `R[n]` in later code is the value of the job's n-th part.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub kind: Kind,
    /// Just this part, even when several share a line.
    pub what: String,
    /// The line of the `--@` in the agent's text, from 1. `code` begins on it.
    pub line: usize,
    /// The Luau behind it and under it, as it was sent. Mostly its first line is empty.
    pub code: String,
    /// `max=20s`: 30 s when nothing is said (and the part's own time on top: `wait 45s`), 30 minutes at most.
    pub max: Duration,
    /// `try`: its error does not end the job.
    pub go_on: bool,
    /// `measure`: frame times while it runs.
    pub measure: bool,
}

/// `until`: the Luau that must become true first.
#[derive(Debug, Clone, PartialEq)]
pub enum Kind {
    Server { until: Option<String> },
    Client { until: Option<String> },
    // The name in `Enum.KeyCode`: `W`, `Space`, `Return`, `One`.
    Key { key: String, hold: Duration },
    Type { text: String },
    Mouse { x: f64, y: f64 },
    // The name in `Enum.UserInputType`.
    Press { button: String, hold: Duration },
    Click { target: Target, hover: bool },
    Wait { time: Duration },
    // `name` is empty when nothing is said. `of` is always like `Workspace`, `Workspace.A.Big Door` or `PlayerGui.Shop.Buy`.
    Shot { name: String, of: Vec<String>, to: Option<PathBuf> },
    NoErrors,
    // What F9 shows; `all`: what Roblox's own scripts say, too.
    Log { all: bool },
    // The last line: the game is closed when the job is over.
    Stop,
    Tree { of: Option<String> },
    Size { wide: u32, high: u32 },
}

/// What a click means: words on the screen, or a path from the player's side in the form of `Shot::of`.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    Words(String),
    Path(String),
}

/// Each word | what agents call it instead | the options only it has | its right form, as a refusal shows it.
const WORDS: &str = "\
server|run play lua luau code script exec eval assert check expect print return until waituntil waitfor||--@ server until <Luau> max=20s, its code on the lines under it
client|local localscript||--@ client, its code on the lines under it
key|hold keypress keydown move walk||--@ key W 2s
type|input text write||--@ type hello world
mouse|turn rotate drag mousemove||--@ mouse 300 -40
press|mousebutton fire shoot||--@ press MouseButton1 0.2s
click|tap button||--@ click \"Buy\"
hover|point||--@ hover \"Buy\"
wait|sleep delay pause||--@ wait 3s
shot|screenshot screen picture image photo capture snapshot look|of to|--@ shot name of=Workspace.Door to=door.png
noerrors|errors error||--@ noerrors
log|logs console output f9|all|--@ log all
stop|close quit exit||--@ stop
tree|list ls outline contents explorer dump read hierarchy||--@ tree Workspace.Map
size|phone tablet device resize window||--@ size 844x390";
/// Parts of the same language that only a file in Studio can have.
const OF_KIT: &str = "edit change build save store publish upload deploy cloud studio tool mcp diff compare pull sync keep game";

/// All parts of a job. An error has a line for each mistake: where, what stands there, what is right.
pub fn read(text: &str) -> Result<Vec<Part>, String> {
    let (mut wrong, mut parts, mut jobs) = (vec![], vec![], 0);
    for (at, head, code) in cut(text.trim_start_matches('\u{feff}')) {
        let (word, rest) = head.split_once(char::is_whitespace).unwrap_or((head, ""));
        let word = word.trim_end_matches(':').to_lowercase();
        let row = rows().find(|r| r[0] == word);
        let mut line = Line { row: row.unwrap_or_default(), options: vec![], say: vec![] };
        if word == "job" {
            jobs += 1; // its title is of no use here
            if jobs > 1 {
                line.say.push(
                    "a second job: there is one game, and a call is one job. Right: another call"
                        .into(),
                );
            }
        } else if row.is_some() {
            parts.push(line.part(head, rest, at, code));
        } else if at > 0 {
            line.say.push(right_word(&word));
        }
        wrong.extend(line.say.into_iter().map(|say| (at, say)));
        if !has("server client", &word) && !(row.is_none() && at > 0 && word != "job") {
            wrong.extend(dead(at, code));
        }
    }
    if let Some(p) = parts.iter().rev().skip(1).find(|p| p.kind == Kind::Stop) {
        wrong.push((p.line, "`stop` is the last line of a job. Right: nothing behind it".into()));
    }
    if parts.is_empty() && wrong.is_empty() {
        wrong.push((1, "this job has no part. Right: one like --@ shot".into()));
    }
    if wrong.is_empty() {
        return Ok(parts);
    }
    wrong.sort();
    let lines = wrong.iter().map(|(at, say)| format!("line {at}: {say}"));
    let more = (wrong.len() > 10).then(|| format!("and {} more", wrong.len() - 10));
    Err(lines.take(10).chain(more).collect::<Vec<_>>().join("\n"))
}

/// The text cut at its `--@`: line, what stands behind it, code under it. Line 0 is above them all.
fn cut(text: &str) -> Vec<(usize, &str, &str)> {
    let (mut pieces, mut start, mut end) = (vec![(0, "", "")], 0, 0);
    for (n, row) in text.split_inclusive('\n').enumerate() {
        end += row.len();
        if let Some(heads) = row.trim_start().strip_prefix("--@") {
            // Several on one line come from a call in quotes: '--@ click "Next" --@ shot'
            pieces.extend(heads.split(" --@").map(|head| (n + 1, head.trim(), "")));
            start = end;
        }
        pieces.last_mut().unwrap().2 = &text[start..end];
    }
    if pieces.len() == 1 && !real(text).is_empty() {
        pieces[0].1 = "server"; // code alone
    }
    pieces
}

/// One line while it is read. What is still in `options` at the end does not belong there.
struct Line {
    row: [&'static str; 4],
    options: Vec<(String, String)>,
    say: Vec<String>,
}

impl Line {
    fn part(&mut self, head: &str, rest: &str, line: usize, code: &str) -> Part {
        let word = self.row[0];
        // Inside inline Luau, "until" may be a string, a name or the end of a repeat loop.
        let luau = rest.split_once("until").filter(|(before, after)| {
            has("server client", word)
                && (before.is_empty() || before.ends_with(char::is_whitespace))
                && !after.starts_with(|c: char| c.is_alphanumeric() || c == '_')
                && tokens(before).iter().all(|t| self.option(t).is_some())
        });
        let until = luau.map(|(_, luau)| self.luau(luau));
        // `--@ server return 1`: its code may begin on this very line
        let here = until.is_none() && has("server client", word);
        let (rest, first) = if here { self.ahead(rest) } else { (rest, String::new()) };
        if until.as_deref() == Some("") {
            self.need::<()>(None, "", "Luau expression behind `until`");
        }
        let text = self.options(luau.map_or(rest, |l| l.0));
        let bare = unquote(&text);
        let [go_on, measure] = ["try", "measure"].map(|o| self.flag(o));
        let mut own = Duration::ZERO;
        let left = if has("server client noerrors log stop", word) { &text } else { "" };
        let kind = match word {
            "type" => Kind::Type { text: self.words(bare) },
            "click" | "hover" => {
                let words = self.words(bare);
                let path = path(&words).filter(|_| words.contains('.'));
                let target = path.map_or(Target::Words(words), Target::Path);
                Kind::Click { target, hover: word == "hover" }
            }
            "mouse" => {
                let way = bare.replace(',', " ");
                let way: Vec<_> = way.split_whitespace().map(str::parse::<f64>).collect();
                let way = match way[..] {
                    [Ok(x), Ok(y)] if x.is_finite() && y.is_finite() => Some((x, y)),
                    _ => None,
                };
                let (x, y) = self.need(way, &bare, "way in pixels, right and down");
                Kind::Mouse { x, y }
            }
            "key" | "press" => {
                let (name, time) = text.split_once(' ').unwrap_or((&text, "100ms")); // a short press
                own = self.time(time);
                let name = unquote(name);
                match (button(&name), key(&name)) {
                    // Left and Right name both arrows and mouse buttons.
                    (_, Some(key)) if word == "key" => Kind::Key { key, hold: own },
                    // Whoever presses a key or holds a button by the other one's word means what he names
                    (Some(button), _) => Kind::Press { button: button.into(), hold: own },
                    (None, Some(key)) => Kind::Key { key, hold: own },
                    _ => {
                        let what = "key. One a line, named as in Enum.KeyCode, like LeftShift";
                        let other = "mouse button like MouseButton1";
                        self.need::<()>(None, &name, if word == "key" { what } else { other });
                        Kind::NoErrors
                    }
                }
            }
            "wait" => {
                own = self.time(&bare);
                Kind::Wait { time: own }
            }
            "shot" => {
                let (mut name, mut of, mut to) = (bare, self.take("of"), self.take("to"));
                if of.is_none() && name.contains('.') && path(&name).is_some() {
                    of = Some(std::mem::take(&mut name)); // only its `of=` is missing
                } else if to.is_none() && name.ends_with(".png") {
                    to = Some(std::mem::take(&mut name));
                }
                let of = of.iter().flat_map(|of| of.split(','));
                let of = of.map(|p| self.need(path(p), p, PATH)).collect();
                let to = to.map(|to| self.file(&to, "png jpg"));
                Kind::Shot { name, of, to }
            }
            "tree" => {
                let of = Some(&bare).filter(|b| !b.is_empty());
                Kind::Tree { of: of.map(|p| self.need(path(p), p, PATH)) }
            }
            "size" => {
                let what = "width x height in pixels, 7680x4320 at most";
                let (wide, high) = self.need(sides(&bare), &bare, what);
                Kind::Size { wide, high }
            }
            "server" => Kind::Server { until },
            "client" => Kind::Client { until },
            "noerrors" => Kind::NoErrors,
            "log" => Kind::Log { all: self.flag("all") },
            "stop" => Kind::Stop,
            _ => unreachable!("`{word}` stands in WORDS and nothing is made of it here"),
        };
        let usual = (own + Duration::from_secs(30)).min(Duration::from_secs(1800));
        let max = self.take("max").map_or(usual, |max| self.time(&max));
        self.nothing_left(left);
        let code = if line == 0 { code.into() } else { format!("{first}\n{code}") };
        let what = if line == 0 {
            code.lines().next().unwrap_or("").trim_start_matches(['-', '@', ' ']).trim()
        } else {
            head
        };
        Part { kind, what: what.into(), line: line.max(1), code, max, go_on, measure }
    }

    /// Takes the options off a line, wherever they stand, and gives back the rest: `door of=Workspace.Big Door max=5s` is `door`, with
    /// two options. Several spaces in a row become one, except in quotes.
    fn options(&mut self, text: &str) -> String {
        let mut all = tokens(text);
        let name = |t: &str| t.starts_with(char::is_uppercase) && !t.contains('='); // a `Street Light` is no option
        all.retain(|token| {
            let option = self.option(token);
            let of = self.options.iter().position(|o| o.0 == "of" && self.row[0] == "shot");
            let Some(of) = of.filter(|_| option.is_none() || name(token)) else {
                self.options.extend(option.clone());
                return option.is_none();
            };
            // `of=Workspace.Front Door`: a word behind a path belongs to it.
            if of + 1 == self.options.len() {
                self.options[of].1 += &format!(" {token}");
            } else {
                self.say(format!(
                    "`{token}` stands too far behind: the name of a picture comes before `of=`"
                ));
            }
            false
        });
        let rest = all.join(" ");
        let path = self.row[0] != "type" && rest.contains('.') && path(&rest).is_some(); // is no word
        let words = has("type click hover", self.row[0]) && unquote(&rest) == rest && !path;
        if words && !rest.is_empty() && self.options.iter().any(|o| o.1.is_empty()) {
            self.say(format!("`{text}`: an option or a word? Put the words in quotes"));
        }
        rest
    }

    /// `--@ server try return 1 max=5s`: what stands before the code that begins on this line, and that code. Mostly there is none.
    fn ahead<'a>(&mut self, rest: &'a str) -> (&'a str, String) {
        let own = |t: &&str| has("try measure", t) || t.starts_with("max=");
        let mut code = rest.trim_start();
        while let Some(option) = tokens(code).first().copied().filter(own) {
            code = code[option.len()..].trim_start();
        }
        // A slip has none of these
        if !code.contains(['(', '=', '"', '{']) && !code.starts_with("return ") {
            return (rest, String::new());
        }
        (&rest[..rest.len() - code.len()], self.luau(code))
    }

    /// Takes the options off the end of Luau, only where they can not be Luau: ` max=1` never is, `try`
    /// can be a name where a value is missing.
    fn luau(&mut self, text: &str) -> String {
        let mut text = text.trim();
        while let [ahead @ .., last] = &tokens(text)[..]
            && !ahead.last().is_some_and(|t| has("and or not local", t))
            && let Some(option) = self.option(last)
        {
            self.options.push(option);
            text = text[..text.len() - last.len()].trim_end();
        }
        text.into()
    }

    /// `max=20s`, `try`, and an `x=1` nobody knows where it can be nothing else: it is named later.
    fn option(&self, token: &str) -> Option<(String, String)> {
        let (key, value) = token.split_once('=').unwrap_or((token, ""));
        let (key, value) = (key.trim().to_lowercase(), value.trim());
        let bare = !token.contains('=');
        let own = has(self.row[2], &key) || has("max try measure", &key);
        let foreign = !bare && !has("type click hover", self.row[0]);
        let foreign = foreign && key.chars().all(char::is_alphanumeric);
        let luau = value.starts_with('=') || value.ends_with([')', '}', ']']);
        let luau = luau && self.row[0] != "shot"; // `of=Workspace.Post[1]` is a path
        // These have a value, all others are one bare word
        let is_one = own && bare != has("max of to", &key) || foreign;
        (is_one && !luau).then(|| (key, value.into()))
    }

    fn say(&mut self, what: String) {
        self.say.push(format!("{what}. Right: {}", self.row[3]));
    }

    /// The value, or the mistake that there is none.
    fn need<T: Default>(&mut self, value: Option<T>, text: &str, what: &str) -> T {
        match text {
            _ if value.is_some() => {}
            "" => self.say(format!("missing: a {what}")),
            _ => self.say(format!("`{text}` is no {what}")),
        }
        value.unwrap_or_default()
    }

    fn words(&mut self, text: String) -> String {
        let words = Some(text.clone()).filter(|t| !t.is_empty() && !t.starts_with('"'));
        self.need(words, &text, "text in one pair of quotes, or without any")
    }

    fn time(&mut self, text: &str) -> Duration {
        let units = [("ms", 1.), ("s", 1e3), ("sec", 1e3), ("m", 6e4), ("min", 6e4), ("", 1e3)];
        let number = |unit| text.strip_suffix(unit)?.trim().parse::<f64>().ok();
        let time = units.iter().find_map(|(unit, ms)| Some(number(*unit)? * ms));
        let time = time.filter(|ms| (1.0..=1.8e6).contains(ms));
        let time = time.map(|ms| Duration::from_millis(ms as u64));
        self.need(time, text, "time like 20s, 500ms or 2m, 30m at most")
    }
    fn file(&mut self, text: &str, endings: &str) -> PathBuf {
        let ending = text.rsplit('.').next().unwrap().to_lowercase();
        let file = has(endings, &ending).then(|| text.into());
        self.need(file, text, &format!("file that ends in .{}", endings.replace(' ', ", .")))
    }

    fn take(&mut self, key: &str) -> Option<String> {
        let at = self.options.iter().position(|o| o.0 == key)?;
        Some(unquote(&self.options.remove(at).1))
    }

    fn flag(&mut self, key: &str) -> bool {
        self.options.iter().any(|o| o.0 == key && o.1.is_empty()) && self.take(key).is_some()
    }

    fn nothing_left(&mut self, rest: &str) {
        let options = std::mem::take(&mut self.options).into_iter();
        let left: String = options.map(|(key, value)| format!("{key}={value} ")).collect();
        let left = left + rest;
        if !left.is_empty() {
            self.say(format!("`{}` does not belong here", left.trim()));
        }
    }
}

fn rows() -> impl Iterator<Item = [&'static str; 4]> {
    let row = |row: &'static str| row.split('|').collect::<Vec<_>>().try_into().unwrap();
    WORDS.lines().map(row)
}

fn has(list: &str, word: &str) -> bool {
    list.split(' ').any(|w| w == word && !w.is_empty())
}

const PATH: &str = "path that begins with Workspace, PlayerGui, Character or ReplicatedStorage";
/// `Workspace.A`, `PlayerGui.A`, `Character.A`: the player's own. What stands in StarterGui is seen by a player as his copy in PlayerGui.
fn path(text: &str) -> Option<String> {
    let text = unquote(text.trim());
    let lower = text.to_ascii_lowercase();
    let mut path = lower.as_str();
    for front in ["game.", "players.", "localplayer."] {
        path = path.strip_prefix(front).unwrap_or(path);
    }
    let roots = ["Workspace", "PlayerGui", "StarterGui", "Character", "ReplicatedStorage"];
    let root = roots.into_iter().find(|r| path.starts_with(&r.to_lowercase()))?;
    let rest = &text[text.len() - path.len() + root.len()..];
    let whole =
        rest.is_empty() || rest.starts_with(['.', '[']) && !rest[1..].split('.').any(str::is_empty);
    whole.then(|| root.replace("Starter", "Player") + rest)
}

fn sides(text: &str) -> Option<(u32, u32)> {
    let text = text.to_lowercase().replace(' ', "");
    let (width, height) = text.split_once('x')?;
    let (width, height) = (width.parse().ok()?, height.parse().ok()?);
    ((1..=7680).contains(&width) && (1..=4320).contains(&height)).then_some((width, height))
}

fn key(text: &str) -> Option<String> {
    let name = text.to_lowercase().replace("enum.keycode.", "").replace("arrow", "");
    let short = [("enter", "return"), ("esc", "escape"), ("ctrl", "leftcontrol")];
    let short = short.iter().chain(&[("shift", "leftshift"), ("alt", "leftalt")]);
    let name = short.clone().find(|s| s.0 == name).map_or(name.as_str(), |s| s.1);
    // The number of a key with one character is that character: `1` is One, `/` is Slash
    let sign = name.chars().next().filter(|c| c.is_ascii() && name.len() == 1);
    let mut keys = rbx_reflection_database::get().unwrap().enums["KeyCode"].items.iter();
    let key =
        keys.find(|(k, n)| k.eq_ignore_ascii_case(name) || sign.is_some_and(|c| c as u32 == **n));
    Some(key?.0.to_string())
}

/// The three buttons by their name in `Enum.UserInputType`, or as people call them.
fn button(text: &str) -> Option<&'static str> {
    let name = text.to_lowercase().replace("enum.userinputtype.", "");
    Some(match &*name {
        "mousebutton1" | "left" | "mouse1" | "leftmouse" => "MouseButton1",
        "mousebutton2" | "right" | "mouse2" | "rightmouse" => "MouseButton2",
        "mousebutton3" | "middle" | "mouse3" | "middlemouse" => "MouseButton3",
        _ => return None,
    })
}

fn right_word(word: &str) -> String {
    if has(OF_KIT, word) {
        return format!("`{word}`: that is kit's: a published game cannot be edited");
    }
    // How many letters are left between the same beginning and the same end
    let far = |name: &str| {
        let same = (1..=name.len()).take_while(|n| word.get(..*n) == name.get(..*n)).count();
        let end = (0..name.len()).rev().take_while(|n| word.ends_with(&name[*n..])).count();
        name.len().max(word.len()).saturating_sub(same + end)
    };
    let near = rows().filter(|r| far(r[0]) <= 2 && word.len() > 3).min_by_key(|r| far(r[0]));
    let names: Vec<_> = rows().map(|r| r[0]).collect();
    match rows().find(|r| has(r[1], word)).or(near) {
        _ if has("test tests spec specs", word) => {
            let right = "write it as code: --@ server, then a loop over the spec modules";
            format!("there is no part `{word}`. Right: {right}")
        }
        Some(row) => format!("there is no part `{word}`. Right: {}", row[3]),
        None => format!("there is no part `{word}`. There are: {}", names.join(", ")),
    }
}

/// Cut at spaces, but not in quotes and not around `=` and `,`.
fn tokens(text: &str) -> Vec<&str> {
    let (mut all, mut start, mut quote) = (vec![], 0, None);
    for (at, c) in text.char_indices() {
        let (before, rest) = (text[start..at].trim(), &text[at + c.len_utf8()..]);
        if matches!(c, '"' | '\'') && (quote == Some(c) || quote.is_none() && rest.contains(c)) {
            quote = if quote.is_none() { Some(c) } else { None };
        }
        let joined = before.ends_with(['=', ',']) || rest.trim_start().starts_with(['=', ',']);
        if c.is_whitespace() && quote.is_none() && !joined {
            all.push(before);
            start = at;
        }
    }
    all.push(text[start..].trim());
    all.retain(|t| !t.is_empty());
    all
}

/// Without the one pair of quotes around it, if there is one.
fn unquote(text: &str) -> String {
    let inner = |q: char| text.strip_prefix(q)?.strip_suffix(q);
    let inner = inner('"').or_else(|| inner('\''));
    inner.filter(|t| !t.contains(&text[..1])).unwrap_or(text).into()
}

/// The code from its first line that is neither empty nor a comment.
fn real(code: &str) -> &str {
    let code = code.trim_start();
    match code.strip_prefix("--") {
        Some(long) if long.starts_with("[[") => real(long.split_once("]]").unwrap_or_default().1),
        Some(comment) => real(comment.split_once('\n').unwrap_or_default().1),
        None => code,
    }
}

/// The mistake of code that stands where none runs.
fn dead(at: usize, code: &str) -> Option<(usize, String)> {
    let first = real(code).lines().next()?.trim_end();
    let at = at + 1 + code[..code.len() - real(code).len()].matches('\n').count();
    let right = format!("Right: put --@ server above line {at}");
    Some((at, format!("`{first}` stands under no part that runs code. {right}")))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(text: &str) -> Part {
        read(text).unwrap_or_else(|e| panic!("{text}\n{e}")).remove(0)
    }

    fn secs(n: u64) -> Duration {
        Duration::from_secs(n)
    }

    /// Red when the page teaches a job that the parser refuses.
    #[test]
    fn the_page() {
        let page = include_str!("../PAGE.md").replace("\r\n", "\n");
        let job = page.split("<<'EOF'\n").nth(1).unwrap().split("EOF\n").next().unwrap();
        assert_eq!(read(job).unwrap().len(), 5);
        let lines = page.lines().filter(|l| l.starts_with("--@ ") && !l.starts_with("--@ lines"));
        let mut seen = 0;
        for form in lines.flat_map(|l| l.split("--@ ").skip(1)) {
            // Its form ends where the explanation begins
            let form = form.split("  ").next().unwrap().trim_end_matches(['.', ',', ' ', ':']);
            if form == "hover" {
                continue; // "the same", it says
            }
            let form = form.replace(" [name] [of=Workspace.A,Workspace.B] [to=file.png]", " a");
            let form =
                form.replace(" [all]", " all").replace(['[', ']'], "").replace("<Luau>", "x");
            read(&format!("--@ {form}")).unwrap_or_else(|e| panic!("{form}: {e}"));
            seen += 1;
        }
        assert!(seen >= 12, "{seen}");
    }

    #[test]
    fn options_and_luau() {
        for (line, until, max, go_on) in [
            ("--@ server until x.Door.Open.Value max=20s", "x.Door.Open.Value", 20, false),
            ("  --@Server MAX = 2m try until a.b == 1", "a.b == 1", 120, true),
            ("--@ server until x == try", "x == try", 30, false),
            ("--@ server until x ~= nil and try", "x ~= nil and try", 30, false),
            ("--@ server until f({ max=20 })", "f({ max=20 })", 30, false),
            ("--@ server until x.y==20", "x.y==20", 30, false),
            ("--@ server until x.Name == \"a max=3\"", "x.Name == \"a max=3\"", 30, false),
        ] {
            let part = one(line);
            assert_eq!(part.kind, Kind::Server { until: Some(until.into()) }, "{line}");
            assert_eq!((part.max, part.go_on), (secs(max), go_on), "{line}");
        }
        assert_eq!(one("--@ wait 45s").max, secs(75));
        assert_eq!(one("--@ key W").max, Duration::from_millis(30_100));
        for body in
            ["return \"until\"", "return workspace.untilNext", "repeat task.wait() until ready()"]
        {
            let here = one(&format!("--@ client try {body}"));
            assert_eq!(here.kind, Kind::Client { until: None });
            assert_eq!(here.code.trim(), body);
            assert!(here.go_on);
        }
        for body in ["local n = 5", "local max = 5", "print \"hi\"", "return{ 1 }"] {
            let here = one(&format!("--@ server {body} max=5s\nreturn n"));
            assert_eq!((&*here.code, here.max), (&*format!("{body}\nreturn n"), secs(5)));
        }
        for body in ["print \"hi\"", "return{ 1 }"] {
            assert_eq!(one(&format!("--@ server {body}")).code.trim(), body); // no `=` of an option beside it
        }
        let here = one("--@ server try return workspace.Door.Value max=5s");
        assert_eq!(here.code, "return workspace.Door.Value\n");
        assert_eq!((here.go_on, here.max), (true, secs(5)));
        let here = one("--@ click PlayerGui.Shop.Buy try measure");
        let target = Target::Path("PlayerGui.Shop.Buy".into());
        assert_eq!(here.kind, Kind::Click { target, hover: false });
        assert!(here.go_on && here.measure);
        assert!(read("--@ type PlayerGui.Shop.Buy try").is_err(), "typed, or an option?");
        // Code alone runs on the server, and keeps its lines
        let alone = one("\u{feff}return 1\r\n");
        assert_eq!((alone.kind, alone.line), (Kind::Server { until: None }, 1));
        assert_eq!(alone.code, "return 1\r\n");
        assert_eq!(read("--@ job red\n--@ click \"Next\" --@ shot --@ noerrors").unwrap().len(), 3);
    }

    #[test]
    fn natural_forms() {
        let is = |text: &str, kind: Kind| assert_eq!(one(&format!("--@ {text}")).kind, kind);
        for size in ["844x390", "844 x 390", "844X390", "\"844x390\""] {
            is(&format!("size {size}"), Kind::Size { wide: 844, high: 390 });
        }
        for text in ["w W", "space Space", "Enter Return", "Enum.KeyCode.E E", "1 One"] {
            let (text, key) = text.split_once(' ').unwrap();
            is(&format!("key {text} 2 s"), Kind::Key { key: key.into(), hold: secs(2) });
        }
        let left = |hold| Kind::Press { button: "MouseButton1".into(), hold };
        is("press MouseButton1 2s", left(secs(2)));
        is("press left", left(Duration::from_millis(100)));
        for name in ["Left", "Right"] {
            is(&format!("key {name} 1s"), Kind::Key { key: name.into(), hold: secs(1) });
        }
        is("press E 2s", Kind::Key { key: "E".into(), hold: secs(2) });
        for way in ["300 -40", "300, -40", "300,-40"] {
            is(&format!("mouse {way}"), Kind::Mouse { x: 300.0, y: -40.0 });
        }
        for text in ["Buy now", "Buy now max=5s", "\"Buy now\"", "'Buy now' try"] {
            let target = Target::Words("Buy now".into());
            is(&format!("click {text}"), Kind::Click { target, hover: false });
        }
        let target = Target::Path("PlayerGui.Shop.Buy".into());
        is(
            "hover game.Players.LocalPlayer.PlayerGui.Shop.Buy",
            Kind::Click { target, hover: true },
        );
        let of = vec!["Workspace.Door".to_string(), "Workspace.Big Door".into()];
        let to = Some("a.png".into());
        is(
            "shot red of=workspace.Door,Workspace.Big Door to=a.png",
            Kind::Shot { name: "red".into(), of, to },
        );
        is("log", Kind::Log { all: false });
        is("log all", Kind::Log { all: true });
        is("tree", Kind::Tree { of: None });
        is("tree ReplicatedStorage.A", Kind::Tree { of: Some("ReplicatedStorage.A".into()) });
        is("tree Workspace.Map", Kind::Tree { of: Some("Workspace.Map".into()) });
    }

    /// Text, and what its lines of answer hold, one behind each `|`.
    #[test]
    fn mistakes() {
        for (text, parts) in [
            ("", "line 1: this job has no part"),
            ("--@ clikc \"Buy\"", "line 1: there is no part `clikc`. Right: --@ click"),
            ("--@ screenshot", "line 1: there is no part `screenshot`. Right: --@ shot"),
            ("--@ banana", "There are: server, client"),
            ("--@ edit\nx()", "that is kit's: a published game cannot be edited"),
            ("--@ save a.rbxl", "that is kit's"),
            ("--@ job a\n--@ shot\n--@ job b\n--@ shot", "line 3: a second job"),
            ("return 1\n--@ shot", "line 1: `return 1` stands under no part"),
            ("--@ noerrors\nassert(x)", "runs code. Right: put --@ server above line 2"),
            ("--@ job a\nreturn 1\n--@ shot", "line 2: `return 1` stands under no part"),
            ("--@ key ü", "`ü` is no key"),
            ("--@ press Q9", "`Q9` is no mouse button"),
            ("--@ mouse 3", "`3` is no way in pixels"),
            ("--@ wait", "missing: a time"),
            ("--@ server max=31m", "`31m` is no time like 20s, 500ms or 2m, 30m at most"),
            ("--@ server until max=5s", "missing: a Luau expression"),
            ("--@ server until x maxx=5s", "`maxx=5s` does not belong here"),
            ("--@ client player=2", "`player=2` does not belong here"),
            ("--@ tree ServerStorage", "`ServerStorage` is no path"),
            ("--@ size", "missing: a width"),
            ("--@ stop\n--@ shot", "line 1: `stop` is the last line"),
            ("--@ log some", "`some` does not belong here"),
            ("--@ click Buy try", "Put the words in quotes"),
            ("--@ shot of=Door light=no", "`Door` is no path|`light=no`"),
        ] {
            let said = read(text).expect_err(text);
            assert_eq!(said.lines().count(), parts.split('|').count(), "{text}\n{said}");
            parts.split('|').for_each(|p| assert!(said.contains(p), "{text}\n{said}"));
        }
        let many = read(&"--@ wait\n".repeat(13)).unwrap_err();
        assert!(many.lines().count() == 11 && many.ends_with("and 3 more"), "{many}");
    }
}
