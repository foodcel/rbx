//! `rbx`: plays your own published game in the real Roblox app, out of sight. The commands of PAGE.md; docs/DESIGN.md says how it works.
//! The first word of an answer and the exit code say the same: OK 0, FAIL 1, BAD 2, WAIT 3, BUSY 4, BROKEN 5, TICKET 6.

mod answer;
mod app;
mod cloud;
mod job;
mod link;
mod log;
mod login;
mod luau;
mod pack;
mod play;
mod wall;
mod win;

use answer::{Answer, Ended, No, Verdict, bad, busy};
use app::{Home, Now, State};
use cloud::Cloud;
use job::Kind;
use log::{Log, now as clock};
use serde_json::json;
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io::{IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::{Duration, Instant};

const PAGE: &str = include_str!("../PAGE.md");
/// An agent's shell ends a call after a minute or two.
const CALL: Duration = Duration::from_secs(50);

fn main() -> ExitCode {
    let began = Instant::now();
    win::real_pixels();
    let mut args: Vec<String> = std::env::args().skip(1).collect();
    let all = args.len();
    args.retain(|a| a != "--json");
    let as_json = args.len() < all;
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    if args.is_empty() {
        print(PAGE);
        return ExitCode::SUCCESS;
    }
    let (mut home, named, args) = match Home::new(None).and_then(|own| who(own, args)) {
        Ok(who) => who,
        Err(no) => return show(&no.into(), "answer.json".as_ref(), as_json),
    };
    let end = began + CALL;
    let done = match args[..] {
        ["_host"] => {
            app::host(&home);
            return ExitCode::SUCCESS;
        }
        ["accounts"] => return accounts(&home, as_json),
        ["guard"] => return guard(&home, None, as_json),
        ["guard", "on"] => return guard(&home, Some(true), as_json),
        ["guard", "off"] => return guard(&home, Some(false), as_json),
        ["log"] => log(&home, false),
        ["log", "all"] => log(&home, true),
        ["wait"] => wait(&home, end),
        ["shot"] => shot(&home, None),
        ["shot", to] => shot(&home, Some(to.into())),
        ["window", on @ ("on" | "off")] => {
            if let Err(e) = app::set_window(&home, on == "on") {
                return show(&Answer::from(No::from(e)), "answer.json".as_ref(), as_json);
            }
            if as_json {
                return guard(&home, None, true);
            }
            let how = if on == "on" { "in a window" } else { "hidden" };
            Ok(Answer::short(
                Verdict::Ok,
                format!("test players open {how} from the next start on"),
            ))
        }
        ["join", link] => join(&mut home, named, link),
        ["login"] => login(&home),
        ["stop"] => stop(&home, named),
        ["stop", "all"] => stop_all(&home),
        // Kit's page calls it so, for the game behind one of its pictures
        ["stop", job] if job.starts_with('j') => match wall::whose(&home, job) {
            Some(his) => {
                home = his;
                stop(&home, false)
            }
            None => Ok(Answer::short(Verdict::Ok, "no game was open")),
        },
        ["publish", from, place] => {
            place_of(place).and_then(|p| publish(&home, from, p, true, end)).map(|up| up.1)
        }
        ["pack", from, to] => pack_file(from, to),
        [word, ..] if COMMANDS.contains(&word) => {
            Err(bad(format!("`rbx {word}` takes something else. `rbx` alone shows the page")))
        }
        ["do", ref rest @ ..] => play_job(&mut home, named, rest, end), // the old name of the one call
        _ => play_job(&mut home, named, &args, end),
    };
    let mut answer = done.unwrap_or_else(Answer::from);
    answer.player = home.player;
    if answer.verdict == Verdict::Ticket && !named && home.testers().iter().any(login::may_play) {
        answer.verdict = Verdict::Wait;
        answer.why += ". Make the same call again: another test player takes it";
    }
    if named && let Some(id) = home.player {
        answer.why = as_him(&answer.why, id);
    }
    show(&answer, &home.path("answer.json"), as_json)
}

const WHICH_PLACE: &str = "which place? Without its number a call goes on in an open game only, and puts no build up. Right: rbx <placeId> [build.rbxl] [job]";
const NEVER_OPEN: &str = "no game was open here yet: a job opens one";

type Done = Result<Answer, No>;

/// Every other first word belongs to a job.
const COMMANDS: [&str; 12] = [
    "wait", "log", "shot", "stop", "publish", "pack", "guard", "accounts", "login", "join",
    "window", "_host",
];

/// Whose call it is, and whether it says so. `--as 2` is the second tester account, `--as 5551234` the one with this number. Without it, it is
/// about the player whose last game was called from this folder. A job may take another one, see `play_job`.
fn who(own: Home, mut args: Vec<&str>) -> Result<(Home, bool, Vec<&str>), No> {
    if args.first() != Some(&"--as") {
        if !matches!(args[..], ["stop"] | ["wait" | "log" | "shot", ..]) {
            return Ok((own, false, args));
        }
        // One that is ruled out by now can still be stopped, nothing else
        let of = if args == ["stop"] {
            own.everybody()
        } else {
            own.mine()?;
            own.testers()
        };
        return match last_here(of, None, "")? {
            Some((his, _)) => Ok((his, false, args)),
            None if args == ["stop"] => Err(No(Verdict::Ok, "no game was open".into())),
            None => Err(bad(NEVER_OPEN)),
        };
    }
    let testers = own.testers();
    let id = args.get(1).copied().unwrap_or_default();
    let id = match id.parse::<u64>() {
        Ok(n) if (1..=testers.len() as u64).contains(&n) => testers[n as usize - 1].player,
        Ok(n) if n > 99 => Some(n),
        _ => {
            let all = testers.iter().zip(1..);
            let all: Vec<_> = all.map(|(h, n)| format!("{n} is {}", h.player.unwrap())).collect();
            return Err(bad(format!("`--as {id}`: the test players are {}", all.join(", "))));
        }
    };
    args.drain(..2);
    if args.is_empty() {
        return Err(bad("`--as` stands in front of a call: rbx --as 1 <placeId> [job]"));
    }
    Ok((Home::new(id)?, true, args))
}

/// The place a game is in now, behind a teleport. A job that is not over keeps the one it was sent to.
fn at_place(now: &Now) -> u64 {
    if now.done { state(now).1.unwrap_or(now.place) } else { now.place }
}

/// The game was opened in this place, or a teleport has led it there. Whoever names it means the player as he stands, in either.
fn is_in(now: &Now, place: u64) -> bool {
    [now.place, now.first].contains(&place) || state(now).1 == Some(place)
}

/// The last game that one of these has called from this folder, and whose it is. First of all the one whose open job is this `text`: the same
/// call goes on with it, whoever else was called since. If two have the same one, it is that of the call that named nobody, as this one.
fn last_here(of: Vec<Home>, place: Option<u64>, text: &str) -> Result<Option<(Home, Now)>, String> {
    let here = std::env::current_dir().map_err(|e| e.to_string())?;
    let mut games = vec![];
    for one in of {
        // Where the owner has sent an account is no game of a folder: only `--as` means it
        if let Some(n) = one.last()?.filter(|n| n.to.is_none())
            && n.cwd == here
            && place.is_none_or(|p| is_in(&n, p))
        {
            let same = n.is_same(n.place, text, &here);
            let rank = (same, same && n.free, one.ended(&n.token)?.is_none(), n.last);
            games.push((rank, one, n));
        }
    }
    Ok(games.into_iter().max_by_key(|g| g.0).map(|(_, h, n)| (h, n)))
}

/// A player with no game and no call at work, and the turn to be his.
fn free(home: &Home) -> Result<(Home, std::fs::File), No> {
    let (mut there, out): (Vec<Home>, Vec<Home>) =
        home.testers().into_iter().partition(login::may_play);
    if there.is_empty() {
        if let Some(one) = out.iter().find(|h| login::needs_age(h)) {
            let why = format!("nothing ran, no test player is left: {}", login::age(one));
            return Err(No(Verdict::Ticket, why));
        }
        let id =
            out.first().and_then(|h| h.player).map_or(String::new(), |id| format!("--as {id} "));
        let why = format!(
            "nothing ran: no test player is signed in. The owner has to do that once: rbx {id}login"
        );
        return Err(No(Verdict::Ticket, why));
    }
    let all = there.len();
    let here = std::env::current_dir().unwrap_or_default();
    let unread = |h: &Home| open_job(h, None).ok().flatten().filter(|n| n.cwd != here);
    there.sort_by_key(|h| unread(h).is_some()); // and is the last to be taken from then on
    let turn = |h: Home| {
        let turn = win::lock(&h.path("do.lock"))
            .filter(|_| h.wants().is_none() && !h.is_on() && !unread(&h).is_some_and(reserved))?;
        Some((h, turn))
    };
    there.into_iter().find_map(turn).ok_or_else(|| {
        let why = format!("nothing ran: all {all} test players are busy. Try later, or end your game with --@ stop");
        busy(why)
    })
}

/// The commands that an answer names, as this player's: `rbx stop` alone would mean the last game of this folder.
fn as_him(why: &str, id: u64) -> String {
    let own = why.replace("`rbx ", &format!("`rbx --as {id} "));
    ["stop all", "guard", "--as"].iter().fold(own, |own, word| {
        own.replace(&format!("`rbx --as {id} {word}"), &format!("`rbx {word}"))
    })
}

/// Whoever reads may have gone already (`| head -1`): that is no error.
fn print(text: &str) {
    let mut out = std::io::stdout().lock();
    let _ = out.write_all(text.as_bytes()).and_then(|()| out.flush());
}

fn show(answer: &Answer, whole: &Path, as_json: bool) -> ExitCode {
    print(&if as_json { format!("{}\n", json!(answer)) } else { answer.text(whole) });
    ExitCode::from(answer.verdict as u8)
}

fn lock(home: &Home) -> Result<std::fs::File, No> {
    let why = "another call of `rbx` is at work in the game: try later";
    win::lock_soon(&home.path("do.lock")).ok_or(busy(why))
}

fn place_of(text: &str) -> Result<u64, No> {
    let place = text.parse().ok().filter(|n| *n > 0);
    place.ok_or_else(|| bad(format!("`{text}` is no number of a place")))
}

/// The one call: puts the build up if one is named and it is not up yet, opens the game if it is not open, and plays. The same call once more
/// goes on with a job that is not over, so nobody has to know a second one. `named`: the call says who plays. If not, it is the player who has
/// a game open for this folder, or else one who is free; then `home` is his from there on.
fn play_job(home: &mut Home, named: bool, args: &[&str], end: Instant) -> Done {
    let is = |a: &str, end: &str| a.to_lowercase().ends_with(end) && !a.contains("--@");
    let (places, rest): (Vec<&str>, Vec<&str>) =
        args.iter().partition(|a| a.parse::<u64>().is_ok());
    let (builds, rest): (Vec<&str>, Vec<&str>) = rest.iter().partition(|a| is(a, ".rbxl"));
    if places.len() > 1 || builds.len() > 1 {
        return Err(bad("a call has one place and one build"));
    }
    if let Some(xml) = rest.iter().find(|a| is(a, ".rbxlx")) {
        return Err(bad(format!("{xml}: save it as .rbxl, this form can not be put up")));
    }
    let build = builds.first().copied();
    let place = places.first().map(|p| place_of(p)).transpose()?;
    let (cwd, nobody) = (std::env::current_dir().map_err(|e| bad(e.to_string()))?, !named);
    let game = |text: &str| -> Result<Option<(Home, Now)>, No> {
        if !named {
            return Ok(last_here(home.testers(), place, text)?);
        }
        // Without a place it is this folder's last game with him: a call from another one can have taken him since
        let here = home.last()?.filter(|n| place.map_or(n.cwd == cwd, |p| is_in(n, p)));
        Ok(here.map(|n| (home.clone(), n)))
    };
    let waits = game("")?.is_some_and(|(_, n)| !n.done);
    let text = text_of(&rest, waits || build.is_some()).map_err(bad)?;
    // Chosen when the text is there: that can take long, and it says which job is meant
    let last = game(&text)?;
    let on = last.as_ref().filter(|(h, n)| !n.done || h.goes(&n.token).is_ok() && h.is_on());
    // Only an open game needs no number, as the page says. The one before it can have been in another place, or on another folder's build by now.
    // And a build never guesses where it goes: it could take the place of another game
    let place = place.or(on.filter(|_| build.is_none()).map(|(_, n)| at_place(n)));
    if place.is_none() && build.is_some() {
        return Err(bad(WHICH_PLACE));
    }
    let runs = on.is_some_and(|(_, n)| !n.done && Some(n.place) == place && n.cwd == cwd);
    let named = named || on.is_some();
    if let Some((his, _)) = on {
        *home = his.clone();
    }
    // Refused when no call was at work any more: that is the answer to this one, and the next one takes another player
    if let Some((his, n)) = on
        && runs
        && n.text == text
        && login::needs_age(his)
        && his.goes(&n.token).is_err()
    {
        return wait(home, end);
    }
    // The turn to upload can take long to come. An answer of another job would look like one of this
    let still = |one: Option<&(Home, Now)>| {
        if let Some((his, was)) = one
            && his.last()?.is_none_or(|n| (&n.token, n.call) != (&was.token, was.call))
        {
            return Err(busy("this player has got another job meanwhile. Call again"));
        }
        Ok(())
    };
    if text.trim().is_empty() && (runs || build.is_some()) {
        let place = place.ok_or(bad(WHICH_PLACE))?;
        let up = build.map(|b| publish(home, b, place, false, end)).transpose()?;
        still(on)?;
        // Never the last answer of a job that is over: an empty file is no job that went well
        let runs = runs && open_job(home, up.as_ref().map(|up| up.0))?.is_some(); // a new build has closed it
        return up.filter(|_| !runs).map_or_else(|| wait(home, end), |up| Ok(up.1));
    }
    // All that can be wrong with the job is said before anything is opened
    let parts = job::read(&text).map_err(bad)?;
    // Alone, each of these three asks nothing of the game: no message goes to it, none is opened for it, and a job of it may run
    if let ([part], None) = (&parts[..], build) {
        match (&part.kind, &last) {
            // Of this folder's last game, never of one that somebody else has open
            (Kind::Stop, Some((his, _))) => {
                *home = his.clone();
                return stop(home, false);
            }
            (Kind::Stop, None) => return Ok(Answer::short(Verdict::Ok, "no game was open")),
            (Kind::Log { all }, _) => {
                *home = last.as_ref().ok_or(bad(NEVER_OPEN))?.0.clone();
                return log(home, *all);
            }
            // The same call once more goes on with the job that it was, see below
            (Kind::Shot { of, to, .. }, Some((his, now)))
                if of.is_empty()
                    && !part.measure
                    && on.is_some()
                    && his.is_on()
                    && !now.is_same(now.place, &text, &cwd)
                    && state(now).0 == State::Ours =>
            {
                return shot(home, to.clone());
            }
            _ => {}
        }
    }
    let place = place.ok_or(bad(WHICH_PLACE))?;
    let packed = play::packed(&parts).map_err(bad)?;
    let longest = format!("{}|12345678|4294967295", "0".repeat(36));
    cloud::pieces(&longest, &packed).map_err(bad)?;
    // Its own answer comes before the turn to upload: another build can be up by now, and to put this one up again would end the job. And after
    // it, too: the same call, made twice, may have begun it meanwhile. Until a player is chosen, home still points to the app's own account
    let made_of = |b| std::fs::read(b).map(|b| pack::made_of(&b));
    let mine = || {
        let open = open_job(home, None)?.filter(|n| named && n.is_same(place, &text, &cwd));
        Ok::<_, No>(
            open.is_some_and(|n| build.is_none_or(|b| made_of(b).is_ok_and(|m| m == n.made_of))),
        )
    };
    if mine()? {
        return wait(home, end);
    }
    if wall::paused(home) {
        return Err(busy(
            "nothing ran: the owner has paused the test players in kit's window. Go on with other work until they are let go",
        ));
    }
    let made_of = build.map(|b| publish(home, b, place, false, end)).transpose()?.map(|up| up.0);
    // Only a game that is open in this place already goes on where it is
    if !named || home.now()?.is_none_or(|n| !is_in(&n, place)) {
        new_server(home, place, end)?;
    }
    still(on)?;
    if mine()? {
        return wait(home, end);
    }

    let _one = if named {
        lock(home)?
    } else {
        let (his, turn) = free(home)?;
        *home = his;
        turn
    };
    if !home.is_on() {
        app::settled(home, end);
    }
    win::enter(&home.screen())?; // from here on this call sees the player's desktop, and nothing of the owner's
    let cloud = Cloud::new(home).map_err(bad)?;
    let began = clock();
    let shown = app::in_window(home);
    let new =
        || Now { token: token(), place, first: place, opened: clock(), shown, ..Now::default() };
    let before = goes_on(home, place, !places.is_empty())?;
    // Another folder's, and nobody came back for its answer within two minutes: this one takes its place
    if let Some(old) = home.last()?.filter(|n| !n.done && n.to.is_none()) {
        let never = No(Verdict::Wait, "nobody has fetched its answer".into());
        let why = home.ended(&old.token)?.filter(|_| old.sent.is_none()).unwrap_or(never);
        wall::note(home, &old, &why.into());
    }
    let before = before.unwrap_or_else(new);
    let mut now = Now {
        call: before.call + 1,
        last: began,
        text,
        cwd,
        chat: wall::chat(),
        made_of: made_of.unwrap_or(0),
        free: nobody,
        began,
        sent: None,
        tries: 0,
        seen: Default::default(),
        done: false,
        ..before
    };
    // This opens the game, too: the host reads it
    home.save("now.json", &now)?;
    win::enter(&home.screen())?; // a new game can be on another one, as his switch stands now
    app::awake(home);
    Ok(play::go_on(home, &cloud, &mut now, end))
}

/// The log can hold an unread answer even after the game closed. A named build has to match even in an open game:
/// a job could have started in an old server while the new build went up.
fn open_job(home: &Home, made_of: Option<u64>) -> Result<Option<Now>, String> {
    let same = |n: &Now| made_of.is_none_or(|m| m == n.made_of);
    let open = |n: &Now| !n.done && same(n) && (n.sent.is_some() || home.goes(&n.token).is_ok());
    Ok(home.last()?.filter(open))
}

/// Another folder has two minutes to collect its answer, even after its player has stopped.
fn reserved(job: Now) -> bool {
    clock().abs_diff(job.last) < 120_000
}

/// The game that is on, if this job can go on in it. If not, it is closed for a new one, which only a call that names its place can have.
fn goes_on(home: &Home, place: u64, named: bool) -> Result<Option<Now>, No> {
    let anew = || {
        if !named {
            return Err(bad(WHICH_PLACE)); // the answer of the job that was in it can still be read
        }
        let here = std::env::current_dir().map_err(|e| e.to_string())?;
        if open_job(home, None)?.filter(|n| n.cwd != here).is_some_and(reserved) {
            return Err(busy("another folder has an unread answer. Try again in two minutes"));
        }
        app::close(home)?;
        Ok(None)
    };
    let Some(now) = home.now()? else { return anew() };
    if now.to.is_some() && home.is_on() {
        return Err(busy(
            "this account is in a game by `join`: no job runs there, only `shot`, `log` and `stop`. For a job take another test player",
        ));
    }
    let state = state(&now).0;
    // Without its host the game has ended, or ends right now
    let runs = home.is_on() && state != State::Lost;
    let runs = runs && (now.log.is_none() || home.window().is_some());
    if !now.done && (runs || home.wants().is_some()) {
        return Err(bad(
            "nothing ran: another job is not over. `rbx <placeId>` alone goes on with it, `rbx stop` ends it",
        ));
    }
    if runs && now.log.is_some() && is_in(&now, place) {
        // After a teleport, retries and place-specific calls belong to the place this job named.
        return Ok(Some(Now { place, ..now }));
    }
    anew()
}

/// Is our game on, and the place it is in.
fn state(now: &Now) -> (State, Option<u64>) {
    let log = now.log.as_ref().and_then(|p| Log::from(p, now.start).ok());
    let game = log.and_then(|mut l| {
        l.more();
        l.game
    });
    let state = app::state(game.as_ref(), now, clock());
    (state, game.and_then(|g| g.hello).map(|h| h.place))
}

/// 8 letters and digits, new for each start.
fn token() -> String {
    const SIGNS: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnopqrstuvwxyz23456789";
    let mut left = RandomState::new().build_hasher().finish();
    let sign = |_| {
        let sign = SIGNS[(left % SIGNS.len() as u64) as usize];
        left /= SIGNS.len() as u64;
        sign as char
    };
    (0..8).map(sign).collect()
}

/// The job's text: the call itself, a file, or standard input. `may_lack`: the call says enough without one.
fn text_of(args: &[&str], may_lack: bool) -> Result<String, String> {
    match args {
        [] if std::io::stdin().is_terminal() && may_lack => Ok(String::new()),
        [] if std::io::stdin().is_terminal() => {
            Err("the job is missing: standard input, a file, or in quotes like '--@ shot'".into())
        }
        [] => {
            // Some shells leave it open and never write: a call must not hang there for ever
            let (send, come) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let mut bytes = Vec::new();
                send.send(std::io::stdin().read_to_end(&mut bytes).map(|_| bytes))
            });
            let bytes = match come.recv_timeout(Duration::from_secs(if may_lack { 2 } else { 10 }))
            {
                Err(_) if may_lack => return Ok(String::new()),
                Err(_) => return Err("no text came through standard input within 10 s".into()),
                Ok(bytes) => bytes,
            };
            words(bytes.map_err(|e| format!("standard input: {e}"))?)
        }
        [one] if Path::new(one).is_file() => {
            words(std::fs::read(one).map_err(|e| format!("{one}: {e}"))?)
        }
        [one] if one.contains("--@") || one.contains(char::is_whitespace) => Ok(one.to_string()),
        [one] => {
            Err(format!("`{one}` is no file here, and no command. `rbx` alone shows the page"))
        }
        [a, b, ..] => {
            Err(format!("two texts: {a:?} and {b:?}. Put the job into quotes or into a file"))
        }
    }
}

