//! The Roblox app: a desktop of its own for each player, start a game there, close it. And what is known from one call to the next.
//!
//! The one idea: `now.json` in a player's folder says which game he shall have. A call writes it, `rbx _host` sees to it. `over.json` says that
//! this very game is over, and why: the host writes it, or a stop, and what is over stays so. The host is one program for all players, with a
//! thread for each: it keeps Roblox's own lock, which else lets only one client run, asks for the ticket, starts the client and minds its window.
//! Each game is a group (a job object) named like its desktop, `live-ID`, which the host has from the way to the ticket on until all is over. So
//! what is in it is ours and nothing else is, whoever wants to know if a player is on asks for the group, and when the host ends, also because it
//! was killed, Windows ends every game.
//!
//! The files, in %LOCALAPPDATA%/live, or in its players/ID: `now.json`, the game and the last job in it, written only by who holds `do.lock`, one
//! call at a time; `over.json`; `answer.json` the last answer. For all of them together: `config.json`, `published.json`, `host.lock` a host
//! runs, `guard.lock` it has Roblox's lock, `guard` it is kept always, `tray` the owner's app shall come back.

use crate::answer::{Answer, No, Verdict, bad, busy};
use crate::link::To;
use crate::log::{self, Game, Log, now};
use crate::login;
use crate::wall;
use crate::win::{self, Group, Window};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::sync::{Mutex, MutexGuard};
use std::thread::sleep;
use std::time::{Duration, Instant};

/// Nobody calls any more: the game is closed.
const IDLE: u64 = 10 * 60_000;
/// The last player has gone: so long the host stays, for the next one.
const LINGER: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 30 });
/// A client of the owner's that is not older: nobody can tell yet what it is about to do.
const YOUNG: u64 = if cfg!(test) { 3000 } else { 20_000 };
/// A game that is up for so long has loaded: what it does not touch any more goes back to Windows, also while a job runs.
const LOADED: u64 = if cfg!(test) { 1 } else { 30 };
/// So many s after a start that has not come into the game, and again after each as many: does a box of Roblox's say why? Most starts are in by then.
const BOX: u64 = if cfg!(test) { 2 } else { 10 };
/// A leave without a new `hello` in this time is no teleport.
const TELEPORT: u64 = 60_000;
/// One client takes 1.4 GB. So much must be free for one more, while so many others are still growing.
fn room(growing: usize) -> u64 {
    (3 << 30) + growing as u64 * (3 << 29)
}

#[derive(Clone)]
pub struct Home {
    pub(crate) all: PathBuf,
    /// A tester account. `None`: the call has not found its player yet.
    pub player: Option<u64>,
}

/// The game that is on, and the last job in it.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)] // an older or newer `rbx` may have written it
pub struct Now {
    pub token: String,
    /// The place that was asked for. A teleport may have led to another one of the same game.
    pub place: u64,
    /// The one that the game was opened in, also after a job behind a teleport has named another.
    pub first: u64,
    pub universe: u64,
    /// The build that this job's call named, 0 without one.
    pub made_of: u64,
    pub opened: u64,
    /// Its log, and where in it our game begins. `None` until the guest has said hello.
    pub log: Option<PathBuf>,
    pub start: u64,
    /// `--@ size`
    pub size: Option<(i32, i32)>,
    /// The owner has sent the account here by a link: no job runs in it, and it stays until he ends it.
    pub to: Option<To>,
    /// In a window that he sees, as his switch stood when the game opened.
    pub shown: bool,
    /// Time of the last call.
    pub last: u64,
    /// The job: its number, its text, the folder it was called in, when.
    pub call: u32,
    /// Its call named nobody.
    pub free: bool,
    pub text: String,
    pub cwd: PathBuf,
    /// The agent's chat, for kit's page.
    pub chat: String,
    pub began: u64,
    /// When its pieces went out, and to which server.
    pub sent: Option<u64>,
    /// So often: Roblox may lose a message.
    pub tries: u32,
    pub server: String,
    /// From here on the log is this job's: also what the game said since the last one.
    pub from: u64,
    /// What was seen from outside, by the part's number.
    pub seen: BTreeMap<usize, Seen>,
    pub done: bool,
}

impl Now {
    /// Is this call the one whose job is not over yet?
    pub fn is_same(&self, place: u64, text: &str, cwd: &std::path::Path) -> bool {
        !self.done && self.place == place && self.text == text && self.cwd == cwd
    }

    /// Does a part of this job measure the game? As `job.rs` reads that word.
    pub fn measures(&self) -> bool {
        self.text.to_lowercase().contains("measure")
    }
}

/// What the owner sees of a test account: its name, and the game that it was started in last. Both are Roblox's words.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)] // an older or newer `rbx` may have written it
pub struct Card {
    pub name: String,
    pub game: String,
}

/// A picture, or a new size of the window.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Seen {
    pub say: String,
    pub error: Option<String>,
    pub file: Option<PathBuf>,
}

/// A build that `rbx` has put up: its version, and what it was made of.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)] // an older `rbx` may have written it
pub struct Up {
    pub version: u64,
    pub made_of: u64,
    /// When a player of ours was last in a server of an older build.
    pub old: u64,
}

/// The last one of each place.
pub fn builds(home: &Home) -> Result<BTreeMap<u64, Up>, String> {
    // A damaged one is as good as none: a call that names its build puts it up once more, and writes the list anew
    Ok(read(home.shared("published.json"))?.unwrap_or_default())
}

/// One file for all places, and several calls write it.
pub fn note(home: &Home, what: impl FnOnce(&mut BTreeMap<u64, Up>)) -> Result<(), String> {
    let _one = win::lock_soon(&home.shared("published.lock"))
        .ok_or("cannot lock published.json to save the build. Try again")?;
    let mut builds = builds(home)?;
    what(&mut builds);
    save(home.shared("published.json"), &builds)
}

/// A player of ours leaves a server that runs an older build. Whoever comes back too soon gets the same one, and keeps it up.
pub fn old_server(home: &Home, place: u64) -> Result<(), String> {
    note(home, |all| all.get_mut(&place).into_iter().for_each(|up| up.old = now()))
}

/// Something else than our build runs in this place: the next call that names the build puts it up, whatever we did before.
pub fn not_up(home: &Home, place: u64) {
    let _ = note(home, |all| all.get_mut(&place).into_iter().for_each(|up| up.made_of = 0));
}

impl Home {
    pub fn new(player: Option<u64>) -> Result<Home, No> {
        let own = std::env::var_os("LIVE_HOME").map(PathBuf::from);
        let usual = || Some(PathBuf::from(std::env::var_os("LOCALAPPDATA")?).join("live"));
        let all = own.or_else(usual);
        let all = all.ok_or("neither LIVE_HOME nor LOCALAPPDATA is set")?;
        Home { all, player: None }.of(player)
    }

    /// The same, for this player.
    pub fn of(&self, player: Option<u64>) -> Result<Home, No> {
        if let Some(p) = player
            && self.mine()?.contains(&p)
        {
            let why = "the owner has ruled this account out as a test player: take another one";
            return Err(bad(why));
        }
        let home = Home { all: self.all.clone(), player };
        let dir = home.path("");
        fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
        Ok(home)
    }

    /// The owner's own accounts, which are never test players: `"mine": [userId, ...]` in `config.json`. One that can not be read says no to all.
    pub fn mine(&self) -> Result<Vec<u64>, String> {
        let Some(mine) = self.config()?.remove("mine") else { return Ok(vec![]) };
        serde_json::from_value(mine).map_err(|_| {
            let file = self.shared("config.json");
            format!("{}: \"mine\" is a list of user ids, like [123, 456]", file.display())
        })
    }

    /// What the owner has written into `config.json`. None there: nothing. One that says something else than settings: an error, never "nothing".
    pub fn config(&self) -> Result<serde_json::Map<String, serde_json::Value>, String> {
        let file = self.shared("config.json");
        match read(file.clone())? {
            Some(config) => Ok(config),
            None if file.exists() => {
                Err(format!("{} can not be read as settings: it is no JSON object", file.display()))
            }
            None => Ok(Default::default()),
        }
    }

    /// Every player that has ever been on, also one that is ruled out by now: whoever plays can be stopped, and is never taken for the owner's.
    pub fn everybody(&self) -> Vec<Home> {
        let there = fs::read_dir(self.all.join("players")).into_iter().flatten().flatten();
        let ids = there.filter_map(|d| d.file_name().to_str()?.parse().ok());
        ids.map(|id| Home { all: self.all.clone(), player: Some(id) }).collect()
    }

    /// The accounts that the owner has signed in for `rbx`, always in the same order.
    pub fn testers(&self) -> Vec<Home> {
        let Ok(mine) = self.mine() else { return vec![] };
        let mut all = self.everybody();
        all.retain(|h| h.path("browser").is_dir() && h.player.is_none_or(|p| !mine.contains(&p)));
        all.sort_by_key(|h| h.player);
        all
    }

    /// Which one of the test players he is, as `--as` counts them.
    pub fn nth(&self) -> usize {
        self.testers().iter().position(|h| h.player == self.player).map_or(0, |n| n + 1)
    }

    /// The last game that he should have, and the last job in it. `None`: he never had one. Never when the file can not be read.
    pub fn last(&self) -> Result<Option<Now>, String> {
        read(self.path("now.json"))
    }

    /// The game that he shall have now.
    pub fn now(&self) -> Result<Option<Now>, String> {
        let Some(on) = self.last()? else { return Ok(None) };
        Ok(self.ended(&on.token)?.is_none().then_some(on))
    }

    /// Goes this game on? Else why it is over.
    pub fn goes(&self, token: &str) -> Result<(), No> {
        self.ended(token)?.map_or(Ok(()), Err)
    }

    /// A sharing violation says nothing about whether a start is still wanted.
    pub fn ended(&self, token: &str) -> Result<Option<No>, String> {
        let over = read::<(String, Verdict, String)>(self.path("over.json"))?;
        Ok(over.filter(|o| o.0 == token).map(|o| No(o.1, o.2)))
    }

    /// This game is over, for good: the host ends what is there of it.
    fn end(&self, token: &str, No(verdict, why): No) -> Result<(), String> {
        // A late host failure must not replace the end of a newer game.
        match self.last()? {
            Some(on) if on.token == token => self.save("over.json", &(token, verdict, why)),
            _ => Ok(()),
        }
    }

    /// A file of this player.
    pub fn path(&self, name: &str) -> PathBuf {
        match self.player {
            Some(id) => self.all.join("players").join(id.to_string()).join(name),
            None => self.all.join(name),
        }
    }

    /// A file for all of them.
    pub fn shared(&self, name: &str) -> PathBuf {
        self.all.join(name)
    }

    /// The name of this player's own desktop, which nobody sees, and of the group of his programs.
    pub fn desk(&self) -> String {
        format!("live-{}", self.player.unwrap_or(0))
    }

    /// The desktop that the game's window is on.
    pub fn screen(&self) -> String {
        let shown = self.last().is_ok_and(|n| n.is_some_and(|n| n.shown));
        if shown { SCREEN.into() } else { self.desk() }
    }

