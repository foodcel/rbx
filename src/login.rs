//! The test accounts' own logins, apart from the owner's browser. Each account has a browser folder of its own (`players/ID/browser`): the
//! owner signs in there once, in a window that `rbx login` opens. From then on the same browser runs on the player's hidden
//! desktop for a few seconds before each start and asks Roblox for the ticket, as the page's Play button does. His browser is never
//! switched, and no login ever leaves the browser that it was made in.
//!
//! We talk to it through two pipes that only it and we have. Never a debugging port: any program on this PC could take the login there.

use crate::answer::{No, Verdict, bad, busy};
use crate::app::{Card, Home, Now};
use crate::link::{self, To};
use crate::log::now;
use crate::win::{self, Group};
use serde_json::{Value, json};
use std::hash::{BuildHasher, Hasher, RandomState};
use std::io::{BufRead, BufReader, PipeWriter, Write, pipe};
use std::os::windows::io::{AsRawHandle, OwnedHandle};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, channel};
use std::thread::sleep;
use std::time::{Duration, Instant};

const EXE: &str = "chrome.exe";
/// Who is signed in: the user id, or 0, and the name. `null`: Roblox did not say, and what came instead. Asked once more then: 2 of 275 starts
/// ended on one such answer (30 Dec 2026). Both questions and the second between them stay under the 20 s that `ask` waits.
const WHO: &str = r#"(async () => {
    const ask = async () => {
        const r = await fetch("https://users.roblox.com/v1/users/authenticated", { credentials: "include", cache: "no-store", signal: AbortSignal.timeout(8000) });
        if (r.status === 401) return [0, ""];
        if (!r.ok) return [null, "error " + r.status];
        const d = await r.json();
        return d.id > 0 ? [d.id, d.name] : [null, "no user id"];
    };
    const told = () => ask().catch(() => [null, "no answer"]);
    const first = await told();
    if (first[0] !== null) return first;
    await new Promise((done) => setTimeout(done, 1000));
    return told();
})()"#;
/// The ticket, or "": signed with the key that Roblox has tied the login to, as Roxtra's Join button does it.
const TICKET: &str = include_str!("ticket.js");

struct Browser {
    pid: u32,
    to: PipeWriter,
    from: Receiver<Value>,
    asked: u64,
    /// The page that we talk to.
    page: Value,
    /// No answer is waited for after this.
    end: Instant,
    /// It is asked for this game, so `rbx stop` ends it.
    game: Option<(Home, String)>,
}

/// Playwright's Chromium: the owner's own browser stays his.
fn exe() -> Result<PathBuf, String> {
    let all = PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default());
    let all = std::fs::read_dir(all.join("ms-playwright")).into_iter().flatten().flatten();
    let one = all.map(|d| d.path().join("chrome-win64").join(EXE)).filter(|p| p.is_file()).max();
    one.ok_or("Playwright's Chromium is not on this PC: npx playwright install chromium".into())
}

fn failed(e: std::io::Error) -> String {
    format!("the test account's browser does not start: {e}")
}

/// What every start of this account's browser gets.
fn switches(home: &Home) -> String {
    // Without the last switch it tries out what Chromium's makers try out. One of these things keeps every page of the web from coming
    // (seen on 25 Dec 2026, build 1259). Playwright never starts it without
    format!(
        "--user-data-dir=\"{}\" --no-first-run --no-default-browser-check --window-size=1000,800 --disable-field-trial-config",
        home.path("browser").display()
    )
}

/// The window in which the owner signs in, and only he acts there. A browser that a program drives says so to every page, and then
/// Roblox's check for humans lets nobody in (he tried for ten minutes on 26 Dec 2026). It ends with the call: nobody would see any more who
/// signs in there, and the next window could not have its folder. `desk`: only for the test.
fn window(home: &Home, address: &str, desk: Option<&str>, group: &Group) -> Result<u32, String> {
    let line = format!("{} --new-window \"{address}\"", switches(home));
    win::start_in(&exe()?, &line, desk, &[], Some(group)).map_err(failed)
}

