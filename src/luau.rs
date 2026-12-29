//! Luau to bytecode, for the player's side of a published game: it has no `loadstring`. The compiler also finds every spelling error before
//! anything is sent.

/// Line info stays in it (level 1), and nothing is inlined, so an error names its own line. An error: line and what is wrong.
pub fn compile(source: &str) -> Result<Vec<u8>, (usize, String)> {
    let compiler = mlua::chunk::Compiler::new().set_optimization_level(1).set_debug_level(1);
    compiler.compile(source).map_err(|e| {
        let text = match e {
            mlua::Error::SyntaxError { message, .. } => message,
            other => other.to_string(),
        };
        // `:12: Expected ...` or `12: Expected ...`
        let said = text.trim_start_matches(':').split_once(':');
        match said.and_then(|(line, why)| Some((line.trim().parse().ok()?, why.trim().into()))) {
            Some(known) => known,
            None => (1, text),
        }
    })
}

/// The agent's text as a chunk that is called with (R, print, onscreen) and gives back one function. Its lines keep their numbers.
pub fn chunk(line: usize, body: &str) -> String {
    let down = "\n".repeat(line.saturating_sub(1));
    format!("local R, print, onscreen = ... return function(...) {down}{body}\nend")
}

/// Code and `until` of one part. Each is looked at alone first: in our chunk an `end` too many would close our own function.
pub fn part(line: usize, code: &str, until: Option<&str>) -> Result<[Vec<u8>; 2], String> {
    let down = "\n".repeat(line.saturating_sub(1));
    let mut bodies = vec![(code.trim_end().to_string(), code.to_string())];
    // Without brackets: `onscreen` gives a second value, why not, and they would drop it
    bodies.extend(until.map(|u| format!("return {u}")).map(|u| (u.clone(), u)));
    let mut out = [vec![], vec![]];
    for (k, (alone, body)) in bodies.iter().enumerate() {
        let made = compile(&format!("{down}{alone}")).and_then(|_| compile(&chunk(line, body)));
        out[k] = made.map_err(|(at, why)| format!("line {at}: {why}"))?;
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spelling_has_the_agents_line() {
        let e = part(4, "\nlocal x = \nreturn x )", None).unwrap_err();
        assert!(e.starts_with("line 6: "), "{e}");
        let e = part(3, "\nend while true do", None).unwrap_err();
        assert!(e.starts_with("line 4: "), "{e}");
        let e = part(9, "", Some("x ==")).unwrap_err();
        assert!(e.starts_with("line 9: ") || e.starts_with("line 10: "), "{e}");
        let e = part(3, "\nlocal x =\n\n", None).unwrap_err();
        assert!(e.starts_with("line 4: "), "the end of the part is no line of the next one: {e}");
        assert!(part(9, "\nreturn 1 -- one", Some("x -- why")).is_ok());
        assert!(part(9, "", Some("false, 'why'")).is_ok(), "a condition loses its reason");
    }

    /// Red when the guest does not read what this compiler writes, or when an error in the game loses its line.
    #[test]
    fn the_guest_runs_it() {
        let lua = mlua::Lua::new();
        let vm: mlua::Function = lua.load(include_str!("../guest/vm.luau")).eval().unwrap();
        let code = "\nlocal t = { b = R[1] }\nfor i = 1, 3 do t.b += i end\nif t.b == 10 then return `{t.b} is ten` end\nlocal n = nil\nreturn n.x";
        let [code, _] = part(5, code, None).unwrap();
        assert!((3..=14).contains(&code[0]), "bytecode version {}", code[0]);
        let run = lua.load(
            "local VM, code, one = ... return pcall(VM(code, getfenv())({ one }, print, nil))",
        );
        let run = run.into_function().unwrap();
        let code = lua.create_string(&code).unwrap();
        let (good, said): (bool, String) = run.call((&vm, &code, 4)).unwrap();
        assert_eq!((good, &*said), (true, "10 is ten"));
        let (good, said): (bool, String) = run.call((&vm, &code, 5)).unwrap();
        assert!(!good && said.contains("job:10: "), "{said}");
    }
}
