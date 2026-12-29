//! What a call has to say in the end: the text an agent reads, and the same as JSON for programs. `play.rs` fills it, `main.rs` prints it.
//!
//! The one idea of the text: agents cut answers with `head` and `tail`, so line 1 holds the verdict and the last line says it again. Long
//! things are cut here, by us, with the name of the file that holds them whole.

use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Its number is the exit code.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "UPPERCASE")]
pub enum Verdict {
    /// Every part passed, and the end of the job was seen.
    Ok = 0,
    /// The agent's code or test did not hold.
    Fail = 1,
    /// The call itself is wrong; nothing ran.
    Bad = 2,
    /// Not over yet.
    Wait = 3,
    /// The owner plays.
    Busy = 4,
    /// Roblox failed, or the place has no helper in it.
    Broken = 5,
    /// Nothing ran: this account gets into no game before the owner has done something for it, a sign-in or Roblox's age check.
    Ticket = 6,
}

impl Verdict {
    fn word(self) -> &'static str {
        ["OK", "FAIL", "BAD", "WAIT", "BUSY", "BROKEN", "TICKET"][self as usize]
    }
}

/// Why a call comes to nothing, as its answer says it. A text alone: something broke.
#[derive(Debug, Clone, PartialEq)]
pub struct No(pub Verdict, pub String);

impl<T: Into<String>> From<T> for No {
    fn from(why: T) -> No {
        No(Verdict::Broken, why.into())
    }
}

/// The call itself is wrong.
pub fn bad(why: impl Into<String>) -> No {
    No(Verdict::Bad, why.into())
}

pub fn busy(why: impl Into<String>) -> No {
    No(Verdict::Busy, why.into())
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Answer {
    pub verdict: Verdict,
    /// One sentence. Empty only for a plain OK.
    pub why: String,
    pub ms: u64,
    pub parts: Vec<Ended>,
    /// What the game logged since the last call, each kind once.
    pub errors: Vec<String>,
    pub warnings: Vec<String>,
    pub pictures: Vec<PathBuf>,
    /// The tester account that played, or was asked about.
    #[serde(default)]
    pub player: Option<u64>,
}

/// One part that came to its end.
#[derive(Debug, Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Ended {
    /// `R[n]`, from 1.
    pub n: usize,
    /// The line of its `--@` in the agent's text.
    pub line: usize,
    /// What it was, in the agent's words: `server`, `click "Buy"`.
    pub what: String,
    pub ms: u64,
    pub value: Option<String>,
    pub error: Option<String>,
    pub picture: Option<PathBuf>,
}

/// Letters for a whole answer: more than that an agent cuts away itself, and not where we would.
const ALL: usize = 8000;

impl From<No> for Answer {
    fn from(No(verdict, why): No) -> Answer {
        Answer::short(verdict, why)
    }
}

impl Answer {
    /// An answer without parts.
    pub fn short(verdict: Verdict, why: impl Into<String>) -> Answer {
        let (parts, errors, warnings, pictures) = (vec![], vec![], vec![], vec![]);
        Answer { verdict, why: why.into(), ms: 0, parts, errors, warnings, pictures, player: None }
    }

    /// `whole`: the file that holds this answer uncut.
    pub fn text(&self, whole: &Path) -> String {
        let word = self.verdict.word();
        let head = if self.why.is_empty() { word.into() } else { format!("{word} {}", self.why) };
        let mut lines = Vec::new();
        for (k, p) in self.parts.iter().enumerate() {
            // The error that ended the job is its reason and stands in the head already
            let told =
                k + 1 == self.parts.len() && p.error.as_ref().is_some_and(|e| self.why.contains(e));
            let error = p.error.as_ref().filter(|_| !told).map(|e| format!("error: {e}"));
            let picture = p.picture.iter().map(|f| f.display().to_string());
            let said: Vec<_> = error.into_iter().chain(p.value.clone()).chain(picture).collect();
            if !said.is_empty() {
                lines.push(format!("R[{}] {}: {}", p.n, p.what, said.join("  ")));
            }
        }
        lines.extend(self.errors.iter().map(|e| format!("game error: {e}")));
        if !self.warnings.is_empty() {
            lines.push(format!("{} warnings of the game: --@ log shows them", self.warnings.len()));
        }
        // The head keeps 1,500 letters whatever else there is: verdict and reason stand in it. The rest shares what is left.
        let mut out = cut(&head, 1500);
        let mut all = out == head;
        if self.ms > 0 {
            let who = self.player.map_or(String::new(), |id| format!(", --as {id}"));
            out += &format!(" ({:.1} s{who})", self.ms as f64 / 1000.0);
        }
        out += "\n";
        let each = (ALL.saturating_sub(out.len()) / lines.len().max(1)).max(120);
        for (n, l) in lines.iter().enumerate() {
            if out.len() + 120 > ALL {
                out += &format!("  and {} lines more\n", lines.len() - n);
                all = false;
                break;
            }
            let short = cut(l, each).replace('\n', "\n    ");
            all &= !short.ends_with('…');
            out += &format!("  {short}\n");
        }
        if !all {
            out += &format!("  whole: {}\n", whole.display());
        }
        if out.lines().count() > 6 {
            out += &format!("= {word}\n");
        }
        out
    }
}

/// Not more than so many letters.
pub fn cut(text: &str, most: usize) -> String {
    let text = text.trim_end();
    let short: String = text.chars().take(most).collect();
    let end = if short.len() < text.len() { "…" } else { "" };
    short + end
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `head -1` and `tail -1` both show a FAIL, and what is too long names its file.
    #[test]
    fn no_verdict_is_lost_when_an_agent_cuts() {
        let mut a = Answer::short(Verdict::Fail, "part 2, line 9: oh");
        let part = Ended { n: 1, what: "server".into(), ..Ended::default() };
        a.parts.push(Ended { value: Some("é".repeat(20_000)), ..part.clone() });
        a.parts.push(Ended { n: 2, error: Some("line 9: oh".into()), ..part });
        a.errors = (0..90).map(|k| format!("Shop:{k}: {}", "x".repeat(300))).collect();
        let t = a.text("C:/live/answer.json".as_ref());
        assert!(t.starts_with("FAIL part 2, line 9: oh\n") && t.ends_with("= FAIL\n"), "{t}");
        assert!(t.contains("whole: C:/live/answer.json") && t.len() < 9_000, "{}", t.len());
        assert!(t.contains("lines more\n") && !t.contains("error: line 9"), "{t}");
        assert_eq!(Answer::short(Verdict::Ok, "").text("a".as_ref()), "OK\n");
    }
}
