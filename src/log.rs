//! The Roblox app's own log, read while it grows: what F9 shows, and when the app joined and left a game. It is the way back of every
//! job, and its only memory. `app.rs` asks it whose game is on, `play.rs` hears the guest's words in it.
//!
//! The one idea: the time a file was last written says little here (that of an open log can stand still), and every link opened
//! leaves a small log of its own. So a log is ours when the guest's `hello` with our TOKEN stands in it, never by its name or its age.
//! The log also holds account data: only what F9 shows may leave this file.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    Print,
    Warning,
    Error,
    /// The row before goes on: it has more than one line.
    More,
}

/// One row of F9.
#[derive(Debug, Clone, PartialEq)]
pub struct Row {
    /// Milliseconds since 1970.
    pub at: u64,
    /// Where it stands in the file.
    pub offset: u64,
    pub kind: Kind,
    pub text: String,
    /// Roblox's own scripts said it, not the game.
    pub theirs: bool,
}

/// The guest is up in a server and hears messages.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Hello {
    pub token: String,
    pub server: String,
    pub place: u64,
    pub version: String,
    /// Who plays.
    pub user: u64,
}

/// The last game the app went into.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Game {
    pub joined: u64,
    pub offset: u64,
    pub place: u64,
    pub left: Option<u64>,
    pub hello: Option<Hello>,
}

pub struct Log {
    file: File,
    rest: Vec<u8>,
    recognized: bool,
    /// Up to here it is read, whole lines only.
    pub at: u64,
    pub game: Option<Game>,
    /// Kind and `theirs` of the row before, while lines without a head go on with it.
    open: Option<(u64, bool)>,
    /// Connections to games: a teleport begins the next one up to 3 s before Roblox has ended the last.
    links: u8,
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as u64)
}

impl Log {
    /// Read from this place on, the start of a row.
    pub fn from(path: &Path, at: u64) -> Result<Log, String> {
        let file = File::open(path).and_then(|mut f| f.seek(SeekFrom::Start(at)).map(|_| f));
        let file =
            file.map_err(|e| format!("Roblox's log {} cannot be read: {e}", path.display()))?;
        Ok(Log { file, rest: vec![], recognized: false, at, game: None, open: None, links: 0 })
    }

    /// The F9 rows that came since the last look. A line that is only half written yet comes with the next one.
    pub fn more(&mut self) -> Vec<Row> {
        let _ = self.file.read_to_end(&mut self.rest); // what a failed read misses comes with the next one
        let whole = self.rest.iter().rposition(|b| *b == b'\n').map_or(0, |end| end + 1);
        let bytes: Vec<u8> = self.rest.drain(..whole).collect();
        let mut rows = vec![];
        for line in bytes.split_inclusive(|b| *b == b'\n') {
            let text = String::from_utf8_lossy(line);
            rows.extend(self.read(text.trim_end_matches(['\r', '\n'])));
            self.at += line.len() as u64;
        }
        rows
    }

