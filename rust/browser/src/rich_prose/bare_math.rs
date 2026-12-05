use super::whitespace;
use js_sys::RegExp;

thread_local! {
    static GREEK: RegExp = RegExp::new(r"\p{Script=Greek}", "u");
    static MARK: RegExp = RegExp::new(r"\p{M}", "u");
}

fn math_letter(ch: char) -> bool {
    !ch.is_ascii()
        && (matches!(ch, '\u{2102}'..='\u{2149}' | '\u{1d400}'..='\u{1d7ff}')
            || GREEK.with(|regex| regex.test(ch.encode_utf8(&mut [0; 4]))))
}

fn unicode_script(ch: char) -> bool {
    matches!(
        ch,
        '²' | '³' | '¹' | 'ʰ' | 'ʲ' | 'ʳ' | 'ʷ' | 'ʸ'
            | '\u{02e1}'..='\u{02e3}' | '\u{1d2c}'..='\u{1d6a}'
            | '\u{1d9c}' | '\u{1da0}' | '\u{1dbb}' | '\u{1dbf}'
            | '\u{2070}'..='\u{209f}' | '\u{2c7c}' | '\u{2c7d}'
    )
}

fn combining_mark(ch: char) -> bool {
    !ch.is_ascii() && MARK.with(|regex| regex.test(ch.encode_utf8(&mut [0; 4])))
}

fn math_operator(ch: char) -> bool {
    matches!(
        ch,
        '\u{2200}'..='\u{22ff}' | '\u{27c0}'..='\u{27ef}' | '\u{2190}'..='\u{21d4}'
            | '±' | '×' | '÷' | '·'
    )
}

fn math_word(word: &str) -> bool {
    matches!(
        word,
        "sin"
            | "cos"
            | "tan"
            | "cot"
            | "sec"
            | "csc"
            | "sinh"
            | "cosh"
            | "tanh"
            | "log"
            | "ln"
            | "exp"
            | "lim"
            | "sup"
            | "inf"
            | "max"
            | "min"
            | "det"
            | "dim"
            | "ker"
            | "gcd"
            | "lcm"
            | "arg"
            | "Pr"
            | "Re"
            | "Im"
            | "mod"
            | "conj"
            | "area"
            | "rank"
            | "tr"
            | "diag"
            | "card"
            | "alpha"
            | "beta"
            | "gamma"
            | "delta"
            | "epsilon"
            | "theta"
            | "lambda"
            | "lam"
            | "mu"
            | "nu"
            | "xi"
            | "pi"
            | "rho"
            | "sigma"
            | "tau"
            | "phi"
            | "psi"
            | "omega"
            | "TV"
    )
}

fn math_command(command: &str) -> bool {
    matches!(
        command,
        "frac"
            | "dfrac"
            | "tfrac"
            | "binom"
            | "sqrt"
            | "sum"
            | "prod"
            | "coprod"
            | "int"
            | "iint"
            | "iiint"
            | "oint"
            | "lim"
            | "limits"
            | "nolimits"
            | "left"
            | "right"
            | "big"
            | "Big"
            | "bigg"
            | "Bigg"
            | "mathbb"
            | "mathcal"
            | "mathscr"
            | "mathfrak"
            | "mathrm"
            | "mathbf"
            | "mathit"
            | "mathsf"
            | "mathtt"
            | "text"
            | "operatorname"
            | "overline"
            | "underline"
            | "overbrace"
            | "underbrace"
            | "hat"
            | "widehat"
            | "bar"
            | "vec"
            | "dot"
            | "ddot"
            | "tilde"
            | "widetilde"
            | "substack"
            | "boxed"
            | "infty"
            | "partial"
            | "nabla"
            | "forall"
            | "exists"
            | "in"
            | "notin"
            | "subset"
            | "subseteq"
            | "supset"
            | "supseteq"
            | "cup"
            | "cap"
            | "setminus"
            | "le"
            | "leq"
            | "ge"
            | "geq"
            | "ne"
            | "neq"
            | "equiv"
            | "approx"
            | "sim"
            | "simeq"
            | "cong"
            | "propto"
            | "times"
            | "cdot"
            | "div"
            | "pm"
            | "mp"
            | "to"
            | "mapsto"
            | "rightarrow"
            | "leftarrow"
            | "Rightarrow"
            | "Leftarrow"
            | "leftrightarrow"
            | "Leftrightarrow"
            | "alpha"
            | "beta"
            | "gamma"
            | "delta"
            | "epsilon"
            | "varepsilon"
            | "theta"
            | "vartheta"
            | "lambda"
            | "mu"
            | "nu"
            | "xi"
            | "pi"
            | "rho"
            | "sigma"
            | "tau"
            | "phi"
            | "varphi"
            | "chi"
            | "psi"
            | "omega"
            | "Gamma"
            | "Delta"
            | "Theta"
            | "Lambda"
            | "Xi"
            | "Pi"
            | "Sigma"
            | "Phi"
            | "Psi"
            | "Omega"
            | "sin"
            | "cos"
            | "tan"
            | "log"
            | "ln"
            | "exp"
            | "max"
            | "min"
            | "sup"
            | "inf"
            | "det"
            | "dim"
            | "ker"
            | "quad"
            | "qquad"
            | "ldots"
            | "cdots"
            | "dots"
    )
}

