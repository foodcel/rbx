//! What the page "Roblox Player" of kit & rbx interface shows of the hidden players: who plays what, and a fresh picture of each. The host writes it, for a folder that
//! the page looks at once a second; its `player.md` (foodcel/kit-rbx-interface) says what the files mean. Beside them, in `days/`, one line for each job that is over.
//! Nothing here is needed for a game: whatever fails is left out.

use crate::answer::{Answer, cut};
use crate::app::{self, Card, Home, Now};
use crate::log::now;
use crate::win::{self, Window};
use serde_json::json;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, RecvTimeoutError};
use std::time::Duration;

/// So long a day stays. Kit does not clean this folder.
const MONTH: Duration = Duration::from_secs(30 * 24 * 3600);

fn folder(home: &Home) -> PathBuf {
    if cfg!(test) {
        return home.all.join("wall"); // no test ever writes on the owner's page
    }
    home.all.with_file_name("kit-player")
}

/// A number for the page, which counts jobs: the ms of its beginning. The page wants them below 2^40.
fn short(at: u64) -> u64 {
    at % (1 << 40)
}

/// This game's.
fn number(on: &Now) -> u64 {
    short(on.opened)
}

fn dir(home: &Home, on: &Now) -> PathBuf {
    folder(home).join("jobs").join(number(on).to_string())
}

/// The agent's chat that has made this call, as kit asks for it. The page shows its title and its project.
pub fn chat() -> String {
    let all = ["ROOM_THREAD_ID", "CLAUDE_CODE_SESSION_ID", "CODEX_THREAD_ID"];
    all.iter().find_map(|name| std::env::var(name).ok()).unwrap_or_default()
}

fn title(home: &Home, on: &Now) -> String {
    let game = home.load::<Card>("card.json").map(|c| c.game).filter(|g| !g.is_empty());
    game.unwrap_or(format!("Place {}", on.place))
}

/// What a reason may say in a file that stays: no account but by its number in the list, and no word that can be a link, its code or a ticket. An
/// error of the game quotes whatever an agent has written.
fn plain(home: &Home, why: &str) -> String {
    let mut why = why.to_string();
    for (n, his) in (1..).zip(home.testers()) {
        why = why.replace(&his.player.unwrap_or(0).to_string(), &n.to_string());
        if let Some(card) = his.load::<Card>("card.json").filter(|c| !c.name.is_empty()) {
            why = why.replace(&card.name, &format!("Player {n}"));
        }
    }
    // `--as` with the number of an account that never was a test player
    let why = home.player.map_or(why.clone(), |id| why.replace(&id.to_string(), "?"));
    let told = |w: &str| !w.contains("://") && !w.to_lowercase().contains("code=") && w.len() < 100;
    let words = why.split(' ').map(|w| if told(w) { w } else { "(left out)" });
    cut(&words.collect::<Vec<_>>().join(" "), 300)
}

/// A job is over: one line more in the file of this day, with kit's words for the same things (its `days/`), so that somebody can count what
/// fails. In one write: several calls do this at once.
pub fn note(home: &Home, on: &Now, answer: &Answer) {
    // `began`: when it went to the game, `null` for one that never did
    let line = json!({
        "job": short(on.began), "chat": on.chat, "title": title(home, on), "verdict": answer.verdict, "why": plain(home, &answer.why),
        "sent": on.began, "began": on.sent, "ended": now(), "tries": on.tries, "players": 1,
    });
    let days = folder(home).join("days");
    let _ = fs::create_dir_all(&days);
    let day = days.join(win::today() + ".jsonl");
    let day = fs::File::options().create(true).append(true).open(day);
    let _ = day.and_then(|mut day| day.write_all(format!("{line}\n").as_bytes()));
    for old in fs::read_dir(days).into_iter().flatten().flatten() {
        let is_day =
            old.file_name().to_str().is_some_and(|n| n.len() == 16 && n.ends_with(".jsonl"));
        let age = old.metadata().and_then(|m| m.modified()).map(|at| at.elapsed());
        if is_day && age.is_ok_and(|age| age.is_ok_and(|age| age > MONTH)) {
            let _ = fs::remove_file(old.path());
        }
    }
}