    fn read(&mut self, line: &str) -> Option<Row> {
        let offset = self.at;
        let Some((at, tag, said)) = head(line) else {
            let (at, theirs) = self.open.filter(|_| !line.is_empty())?;
            return Some(Row { at, offset, kind: Kind::More, text: line.into(), theirs });
        };
        self.open = None;
        // A game can print the same words as Roblox's network log.
        let engine = !tag.starts_with("FLog::Creator");
        self.recognized |= engine;
        if engine && let Some(join) = said.strip_prefix("! Joining game '") {
            let place = join.split_once("' place ").map(|(_, rest)| number(rest));
            let place = place.unwrap_or_default();
            self.game = Some(Game { joined: at, offset, place, ..Game::default() });
            self.links = self.links.min(1) + 1;
        }
        if engine && said.starts_with("NetworkClient:Remove") {
            self.links = self.links.saturating_sub(1);
        }
        let ends = ["Client:Disconnect", "Time to disconnect replication data"];
        // The old connection still speaks after the join of the next game: 11 of 13 teleports up to 27 Dec 2026. Roblox does not always
        // write its end, so only for 10 s: the latest came after 1.2. shortcut: a kick in those 10 s is missed
        // when no guest has spoken and the old end is missing, keep it as a doubt if an account sent by a link ever hangs on that
        if engine
            && ends.iter().any(|s| said.starts_with(s))
            && let Some(game) = &mut self.game
            && (self.links < 2 || at > game.joined + 10_000)
        {
            game.left.get_or_insert(at);
        }
        let (kind, word) = match tag {
            "FLog::CreatorOutput" => (Kind::Print, ""),
            "FLog::CreatorWarning" => (Kind::Warning, "Warning: "),
            "FLog::CreatorError" => (Kind::Error, "Error: "),
            _ => return None,
        };
        let text = said.strip_prefix(word).unwrap_or(said);
        // Where an error came from: these rows belong to it
        if let Some(stack) = text.strip_prefix("Info: ").filter(|t| {
            kind == Kind::Print && (t.starts_with("Stack ") || t.starts_with("Script '"))
        }) {
            self.open = Some((at, false));
            return Some(Row { at, offset, kind: Kind::More, text: stack.into(), theirs: false });
        }
        if let (Some(game), Some(hello)) = (&mut self.game, hello(text)) {
            // It is in the game, whatever a log that is read from the middle has said before
            (game.hello, game.left) = (Some(hello), None);
            self.links = 1;
        }
        let theirs = theirs(text);
        self.open = Some((at, theirs));
        Some(Row { at, offset, kind, text: text.into(), theirs })
    }
}

/// `TOKEN|0|0|hello|1|1|JOBID PLACEID PLACEVERSION USERID`
fn hello(text: &str) -> Option<Hello> {
    let (token, rest) = text.split_once("|0|0|hello|1|1|")?;
    let mut words = rest.split(' ');
    let (server, place, version) = (words.next()?, words.next()?, words.next()?);
    let good = is_token(token) && !server.is_empty();
    good.then(|| Hello {
        token: token.into(),
        server: server.into(),
        place: number(place),
        version: version.into(),
        user: words.next().map_or(0, number),
    })
}

fn is_token(text: &str) -> bool {
    text.len() == 8 && text.bytes().all(|b| b.is_ascii_alphanumeric())
}

/// Roblox's own scripts, its greetings, and one sound of its player list.
pub fn theirs(text: &str) -> bool {
    let low = text.to_lowercase();
    ["[roblox]", "hello world", "hello, world", "hello again, world", "hello, again, world"]
        .iter()
        .any(|s| low.starts_with(s))
        || low.starts_with("flag ") && low.contains(" referenced")
        || low.contains("asset/?id=10722059")
}

fn number(text: &str) -> u64 {
    let end = text.find(|c: char| !c.is_ascii_digit()).unwrap_or(text.len());
    text[..end].parse().unwrap_or(0)
}

/// `2026-12-25T08:49:35.202Z,18.202236,b270,6,Warning [FLog::CreatorWarning] ...`: time, tag, text.
fn head(line: &str) -> Option<(u64, &str, &str)> {
    let b = line.as_bytes();
    if b.len() < 26 || b[4] != b'-' || b[10] != b'T' || b[23] != b'Z' || b[24] != b',' {
        return None;
    }
    let (tag, said) = line.split_once(" [")?.1.split_once(']')?;
    Some((time(line)?, tag, said.strip_prefix(' ').unwrap_or(said)))
}

fn time(line: &str) -> Option<u64> {
    let n = |from: usize, to: usize| line.get(from..to)?.parse::<i64>().ok();
    let (y, m, d) = (n(0, 4)?, n(5, 7)?, n(8, 10)?);
    // Days since 1970, the year begins in March, so the leap day is its last
    let (y, m) = if m <= 2 { (y - 1, m + 9) } else { (y, m - 3) };
    let days = y * 365 + y / 4 - y / 100 + y / 400 + (m * 153 + 2) / 5 + d - 1 - 719_468;
    let secs = ((days * 24 + n(11, 13)?) * 60 + n(14, 16)?) * 60 + n(17, 19)?;
    u64::try_from(secs * 1000 + n(20, 23)?).ok()
}