impl Browser {
    /// On the player's desktop, which nobody sees. `token`: the game's.
    fn open(
        home: &Home,
        address: &str,
        (group, token): (&Group, &str),
        end: Instant,
    ) -> Result<Browser, String> {
        // Chromium leaves 4 MB of its own numbers here at each start, and nobody takes them away: 2.5 GB by 28 Dec 2026
        let _ = std::fs::remove_dir_all(home.path("browser/BrowserMetrics"));
        let ((its_in, to), (from, its_out)) = (pipe().map_err(failed)?, pipe().map_err(failed)?);
        let (its_in, its_out) = (OwnedHandle::from(its_in), OwnedHandle::from(its_out));
        let args = format!(
            "{} --remote-debugging-pipe --remote-debugging-io-pipes={},{} --disable-background-networking --new-window \"{address}\"",
            switches(home),
            its_in.as_raw_handle() as usize,
            its_out.as_raw_handle() as usize,
        );
        let desk = home.desk();
        let pid = win::start_ahead(&exe()?, &args, &desk, &[&its_in, &its_out], group);
        let pid = pid.map_err(failed)?;
        drop((its_in, its_out)); // so that our end of the pipe closes when the browser does
        let (tell, heard) = channel();
        std::thread::spawn(move || {
            let mut from = BufReader::new(from);
            let mut one = vec![];
            while from.read_until(0, &mut one).is_ok_and(|n| n > 0) {
                one.pop();
                if let Ok(said) = serde_json::from_slice(&one)
                    && tell.send(said).is_err()
                {
                    break;
                }
                one.clear();
            }
        });
        let game = Some((home.clone(), token.into()));
        let mut it = Browser { pid, to, from: heard, asked: 0, page: Value::Null, end, game };
        while it.page.is_null() {
            let all = it.ask("Target.getTargets", json!({}))?;
            let page =
                all["targetInfos"].as_array().into_iter().flatten().find(|t| t["type"] == "page");
            if let Some(page) = page {
                let to = json!({ "targetId": page["targetId"], "flatten": true });
                it.page = it.ask("Target.attachToTarget", to)?["sessionId"].clone();
            } else {
                sleep(Duration::from_millis(100));
            }
        }
        Ok(it)
    }

    fn over(&self) -> Result<(), String> {
        self.game.as_ref().map_or(Ok(()), |(home, token)| home.goes(token)).map_err(|no| no.1)?;
        let late = Instant::now() > self.end;
        if late { Err("the test account's browser was not ready in time".into()) } else { Ok(()) }
    }

    fn ask(&mut self, method: &str, params: Value) -> Result<Value, String> {
        let gone = "the test account's browser was closed";
        self.asked += 1;
        let mut call = json!({ "id": self.asked, "method": method, "params": params });
        if !self.page.is_null() {
            call["sessionId"] = self.page.clone();
        }
        let mut line = call.to_string().into_bytes();
        line.push(0);
        self.to.write_all(&line).map_err(|_| gone)?;
        // Until its page is there it may only be slow to wake: 28 s on a full PC (27 Dec 2026), and a new one would begin from zero
        let wakes = self.page.is_null();
        let end = if wakes { self.end } else { Instant::now() + Duration::from_secs(20) };
        loop {
            use std::sync::mpsc::RecvTimeoutError::Timeout;
            self.over()?;
            let mut said = match self.from.recv_timeout(Duration::from_millis(100)) {
                Ok(said) => said,
                Err(Timeout) if Instant::now() < end => continue,
                Err(Timeout) => return Err("the test account's browser does not answer".into()),
                Err(_) => return Err(gone.into()),
            };
            if said["id"] == self.asked {
                let wrong = said["error"]["message"].as_str().map(String::from);
                return wrong.map_or(Ok(said["result"].take()), Err);
            }
        }
    }

    /// What this comes to in the page, or why not. Never put the answer into an error: it can be a ticket.
    fn run(&mut self, js: &str) -> Result<Value, String> {
        let how = json!({ "expression": js, "awaitPromise": true, "returnByValue": true });
        let mut said = self.ask("Runtime.evaluate", how)?;
        if said.get("exceptionDetails").is_some() {
            return Err("the page of Roblox broke off".into());
        }
        Ok(said["result"]["value"].take())
    }

    /// Waits until the page of this site is read, not until its last picture has come: we need its address and one line of its head.
    fn loaded(&mut self, site: &str) -> Result<(), String> {
        let there = format!("location.origin === {site:?} && document.readyState !== 'loading'");
        loop {
            match self.run(&there) {
                Ok(v) if v == json!(true) => return Ok(()),
                Err(e) if e.starts_with("the test account's browser") => return Err(e),
                Ok(_) | Err(_) => {}
            }
            self.over()?;
            sleep(Duration::from_millis(50));
        }
    }
}

impl Drop for Browser {
    /// Asked first, so that it saves a login that Roblox has renewed.
    fn drop(&mut self) {
        self.page = Value::Null;
        (self.end, self.game) = (Instant::now() + Duration::from_secs(5), None);
        let _ = self.ask("Browser.close", json!({}));
        // Until it is gone, also when it had to be ended: the next one could not open the same folder
        let gone = || (!win::is_program(self.pid, EXE)).then_some(());
        if win::soon(50, 100, gone).is_none() {
            win::kill(self.pid, EXE);
            win::soon(50, 100, gone);
        }
    }
}

/// This group is there as long as a sign-in is, however its call ends.
fn signing(home: &Home) -> String {
    format!("live-login-{}", home.player.unwrap_or(0))
}

/// Is the window open in which the owner signs this account in? Without a player: a new one.
pub fn is_signing(home: &Home) -> bool {
    Group::open(&signing(home)).is_some()
}

