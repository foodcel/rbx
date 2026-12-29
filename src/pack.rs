//! Puts the guest into a copy of a place. `rbx pack` writes the copy, `rbx publish` sends it.
//!
//! The one idea: what is ours carries a mark (the attribute `live_helper`), so a second pack replaces it, and a thing of the game that is
//! also called `live` is never touched.

use rbx_dom_weak::types::{Attributes, Ref, Variant};
use rbx_dom_weak::{InstanceBuilder, WeakDom};
use std::hash::{Hash, Hasher};
use std::path::Path;

const NAME: &str = "live";
const MARK: &str = "live_helper";

const PLAY: (&str, &str) = ("Play", include_str!("../guest/play.luau"));
const INPUT: (&str, &str) = ("Input", include_str!("../guest/input.luau"));
const SHOT: (&str, &str) = ("Shot", include_str!("../guest/shot.luau"));
const VM: (&str, &str) = ("VM", include_str!("../guest/vm.luau"));
const SERVER: &str = include_str!("../guest/server.luau");
const CLIENT: &str = include_str!("../guest/client.luau");

fn read(path: &Path, bytes: &[u8]) -> Result<WeakDom, String> {
    let bad = |why: &str| format!("{} {why}", path.display());
    // XML may begin with a mark and spaces
    let text = bytes.strip_prefix(b"\xEF\xBB\xBF").unwrap_or(bytes).trim_ascii_start();
    let dom = if bytes.starts_with(b"<roblox!") {
        rbx_binary::from_reader(bytes).map_err(|e| e.to_string())
    } else if text.starts_with(b"<roblox") || text.starts_with(b"<?xml") {
        let unknown = rbx_xml::DecodePropertyBehavior::ReadUnknown;
        let options = rbx_xml::DecodeOptions::new().property_behavior(unknown);
        rbx_xml::from_reader(text, options).map_err(|e| e.to_string())
    } else {
        return Err(bad("is no Roblox place: it does not begin like one"));
    };
    dom.map_err(|e| bad(&format!("is damaged: {}", e.replace('\n', " "))))
}

/// The same number means: the same file with the same helper in it.
pub fn made_of(bytes: &[u8]) -> u64 {
    let mut all = std::hash::DefaultHasher::new();
    (bytes, SERVER, CLIENT, PLAY, INPUT, SHOT, VM).hash(&mut all);
    all.finish()
}

/// The place with the guest in it, as a .rbxl file. The path is for what goes wrong.
pub fn pack(path: &Path, bytes: &[u8]) -> Result<Vec<u8>, String> {
    let mut dom = read(path, bytes)?;
    let all: Vec<Ref> = dom.descendants().map(|i| i.referent()).collect();
    for r in all {
        if let Some(Variant::String(source)) =
            dom.get_by_ref_mut(r).and_then(|i| i.properties.get_mut(&"Source".into()))
        {
            let ours = with_our_mouse(source);
            // Where the answer was thrown away our words are no whole sentence: such a script stays as it is
            if ours != *source && crate::luau::compile(&ours).is_ok() {
                *source = ours;
            }
        }
    }
    put_in(&mut dom).map_err(|e| format!("{}: {e}", path.display()))?;
    let mut bytes = Vec::new();
    // Roblox has two forms. This one is 1.4 times smaller than the usual LZ4, and an agent waits for the upload
    rbx_binary::Serializer::new()
        .compression_type(rbx_binary::CompressionType::Zstd)
        .serialize(&mut bytes, &dom, dom.root().children())
        .map_err(|e| format!("{} cannot be written again: {e}", path.display()))?;
    Ok(bytes)
}

/// Roblox gives a window that is not the active one no mouse movement at all. So the copy's scripts ask us first (`INPUT.mouse`); no line moves.
fn with_our_mouse(source: &str) -> String {
    const ASK: &str = ":GetMouseDelta()";
    const OURS: &str = "(_G.live_mouse and _G.live_mouse() or ";
    let (mut out, mut rest) = (String::new(), source);
    while let Some(at) = rest.find(ASK) {
        let head = &rest[..at];
        let service = ["\"", "'"].map(|q| format!("game:GetService({q}UserInputService{q})"));
        let from =
            service.iter().find_map(|s| head.strip_suffix(s.as_str())).unwrap_or_else(|| {
                head.trim_end_matches(|c: char| c.is_ascii_alphanumeric() || "_.".contains(c))
            });
        out += from;
        // Without a name in front of it we do not know what is asked; and a second pack changes nothing
        if from.len() == head.len() || from.ends_with(OURS) {
            out += &rest[from.len()..at + ASK.len()];
        } else {
            out += &format!("{OURS}{}{ASK})", &head[from.len()..]);
        }
        rest = &rest[at + ASK.len()..];
    }
    out + rest
}

