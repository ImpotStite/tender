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

        // Relations & comparaisons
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

        // Fonctions classiques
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

pub(in crate::ui) fn clean_latex_math(raw: &str) -> String {
    let chars: Vec<char> = raw.chars().collect();
    let len = chars.len();
    let mut out = String::new();
    let mut i = 0;

    while i < len {
        let ch = chars[i];

        // Macro starting with a backslash: \command
        if ch == '\\' && i + 1 < len {
            let next = chars[i + 1];
            // Non-alphabetic macro
            if !next.is_alphabetic() {
                match next {
                    '{' => {
                        out.push('{');
                        i += 2;
                        continue;
                    }
                    '}' => {
                        out.push('}');
                        i += 2;
                        continue;
                    }
                    ',' | ';' | ':' | ' ' => {
                        out.push(' ');
                        i += 2;
                        continue;
                    }
                    '!' => {
                        i += 2;
                        continue;
                    }
                    '\\' => {
                        out.push(' ');
                        i += 2;
                        continue;
                    }
                    _ => {
                        out.push(next);
                        i += 2;
                        continue;
                    }
                }
            }

            // Extract alphabetic command name
            let mut j = i + 1;
            while j < len && chars[j].is_alphabetic() {
                j += 1;
            }
            let cmd: String = chars[i + 1..j].iter().collect();
            i = j;

            // Commands with specific arguments
            match cmd.as_str() {
                "boxed" => {
                    if let Some((content, next_idx)) = read_braced_content(&chars, i) {
                        let cleaned_inner = clean_latex_math(&content);
                        out.push_str(&format!("[{}]", cleaned_inner.trim()));
                        i = next_idx;
                        continue;
                    }
                }
                "text" | "mathrm" | "mathbf" | "mathit" | "textbf" | "textit" | "textrm" => {
                    if let Some((content, next_idx)) = read_braced_content(&chars, i) {
                        out.push_str(&content);
                        i = next_idx;
                        continue;
                    }
                }
                "mathbb" => {
                    if let Some((content, next_idx)) = read_braced_content(&chars, i) {
                        let sym = match content.trim() {
                            "R" => "ℝ",
                            "N" => "ℕ",
                            "Z" => "ℤ",
                            "Q" => "ℚ",
                            "C" => "ℂ",
                            "P" => "ℙ",
                            other => other,
                        };
                        out.push_str(sym);
                        i = next_idx;
                        continue;
                    }
                }
                "sqrt" => {
                    let mut cur = i;
                    while cur < len && chars[cur].is_whitespace() {
                        cur += 1;
                    }
                    let mut root_deg = String::new();
                    if cur < len && chars[cur] == '[' {
                        if let Some(close_b) = chars[cur + 1..].iter().position(|&c| c == ']') {
                            let deg: String = chars[cur + 1..cur + 1 + close_b].iter().collect();
                            for sc in deg.chars() {
                                if let Some(sup) = to_superscript_char(sc) {
                                    root_deg.push(sup);
                                } else {
                                    root_deg.push(sc);
                                }
                            }
                            cur = cur + 1 + close_b + 1;
                        }
                    }
                    if let Some((content, next_idx)) = read_braced_content(&chars, cur) {
                        let cleaned_inner = clean_latex_math(&content);
                        if root_deg.is_empty() {
                            out.push_str(&format!("√({})", cleaned_inner.trim()));
                        } else {
                            out.push_str(&format!("{root_deg}√({})", cleaned_inner.trim()));
                        }
                        i = next_idx;
                        continue;
                    }
                }
                "frac" => {
                    if let Some((num, next_idx)) = read_braced_content(&chars, i) {
                        if let Some((den, final_idx)) = read_braced_content(&chars, next_idx) {
                            let clean_num = clean_latex_math(&num);
                            let clean_den = clean_latex_math(&den);
                            let num_s = clean_num.trim();
                            let den_s = clean_den.trim();
                            let num_wrapped = if num_s.contains(' ')
                                || num_s.contains('+')
                                || num_s.contains('-')
                            {
                                format!("({num_s})")
                            } else {
                                num_s.to_string()
                            };
                            let den_wrapped = if den_s.contains(' ')
                                || den_s.contains('+')
                                || den_s.contains('-')
                            {
                                format!("({den_s})")
                            } else {
                                den_s.to_string()
                            };
                            out.push_str(&format!("{num_wrapped}/{den_wrapped}"));
                            i = final_idx;
                            continue;
                        }
                    }
                }
                "pmod" => {
                    if let Some((content, next_idx)) = read_braced_content(&chars, i) {
                        let cleaned_inner = clean_latex_math(&content);
                        out.push_str(&format!("(mod {})", cleaned_inner.trim()));
                        i = next_idx;
                        continue;
                    }
                }
                "left" | "right" => {
                    while i < len && chars[i].is_whitespace() {
                        i += 1;
                    }
                    if i < len {
                        let delim = chars[i];
                        if delim != '.' {
                            out.push(delim);
                        }
                        i += 1;
                    }
                    continue;
                }
                _ => {}
            }

            if let Some(replacement) = lookup_latex_symbol(&cmd) {
                out.push_str(replacement);
                continue;
            }

            // Fallback: command name without a backslash
            out.push_str(&cmd);
            continue;
        }

        // Superscript: ^
        if ch == '^' {
            if i + 1 < len {
                if chars[i + 1] == '{' {
                    if let Some((content, next_idx)) = read_braced_content(&chars, i + 1) {
                        let mut converted = String::new();
                        let mut all_ok = true;
                        for sc in content.chars() {
                            if let Some(super_char) = to_superscript_char(sc) {
                                converted.push(super_char);
                            } else {
                                all_ok = false;
                                break;
                            }
                        }
                        if all_ok && !converted.is_empty() {
                            out.push_str(&converted);
                        } else {
                            out.push_str(&format!("^({})", content));
                        }
                        i = next_idx;
                        continue;
                    }
                } else if let Some(super_char) = to_superscript_char(chars[i + 1]) {
                    out.push(super_char);
                    i += 2;
                    continue;
                }
            }
            out.push('^');
            i += 1;
            continue;
        }

        // Subscript: _
        if ch == '_' {
            if i + 1 < len {
                if chars[i + 1] == '{' {
                    if let Some((content, next_idx)) = read_braced_content(&chars, i + 1) {
                        let mut converted = String::new();
                        let mut all_ok = true;
                        for sc in content.chars() {
                            if let Some(sub_char) = to_subscript_char(sc) {
                                converted.push(sub_char);
                            } else {
                                all_ok = false;
                                break;
                            }
                        }
                        if all_ok && !converted.is_empty() {
                            out.push_str(&converted);
                        } else {
                            out.push_str(&format!("_({})", content));
                        }
                        i = next_idx;
                        continue;
                    }
                } else if let Some(sub_char) = to_subscript_char(chars[i + 1]) {
                    out.push(sub_char);
                    i += 2;
                    continue;
                }
            }
            out.push('_');
            i += 1;
            continue;
        }

        out.push(ch);
        i += 1;
    }

    out
}