/// PowerShell writes UTF-16 and a mark in front.
fn words(bytes: Vec<u8>) -> Result<String, String> {
    let text = match bytes.strip_prefix(&[0xff, 0xfe]) {
        Some(wide) => String::from_utf16le(wide).ok(),
        None => String::from_utf8(bytes).ok(),
    };
    let text = text.ok_or("the text is neither UTF-8 nor UTF-16")?;
    Ok(text.trim_start_matches('\u{feff}').into())
}

fn wait(home: &Home, end: Instant) -> Done {
    win::enter(&home.screen())?;
    let _one = lock(home)?;
    let none = || bad("there is no job to wait for");
    let mut now = home.last()?.filter(|n| n.to.is_none()).ok_or_else(none)?;
    if now.done {
        return home.load("answer.json").ok_or_else(none);
    }
    let cloud = Cloud::new(home)?;
    now.last = clock();
    home.save("now.json", &now)?;
    Ok(play::go_on(home, &cloud, &mut now, end))
}

fn shot(home: &Home, to: Option<PathBuf>) -> Done {
    if home.now()?.is_none() {
        return Err(bad("no game is open: a job opens one"));
    }
    win::enter(&home.screen())?;
    let (said, file) = play::shot(home, to)?;
    // The game stays open 10 minutes after the last call. While a job is followed, that call says so itself
    if let Some(_one) = win::lock(&home.path("do.lock"))
        && let Some(mut now) = home.last()?
    {
        now.last = clock();
        let _ = home.save("now.json", &now);
    }
    let mut answer = Answer::short(Verdict::Ok, format!("{} {said}", file.display()));
    answer.pictures.push(file);
    Ok(answer)
}