/// The game of a player that nobody sees otherwise.
fn hidden(home: &Home) -> Option<Now> {
    home.now().ok()?.filter(|on| !on.shown && home.is_on())
}

/// The owner has pressed "Pause queue" on the page: no new job for a test player.
pub fn paused(home: &Home) -> bool {
    folder(home).join("pause").exists()
}

/// The owner looks at one of these over the whole window of kit & rbx interface: it writes his pid each second.
pub fn watched(home: &Home, pids: &[u32]) -> bool {
    let file = folder(home).join("watch");
    let age = fs::metadata(&file).and_then(|m| m.modified()).map(|at| at.elapsed());
    age.is_ok_and(|age| age.is_ok_and(|age| age < Duration::from_secs(3)))
        && fs::read_to_string(file).is_ok_and(|p| p.parse().is_ok_and(|p| pids.contains(&p)))
}

/// A host begins: what is left of one that was killed goes.
pub fn begin(home: &Home) {
    let _ = fs::remove_dir_all(folder(home).join("jobs"));
}

/// Who plays, once a second. `before`: somebody stood there the last time, so also that he has gone has to be told. Gives the next `before`.
pub fn tell(home: &Home, before: bool) -> bool {
    let one = |(n, h): (usize, Home)| {
        let (on, pids) = (hidden(&h)?, h.group()?.pids());
        let does = if on.done { "waits for its next job" } else { "" };
        Some(json!({
            // Never the name of its account: the page shows this on the phone, too
            "name": format!("Player {n}"), "job": number(&on), "pid": pids.first()?,
            "state": if on.log.is_some() { "plays" } else { "starts" }, "part": does,
            // Kit's window draws him live while the owner looks: not while an agent measures his frames
            "still": on.measures() && !on.done,
            "since": on.opened, "gb": pids.iter().map(|pid| win::memory(*pid)).sum::<usize>() as f64 / 1024.0,
        }))
    };
    let all: Vec<_> = (1..).zip(home.testers()).filter_map(one).collect();
    if all.is_empty() && !before {
        return false;
    }
    let (some, exe) = (!all.is_empty(), app::own().unwrap_or_default());
    let all = json!({ "at": now(), "exe": exe, "studios": all }).to_string();
    let (dir, new) = (folder(home), folder(home).join("now.new"));
    // Tried once, not as `app::save` does: the host has better things to do than to wait for a file, and the next second comes
    let told = fs::create_dir_all(&dir)
        .and_then(|()| fs::write(&new, all))
        .and_then(|()| fs::rename(new, dir.join("now.json")));
    some || told.is_err()
}

/// A picture of the game every 2 s until it `ends`, on the player's desktop.
pub fn pictures(home: &Home, on: &Now, ends: Receiver<()>) {
    let (mut at, mut nth) = (dir(home, on), 0);
    while ends.recv_timeout(Duration::from_secs(2)) == Err(RecvTimeoutError::Timeout) {
        let Some(on) = home.load::<Now>("now.json").filter(|n| n.token == on.token) else {
            continue;
        };
        // Who came by a link gets another number once he is in, and the page looks there
        let new = dir(home, &on);
        if new != at {
            let _ = fs::remove_dir_all(std::mem::replace(&mut at, new));
            nth = 0;
        }
        // It costs the game a moment: never while an agent measures its frames
        if (on.done || !on.measures())
            && let Some(w) = home.window()
        {
            nth += usize::from(picture(home, &on, w, &at, nth).is_ok());
        }
    }
    let _ = fs::remove_dir_all(at);
}