/// `08:49:35`, as the log has it (UTC).
pub fn clock(at: u64) -> String {
    let s = at / 1000;
    format!("{:02}:{:02}:{:02}", s / 3600 % 24, s / 60 % 60, s % 60)
}

/// Roblox's own folder.
pub fn roblox() -> PathBuf {
    if cfg!(test) {
        return std::env::temp_dir().join("rbx-stand-in"); // no test ever sees the real one
    }
    PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("Roblox")
}

fn players() -> Vec<(SystemTime, PathBuf)> {
    let all = std::fs::read_dir(roblox().join("logs")).into_iter().flatten().flatten();
    let is_one = |name: &str| {
        name.contains("_Player_") && name.ends_with("_last.log") && !name.contains("CrashHandler")
    };
    let all = all.filter(|f| f.file_name().to_str().is_some_and(is_one));
    all.filter_map(|f| Some((f.metadata().ok()?.modified().ok()?, f.path()))).collect()
}

/// The logs of the app's last runs.
pub fn newest() -> Vec<PathBuf> {
    let mut all = players();
    all.sort_by_key(|f| std::cmp::Reverse(f.0));
    all.into_iter().take(20).map(|f| f.1).collect()
}

/// The logs of a client that is so many ms old: it began when he did.
/// One that runs holds its log open for writing (seen on 25 Dec 2026), so `win::pin` fails. Those of the same seconds that nobody holds say
/// nothing about it: a link that was handed over, a test player that was ended.
fn of(age: u64) -> Vec<PathBuf> {
    let born = SystemTime::now() - Duration::from_millis(age);
    let its = move |f: &PathBuf| {
        let Some(made) = f.metadata().and_then(|m| m.created()).ok() else {
            return false;
        };
        // Allow small negative skew from ms truncation, call delay, or NTFS timestamp rounding
        born.duration_since(made).is_ok_and(|d| d.as_secs() < 2)
            || made.duration_since(born).is_ok_and(|d| d.as_secs() < 15)
    };
    let all: Vec<PathBuf> = players().into_iter().map(|f| f.1).filter(its).collect();
    let open: Vec<PathBuf> = all.iter().filter(|p| crate::win::pin(p).is_err()).cloned().collect();
    if open.is_empty() { all } else { open }
}

/// Who played in a client that is so many ms old.
pub fn accounts(age: u64) -> Vec<u64> {
    let mut all = vec![];
    for path in of(age) {
        // Starts can overlap. Another client's log cannot identify this one.
        let Ok(text) = std::fs::read(path) else { return vec![] };
        let ids = users(&String::from_utf8_lossy(&text));
        if ids.is_empty() {
            return vec![];
        }
        all.extend(ids);
    }
    all
}

/// Is a client that is so many ms old in a game?
pub fn in_game(age: u64) -> Option<bool> {
    // Missing, unreadable or still being written is no evidence of an idle tray app.
    let mut idle = None;
    for path in of(age) {
        let mut log = Log::from(&path, 0).ok()?;
        log.more();
        if log.game.is_some_and(|g| g.left.is_none()) {
            return Some(true);
        }
        if !log.recognized || log.at != log.file.metadata().ok()?.len() {
            return None;
        }
        idle = Some(false);
    }
    idle
}

/// The game that this account has gone into since then, if it is in it now and this is its log.
pub fn played(path: &Path, id: u64, since: u64) -> Option<Game> {
    let made = path.metadata().ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok()?;
    if (made.as_millis() as u64) < since {
        return None; // of an earlier run: not read each time
    }
    let mut log = Log::from(path, 0).ok()?;
    log.more();
    let game = log.game.filter(|g| g.left.is_none() && g.joined >= since)?;
    let text = std::fs::read(path).ok()?;
    let text = String::from_utf8_lossy(text.get(game.offset as usize..)?).into_owned();
    users(&text).contains(&id).then_some(game)
}

