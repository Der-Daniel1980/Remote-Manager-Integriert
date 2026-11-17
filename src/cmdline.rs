//! Kommandozeilen: Quoting nach Windows-Regeln (CommandLineToArgvW) und einfaches Zerlegen von Parametertexten.

pub fn quote(arg: &str) -> String {
    if !arg.is_empty() && !arg.contains([' ', '\t', '\n', '\x0b', '"']) {
        return arg.to_string();
    }
    let mut s = String::from("\"");
    let mut backslashes = 0;
    for c in arg.chars() {
        if c == '\\' {
            backslashes += 1;
            continue;
        }
        if c == '"' {
            s.push_str(&"\\".repeat(backslashes * 2 + 1));
            s.push('"');
        } else {
            s.push_str(&"\\".repeat(backslashes));
            s.push(c);
        }
        backslashes = 0;
    }
    s.push_str(&"\\".repeat(backslashes * 2));
    s.push('"');
    s
}

pub fn join<S: AsRef<str>>(args: &[S]) -> String {
    args.iter().map(|a| quote(a.as_ref())).collect::<Vec<_>>().join(" ")
}

/// Zerlegt an Leerzeichen, "…" hält Werte mit Leerzeichen zusammen
pub fn split(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let (mut in_quotes, mut has) = (false, false);
    for c in text.chars() {
        if c == '"' {
            in_quotes = !in_quotes;
            has = true;
            continue;
        }
        if !in_quotes && c.is_whitespace() {
            if has {
                out.push(std::mem::take(&mut cur));
                has = false;
            }
            continue;
        }
        cur.push(c);
        has = true;
    }
    if has {
        out.push(cur);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quoting() {
        assert_eq!(quote("abc"), "abc");
        assert_eq!(quote("a b"), "\"a b\"");
        assert_eq!(quote(""), "\"\"");
        assert_eq!(quote("a\"b"), "\"a\\\"b\"");
        assert_eq!(quote("C:\\Pfad mit\\"), "\"C:\\Pfad mit\\\\\"");
        assert_eq!(split("-o \"ProxyCommand=a b\" -v"), vec!["-o", "ProxyCommand=a b", "-v"]);
    }
}