/// `any`: whatever this player has. Else only the game that he has now: another folder's call can hold his lock, and get him for a new one.
fn stop(home: &Home, any: bool) -> Done {
    let last = home.last()?;
    let on = home.is_on() || home.now()?.is_some();
    let end = Instant::now() + Duration::from_secs(30);
    // A call that follows a job, or waits for its game, sees that it is over and lets go. It may just be asking for a new one, so once more each time
    let new = |n: Now| last.as_ref().is_none_or(|l| l.token != n.token);
    let taken = || Ok::<_, String>(!any && home.last()?.is_some_and(new));
    let _one = loop {
        if taken()? {
            break None;
        }
        let _ = app::forget(home); // close retries under the lock and reports errors
        match lock(home) {
            Ok(one) => break Some(one),
            Err(no) if Instant::now() > end => return Err(no),
            Err(_) => {}
        }
    };
    if _one.is_some() && !taken()? {
        app::close(home)?;
    }
    Ok(Answer::short(Verdict::Ok, if on { "the game is closed" } else { "no game was open" }))
}

/// `rbx --as ID join LINK`: the owner or an agent sends an account into a game, his own or anybody's. No job runs there, and it stays until he ends it.
fn join(home: &mut Home, named: bool, link: &str) -> Done {
    let to = link::read(link).map_err(bad)?;
    let _one = if named {
        lock(home)?
    } else {
        let (his, turn) = free(home)?;
        *home = his;
        turn
    };
    if home.is_on() || home.wants().is_some() {
        return Err(busy("nothing ran: this account is in a game. `rbx stop` ends that"));
    }
    let cwd = std::env::current_dir().map_err(|e| e.to_string())?;
    if open_job(home, None)?.filter(|n| n.cwd != cwd).is_some_and(reserved) {
        return Err(busy("another folder has an unread answer. Try again in two minutes"));
    }
    let end = Instant::now() + Duration::from_secs(90);
    app::settled(home, end);
    let (at, place) = (clock(), to.place());
    let mut now =
        Now { token: token(), place, first: place, opened: at, last: at, cwd, ..Now::default() };
    (now.to, now.shown, now.chat) = (Some(to), app::in_window(home), wall::chat());
    home.save("now.json", &now)?;
    if let Err(no) = play::joined(home, &mut now, end) {
        app::close(home)?;
        return Err(no);
    }
    let card = home.load::<app::Card>("card.json").unwrap_or_default();
    let [name, game] = [(card.name, "the account"), (card.game, "the game")]
        .map(|(text, else_)| if text.is_empty() { else_.to_string() } else { text });
    Ok(Answer::short(Verdict::Ok, format!("{name} is in {game}")))
}

/// The owner signs a tester account in. Nobody plays with it meanwhile, nor starts to.
fn login(home: &Home) -> Done {
    if login::is_signing(home) {
        return Err(busy("its sign-in window is open already: finish there, then close it"));
    }
    let _one = lock(home)?;
    // Not by the file alone: after a killed host it says for ever that a game is on
    if home.is_on() || home.wants().is_some() {
        return Err(busy("nothing ran: this account plays. `rbx stop` ends that"));
    }
    login::login(home).map(|say| Answer::short(Verdict::Ok, say))
}

fn stop_all(home: &Home) -> Done {
    // Whoever is about to start has no game yet, only a call at work, or a wish that the host has not seen
    let players = home.everybody();
    let needed = |h: &Home| {
        h.is_on()
            || h.now().map_or(true, |n| n.is_some())
            || win::lock(&h.path("do.lock")).is_none()
    };
    // Check in parallel too: a blocked read must not delay another player's stop.
    let done: Vec<Done> = std::thread::scope(|s| {
        let all: Vec<_> =
            players.iter().map(|h| s.spawn(|| needed(h).then(|| stop(h, true)))).collect();
        all.into_iter()
            .filter_map(|one| one.join().unwrap_or(Some(Err("a stop broke off".into()))))
            .collect()
    });
    let count = done.len();
    done.into_iter().try_for_each(|one| one.map(|_| ()))?;
    Ok(Answer::short(Verdict::Ok, format!("{count} players are stopped")))
}

/// A test account, and what it does now.
#[derive(serde::Serialize)]
struct Account {
    id: u64,
    name: Option<String>,
    /// "out" is signed out.
    state: &'static str,
    /// These four only of one that starts or plays. When its game was opened, the folder of its last call, and whether its job goes on.
    game: Option<String>,
    since: Option<u64>,
    folder: Option<PathBuf>,
    works: bool,
    /// The owner has sent it there by a link.
    joined: bool,
    /// Roblox wants an age check of it, which only the owner can do.
    needs_age: bool,
}

/// All that were ever signed in, always in the same order.
fn all_accounts(home: &Home) -> Vec<Account> {
    let mut all = home.everybody();
    all.sort_by_key(|h| h.player);
    let one = |h: &Home| {
        if home.of(h.player).is_err() && !h.is_on() {
            return None; // ruled out by the owner
        }
        let (card, there) = (h.load::<app::Card>("card.json"), h.path("browser").is_dir());
        if card.is_none() && !there && !login::is_signing(h) {
            return None; // a wrong number behind `--as` leaves a folder, too
        }
        let card = card.unwrap_or_default();
        let on = h.now().ok().flatten().filter(|_| h.is_on() || h.wants().is_some());
        let state = match &on {
            Some(n) if n.log.is_some() => "playing",
            Some(_) => "starting",
            None if login::is_signing(h) => "signing in",
            None if !there || login::is_out(h) => "out",
            None => "free",
        };
        let text = |s: String| Some(s).filter(|s| !s.is_empty());
        // In a window he may have left the game that he was sent to, and be in another one
        let there = |n: &Now| {
            let log = n.log.as_ref().and_then(|p| Log::from(p, n.start).ok());
            let game = log.and_then(|mut l| {
                l.more();
                l.game
            });
            game.is_some_and(|g| g.left.is_none() && g.place == n.place)
        };
        let known = on.as_ref().is_none_or(|n| n.to.is_none() || there(n));
        Some(Account {
            id: h.player?,
            name: text(card.name),
            state,
            game: text(card.game).filter(|_| state == "playing" && known),
            since: on.as_ref().map(|n| n.opened),
            works: on.as_ref().is_some_and(|n| !n.done),
            joined: on.as_ref().is_some_and(|n| n.to.is_some()),
            needs_age: login::needs_age(h),
            folder: on.map(|n| n.cwd),
        })
    };
    all.iter().filter_map(one).collect()
}

fn accounts(home: &Home, as_json: bool) -> ExitCode {
    let all = all_accounts(home);
    if as_json {
        let new = login::is_signing(home);
        print(&format!("{}\n", json!({ "verdict": "OK", "signing_in": new, "accounts": all })));
        return ExitCode::SUCCESS;
    }
    let mut text = format!("OK {} test accounts\n", all.len());
    for a in &all {
        let id = a.id;
        let does = match (a.state, &a.folder) {
            ("out", _) => format!("signed out: rbx --as {id} login"),
            (state, Some(from)) => format!(
                "{state} {} for {} min, from {}",
                a.game.as_ref().map_or("a game".into(), |g| format!("{g:?}")),
                a.since.map_or(0, |t| clock().saturating_sub(t) / 60_000),
                from.display()
            ),
            (_, None) if a.needs_age => "needs an age check: only the owner can do it".into(),
            (state, None) => state.into(),
        };
        text += &format!("{id} {}: {does}\n", a.name.as_deref().unwrap_or("(no name yet)"));
    }
    print(&(text + "One more: rbx login\n"));
    ExitCode::SUCCESS
}