/// `rbx login`, `rbx --as ID login`: the owner signs in, in a window of that account's own browser, and closes it. Nothing of what he does
/// there is seen here; only then Roblox is asked who it was. A new account has a folder that is nobody's until then. Who calls holds the
/// player's `do.lock`, and he has no game: two browsers cannot share one folder.
pub fn login(home: &Home) -> Result<String, No> {
    home.mine()?; // who can not be told from the owner's own accounts signs in nowhere
    let group = Group::make(&signing(home)).map_err(failed)?;
    let pid = window(home, "https://www.roblox.com/login", None, &group)?;
    if home.player.is_some() {
        // Nobody takes this account until Roblox has said that it is in
        let _ = std::fs::write(home.path("signed-out"), "");
    }
    let closed = || (!win::is_program(pid, EXE)).then_some(());
    if win::soon(1200, 500, closed).is_none() {
        win::kill(pid, EXE);
        win::soon(50, 100, closed);
    }
    win::enter(&home.desk())?;
    let (_, who) = who(home, "", &group)?; // and its browser is closed again
    is_in(home, who)
}

/// The window is closed, and this is who Roblox says it was. The login goes to the folder of whoever it is, whatever account was meant.
fn is_in(home: &Home, (id, name): (u64, String)) -> Result<String, No> {
    if id == 0 {
        return Err(No(Verdict::Fail, "nobody has signed in in that window".into()));
    }
    let from = home.path("browser");
    // The browser's last helpers let go of its files a moment after it
    let clear = |dir: &Path| {
        let gone = || (std::fs::remove_dir_all(dir).is_ok() || !dir.exists()).then_some(());
        win::soon(50, 100, gone).ok_or(format!("{} can not be deleted", dir.display()))
    };
    let known = home.mine().is_ok();
    let his = match home.of(Some(id)) {
        Ok(his) => his,
        Err(no) if no.0 == Verdict::Bad || !known => {
            clear(&from)?; // an account of the owner's own, or nobody can tell: its login must not stay here
            return Err(No(no.0, format!("{}. This sign-in is deleted again", no.1)));
        }
        Err(no) => return Err(no),
    };
    let mut _turn = None; // his, until he is marked as signed in
    if his.player != home.player {
        _turn = win::lock_soon(&his.path("do.lock"));
        if _turn.is_none() || his.is_on() || his.wants().is_some() {
            clear(&from)?; // whoever is at work has a login that works, and this one must not lie in another account's folder
            let why = format!(
                "{name} is at work right now, so it is signed in already. This second sign-in is deleted again"
            );
            return Err(busy(why));
        }
        let (to, old) = (his.path("browser"), his.path("browser-old"));
        let put = |a: &Path, b: &Path| win::soon(50, 100, || std::fs::rename(a, b).ok());
        clear(&old)?;
        let had = to.is_dir();
        if had && put(&to, &old).is_none() || put(&from, &to).is_none() {
            if had && !to.is_dir() {
                put(&old, &to);
            }
            return Err("the sign-in can not be moved to its folder: try again".into());
        }
        let _ = clear(&old);
    }
    let _ = std::fs::remove_file(his.path("signed-out"));
    card(&his, |c| c.name = name.clone());
    match home.player.filter(|meant| *meant != id) {
        None => Ok(format!("{name} is signed in")),
        Some(meant) => {
            Err(bad(format!("that was {name}, who is signed in now. Account {meant} is not")))
        }
    }
}

/// A name from Roblox: anybody can have chosen it, and it stands in one line of ours.
fn words(name: &Value) -> String {
    name.as_str().unwrap_or_default().chars().filter(|c| !c.is_control()).take(60).collect()
}

/// Only for the owner's eyes, so a card that can not be written stops nothing. One writer at a time: a start, or a sign-in.
fn card(home: &Home, what: impl FnOnce(&mut Card)) {
    let mut card = home.load("card.json").unwrap_or_default();
    what(&mut card);
    let _ = home.save("card.json", &card);
}

/// Who is signed in in this account's browser, by Roblox's word: 0 is nobody.
fn who(home: &Home, token: &str, group: &Group) -> Result<(Browser, (u64, String)), No> {
    let end = Instant::now() + Duration::from_secs(60);
    let mut it = Browser::open(home, "https://www.roblox.com/home", (group, token), end)?;
    it.loaded("https://www.roblox.com")?;
    let who = signed_in(&mut it)?;
    Ok((it, who))
}

fn signed_in(it: &mut Browser) -> Result<(u64, String), No> {
    let who = it.run(WHO)?;
    let said = words(&who[1]);
    let no = || format!("Roblox did not say who is signed in ({said}): try again");
    Ok((who[0].as_u64().ok_or_else(no)?, said))
}

/// What opens the game. With a ticket: as that account, the way Roblox's own Play button does it.
pub fn link(home: &Home, on: &Now, group: &Group) -> Result<String, No> {
    let (to, token) = (on.to.clone().unwrap_or(To::Place(on.place)), &on.token);
    let (ticket, to) = ticket(home, to, token, group)?;
    if !(20..=8192).contains(&ticket.len())
        || !ticket.bytes().all(|b| b.is_ascii_graphic() && !b"\"+".contains(&b))
    {
        return Err("what Roblox gave this account is no ticket".into()); // never what it says
    }
    let tracker = 10_000_000_000 + RandomState::new().build_hasher().finish() % 89_999_999_999;
    // Only a game of ours is told who comes: a link can lead to anybody's
    let data = if on.to.is_none() { format!("&launchData=live-{token}") } else { String::new() };
    let to = format!("?request={}&browserTrackerId={tracker}{data}", to.request());
    let to = to.replace('?', "%3F").replace('=', "%3D").replace('&', "%26");
    let to = format!("https%3A%2F%2Fwww.roblox.com%2FGame%2FPlaceLauncher.ashx{to}");
    Ok(format!(
        "roblox-player:1+launchmode:play+gameinfo:{ticket}+launchtime:{}+placelauncherurl:{to}+browsertrackerid:{tracker}+robloxLocale:en_us+gameLocale:en_us+channel:+LaunchExp:InApp",
        now()
    ))
}

