//! Roblox's web side: words to the running server, a new build, and is the game private. `play.rs` sends, `main.rs` publishes.
//!
//! The one idea: the key never leaves this file. Only the one that the config names is taken out of the owner's file; it goes to
//! apis.roblox.com and nowhere else, follows no redirect, and is cut out of every text that Roblox or a library says.

use crate::answer::{No, Verdict};
use crate::app::Home;
use serde_json::{Value, json};
use std::path::PathBuf;
use std::time::{Duration, Instant};

/// No test ever asks the real one.
const ROBLOX: &str = if cfg!(test) { "https://127.0.0.1:1" } else { "https://apis.roblox.com" };
/// Roblox takes 1,024 letters.
const MESSAGE: usize = 1000;
/// Pieces of one job. Roblox's page says a topic of one server gets about 120 messages a minute; not measured.
const MOST: usize = 100;

const RIGHTS: &str = "universe-places:write, universe-messaging-service:publish, universe:read";

/// No `Debug`: nothing can print it by accident.
struct Key(String);

impl Key {
    /// Without the key, however it is written, and without anything else that looks like one.
    fn cut_out(&self, text: &str) -> String {
        let text = text.replace("\\/", "/").replace(&self.0, "[key]");
        let mut out = String::new();
        let mut run = String::new();
        for c in text.chars().chain(['\n']) {
            if is_of_key(c) || c == '%' {
                run.push(c);
                continue;
            }
            out += if run.len() >= 40 { "[key]" } else { &run };
            run.clear();
            out.push(c);
        }
        out.trim_end().chars().take(300).collect()
    }
}

fn is_of_key(c: char) -> bool {
    c.is_ascii_alphanumeric() || "+/=_-".contains(c)
}

/// The key under the one label that contains `wanted`. The file: a label on a line, its key on the next one that is not empty;
/// `=== name ===` begins a section, whose name counts as the first half of each label under it.
fn find(text: &str, wanted: &str) -> Result<Key, String> {
    let is_key = |l: &str| l.len() >= 40 && l.chars().all(is_of_key);
    let (mut section, mut label, mut found) = ("", None::<&str>, vec![]);
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        if line.starts_with("===") && line.ends_with("===") && line.len() > 6 {
            section = line.trim_matches('=').trim();
            label = None;
        } else if is_key(line) {
            // A second key under the same label belongs to nobody
            if let Some(label) = label.take() {
                let whole = if section.is_empty() {
                    label.to_string()
                } else {
                    format!("{section} :: {label}")
                };
                if whole.contains(wanted) {
                    found.push(line);
                }
            }
        } else {
            label = Some(line);
        }
    }
    match found[..] {
        [key] => Ok(Key(key.into())),
        [] => Err(format!("no label with a key under it contains \"{wanted}\"")),
        _ => Err(format!(
            "{} labels contain \"{wanted}\", and a guess could take another account's key: write more of the label",
            found.len()
        )),
    }
}

pub struct Cloud {
    key: Key,
    agent: ureq::Agent,
}

impl Cloud {
    /// The key is the one line of the file `key`. Whoever keeps many keys in one file names it in `config.json` instead:
    /// { "keys": file, "label": part of the label line above the key }.
    pub fn new(home: &Home) -> Result<Cloud, String> {
        let (file, own) = (home.shared("config.json"), home.shared("key"));
        let config = home.config()?;
        let key = if config.contains_key("keys") || config.contains_key("label") {
            let field = |name: &str| {
                let text = config.get(name).and_then(Value::as_str).map(str::trim);
                text.filter(|t| !t.is_empty()).ok_or(format!(
                    "{}: \"keys\" and \"label\" go together, both as text",
                    file.display()
                ))
            };
            let (keys, label) = (field("keys")?, field("label")?);
            let text = std::fs::read_to_string(PathBuf::from(keys))
                .map_err(|e| format!("the file with the keys, {keys}: {e}"))?;
            find(&text, label).map_err(|e| format!("{keys}: {e} ({})", file.display()))?
        } else {
            let text = std::fs::read_to_string(&own).unwrap_or_default();
            let key = text.trim_start_matches('\u{feff}').trim();
            if key.len() < 40 || !key.chars().all(is_of_key) {
                return Err(format!(
                    "there is no Roblox key in {}. The owner makes one at https://create.roblox.com/dashboard/credentials with the rights {RIGHTS} \
                     for this game, and saves it there himself: never in a chat. (Or {} names a file with many keys: {{ \"keys\": file, \"label\": text of the line above the key }})",
                    own.display(),
                    file.display()
                ));
            }
            Key(key.into())
        };
        let agent = ureq::Agent::config_builder()
            .https_only(true)
            .max_redirects(0)
            .max_redirects_will_error(false)
            .http_status_as_error(false)
            .timeout_connect(Some(Duration::from_secs(15)))
            .build();
        Ok(Cloud { key, agent: agent.into() })
    }