/// The switch "Multi-client" of kit's window, and what it does right now.
fn guard(home: &Home, on: Option<bool>, as_json: bool) -> ExitCode {
    if let Some(on) = on {
        if let Err(e) = app::guard(home, on) {
            return show(&Answer::short(Verdict::Broken, e), "answer.json".as_ref(), as_json);
        }
        // It needs a moment to take the lock, or to let it go
        win::soon(25, 100, || (app::guards(home).1 == on).then_some(()));
    }
    let (on, has) = app::guards(home);
    let players: Vec<u64> =
        home.everybody().iter().filter(|h| h.is_on()).filter_map(|h| h.player).collect();
    let (state, say) = match (on, has) {
        (true, true) => ("ready", "whatever the owner opens in Roblox runs beside test players"),
        (true, false) => {
            ("waiting", "his Roblox was open first: once he has closed it, this is ready")
        }
        (false, true) => ("ending", "off; the lock is let go 30 s after the last test player"),
        (false, false) => ("off", "a game that he opens first keeps test players out"),
    };
    print(&if as_json {
        format!(
            "{}\n",
            json!({ "verdict": "OK", "on": on, "state": state, "say": say, "players": players,
                "window": app::in_window(home), "signing_in": login::is_signing(home), "accounts": all_accounts(home) })
        )
    } else {
        format!("OK guard {state}: {say}\n")
    });
    ExitCode::SUCCESS
}

/// What F9 shows of this game, open or closed.
fn log(home: &Home, all: bool) -> Done {
    let now = home.last()?.ok_or(bad("no game was open here yet: a job opens one"))?;
    let (what, value) = ("log".into(), Some(play::told(home, &now, all).map_err(bad)?.say));
    let mut answer = Answer::short(Verdict::Ok, "");
    answer.parts.push(Ended { n: 1, line: 1, what, value, ..Ended::default() });
    Ok(answer)
}

/// `again`: also when this very build is what we put up last.
/// With the answer comes what the build is made of.
fn publish(
    home: &Home,
    from: &str,
    place: u64,
    again: bool,
    end: Instant,
) -> Result<(u64, Answer), No> {
    // Read once: a game that is built anew while another one goes up must not get the number of the one before
    let build = std::fs::read(from).map_err(|e| bad(format!("{from}: {e}")))?;
    let made_of = pack::made_of(&build);
    let up = put_up(home, place, made_of, again, end, || {
        let cloud = Cloud::new(home).map_err(bad)?;
        cloud
            .publish(place, || pack::pack(from.as_ref(), &build))
            .map_err(|e| No(Verdict::Fail, format!("the place was not published: {e}")))
    });
    Ok((made_of, up?))
}

/// Waits until Roblox has ended the server of the build before. Seen on 26 Dec 2026: one that was empty for 12 s took the next player in, after
/// 25 s a new one came.
fn new_server(home: &Home, place: u64, end: Instant) -> Result<(), No> {
    while app::builds(home)?.get(&place).is_some_and(|up| clock().abs_diff(up.old) < 25_000) {
        if Instant::now() > end {
            let why = "the server of the old build goes down. Make the same call again: it goes on";
            return Err(No(Verdict::Wait, why.into()));
        }
        std::thread::sleep(Duration::from_millis(100));
    }
    Ok(())
}

/// `up` gives the new version. One build after the other: who has waited here may find that another player's call has just put his own one up.
fn put_up(
    home: &Home,
    place: u64,
    made_of: u64,
    again: bool,
    end: Instant,
    up: impl FnOnce() -> Result<u64, No>,
) -> Done {
    let _one = loop {
        match win::lock(&home.shared("publish.lock")) {
            Some(one) => break one,
            None if Instant::now() > end => {
                let why = "another build goes up. Make the same call again: it goes on";
                return Err(No(Verdict::Wait, why.into()));
            }
            None => std::thread::sleep(Duration::from_millis(100)),
        }
    };
    if let Some(up) = app::builds(home)?.get(&place).filter(|up| !again && up.made_of == made_of) {
        let why = format!("version {} of {place} is this build already", up.version);
        return Ok(Answer::short(Verdict::Ok, why));
    }
    let by = std::env::current_dir().map_err(|e| e.to_string())?;
    // Who plays in this place has the old build: nobody may be at work in it. Who comes while the new one goes up is told by `other_build`
    let mut on = vec![];
    for player in home.everybody() {
        let here = |n: &Now| is_in(n, place);
        if player.now()?.filter(here).is_none() {
            continue;
        }
        let turn = lock(&player)?;
        // While we waited for the turn, the player may have gone to another place.
        let Some(game) = player.now()?.filter(here) else { continue };
        if game.to.is_some() && player.is_on() {
            let id = player.player.unwrap_or(0);
            return Err(busy(format!(
                "nothing went up: the owner has sent account {id} into this place by a link, and a new build would throw it out. Try again once it has left"
            )));
        }
        // A job between calls keeps its game. Only the caller may give up its own: `--as` can name a player whom another folder has.
        let own = player.player == home.player && game.cwd == by;
        if !own && !game.done && clock().abs_diff(game.last) < 120_000 {
            return Err(busy(
                "nothing went up: another player's job in the old build is not over. Try later",
            ));
        }
        on.push((player, turn));
    }
    let version = up()?;
    // The next game must be this build, not an old server's
    app::note(home, |all| {
        let old = all.get(&place).map_or(0, |up| up.old); // its server is still there, however many builds went up since
        all.insert(place, app::Up { version, made_of, old });
    })?;
    let mut why = format!(
        "version {version} of {place} is up, with the helper in it: put the plain build up before the game is opened to others"
    );
    for (one, _turn) in &on {
        app::close(one)?;
    }
    if !on.is_empty() {
        app::old_server(home, place)?;
        why += ". The old build was open: it is closed";
    }
    Ok(Answer::short(Verdict::Ok, why))
}

