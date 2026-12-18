/// Safe recursive-descent evaluator for quick inline arithmetic in the search bar.
pub fn eval_math(input: &str) -> Option<f64> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return None;
    }
    let has_op = trimmed
        .chars()
        .any(|c| matches!(c, '+' | '-' | '*' | '/' | '%' | '(' | ')'));
    if !has_op {
        return None;
    }

    let tokens = tokenize(trimmed)?;
    let mut pos = 0usize;
    let value = parse_expr(&tokens, &mut pos)?;
    if pos != tokens.len() || !value.is_finite() {
        return None;
    }
    Some(value)
}

pub fn format_number(val: f64) -> String {
    if (val - val.round()).abs() < 1e-10 && val.abs() < 1e15 {
        format!("{}", val.round() as i64)
    } else {
        let s = format!("{val:.6}");
        s.trim_end_matches('0').trim_end_matches('.').to_string()
    }
}

#[derive(Debug, Clone, Copy)]
enum Token {
    Num(f64),
    Plus,
    Minus,
    Mul,
    Div,
    Mod,
    LParen,
    RParen,
}

fn tokenize(s: &str) -> Option<Vec<Token>> {
    let bytes = s.as_bytes();
    let mut i = 0;
    let mut out = Vec::new();
    while i < bytes.len() {
        let b = bytes[i];
        if b.is_ascii_whitespace() {
            i += 1;
            continue;
        }
        if b.is_ascii_digit() || b == b'.' {
            let start = i;
            let mut dots = 0;
            while i < bytes.len() && (bytes[i].is_ascii_digit() || bytes[i] == b'.') {
                if bytes[i] == b'.' {
                    dots += 1;
                    if dots > 1 {
                        return None;
                    }
                }
                i += 1;
            }
            let num: f64 = s[start..i].parse().ok()?;
            out.push(Token::Num(num));
            continue;
        }
        let tok = match b {
            b'+' => Token::Plus,
            b'-' => Token::Minus,
            b'*' | b'x' | b'X' => Token::Mul,
            b'/' => Token::Div,
            b'%' => Token::Mod,
            b'(' => Token::LParen,
            b')' => Token::RParen,
            _ => return None,
        };
        out.push(tok);
        i += 1;
    }
    Some(out)
}

fn parse_expr(tokens: &[Token], pos: &mut usize) -> Option<f64> {
    let mut lhs = parse_term(tokens, pos)?;
    while *pos < tokens.len() {
        match tokens[*pos] {
            Token::Plus => {
                *pos += 1;
                lhs += parse_term(tokens, pos)?;
            }
            Token::Minus => {
                *pos += 1;
                lhs -= parse_term(tokens, pos)?;
            }
            _ => break,
        }
    }
    Some(lhs)
}

fn parse_term(tokens: &[Token], pos: &mut usize) -> Option<f64> {
    let mut lhs = parse_unary(tokens, pos)?;
    while *pos < tokens.len() {
        match tokens[*pos] {
            Token::Mul => {
                *pos += 1;
                lhs *= parse_unary(tokens, pos)?;
            }
            Token::Div => {
                *pos += 1;
                let rhs = parse_unary(tokens, pos)?;
                if rhs == 0.0 {
                    return None;
                }
                lhs /= rhs;
            }
            Token::Mod => {
                *pos += 1;
                let rhs = parse_unary(tokens, pos)?;
                if rhs == 0.0 {
                    return None;
                }
                lhs %= rhs;
            }
            _ => break,
        }
    }
    Some(lhs)
}

fn parse_unary(tokens: &[Token], pos: &mut usize) -> Option<f64> {
    if *pos >= tokens.len() {
        return None;
    }
    match tokens[*pos] {
        Token::Plus => {
            *pos += 1;
            parse_unary(tokens, pos)
        }
        Token::Minus => {
            *pos += 1;
            Some(-parse_unary(tokens, pos)?)
        }
        _ => parse_primary(tokens, pos),
    }
}

fn parse_primary(tokens: &[Token], pos: &mut usize) -> Option<f64> {
    if *pos >= tokens.len() {
        return None;
    }
    match tokens[*pos] {
        Token::Num(n) => {
            *pos += 1;
            Some(n)
        }
        Token::LParen => {
            *pos += 1;
            let inner = parse_expr(tokens, pos)?;
            match tokens.get(*pos) {
                Some(Token::RParen) => {
                    *pos += 1;
                    Some(inner)
                }
                _ => None,
            }
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn evaluates_arithmetic_and_rejects_plain_numbers() {
        assert_eq!(eval_math("42"), None);
        assert_eq!(eval_math("(15 + 25) * 3"), Some(120.0));
        assert_eq!(format_number(eval_math("1920 / 1.5").unwrap()), "1280");
        assert_eq!(eval_math("10 / 0"), None);
    }
}
