fn to_superscript_char(c: char) -> Option<char> {
    match c {
        '0' => Some('⁰'),
        '1' => Some('¹'),
        '2' => Some('²'),
        '3' => Some('³'),
        '4' => Some('⁴'),
        '5' => Some('⁵'),
        '6' => Some('⁶'),
        '7' => Some('⁷'),
        '8' => Some('⁸'),
        '9' => Some('⁹'),
        '+' => Some('⁺'),
        '-' | '−' => Some('⁻'),
        '=' => Some('⁼'),
        '(' => Some('⁽'),
        ')' => Some('⁾'),
        'n' => Some('ⁿ'),
        'i' => Some('ⁱ'),
        'x' => Some('ˣ'),
        'a' => Some('ᵃ'),
        'b' => Some('ᵇ'),
        'c' => Some('ᶜ'),
        'd' => Some('ᵈ'),
        'e' => Some('ᵉ'),
        'f' => Some('ᶠ'),
        'g' => Some('ᵍ'),
        'h' => Some('ʰ'),
        'j' => Some('ʲ'),
        'k' => Some('ᵏ'),
        'l' => Some('ˡ'),
        'm' => Some('ᵐ'),
        'o' => Some('ᵒ'),
        'p' => Some('ᵖ'),
        'r' => Some('ʳ'),
        's' => Some('ˢ'),
        't' => Some('ᵗ'),
        'u' => Some('ᵘ'),
        'v' => Some('ᵛ'),
        'w' => Some('ʷ'),
        'y' => Some('ʸ'),
        'z' => Some('ᶻ'),
        _ => None,
    }
}

fn to_subscript_char(c: char) -> Option<char> {
    match c {
        '0' => Some('₀'),
        '1' => Some('₁'),
        '2' => Some('₂'),
        '3' => Some('₃'),
        '4' => Some('₄'),
        '5' => Some('₅'),
        '6' => Some('₆'),
        '7' => Some('₇'),
        '8' => Some('₈'),
        '9' => Some('₉'),
        '+' => Some('₊'),
        '-' | '−' => Some('₋'),
        '=' => Some('₌'),
        '(' => Some('₍'),
        ')' => Some('₎'),
        'a' => Some('ₐ'),
        'e' => Some('ₑ'),
        'h' => Some('ₕ'),
        'i' => Some('ᵢ'),
        'j' => Some('ⱼ'),
        'k' => Some('ₖ'),
        'l' => Some('ₗ'),
        'm' => Some('ₘ'),
        'n' => Some('ₙ'),
        'o' => Some('ₒ'),
        'p' => Some('ₚ'),
        'r' => Some('ᵣ'),
        's' => Some('ₛ'),
        't' => Some('ₜ'),
        'u' => Some('ᵤ'),
        'v' => Some('ᵥ'),
        'x' => Some('ₓ'),
        _ => None,
    }
}

fn read_braced_content(chars: &[char], start: usize) -> Option<(String, usize)> {
    let mut i = start;
    while i < chars.len() && chars[i].is_whitespace() {
        i += 1;
    }
    if i >= chars.len() || chars[i] != '{' {
        return None;
    }
    let mut depth = 1;
    let mut content = String::new();
    i += 1;
    while i < chars.len() {
        match chars[i] {
            '{' => {
                depth += 1;
                content.push('{');
            }
            '}' => {
                depth -= 1;
                if depth == 0 {
                    return Some((content, i + 1));
                }
                content.push('}');
            }
            c => content.push(c),
        }
        i += 1;
    }
    None
}