    pub fn load<T: DeserializeOwned>(&self, name: &str) -> Option<T> {
        load(self.path(name))
    }

    pub fn save(&self, name: &str, what: &impl Serialize) -> Result<(), String> {
        save(self.path(name), what)
    }

    /// Is a game of this player on, or on its way?
    pub fn is_on(&self) -> bool {
        self.group().is_some()
    }

    /// All programs of this player's game, while the host has it.
    pub fn group(&self) -> Option<Group> {
        Group::open(&self.desk())
    }

    /// The game that a call wants, and that the host has not opened yet. A call that waits is here at least each 50 s; an older wish is of one
    /// that was killed, perhaps before Windows started anew.
    pub fn wants(&self) -> Option<Now> {
        let fresh = |n: &Now| n.log.is_none() && !n.done && now().abs_diff(n.last) < 120_000;
        self.last().ok()?.filter(fresh).filter(|n| self.goes(&n.token).is_ok())
    }

    /// The window of the game. Only for a thread that has entered its `screen`. Never the owner's own game, which can be on the same one.
    pub fn window(&self) -> Option<Window> {
        self.windows(false)
    }

    fn windows(&self, hidden: bool) -> Option<Window> {
        let all = win::windows(CLASS.0, CLASS.1, hidden);
        if all.is_empty() {
            return None;
        }
        let mut its = self.group().map_or(vec![], |g| g.pids());
        if cfg!(test) {
            its.push(std::process::id()); // some tests are the client themselves
        }
        all.into_iter().find(|w| its.contains(&win::pid(*w)))
    }
}

pub fn load<T: DeserializeOwned>(from: PathBuf) -> Option<T> {
    read(from).ok()?
}

/// `None`: it is not there, or damaged. An error: it is there, and another program has had it for a second.
fn read<T: DeserializeOwned>(from: PathBuf) -> Result<Option<T>, String> {
    let done = win::soon(50, 20, || match fs::read(&from) {
        Err(e) if e.kind() != std::io::ErrorKind::NotFound => None,
        bytes => Some(bytes.ok()),
    });
    let bytes = done.ok_or_else(|| format!("{} can not be read. Try again", from.display()))?;
    Ok(bytes.and_then(|b| serde_json::from_slice(&b).ok()))
}

/// Written whole, then renamed: who reads meanwhile gets the old one.
pub fn save(to: PathBuf, what: &impl Serialize) -> Result<(), String> {
    let mut new = to.clone().into_os_string();
    new.push(format!(".{}", std::process::id()));
    let new = PathBuf::from(new);
    let bytes = serde_json::to_vec_pretty(what).map_err(|e| e.to_string())?;
    fs::write(&new, bytes).map_err(|e| format!("{}: {e}", new.display()))?;
    // A virus scanner holds it for a moment, not for a second
    win::soon(50, 20, || fs::rename(&new, &to).ok())
        .ok_or_else(|| format!("{} can not be written. Try again", to.display()))
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum State {
    /// Our guest is in it.
    Ours,
    /// It starts, or a teleport is on its way.
    Coming,
    /// The guest is gone and does not come back.
    Lost,
}

pub fn state(game: Option<&Game>, now: &Now, clock: u64) -> State {
    let Some(game) = game else { return State::Coming };
    if game.left.is_none() && game.hello.as_ref().is_some_and(|h| h.token == now.token) {
        return State::Ours;
    }
    let since = game.left.unwrap_or(game.joined);
    if clock.saturating_sub(since) < TELEPORT { State::Coming } else { State::Lost }
}

const CLASS: (&str, &str) = ("WINDOWSCLIENT", "Roblox");
/// The host's tests know neither Roblox nor its names: the test program itself plays the client, under another name.
pub const APP: &str = if cfg!(test) { "rbx-stand-in.exe" } else { "RobloxPlayerBeta.exe" };
/// The desktop that he sees.
const SCREEN: &str = if cfg!(test) { "rbx-his-screen" } else { "Default" };
const NAMES: [&str; 2] = if cfg!(test) {
    ["rbx-test-mutex", "rbx-test-event"]
} else {
    ["ROBLOX_singletonMutex", "ROBLOX_singletonEvent"]
};

/// Held while a client starts, so that whoever looks for the owner's Roblox never takes one of ours for his.
struct Turn {
    /// Whose clients are up. As long as there is one, nobody gets at the login file: a test player would leave its own there.
    up: Vec<Option<u64>>,
    /// His login file, shut, and since when.
    login: Option<(u64, fs::File)>,
}

/// Opens the game on the player's own desktop. The way to the link takes a browser some seconds. Until it is there nothing of the owner's is
/// touched, and others get theirs at the same time.
fn open(home: &Home, on: &Now, group: &Group, turn: &Mutex<Turn>) -> Result<(), No> {
    #[cfg(not(test))]
    let link = crate::login::link(home, on, group)?;
    #[cfg(test)]
    let link = tests::link(home, on)?;
    let mut turn = lock(turn);
    let idle = may(home, &on.token)?; // once more: the world has gone on
    let app = spelled(&win::roblox()?, home.player);
    if turn.login.is_none() {
        turn.login = Some((now(), shut_login().ok_or(SHUT)?));
    }
    quit(home, &idle)?;
    turn.up.push(home.player);
    win::start_in(app.as_ref(), &link, Some(&home.screen()), &[], Some(group))
        .map_err(|e| format!("Roblox does not start: {e}"))?;
    Ok(())
}

/// Roblox's path with small and capital letters that no other player has, nor the owner's own Roblox. Clients started by the same spelling share a
/// note about the one that runs. One that was closed by the cross leaves "waits beside the clock" and a dead window in it, and as long as another
/// client has the note open, each new one crashes on that (14 times on 26 Dec 2026).
fn spelled(app: &Path, player: Option<u64>) -> String {
    let mut left = player.unwrap_or(0); // a bit for each letter; none is left for the name of the file, so it is all small, and the owner's is not
    let spell = |c: char| {
        if !c.is_ascii_alphabetic() {
            return c;
        }
        let big = left & 1 == 1;
        left >>= 1;
        if big { c.to_ascii_uppercase() } else { c.to_ascii_lowercase() }
    };
    app.to_string_lossy().chars().map(spell).collect()
}

/// Is anything in the way of this start? Touches nothing. Gives his app that waits beside the clock, if it is there.
fn may(home: &Home, token: &str) -> Result<Vec<u32>, No> {
    home.of(home.player)?; // he may have been ruled out since the call
    home.goes(token)?;
    if home.last()?.is_none_or(|n| n.token != token) {
        return Err("another game is wanted by now".into());
    }
    let on: Vec<Home> =
        home.everybody().into_iter().filter(|h| h.player != home.player && h.is_on()).collect();
    // Who has just started does not have his memory yet
    let young = |h: &&Home| h.last().is_ok_and(|n| n.is_some_and(|n| now() < n.opened + 60_000));
    // The stand-in is small, and a test shall not fail for what else this PC does
    if !cfg!(test) && win::free_memory() < room(on.iter().filter(young).count()) {
        return Err(busy(
            "this PC has too little memory left for one more player: stop one first, or try again in a minute",
        ));
    }
    clear(home, |pid| beside(home, &win::age(pid).map_or(vec![], log::accounts)))
}

fn lock(turn: &Mutex<Turn>) -> MutexGuard<'_, Turn> {
    turn.lock().unwrap_or_else(|broke| broke.into_inner())
}

/// What a Roblox client that is not ours means for a start.
#[derive(Debug, PartialEq)]
enum His {
    /// It has a window or is in a game: he plays, or is about to.
    Plays,
    /// Too young to tell, or to have its login for sure, also with a window.
    Comes,
    Unknown,
    /// The app without a window, beside the clock.
    Waits,
}

/// The app beside the clock takes a game that he starts on the website, and is in it before its window is up: its log says so.
fn his(has_window: bool, age: u64, in_game: impl FnOnce() -> Option<bool>) -> His {
    match has_window {
        _ if age < YOUNG => His::Comes,
        true => His::Plays,
        _ => match in_game() {
            Some(true) => His::Plays,
            Some(false) => His::Waits,
            None => His::Unknown,
        },
    }
}

/// The clients with a window on his screen.
fn shown() -> Result<Vec<u32>, String> {
    win::on(SCREEN, || {
        let windows = win::windows(CLASS.0, CLASS.1, false);
        windows.into_iter().map(win::pid).collect()
    })
}

/// The clients that are not ours.
fn others(home: &Home) -> Result<Vec<(u32, His)>, String> {
    let all = win::programs(APP);
    let players = home.everybody();
    let ours: Vec<Group> = players.iter().filter_map(Home::group).collect();
    let shown = shown()?;
    let his = |pid| match win::age(pid) {
        Some(age) => Some((pid, his(shown.contains(&pid), age, || log::in_game(age)))),
        // It runs, and nobody may look into it: not to be ended, whatever it is
        None if win::is_program(pid, APP) => Some((pid, His::Unknown)),
        None => None,
    };
    Ok(all.into_iter().filter(|pid| !ours.iter().any(|g| g.has(*pid))).filter_map(his).collect())
}

/// Waits while a Roblox of his is too young to tell what it is: he opens it just now, or this tool has put his idle app back after a game.
/// That lasts seconds, so a call need not come back for it. What it is then, the host decides.
pub fn settled(home: &Home, end: Instant) {
    let comes = || others(home).is_ok_and(|all| all.iter().any(|o| o.1 == His::Comes));
    while Instant::now() < end && comes() {
        sleep(Duration::from_millis(250));
    }
}

/// Before every start. A new client looks for one that runs, and hands its link over to it (seen on 25 Dec 2026: a `roblox:` link goes to
/// any client, a ticket to the app beside the clock). A test player has a ticket, so it may start while the owner plays. The app
/// that waits beside the clock is to be ended; he allowed that. Gives its number, if there is one.
/// `beside`: may we go on while this client of his plays?
fn clear(home: &Home, beside: impl Fn(u32) -> Result<(), No>) -> Result<Vec<u32>, No> {
    let mut idle = vec![];
    for (pid, what) in others(home)? {
        match what {
            His::Plays => beside(pid)?,
            His::Comes => {
                return Err(busy("the owner's Roblox is just starting: try again in 20 s"));
            }
            His::Unknown => {
                return Err(busy(
                    "cannot tell whether the owner's Roblox is idle: try again later",
                ));
            }
            His::Waits => idle.push(pid),
        }
    }
    Ok(idle)
}

/// May this player start while the owner's client has a window and is signed in as `his`?
fn beside(home: &Home, his: &[u64]) -> Result<(), No> {
    if his.is_empty() {
        let why = "the owner has Roblox open, and its log does not say on which account: try later";
        return Err(busy(why));
    }
    if his.iter().any(|id| Some(*id) == home.player) {
        return Err(busy("the owner is on this account now: take another one"));
    }
    Ok(())
}