/// Did Roblox say at the last try that he is signed out? Then nobody takes him unasked.
pub fn is_out(home: &Home) -> bool {
    home.path("signed-out").exists()
}

/// Roblox has asked him for an age check. He does it somewhere else, and nobody tells us: so it counts for a day, or until he is in a game.
pub fn needs_age(home: &Home) -> bool {
    let at = home.path("age-check").metadata().and_then(|m| m.modified());
    at.is_ok_and(|at| at.elapsed().is_ok_and(|d| d < Duration::from_secs(24 * 3600)))
}

pub fn set_needs_age(home: &Home) {
    let _ = std::fs::write(home.path("age-check"), "");
}

/// He is in a game: Roblox asks for nothing.
pub fn is_in_game(home: &Home) {
    let _ = std::fs::remove_file(home.path("age-check"));
}

/// What a call says then.
pub fn age(home: &Home) -> String {
    format!(
        "test account {} needs an age check: Roblox lets it into no game that asks for one (error 542). Only the owner can do it, signed in as this account",
        home.nth()
    )
}

/// May a call that names nobody take him?
pub fn may_play(home: &Home) -> bool {
    !is_out(home) && !needs_age(home)
}

/// A player whom Roblox lets not in only gets a box on his screen (error 524): the log says nothing, and the call would wait for minutes.
/// Gives back what the game is called.
fn may_enter(it: &mut Browser, id: u64, place: u64) -> Result<String, No> {
    let asked = it.run(&format!(
        r#"fetch("https://games.roblox.com/v1/games/multiget-place-details?placeIds={place}", {{ credentials: "include", signal: AbortSignal.timeout(5000) }})
        .then((r) => r.json()).then((d) => [d[0].isPlayable ? "" : d[0].reasonProhibited, d[0].name])"#
    ));
    let asked = asked.unwrap_or_default();
    // Any other reason, or none: the start itself shows it
    match asked[0].as_str() {
        Some(why) if why.starts_with("InsufficientPermission") => Err(bad(&format!(
            "nothing ran: Roblox does not let account {id} into place {place} (InsufficientPermission). The owner has to let it in, for example as a member of the game's group whose role may edit or playtest. Or take another test player: rbx --as 2 ..."
        ))),
        _ => Ok(words(&asked[1])),
    }
}

/// Where a short link of Roblox leads. Asked for a private server it answers in the answer itself, else in a part of it (seen on 26 Dec 2026).
fn behind(it: &mut Browser, code: &str, kind: &str) -> Result<To, No> {
    let said = it.run(&format!(
        r#"(async () => {{
            const body = JSON.stringify({{ linkId: "{code}", linkType: "{kind}" }});
            const ask = (csrf) => fetch("https://apis.roblox.com/sharelinks/v1/resolve-link", {{ method: "POST", credentials: "include", body,
                headers: {{ "content-type": "application/json", "x-csrf-token": csrf }}, signal: AbortSignal.timeout(8000) }});
            let r = await ask(document.querySelector('meta[name="csrf-token"]')?.dataset.token ?? "");
            if (r.status === 403) r = await ask(r.headers.get("x-csrf-token") ?? "");
            const all = await r.json(), one = all.privateServerInviteData ?? all.experienceInviteData ?? all.experienceDetailsInviteData ?? all;
            let place = one.placeId;
            if (!place && one.universeId) place = (await (await fetch("https://games.roblox.com/v1/games?universeIds=" + one.universeId, {{ signal: AbortSignal.timeout(8000) }})).json()).data[0].rootPlaceId;
            return [place, one.linkCode ?? "", one.instanceId ?? "", one.status ?? ""];
        }})()"#
    ))?;
    let code = |n: usize| said[n].as_str().filter(|c| link::is_code(c)).map(String::from);
    let Some(place) = said[0].as_u64().filter(|p| *p > 0) else {
        return Err(bad(
            "this link leads nowhere any more: Roblox says it has expired or is not valid",
        ));
    };
    if kind == "Server" && code(1).is_none() {
        // Never into a public server in its place
        return Err(bad(
            "Roblox does not say which private server this link means: is it still open?",
        ));
    }
    Ok(match (code(1), code(2)) {
        (Some(code), _) => To::Private(place, code),
        (None, Some(server)) => To::Server(place, server),
        _ => To::Place(place),
    })
}