fn ascii_word(text: &str) -> &str {
    let end = text.bytes().take_while(u8::is_ascii_alphabetic).count();
    &text[..end]
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum Token {
    Operand,
    Operator,
    Command,
    Script,
    Open,
    Close,
}

/// Returns the candidate end in bytes and whether it can be rendered as math.
/// A rejected candidate still consumes its source so its suffix stays plain.
pub(super) fn bare_math(text: &str, start: usize) -> Option<(usize, bool)> {
    let previous = text[..start].chars().next_back();
    if previous.is_some_and(|ch| {
        // The original boundary rule inspects the preceding UTF-16 code unit.
        ch.len_utf16() == 1
            && (ch.is_ascii_alphanumeric()
                || matches!(ch, '_' | '.' | '/' | '\\' | '@' | ':' | '^')
                || math_letter(ch)
                || unicode_script(ch)
                || combining_mark(ch))
    }) {
        return None;
    }
    let first = text[start..].chars().next()?;
    if !(first.is_ascii_alphanumeric()
        || matches!(first, '\\' | '(' | '[' | '|' | '+' | '‖' | '-')
        || math_letter(first)
        || math_operator(first))
    {
        return None;
    }

    let mut index = start;
    let mut clear = false;
    let mut operand = false;
    let mut rejected = false;
    let mut tex = false;
    let mut scriptable = false;
    let mut last = Token::Open;
    let mut brackets = Vec::new();

    while let Some(ch) = text[index..].chars().next() {
        let next = index + ch.len_utf8();
        if ch.is_ascii_alphabetic() {
            let word = ascii_word(&text[index..]);
            if word.len() > 1 && !math_word(word) && !brackets.contains(&'}') {
                if brackets.is_empty() {
                    if index == start {
                        index += word.len();
                    }
                    break;
                }
                // A two-letter product is unambiguous inside an inner product or norm.
                if word.len() != 2 || !brackets.iter().any(|close| matches!(close, '⟩' | '‖')) {
                    rejected = true;
                }
            }
            index += word.len();
            operand = true;
            scriptable = true;
            last = Token::Operand;
            continue;
        }
        if ch.is_ascii_digit() || math_letter(ch) || matches!(ch, '∞' | '∅' | '⊤' | '⊥') {
            index = next;
            operand = true;
            scriptable = true;
            last = Token::Operand;
            continue;
        }
        if unicode_script(ch) {
            rejected |= !scriptable;
            clear = true;
            index = next;
            last = Token::Operand;
            continue;
        }
        if scriptable && combining_mark(ch) {
            clear = true;
            index = next;
            continue;
        }

        match ch {
            '\\' => {
                let command = ascii_word(&text[next..]);
                if command.is_empty() {
                    break;
                }
                rejected |= !math_command(command);
                index = next + command.len();
                clear = true;
                tex = true;
                scriptable = true;
                last = Token::Command;
            }
            '_' | '^' => {
                rejected |= !scriptable;
                let after = &text[next..];
                if after.starts_with('{') {
                    clear = true;
                    index = next;
                    last = Token::Script;
                    continue;
                }
                // Unbraced TeX scripts take one token. E_qX continues with X as a factor.
                let script_len = after.bytes().take_while(u8::is_ascii_alphanumeric).count();
                if script_len > 0 {
                    let followed_by_factor =
                        matches!(&after.as_bytes()[..script_len], [b'a'..=b'z', b'A'..=b'Z']);
                    rejected |= script_len != 1 && !followed_by_factor;
                    index = next + if followed_by_factor { 1 } else { script_len };
                    operand = true;
                    scriptable = true;
                    last = Token::Operand;
                    continue;
                }
                rejected |= !after.starts_with('\\');
                index = next;
                last = Token::Script;
            }
            '‖' => {
                clear = true;
                index = next;
                if brackets.last() == Some(&ch) {
                    brackets.pop();
                    operand = true;
                    scriptable = true;
                    last = Token::Close;
                } else {
                    brackets.push(ch);
                    scriptable = false;
                    last = Token::Open;
                }
            }
            '(' | '[' | '{' | '⟨' => {
                // Ordinary braces come from source text. TeX groups can hide their visible braces.
                if ch == '{'
                    && !matches!(last, Token::Script | Token::Command)
                    && !(tex && last == Token::Close)
                    && !brackets.contains(&'}')
                {
                    rejected = true;
                }
                clear |= ch == '⟨';
                brackets.push(match ch {
                    '(' => ')',
                    '[' => ']',
                    '⟨' => '⟩',
                    _ => '}',
                });
                index = next;
                scriptable = false;
                last = Token::Open;
            }
            ')' | ']' | '}' | '⟩' => {
                if brackets.last() != Some(&ch) {
                    if brackets.is_empty() {
                        break;
                    }
                    rejected = true;
                    index = next;
                    continue;
                }
                brackets.pop();
                index = next;
                operand = true;
                scriptable = true;
                last = Token::Close;
            }
            ch if whitespace(ch) => {
                if matches!(ch, '\n' | '\r') {
                    break;
                }
                let remaining = text[index..].trim_start_matches(whitespace);
                let Some(after) = remaining.chars().next() else {
                    break;
                };
                if brackets.is_empty() {
                    let word = ascii_word(remaining);
                    if (word.len() > 1 && !math_word(word))
                        || !(after.is_ascii_alphanumeric()
                            || matches!(
                                after,
                                '\\' | '('
                                    | '+'
                                    | '*'
                                    | '/'
                                    | '='
                                    | '<'
                                    | '>'
                                    | '|'
                                    | '^'
                                    | '_'
                                    | '‖'
                                    | '-'
                            )
                            || math_letter(after)
                            || unicode_script(after)
                            || math_operator(after))
                    {
                        break;
                    }
                }
                index = next;
            }
            '.' if index > 0
                && text.as_bytes()[index - 1].is_ascii_digit()
                && text.as_bytes().get(next).is_some_and(u8::is_ascii_digit) =>
            {
                index = next;
            }
            '|' | '′' | '\'' => index = next,
            ',' | ';' | ':' | '&' if !brackets.is_empty() => {
                index = next;
                scriptable = false;
                last = Token::Operator;
            }
            ch if matches!(ch, '+' | '*' | '/' | '=' | '<' | '>' | '-') || math_operator(ch) => {
                clear |= math_operator(ch);
                index = next;
                scriptable = matches!(
                    ch,
                    '∑' | '∏' | '∐' | '∫' | '∬' | '∭' | '∮' | '⋃' | '⋂' | '√'
                );
                last = Token::Operator;
            }
            ch if tex && brackets.contains(&'}') && !matches!(ch, '$' | '\u{0060}') => {
                index = next;
                operand = true;
                scriptable = true;
                last = Token::Operand;
            }
            _ => break,
        }
    }

    index = start + text[start..index].trim_end_matches(whitespace).len();
    if index == start {
        return None;
    }
    if let Some(suffix) = text[index..].strip_prefix('.') {
        rejected |= suffix
            .as_bytes()
            .first()
            .is_some_and(u8::is_ascii_alphabetic);
    }
    let math = clear
        && operand
        && !rejected
        && brackets.is_empty()
        && !matches!(last, Token::Operator | Token::Script);
    Some((index, math))
}