/// Ends his app that waits beside the clock, unless he has opened it meanwhile. The mark says that he gets it back. Only while we have the login
/// file shut: an app that is ended while it writes there leaves him an empty one.
fn quit(home: &Home, idle: &[u32]) -> Result<(), No> {
    for pid in idle {
        // Asked anew for each, right before its end. Not while another one of his comes up: after 4 hours his app starts itself anew, and for a
        // moment both are there
        if !clear(home, |_| Ok(()))?.contains(pid) {
            return Err(busy("the owner is just opening Roblox: try again in 20 s"));
        }
        fs::write(home.shared("tray"), "").map_err(|e| e.to_string())?;
        win::kill(*pid, APP);
    }
    let gone = || idle.iter().all(|pid| !win::is_program(*pid, APP)).then_some(());
    win::soon(100, 50, gone).ok_or("the Roblox app beside the clock does not end".into())
}

/// The app beside the clock is there again, if we have ended it.
fn bring_back(home: &Home) {
    if fs::remove_file(home.shared("tray")).is_ok()
        && others(home).is_ok_and(|o| o.is_empty())
        && let Ok(app) = win::roblox()
    {
        let _ = win::start(&app, "--launch-to-tray");
    }
}

/// This program under the name that Task Manager shall show: whoever called us may still know it as `live.exe`.
pub fn own() -> Result<PathBuf, String> {
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let named = exe.with_file_name("rbx.exe");
    Ok(if named.is_file() { named } else { exe })
}

/// Does somebody keep this lock? Not at the first no: another call may just be asking the same.
fn kept(home: &Home, lock: &str) -> bool {
    win::soon(3, 5, || win::lock(&home.shared(lock))).is_none()
}

/// Sees to it that a host reads `now.json`. One that is just ending does not any more: `play::ready` asks again.
pub fn hosted(home: &Home) -> Result<(), No> {
    // The test program is no host: it would run each test with that word in its name
    if kept(home, "host.lock") || cfg!(test) {
        return Ok(());
    }
    win::start(&own()?, "_host")
        .map_err(|e| format!("the host of the players does not start: {e}"))?;
    Ok(())
}

/// Opens the login file for everybody again, but not yet for an app that he opened while it was shut: that one did not get at its login, and
/// could write an empty one over his. If it only waits beside the clock, it is ended, and starts anew later. Is the file open?
fn let_go(home: &Home, login: &mut Option<(u64, fs::File)>) -> bool {
    let Some((at, _)) = *login else { return true };
    // First its age, then the time, and the time before the file is shut: should the PC sleep between two of them, it stays shut too long, never
    // too short
    let blind = |age: u64| age < now().saturating_sub(at) + YOUNG;
    let blind = |o: &(u32, His)| win::age(o.0).is_none_or(blind);
    let left = others(home).map(|o| o.into_iter().filter(blind).collect::<Vec<_>>());
    let Some(left) = left.ok().filter(|l| l.iter().all(|o| o.1 == His::Waits)) else {
        return false;
    };
    if left.is_empty() {
        *login = None;
        return true;
    }
    // Then all is looked at anew: he may open the next one while this one ends
    let _ = quit(home, &left.iter().map(|o| o.0).collect::<Vec<_>>());
    false
}

/// `rbx _host`. As long as it runs, each start gives a client of its own, also the owner's. It ends 30 s after the last player, but not while the
/// file `guard` is there: then it waits until Roblox's lock is free, and keeps it, so that whatever he opens runs beside test players.
/// All clients share one file with the login. As long as players are on nobody gets at it, or a test player would leave its own there,
/// and the owner's next teleport would go wrong.
pub fn host(home: &Home) {
    // One that is there sees by itself who wants a game, and heeds the switch
    let Some(one) = win::lock_soon(&home.shared("host.lock")) else { return };
    let guards = || home.shared("guard").exists();
    let wanted = || home.everybody().iter().any(|p| p.wants().is_some());
    let names = || win::take_names(&NAMES);
    let first = || {
        busy(
            "the owner's Roblox was opened before this tool had Roblox's lock, and a second client would end his game: try again once he \
             has closed it. With `rbx guard on` this can not happen again",
        )
    };
    let mut login = None::<(u64, fs::File)>;
    let held = loop {
        // Asked anew each time: once he has turned the switch off, his app is not ended any more (it was, on 25 Dec 2026)
        if !guards() && !wanted() && let_go(home, &mut login) {
            return bring_back(home);
        }
        if let Some(names) = names() {
            break names;
        }
        // The app beside the clock is ended for it, never his game. For a moment it may still be on its way out
        let ended = clear(home, |_| Err(first())).and_then(|idle| {
            // Never without need: he may play for hours, and his client saves its login
            if !idle.is_empty() && login.is_none() {
                login = Some((now(), shut_login().ok_or(SHUT)?));
            }
            quit(home, &idle)
        });
        let no = match ended {
            Err(no) => no,
            Ok(()) => match win::soon(100, 20, names) {
                Some(names) => break names,
                None => first(),
            },
        };
        let_go(home, &mut login);
        for one in home.everybody() {
            let _ = one.wants().map(|on| one.end(&on.token, no.clone()));
        }
        // The next look is in 2 s, or when a call wants to hear why it can not play
        win::soon(20, 100, || wanted().then_some(()));
    };
    let ready = win::lock_soon(&home.shared("guard.lock"));
    let turn = Mutex::new(Turn { up: vec![], login });
    let mixer = win::Before::default();
    let (mut last, mut told, mut seen) = (None::<Instant>, Instant::now(), true);
    wall::begin(home);
    std::thread::scope(|s| {
        loop {
            if told.elapsed() > Duration::from_secs(1) {
                (told, seen) = (Instant::now(), wall::tell(home, seen));
            }
            let all = home.everybody();
            for player in &all {
                let Some(on) = player.wants().filter(|_| !player.is_on()) else { continue };
                last = Some(Instant::now());
                // What is refused now needs no ticket
                let may = {
                    let _turn = lock(&turn);
                    may(player, &on.token)
                };
                let group = || Group::make(&player.desk()).map_err(|e| e.to_string().into());
                let group = match may.and_then(|_| group()) {
                    Ok(group) => group,
                    Err(no) => {
                        let _ = player.end(&on.token, no);
                        continue;
                    }
                };
                let player = Home { all: home.all.clone(), ..*player };
                let (turn, mixer) = (&turn, &mixer);
                s.spawn(move || play(&player, &on, &group, turn, mixer));
            }
            win::silence(&[], APP, &mixer); // for a player that has gone before Windows wrote its note
            // At once, not when the host goes: what he opens now shall find his login
            let open = {
                let mut turn = lock(&turn);
                turn.up.is_empty() && let_go(home, &mut turn.login)
            };
            if all.iter().any(Home::is_on) {
                last = Some(Instant::now());
            } else if !open {
                sleep(Duration::from_secs(1));
            } else if last.is_none_or(|last| last.elapsed() > LINGER)
                && (!guards() || home.shared("tray").exists())
            {
                if guards() {
                    bring_back(home);
                    continue;
                }
                return;
            }
            sleep(Duration::from_millis(100));
        }
    });
    drop((held, ready, one));
    bring_back(home);
}

const LISTEN: Duration = Duration::from_millis(200);

/// One player's game, from the way to its ticket to its end.
fn play(home: &Home, on: &Now, group: &Group, turn: &Mutex<Turn>, mixer: &win::Before) {
    let (_over, ends) = channel();
    // The browser for the ticket is on the hidden desktop in any case
    let game = || {
        open(home, on, group, turn)?;
        if !on.shown {
            // Beside `follow`, and nobody waits for it: while a client stands still, whoever takes its picture does, too. Not before his desktop is
            // there: of two threads that make it at the same moment one gets an error (149 of 300 times, 26 Dec 2026)
            let (home, on) = (home.clone(), on.clone());
            std::thread::spawn(move || win::on(&home.desk(), || wall::pictures(&home, &on, ends)));
        }
        std::thread::scope(|s| {
            let (_over, ends) = channel::<()>();
            // Out of sight, out of hearing. Again and again: it can get another loudspeaker, or begin anew. Not in `follow`: that one waits while the
            // client stands still, as it does for seconds just when it opens its sound (27 Dec 2026)
            if !on.shown {
                s.spawn(move || {
                    while ends.recv_timeout(LISTEN) == Err(RecvTimeoutError::Timeout) {
                        win::silence(&group.pids(), APP, mixer);
                    }
                });
            }
            win::on(&home.screen(), || follow(home, on, group))?
        })
    };
    if let Err(no) = win::on(&home.desk(), game).unwrap_or_else(|e| Err(e.into())) {
        let _ = home.end(&on.token, no);
    }
    group.end(); // without the turn: nobody else's start waits for it
    lock(turn).up.retain(|one| *one != home.player);
}

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";
const NAME: &str = "live guard";

/// `rbx guard on|off`: the lock is kept from now on, also after Windows has started, or only while players are on.
pub fn guard(home: &Home, on: bool) -> Result<(), String> {
    let mark = home.shared("guard");
    if on {
        fs::write(&mark, "").map_err(|e| e.to_string())?;
        let exe = own()?;
        // No black window at the start. Not `_host` itself: that would stand under Windows' console host in Task Manager
        let call = format!("conhost.exe --headless \"{}\" guard on", exe.display());
        win::keep(RUN, NAME, Some(&call))?;
        return win::start(&exe, "_host").map(|_| ()).map_err(|e| e.to_string());
    }
    win::keep(RUN, NAME, None)?;
    match fs::remove_file(&mark) {
        Err(e) if mark.exists() => Err(e.to_string()),
        _ => Ok(()),
    }
}

/// `rbx window on|off`: do the test players that start from now on open in a window that the owner sees?
pub fn set_window(home: &Home, on: bool) -> Result<(), String> {
    let mark = home.shared("window");
    let done = if on { fs::write(&mark, "") } else { fs::remove_file(&mark) };
    done.or_else(|e| if mark.exists() == on { Ok(()) } else { Err(e.to_string()) })
}

pub fn in_window(home: &Home) -> bool {
    home.shared("window").exists()
}

/// Is the guard on, and has it the lock? Off, the second says that a host is still there: also one that only waited for the lock, or install.sh
/// would turn the switch on again under the version before.
pub fn guards(home: &Home) -> (bool, bool) {
    let on = home.shared("guard").exists();
    (on, kept(home, if on { "guard.lock" } else { "host.lock" }))
}

const SHUT: &str = "Roblox's login file can not be shut: is anybody signed in in the Roblox app?";

fn login_file() -> PathBuf {
    log::roblox().join("LocalStorage/RobloxCookies.dat")
}

/// Roblox's login file, open for us alone. He may be reading it at this moment.
fn shut_login() -> Option<fs::File> {
    win::soon(100, 50, || win::shut(&login_file()))
}

/// `rbx stop`: his game is over.
pub fn forget(home: &Home) -> Result<(), String> {
    let on = home.now()?;
    on.map_or(Ok(()), |on| home.end(&on.token, No(Verdict::Fail, "stopped by `rbx stop`".into())))
}