fn users(text: &str) -> Vec<u64> {
    let ids = ["userid:", "rbxuid="].into_iter().flat_map(|word| text.split(word).skip(1));
    ids.filter_map(|t| t.split(|c: char| !c.is_ascii_digit()).next()?.parse().ok()).collect()
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use std::io::Write;

    pub fn row(second: u32, tag: &str, text: &str) -> String {
        format!("2026-12-25T08:00:{second:02}.000Z,1.0,3270,6,Info [{tag}] {text}\r\n")
    }

    /// A row of this very moment.
    pub fn now_row(tag: &str, text: &str) -> String {
        let at = now();
        let days = (2026..).flat_map(|y| (1..=12).map(move |m| (y, m)));
        let mut days = days.flat_map(|(y, m)| (1..=31).map(move |d| format!("{y}-{m:02}-{d:02}T")));
        let day = days.find(|d| time(&format!("{d}23:59:59.999Z")).unwrap() >= at).unwrap();
        format!("{day}{}.{:03}Z,1.0,3270,6,Info [{tag}] {text}\r\n", clock(at), at % 1000)
    }

    /// Red when a test player could start on the account that the owner plays on.
    #[test]
    fn who_plays_in_a_log() {
        let text = "Report game_join_loadtime: placeid:1, userid:71, universeid:2\r\nuserid:, x userid:5 &rbxuid=7&browserid=1";
        assert_eq!(users(text), [71, 5, 7]);
    }

    /// Red when an old game's rows count for the new one, when Roblox's rows count as ours, when a row is taken half written, or when the
    /// second line of an error is lost.
    #[test]
    fn a_log_that_grows() {
        let path = std::env::temp_dir().join(format!("live-log-{}", std::process::id()));
        let mut out = File::create(&path).unwrap();
        let mut log = Log::from(&path, 0).unwrap();
        let mut say = |t: &str| {
            out.write_all(t.as_bytes()).unwrap();
            let rows = log.more();
            let rows = rows.into_iter().map(|r| (r.kind, r.text, r.theirs)).collect::<Vec<_>>();
            (rows, log.game.clone())
        };
        say(&row(1, "FLog::Output", "! Joining game 'old' place 5 at 10.0.0.1"));
        say(&row(2, "FLog::CreatorOutput", "AAAAAAAA|0|0|hello|1|1|old 5 1 9"));
        let (_, still) = say(&row(2, "FLog::CreatorOutput", "Client:Disconnect"));
        assert_eq!(still.unwrap().left, None, "a game print is no disconnect");
        let (_, old) = say(&row(3, "DFLog::NetworkClient", "Client:Disconnect"));
        let old = old.unwrap();
        assert!(old.left == Some(old.joined + 2000) && old.hello.is_some());
        let join = "! Joining game 'new-1' place 125123882111564 at 10.0.0.1";
        let (_, new) = say(&row(4, "FLog::Output", join));
        let new = new.unwrap();
        assert_eq!((new.left, new.hello, new.place), (None, None, 125_123_882_111_564));
        assert_eq!(new.joined, 1_798_185_604_000);
        assert!(new.offset > 0);
        let theirs = "Warning: [Roblox][CoreGui.X] not available";
        assert!(say(&row(6, "FLog::CreatorWarning", theirs)).0[0].2);
        assert_eq!(say(&row(7, "FLog::Output", "the account's name")).0, vec![]);
        let error = row(8, "FLog::CreatorError", "Error: Mover:12: broke");
        let (first, second) = error.split_at(70);
        assert_eq!(say(first).0, vec![]);
        assert_eq!(say(second).0, [(Kind::Error, "Mover:12: broke".into(), false)]);
        assert_eq!(say("Mover:12 function x\r\n").0[0].0, Kind::More);
        std::fs::remove_file(path).unwrap();
    }

    /// Red when the last words of the old connection count for the new game: on 27 Dec 2026 `rbx` closed a healthy game 60 s after a teleport.
    #[test]
    fn a_teleport_is_no_leave() {
        let path = std::env::temp_dir().join(format!("live-teleport-{}", std::process::id()));
        let left = |rows: &[&str]| {
            let text = rows.iter().zip(1..).map(|(said, second)| {
                let tag = if said.starts_with("Client:") {
                    "DFLog::NetworkClient"
                } else if said.contains("|hello|") {
                    "FLog::CreatorOutput"
                } else {
                    "FLog::Network"
                };
                row(second, tag, said)
            });
            std::fs::write(&path, text.collect::<String>()).unwrap();
            let mut log = Log::from(&path, 0).unwrap();
            log.more();
            let game = log.game.unwrap();
            game.left.map(|at| (at - game.joined) / 1000)
        };
        let (first, next) =
            ("! Joining game 'a' place 5 at 1.1.1.1", "! Joining game 'b' place 6 at 1.1.1.1");
        let (out, time) = ("Client:Disconnect", "Time to disconnect replication data: 0.1");
        let (acc, gone) = ("Connection accepted from 1.1.1.1|5", "NetworkClient:Remove");
        // As Roblox wrote them: the old one speaks before and after the new one is through
        assert_eq!(left(&[first, acc, out, time, next, out, acc, gone]), None);
        assert_eq!(left(&[first, acc, out, time, next, acc, out, gone]), None);
        assert_eq!(left(&[first, acc, next, out, time, acc, out, gone]), None);
        assert_eq!(left(&[first, acc, out, time, out, gone, next, acc]), None);
        // And a leave stays one: the first game, after a teleport, a join that fails, and when Roblox never wrote that an old one was gone
        assert_eq!(left(&[first, acc, out, time]), Some(2));
        assert_eq!(left(&[first, out]), Some(1));
        assert_eq!(left(&[first, acc, out, time, next, acc, out, gone, out, time]), Some(4));
        assert_eq!(left(&[first, acc, out, gone, next, acc, out]), Some(2));
        assert_eq!(left(&[first, next, first, next, out, gone, out]), Some(3));
        let later = [""; 10];
        assert_eq!(left(&[&[first, acc, next, acc][..], &later, &[out]].concat()), Some(12));
        // Read from the join on, the old one's words look like ours, until the guest speaks
        let hello = "AAAAAAAA|0|0|hello|1|1|b 6 1 9";
        assert_eq!(left(&[next, out, acc, gone, hello]), None);
        assert_eq!(left(&[next, acc, hello, out]), Some(3));
        assert_eq!(
            left(&[first, acc, next, acc, hello, out]),
            Some(3),
            "a kick, and nobody wrote the end of the old one"
        );
        std::fs::remove_file(path).unwrap();
    }

    /// Red when a 10 ms delay/truncation between `win::age` and `log::of` makes `in_game` return false (so `quit` could kill the owner's joining game) and `accounts` return empty.
    #[test]
    fn log_of_age_survives_clock_skew() {
        let _turn = crate::app::tests::my_turn();
        let logs = roblox().join("logs");
        std::fs::create_dir_all(&logs).unwrap();
        let path = logs.join(format!("1_Player_skew{}_last.log", std::process::id()));
        let text = format!(
            "{}{}",
            now_row("FLog::Output", "! Joining game 'job-1' place 9 at 1.1.1.1"),
            now_row("FLog::Output", "Report game_join_loadtime: placeid:9, userid:99"),
        );
        std::fs::write(&path, text).unwrap();
        // Simulate 20 ms elapsing between `win::age(pid)` (say age = 5 ms) and `log::in_game(5)` / `log::accounts(5)`.
        std::thread::sleep(Duration::from_millis(25));
        let playing = in_game(5);
        let who = accounts(5);
        let _ = std::fs::remove_file(&path);
        assert_eq!(playing, Some(true), "in_game missed a client log created 20 ms before `born`");
        assert!(who.contains(&99), "accounts missed userid in log: {who:?}");
    }
}