fn pack_file(from: &str, to: &str) -> Done {
    if !to.to_lowercase().ends_with(".rbxl") {
        return Err(bad(format!("`{to}`: the copy is a .rbxl file")));
    }
    let real = |p: &str| std::fs::canonicalize(p).ok();
    if real(from).is_some_and(|f| Some(f) == real(to)) {
        return Err(bad("the copy would take the place of the original: give it another name"));
    }
    let build = std::fs::read(from).map_err(|e| format!("{from} cannot be read: {e}"));
    let bytes = build.and_then(|b| pack::pack(from.as_ref(), &b));
    let bytes = bytes.map_err(|e| No(Verdict::Fail, e))?;
    let new = format!("{to}.{}", std::process::id());
    let written = std::fs::write(&new, &bytes).and_then(|()| std::fs::rename(&new, to));
    written.map_err(|e| No(Verdict::Fail, format!("{to}: {e}")))?;
    Ok(Answer::short(Verdict::Ok, format!("{to}, {} bytes, with the helper in it", bytes.len())))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Red when the same call plays a job twice that is not over, or goes on with another one.
    #[test]
    fn the_same_call_goes_on() {
        let here = Path::new("C:/a");
        let on = Now { place: 5, text: "--@ shot".into(), cwd: here.into(), ..Now::default() };
        assert!(on.is_same(5, "--@ shot", here));
        assert!(!on.is_same(6, "--@ shot", here) && !on.is_same(5, "--@ tree", here));
        assert!(!on.is_same(5, "--@ shot", "C:/b".as_ref()), "`to=` would mean another file");
        assert!(!Now { done: true, ..on }.is_same(5, "--@ shot", here), "it is over: play again");
    }

    #[test]
    fn a_start_waiting_for_the_host_is_reserved() {
        let all = std::env::temp_dir().join(format!("live-pending-{}", std::process::id()));
        let one = Home { all: all.clone(), player: Some(101) };
        std::fs::create_dir_all(one.path("browser")).unwrap();
        let start = Now { token: "AAAAAAAA".into(), last: clock(), ..Now::default() };
        one.save("now.json", &start).unwrap();
        // The first call was killed or returned WAIT before the host created the group.
        assert!(one.wants().is_some() && !one.is_on());
        assert!(
            matches!(goes_on(&one, 8, true), Err(No(Verdict::Bad, _))),
            "the next job displaced it"
        );
        assert!(matches!(free(&one), Err(No(Verdict::Busy, _))), "the second call took it");
        assert!(one.wants().is_some());
        one.save("over.json", &(&start.token, Verdict::Busy, "busy")).unwrap();
        assert!(free(&one).is_ok());
        let old = Now { token: "BBBBBBBB".into(), last: clock() - 121_000, ..start };
        one.save("now.json", &old).unwrap();
        assert!(free(&one).is_ok());
        std::fs::remove_dir_all(all).unwrap();
    }

    /// Red when a call without `--as` takes a player who is in a game, at work or signed out, or leaves the one it has in this folder.
    #[test]
    fn one_who_is_free() {
        let all = std::env::temp_dir().join(format!("live-free-{}", std::process::id()));
        let own = Home { all: all.clone(), player: None };
        let of = |id| Home { all: all.clone(), player: Some(id) };
        // His main account has a folder, too
        std::fs::create_dir_all(of(99).path("browser")).unwrap();
        std::fs::write(own.shared("config.json"), r#"{"mine": [99]}"#).unwrap();
        let said = play_job(&mut own.clone(), false, &["5", "--@ wait 1s"], Instant::now());
        assert_eq!(said.unwrap_err().0, Verdict::Ticket, "never the owner's own account");
        for id in [700, 100, 300, 200] {
            std::fs::create_dir_all(of(id).path("browser")).unwrap();
        }
        std::fs::create_dir_all(of(50).path("")).unwrap(); // has never signed in
        let now = |cwd: &Path, last: u64| Now {
            token: last.to_string(),
            place: 5,
            cwd: cwd.into(),
            last,
            ..Now::default()
        };
        let here = std::env::current_dir().unwrap();
        of(100).save("now.json", &now(&all, 9)).unwrap();
        let _on = win::Group::make(&of(100).desk()).unwrap();
        let at_work = win::lock(&of(200).path("do.lock"));
        std::fs::write(of(300).path("signed-out"), "").unwrap();
        let (his, turn) = free(&own).unwrap();
        assert_eq!(his.player, Some(700));
        assert_eq!(free(&own).err().unwrap().0, Verdict::Busy, "two calls at once, one player");
        drop((turn, at_work));
        assert_eq!(free(&own).unwrap().0.player, Some(200));

        let last_here = |place| last_here(own.testers(), place, "").unwrap().map(|l| l.0.player);
        assert!(last_here(None).is_none(), "the game of 100 is another folder's");
        let alone = |word| who(own.clone(), vec![word]).err().unwrap();
        assert_eq!(alone("stop"), No(Verdict::Ok, "no game was open".into()));
        assert_eq!(alone("wait"), bad(NEVER_OPEN), "not the last answer of somebody else");
        of(700).save("now.json", &now(&here, 8)).unwrap();
        app::forget(&of(700)).unwrap();
        of(300).save("now.json", &now(&here, 7)).unwrap();
        assert_eq!(last_here(Some(5)), Some(Some(300)), "the open one first");
        assert!(last_here(Some(6)).is_none());
        // 300 was called last. The same call once more is still about the job that 700 has not told the end of
        let job = |free, last| Now { text: "--@ wait 9s".into(), free, ..now(&here, last) };
        of(700).save("now.json", &job(true, 6)).unwrap();
        let of_text = |text| super::last_here(own.testers(), Some(5), text).unwrap().unwrap().0;
        assert_eq!(of_text("--@ wait 9s").player, Some(700), "it would be played twice");
        assert_eq!(of_text("--@ wait 8s").player, Some(300));
        of(300).save("now.json", &job(false, 7)).unwrap();
        assert_eq!(of_text("--@ wait 9s").player, Some(700), "300 has it by name");
        app::forget(&of(700)).unwrap();
        let who = |args: &[&str]| {
            who(own.clone(), args.to_vec()).map(|(h, named, _)| (h.player, named)).map_err(|e| e.1)
        };
        assert_eq!(who(&["stop"]), Ok((Some(300), false)));
        assert_eq!(who(&["publish", "a.rbxl", "5"]), Ok((None, false)));
        assert_eq!(who(&["--as", "2", "stop"]), Ok((Some(200), true)));
        assert!(
            who(&["--as", "50", "stop"]).unwrap_err().ends_with("2 is 200, 3 is 300, 4 is 700")
        );

        let call =
            |args: &[&str]| play_job(&mut own.clone(), false, args, Instant::now()).unwrap_err().1;
        assert!(call(&["game.rbxl"]).contains("which place"), "a build never guesses");
        assert!(call(&["5", "a.rbxl", "6", "--@ shot"]).contains("one place"));
        assert!(call(&["sheet"]).contains("no file here, and no command"), "the place is known");
        assert!(call(&["--@ shoot"]).contains("--@ press"), "no build, no place needed");

        // A look at the console, a stop: also when the game is closed, or another job of it runs
        let mut log = here.join(all.join("a.log"));
        let row = "2026-12-25T10:00:00.000Z,1.0,1,6 [FLog::CreatorOutput] the map is up\n";
        std::fs::write(&log, row).unwrap();
        of(300)
            .save("now.json", &Now { log: Some(std::mem::take(&mut log)), ..now(&here, 9) })
            .unwrap();
        // Another agent has player 300 in place 5. Naming 300 does not make that place 6.
        let named = |job| play_job(&mut of(300), true, &["6", job], Instant::now());
        let wrong_log = named("--@ log").is_ok();
        let stopped = named("--@ stop").unwrap();
        let lost = of(300).now().unwrap().is_none();
        assert!(!wrong_log && !lost, "returned place 5 log={wrong_log}, closed place 5={lost}");
        assert_eq!(stopped.why, "no game was open");

        // Without a place, too: a call from another folder has had him since, and his game is that one's
        let on = of(300).last().unwrap().unwrap();
        of(300).save("now.json", &Now { cwd: all.clone(), ..on.clone() }).unwrap();
        let named = |job| play_job(&mut of(300), true, &[job], Instant::now()).map_err(|no| no.1);
        let (log, job, stop) = (named("--@ log"), named("--@ wait 1s"), named("--@ stop"));
        assert!(log.as_ref().is_err_and(|e| e.contains("no game was open here")), "{log:?}");
        assert!(job.as_ref().is_err_and(|e| e.contains("which place")), "{job:?}");
        assert!(
            stop.is_ok() && of(300).now().unwrap().is_some(),
            "closed the game of another folder"
        );
        of(300).save("now.json", &on).unwrap();

        let mut home = own.clone();
        let mut alone = |job| play_job(&mut home, false, &[job], Instant::now()).unwrap();
        let said = alone("--@ log").parts[0].value.clone().unwrap();
        assert!(said.starts_with("1 rows") && said.ends_with("the map is up"), "{said}");
        assert_eq!(alone("--@ stop").why, "the game is closed");
        assert!(alone("--@ log").parts[0].value.as_ref().unwrap().ends_with("the map is up"));
        assert_eq!(alone("--@ stop").why, "no game was open", "his last one is closed already");
        let six = |job| play_job(&mut own.clone(), false, &["6", job], Instant::now());
        assert_eq!(six("--@ stop").unwrap().why, "no game was open");
        assert!(six("--@ log").unwrap_err().1.contains("no game was open here"));
        assert!(of(100).now().unwrap().is_some(), "another folder's player keeps his game");
        std::fs::remove_dir_all(&all).unwrap();
    }

    /// Red when a long console goes whole to a program that asks with `--json`, and through it to an agent.
    #[test]
    fn a_long_console() {
        let all = std::env::temp_dir().join(format!("live-console-{}", std::process::id()));
        let home = Home { all: all.clone(), player: None };
        std::fs::create_dir_all(&all).unwrap();
        let row = |n| {
            format!(
                "2026-12-25T10:00:00.000Z,1.0,1,6 [FLog::CreatorOutput] row {n} of the game\r\n"
            )
        };
        let path = all.join("a.log");
        std::fs::write(&path, (0..1500).map(row).collect::<String>()).unwrap();
        let now = Now { log: Some(path), ..Now::default() };
        home.save("now.json", &now).unwrap();
        let (whole, told) = (play::rows(&now, false).unwrap(), log(&home, false));
        let (before, after) =
            (json!({ "rows": whole }).to_string(), json!(told.unwrap()).to_string());
        println!("a console of 1500 rows: {} letters, now {}", before.len(), after.len());
        assert!(after.len() < 7000 && after.contains("row 1499 ") && after.contains("log.txt"));
        assert!(std::fs::read_to_string(all.join("log.txt")).unwrap().contains(" row 0 "));
        std::fs::remove_dir_all(&all).unwrap();
    }

    #[test]
    fn a_hint_names_the_player() {
        let why = as_him("`rbx <placeId>` alone, `rbx stop`, `rbx stop all`, `rbx guard on`", 7);
        assert_eq!(
            why,
            "`rbx --as 7 <placeId>` alone, `rbx --as 7 stop`, `rbx stop all`, `rbx guard on`"
        );
    }

    /// Red when a build goes up twice, or not at all after a change. Nothing is asked of Roblox: without a config each way to it is an error.
    #[test]
    fn a_build_goes_up_once() {
        let all = std::env::temp_dir().join(format!("live-up-{}", std::process::id()));
        let home = Home { all: all.clone(), player: None };
        std::fs::create_dir_all(&all).unwrap();
        let build = all.join("game.rbxl");
        let build = build.to_str().unwrap();
        std::fs::write(build, "one").unwrap();
        let made_of = pack::made_of(b"one");
        let up = std::collections::BTreeMap::from([(
            5u64,
            app::Up { version: 7, made_of, ..Default::default() },
        )]);
        app::save(home.shared("published.json"), &up).unwrap();
        let go = |place, again| publish(&home, build, place, again, Instant::now());
        assert!(go(5, false).is_ok_and(|up| up.0 == made_of && up.1.why.contains("version 7")));
        assert!(go(6, false).is_err() && go(5, true).is_err());
        // One of ours has just left the build before: who comes at once gets its server again, and keeps it up (26 Dec 2026)
        let comes = |left| {
            app::note(&home, |all| all.get_mut(&5).unwrap().old = clock() - left).unwrap();
            new_server(&home, 5, Instant::now()).map_err(|no| no.0)
        };
        assert!(comes(5000) == Err(Verdict::Wait) && comes(30_000).is_ok());
        std::fs::write(build, "two").unwrap();
        assert!(go(5, false).is_err());
        std::fs::remove_dir_all(&all).unwrap();
    }

    #[test]
    fn unreadable_player_is_not_in_the_uploaded_place() {
        let all = std::env::temp_dir().join(format!("live-unknown-place-{}", std::process::id()));
        let own = Home { all: all.clone(), player: None };
        let other = Home { all: all.clone(), player: Some(909) };
        std::fs::create_dir_all(other.path("")).unwrap();
        let on = Now { token: "AAAAAAAA".into(), place: 8, done: true, ..Now::default() };
        other.save("now.json", &on).unwrap();
        let held = win::shut(&other.path("now.json")).unwrap();
        let end = Instant::now() + Duration::from_secs(10);
        let result = put_up(&own, 9, 1, false, end, move || {
            drop(held); // the scanner lets go during the upload
            Ok(7)
        });
        let closed = other.now().unwrap().is_none();
        std::fs::remove_dir_all(all).unwrap();
        assert!(!closed, "a build of place 9 closed place 8");
        assert!(result.unwrap_err().1.contains("Try again"));
    }

    /// Red when two players who are started together with the same build get in each other's way, or when a build for one place ends a game in
    /// another one.
    #[test]
    fn builds_side_by_side() {
        let all = std::env::temp_dir().join(format!("live-ups-{}", std::process::id()));
        let own = Home { all: all.clone(), player: None };
        let [elsewhere, here] = [5, 6].map(|id| Home { all: all.clone(), player: Some(id) });
        for (one, place) in [(&elsewhere, 8), (&here, 9)] {
            std::fs::create_dir_all(one.path("")).unwrap();
            let on = Now { token: "AAAAAAAA".into(), place, done: true, ..Now::default() };
            one.save("now.json", &on).unwrap();
        }
        let _works = win::lock(&elsewhere.path("do.lock")).unwrap();
        let ups = std::sync::atomic::AtomicUsize::new(0);
        let end = Instant::now() + Duration::from_secs(20);
        let go = || {
            put_up(&own, 9, 1, false, end, || {
                std::thread::sleep(Duration::from_millis(500));
                Ok(7 + ups.fetch_add(1, std::sync::atomic::Ordering::Relaxed) as u64)
            })
        };
        let said = std::thread::scope(|s| [s.spawn(go), s.spawn(go)].map(|t| t.join().unwrap()));
        assert_eq!(
            said.map(|s| s.map(|a| a.verdict).map_err(|no| no.1)),
            [Ok(Verdict::Ok), Ok(Verdict::Ok)]
        );
        assert_eq!(ups.into_inner(), 1, "it went up twice");
        let on = |h: &Home| h.now().unwrap().is_some();
        assert!(on(&elsewhere) && !on(&here));

        // Between two calls of a job nobody holds its lock, and it must not lose its game
        let mut one = Now { place: 9, last: clock(), ..Now::default() };
        here.save("now.json", &one).unwrap();
        let next = |by: &Home| put_up(by, 9, 2, false, end, || Ok(8)).map(|a| a.verdict);
        app::old_server(&own, 9).unwrap();
        assert_eq!(next(&own).unwrap_err().0, Verdict::Busy);
        assert_eq!(
            next(&here).unwrap_err().0,
            Verdict::Busy,
            "`--as` names him, but the job is another folder's"
        );
        assert!(on(&here));
        one.last -= 200_000; // its agent has gone
        here.save("now.json", &one).unwrap();
        assert_eq!(next(&own).unwrap(), Verdict::Ok);
        assert_ne!(app::builds(&own).unwrap()[&9].old, 0, "the old server is forgotten");

        // He went to another place while the build waited for his turn: his game there stays
        let mut one = Now { token: "CCCCCCCC".into(), place: 9, done: true, ..Now::default() };
        here.save("now.json", &one).unwrap();
        let turn = lock(&here).unwrap();
        std::thread::scope(|s| {
            let up = s.spawn(|| put_up(&own, 9, 3, false, end, || Ok(9)).map(|a| a.verdict));
            while win::lock(&own.shared("publish.lock")).is_some() {}
            std::thread::sleep(Duration::from_millis(50));
            one.place = 8;
            here.save("now.json", &one).unwrap();
            drop(turn);
            assert_eq!(up.join().unwrap().unwrap(), Verdict::Ok);
        });
        assert!(on(&here), "his game in another place was closed");
        std::fs::remove_dir_all(&all).unwrap();
    }

    /// Red when a call that names nobody takes an account that Roblox lets into no game, when it is never tried again, or when its number is told.
    #[test]
    fn one_who_needs_an_age_check() {
        let all = std::env::temp_dir().join(format!("live-age-{}", std::process::id()));
        let own = Home { all: all.clone(), player: None };
        let ids = [1, 2].map(|n| (u64::from(std::process::id()) << 32) + n);
        let of = |n: usize| own.of(Some(ids[n - 1])).unwrap();
        for n in [1, 2] {
            std::fs::create_dir_all(of(n).path("browser")).unwrap();
        }
        login::set_needs_age(&of(1));
        assert_eq!(free(&own).unwrap().0.player, Some(ids[1]));
        assert_eq!(
            all_accounts(&own).iter().map(|a| a.needs_age).collect::<Vec<_>>(),
            [true, false]
        );
        login::set_needs_age(&of(2));
        let no = free(&own).err().unwrap();
        assert!(no.0 == Verdict::Ticket && no.1.contains("test account 1 needs"), "{no:?}");
        assert!(!no.1.contains(&ids[0].to_string()));

        // The refusal of 2 came after its call had ended with WAIT. The same call hears it, and does not start him once more
        let keys = all.join("keys.txt");
        std::fs::write(&keys, format!("mine\n{}", "k".repeat(44))).unwrap();
        app::save(own.shared("config.json"), &json!({ "keys": keys, "label": "mine" })).unwrap();
        let late = Now {
            token: "AAAAAAAA".into(),
            place: 9,
            universe: 1,
            text: "--@ wait 1s".into(),
            cwd: std::env::current_dir().unwrap(),
            last: clock(),
            ..Now::default()
        };
        of(2).save("now.json", &late).unwrap();
        of(2).save("over.json", &("AAAAAAAA", Verdict::Ticket, login::age(&of(2)))).unwrap();
        let mut home = own.clone();
        let call = play_job(&mut home, false, &["9", "--@ wait 1s"], Instant::now()).unwrap();
        assert!(call.verdict == Verdict::Ticket && home.player == Some(ids[1]), "{call:?}");
        let day = std::fs::read_to_string(all.join("wall/days").join(win::today() + ".jsonl"));
        assert!(of(2).last().unwrap().unwrap().done && day.unwrap().contains("account 2 needs"));
        let mark = std::fs::File::options().write(true).open(of(1).path("age-check")).unwrap();
        mark.set_modified(std::time::SystemTime::now() - Duration::from_secs(25 * 3600)).unwrap();
        assert_eq!(free(&own).unwrap().0.player, Some(ids[0]), "he may have done it meanwhile");
        std::fs::remove_dir_all(&all).unwrap();
    }

    /// Red when the owner sees a wrong word beside an account, or a number that somebody has only misspelt.
    #[test]
    fn what_the_owner_sees_of_his_accounts() {
        let all = std::env::temp_dir().join(format!("live-all-{}", std::process::id()));
        let one = Home { all: all.clone(), player: None };
        let ids: Vec<u64> = (1..=5).map(|n| u64::from(std::process::id()) * 10 + n).collect();
        let of = |n: usize| one.of(Some(ids[n])).unwrap();
        let states = || all_accounts(&one).iter().map(|a| (a.id, a.state)).collect::<Vec<_>>();
        for n in 0..4 {
            of(n).save("card.json", &app::Card { name: "x".into(), game: "Slime".into() }).unwrap();
        }
        std::fs::write(of(4).path("signed-out"), "").unwrap(); // `--as` with a wrong number
        for n in 0..3 {
            std::fs::create_dir_all(of(n).path("browser")).unwrap();
        }
        std::fs::write(of(1).path("signed-out"), "").unwrap();
        let was = |a, b, c, d| vec![(ids[0], a), (ids[1], b), (ids[2], c), (ids[3], d)];
        assert_eq!(states(), was("free", "out", "free", "out"));
        let signs = win::Group::make(&format!("live-login-{}", ids[3])).unwrap();
        assert_eq!(states(), was("free", "out", "free", "signing in"));
        drop(signs);

        let cwd = PathBuf::from("C:/somewhere");
        let mut now =
            Now { place: 9, opened: 5, last: clock(), cwd: cwd.clone(), ..Now::default() };
        of(2).save("now.json", &now).unwrap(); // a call wants it
        assert_eq!(states(), was("free", "out", "starting", "out"));
        assert_eq!(all_accounts(&one)[2].game, None, "the game before this one");
        let on = win::Group::make(&of(2).desk()).unwrap();
        now.log = Some("x".into());
        of(2).save("now.json", &now).unwrap();
        let his = all_accounts(&one).remove(2);
        assert_eq!(
            (his.state, his.game.as_deref(), his.since),
            ("playing", Some("Slime"), Some(5))
        );
        assert_eq!((his.folder, his.works), (Some(cwd), true));
        now.done = true;
        of(2).save("now.json", &now).unwrap();
        assert!(!all_accounts(&one)[2].works && !all_accounts(&one)[2].joined);
        // Sent there by a link: no job of an agent goes on in that game, or closes it for another one
        now.to = Some(link::To::Place(9));
        of(2).save("now.json", &now).unwrap();
        assert!(all_accounts(&one)[2].joined);
        for place in [9, 8] {
            assert_eq!(goes_on(&of(2), place, true).unwrap_err().0, Verdict::Busy);
        }
        // Nor does a new build throw him out, or a call of the same folder take him for its own game
        assert_eq!(
            put_up(&of(0), 9, 2, false, Instant::now(), || Ok(8)).unwrap_err().0,
            Verdict::Busy
        );
        now.cwd = std::env::current_dir().unwrap();
        of(2).save("now.json", &now).unwrap();
        assert!(last_here(one.everybody(), None, "").unwrap().is_none());
        assert!(wait(&of(2), Instant::now()).is_err_and(|no| no.0 == Verdict::Bad));
        assert!(of(2).now().unwrap().is_some());
        // In his window he may go into another game: then its name is not known
        let path = all.join("his.log");
        for (place, name) in [(9, Some("Slime")), (8, None)] {
            let row = format!("! Joining game 'j' place {place} at 1.1.1.1");
            std::fs::write(&path, log::tests::now_row("FLog::Output", &row)).unwrap();
            now.log = Some(path.clone());
            of(2).save("now.json", &now).unwrap();
            assert_eq!(all_accounts(&one)[2].game.as_deref(), name);
        }
        drop(on); // the game has gone
        assert_eq!(states(), was("free", "out", "free", "out"));
        std::fs::remove_dir_all(&all).unwrap();
    }

    /// Red when a job without a place opens a new game: this folder's last place is a guess by then, and another folder's build can be up there.
    #[test]
    fn a_job_without_a_place_opens_nothing() {
        let all = std::env::temp_dir().join(format!("live-no-place-{}", std::process::id()));
        let his =
            Home { all: all.clone(), player: Some((1 << 40) + u64::from(std::process::id())) };
        std::fs::create_dir_all(his.path("browser")).unwrap();
        let keys = all.join("keys.txt");
        std::fs::write(&keys, format!("mine\n{}", "k".repeat(44))).unwrap();
        app::save(his.shared("config.json"), &json!({ "keys": keys, "label": "mine" })).unwrap();
        let own = Home { all: all.clone(), player: None };
        let call = |args: &[&str]| play_job(&mut own.clone(), false, args, Instant::now());
        let asks = || his.last().unwrap().unwrap().token != "AAAAAAAA"; // the host for a new game
        let cwd = std::env::current_dir().unwrap();
        // The game was closed: its job is over, or its answer is still in the log
        for done in [true, false] {
            let (token, cwd, sent) = ("AAAAAAAA".into(), cwd.clone(), Some(clock()));
            let on = Now { token, place: 9, cwd, done, sent, last: clock(), ..Now::default() };
            his.save("now.json", &on).unwrap();
            app::forget(&his).unwrap();
            let _busy = done.then(|| lock(&his).unwrap()); // no matter if a player is free
            let said = call(&["--@ wait 1s"]);
            assert!(!asks() && his.last().unwrap().unwrap().done == done, "done: {done}, {said:?}");
            assert!(matches!(&said, Err(No(Verdict::Bad, why)) if why.contains("which place")));
        }
        assert!(call(&["9", "--@ wait 1s"]).is_ok() && asks());
        std::fs::remove_dir_all(&all).unwrap();
    }

    /// Red when a call that waited for a job tells the answer of the one before, because `rbx stop` came in between.
    #[test]
    fn no_answer_of_the_job_before() {
        let all = std::env::temp_dir().join(format!("live-wait-{}", std::process::id()));
        let home = Home { all: all.clone(), player: Some(5) };
        std::fs::create_dir_all(home.path("")).unwrap();
        home.save("answer.json", &Answer::short(Verdict::Ok, "the job before")).unwrap();
        home.save("now.json", &Now { done: true, ..Now::default() }).unwrap();
        stop(&home, true).unwrap(); // its game was closed: its answer still stands
        assert_eq!(wait(&home, Instant::now()).unwrap().why, "the job before");
        let cwd = std::env::current_dir().unwrap();
        let on = Now { token: "BBBBBBBB".into(), cwd, ..Now::default() };
        home.save("now.json", &on).unwrap();
        // Another program has the file for a moment: no reason to tell of another job, or that there is no game
        let held = win::shut(&home.path("now.json")).unwrap();
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(300));
                drop(held);
            });
            assert_eq!(stop(&home, true).unwrap().why, "the game is closed");
        });
        assert!(wait(&home, Instant::now()).unwrap().why.contains("never came to its end"));
        assert!(!home.last().unwrap().unwrap().is_same(0, "", "".as_ref()), "play it anew");
        std::fs::remove_dir_all(&all).unwrap();
    }

    /// Red when a job plays once more without a word, because another folder has stopped its game or has got its player.
    #[test]
    fn a_job_that_others_have_stopped() {
        let all = std::env::temp_dir().join(format!("live-stopped-{}", std::process::id()));
        let id = (1 << 41) + u64::from(std::process::id());
        let his = Home { all: all.clone(), player: Some(id) };
        std::fs::create_dir_all(his.path("browser")).unwrap();
        let sent = Some(clock());
        let on = Now { token: "AAAAAAAA".into(), sent, last: clock(), ..Now::default() };
        let job = |cwd: PathBuf| his.save("now.json", &Now { cwd, ..on.clone() }).unwrap();
        job(all.clone());
        stop(&his, true).unwrap();
        let left = open_job(&his, None).unwrap().expect("its next call does not hear of the stop");
        assert!(his.goes(&left.token).unwrap_err().1.contains("rbx stop"));
        assert!(free(&his).is_err(), "another folder gets the player, and the job is forgotten");
        assert!(matches!(goes_on(&his, 8, true), Err(No(Verdict::Busy, _))), "--as erased it");
        his.save("now.json", &Now { last: clock() - 121_000, ..left }).unwrap();
        assert!(goes_on(&his, 8, true).unwrap().is_none(), "expired");
        assert!(free(&his).is_ok(), "its agent has gone");
        let next = Home { all: all.clone(), player: Some(id + 1) };
        std::fs::create_dir_all(next.path("browser")).unwrap();
        assert_eq!(free(&his).unwrap().0.player, next.player, "one with nothing to tell is there");
        std::fs::remove_dir_all(next.path("")).unwrap();
        job(std::env::current_dir().unwrap());
        stop(&his, true).unwrap();
        assert!(open_job(&his, None).unwrap().is_none() && free(&his).is_ok(), "his own stop");
        std::fs::remove_dir_all(&all).unwrap();
    }

    /// Red when a job that has come to its end is played once more, because its game was closed before anybody asked: nobody called for 10 minutes,
    /// or the PC slept.
    #[test]
    fn an_answer_outlives_its_game() {
        let all = std::env::temp_dir().join(format!("live-late-{}", std::process::id()));
        let player = (u64::from(std::process::id()) << 32) + 903;
        let home = Home { all: all.clone(), player: Some(player) };
        std::fs::create_dir_all(home.path("")).unwrap();
        let keys = all.join("keys.txt");
        std::fs::write(&keys, format!("mine\n{}", "k".repeat(44))).unwrap();
        app::save(home.shared("config.json"), &json!({ "keys": keys, "label": "mine" })).unwrap();
        let row = |text: &str| log::tests::now_row("FLog::CreatorOutput", text);
        let mut said = log::tests::now_row("FLog::Output", "! Joining game 'j' place 9 at 1.1.1.1");
        said += &row(&format!("AAAAAAAA|0|0|hello|1|1|j 9 7 {player}"));
        for word in ["1|begins|1|1|", "1|good|1|1|42", "0|end|1|1|good"] {
            said += &row(&format!("AAAAAAAA|1|{word}"));
        }
        let (path, cwd) = (all.join("a.log"), std::env::current_dir().unwrap());
        std::fs::write(&path, said).unwrap();
        let text = "--@ server return 42".to_string();
        let mut on =
            Now { token: "AAAAAAAA".into(), place: 9, call: 1, text, cwd, ..Now::default() };
        (on.log, on.server, on.sent) = (Some(path), "j".into(), Some(clock() - 3_600_000));

        // A named tester went from place 8 to 9. The job at 9 returned WAIT before its answer arrived.
        home.save("now.json", &Now { place: 8, call: 0, done: true, ..on.clone() }).unwrap();
        let (old_log, again) = win::on(&home.desk(), || {
            let _group = win::Group::make(&home.desk()).unwrap();
            win::tests::roblox_window();
            let before = goes_on(&home, 9, true).unwrap().unwrap();
            home.save("now.json", &Now { call: 1, done: false, ..before }).unwrap();
            let ask = |place, job| play_job(&mut home.clone(), true, &[place, job], Instant::now());
            std::thread::scope(|s| {
                let old = ask("8", "--@ log").is_ok();
                (old, s.spawn(|| ask("9", &on.text)).join().unwrap())
            })
        })
        .unwrap();
        assert!(!old_log, "place 8 got the log of 9, repeating 9 got {again:?}");
        let again = again.unwrap();
        assert_eq!((again.verdict, again.parts[0].value.as_deref()), (Verdict::Ok, Some("42")));
        let day = std::fs::read_to_string(all.join("wall/days").join(win::today() + ".jsonl"));
        assert_eq!(day.map(|d| d.lines().count()).ok(), Some(1), "one job, one line");

        home.save("now.json", &Now { sent: None, ..on.clone() }).unwrap();
        assert!(open_job(&home, None).unwrap().is_some());
        app::forget(&home).unwrap();
        assert!(open_job(&home, None).unwrap().is_none(), "never sent: it can be played anew");
        home.save("now.json", &on).unwrap();
        assert!(open_job(&home, None).unwrap().is_some(), "it would be played twice");
        let said = wait(&home, Instant::now()).unwrap();
        assert_eq!((said.verdict, said.parts[0].value.as_deref()), (Verdict::Ok, Some("42")));

        // The same call with another build, which is up by now: the old one's answer must not look like a test of it
        let build = all.join("game.rbxl");
        std::fs::write(&build, "new").unwrap();
        let made_of = pack::made_of(b"new");
        // A job without a build started on version 7 during the upload of 8, after the player scan.
        let live = Now {
            last: clock(),
            text: "--@ server task.wait(55) return 42 max=60s".into(),
            ..on.clone()
        };
        put_up(&home, 9, made_of, false, Instant::now(), || {
            std::fs::remove_file(home.path("over.json")).unwrap();
            home.save("now.json", &live).unwrap();
            Ok(8)
        })
        .unwrap();
        let empty = all.join("empty.txt");
        std::fs::write(&empty, "").unwrap();
        let args = ["9", build.to_str().unwrap(), empty.to_str().unwrap()];
        let receipt = play_job(&mut home.clone(), true, &args, Instant::now()).unwrap();
        assert!(receipt.why.contains("this build already"), "build 8 got {receipt:?}");
        let args = ["9", build.to_str().unwrap(), &live.text];
        let result = win::on(&home.desk(), || {
            let _group = win::Group::make(&home.desk()).unwrap();
            win::tests::roblox_window();
            std::thread::scope(|s| {
                s.spawn(|| play_job(&mut home.clone(), true, &args, Instant::now())).join().unwrap()
            })
        })
        .unwrap();
        assert!(
            matches!(&result, Err(No(Verdict::Bad, why)) if why.contains("another job")),
            "build 8 got {result:?}"
        );
        assert!(!home.last().unwrap().unwrap().done, "consumed version 7's answer");
        assert_eq!(wait(&home, Instant::now()).unwrap().verdict, Verdict::Ok);

        let call = |made_of, job: &[&str]| {
            home.save("now.json", &Now { made_of, ..on.clone() }).unwrap();
            app::forget(&home).unwrap(); // nobody called for 10 minutes
            let args = [&["9", build.to_str().unwrap()], job].concat();
            play_job(&mut home.clone(), true, &args, Instant::now()).map(|a| (a.verdict, a.why))
        };
        let ok = Ok((Verdict::Ok, String::new()));
        assert_eq!(
            call(made_of, &[&on.text]),
            ok,
            "the same build: the answer is told, not played twice"
        );
        // Another folder's build went up after its job had begun: to put this one up again would close the game, and play the job twice
        let other = |made_of| {
            let up = app::Up { version: 9, made_of, ..Default::default() };
            app::note(&home, |all| _ = all.insert(9, up)).unwrap();
        };
        other(5);
        assert_eq!(call(made_of, &[&on.text]), ok, "its own answer comes before the upload");
        other(made_of);
        let said = call(1, &[&on.text]).unwrap();
        assert!(said.0 == Verdict::Broken && said.1.contains("Roblox"), "it plays anew: {said:?}");
        let said = call(1, &[empty.to_str().unwrap()]).unwrap();
        assert!(said.1.contains("this build already"), "no job, and no old answer: {said:?}");
        home.save("now.json", &Now { made_of, cwd: all.clone(), ..on.clone() }).unwrap();
        let args = ["9", build.to_str().unwrap(), empty.to_str().unwrap()];
        let said = play_job(&mut home.clone(), true, &args, Instant::now()).unwrap();
        assert!(said.why.contains("this build already"), "another folder's answer: {said:?}");

        // A call for place 8 queues behind another upload. A stop frees its tester,
        // and another folder gets that tester for place 9 before the queue clears.
        std::fs::create_dir_all(home.path("browser")).unwrap();
        let eight = Now {
            token: "DDDDDDDD".into(),
            place: 8,
            cwd: on.cwd.clone(),
            last: clock(),
            ..Now::default()
        };
        home.save("now.json", &eight).unwrap();
        app::note(&home, |all| {
            _ = all.insert(8, app::Up { version: 2, made_of, ..Default::default() })
        })
        .unwrap();
        let shared = win::lock(&home.shared("publish.lock")).unwrap();
        let args = ["8", build.to_str().unwrap(), empty.to_str().unwrap()];
        let actual = std::thread::scope(|scope| {
            scope.spawn(|| {
                std::thread::sleep(Duration::from_millis(1500));
                let _one = lock(&home).unwrap();
                app::close(&home).unwrap();
                home.save("now.json", &Now { cwd: all.clone(), ..on.clone() }).unwrap();
                drop(shared);
            });
            let mut caller = Home { all: all.clone(), player: None };
            play_job(&mut caller, false, &args, Instant::now() + Duration::from_secs(5))
        });
        assert!(matches!(actual, Err(No(Verdict::Busy, _))), "place 8 got {actual:?}");
        assert!(!home.last().unwrap().unwrap().done, "consumed place 9's answer");
        std::fs::remove_dir_all(&all).unwrap();
    }

    #[test]
    fn stop_all_reaches_the_other_players() {
        let _turn = app::tests::my_turn(); // `stop all` sees the players of any other test, also of another copy
        let all = std::env::temp_dir().join(format!("live-gone-{}", std::process::id()));
        let own = Home { all: all.clone(), player: None };
        let pending = Home { all: all.clone(), player: Some(902) };
        std::fs::create_dir_all(pending.path("")).unwrap();
        pending.save("now.json", &Now { last: clock(), ..Now::default() }).unwrap();
        // Even an unrelated, closed game can block the choice of this folder's player.
        let closed = Home { all: all.clone(), player: Some(904) };
        std::fs::create_dir_all(closed.path("")).unwrap();
        closed.save("now.json", &Now { done: true, ..Now::default() }).unwrap();
        app::forget(&closed).unwrap();
        let held = win::shut(&closed.path("now.json")).unwrap();
        let began = Instant::now();
        let result = who(own, vec!["stop", "all"]).and_then(|(home, _, _)| stop_all(&home));
        drop(held);
        let still_pending = pending.wants().is_some();
        std::fs::remove_dir_all(all).unwrap();
        assert!(result.unwrap_err().1.contains("Try again"));
        assert!(
            !still_pending,
            "the host can still open the other game after {:?}",
            began.elapsed()
        );
    }

    #[test]
    fn stop_cannot_leave_a_pending_start() {
        let _turn = app::tests::my_turn(); // `stop all` sees the players of any other test, also of another copy
        let all = std::env::temp_dir().join(format!("live-blocked-{}", std::process::id()));
        let home = Home { all: all.clone(), player: Some(901) };
        std::fs::create_dir_all(home.path("")).unwrap();
        home.save("now.json", &Now { last: clock(), ..Now::default() }).unwrap();
        let blocked = win::shut(&home.path("now.json")).unwrap();
        for result in [stop(&home, true), stop_all(&home)] {
            assert!(result.unwrap_err().1.contains("Try again"));
        }
        drop(blocked);
        home.save("over.json", &("an old one", Verdict::Fail, "")).unwrap();
        let blocked = win::shut(&home.path("over.json")).unwrap();
        assert!(stop(&home, true).is_err(), "it says that the game is closed, and it goes on");
        drop(blocked);
        assert!(home.wants().is_some());
        stop_all(&home).unwrap();
        assert!(home.now().unwrap().is_none());
        std::fs::remove_dir_all(all).unwrap();
    }

    /// Red when a stop that waits for its turn ends the game that another folder's call has opened with this player meanwhile.
    #[test]
    fn a_stop_ends_its_own_game() {
        let all = std::env::temp_dir().join(format!("live-own-stop-{}", std::process::id()));
        let one = Home { all: all.clone(), player: Some(904) };
        std::fs::create_dir_all(one.path("")).unwrap();
        let on = |token: &str| Now { token: token.into(), last: clock(), ..Now::default() };
        for (any, first, second) in
            [(false, "AAAAAAAA", "BBBBBBBB"), (true, "CCCCCCCC", "DDDDDDDD")]
        {
            one.save("now.json", &on(first)).unwrap();
            let other = lock(&one).unwrap(); // his upload holds the player until the old build's game is closed
            std::thread::scope(|s| {
                let stopped = s.spawn(|| stop(&one, any).unwrap().why);
                while one.goes(first).is_ok() {
                    std::thread::sleep(Duration::from_millis(10));
                }
                one.save("now.json", &on(second)).unwrap();
                drop(other); // at once: the stop may have looked just before, and gets the turn now
                assert_eq!(stopped.join().unwrap(), "the game is closed");
            });
            assert_eq!(one.now().unwrap().is_none(), any, "any: {any}");
        }
        std::fs::remove_dir_all(&all).unwrap();
    }

    /// Red when `stop all` says that all is over while a player is still about to start.
    #[test]
    fn stop_all_waits_for_a_start() {
        let _turn = app::tests::my_turn();
        let all = std::env::temp_dir().join(format!("live-stop-{}", std::process::id()));
        let own = Home { all: all.clone(), player: None };
        let one = Home { all: all.clone(), player: Some(5) };
        std::fs::create_dir_all(one.path("")).unwrap();
        let starts = win::lock(&one.path("do.lock")).unwrap();
        std::thread::scope(|s| {
            s.spawn(|| {
                let end = Instant::now() + Duration::from_secs(5);
                let on = |token: &str| Now { token: token.into(), last: clock(), ..Now::default() };
                one.save("now.json", &on("AAAAAAAA")).unwrap(); // it writes down what it wants
                while one.goes("AAAAAAAA").is_ok() && Instant::now() < end {}
                one.save("now.json", &on("AAAAAAAA")).unwrap(); // the worst moment: it was just writing it again
                assert!(one.wants().is_none(), "what is over came back");
                one.save("now.json", &on("BBBBBBBB")).unwrap(); // or it was just about to ask for a new one
                std::thread::sleep(Duration::from_millis(300));
                drop(starts);
            });
            assert_eq!(stop_all(&own).unwrap().why, "1 players are stopped");
        });
        assert!(one.now().unwrap().is_none());

        // Its call was killed before the host saw what it wants: nobody holds a lock, and the host would still open it
        let on = Now { token: "CCCCCCCC".into(), last: clock(), ..Now::default() };
        one.save("now.json", &on).unwrap();
        assert_eq!(stop_all(&own).unwrap().why, "1 players are stopped");
        assert!(one.now().unwrap().is_none());
        std::fs::remove_dir_all(&all).unwrap();
    }

    /// Red when a dead `now.json` (`!is_on()`) makes a lone `--@ shot` fail with "window is gone" instead of opening a game.
    #[test]
    fn dead_game_does_not_break_lone_shot() {
        let all = std::env::temp_dir().join(format!("live-deadshot-{}", std::process::id()));
        let own = Home { all: all.clone(), player: None };
        let tester = Home { all: all.clone(), player: Some(u64::from(std::process::id()) << 38) };
        let here = std::env::current_dir().unwrap();
        std::fs::create_dir_all(tester.path("browser")).unwrap();
        let log_path = all.join("dead.log");
        let join = "2026-12-25T10:00:00.000Z,1.0,1,6 [FLog::Output] ! Joining game 'j' place 5 at 1.1.1.1\n";
        let id = tester.player.unwrap();
        let hello = format!(
            "2026-12-25T10:00:01.000Z,1.0,1,6 [FLog::CreatorOutput] AAAAAAAA|0|0|hello|1|1|j 5 7 {id}\n"
        );
        std::fs::write(&log_path, format!("{join}{hello}")).unwrap();
        tester
            .save(
                "now.json",
                &Now {
                    token: "AAAAAAAA".into(),
                    place: 5,
                    cwd: here,
                    last: clock(),
                    done: true,
                    log: Some(log_path),
                    ..Now::default()
                },
            )
            .unwrap();
        // A live group for place 5 is not a shortcut to a picture of place 6.
        let group = win::Group::make(&tester.desk()).unwrap();
        let wrong = play_job(&mut tester.clone(), true, &["6", "--@ shot"], Instant::now());
        drop(group);
        let why = wrong.unwrap_err().1;
        assert!(why.contains("config.json"), "tried the window of place 5: {why}");

        let err =
            play_job(&mut own.clone(), false, &["5", "--@ shot"], Instant::now()).unwrap_err().1;
        assert!(
            err.contains("config.json"),
            "dead game took outside shot path instead of opening a game: {err}"
        );
        std::fs::remove_dir_all(&all).unwrap();
    }

    #[test]
    fn goes_on_waits_for_old_group() {
        let all = std::env::temp_dir().join(format!("live-goeson-{}", std::process::id()));
        let tester = Home { all: all.clone(), player: Some(u64::from(std::process::id()) << 34) };
        std::fs::create_dir_all(tester.path("")).unwrap();
        let group = win::Group::make(&tester.desk()).unwrap();
        let began = Instant::now();
        let mut took = Duration::ZERO;
        let mut still_on = false;
        std::thread::scope(|s| {
            s.spawn(|| {
                std::thread::sleep(Duration::from_millis(250));
                drop(group);
            });
            goes_on(&tester, 5, true).unwrap();
            took = began.elapsed();
            still_on = tester.is_on();
        });
        assert!(
            took >= Duration::from_millis(200) && !still_on,
            "goes_on returned after {} ms while old game group was still alive (is_on={still_on})",
            took.as_millis()
        );
        std::fs::remove_dir_all(&all).unwrap();
    }

    /// Red when a game that has teleported is not found in its new place, or a build of either place leaves its old server open.
    #[test]
    fn a_game_behind_a_teleport() {
        let all = std::env::temp_dir().join(format!("live-tp-{}", std::process::id()));
        let own = Home { all: all.clone(), player: None };
        let player = (u64::from(std::process::id()) << 32) + 905;
        let home = Home { all: all.clone(), player: Some(player) };
        std::fs::create_dir_all(home.path("browser")).unwrap();
        let path = all.join("tp.log");
        let mut said = log::tests::now_row("FLog::Output", "! Joining game 'j' place 9 at 1.1.1.1");
        said += &log::tests::now_row(
            "FLog::CreatorOutput",
            &format!("AAAAAAAA|0|0|hello|1|1|j 9 1 {player}"),
        );
        said += &log::tests::now_row("FLog::CreatorOutput", "place 9 console line");
        std::fs::write(&path, said).unwrap();
        let cwd = std::env::current_dir().unwrap();
        // Opened in place 8, and in 9 by now
        let on = Now {
            token: "AAAAAAAA".into(),
            place: 8,
            call: 1,
            cwd,
            last: clock(),
            done: true,
            log: Some(path),
            ..Now::default()
        };
        for place in [Some("8"), Some("9"), None] {
            home.save("now.json", &on).unwrap();
            let args: Vec<&str> = place.into_iter().chain(["--@ log"]).collect();
            let said = play_job(&mut own.clone(), false, &args, Instant::now()).unwrap();
            assert!(said.parts[0].value.as_ref().unwrap().contains("place 9 console line"));
        }
        for place in [8, 9, 7] {
            home.save("now.json", &Now { first: 7, ..on.clone() }).unwrap();
            let _ = std::fs::remove_file(home.path("over.json"));
            let up = put_up(&own, place, 11, true, Instant::now(), || Ok(2)).unwrap();
            assert!(up.why.contains("closed") && home.now().unwrap().is_none(), "{place}: {up:?}");
        }
        std::fs::remove_dir_all(&all).unwrap();
    }
}