/// Closes the player's game, and gives up the job in it. Who calls holds its `do.lock`. A job of another folder stays open: its next call reads
/// in the log how it went, or hears that it was stopped. Else it would play once more without a word.
pub fn close(home: &Home) -> Result<(), No> {
    forget(home)?;
    win::soon(750, 20, || (!home.is_on()).then_some(())).ok_or(busy(
        "the game is closed, but still there after 15 s, as on a full PC: try again in 20 s",
    ))?;
    let here = std::env::current_dir().map_err(|e| e.to_string())?;
    if let Some(mut now) = home.last()?.filter(|n| !n.done && n.cwd == here) {
        now.done = true;
        let why = "the job never came to its end: its game was closed";
        let answer = Answer::short(Verdict::Fail, why);
        home.save("answer.json", &answer)?;
        home.save("now.json", &now)?;
        wall::note(home, &now, &answer);
    }
    Ok(())
}

/// A call plays: the player gets all that it wants, at once.
pub fn awake(home: &Home) {
    let _ = Group::open(&home.desk()).map(|g| g.slow(None));
}

/// Nobody has asked for anything for so many seconds: the player goes on, but slowly, and gives back the memory that it does not touch.
/// Said anew each second, so a call that came right after our look is slow for a second at most.
fn rest(group: &Group, quiet: u32) {
    if quiet == 30 {
        group.shrink();
    }
    let _ = group.slow((quiet >= 3).then_some(0.25));
}

/// Roblox's own sentence and its number: neither says enough alone. The reader may lose a space, or a sign between two words.
fn asks_for_age(said: &str) -> bool {
    let said: String = said.to_lowercase().chars().filter(|c| c.is_alphanumeric()).collect();
    let number = |rest: &str| !rest.starts_with(|c: char| c.is_ascii_digit());
    said.contains("agecheck") && said.split("errorcode542").skip(1).any(number)
}

/// An account without Roblox's age check gets into no game that asks for one. The game's log and Roblox's site say nothing of it, the site even
/// calls the game playable for him; only a box in the client does: "Complete an age check to see if you can play this game. (Error Code: 542)"
/// (27 Dec 2026). So the box is read. Any other one says nothing here.
fn refused(home: &Home, token: &str) -> Result<(), String> {
    let (window, file) = (home.window().ok_or("it has no window yet")?, home.path("box.jpg"));
    win::picture(&win::look(window)?, None, 960.0, &file)?;
    let said = win::words(&file);
    let _ = fs::remove_file(&file);
    if asks_for_age(&said?) {
        login::set_needs_age(home); // first: the call that hears the end asks who else may play
        home.end(token, No(Verdict::Ticket, login::age(home)))?;
    }
    Ok(())
}