/// The `nth` one. The page lays the newest over the one before, so there are two, in turns.
fn picture(home: &Home, on: &Now, w: Window, dir: &Path, nth: usize) -> Result<(), String> {
    if nth == 0 {
        fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        let call =
            json!({ "title": title(home, on), "chat": on.chat, "cwd": on.cwd, "sent": on.opened });
        app::save(dir.join("call.json"), &call)?;
    }
    let raw = win::look(w)?;
    if raw.is_flat() {
        return Err("nothing is drawn yet".into());
    }
    win::picture(&raw, None, 960.0, &dir.join("new"))?;
    fs::rename(dir.join("new"), dir.join(["a.jpg", "b.jpg"][nth % 2])).map_err(|e| e.to_string())
}

/// Whose game the page means by "j123", in its "Stop this job".
pub fn whose(home: &Home, job: &str) -> Option<Home> {
    let n = job.strip_prefix('j')?.parse::<u64>().ok()?;
    home.testers().into_iter().find(|h| hidden(h).is_some_and(|on| number(&on) == n))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::answer::Verdict;
    use std::time::SystemTime;

    /// Red when a line says whose account it was, when kit's page can not take its number, when a new one takes the place of the one before, or when a day stays for ever or goes too soon.
    #[test]
    fn a_line_for_each_job() {
        let all = std::env::temp_dir().join(format!("live-days-{}", std::process::id()));
        let own = Home { all: all.clone(), player: None };
        for (id, name) in [(5_550_001, "first_one"), (5_550_002, "second_one")] {
            let his = own.of(Some(id)).unwrap();
            fs::create_dir_all(his.path("browser")).unwrap();
            his.save("card.json", &Card { name: name.into(), game: "Slime".into() }).unwrap();
        }
        let his = own.of(Some(5_550_002)).unwrap();
        let days = folder(&own).join("days");
        fs::create_dir_all(&days).unwrap();
        for (name, age) in [("2026-01-01.jsonl", 31), ("2026-01-03.jsonl", 29), ("notes.txt", 31)] {
            let at = SystemTime::now() - Duration::from_secs(age * 24 * 3600);
            fs::File::create(days.join(name)).unwrap().set_modified(at).unwrap();
        }
        let on = Now {
            chat: "thr_x".into(),
            began: (1 << 40) + 1000,
            sent: Some(3000),
            tries: 2,
            place: 9,
            ..Now::default()
        };
        let why = "`rbx --as 5550002 stop`: Players.second_one is gone\nMover:1";
        note(&his, &on, &Answer::short(Verdict::Fail, why));
        note(&his, &Now { sent: None, ..on }, &Answer::short(Verdict::Ok, ""));
        let day = fs::read_to_string(days.join(win::today() + ".jsonl")).unwrap();
        let lines: Vec<serde_json::Value> =
            day.lines().map(|l| serde_json::from_str(l).unwrap()).collect();
        assert!(lines.len() == 2 && lines[1]["began"].is_null(), "{day}");
        assert_eq!(lines[0]["why"], "`rbx --as 2 stop`: Players.Player 2 is gone\nMover:1");
        let want = json!({ "job": 1000, "chat": "thr_x", "title": "Slime", "verdict": "FAIL", "sent": (1u64 << 40) + 1000, "began": 3000, "tries": 2, "players": 1 });
        for (word, value) in want.as_object().unwrap() {
            assert_eq!(&lines[0][word], value, "{word}");
        }
        assert!(lines[0]["ended"].as_u64() > Some(1000));
        let there = |name: &str| days.join(name).exists();
        assert!(!there("2026-01-01.jsonl") && there("2026-01-03.jsonl") && there("notes.txt"));
        let long = "x".repeat(200);
        let secret = format!(
            "join https://www.roblox.com/games/9?privateServerLinkCode=77 or linkCode=78 {long} of 5550009"
        );
        let never = own.of(Some(5_550_009)).unwrap();
        assert_eq!(plain(&never, &secret), "join (left out) or (left out) (left out) of ?");
        fs::remove_dir_all(&all).unwrap();
    }
}
