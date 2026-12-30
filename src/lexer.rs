use crate::diag::{CompileError, Span};

#[derive(Clone, Debug, PartialEq)]
pub enum TokenKind {
    Ident(String),
    Int(i128, Option<String>),
    Float(f64, Option<String>),
    Str(String),
    // Keywords
    Fn, Let, Mut, Return, If, Else, While, For, In, Loop, Break, Continue,
    Struct, Enum, Trait, Impl, Const, Comptime, As, True, False, Unsafe, Extern, Gpu, Spawn, Match, Mod, Use, Pub,
    Async, Await,
    // Punctuation
    Plus, Minus, Star, Slash, Percent, Amp, Pipe, Caret, Bang, Question,
    Lt, Gt, Eq, EqEq, Ne, Le, Ge, AndAnd, OrOr, Shl, Shr,
    Arrow, FatArrow, Dot, DotDot, Colon, ColonColon, Comma, Semi,
    LParen, RParen, LBrace, RBrace, LBracket, RBracket,
    PlusEq, MinusEq, StarEq, SlashEq, PercentEq, AmpEq, PipeEq, CaretEq, ShlEq, ShrEq,
    Eof,
}

#[derive(Clone, Debug)]
pub struct Token {
    pub kind: TokenKind,
    pub span: Span,
}