/// Minds the window and the end of a game, on the player's desktop. An error: it never came up, or it has ended by itself.
fn follow(home: &Home, on: &Now, group: &Group) -> Result<(), No> {
    let (mut looks, mut look) = (1, None::<std::thread::JoinHandle<_>>);
    let (token, by_him, by_link) = (&*on.token, on.shown, on.to.is_some());
    let (began, mut quiet) = (Instant::now(), 0);
    let (mut log, mut looked, mut read, mut shown) = (None::<Log>, None, began, None);
    let (mut size, mut done, mut up, mut over) = (None, None, None, None);
    // Not by the PC's clock: that one can be set back while a game runs
    let past = |at: Instant, s| at.elapsed() > Duration::from_secs(s);
    // A blocked read prevents a new start but does not end a running game.
    while !matches!(home.ended(token), Ok(Some(_))) {
        // The app may also put the game into a window that is hidden: there it draws nothing. But one that he has closed stays closed
        let hidden = || home.windows(true).filter(|_| !by_him || shown.is_none());
        let window = home.window().or_else(hidden);
        if done.is_none_or(|(w, s, _)| (Some(w), s) != (window, size)) {
            done = window.map(|w| (w, size, 0));
        }
        // More than once: its frame can come a moment after it. Not for ever: a size can be more than the screen has
        // Closed by its cross, Roblox starts itself anew by its usual path, to wait beside the clock. After about 10 s that one writes into the note of
        // the owner's own Roblox, and must be gone by then
        let alone = |pid| {
            let its = group.pids();
            win::programs(APP).into_iter().filter(|p| its.contains(p)).eq([pid])
        };
        if let Some((w, _, tries)) = &mut done {
            shown = Some((Instant::now(), win::pid(*w)));
            if *tries < 80 && !win::has_size(*w, size) {
                // A call may just have given it another one
                size = home.load::<Now>("now.json").map_or(size, |on| on.size);
                win::set_size(*w, size, by_him);
                *tries += 1;
            } else if by_him {
                *tries = 80; // from here on he may pull it as he likes
            }
        } else if group.pids().is_empty()
            || shown.is_some_and(|(at, pid)| past(at, 10) || !alone(pid))
        {
            return Err("the Roblox app has ended by itself".into());
        } else if shown.is_none() && past(began, 60) {
            return Err("no window of the Roblox app came up within 60 s".into());
        }
        if looked.is_none_or(|at| past(at, 1)) {
            looked = Some(Instant::now());
            let Some(on) = home.load::<Now>("now.json").filter(|n| n.token == token) else {
                // Nobody can go on with a broken file, and the game must not run for ever
                if past(read, 60) {
                    break;
                }
                continue;
            };
            (read, size) = (Instant::now(), on.size);
            if on.log.is_none() && past(began, 180) {
                return Err("the Roblox app has not come into the game within 180 s".into());
            }
            // Beside this thread: it takes over a second, and a stop shall not wait for it
            if on.log.is_none()
                && past(began, looks * BOX)
                && look.as_ref().is_none_or(|t| t.is_finished())
            {
                looks += 1;
                let (home, token) = (home.clone(), on.token.clone());
                look = Some(std::thread::spawn(move || {
                    win::on(&home.screen(), || refused(&home, &token)).and_then(|done| done)
                }));
            }
            if on.log.is_some() && up.is_none() {
                up = Some((Instant::now(), true));
            }
            if log.is_none() {
                log = on.log.as_ref().and_then(|p| Log::from(p, on.start).ok());
            }
            // A job that outlasts its call can be over minutes before somebody fetches the answer
            let end = format!("{token}|{}|0|end|1|1|", on.call);
            let game = log.as_mut().and_then(|l| {
                if l.more().iter().any(|r| r.text.starts_with(&end)) {
                    over = Some(on.call);
                }
                l.game.as_ref()
            });
            let rests = !by_him
                && (on.done || over == Some(on.call))
                && !wall::watched(home, &group.pids());
            quiet = if rests { quiet + 1 } else { 0 }; // about one look a second
            rest(group, quiet);
            // It stands still for about 0.1 s then: never while an agent measures its frames. Not before the log is read: a job could come and
            // end meanwhile, and the log says that only once
            if let Some((at, heavy @ true)) = &mut up
                && past(*at, LOADED)
                && !on.measures()
            {
                *heavy = false;
                group.shrink();
            }
            let lost = match (&on.log, by_link) {
                (None, _) => false,
                (_, false) => state(game, &on, now()) == State::Lost,
                // Without a word of ours in it. In his window he is in the app then, and may go into the next one
                (_, true) => {
                    !by_him && game.is_some_and(|g| g.left.is_some_and(|at| at + TELEPORT < now()))
                }
            };
            // A call that runs sees to it itself
            if (lost || !by_link && now().abs_diff(on.last) > IDLE)
                && let Some(_call) = win::lock(&home.path("do.lock"))
            {
                let why = match lost {
                    true => "Roblox has left the game and did not come back: it is closed",
                    false => "nobody has called for 10 minutes: the game is closed",
                };
                let _ = home.end(token, No(Verdict::Fail, why.into())); // retry on the next look
            }
        }
        sleep(Duration::from_millis(if done.is_none() { 20 } else { 50 }));
    }
    Ok(())
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::log::Hello;
    use crate::play;
    use std::io::Write;

    /// In place of `login::link`. Who asks with this token gets no ticket.
    pub fn link(home: &Home, on: &Now) -> Result<String, No> {
        match &*on.token {
            "MMMMMMMM" => Err(No(Verdict::Ticket, "not signed in".into())),
            token => Ok(stand_in_for(home.player.unwrap(), on.place, token)),
        }
    }

    /// What opens the stand-in, in place of a link with a ticket.
    fn stand_in_for(user: u64, place: u64, token: &str) -> String {
        format!("app::tests::stand_in --exact --ignored for-{place}-{user}-{token}")
    }

    /// Roblox's name for what the clients started by this path tell each other.
    fn note(app: &str) -> String {
        app.replace('\\', "_")
    }

    /// A Roblox client: a window, a log of its own, and in it the words of a guest. Place 2 has no guest, place 3 ends and leaves another one behind,
    /// place 4 is somebody else's game: only Roblox's own row says who is in it. Place 6 stands still after a moment, as a client that hangs.
    /// Place 7 wants an age check: there is a box, and no word in the log. Place 8 opens its sound and stands still then, as Roblox does.
    #[test]
    #[ignore = "it is what the host starts in its test"]
    fn stand_in() {
        let link = std::env::args().last().unwrap();
        if link == "his-idle-app" {
            let _names = win::take_names(&NAMES).unwrap();
            let log = log::roblox().join("logs/1_Player_IDLE_last.log");
            fs::write(log, log::tests::now_row("FLog::Output", "beside the clock")).unwrap();
            let end = Instant::now() + Duration::from_secs(30);
            while Instant::now() < end {
                sleep(Duration::from_millis(10));
                let Ok(mut out) = fs::File::create(login_file()) else { continue }; // empty from here on, as when any program saves a file
                sleep(Duration::from_millis(400));
                out.write_all(b"his").unwrap();
                drop(out);
                sleep(Duration::from_millis(100));
            }
        }
        if link == "left-over" {
            return win::tests::live_for(30_000);
        }
        let Some(asked) = link.strip_prefix("for-") else { return };
        let [place, user, token] = asked.split('-').collect::<Vec<_>>()[..] else { panic!() };
        let name = format!("1_Player_{token}_last.log");
        let mut out = fs::File::create(log::roblox().join("logs").join(name)).unwrap();
        if place == "7" {
            let says = "Complete an age check to see if you can play this game. (Error Code: 542)";
            win::tests::roblox_window_that_says(says, 760);
            return win::tests::live_for(30_000);
        }
        let join = format!("! Joining game 'job-1' place {place} at 1.1.1.1");
        out.write_all(log::tests::now_row("FLog::Output", &join).as_bytes()).unwrap();
        win::tests::roblox_window();
        if place == "8" {
            win::tests::hum(true);
            sleep(Duration::from_secs(5));
        }
        let _note = win::take_names(&[&note(std::env::current_exe().unwrap().to_str().unwrap())]);
        let _loaded = std::hint::black_box(vec![1u8; 100 << 20]);
        if place == "4" {
            let row = format!("Report game_join_loadtime: placeid:{place}, userid:{user}");
            out.write_all(log::tests::now_row("FLog::Output", &row).as_bytes()).unwrap();
        } else if place != "2" {
            let hello = format!("{token}|0|0|hello|1|1|job-1 {place} 7 {user}");
            out.write_all(log::tests::now_row("FLog::CreatorOutput", &hello).as_bytes()).unwrap();
        }
        if place == "6" {
            win::tests::live_for(1500);
            return sleep(Duration::from_secs(30));
        }
        win::tests::live_for(if place == "3" { 1500 } else { 30_000 });
        if place == "3" {
            let mut left = std::process::Command::new(std::env::current_exe().unwrap());
            left.args(["app::tests::stand_in", "--exact", "--ignored", "left-over"])
                .spawn()
                .unwrap();
        }
    }

    /// Red when another box of Roblox's, or half of this one, puts an account aside for a day. The first is what Windows read on 27 Dec 2026.
    #[test]
    fn only_the_box_for_an_age_check() {
        let real = "Join Error Complete an age check to see if you can play this game. (Error Code: 542) Leave Continue";
        assert!(asks_for_age(real));
        for no in ["(Error Code: 524)", "age check (Error Code: 5420)", "Help for error code 542"] {
            assert!(!asks_for_age(no), "{no}");
        }
    }

    /// The stand-in, its folder, its two names and the app's own player are there once on a PC: tests of another copy of this code wait, too.
    pub fn my_turn() -> Vec<std::os::windows::io::OwnedHandle> {
        // No file: a sandbox has a temp folder of its own, and these names are there once for all of them
        // Several copies may be testing at once: each host test takes up to 25 s
        let turn = win::soon(3000, 100, || win::take_names(&["rbx-test-turn"])).unwrap();
        // One that broke off leaves a stand-in, which ends after 30 s
        win::soon(400, 100, || win::programs(APP).is_empty().then_some(())).unwrap();
        turn
    }

    /// Red when a game by a link is hidden although his switch says window, when a hand is laid on his own game's window beside it, when his window is
    /// pulled back or slowed down, or when the end of the one ends the other.
    #[test]
    fn by_a_link_in_his_window() {
        let roblox = log::roblox();
        assert!(roblox.starts_with(std::env::temp_dir()), "never the real one: it is deleted here");
        let _turn = my_turn();
        let _ = fs::remove_dir_all(&roblox);
        fs::create_dir_all(roblox.join("logs")).unwrap();
        fs::create_dir_all(roblox.join("LocalStorage")).unwrap();
        fs::write(login_file(), "his").unwrap();
        fs::copy(std::env::current_exe().unwrap(), roblox.join(APP)).unwrap();
        let all = std::env::temp_dir().join(format!("live-link-{}", std::process::id()));
        let id = (u64::from(std::process::id()) << 34) + 2; // no other test has this desktop
        let home = Home { all: all.clone(), player: Some(id) };
        fs::create_dir_all(home.path("")).unwrap();
        set_window(&home, true).unwrap();
        let soon = |what: &dyn Fn() -> bool| win::soon(1500, 10, || what().then_some(())).is_some();
        // His account was in another game a moment ago, and was ended in it: that log is no sign of this one
        let row = |t: &str| log::tests::now_row("FLog::Output", t);
        let old = row("! Joining game 'job-0' place 8 at 1.1.1.1")
            + &row(&format!("placeid:8, userid:{id}"));
        fs::write(roblox.join("logs/1_Player_before_last.log"), old).unwrap();
        sleep(Duration::from_millis(5));
        let mut on = Now {
            token: "GGGGGGGG".into(),
            place: 4,
            opened: now(),
            last: now(),
            to: Some(To::Place(4)),
            shown: in_window(&home),
            ..Now::default()
        };
        home.save("now.json", &on).unwrap();
        std::thread::scope(|s| {
            s.spawn(|| host(&home));
            let end = Instant::now() + Duration::from_secs(10);
            play::joined(&home, &mut on, end).unwrap();
            assert!(on.done && on.log.is_some() && on.place == 4);
            win::on(SCREEN, || {
                assert!(soon(&|| home.window().is_some_and(|w| win::has_size(w, None))), "hidden");
                let ours = home.window().unwrap();
                let line = &stand_in_for(5, 2, "HHHHHHHH");
                let his = win::start_in(&roblox.join(APP), line, Some(SCREEN), &[], None).unwrap();
                let of_his = || {
                    let all = win::windows(CLASS.0, CLASS.1, false);
                    all.into_iter().find(|w| win::pid(*w) == his)
                };
                assert!(soon(&|| of_his().is_some()));
                assert_eq!(home.window(), Some(ours), "it is his own game's");
                // He pulls it smaller, plays on, and nobody has called for seconds
                sleep(Duration::from_millis(200));
                win::set_size(ours, Some((844, 390)), true);
                sleep(Duration::from_secs(6));
                assert!(win::has_size(ours, Some((844, 390))), "pulled back");
                assert!(!home.group().unwrap().is_slow(), "slow while he plays");
                close(&home).unwrap();
                assert!(!home.is_on() && win::is_program(his, APP), "his game has gone, too");
                win::kill(his, APP);
            })
            .unwrap();
        });
        let _ = fs::remove_dir_all(&all);
    }

    /// The whole way of a game, with the stand-in in Roblox's place. Red when the host opens none or two, when the login is open while one plays,
    /// when a stop, a crash or a refusal leaves something behind, or when the host does not go in the end.
    #[test]
    fn a_host_for_all_players() {
        let roblox = log::roblox();
        assert!(roblox.starts_with(std::env::temp_dir()), "never the real one: it is deleted here");
        let _turn = my_turn();
        let _ = fs::remove_dir_all(&roblox);
        fs::create_dir_all(roblox.join("logs")).unwrap();
        fs::create_dir_all(roblox.join("LocalStorage")).unwrap();
        let cookies = roblox.join("LocalStorage/RobloxCookies.dat");
        fs::write(&cookies, "his").unwrap();
        fs::copy(std::env::current_exe().unwrap(), roblox.join(APP)).unwrap();
        let all = std::env::temp_dir().join(format!("live-host-{}", std::process::id()));
        let id = (u64::from(std::process::id()) << 34) + 1; // no other test has this desktop
        let home = Home { all: all.clone(), player: Some(id) };
        fs::create_dir_all(home.path("browser")).unwrap(); // he is a tester
        // A call of an hour ago was killed right after it had written down what it wants
        let old = Home { all: all.clone(), player: Some(u64::from(std::process::id()) << 32) };
        fs::create_dir_all(old.path("")).unwrap();
        let hour = now() - 3_600_000;
        let left = Now { token: "EEEEEEEE".into(), last: hour, ..Now::default() };
        old.save("now.json", &left).unwrap();
        let game = |token: &str, place| Now {
            token: token.into(),
            place,
            opened: now(),
            last: now(),
            ..Now::default()
        };
        // Beside a build, an end of 1.5 s was seen after 4.7 s
        let soon = |what: &dyn Fn() -> bool| win::soon(1500, 10, || what().then_some(())).is_some();
        let clients = || win::programs(APP).len();
        // Two calls have started two hosts, and the first one is just taking Roblox's names. The other must refuse nobody
        home.save("now.json", &game("FFFFFFFF", 9)).unwrap();
        let first = (win::lock(&home.shared("host.lock")).unwrap(), win::take_names(&NAMES));
        super::host(&home);
        assert!(home.goes("FFFFFFFF").is_ok(), "{:?}", home.goes("FFFFFFFF"));
        drop(first);
        forget(&home).unwrap();
        // The switch went on and off again before its host was there: this one takes nothing and ends nobody's app
        let began = Instant::now();
        super::host(&home);
        assert!(began.elapsed() < LINGER, "a host that nobody wants stays");
        fs::write(home.shared("guard"), "").unwrap();
        std::thread::scope(|s| {
            let host = s.spawn(|| host(&home));
            assert!(soon(&|| guards(&home) == (true, true)));
            s.spawn(|| super::host(&home)).join().unwrap(); // a second one goes by itself
            win::on(&home.desk(), || {
                let (began, mut on) = (Instant::now(), game("AAAAAAAA", 9));
                home.save("now.json", &on).unwrap();
                let end = Instant::now() + Duration::from_secs(10);
                let hello = play::ready(&home, &mut on, end);
                let hello = hello.unwrap_or_else(|_| panic!("{:?}", home.goes("AAAAAAAA")));
                println!("the first hello after {} ms", began.elapsed().as_millis());
                fs::remove_file(home.shared("guard")).unwrap(); // from here on it ends with the last player
                assert_eq!((hello.place, hello.user), (9, id));
                assert!(clients() == 1 && home.is_on() && fs::read(&cookies).is_err());
                assert!(soon(&|| home.window().is_some_and(|w| win::has_size(w, None))));
                assert!(win::on("Default", || home.window()).unwrap().is_none(), "he sees it");
                let app = roblox.join(APP);
                let free = |app: &str| win::take_names(&[&note(app)]).is_some();
                assert!(!free(&spelled(&app, home.player)), "no note at all");
                assert!(free(app.to_str().unwrap()), "its note is the owner's, too");
                let other = Some(id ^ 1 << 33); // the last bit that an id of Roblox's has today
                assert!(free(&spelled(&app, other)), "its note is another player's, too");
                // Its job runs on, and what it has only needed to load is not in memory any more
                let memory = || win::memory(win::programs(APP)[0]);
                assert!(memory() > 100 && soon(&|| memory() < 50), "{} MB", memory());
                // Kit's page sees him: where he is, and what is on his screen
                on.last = now();
                home.save("now.json", &on).unwrap();
                let page = |name: &str| load::<serde_json::Value>(home.all.join("wall").join(name));
                let players = || {
                    page("now.json").map_or(vec![], |p| p["studios"].as_array().unwrap().clone())
                };
                assert!(
                    soon(&|| players().first().is_some_and(|p| p["state"] == "plays")),
                    "{:?}",
                    players()
                );
                let (one, job) = (players().remove(0), players()[0]["job"].to_string());
                assert!(one["name"] == "Player 1" && one["gb"].as_f64() > Some(0.0), "{one}");
                let its = |name: &str| home.all.join("wall/jobs").join(&job).join(name);
                assert!(
                    soon(&|| its("a.jpg").is_file() && its("b.jpg").is_file()),
                    "no new pictures"
                );
                assert_eq!(page(&format!("jobs/{job}/call.json")).unwrap()["title"], "Place 9");
                assert_eq!(wall::whose(&home, &format!("j{job}")).unwrap().player, Some(id));
                // Its number changes, as that of one who came by a link: the pictures go along
                let later = Now { opened: on.opened + 7, ..on.clone() };
                home.save("now.json", &later).unwrap();
                let there =
                    || players().first().map(|p| p["job"].to_string()).filter(|n| *n != job);
                let has = |n: String| home.all.join("wall/jobs").join(n).join("a.jpg").is_file();
                assert!(
                    soon(&|| there().is_some_and(has) && !its("").exists()),
                    "no picture there"
                );
                home.save("now.json", &on).unwrap();
                assert!(soon(&|| its("a.jpg").is_file()));
                let measures = Now { text: "--@ client x() measure".into(), ..on.clone() };
                home.save("now.json", &measures).unwrap();
                assert!(soon(&|| players().first().is_some_and(|p| p["still"] == true)));
                home.save("now.json", &on).unwrap();
                assert!(soon(&|| players().first().is_some_and(|p| p["still"] == false)));
                // WAIT left the answer unread. The guest finished, then another job came.
                let mut log =
                    fs::OpenOptions::new().append(true).open(on.log.as_ref().unwrap()).unwrap();
                let row = log::tests::now_row("FLog::CreatorOutput", "AAAAAAAA|1|0|end|1|1|good");
                on.call = 1;
                home.save("now.json", &on).unwrap();
                log.write_all(row.as_bytes()).unwrap();
                drop(log);
                assert!(
                    soon(&|| home.group().unwrap().is_slow()),
                    "still at full speed after WAIT"
                );
                assert!(!home.last().unwrap().unwrap().done, "the answer must stay unread");
                // The owner looks at him: at full speed for as long, and slow again soon after
                let watch = home.all.join("wall/watch");
                fs::write(&watch, home.group().unwrap().pids()[0].to_string()).unwrap();
                assert!(soon(&|| !home.group().unwrap().is_slow()), "slow while he is watched");
                assert!(soon(&|| home.group().unwrap().is_slow()), "fast for ever");
                fs::write(&watch, "1").unwrap();
                sleep(Duration::from_millis(1500));
                assert!(home.group().unwrap().is_slow(), "fast for somebody else");
                on.call = 2;
                home.save("now.json", &on).unwrap();
                assert!(soon(&|| !home.group().unwrap().is_slow()), "slow on the next job");
                let began = Instant::now();
                close(&home).unwrap();
                println!("closed after {} ms", began.elapsed().as_millis());
                assert!(began.elapsed() < Duration::from_secs(1) && clients() == 0);
                assert!(soon(&|| players().is_empty() && !its("").exists()), "still on kit's page");
                assert!(wall::whose(&home, &format!("j{job}")).is_none());
                // The host stays for the next one, but his login file is his again
                let open = soon(&|| fs::read(&cookies).is_ok());
                assert!(open && kept(&home, "host.lock"), "shut for nobody");
                // Nor is it shut for one who gets no ticket: he has never signed in
                let never = Home { all: all.clone(), player: old.player.map(|id| id + 1) };
                fs::create_dir_all(never.path("")).unwrap();
                never.save("now.json", &game("MMMMMMMM", 9)).unwrap();
                assert!(soon(&|| never.goes("MMMMMMMM").is_err()));
                let no = never.goes("MMMMMMMM").unwrap_err();
                assert_eq!(no.0, Verdict::Ticket, "{}", no.1);
                assert!(fs::read(&cookies).is_ok(), "shut for one who can not play");

                // Roblox lets him in nowhere without an age check: the call hears that, and not after three minutes
                let mut on = game("PPPPPPPP", 7);
                let end = Instant::now() + Duration::from_secs(20);
                home.save("now.json", &on).unwrap();
                let Err(play::Stop::Say(no)) = play::ready(&home, &mut on, end) else { panic!() };
                assert_eq!(no.0, Verdict::Ticket, "{}", no.1);
                assert!(no.1.contains("test account 1 needs an age check"), "{}", no.1);
                assert!(login::needs_age(&home) && soon(&|| clients() == 0 && !home.is_on()));

                // It stands still, and whoever takes its picture waits for it: the stop does not
                let mut on = game("NNNNNNNN", 6);
                let end = Instant::now() + Duration::from_secs(10);
                home.save("now.json", &on).unwrap();
                assert!(play::ready(&home, &mut on, end).is_ok());
                assert!(!login::needs_age(&home), "he is in a game");
                sleep(Duration::from_secs(5));
                let began = Instant::now();
                close(&home).unwrap();
                assert!(began.elapsed() < Duration::from_secs(1) && clients() == 0);
                assert!(soon(&|| !home.all.join("wall/jobs").read_dir().unwrap().any(|_| true)));

                // It does not come to its end for a while, as on a full PC: it is still ours, not a game of the owner's
                let mut on = game("RRRRRRRR", 9);
                let end = Instant::now() + Duration::from_secs(10);
                home.save("now.json", &on).unwrap();
                let hello = play::ready(&home, &mut on, end).ok().unwrap();
                // Its job has passed and ends in a stop: it stays OK, and says that the game is not gone yet
                (on.text, on.call) = ("--@ stop".into(), 1);
                (on.server, on.sent) = (hello.server, Some(now()));
                let mut log =
                    fs::OpenOptions::new().append(true).open(on.log.as_ref().unwrap()).unwrap();
                for said in ["1|begins|1|1|", "1|good|1|1|", "0|end|1|1|good"] {
                    let row = format!("RRRRRRRR|1|{said}");
                    let row = log::tests::now_row("FLog::CreatorOutput", &row);
                    log.write_all(row.as_bytes()).unwrap();
                }
                let keys = home.all.join("keys.txt");
                fs::write(&keys, format!("mine\n{}", "k".repeat(44))).unwrap();
                let config = serde_json::json!({ "keys": keys, "label": "mine" });
                save(home.shared("config.json"), &config).unwrap();
                let cloud = crate::cloud::Cloud::new(&home).unwrap();
                win::tests::held(win::programs(APP)[0], || {
                    let a = play::go_on(&home, &cloud, &mut on, Instant::now());
                    assert!(a.verdict == Verdict::Ok && a.why.contains("after 15 s"), "{a:?}");
                    assert!(clients() == 1 && others(&home).unwrap().is_empty());
                });
                assert!(soon(&|| !home.is_on()) && clients() == 0);

                // It stands still as it opens its sound, and yet nobody hears it
                home.save("now.json", &game("QQQQQQQQ", 8)).unwrap();
                let its = || win::tests::quiet(&home.group().map_or(vec![], |g| g.pids()));
                if win::soon(300, 10, || (!its().is_empty()).then_some(())).is_some() {
                    let mute = || its().iter().all(|m| *m == 1).then_some(());
                    assert!(win::soon(100, 10, mute).is_some(), "it can be heard");
                } else {
                    println!("no loudspeaker here: not tested");
                }
                close(&home).unwrap();
                win::tests::forget(APP);

                // It dies by itself
                let mut on = game("BBBBBBBB", 3);
                let end = Instant::now() + Duration::from_secs(10);
                home.save("now.json", &on).unwrap();
                let up = play::ready(&home, &mut on, end).is_ok();
                assert!(up && home.is_on(), "{up} {:?}", home.goes("BBBBBBBB"));
                let began = Instant::now();
                assert!(soon(&|| !home.is_on()) && clients() == 0 && home.wants().is_none());
                assert!(began.elapsed() < Duration::from_secs(8), "what it left behind lives on");

                // His own client is just coming up
                let exe = roblox.join(APP);
                let line = &stand_in_for(5, 2, "CCCCCCCC");
                // A crashed stand-in joined within the two seconds of clock tolerance.
                let logs = roblox.join("logs");
                fs::rename(logs.join("1_Player_BBBBBBBB_last.log"), logs.join("crashed.log"))
                    .unwrap();
                let opened = now();
                let his = win::start_in(&exe, line, Some(&home.desk()), &[], None).unwrap();
                home.save("now.json", &game("DDDDDDDD", 9)).unwrap();
                assert!(soon(&|| home.goes("DDDDDDDD").is_err()));
                assert!(home.goes("DDDDDDDD").unwrap_err().1.contains("just starting"));
                assert!(soon(&|| !home.is_on()) && clients() == 1, "his stays, ours never came");
                // It is in a game, and no window of it is up yet: it is not the app that only waits beside the clock
                assert!(soon(&|| win::age(his).is_some_and(|age| age > YOUNG)));
                home.save("now.json", &game("GGGGGGGG", 9)).unwrap();
                s.spawn(|| super::host(&home)); // the first one has gone meanwhile
                assert!(soon(&|| home.goes("GGGGGGGG").is_err()));
                assert!(clients() == 1 && !home.shared("tray").exists(), "his game was ended");
                // Opened just before its end: it stays, and no app of his starts after he has closed it
                assert!(quit(&home, &[his]).is_err() && !home.shared("tray").exists());
                blocked_log_is_not_an_idle_app(&home, his);
                win::kill(his, APP);
                assert!(soon(&|| clients() == 0));
                let path = roblox.join("logs/1_Player_CCCCCCCC_last.log");
                fs::write(&path, log::tests::now_row("FLog::Output", "idle")).unwrap();
                assert_eq!(log::in_game(now() - opened), Some(false));
                forget(&home).unwrap();
            })
            .unwrap();
            host.join().unwrap();
        });
        assert!(
            old.goes("EEEEEEEE").is_ok(),
            "the host has tried to open a game that nobody waits for"
        );
        assert!(fs::write(&cookies, "his").is_ok() && !guards(&home).1);
        // He opens his app while a player is on: it finds no login, and nobody may write into the file before it has gone
        home.save("now.json", &game("KKKKKKKK", 9)).unwrap();
        std::thread::scope(|s| {
            let host = s.spawn(|| host(&home));
            win::on(SCREEN, || {
                assert!(soon(&|| clients() == 1), "{:?}", home.goes("KKKKKKKK"));
                let line = &stand_in_for(5, 2, "LLLLLLLL");
                let his = win::start_in(&roblox.join(APP), line, Some(SCREEN), &[], None).unwrap();
                assert!(soon(&|| shown().unwrap().contains(&his)));
                close(&home).unwrap();
                sleep(LINGER * 3);
                assert!(win::is_program(his, APP) && fs::read(&cookies).is_err(), "open to it");
                win::kill(his, APP);
            })
            .unwrap();
            host.join().unwrap();
        });
        assert!(fs::read(&cookies).is_ok_and(|c| c == b"his"));
        // He plays, and his client was there first: what the call says must be the reason
        let _names = win::take_names(&NAMES).unwrap();
        win::on(SCREEN, || {
            let exe = roblox.join(APP);
            let line = &stand_in_for(5, 2, "HHHHHHHH");
            let his = win::start_in(&exe, line, Some(SCREEN), &[], None).unwrap();
            assert!(soon(&|| shown().unwrap().contains(&his)));
            assert!(soon(&|| win::age(his).is_some_and(|age| age > YOUNG)));
            home.save("now.json", &game("JJJJJJJJ", 9)).unwrap();
            super::host(&home);
            let no = home.goes("JJJJJJJJ").unwrap_err();
            assert!(no.1.contains("before this tool had Roblox's lock"), "{no:?}");
            assert!(win::is_program(his, APP), "his game was ended");
            win::kill(his, APP);
            assert!(soon(&|| clients() == 0));
        })
        .unwrap();
        fs::remove_dir_all(&all).unwrap();
        fs::remove_dir_all(&roblox).unwrap();
    }

    /// Red when his waiting app is ended while the one that it has just started comes up, or when the login file opens for a client that found
    /// none in it.
    #[test]
    fn his_app_starts_itself_anew() {
        let _turn = my_turn();
        let roblox = log::roblox();
        let _ = fs::remove_dir_all(&roblox);
        fs::create_dir_all(roblox.join("logs")).unwrap();
        fs::create_dir_all(roblox.join("LocalStorage")).unwrap();
        fs::write(login_file(), "his").unwrap();
        fs::copy(std::env::current_exe().unwrap(), roblox.join(APP)).unwrap();
        let all = std::env::temp_dir().join(format!("live-anew-{}", std::process::id()));
        let home =
            Home { all: all.clone(), player: Some((u64::from(std::process::id()) << 35) + 1) };
        fs::create_dir_all(home.path("")).unwrap();
        win::enter("rbx-idle-app").unwrap(); // no window of them on his screen
        let run = |what: &str| {
            let line = format!("app::tests::stand_in --exact --ignored {what}");
            win::start_in(&roblox.join(APP), &line, Some("rbx-idle-app"), &[], None).unwrap()
        };
        let gone = |pid| {
            win::kill(pid, APP);
            win::soon(400, 20, || (!win::is_program(pid, APP)).then_some(())).unwrap();
        };
        let old = run("his-idle-app");
        win::soon(400, 20, || win::age(old).filter(|age| *age > YOUNG + 200)).unwrap();
        let new = run("for-2-5-ANEWANEW");
        assert!(
            quit(&home, &[old]).is_err() && win::is_program(old, APP),
            "ended beside a new one"
        );
        assert!(!home.shared("tray").exists());
        gone(old);
        // The new one came up while the file was shut
        let mut login = Some((now(), shut_login().unwrap()));
        assert!(!let_go(&home, &mut login) && fs::read(login_file()).is_err(), "open to it");
        gone(new);
        assert!(let_go(&home, &mut login) && fs::read(login_file()).is_ok());
        // He has just opened Roblox: a call is refused, and his login file is not touched for it
        let his = run("for-2-5-JUSTOPEN");
        let on = Now { token: "AAAAAAAA".into(), last: now(), ..Now::default() };
        home.save("now.json", &on).unwrap();
        host(&home);
        let no = home.goes("AAAAAAAA").unwrap_err().1;
        assert!(no.contains("just starting"), "{no}");
        assert!(win::is_program(his, APP), "his login file was shut until he had closed his game");
        gone(his);
        // The same with its window up already: it still counts as one that found the file shut
        win::on(SCREEN, || {
            let line = &stand_in_for(5, 2, "JUSTSEEN");
            let his = win::start_in(&roblox.join(APP), line, Some(SCREEN), &[], None).unwrap();
            win::soon(100, 20, || shown().unwrap().contains(&his).then_some(())).unwrap();
            assert!(win::age(his).is_some_and(|age| age < YOUNG));
            home.save("now.json", &Now { token: "BBBBBBBB".into(), last: now(), ..on.clone() })
                .unwrap();
            host(&home);
            assert!(home.goes("BBBBBBBB").unwrap_err().1.contains("just starting"));
            assert!(win::is_program(his, APP), "his login file was shut until he had closed it");
            // Later it is refused for another reason, and the file is not touched for that either
            settled(&home, Instant::now());
            assert!(win::age(his).is_some_and(|age| age < YOUNG), "it waited longer than it may");
            settled(&home, Instant::now() + Duration::from_secs(20));
            assert!(win::age(his).is_some_and(|age| age >= YOUNG), "it did not wait for him");
            home.save("now.json", &Now { token: "CCCCCCCC".into(), last: now(), ..on }).unwrap();
            std::thread::scope(|s| {
                s.spawn(|| host(&home));
                win::soon(400, 10, || home.goes("CCCCCCCC").err()).unwrap();
                assert!(fs::read(login_file()).is_ok(), "shut for a call that was refused");
            });
            gone(his);
        })
        .unwrap();
        fs::remove_dir_all(&all).unwrap();
        fs::remove_dir_all(&roblox).unwrap();
    }

    /// Red when his app beside the clock is ended while it writes its login: what is left of the file then is his login no more.
    #[test]
    fn his_login_stays_whole() {
        let _turn = my_turn();
        let roblox = log::roblox();
        let _ = fs::remove_dir_all(&roblox);
        fs::create_dir_all(roblox.join("logs")).unwrap();
        fs::create_dir_all(roblox.join("LocalStorage")).unwrap();
        fs::copy(std::env::current_exe().unwrap(), roblox.join(APP)).unwrap();
        let all = std::env::temp_dir().join(format!("live-whole-login-{}", std::process::id()));
        let home = Home { all: all.clone(), player: None };
        fs::create_dir_all(&all).unwrap();
        let line = "app::tests::stand_in --exact --ignored his-idle-app";
        win::enter("rbx-idle-app").unwrap(); // no window of it on his screen
        let his = win::start_in(&roblox.join(APP), line, Some("rbx-idle-app"), &[], None).unwrap();
        win::soon(400, 20, || win::age(his).filter(|age| *age > YOUNG + 200)).unwrap();
        fs::write(home.shared("guard"), "").unwrap();
        std::thread::scope(|s| {
            let host = s.spawn(|| host(&home));
            let took = win::soon(400, 20, || guards(&home).1.then_some(())).is_some();
            fs::remove_file(home.shared("guard")).unwrap();
            host.join().unwrap();
            assert!(took && !win::is_program(his, APP), "Roblox's lock is not ours");
        });
        let left = fs::read_to_string(login_file()).unwrap();
        assert_eq!(left, "his", "his app was ended while it wrote its login");
        fs::remove_dir_all(&all).unwrap();
        // The app that was brought back may just be ending
        win::soon(100, 50, || fs::remove_dir_all(&roblox).ok()).unwrap();
    }

    /// Red when a game of his counts as his idle app because its log is gone, locked or empty.
    fn blocked_log_is_not_an_idle_app(home: &Home, pid: u32) {
        let logs = log::roblox().join("logs");
        let path = logs.join("1_Player_CCCCCCCC_last.log");
        let state = || others(home).unwrap().into_iter().find(|o| o.0 == pid).unwrap().1;
        assert_eq!(state(), His::Plays);
        // Keep the active game and its window. Only its log disappears.
        let pending = logs.join("pending.log");
        fs::rename(&path, &pending).unwrap();
        let missing = state();
        fs::write(&path, b"").unwrap();
        let held = win::shut(&path).unwrap();
        let locked = state();
        drop(held);
        let empty = state();
        fs::rename(&pending, &path).unwrap();
        assert_ne!(empty, His::Waits);
        assert!(
            missing != His::Waits && locked != His::Waits,
            "would end his game: {missing:?}, {locked:?}"
        );
        assert_eq!(state(), His::Plays);
    }

    /// Red when a teleport is taken for an end, or a game without our guest for ours.
    #[test]
    fn is_the_game_ours() {
        let on = Now { token: "AAAAAAAA".into(), log: Some("a".into()), ..Now::default() };
        let hello = |token: &str| {
            let (token, server) = (token.into(), "s".into());
            Some(Hello { token, server, place: 1, version: "2".into(), user: 5 })
        };
        let ours = Game { joined: 1_000_000, hello: hello("AAAAAAAA"), ..Game::default() };
        let ask = |game: &Game, clock| state(Some(game), &on, clock);
        assert_eq!(ask(&ours, 9_000_000), State::Ours);
        let left = Game { left: Some(2_000_000), ..ours.clone() };
        assert_eq!(ask(&left, 2_010_000), State::Coming);
        assert_eq!(ask(&left, 2_061_000), State::Lost);
        let next = Game { joined: 3_000_000, hello: None, ..ours };
        assert_eq!(ask(&next, 3_010_000), State::Coming, "a teleport");
        assert_eq!(ask(&next, 3_061_000), State::Lost, "a place without the helper");
        let strange = Game { hello: hello("BBBBBBBB"), ..next };
        assert_ne!(ask(&strange, 3_061_000), State::Ours);
    }

    /// Red when a game of the owner, or one that he is just opening, could be ended.
    #[test]
    fn what_he_does_with_roblox() {
        assert_eq!(his(true, 5_000_000, || Some(false)), His::Plays);
        assert_eq!(his(true, 10, || Some(false)), His::Comes, "its login may not be read yet");
        assert_eq!(his(false, 2_000, || Some(false)), His::Comes);
        assert_eq!(his(false, 60_000, || Some(true)), His::Plays);
        assert_eq!(his(false, 60_000, || Some(false)), His::Waits);
    }

    fn of(id: u64) -> Home {
        Home { all: "".into(), player: Some(id) }
    }

    /// Red when a player could start on the account that he plays on, or while nobody knows which one that is.
    #[test]
    fn beside_his_game() {
        let busy = |his: &[u64]| matches!(beside(&of(5), his), Err(No(Verdict::Busy, _)));
        assert!(!busy(&[99, 99]) && busy(&[99, 5]) && busy(&[]));
    }

    #[test]
    fn one_client_cannot_speak_for_another() {
        let _turn = my_turn();
        let root = log::roblox();
        assert!(root.starts_with(std::env::temp_dir()));
        let logs = root.join("logs");
        let _ = fs::remove_dir_all(&logs);
        fs::create_dir_all(&logs).unwrap();
        // Two clients that run began within the same time window. Only the owner is using 5.
        let runs = |name: &str, text: &str| {
            let mut log = fs::File::create(logs.join(name)).unwrap();
            log.write_all(text.as_bytes()).unwrap();
            log
        };
        let other = runs("2_Player_other_last.log", "userid:6\r\n");
        let his = runs("1_Player_owner_last.log", "userid:5\r\n");
        let allowed = |id| beside(&of(id), &log::accounts(0)).is_ok();
        assert!(!allowed(5) && allowed(7));
        drop(his);
        let held = win::shut(&logs.join("1_Player_owner_last.log")).unwrap();
        let locked = allowed(5);
        drop(held);
        let his = runs("1_Player_owner_last.log", "joining\r\n");
        let early = allowed(5);
        drop((his, other));
        fs::remove_dir_all(logs).unwrap();
        assert_eq!([locked, early], [false; 2], "same account admitted with blocked or early log");
    }

    /// Red when a closed stub or exited tester log in the 17 s window refuses test players for hours beside the owner's game.
    #[test]
    fn closed_logs_do_not_block_testers_beside_owner() {
        let _turn = my_turn();
        let root = log::roblox();
        assert!(root.starts_with(std::env::temp_dir()));
        let logs = root.join("logs");
        let _ = fs::remove_dir_all(&logs);
        fs::create_dir_all(&logs).unwrap();
        // Owner's live client holds its log open for writing for the duration of his game.
        let mut his = fs::File::create(logs.join("1_Player_owner_last.log")).unwrap();
        his.write_all(b"userid:99\r\n").unwrap();
        his.flush().unwrap();
        // A link handoff or crashed start left a closed log without a userid in the same window.
        let stub = logs.join("2_Player_handoff_last.log");
        fs::write(&stub, "SingleInstanceGuard\r\n").unwrap();
        let with_stub = beside(&of(200), &log::accounts(0)).is_ok();
        fs::remove_file(&stub).unwrap();
        // A test player started within 15 s of the owner's game, logged its own userid, and closed.
        let exited = logs.join("3_Player_tester_last.log");
        fs::write(&exited, "userid:200\r\n").unwrap();
        let with_exited_tester = beside(&of(200), &log::accounts(0)).is_ok();
        fs::remove_file(&exited).unwrap();
        drop(his);
        // Owner's idle tray app holds its log open; a crashed test player's closed log from 1 s earlier had no disconnect.
        let mut tray = fs::File::create(logs.join("4_Player_tray_last.log")).unwrap();
        tray.write_all(log::tests::now_row("FLog::Output", "idle").as_bytes()).unwrap();
        tray.flush().unwrap();
        let crashed = logs.join("5_Player_crashed_last.log");
        fs::write(
            &crashed,
            log::tests::now_row("FLog::Output", "! Joining game 'j' place 9 at 1.1.1.1"),
        )
        .unwrap();
        let tray_idle = log::in_game(0);
        drop(tray);
        fs::remove_dir_all(logs).unwrap();
        assert!(with_stub, "a closed nameless handoff log refused every tester beside his game");
        assert!(with_exited_tester, "an exited tester's closed log refused that tester for hours");
        assert_eq!(tray_idle, Some(false), "a crashed client's closed log hid his idle tray app");
    }

    /// Red when a player stays slow while a call plays, whoever of the two comes first.
    #[test]
    fn slow_only_at_rest() {
        let all = std::env::temp_dir().join(format!("live-calm-{}", std::process::id()));
        let home = Home { all: all.clone(), player: Some(u64::from(std::process::id()) << 37) };
        fs::create_dir_all(home.path("now.json").parent().unwrap()).unwrap();
        let group = Group::make(&home.desk()).unwrap();
        let slow_after = |quiet| {
            rest(&group, quiet);
            group.is_slow()
        };
        assert!(!slow_after(2) && slow_after(3));
        awake(&home);
        assert!(!group.is_slow());
        assert!(slow_after(4) && !slow_after(0), "a call came right after our look");
        fs::remove_dir_all(&all).unwrap();
    }

    #[test]
    fn room_for_one_more() {
        assert!(room(0) == 3 << 30 && room(2) == 6 << 30);
    }

    /// Only looks: who has Roblox open on this PC now? `cargo test --release who_plays -- --ignored --nocapture`
    #[test]
    #[ignore]
    fn who_plays() {
        for (pid, what) in others(&Home::new(None).unwrap()).unwrap() {
            let age = win::age(pid).unwrap_or(0);
            println!("{pid}: {} s old, {what:?}, on {:?}", age / 1000, log::accounts(age));
        }
    }

    /// Red when an account that the owner has ruled out can play.
    #[test]
    fn never_these() {
        let all = std::env::temp_dir().join(format!("live-mine-{}", std::process::id()));
        let home = Home { all: all.clone(), player: None };
        assert!(home.of(Some(5)).is_ok(), "no config, no rule");
        fs::write(home.shared("config.json"), r#"{"mine": [5, 6]}"#).unwrap();
        for id in [5, 6] {
            assert!(matches!(home.of(Some(id)), Err(No(Verdict::Bad, _))));
        }
        assert!(home.of(Some(7)).is_ok());
        for id in [5, 7] {
            fs::create_dir_all(home.all.join(format!("players/{id}/browser"))).unwrap();
        }
        let ids = |all: Vec<Home>| all.iter().map(|h| h.player.unwrap()).collect::<Vec<_>>();
        assert_eq!(ids(home.testers()), [7]);
        assert!(
            ids(home.everybody()).contains(&5),
            "he was on before he was ruled out: `stop` finds him"
        );
        for broken in [r#"{"mine": "5"}"#, r#"{"mine": [5"#, r#"{"mine": null}"#, "[]"] {
            fs::write(home.shared("config.json"), broken).unwrap();
            assert!(home.of(Some(7)).is_err() && home.testers().is_empty(), "{broken}");
        }
        fs::remove_dir_all(all).unwrap();
    }

    /// Red when the end of an old start counts for a new one, or when what is over can come back.
    #[test]
    fn what_is_over_stays_so() {
        let all = std::env::temp_dir().join(format!("live-over-{}", std::process::id()));
        let home = Home { all: all.clone(), player: Some(5) };
        fs::create_dir_all(home.path("")).unwrap();
        let on = Now { token: "BBBBBBBB".into(), last: now(), ..Now::default() };
        home.save("now.json", &on).unwrap();
        home.end("AAAAAAAA", "an old one".into()).unwrap();
        assert!(home.goes("BBBBBBBB").is_ok() && home.wants().is_some());
        // A start that comes late must not open the game before this one, also when nobody says any more that it is over
        let late = may(&home, "CCCCCCCC").err().unwrap();
        assert!(late.1.contains("another game"), "{}", late.1);
        forget(&home).unwrap();
        home.save("now.json", &on).unwrap(); // a call that was just writing down its job
        assert!(home.goes("BBBBBBBB").is_err() && home.wants().is_none());
        // A late failure goes through play() after the newer stop, not just before it.
        home.end("CCCCCCCC", late).unwrap();
        assert!(home.wants().is_none(), "the late failure erased the stop of B");
        fs::remove_dir_all(&all).unwrap();
    }

    /// Red when a transient sharing lock on `now.json` (< 1 s, like a scanner or concurrent save) makes `Home::end` fail immediately instead of retrying.
    #[test]
    fn end_retries_transient_lock_on_now() {
        let all = std::env::temp_dir().join(format!("live-pin-retry-{}", std::process::id()));
        let home = Home { all: all.clone(), player: Some(908) };
        fs::create_dir_all(home.path("")).unwrap();
        let on = Now { token: "AAAAAAAA".into(), last: now(), ..Now::default() };
        home.save("now.json", &on).unwrap();
        let held = win::shut(&home.path("now.json")).unwrap();
        let res = std::thread::scope(|s| {
            s.spawn(|| {
                sleep(Duration::from_millis(120));
                drop(held);
            });
            home.end("AAAAAAAA", "failed to start".into())
        });
        let still_wants = home.wants().is_some();
        fs::remove_dir_all(&all).unwrap();
        assert!(res.is_ok(), "Home::end failed on a 120 ms transient lock: {res:?}");
        assert!(!still_wants, "dropped end left a failed start eligible to re-launch");
    }

    #[test]
    fn a_locked_end_cannot_restart_a_player() {
        let all = std::env::temp_dir().join(format!("live-end-{}", std::process::id()));
        let home = Home { all: all.clone(), player: Some(907) };
        fs::create_dir_all(home.path("")).unwrap();
        let on = Now { token: "AAAAAAAA".into(), last: now(), ..Now::default() };
        home.save("now.json", &on).unwrap();
        // A stop wrote the end and was killed before it could mark the call done.
        forget(&home).unwrap();
        assert!(home.wants().is_none());
        let held = win::shut(&home.path("over.json")).unwrap();
        let restart = home.wants().is_some();
        let allowed = home.goes(&on.token).is_ok();
        let known = home.now().is_ok();
        drop(held);
        assert!(home.wants().is_none());
        fs::remove_dir_all(all).unwrap();
        assert_eq!([restart, allowed, known], [false; 3], "host restart, allowed, known");
    }

    /// Red when toggling `guard` off and on again while Roblox's lock is held lets a second waiting host run alongside the first.
    #[test]
    fn one_waiting_host_across_guard_toggle() {
        let _turn = my_turn();
        let all = std::env::temp_dir().join(format!("live-toggle-{}", std::process::id()));
        let home = Home { all: all.clone(), player: None };
        fs::create_dir_all(&all).unwrap();
        let mark = home.shared("guard");
        fs::write(&mark, "").unwrap();
        let names = win::take_names(&NAMES).unwrap();
        let second_done = std::sync::atomic::AtomicBool::new(false);
        std::thread::scope(|s| {
            let first = s.spawn(|| host(&home));
            // Wait until first host enters the waiting loop (~2 s for `soon(100, 20, names)`)
            sleep(Duration::from_millis(2400));
            // Owner flips guard off -> on again while Roblox is still open
            fs::remove_file(&mark).unwrap();
            fs::write(&mark, "").unwrap();
            let second = s.spawn(|| {
                host(&home);
                second_done.store(true, std::sync::atomic::Ordering::SeqCst);
            });
            // Second host must see the first one waiting and exit right after its ~2 s check, not stay looping
            let exited = win::soon(35, 100, || {
                second_done.load(std::sync::atomic::Ordering::SeqCst).then_some(())
            })
            .is_some();
            fs::remove_file(&mark).unwrap();
            drop(names);
            second.join().unwrap();
            first.join().unwrap();
            assert!(
                exited,
                "a second waiting host stayed alive alongside the first after guard toggle"
            );
        });
        fs::remove_dir_all(&all).unwrap();
    }

    /// Red when `guard off` reports `"off"` while a waiting host still holds `host.lock`, so `install.sh` re-enables guard and keeps the old host.
    #[test]
    fn guard_off_waits_for_a_waiting_host() {
        let _turn = my_turn();
        let all = std::env::temp_dir().join(format!("live-waitoff-{}", std::process::id()));
        let home =
            Home { all: all.clone(), player: Some((u64::from(std::process::id()) << 36) + 1) };
        fs::create_dir_all(home.path("")).unwrap();
        let mark = home.shared("guard");
        fs::write(&mark, "").unwrap();
        let names = win::take_names(&NAMES).unwrap();
        std::thread::scope(|s| {
            let old = s.spawn(|| host(&home));
            // Wait until old host holds host.lock (waiting state while owner's Roblox holds NAMES).
            assert!(
                win::soon(400, 10, || win::lock(&home.shared("host.lock")).is_none().then_some(()))
                    .is_some()
            );
            let waiting = guards(&home); // looked at below: a red line up here would leave the host running, and the test with it
            // No other host comes for a call now: this one must tell it why it can not play
            let on = Now { token: "AAAAAAAA".into(), last: now(), ..Now::default() };
            home.save("now.json", &on).unwrap();
            let no = win::soon(250, 20, || home.goes("AAAAAAAA").err());
            // `rbx guard off` deletes the mark file; `install.sh` polls `guards(&home)` for `(false, false)`.
            fs::remove_file(&mark).unwrap();
            let reported_off_while_alive =
                guards(&home) == (false, false) && win::lock(&home.shared("host.lock")).is_none();
            // Wait until `guards(&home)` reports off, then re-enable guard like `install.sh`'s EXIT trap.
            assert!(
                win::soon(400, 10, || (guards(&home) == (false, false)).then_some(())).is_some()
            );
            fs::write(&mark, "").unwrap();
            let old_still_held_lock = win::lock(&home.shared("host.lock")).is_none();
            fs::remove_file(&mark).unwrap();
            drop(names);
            old.join().unwrap();
            assert_eq!(waiting, (true, false), "guard must be waiting");
            assert!(no.is_some_and(|no| no.1.contains("before this tool")), "the call waits");
            assert!(
                !reported_off_while_alive && !old_still_held_lock,
                "guards() reported off while waiting host still held host.lock (early_off={reported_off_while_alive}, old_survived={old_still_held_lock})"
            );
        });
        fs::remove_dir_all(&all).unwrap();
    }
}