fn lookup_latex_symbol(cmd: &str) -> Option<&'static str> {
    match cmd {
        // Arithmetic operations
        "times" => Some("×"),
        "cdot" => Some("·"),
        "div" => Some("÷"),
        "pm" => Some("±"),
        "mp" => Some("∓"),
        "circ" => Some("∘"),
        "bullet" => Some("•"),
        "star" | "ast" => Some("⋆"),

        // Relations
        "leq" | "le" => Some("≤"),
        "geq" | "ge" => Some("≥"),
        "neq" | "ne" => Some("≠"),
        "approx" => Some("≈"),
        "equiv" => Some("≡"),
        "sim" => Some("∼"),
        "cong" => Some("≅"),
        "propto" => Some("∝"),
        "parallel" => Some("∥"),
        "perp" => Some("⊥"),

        // Arrows and implications
        "iff" | "Leftrightarrow" => Some("⇔"),
        "Rightarrow" => Some("⇒"),
        "Leftarrow" => Some("⇐"),
        "rightarrow" | "to" => Some("→"),
        "leftarrow" => Some("←"),
        "leftrightarrow" => Some("↔"),
        "mapsto" => Some("↦"),
        "uparrow" => Some("↑"),
        "downarrow" => Some("↓"),

        // Logic and set theory
        "forall" => Some("∀"),
        "exists" => Some("∃"),
        "nexists" => Some("∄"),
        "in" => Some("∈"),
        "notin" => Some("∉"),
        "subset" => Some("⊂"),
        "subseteq" => Some("⊆"),
        "supset" => Some("⊃"),
        "supseteq" => Some("⊇"),
        "cup" => Some("∪"),
        "cap" => Some("∩"),
        "setminus" => Some("∖"),
        "emptyset" => Some("∅"),
        "land" => Some("∧"),
        "lor" => Some("∨"),
        "neg" => Some("¬"),

        // Calculus and large operators
        "sum" => Some("∑"),
        "prod" => Some("∏"),
        "int" => Some("∫"),
        "iint" => Some("∬"),
        "iiint" => Some("∭"),
        "oint" => Some("∮"),
        "partial" => Some("∂"),
        "nabla" => Some("∇"),
        "infty" => Some("∞"),

        // Named functions
        "gcd" => Some("gcd"),
        "pgcd" => Some("pgcd"),
        "deg" => Some("deg"),
        "det" => Some("det"),
        "dim" => Some("dim"),
        "ker" => Some("ker"),
        "ln" => Some("ln"),
        "log" => Some("log"),
        "exp" => Some("exp"),
        "sin" => Some("sin"),
        "cos" => Some("cos"),
        "tan" => Some("tan"),
        "arcsin" => Some("arcsin"),
        "arccos" => Some("arccos"),
        "arctan" => Some("arctan"),
        "sinh" => Some("sinh"),
        "cosh" => Some("cosh"),
        "tanh" => Some("tanh"),
        "max" => Some("max"),
        "min" => Some("min"),
        "sup" => Some("sup"),
        "inf" => Some("inf"),
        "lim" => Some("lim"),
        "mod" | "bmod" => Some("mod"),

        // Lowercase Greek letters
        "alpha" => Some("α"),
        "beta" => Some("β"),
        "gamma" => Some("γ"),
        "delta" => Some("δ"),
        "epsilon" | "varepsilon" => Some("ε"),
        "zeta" => Some("ζ"),
        "eta" => Some("η"),
        "theta" | "vartheta" => Some("θ"),
        "iota" => Some("ι"),
        "kappa" => Some("κ"),
        "lambda" => Some("λ"),
        "mu" => Some("μ"),
        "nu" => Some("ν"),
        "xi" => Some("ξ"),
        "pi" | "varpi" => Some("π"),
        "rho" | "varrho" => Some("ρ"),
        "sigma" | "varsigma" => Some("σ"),
        "tau" => Some("τ"),
        "upsilon" => Some("υ"),
        "phi" | "varphi" => Some("φ"),
        "chi" => Some("χ"),
        "psi" => Some("ψ"),
        "omega" => Some("ω"),

        // Uppercase Greek letters
        "Gamma" => Some("Γ"),
        "Delta" => Some("Δ"),
        "Theta" => Some("Θ"),
        "Lambda" => Some("Λ"),
        "Xi" => Some("Ξ"),
        "Pi" => Some("Π"),
        "Sigma" => Some("Σ"),
        "Upsilon" => Some("Υ"),
        "Phi" => Some("Φ"),
        "Psi" => Some("Ψ"),
        "Omega" => Some("Ω"),

        // Parentheses and spacing
        "langle" => Some("⟨"),
        "rangle" => Some("⟩"),
        "quad" => Some("  "),
        "qquad" => Some("    "),

        _ => None,
    }
}

fn wrap_operand(text: &str) -> String {
    let text = text.trim();
    if text.contains([' ', '+', '-']) {
        format!("({text})")
    } else {
        text.to_string()
    }
}