    /// One question. The number is Roblox's status, 0 when nothing came back.
    fn ask(&self, path: &str, body: Option<Body>) -> Result<Value, (u16, String)> {
        let url = format!("{ROBLOX}{path}");
        let what = path.split('?').next().unwrap_or_default();
        let bad =
            |status: u16, why: &str| (status, format!("Roblox, {what}: {}", self.key.cut_out(why)));
        let time = |secs| Some(Duration::from_secs(secs));
        let answer = match body {
            None => {
                let ask = self.agent.get(&url).header("x-api-key", &self.key.0);
                ask.config().timeout_global(time(20)).build().call()
            }
            Some((kind, bytes)) => {
                let ask = self.agent.post(&url).header("x-api-key", &self.key.0);
                let ask = ask.header("content-type", kind).config();
                ask.timeout_global(time(if kind == JSON { 20 } else { 600 })).build().send(bytes)
            }
        };
        let mut answer = answer.map_err(|e| bad(0, &e.to_string()))?;
        let status = answer.status().as_u16();
        let text = answer.body_mut().read_to_string().map_err(|e| bad(0, &e.to_string()))?;
        if !(200..300).contains(&status) {
            return Err(bad(status, &format!("{status} {text}")));
        }
        let text = if text.trim().is_empty() { "{}" } else { &text };
        serde_json::from_str(text).map_err(|_| bad(status, "an answer that is no JSON"))
    }

    pub fn universe(&self, place: u64) -> Result<u64, (u16, String)> {
        universe(&|path, body| self.ask(path, body), place)
    }

    /// Puts a file up as the place's new version, only while the game is private. `make` builds the file. Gives the version.
    pub fn publish(
        &self,
        place: u64,
        make: impl FnOnce() -> Result<Vec<u8>, String>,
    ) -> Result<u64, String> {
        publish(&|path, body| self.ask(path, body), place, make)
    }

    /// All of them to the servers of a game, four at a time: any order is right. WAIT: Roblox takes no more of them before `end`.
    pub fn send(&self, universe: u64, messages: &[String], end: Instant) -> Result<(), No> {
        std::thread::scope(|s| {
            let part = messages.len().div_ceil(4).max(1);
            let all: Vec<_> = messages
                .chunks(part)
                .map(|some| {
                    s.spawn(move || {
                        let ask = |path: &str, body| self.ask(path, body);
                        some.iter().try_for_each(|m| say(&ask, universe, m, end))
                    })
                })
                .collect();
            all.into_iter()
                .try_for_each(|t| t.join().unwrap_or_else(|_| Err("sending broke off".into())))
        })
    }
}

