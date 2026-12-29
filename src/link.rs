//! A link that the owner has copied, and where it leads: a game, one server of it, a private server, or a short link that only Roblox can read.

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub enum To {
    Place(u64),
    /// This very server.
    Server(u64, String),
    /// A private one, by the code in its link.
    Private(u64, String),
    /// `roblox.com/share?code=...&type=...`: `login.rs` asks Roblox.
    Share(String, String),
}

impl To {
    /// 0: not known yet.
    pub fn place(&self) -> u64 {
        match self {
            To::Place(p) | To::Server(p, _) | To::Private(p, _) => *p,
            To::Share(..) => 0,
        }
    }

    /// What Roblox's launcher is asked for.
    pub fn request(&self) -> String {
        match self {
            To::Server(p, server) => format!("RequestGameJob&placeId={p}&gameId={server}"),
            To::Private(p, code) => {
                format!("RequestPrivateGame&placeId={p}&accessCode=&linkCode={code}")
            }
            _ => format!("RequestGame&placeId={}&isPlayTogetherGame=false", self.place()),
        }
    }
}

/// Codes and server ids go into the line that starts Roblox: nothing else than such signs ever does.
pub fn is_code(text: &str) -> bool {
    (1..=200).contains(&text.len())
        && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_".contains(&b))
}

pub fn read(text: &str) -> Result<To, String> {
    let no = || {
        "that is no link to a Roblox game. Copy the address of a game's page, or of a private server".to_string()
    };
    let text = text.trim();
    let number = |t: &str| t.parse::<u64>().ok().filter(|n| *n > 0);
    if let Some(place) = number(text) {
        return Ok(To::Place(place));
    }
    let (kind, rest) = text.split_once("://").ok_or_else(no)?;
    let rest = rest.split('#').next().unwrap_or_default();
    let app = kind.eq_ignore_ascii_case("roblox");
    // `roblox://placeId=1` has no path, `roblox://experiences/start?placeId=1` has one
    let (path, query) = rest.split_once('?').unwrap_or(if app && rest.contains('=') {
        ("", rest)
    } else {
        (rest, "")
    });
    let (site, path) = path.split_once('/').unwrap_or((path, ""));
    let ours = ["roblox.com", "www.roblox.com", "web.roblox.com"];
    let web = ["http", "https"].iter().any(|k| kind.eq_ignore_ascii_case(k))
        && ours.iter().any(|o| site.eq_ignore_ascii_case(o));
    if !app && !web {
        return Err(no());
    }
    let of = |name: &str| {
        let mut all = query.split('&').filter_map(|one| one.split_once('='));
        all.find(|(n, v)| n.eq_ignore_ascii_case(name) && !v.is_empty()).map(|(_, v)| v)
    };
    let code = |name: &str| match of(name) {
        Some(c) if !is_code(c) => Err(no()),
        c => Ok(c.map(String::from)),
    };
    let mut parts = path.split('/').skip_while(|p| !p.eq_ignore_ascii_case("games")).skip(1);
    let first = path.rsplit('/').find(|p| !p.is_empty()).unwrap_or_default();
    if web && ["share", "share-links"].iter().any(|s| first.eq_ignore_ascii_case(s)) {
        let kinds = ["Server", "ExperienceInvite", "ExperienceDetails"];
        let kind = kinds.iter().find(|k| of("type").is_some_and(|t| t.eq_ignore_ascii_case(k)));
        return match (code("code")?, kind) {
            (Some(code), Some(kind)) => Ok(To::Share(code, kind.to_string())),
            _ => Err(no()),
        };
    }
    let place = parts.next().and_then(number).or(of("placeId").and_then(number)).ok_or_else(no)?;
    let private = code("privateServerLinkCode")?.or(code("linkCode")?);
    Ok(match (private, code("gameInstanceId")?) {
        (Some(code), _) => To::Private(place, code),
        (None, Some(server)) => To::Server(place, server),
        _ => To::Place(place),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Red when a link that Roblox gives out is refused, leads elsewhere, or when anything but a code gets into the line that starts Roblox.
    #[test]
    fn where_links_lead() {
        let code = |c: &str| c.to_string();
        for (text, to) in [
            (" 920587237\n", To::Place(920587237)),
            ("https://www.roblox.com/games/920587237/Adopt-Me", To::Place(920587237)),
            ("https://roblox.com/de/games/920587237?foo=1#x", To::Place(920587237)),
            (
                "https://www.roblox.com/games/9/A?privateServerLinkCode=12_a-B",
                To::Private(9, code("12_a-B")),
            ),
            (
                "https://www.roblox.com/games/start?placeId=9&gameInstanceId=a-1",
                To::Server(9, code("a-1")),
            ),
            ("roblox://placeId=9&linkCode=77", To::Private(9, code("77"))),
            ("roblox://experiences/start?placeId=9", To::Place(9)),
            (
                "https://www.roblox.com/share?code=ab12&type=Server",
                To::Share(code("ab12"), code("Server")),
            ),
            (
                "https://www.roblox.com/share-links?code=ab12&type=experienceinvite",
                To::Share(code("ab12"), code("ExperienceInvite")),
            ),
        ] {
            assert_eq!(read(text), Ok(to), "{text}");
        }
        for text in [
            "",
            "0",
            "hunter2",
            "https://www.roblox.com.evil.com/games/9",
            "https://evil.com/www.roblox.com/games/9",
            "https://www.roblox.com/users/9/profile",
            "https://www.roblox.com/share?code=ab12&type=Profile",
            "https://www.roblox.com/games/9?privateServerLinkCode=1%22+x",
            "https://www.roblox.com/games/9?privateServerLinkCode=1\"+launchmode:x",
            "javascript://roblox.com/games/9",
        ] {
            assert!(read(text).is_err(), "{text}");
        }
        let line = |to: To| to.request();
        assert_eq!(
            line(To::Private(9, code("7"))),
            "RequestPrivateGame&placeId=9&accessCode=&linkCode=7"
        );
        assert_eq!(line(To::Server(9, code("a"))), "RequestGameJob&placeId=9&gameId=a");
        assert_eq!(line(To::Place(9)), "RequestGame&placeId=9&isPlayTogetherGame=false");
    }
}