/// Renders the body of `^{...}` or `_{...}` with Unicode scripts when every
/// character has one, and as `^(...)` or `_(...)` otherwise.
fn script(content: &str, marker: char, map: fn(char) -> Option<char>) -> String {
    let content = clean_latex_math(content);
    match content.chars().map(map).collect::<Option<String>>() {
        Some(converted) if !converted.is_empty() => converted,
        _ => format!("{marker}({})", content.trim()),
    }
}

fn command_with_args(cmd: &str, chars: &[char], start: usize) -> Option<(String, usize)> {
    let braced = || read_braced_content(chars, start);
    match cmd {
        "boxed" => {
            braced().map(|(body, end)| (format!("[{}]", clean_latex_math(&body).trim()), end))
        }
        "text" | "mathrm" | "mathbf" | "mathit" | "textbf" | "textit" | "textrm" => braced(),
        "mathbb" => braced().map(|(body, end)| {
            let symbol = match body.trim() {
                "R" => "ℝ",
                "N" => "ℕ",
                "Z" => "ℤ",
                "Q" => "ℚ",
                "C" => "ℂ",
                "P" => "ℙ",
                other => other,
            };
            (symbol.to_string(), end)
        }),
        "pmod" => {
            braced().map(|(body, end)| (format!("(mod {})", clean_latex_math(&body).trim()), end))
        }
        "frac" => {
            let (num, after_num) = braced()?;
            let (den, end) = read_braced_content(chars, after_num)?;
            let num = wrap_operand(&clean_latex_math(&num));
            let den = wrap_operand(&clean_latex_math(&den));
            Some((format!("{num}/{den}"), end))
        }
        "sqrt" => {
            let mut cur = start;
            while chars.get(cur).is_some_and(|c| c.is_whitespace()) {
                cur += 1;
            }
            let mut degree = String::new();
            if chars.get(cur) == Some(&'[') {
                if let Some(close) = chars[cur + 1..].iter().position(|&c| c == ']') {
                    degree = chars[cur + 1..cur + 1 + close]
                        .iter()
                        .map(|&c| to_superscript_char(c).unwrap_or(c))
                        .collect();
                    cur += close + 2;
                }
            }
            let (body, end) = read_braced_content(chars, cur)?;
            Some((
                format!("{degree}√({})", clean_latex_math(&body).trim()),
                end,
            ))
        }
        _ => None,
    }
}

pub(in crate::ui) fn clean_latex_math(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    let len = chars.len();
    let mut out = String::new();
    let mut i = 0;

    while i < len {
        let ch = chars[i];

        if ch == '\\' && i + 1 < len {
            let next = chars[i + 1];
            if !next.is_alphabetic() {
                match next {
                    ',' | ';' | ':' | ' ' | '\\' => out.push(' '),
                    '!' => {}
                    other => out.push(other),
                }
                i += 2;
                continue;
            }

            let mut end = i + 1;
            while end < len && chars[end].is_alphabetic() {
                end += 1;
            }
            let cmd: String = chars[i + 1..end].iter().collect();
            i = end;

            if let Some((rendered, next)) = command_with_args(&cmd, &chars, i) {
                out.push_str(&rendered);
                i = next;
            } else if cmd == "left" || cmd == "right" {
                while i < len && chars[i].is_whitespace() {
                    i += 1;
                }
                // Escaped delimiters such as `\{` or `\langle` are rendered on the next pass.
                if i < len && chars[i] != '\\' {
                    if chars[i] != '.' {
                        out.push(chars[i]);
                    }
                    i += 1;
                }
            } else {
                out.push_str(lookup_latex_symbol(&cmd).unwrap_or(&cmd));
            }
            continue;
        }

        if (ch == '^' || ch == '_') && i + 1 < len {
            let map = if ch == '^' {
                to_superscript_char
            } else {
                to_subscript_char
            };
            if let Some((body, next)) = read_braced_content(&chars, i + 1) {
                out.push_str(&script(&body, ch, map));
                i = next;
                continue;
            }
            if let Some(converted) = map(chars[i + 1]) {
                out.push(converted);
                i += 2;
                continue;
            }
        }

        out.push(ch);
        i += 1;
    }

    out
}