/// What it is, and its bytes.
type Body = (&'static str, Vec<u8>);
const JSON: &str = "application/json";

type Ask<'a> = &'a dyn Fn(&str, Option<Body>) -> Result<Value, (u16, String)>;

fn say(ask: Ask, universe: u64, message: &str, end: Instant) -> Result<(), No> {
    let path = format!("/cloud/v2/universes/{universe}:publishMessage");
    let mut pause = 500;
    loop {
        let body = json!({ "topic": "live", "message": message });
        let (wait, why) = match ask(&path, Some((JSON, body.to_string().into()))) {
            Ok(_) => return Ok(()),
            // All servers of a game share one limit, and it is over in seconds. Roblox says when: "Please retry in 3 seconds"
            Err((429, e)) => {
                let digits = e.split("retry in ").nth(1).and_then(|t| t.split(' ').next());
                let secs = digits.and_then(|t| t.parse().ok()).unwrap_or(1_u64).min(30);
                let why = "takes no more messages for this game just now, all its test players share one limit";
                (Duration::from_secs(secs).max(Duration::from_millis(200)), why)
            }
            Err((500.., _)) if pause < 9000 => {
                pause *= 2;
                (Duration::from_millis(pause / 2), "has a fault of its own with messages just now")
            }
            Err((401 | 403, e)) => {
                let why =
                    format!("{e}. The key needs universe-messaging-service:publish for this game");
                return Err(why.into());
            }
            Err((_, e)) => return Err(e.into()),
        };
        if Instant::now() + wait > end {
            let why = format!("Roblox {why}. Make the same call again: it goes on");
            return Err(No(Verdict::Wait, why));
        }
        std::thread::sleep(wait);
    }
}

fn universe(ask: Ask, place: u64) -> Result<u64, (u16, String)> {
    let v = ask(&format!("/universes/v1/places/{place}/universe"), None)?;
    v["universeId"].as_u64().ok_or((200, format!("Roblox knows no game with the place {place}")))
}

fn publish(
    ask: Ask,
    place: u64,
    make: impl FnOnce() -> Result<Vec<u8>, String>,
) -> Result<u64, String> {
    let unknown = |(_, e): (u16, String)| {
        format!(
            "nothing was sent: Roblox did not say whether the game is private, and only a private one gets a build. Try again. {e}"
        )
    };
    let universe = universe(ask, place).map_err(unknown)?;
    let private = || {
        let v = ask(&format!("/cloud/v2/universes/{universe}"), None).map_err(unknown)?;
        match v["visibility"].as_str() {
            Some("PRIVATE") => Ok(()),
            other => Err(format!(
                "nothing was sent: the game must be private, and its visibility is {}. The build would come with the test helper, and everybody who plays would get it. Test it in a private game of its own; a release goes up without `rbx`",
                other.unwrap_or("not said")
            )),
        }
    };
    private()?;
    let bytes = make()?;
    private()?; // packing a large place takes a while
    let to = format!("/universes/v1/{universe}/places/{place}/versions?versionType=Published");
    let up = ask(&to, Some(("application/octet-stream", bytes))).map_err(|e| e.1)?;
    up["versionNumber"].as_u64().ok_or(format!("Roblox did not say which version it is now: {up}"))
}

/// One text as messages for one server: `JOBID|TOKEN|CALL|3/7|a piece`.
pub fn pieces(head: &str, text: &str) -> Result<Vec<String>, String> {
    let room = MESSAGE - head.len() - "|100/100|".len();
    let of = text.len().div_ceil(room).max(1);
    if of > MOST {
        return Err(format!(
            "the job is too long: {} letters when packed, {} at most. Make two calls of it",
            text.len(),
            MOST * room
        ));
    }
    let bytes = text.as_bytes().chunks(room).map(|c| String::from_utf8_lossy(c)); // base64: every byte is a letter
    Ok((1..).zip(bytes).map(|(k, piece)| format!("{head}|{k}/{of}|{piece}")).collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::RefCell;

    fn long(c: char) -> String {
        format!("{}/+{}==", c.to_string().repeat(30), "x9".repeat(20))
    }

    /// Red when the limit ends a job that may be running already: it passes by itself.
    #[test]
    fn the_message_limit_is_waited_out() {
        let left = RefCell::new(8);
        let ask = |_: &str, _: Option<Body>| {
            *left.borrow_mut() -= 1;
            if *left.borrow() > 0 {
                return Err((429, "limit exceeded. Please retry in 0 seconds\" }".to_string()));
            }
            Ok(json!({}))
        };
        assert!(say(&ask, 1, "x", Instant::now() + Duration::from_secs(20)).is_ok());
        // Neither the limit nor a fault of Roblox's takes longer than the call may
        for (status, why) in [(429, "Please retry in 3 seconds"), (503, "down")] {
            let full = |_: &str, _: Option<Body>| Err((status, why.to_string()));
            let no = say(&full, 1, "x", Instant::now() + Duration::from_secs(2)).unwrap_err();
            assert!(no.0 == Verdict::Wait, "{no:?}");
        }
    }

    #[test]
    fn only_the_one_key_under_the_one_label() {
        let [a, b, c] = ['a', 'b', 'c'].map(long);
        let file = format!(
            "first one\n{a}\n\n=== Group: Town ===\nbuild key\r\n\n  {b}\nold\nlive key\n{c}\n{a}\n"
        );
        let key = |label: &str| find(&file, label).map(|k| k.0);
        assert_eq!(key("first").unwrap(), a);
        assert_eq!(key("Town :: build").unwrap(), b);
        assert_eq!(key("live key").unwrap(), c, "the line right above the key, and its first key");
        assert!(key("Town").unwrap_err().starts_with("2 labels"));
        for none in ["old", "nobody", &a[..12]] {
            let e = key(none).unwrap_err();
            assert!(e.starts_with("no label"), "{e}");
        }
        for e in [key("Town").unwrap_err(), key("nobody").unwrap_err()] {
            assert!([&a, &b, &c].iter().all(|k| !e.contains(&k[..10])), "{e}");
        }
    }

    /// Red when settings that are damaged or half there fall back to the other key: it may be another account's.
    #[test]
    fn a_key_of_its_own() {
        let all = std::env::temp_dir().join(format!("live-key-{}", std::process::id()));
        std::fs::create_dir_all(&all).unwrap();
        let home = Home { all: all.clone(), player: None };
        let why = || Cloud::new(&home).err();
        assert!(why().unwrap().contains("there is no Roblox key"));
        std::fs::write(home.shared("key"), format!("\u{feff}{}\r\n", "k".repeat(50))).unwrap();
        assert_eq!(why(), None);
        for bad in
            ["{", "[]", r#"{"keys": "a.txt"}"#, r#"{"label": "x"}"#, r#"{"keys": 5, "label": "x"}"#]
        {
            std::fs::write(home.shared("config.json"), bad).unwrap();
            assert!(why().is_some(), "{bad}");
        }
        std::fs::write(home.shared("config.json"), r#"{"mine": [5]}"#).unwrap();
        assert_eq!(why(), None);
        std::fs::remove_dir_all(all).unwrap();
    }

    #[test]
    fn no_error_shows_a_key() {
        let key = Key(long('k'));
        for said in [
            format!("401 {{\"message\": \"bad key {}\"}}", key.0),
            format!("bad key {}", key.0.replace('/', "\\/")),
            format!("bad key {}", key.0.replace('/', "%2F").replace('+', "%2B")),
            format!("bad key {}", long('z')),
        ] {
            let out = key.cut_out(&said);
            assert!(out.contains("bad key [key]") && !out.contains("x9x9"), "{out}");
        }
        assert_eq!(key.cut_out("404 no such place"), "404 no such place");
    }

    /// What `publish` asks of a game whose visibility is this, one after the other.
    fn asked(visible: [&str; 2]) -> (Result<u64, String>, Vec<String>) {
        let calls = RefCell::new(vec![]);
        let looks = RefCell::new(visible.into_iter());
        let done = publish(
            &|path, body| {
                calls.borrow_mut().push(path.split('?').next().unwrap().to_string());
                Ok(match body {
                    Some(_) => json!({ "versionNumber": 12 }),
                    None if path.ends_with("/universe") => json!({ "universeId": 7 }),
                    None => match looks.borrow_mut().next() {
                        Some("no answer") => return Err((503, "down".into())),
                        said => json!({ "visibility": said }),
                    },
                })
            },
            5,
            || {
                calls.borrow_mut().push("pack".into());
                Ok(vec![1])
            },
        );
        (done, calls.into_inner())
    }

    /// Red when the helper could get into a game that others can open.
    #[test]
    fn only_a_private_game() {
        let (done, calls) = asked(["PRIVATE", "PRIVATE"]);
        assert_eq!(done, Ok(12));
        let look = "/cloud/v2/universes/7";
        let send = "/universes/v1/7/places/5/versions";
        assert_eq!(calls[1..], [look, "pack", look, send]);
        for visible in
            [["PUBLIC", "PRIVATE"], ["private", "PRIVATE"], ["VISIBILITY_UNSPECIFIED", ""]]
        {
            let (done, calls) = asked(visible);
            let why = done.unwrap_err();
            assert!(why.contains("must be private") && calls.len() == 2, "{calls:?}");
            assert!(why.contains("Test it in a private game"), "it does not say what to do: {why}");
        }
        // Nobody can tell whether it is public: not a word goes there either
        for visible in [["no answer", "PRIVATE"], ["PRIVATE", "no answer"]] {
            let (done, calls) = asked(visible);
            assert!(!calls.contains(&send.to_string()), "{calls:?}");
            assert!(done.unwrap_err().contains("did not say whether the game is private"));
        }
        let no = publish(&|_, _| Err((503, "down".into())), 5, || panic!("packed")).unwrap_err();
        assert!(no.contains("did not say whether the game is private"), "{no}");
        let (done, calls) = asked(["PRIVATE", "PUBLIC"]);
        assert!(done.is_err() && !calls.contains(&send.to_string()), "opened while it was packed");
    }

    #[test]
    fn a_job_in_pieces() {
        let text = "abc".repeat(1000);
        let all = pieces("0123-server|AAAAAAAA|3", &text).unwrap();
        assert!(all.len() == 4 && all.iter().all(|m| m.len() <= MESSAGE));
        let back = |m: &String| m.splitn(5, '|').last().unwrap().to_string();
        assert_eq!(all.iter().map(back).collect::<String>(), text);
        assert!(all[3].starts_with("0123-server|AAAAAAAA|3|4/4|"));
        assert!(pieces("a|b|1", &"a".repeat(200_000)).is_err());
    }
}