pub fn lex(src: &str) -> Result<Vec<Token>, CompileError> {
    let bytes = src.as_bytes();
    let mut i = 0usize;
    let mut line = 1usize;
    let mut col = 1usize;
    let mut out = Vec::new();
    while i < bytes.len() {
        let c = bytes[i] as char;
        if c == '\n' {
            i += 1;
            line += 1;
            col = 1;
            continue;
        }
        if c == ' ' || c == '\t' || c == '\r' {
            i += 1;
            col += 1;
            continue;
        }
        if c == '/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            while i < bytes.len() && bytes[i] != b'\n' {
                i += 1;
                col += 1;
            }
            continue;
        }
        if c == '/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
            let start = Span::new(line, col);
            i += 2;
            col += 2;
            let mut depth = 1usize;
            while i < bytes.len() && depth > 0 {
                if bytes[i] == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'*' {
                    depth += 1;
                    i += 2;
                    col += 2;
                } else if bytes[i] == b'*' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
                    depth -= 1;
                    i += 2;
                    col += 2;
                } else {
                    if bytes[i] == b'\n' {
                        line += 1;
                        col = 1;
                    } else {
                        col += 1;
                    }
                    i += 1;
                }
            }
            if depth != 0 {
                return Err(CompileError::new("unterminated block comment", start));
            }
            continue;
        }
        let span = Span::new(line, col);

        if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            while i < bytes.len() && ((bytes[i] as char).is_ascii_alphanumeric() || bytes[i] == b'_') {
                i += 1;
                col += 1;
            }
            let word = &src[start..i];
            let kind = match word {
                "fn" => TokenKind::Fn,
                "let" => TokenKind::Let,
                "mut" => TokenKind::Mut,
                "return" => TokenKind::Return,
                "if" => TokenKind::If,
                "else" => TokenKind::Else,
                "while" => TokenKind::While,
                "for" => TokenKind::For,
                "in" => TokenKind::In,
                "loop" => TokenKind::Loop,
                "break" => TokenKind::Break,
                "continue" => TokenKind::Continue,
                "struct" => TokenKind::Struct,
                "enum" => TokenKind::Enum,
                "trait" => TokenKind::Trait,
                "impl" => TokenKind::Impl,
                "match" => TokenKind::Match,
                "mod" => TokenKind::Mod,
                "use" => TokenKind::Use,
                "pub" => TokenKind::Pub,
                "const" => TokenKind::Const,
                "comptime" => TokenKind::Comptime,
                "as" => TokenKind::As,
                "true" => TokenKind::True,
                "false" => TokenKind::False,
                "unsafe" => TokenKind::Unsafe,
                "extern" => TokenKind::Extern,
                "gpu" => TokenKind::Gpu,
                "spawn" => TokenKind::Spawn,
                "async" => TokenKind::Async,
                "await" => TokenKind::Await,
                _ => TokenKind::Ident(word.to_string()),
            };
            out.push(Token { kind, span });
            continue;
        }

        if c.is_ascii_digit() {
            let mut radix = 10u32;
            if c == '0' && i + 1 < bytes.len() && matches!(bytes[i + 1], b'x' | b'X' | b'b' | b'B' | b'o' | b'O') {
                radix = match bytes[i + 1] {
                    b'x' | b'X' => 16,
                    b'b' | b'B' => 2,
                    _ => 8,
                };
                i += 2;
                col += 2;
            }
            let digit_start = i;
            let mut digits = String::new();
            while i < bytes.len() {
                let ch = bytes[i] as char;
                let is_digit = match radix {
                    16 => ch.is_ascii_hexdigit(),
                    10 => ch.is_ascii_digit(),
                    8 => ('0'..='7').contains(&ch),
                    _ => ch == '0' || ch == '1',
                };
                if is_digit {
                    digits.push(ch);
                    i += 1;
                    col += 1;
                } else if ch == '_' {
                    i += 1;
                    col += 1;
                } else {
                    break;
                }
            }
            if digits.is_empty() {
                return Err(CompileError::new("expected digits after numeric prefix", span));
            }
            let mut is_float = false;
            if radix == 10 && i < bytes.len() && bytes[i] == b'.'
                && !(i + 1 < bytes.len() && bytes[i + 1] == b'.')
            {
                is_float = true;
                digits.push('.');
                i += 1;
                col += 1;
                let mut any = false;
                while i < bytes.len() && ((bytes[i] as char).is_ascii_digit() || bytes[i] == b'_') {
                    if bytes[i] != b'_' {
                        digits.push(bytes[i] as char);
                        any = true;
                    }
                    i += 1;
                    col += 1;
                }
                if !any {
                    digits.push('0');
                }
            }
            if radix == 10 && i < bytes.len() && (bytes[i] == b'e' || bytes[i] == b'E') {
                is_float = true;
                digits.push('e');
                i += 1;
                col += 1;
                if i < bytes.len() && (bytes[i] == b'+' || bytes[i] == b'-') {
                    digits.push(bytes[i] as char);
                    i += 1;
                    col += 1;
                }
                let mut any = false;
                while i < bytes.len() && ((bytes[i] as char).is_ascii_digit() || bytes[i] == b'_') {
                    if bytes[i] != b'_' {
                        digits.push(bytes[i] as char);
                        any = true;
                    }
                    i += 1;
                    col += 1;
                }
                if !any {
                    return Err(CompileError::new("expected exponent digits", span));
                }
            }
            // Optional type suffix (i64, usize, f32, ...).
            let suffix_start = i;
            while i < bytes.len() && (bytes[i] as char).is_ascii_alphanumeric() {
                i += 1;
                col += 1;
            }
            let suffix = &src[suffix_start..i];
            let suffix_opt = if suffix.is_empty() { None } else { Some(suffix.to_string()) };
            let _ = digit_start;
            let kind = if is_float {
                let v: f64 = digits.parse().map_err(|_| CompileError::new("invalid floating-point literal", span))?;
                TokenKind::Float(v, suffix_opt)
            } else {
                let v = i128::from_str_radix(&digits, radix)
                    .map_err(|_| CompileError::new("invalid integer literal", span))?;
                TokenKind::Int(v, suffix_opt)
            };
            out.push(Token { kind, span });
            continue;
        }

        if c == '"' {
            i += 1;
            col += 1;
            let mut s = String::new();
            let mut closed = false;
            while i < bytes.len() {
                let ch = bytes[i];
                if ch == b'"' {
                    i += 1;
                    col += 1;
                    closed = true;
                    break;
                }
                if ch == b'\\' {
                    i += 1;
                    col += 1;
                    if i >= bytes.len() {
                        break;
                    }
                    let esc = bytes[i];
                    let real = match esc {
                        b'n' => '\n',
                        b'r' => '\r',
                        b't' => '\t',
                        b'\\' => '\\',
                        b'"' => '"',
                        b'0' => '\0',
                        b'\'' => '\'',
                        _ => return Err(CompileError::new("unknown string escape", span)),
                    };
                    s.push(real);
                    i += 1;
                    col += 1;
                } else if ch == b'\n' {
                    return Err(CompileError::new("newline in string literal", span));
                } else {
                    let rest = &src[i..];
                    let ch = rest.chars().next().unwrap();
                    s.push(ch);
                    i += ch.len_utf8();
                    col += 1;
                }
            }
            if !closed {
                return Err(CompileError::new("unterminated string literal", span));
            }
            out.push(Token { kind: TokenKind::Str(s), span });
            continue;
        }

        // Multi-character operators.
        let two = if i + 1 < bytes.len() { &src[i..i + 2] } else { "" };
        let three = if i + 2 < bytes.len() { &src[i..i + 3] } else { "" };
        let three_kind = match three {
            "<<=" => Some(TokenKind::ShlEq),
            ">>=" => Some(TokenKind::ShrEq),
            "..." => Some(TokenKind::DotDot),
            _ => None,
        };
        if let Some(k) = three_kind {
            let adv = if three == "..." { 2 } else { 3 };
            i += adv;
            col += adv;
            out.push(Token { kind: k, span });
            continue;
        }
        let two_kind = match two {
            "->" => Some(TokenKind::Arrow),
            "=>" => Some(TokenKind::FatArrow),
            "::" => Some(TokenKind::ColonColon),
            "==" => Some(TokenKind::EqEq),
            "!=" => Some(TokenKind::Ne),
            "<=" => Some(TokenKind::Le),
            ">=" => Some(TokenKind::Ge),
            "&&" => Some(TokenKind::AndAnd),
            "||" => Some(TokenKind::OrOr),
            "<<" => Some(TokenKind::Shl),
            ">>" => Some(TokenKind::Shr),
            ".." => Some(TokenKind::DotDot),
            "+=" => Some(TokenKind::PlusEq),
            "-=" => Some(TokenKind::MinusEq),
            "*=" => Some(TokenKind::StarEq),
            "/=" => Some(TokenKind::SlashEq),
            "%=" => Some(TokenKind::PercentEq),
            "&=" => Some(TokenKind::AmpEq),
            "|=" => Some(TokenKind::PipeEq),
            "^=" => Some(TokenKind::CaretEq),
            _ => None,
        };
        if let Some(k) = two_kind {
            i += 2;
            col += 2;
            out.push(Token { kind: k, span });
            continue;
        }
        let one_kind = match c {
            '+' => Some(TokenKind::Plus),
            '-' => Some(TokenKind::Minus),
            '*' => Some(TokenKind::Star),
            '/' => Some(TokenKind::Slash),
            '%' => Some(TokenKind::Percent),
            '&' => Some(TokenKind::Amp),
            '|' => Some(TokenKind::Pipe),
            '^' => Some(TokenKind::Caret),
            '!' => Some(TokenKind::Bang),
            '?' => Some(TokenKind::Question),
            '<' => Some(TokenKind::Lt),
            '>' => Some(TokenKind::Gt),
            '=' => Some(TokenKind::Eq),
            '.' => Some(TokenKind::Dot),
            ':' => Some(TokenKind::Colon),
            ',' => Some(TokenKind::Comma),
            ';' => Some(TokenKind::Semi),
            '(' => Some(TokenKind::LParen),
            ')' => Some(TokenKind::RParen),
            '{' => Some(TokenKind::LBrace),
            '}' => Some(TokenKind::RBrace),
            '[' => Some(TokenKind::LBracket),
            ']' => Some(TokenKind::RBracket),
            _ => None,
        };
        if let Some(k) = one_kind {
            i += 1;
            col += 1;
            out.push(Token { kind: k, span });
            continue;
        }
        return Err(CompileError::new(format!("unexpected character '{c}'"), span));
    }
    out.push(Token { kind: TokenKind::Eof, span: Span::new(line, col) });
    Ok(out)
}