fn put_in(dom: &mut WeakDom) -> Result<(), String> {
    let marked = |class: &str| {
        let mark = Attributes::new().with(MARK, true);
        InstanceBuilder::new(class).with_name(NAME).with_property("Attributes", mark)
    };
    let script = |class: &str, source: &str, modules: &[(&str, &str)]| {
        let modules = modules.iter().map(|(name, source)| {
            InstanceBuilder::new("ModuleScript").with_name(*name).with_property("Source", *source)
        });
        marked(class).with_property("Source", source).with_children(modules)
    };
    let folder = marked("Folder").with_children([
        InstanceBuilder::new("RemoteEvent").with_name("say"),
        InstanceBuilder::new("RemoteFunction").with_name("ask"),
    ]);
    let ours = [
        ("ReplicatedStorage", folder),
        ("ServerScriptService", script("Script", SERVER, &[PLAY, INPUT])),
        ("ReplicatedFirst", script("LocalScript", CLIENT, &[PLAY, INPUT, SHOT, VM])),
    ];
    for (class, thing) in ours {
        let home = service(dom, class);
        let there: Vec<Ref> = dom.get_by_ref(home).map_or(vec![], |h| h.children().to_vec());
        for child in there {
            let Some(i) = dom.get_by_ref(child).filter(|i| i.name == NAME) else { continue };
            let mark = i.properties.get(&"Attributes".into());
            if !matches!(mark, Some(Variant::Attributes(a)) if a.get(MARK) == Some(&Variant::Bool(true)))
            {
                return Err(format!(
                    "{class} has a {} of the game's own that is called `{NAME}`, and the helper needs this name",
                    i.class
                ));
            }
            dom.destroy(child);
        }
        dom.insert(home, thing);
    }
    let scripts = service(dom, "ServerScriptService");
    let scripts = dom.get_by_ref_mut(scripts).ok_or("no ServerScriptService")?;
    scripts.properties.insert("LoadStringEnabled".into(), Variant::Bool(true));
    Ok(())
}

fn service(dom: &mut WeakDom, class: &str) -> Ref {
    let all = dom.root().children().iter().copied();
    let there = all.into_iter().find(|r| dom.get_by_ref(*r).is_some_and(|i| i.class == class));
    there
        .unwrap_or_else(|| dom.insert(dom.root_ref(), InstanceBuilder::new(class).with_name(class)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn place(things: Vec<InstanceBuilder>) -> WeakDom {
        WeakDom::new(InstanceBuilder::new("DataModel").with_children(things))
    }

    fn bytes(dom: &WeakDom) -> Vec<u8> {
        let mut bytes = vec![];
        rbx_binary::to_writer(&mut bytes, dom, dom.root().children()).unwrap();
        bytes
    }

    /// Red when a second pack leaves two helpers in it, or changes one byte.
    #[test]
    fn twice_is_once() {
        let part = InstanceBuilder::new("Part").with_name("Door");
        let own = InstanceBuilder::new("Script").with_name("Game").with_property("Source", "x()");
        let mut dom = place(vec![
            InstanceBuilder::new("Workspace").with_child(part),
            InstanceBuilder::new("ServerScriptService").with_child(own),
        ]);
        put_in(&mut dom).unwrap();
        let once = bytes(&dom);
        let mut again = rbx_binary::from_reader(once.as_slice()).unwrap();
        put_in(&mut again).unwrap();
        assert!(bytes(&again) == once);
        let names = |class: &str| {
            let home = again.root().children().iter().map(|r| again.get_by_ref(*r).unwrap());
            let home = home.into_iter().find(|i| i.class == class).unwrap();
            let children = home.children().iter().map(|r| again.get_by_ref(*r).unwrap());
            let mut all = vec![];
            for i in children {
                all.push(format!("{} {}", i.class, i.name));
                all.extend(i.children().iter().map(|r| again.get_by_ref(*r).unwrap().name.clone()));
            }
            (all, home.properties.get(&"LoadStringEnabled".into()).cloned())
        };
        assert_eq!(names("ReplicatedStorage").0, ["Folder live", "say", "ask"]);
        let scripts = ["Script Game", "Script live", "Play", "Input"].map(String::from).to_vec();
        assert_eq!(names("ServerScriptService"), (scripts, Some(Variant::Bool(true))));
        assert_eq!(names("ReplicatedFirst").0, ["LocalScript live", "Play", "Input", "Shot", "VM"]);
    }

    /// Red when a game's sum around the call changes, or a second pack wraps it twice.
    #[test]
    fn the_mouse_asks_us_first() {
        let once = with_our_mouse(
            "local d = UIS:GetMouseDelta() * 2\nlocal x = game:GetService(\"UserInputService\"):GetMouseDelta().X\nf():GetMouseDelta()",
        );
        let ours = "(_G.live_mouse and _G.live_mouse() or ";
        assert_eq!(
            once,
            format!(
                "local d = {ours}UIS:GetMouseDelta()) * 2\nlocal x = {ours}game:GetService(\"UserInputService\"):GetMouseDelta()).X\nf():GetMouseDelta()"
            )
        );
        assert_eq!(with_our_mouse(&once), once);
        // A bare call would be no sentence any more: such a script stays as it is
        assert!(crate::luau::compile(&with_our_mouse("UIS:GetMouseDelta()")).is_err());
    }

    #[test]
    fn a_thing_of_the_game_with_our_name_stays() {
        let own = InstanceBuilder::new("Folder").with_name("live");
        let mut dom = place(vec![InstanceBuilder::new("ReplicatedStorage").with_child(own)]);
        assert!(put_in(&mut dom).unwrap_err().contains("ReplicatedStorage has a Folder"));
    }
}