/// One ticket: one use, one minute. Never print, log or save it.
/// With it comes where it goes: what is behind a short link says Roblox only to who is signed in.
fn ticket(home: &Home, to: To, token: &str, group: &Group) -> Result<(String, To), No> {
    let id = home.player.ok_or("a game needs a player")?;
    let again = |why: &str| {
        let _ = std::fs::write(home.path("signed-out"), "");
        let why = format!("nothing ran: {why}. The owner has to sign it in: rbx --as {id} login");
        No(Verdict::Ticket, why)
    };
    if !home.path("browser").is_dir() {
        return Err(again("this account is not signed in for `rbx` yet"));
    }
    let (mut it, who) = who(home, token, group)?;
    let name = match who {
        (who, name) if who == id => name,
        (0, _) => return Err(again("this account is signed out")),
        _ => return Err(again("another account is signed in in this one's browser")),
    };
    let _ = std::fs::remove_file(home.path("signed-out"));
    let to = match &to {
        To::Share(code, kind) => behind(&mut it, code, kind)?,
        _ => to,
    };
    let game = may_enter(&mut it, id, to.place())?;
    card(home, |c| *c = Card { name, game });
    let ticket = it.run(TICKET)?;
    let ticket = ticket.as_str().filter(|t| !t.is_empty());
    // No word on the login: it was good a moment ago
    ticket.map(|t| (t.to_string(), to)).ok_or_else(|| {
        No::from(format!(
            "Roblox gave this account no ticket: try again. If that stays so, the owner has to sign it in: rbx --as {id} login"
        ))
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page of our own in place of Roblox's: its `fetch` writes down what it was asked. With and without the login's key.
    const PAGE: &str = r#"<meta name="hardware-backed-authentication-data" data-hba-indexed-db-name="db" data-hba-indexed-db-obj-store-name="keys" data-hba-indexed-db-key-name="k">
<script>
window.asked = [];
window.fetch = async (url, how = {}) => {
    asked.push([how.method ?? "GET", url, how.headers?.["x-bound-auth-token"] ?? "", how.headers?.["x-csrf-token"] ?? "", how.body ?? ""]);
    if (url.endsWith("client-assertion/")) return new Response(JSON.stringify({ clientAssertion: "sure" }));
    if (!how.headers["x-csrf-token"]) return new Response("", { status: 403, headers: { "x-csrf-token": "csrf" } });
    return new Response("{}", { headers: { "rbx-authentication-ticket": "T".repeat(40) } });
};
window.key = async () => {
    const pair = await crypto.subtle.generateKey({ name: "ECDSA", namedCurve: "P-256" }, false, ["sign", "verify"]);
    await new Promise((done, no) => {
        const o = indexedDB.open("db");
        o.onupgradeneeded = () => o.result.createObjectStore("keys");
        o.onerror = no;
        o.onsuccess = () => {
            const t = o.result.transaction("keys", "readwrite");
            t.objectStore("keys").put(pair, "k");
            t.oncomplete = () => { o.result.close(); done(); };
        };
    });
    window.pair = pair;
};
window.right = async () => { // is the last request's signature good for exactly that request?
    const [method, url, signed, , body] = asked.at(-1), [v, hash, time, all, rest] = signed.split("|");
    const bytes = (s) => Uint8Array.from(atob(s), (c) => c.charCodeAt(0)), utf8 = (s) => new TextEncoder().encode(s);
    const own = btoa(String.fromCharCode(...new Uint8Array(await crypto.subtle.digest("SHA-256", utf8(body)))));
    const good = (s, text) => crypto.subtle.verify({ name: "ECDSA", hash: "SHA-256" }, pair.publicKey, bytes(s), utf8(text));
    return v === "v1" && hash === own && await good(all, `${hash}|${time}|${url}|${method}`) && await good(rest, `|${time}|${url}|${method}`);
};
</script>"#;

    /// Red when no page of the web comes in this browser, or when a start waits for the last picture of it. Here one never comes.
    #[test]
    fn a_page_of_the_web() {
        if exe().is_err() {
            return println!("no Chromium here: not tried");
        }
        let all = std::env::temp_dir().join(format!("live-page-{}", std::process::id()));
        let id = u64::from(std::process::id()) << 33; // no other test has this desktop
        let home = Home { all: all.clone(), player: Some(id) };
        std::fs::create_dir_all(home.path("")).unwrap();
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let site = format!("http://{}", server.local_addr().unwrap());
        let serve = |mut one: std::net::TcpStream| {
            let mut asked = String::new();
            let _ = BufReader::new(&one).read_line(&mut asked);
            if asked.starts_with("GET / ") {
                let page = "<meta name='key'><img src='/a.png'>";
                let head = "HTTP/1.1 200 OK\r\ncontent-type: text/html";
                let _ = write!(one, "{head}\r\ncontent-length: {}\r\n\r\n{page}", page.len());
            }
            sleep(Duration::from_secs(20)); // the picture's turn: nothing
        };
        std::thread::spawn(move || {
            server
                .incoming()
                .flatten()
                .for_each(|one| drop(std::thread::spawn(move || serve(one))));
        });
        win::enter(&home.desk()).unwrap(); // as a call does it for its player
        home.save("now.json", &Now::default()).unwrap();
        let group = Group::make(&home.desk()).unwrap();
        let left = home.path("browser/BrowserMetrics/BrowserMetrics-1.pma");
        std::fs::create_dir_all(left.parent().unwrap()).unwrap();
        std::fs::write(&left, "of the last start").unwrap();
        let (began, end) = (Instant::now(), Instant::now() + Duration::from_secs(8));
        let mut it = Browser::open(&home, &site, (&group, ""), end).unwrap();
        assert!(!left.exists(), "4 MB more with each start");
        it.loaded(&site).unwrap();
        println!("the page is ours after {} ms", began.elapsed().as_millis());
        assert!(win::is_normal(it.pid), "on a full PC it gets no turn, and the start waits for it");
        assert_eq!(it.run("document.querySelector('meta').name").unwrap(), "key");
        assert_eq!(it.run("document.readyState").unwrap(), "interactive");
        drop(it);
        let _ = std::fs::remove_dir_all(&all);
    }

    /// Red when the window for the owner tells the page that a program drives it: Roblox lets no human in then.
    #[test]
    fn he_alone_is_in_his_window() {
        if exe().is_err() {
            return println!("no Chromium here: not tried");
        }
        let all = std::env::temp_dir().join(format!("live-window-{}", std::process::id()));
        let id = (u64::from(std::process::id()) << 33) + 2;
        let home = Home { all: all.clone(), player: Some(id) };
        std::fs::create_dir_all(home.path("")).unwrap();
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let site = format!("http://{}", server.local_addr().unwrap());
        let (tell, heard) = channel();
        std::thread::spawn(move || {
            for mut one in server.incoming().flatten() {
                let mut asked = String::new();
                let _ = BufReader::new(&one).read_line(&mut asked);
                let page = "<script>fetch('/driven-' + navigator.webdriver)</script>";
                let head = "HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-type: text/html";
                let _ = write!(one, "{head}\r\ncontent-length: {}\r\n\r\n{page}", page.len());
                let _ = tell.send(asked);
            }
        });
        win::enter(&home.desk()).unwrap(); // not on his screen
        let group = Group::make(&signing(&home)).unwrap();
        let pid = window(&home, &site, Some(&home.desk()), &group).unwrap();
        let end = Instant::now() + Duration::from_secs(20);
        let said = std::iter::from_fn(|| heard.recv_timeout(end - Instant::now()).ok())
            .find(|asked| asked.contains("/driven-"));
        // The call was killed: its window goes, too
        assert!(is_signing(&home) && win::is_program(pid, EXE));
        drop(group);
        let gone = win::soon(100, 50, || (!win::is_program(pid, EXE)).then_some(()));
        assert!(gone.is_some() && !is_signing(&home), "the window stays");
        win::soon(100, 50, || std::fs::remove_dir_all(&all).ok());
        assert!(said.as_ref().is_some_and(|s| s.contains("/driven-false")), "{said:?}");
    }

    /// Red when a browser that wakes late is given up though the start still has time (28 s on a full PC, 27 Dec 2026), or when one that has
    /// answered before may be silent for just as long.
    #[test]
    fn the_first_word_may_come_late() {
        let ask = |page: Value, silent: u64| {
            let ((_its, to), (tell, from)) = (pipe().unwrap(), channel());
            let end = Instant::now() + Duration::from_secs(60);
            let mut it = Browser { pid: 0, to, from, asked: 0, page, end, game: None };
            std::thread::spawn(move || {
                sleep(Duration::from_secs(silent));
                (1..=2).for_each(|id| drop(tell.send(json!({ "id": id, "result": "here" }))));
            });
            it.ask("Target.getTargets", json!({}))
        };
        std::thread::scope(|s| {
            let later = s.spawn(|| ask(json!("page"), 22));
            assert_eq!(ask(Value::Null, 22).unwrap(), "here");
            assert!(later.join().unwrap().unwrap_err().ends_with("does not answer"));
        });
    }

    /// Red when `loaded()` swallows "the test account's browser was closed" and hangs until the full timeout.
    #[test]
    fn loaded_stops_when_browser_dies() {
        if exe().is_err() {
            return println!("no Chromium here: not tried");
        }
        let all = std::env::temp_dir().join(format!("live-deadload-{}", std::process::id()));
        let id = (u64::from(std::process::id()) << 33) + 1;
        let home = Home { all: all.clone(), player: Some(id) };
        std::fs::create_dir_all(home.path("")).unwrap();
        let server = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let site = format!("http://{}", server.local_addr().unwrap());
        std::thread::spawn(move || {
            for one in server.incoming().flatten() {
                std::thread::spawn(move || {
                    let _keep = one;
                    sleep(Duration::from_secs(20)); // never answers, so page stays loading
                });
            }
        });
        win::enter(&home.desk()).unwrap();
        home.save("now.json", &Now::default()).unwrap();
        let group = Group::make(&home.desk()).unwrap();
        let end = Instant::now() + Duration::from_secs(6);
        let mut it = Browser::open(&home, &site, (&group, ""), end).unwrap();
        let pid = it.pid;
        let began = Instant::now();
        let err = std::thread::scope(|s| {
            s.spawn(move || {
                sleep(Duration::from_millis(300));
                win::kill(pid, EXE);
            });
            it.loaded(&site).unwrap_err()
        });
        let took = began.elapsed();
        drop(it);
        let _ = std::fs::remove_dir_all(&all);
        assert!(
            took < Duration::from_secs(2) && err.contains("closed"),
            "hung for {} ms instead of failing fast: {err}",
            took.as_millis()
        );
    }

    /// Red when a login lands in another account's folder, when one of the owner's own accounts stays here, or when a player who is on, or the
    /// sign-in of somebody else, loses his.
    #[test]
    fn a_login_goes_to_its_own_folder() {
        let all = std::env::temp_dir().join(format!("live-new-{}", std::process::id()));
        let [a, b] = [1, 2].map(|n| u64::from(std::process::id()) * 10 + n);
        let new = Home { all: all.clone(), player: None };
        let (a, b) = (new.of(Some(a)).unwrap(), new.of(Some(b)).unwrap());
        let put = |h: &Home, whose: &str| {
            std::fs::create_dir_all(h.path("browser")).unwrap();
            std::fs::write(h.path("browser/login"), whose).unwrap();
        };
        let has = |h: &Home| std::fs::read_to_string(h.path("browser/login")).ok();
        let who = |h: &Home, name: &str| (h.player.unwrap(), name.to_string());
        let mark = |h: &Home| std::fs::write(h.path("signed-out"), "").unwrap();

        // Nobody: the next window goes on with what is there
        put(&new, "a");
        assert_eq!(is_in(&new, (0, String::new())).unwrap_err().0, Verdict::Fail);
        assert_eq!(has(&new).as_deref(), Some("a"));
        // A new one, whose number nobody had to know
        mark(&a);
        assert_eq!(is_in(&new, who(&a, "Ann")).unwrap(), "Ann is signed in");
        assert_eq!((has(&new), has(&a).as_deref(), is_out(&a)), (None, Some("a"), false));
        assert_eq!(a.load::<Card>("card.json").unwrap().name, "Ann");
        // In his own window: nothing moves
        assert!(is_in(&a, who(&a, "Ann")).is_ok() && has(&a).is_some());
        // Bob's window, but Ann was signed in there: it is her new login, and he is still out
        put(&b, "a again");
        mark(&b);
        let why = is_in(&b, who(&a, "Ann")).unwrap_err();
        assert!(why.0 == Verdict::Bad && why.1.starts_with("that was Ann"), "{why:?}");
        assert_eq!((has(&b), is_out(&b), has(&a).as_deref()), (None, true, Some("a again")));
        // She plays: hers stays, and the second one does not lie about, least of all in Bob's folder
        put(&b, "a, late");
        let on = Group::make(&a.desk()).unwrap();
        assert_eq!(is_in(&b, who(&a, "Ann")).unwrap_err().0, Verdict::Busy);
        assert_eq!((has(&b), has(&a).as_deref()), (None, Some("a again")));
        drop(on);
        // The host was killed in her game: she plays no more, whatever the file says
        let was = Now { log: Some("x".into()), last: now(), ..Now::default() };
        a.save("now.json", &was).unwrap();
        // A file of the new login is held: nothing is lost, and the next try moves it
        put(&new, "a, new");
        let held = win::lock(&new.path("browser/held")).unwrap();
        assert_eq!(is_in(&new, who(&a, "Ann")).unwrap_err().0, Verdict::Broken);
        assert_eq!((has(&new).as_deref(), has(&a).as_deref()), (Some("a, new"), Some("a again")));
        drop(held);
        assert!(is_in(&new, who(&a, "Ann")).is_ok());
        assert_eq!((has(&new), has(&a).as_deref()), (None, Some("a, new")));
        assert!(!a.path("browser-old").exists());
        // Her folder can not be made: that is no word about whose account it is
        let c = Home { all: all.clone(), player: a.player.map(|id| id + 2) };
        put(&new, "c");
        std::fs::write(c.path("").to_str().unwrap().trim_end_matches(['/', '\\']), "").unwrap();
        assert_eq!(is_in(&new, who(&c, "Cat")).unwrap_err().0, Verdict::Broken);
        assert_eq!(has(&new).as_deref(), Some("c"));
        // The owner's main account
        std::fs::write(new.shared("config.json"), r#"{"mine": [99]}"#).unwrap();
        assert!(is_in(&new, (99, "x".into())).unwrap_err().1.contains("deleted"));
        assert!(has(&new).is_none() && !all.join("players/99").exists());
        std::fs::remove_dir_all(&all).unwrap();
    }

    /// Red when the ticket is not signed with the login's key, when a window shows, or when the browser stays. Needs Playwright's Chromium.
    #[test]
    fn a_ticket_from_a_browser_of_its_own() {
        if exe().is_err() {
            return println!("no Chromium here: not tried");
        }
        let all = std::env::temp_dir().join(format!("live-login-{}", std::process::id()));
        let home = Home { all: all.clone(), player: Some(u64::from(std::process::id())) };
        std::fs::create_dir_all(home.path("")).unwrap();
        let page = all.join("page.html");
        std::fs::write(&page, PAGE).unwrap();
        let address = format!("file:///{}", page.display().to_string().replace('\\', "/"));
        let on = Now { token: "AAAAAAAA".into(), ..Now::default() };
        home.save("now.json", &on).unwrap();
        win::enter(&home.desk()).unwrap(); // as the host does it for a player
        let group = Group::make(&home.desk()).unwrap();
        assert_eq!(link(&home, &on, &group).unwrap_err().0, Verdict::Ticket);
        let open = || {
            let end = Instant::now() + Duration::from_secs(20);
            let mut it = Browser::open(&home, &address, (&group, "AAAAAAAA"), end).unwrap();
            // What is asked while a page still loads breaks off
            while it.run("!!window.right").ok() != Some(json!(true)) {
                it.over().unwrap();
                sleep(Duration::from_millis(50));
            }
            it
        };
        const NEVER: &str = "new Promise(() => setInterval(() => 0, 1000))";
        let mut it = open();
        assert_eq!(
            it.run(TICKET).unwrap(),
            "T".repeat(40),
            "a login without a key: Roblox decides"
        );
        assert_eq!(it.run("asked.every((a) => a[2] === '')").unwrap(), true);
        it.run("asked.length = 0; key().then(() => 1)").unwrap();
        assert_eq!(it.run(TICKET).unwrap(), "T".repeat(40));
        assert_eq!(it.run("asked.length === 3 && asked.every((a) => a[2] !== '')").unwrap(), true);
        assert_eq!(it.run("right()").unwrap(), true);
        // Roblox's answers, one after the other: a status, or what an OK one says. One bad one is not the end of a start, and no sign-out
        it.run(
            r#"window.limit = AbortSignal.timeout.bind(AbortSignal);
            AbortSignal.timeout = (ms) => limit(ms / 100);
            fetch = async (_, how) => {
                const a = all[n++];
                if (a === "none") throw 1;
                if (a === "hangs") return new Promise((_, no) => how.signal?.addEventListener("abort", no));
                return a > 0 ? new Response('{"id":5}', { status: a }) : new Response(JSON.stringify(a));
            }; 1"#,
        )
        .unwrap();
        for (answers, asked, who) in [
            ("200", 1, Ok(5)),
            ("401", 1, Ok(0)),
            ("503, 200", 2, Ok(5)),
            ("'none', 200", 2, Ok(5)),
            ("'hangs', 200", 2, Ok(5)),
            ("{ id: 0 }, 200", 2, Ok(5)),
            ("429, 401", 2, Ok(0)),
            ("503, 429", 2, Err("(error 429)")),
            ("'none', 'hangs'", 2, Err("(no answer)")),
            ("503, {}", 2, Err("(no user id)")),
        ] {
            it.run(&format!("all = [{answers}]; n = 0; 1")).unwrap();
            match (signed_in(&mut it), who) {
                (Ok((id, _)), Ok(who)) => assert_eq!(id, who, "{answers}"),
                (Err(no), Err(why)) => {
                    assert!(no.0 == Verdict::Broken && no.1.contains(why), "{answers}: {no:?}")
                }
                (said, _) => panic!("{answers}: {said:?}"),
            }
            assert_eq!(it.run("n").unwrap(), asked, "{answers}: how often it asked");
        }
        for (said, enters) in [
            (
                r#"[{ "isPlayable": false, "reasonProhibited": "InsufficientPermissionEditorsOnly" }]"#,
                false,
            ),
            (r#"[{ "isPlayable": true, "reasonProhibited": "None", "name": "x" }]"#, true),
            ("[]", true),
        ] {
            it.run(&format!("fetch = async () => new Response('{said}'); 1")).unwrap();
            assert_eq!(may_enter(&mut it, 5, 9).is_ok(), enters, "{said}");
        }
        let seen = win::on("Default", win::owners).unwrap();
        assert!(!seen.contains(&it.pid), "nothing of it on the owner's desktop");
        assert!(group.pids().contains(&it.pid) && home.path("browser").is_dir());
        let pid = it.pid;
        drop(it);
        assert!(!win::is_program(pid, EXE));

        // `rbx stop`, and the end of the call: it lets go at once, and closes as always
        let mut it = open();
        let (pid, began) = (it.pid, Instant::now());
        std::thread::scope(|s| {
            s.spawn(|| {
                sleep(Duration::from_millis(500));
                crate::app::forget(&home).unwrap();
            });
            assert_eq!(it.run(NEVER).unwrap_err(), "stopped by `rbx stop`");
        });
        assert!(began.elapsed() < Duration::from_secs(3));
        drop(it);
        assert!(!win::is_program(pid, EXE));
        std::fs::remove_file(home.path("over.json")).unwrap();
        let mut it = open();
        it.end = Instant::now() + Duration::from_millis(500);
        assert!(it.run(NEVER).unwrap_err().contains("in time"));

        // Our call was killed: its pipe breaks, and the browser goes by itself
        it.to = pipe().unwrap().1;
        let end = Instant::now() + Duration::from_secs(10);
        while win::is_program(it.pid, EXE) {
            assert!(Instant::now() < end, "it stays when our call was killed");
            sleep(Duration::from_millis(50));
        }
        drop(it);

        std::fs::remove_dir_all(&all).unwrap();
    }
}
