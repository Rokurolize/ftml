use super::{ExtractedToken, Token};
use crate::parsing::wikidot_text::is_discarded_control_byte as is_discarded_control;

pub fn extract_all(text: &str) -> Vec<ExtractedToken<'_>> {
    crate::work::observe_input(text.len());
    extract_all_with_trailing_comment_closer(text, false)
}

pub(super) fn extract_all_with_trailing_comment_closer(
    text: &str,
    trailing_comment_closer: bool,
) -> Vec<ExtractedToken<'_>> {
    extract_all_with_comment_scan_visits(text, trailing_comment_closer).0
}

fn extract_all_with_comment_scan_visits(
    text: &str,
    trailing_comment_closer: bool,
) -> (Vec<ExtractedToken<'_>>, usize) {
    let mut tokens = Vec::with_capacity(text.len() / 2 + 2);
    push(&mut tokens, text, Token::InputStart, 0, 0);

    let bytes = text.as_bytes();
    let mut comment_closers = CommentCloserCursor::new(bytes);
    let mut comment_active = false;
    let mut comment_closer_bracket = None;
    let mut bracket_run = None::<(u8, usize)>;
    let mut index = 0;
    while index < bytes.len() {
        let start = index;
        let bracket_run_offset = match bytes[start] {
            symbol @ (b'[' | b']') => match bracket_run {
                Some((active, run_start)) if active == symbol => start - run_start,
                _ => {
                    bracket_run = Some((symbol, start));
                    0
                }
            },
            _ => {
                bracket_run = None;
                0
            }
        };
        let force_right_bracket = comment_closer_bracket == Some(start);
        if force_right_bracket {
            comment_closer_bracket = None;
        }
        if comment_active && let Some(bracket) = comment_closer_bracket_at(bytes, start) {
            comment_active = false;
            comment_closer_bracket = Some(bracket);
        }
        let valid_comment_opener = has(bytes, start, b"[!--")
            && (trailing_comment_closer
                || comment_closers.has_at_or_after(start + b"[!--".len()));
        let was_comment_active = comment_active;
        let (token, end) = next_token(
            text,
            bytes,
            start,
            valid_comment_opener,
            force_right_bracket,
            bracket_run_offset,
        );
        if was_comment_active
            && text[start..end].ends_with("--")
            && bytes.get(end) == Some(&b']')
        {
            comment_active = false;
            comment_closer_bracket = Some(end);
        }
        if token == Token::LeftComment {
            comment_active = true;
        }
        crate::work::record_work(1);
        push(&mut tokens, text, token, start, end);
        index = end;
    }

    push(&mut tokens, text, Token::InputEnd, text.len(), text.len());
    (tokens, comment_closers.scan_visits)
}

struct CommentCloserCursor<'a> {
    bytes: &'a [u8],
    initialized: bool,
    next: Option<usize>,
    search_start: usize,
    scan_visits: usize,
}

impl<'a> CommentCloserCursor<'a> {
    fn new(bytes: &'a [u8]) -> Self {
        Self {
            bytes,
            initialized: false,
            next: None,
            search_start: 0,
            scan_visits: 0,
        }
    }

    fn has_at_or_after(&mut self, minimum: usize) -> bool {
        if !self.initialized {
            self.initialized = true;
            self.find_next();
        }
        while self.next.is_some_and(|position| position < minimum) {
            self.find_next();
        }
        self.next.is_some()
    }

    fn find_next(&mut self) {
        while self.search_start + 2 < self.bytes.len() {
            let position = self.search_start;
            self.search_start += 1;
            self.scan_visits += 1;
            if has(self.bytes, position, b"--]") {
                self.next = Some(position);
                return;
            }
        }
        self.search_start = self.bytes.len();
        self.next = None;
    }
}

fn push<'t>(
    tokens: &mut Vec<ExtractedToken<'t>>,
    text: &'t str,
    token: Token,
    start: usize,
    end: usize,
) {
    tokens.push(ExtractedToken {
        token,
        slice: &text[start..end],
        span: start..end,
    });
}

fn next_token(
    text: &str,
    bytes: &[u8],
    start: usize,
    valid_comment_opener: bool,
    force_right_bracket: bool,
    bracket_run_offset: usize,
) -> (Token, usize) {
    let byte = bytes[start];
    if is_discarded_control(byte) {
        return (Token::DiscardedControl, start + 1);
    }
    if byte.is_ascii_alphanumeric() {
        if matches!(byte, b'f' | b'h' | b'm')
            && let Some(end) = scan_url(bytes, start)
        {
            return (Token::Url, end);
        }

        return scan_identifier_or_email(bytes, start);
    }

    if let Some(end) = scan_variable(bytes, start) {
        return (Token::Variable, end);
    }

    if byte == b'\\' && bytes.get(start + 1) == Some(&b'\n') {
        return (Token::LineBreak, start + 2);
    }

    if let Some((token, end)) = scan_newline(bytes, start) {
        return (token, end);
    }

    if matches!(byte, b' ' | b'\t') {
        return (Token::Whitespace, scan_space(bytes, start));
    }

    if byte == b'*' {
        if let Some(end) = scan_url(bytes, start + 1) {
            return (Token::UrlStar, end);
        }
        if has(bytes, start, b"**") && scan_url(bytes, start + 2).is_some() {
            return (Token::Other, start + 1);
        }
    }

    if let Some((token, end)) = scan_literal(
        bytes,
        start,
        valid_comment_opener,
        force_right_bracket,
        bracket_run_offset,
    ) {
        return (token, end);
    }

    if let Some((token, end)) = scan_repeated_symbol(bytes, start) {
        return (token, end);
    }

    (Token::Other, next_char_end(text, start))
}

fn math_dollar_closes(bytes: &[u8], start: usize) -> bool {
    if !(has(bytes, start, b"$]]]") && bytes.get(start + 4) != Some(&b']')) {
        return true;
    }
    let mut index = 0;
    let mut math_open = false;
    while index < start {
        if has(bytes, index, b"[!--") {
            let rest = &bytes[index + 4..];
            if let Some(relative) = rest.windows(3).position(|window| window == b"--]") {
                index = index + 4 + relative + 3;
                continue;
            }
        }
        if has(bytes, index, b"[[[") {
            index += 3;
            continue;
        }
        if has(bytes, index, b"[[$") {
            math_open = true;
            index += 3;
            continue;
        }
        if math_open && has(bytes, index, b"$]]") {
            math_open = false;
            index += 3;
            continue;
        }
        index += 1;
    }
    math_open
}

#[cfg(test)]
pub(super) fn rewrite_pest_math_closers<'t>(
    text: &'t str,
    tokens: Vec<ExtractedToken<'t>>,
) -> Vec<ExtractedToken<'t>> {
    let bytes = text.as_bytes();
    let mut rewritten = Vec::with_capacity(tokens.len() + 1);
    let mut tokens = tokens.into_iter().peekable();
    while let Some(token) = tokens.next() {
        let start = token.span.start;
        let divergent = token.token == Token::RightMath
            && has(bytes, start, b"$]]]")
            && !math_dollar_closes(bytes, start)
            && tokens.peek().is_some_and(|next| {
                next.token == Token::RightBracket && next.span.start == token.span.end
            });
        if !divergent {
            rewritten.push(token);
            continue;
        }
        let bracket = tokens.next().expect("peeked right bracket");
        rewritten.push(ExtractedToken {
            token: Token::Other,
            slice: &text[start..start + 1],
            span: start..start + 1,
        });
        rewritten.push(ExtractedToken {
            token: Token::RightLink,
            slice: &text[start + 1..bracket.span.end],
            span: start + 1..bracket.span.end,
        });
    }
    rewrite_pest_raw_overlap_tokens(text, rewritten)
}

#[cfg(test)]
fn push_rewritten_at_run<'t>(
    tokens: &mut Vec<ExtractedToken<'t>>,
    text: &'t str,
    start: usize,
    end: usize,
) {
    let bytes = text.as_bytes();
    let mut cursor = start;
    while cursor < end {
        if has(bytes, cursor, b"@@")
            && !(has(bytes, cursor + 1, b"@<")
                && complete_angle_raw_at(bytes, cursor + 1)
                && !ordinary_double_raw_closer_exists(bytes, cursor + 2)
                && !double_raw_close_owned_before(bytes, cursor))
        {
            push(tokens, text, Token::Raw, cursor, cursor + 2);
            cursor += 2;
        } else if has(bytes, cursor, b"@<") {
            push(tokens, text, Token::LeftRaw, cursor, cursor + 2);
            cursor += 2;
        } else {
            push(tokens, text, Token::Other, cursor, cursor + 1);
            cursor += 1;
        }
    }
}

#[cfg(test)]
fn rewrite_pest_raw_overlap_tokens<'t>(
    text: &'t str,
    tokens: Vec<ExtractedToken<'t>>,
) -> Vec<ExtractedToken<'t>> {
    let bytes = text.as_bytes();
    let mut rewritten = Vec::with_capacity(tokens.len() + 4);
    let mut position = 0;
    for token in tokens {
        if token.span.start < position {
            continue;
        }
        let start = token.span.start;
        if token.token == Token::Other
            && token.slice == "@"
            && has(bytes, start + 1, b"@<")
            && complete_angle_raw_at(bytes, start + 1)
            && !ordinary_double_raw_closer_exists(bytes, start + 2)
            && double_raw_close_owned_before(bytes, start)
        {
            push(&mut rewritten, text, Token::Raw, start, start + 2);
            let mut cursor = start + 2;
            let end = (start + 3).min(bytes.len());
            while cursor < end {
                if has(bytes, cursor, b"<<") {
                    push(
                        &mut rewritten,
                        text,
                        Token::LeftDoubleAngle,
                        cursor,
                        cursor + 2,
                    );
                    cursor += 2;
                    position = cursor;
                } else {
                    push(&mut rewritten, text, Token::Other, cursor, cursor + 1);
                    cursor += 1;
                }
            }
            if position != start + 4 {
                position = start + 3;
            }
            continue;
        }
        if token.token == Token::Raw
            && has(bytes, start + 1, b"@<")
            && complete_angle_raw_at(bytes, start + 1)
            && !ordinary_double_raw_closer_exists(bytes, start + 2)
            && !double_raw_close_owned_before(bytes, start)
        {
            push(&mut rewritten, text, Token::Other, start, start + 1);
            push(&mut rewritten, text, Token::LeftRaw, start + 1, start + 3);
            position = start + 3;
            continue;
        }
        if bytes.get(start) == Some(&b'>')
            && bytes.get(start + 1) == Some(&b'@')
            && has(bytes, start + 2, b"@@")
        {
            let mut at_end = start + 1;
            while bytes.get(at_end) == Some(&b'@') {
                at_end += 1;
            }
            if angle_raw_open_before(bytes, start) {
                push(&mut rewritten, text, Token::RightRaw, start, start + 2);
                push_rewritten_at_run(&mut rewritten, text, start + 2, at_end);
            } else {
                push(&mut rewritten, text, Token::Quote, start, start + 1);
                push_rewritten_at_run(&mut rewritten, text, start + 1, at_end);
            }
            position = at_end;
            continue;
        }
        position = token.span.end;
        rewritten.push(token);
    }
    rewritten
}

fn angle_raw_open_before(bytes: &[u8], start: usize) -> bool {
    let mut index = start;
    while index >= 2 {
        if bytes[index - 1] == b'<' && bytes[index - 2] == b'@' {
            return true;
        }
        if bytes[index - 1] == b'@' && bytes[index - 2] == b'>' {
            return false;
        }
        if matches!(bytes[index - 1], b'\r' | b'\n') {
            return false;
        }
        index -= 1;
    }
    false
}

fn double_raw_close_owned_before(bytes: &[u8], close: usize) -> bool {
    for open in (0..close).rev() {
        if bytes[open] != b'@' || bytes[open + 1] != b'@' {
            continue;
        }
        if bytes.get(open.wrapping_sub(1)) == Some(&b'@')
            || bytes.get(open + 2) == Some(&b'@')
        {
            continue;
        }
        let body = &bytes[open + 2..close];
        if !body.contains(&b'\n') && !body.contains(&b'\r') {
            return true;
        }
        if body.last() == Some(&b'\n')
            && body[..body.len() - 1]
                .iter()
                .all(|byte| *byte != b'\n' && *byte != b'\r')
        {
            return true;
        }
    }
    false
}

fn complete_angle_raw_at(bytes: &[u8], start: usize) -> bool {
    if !has(bytes, start, b"@<") {
        return false;
    }
    let mut index = start + 2;
    while index + 1 < bytes.len() {
        if bytes[index] == b'\n' || bytes[index] == b'\r' {
            return false;
        }
        if has(bytes, index, b">@") {
            return true;
        }
        index += 1;
    }
    false
}

fn ordinary_double_raw_closer_exists(bytes: &[u8], body_start: usize) -> bool {
    let mut search = body_start;
    while search + 3 < bytes.len() {
        let Some(relative) = bytes[search..]
            .windows(2)
            .position(|window| window == b"@@")
        else {
            return false;
        };
        let close = search + relative;
        let body = &bytes[body_start..close];
        if !body.contains(&b'\n') && !body.contains(&b'\r') {
            return true;
        }
        if body.last() == Some(&b'\n')
            && body[..body.len() - 1]
                .iter()
                .all(|byte| *byte != b'\n' && *byte != b'\r')
        {
            return true;
        }
        search = close + 2;
    }
    false
}

fn scan_literal(
    bytes: &[u8],
    start: usize,
    valid_comment_opener: bool,
    force_right_bracket: bool,
    bracket_run_offset: usize,
) -> Option<(Token, usize)> {
    let result = match bytes[start] {
        b'@' if has(bytes, start, b"@@")
            && !(has(bytes, start + 1, b"@<")
                && complete_angle_raw_at(bytes, start + 1)
                && !ordinary_double_raw_closer_exists(bytes, start + 2)
                && !double_raw_close_owned_before(bytes, start)) =>
        {
            (Token::Raw, start + 2)
        }
        b'@' if has(bytes, start, b"@<") => (Token::LeftRaw, start + 2),
        b'>' if has(bytes, start, b">@")
            && (bytes.get(start + 2) != Some(&b'@')
                || bytes.get(start + 3) == Some(&b'<')
                || (has(bytes, start + 2, b"@@")
                    && angle_raw_open_before(bytes, start))) =>
        {
            (Token::RightRaw, start + 2)
        }
        b'[' if valid_comment_opener => (Token::LeftComment, start + 4),
        b'[' if has(bytes, start, b"[[[[") && bracket_run_offset.is_multiple_of(4) => {
            (Token::LeftBracket, start + 1)
        }
        b'[' if has(bytes, start, b"[[[*") => (Token::LeftLinkStar, start + 4),
        b'[' if has(bytes, start, b"[[[") => (Token::LeftLink, start + 3),
        b'[' if has(bytes, start, b"[[$") => (Token::LeftMath, start + 3),
        b'[' if has(bytes, start, b"[[#") && !has(bytes, start, b"[[##") => {
            (Token::LeftBlockAnchor, start + 3)
        }
        b'[' if has(bytes, start, b"[[*") && !has(bytes, start, b"[[**") => {
            (Token::LeftBlockStar, start + 3)
        }
        b'[' if has(bytes, start, b"[[/") && !has(bytes, start, b"[[//") => {
            (Token::LeftBlockEnd, start + 3)
        }
        b'[' if has(bytes, start, b"[[") => (Token::LeftBlock, start + 2),
        b'[' if has(bytes, start, b"[#") && !has(bytes, start, b"[##") => {
            (Token::LeftBracketAnchor, start + 2)
        }
        b'[' if has(bytes, start, b"[*") && !has(bytes, start, b"[**") => {
            (Token::LeftBracketStar, start + 2)
        }
        b'[' => (Token::LeftBracket, start + 1),
        b'(' if has(bytes, start, b"((") => (Token::LeftParentheses, start + 2),
        b']' if force_right_bracket => (Token::RightBracket, start + 1),
        b']' if has(bytes, start, b"]]]")
            && !is_right_link_trailing_bracket(bracket_run_offset) =>
        {
            (Token::RightLink, start + 3)
        }
        b'$' if has(bytes, start, b"$]]") && math_dollar_closes(bytes, start) => {
            (Token::RightMath, start + 3)
        }
        b']' if has(bytes, start, b"]]")
            && !is_right_link_trailing_bracket(bracket_run_offset) =>
        {
            (Token::RightBlock, start + 2)
        }
        b']' => (Token::RightBracket, start + 1),
        b')' if has(bytes, start, b"))") => (Token::RightParentheses, start + 2),
        b'*' if has(bytes, start, b"**") => (Token::Bold, start + 2),
        b'/' if has(bytes, start, b"//") => (Token::Italics, start + 2),
        b'_' if has(bytes, start, b"__") => (Token::Underline, start + 2),
        b'^' if has(bytes, start, b"^^") => (Token::Superscript, start + 2),
        b',' if has(bytes, start, b",,") => {
            let run_end = scan_same(bytes, start, b',');
            let run_len = run_end - start;
            if run_len >= 3 {
                (Token::Other, run_end)
            } else {
                (Token::Subscript, start + 2)
            }
        }
        b'#' if has(bytes, start, b"##") => (Token::Color, start + 2),
        b'{' if has(bytes, start, b"{{") => (Token::LeftMonospace, start + 2),
        b'}' if has(bytes, start, b"}}") => (Token::RightMonospace, start + 2),
        b'|' if has(bytes, start, b"||~") => (Token::TableColumnTitle, start + 3),
        b'|' if has(bytes, start, b"||>") => (Token::TableColumnRight, start + 3),
        b'|' if has(bytes, start, b"||=") => (Token::TableColumnCenter, start + 3),
        b'|' if has(bytes, start, b"||") => (Token::TableColumn, start + 2),
        b'<' if has(bytes, start, b"<<") => (Token::LeftDoubleAngle, start + 2),
        b'|' => (Token::Pipe, start + 1),
        b'=' => (Token::Equals, start + 1),
        b':' => (Token::Colon, start + 1),
        b'_' => (Token::Underscore, start + 1),
        b'\\' if has(bytes, start, br#"\""#) => (Token::EscapedDoubleQuote, start + 2),
        b'"' => (Token::DoubleQuote, start + 1),
        b'\\' if has(bytes, start, br#"\\"#) => (Token::EscapedBackslash, start + 2),
        b'\\' if start + 1 == bytes.len() => (Token::LineBreak, start + 1),
        b'*' if bytes.get(start + 1) != Some(&b'*') => (Token::BulletItem, start + 1),
        b'#' if bytes.get(start + 1) != Some(&b'#') => (Token::NumberedItem, start + 1),
        _ => return None,
    };

    Some(result)
}

fn is_right_link_trailing_bracket(bracket_run_offset: usize) -> bool {
    bracket_run_offset % 4 == 3
}

fn scan_repeated_symbol(bytes: &[u8], start: usize) -> Option<(Token, usize)> {
    match bytes[start] {
        b'~' => {
            let end = scan_same(bytes, start, b'~');
            let count = end - start;
            if count >= 4 {
                if bytes.get(end) == Some(&b'<') {
                    Some((Token::ClearFloatLeft, end + 1))
                } else if bytes.get(end) == Some(&b'>') {
                    Some((Token::ClearFloatRight, end + 1))
                } else {
                    Some((Token::ClearFloatBoth, end))
                }
            } else if count >= 2 {
                Some((Token::DoubleTilde, start + 2))
            } else {
                None
            }
        }
        b'-' => {
            let end = scan_same(bytes, start, b'-');
            match end - start {
                2 => Some((Token::DoubleDash, end)),
                3 => Some((Token::DoubleDash, start + 2)),
                count if count >= 4 => Some((Token::TripleDash, end)),
                _ => None,
            }
        }
        b'>' => Some((Token::Quote, scan_same(bytes, start, b'>'))),
        b'+' => {
            let plus_end = scan_plus_heading(bytes, start);
            if plus_end > start {
                Some((Token::Heading, plus_end))
            } else {
                None
            }
        }
        _ => None,
    }
}

fn scan_plus_heading(bytes: &[u8], start: usize) -> usize {
    let mut end = start;
    while end < bytes.len() && bytes[end] == b'+' && end - start < 6 {
        end += 1;
    }

    if end == start {
        return start;
    }

    if bytes.get(end) == Some(&b'*') && bytes.get(end + 1) != Some(&b'*') {
        end + 1
    } else {
        end
    }
}

fn scan_url(bytes: &[u8], start: usize) -> Option<usize> {
    let body_start = if has(bytes, start, b"http://") {
        start + 7
    } else if has(bytes, start, b"https://") {
        start + 8
    } else if has(bytes, start, b"ftp://") {
        start + 6
    } else if has(bytes, start, b"mailto:") {
        start + 7
    } else {
        return None;
    };

    scan_url_body_with_leading_host(bytes, body_start)
}

pub(crate) fn scan_url_body_with_leading_host(
    bytes: &[u8],
    body_start: usize,
) -> Option<usize> {
    let Some(first) = char_at(bytes, body_start) else {
        return scan_url_body(bytes, body_start);
    };

    let at_run = leading_at_run_len(bytes, body_start);
    if (2..=3).contains(&at_run)
        && empty_host_has_continuation(bytes, body_start + at_run)
        && !leading_at_run_closes_span(bytes, body_start + at_run)
    {
        return scan_url_body(bytes, body_start + at_run);
    }

    if is_empty_host_delimiter(first)
        && !empty_host_has_continuation(bytes, body_start + first.len_utf8())
    {
        return None;
    }

    if matches!(first, '|' | '[' | ']')
        || is_leading_host_whitespace(first)
        || is_discarded_control(bytes[body_start])
    {
        return scan_url_body(bytes, body_start + first.len_utf8());
    }

    scan_url_body(bytes, body_start)
}

fn is_empty_host_delimiter(character: char) -> bool {
    matches!(character, '#' | '<' | '@' | ':' | '!' | '+')
}

fn leading_at_run_len(bytes: &[u8], start: usize) -> usize {
    let mut end = start;
    while bytes.get(end) == Some(&b'@') {
        end += 1;
    }
    end - start
}

fn leading_at_run_closes_span(bytes: &[u8], start: usize) -> bool {
    let mut end = start;
    while bytes.get(end).is_some_and(u8::is_ascii_alphanumeric) {
        end += 1;
    }
    end > start && has(bytes, end, b"@@")
}

fn empty_host_has_continuation(bytes: &[u8], start: usize) -> bool {
    let mut index = start;
    while let Some(&byte) = bytes.get(index) {
        if matches!(byte, b'\n' | b'\r' | b' ' | b'\t' | b'"' | b'\'') {
            return false;
        }
        if is_wikidot_url_terminal_byte(byte) {
            return true;
        }
        index += 1;
    }
    false
}

fn is_leading_host_whitespace(character: char) -> bool {
    matches!(
        character,
        '\u{00a0}' | '\u{0085}' | '\u{1680}' | '\u{2000}'
            ..='\u{200a}' | '\u{202f}' | '\u{205f}' | '\u{3000}'
    )
}

fn scan_url_body(bytes: &[u8], start: usize) -> Option<usize> {
    scan_url_body_impl(bytes, start, false, false).map(|(end, _)| end)
}

pub(crate) fn wikidot_scan_url_body_with_bracket_run(
    bytes: &[u8],
    start: usize,
) -> Option<usize> {
    let (mut end, _) = scan_url_body_impl(bytes, start, true, false)?;
    while end > start && !is_wikidot_url_terminal_byte(bytes[end - 1]) {
        end -= 1;
    }
    (end > start).then_some(end)
}

fn is_wikidot_url_terminal_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(byte, b'%' | b'/' | b'?' | b'=' | b'&' | b'~' | b'_')
}

pub(crate) fn wikidot_dash_split_bold_pair_end(
    bytes: &[u8],
    start: usize,
) -> Option<usize> {
    if bytes.get(start..start + 2) != Some(&b"**"[..]) {
        return None;
    }
    let mut cursor = start + 2;
    let mut close = None;
    while cursor < bytes.len() {
        if has(bytes, cursor, b"**") {
            close = Some(cursor);
            break;
        }
        let byte = bytes[cursor];
        if byte.is_ascii_whitespace()
            || matches!(byte, b'"' | b'\'' | b'|' | b'[' | b']' | 0x1b | 0x7f)
            || has(bytes, cursor, b">@")
            || has(bytes, cursor, b"@@")
            || is_discarded_control(byte)
            || char_at(bytes, cursor).is_some_and(char::is_whitespace)
        {
            return None;
        }
        cursor += 1;
    }
    let close = close?;
    if close == start + 2 {
        return None;
    }
    let inner = &bytes[start + 2..close];
    if inner.windows(2).any(|window| window == b"--")
        || inner.windows(3).any(|window| window == b"...")
    {
        return None;
    }
    let mut probe = close + 2;
    while probe < bytes.len() && !matches!(bytes[probe], b'\n' | b'\r') {
        if has(bytes, probe, b"**") {
            let after = &bytes[close + 2..probe];
            return (after.windows(2).any(|window| window == b"--")
                || after.windows(3).any(|window| window == b"..."))
            .then_some(close);
        }
        probe += 1;
    }
    None
}

pub(crate) fn wikidot_trailing_format_pair(bytes: &[u8], start: usize) -> bool {
    wikidot_trailing_format_pair_end(bytes, start).is_some()
}

pub(crate) fn wikidot_trailing_format_pair_end(
    bytes: &[u8],
    start: usize,
) -> Option<usize> {
    let close: &[u8] = match bytes.get(start..start + 2) {
        Some(b"**") => b"**",
        Some(b"^^") => b"^^",
        Some(b",,") => b",,",
        Some(b"{{") => b"}}",
        _ => return None,
    };
    let relative_close = bytes[start + 2..]
        .windows(2)
        .position(|window| window == close)?;
    let close_end = start + 2 + relative_close + 2;
    let mut probe = start;
    while let Some(byte) = bytes.get(probe).copied() {
        if is_wikidot_url_terminal_byte(byte) {
            return None;
        }
        if matches!(byte, b'\n' | b'\r' | b' ' | b'\t' | b'"' | b'\'' | b'|') {
            break;
        }
        if has(bytes, probe, b"[[")
            || has(bytes, probe, b"]]")
            || has(bytes, probe, b"@@")
            || has(bytes, probe, b">@")
        {
            break;
        }
        if !byte.is_ascii() && char_at(bytes, probe).is_some_and(char::is_whitespace) {
            break;
        }
        probe += 1;
    }
    (close_end <= probe).then_some(close_end)
}

pub(crate) fn wikidot_scan_url_body_past_bold_dash_tail(
    bytes: &[u8],
    start: usize,
) -> Option<usize> {
    scan_url_body_impl(bytes, start, false, true)
        .and_then(|(end, extended)| extended.then_some(end))
}

fn scan_url_body_impl(
    bytes: &[u8],
    start: usize,
    bracket_run: bool,
    extend_bold_dash_tail: bool,
) -> Option<(usize, bool)> {
    let mut end = start;
    let mut extended_bold_dash_tail = false;
    let mut raw_alt_checked = false;
    while end < bytes.len() {
        let character = char_at(bytes, end)?;
        if !raw_alt_checked && has(bytes, end, b"@<") {
            raw_alt_checked = true;
            let mut probe = end + 2;
            let mut closed = false;
            while probe < bytes.len() {
                if matches!(bytes[probe], b'\n' | b'\r') {
                    break;
                }
                if has(bytes, probe, b">@") {
                    closed = true;
                    break;
                }
                probe += 1;
            }
            if closed {
                break;
            }
        }
        if has(bytes, end, b"**")
            && let Some(relative_close) = bytes[end + 2..]
                .windows(2)
                .position(|window| window == b"**")
        {
            let inner = &bytes[end + 2..end + 2 + relative_close];
            let dash_tail = inner.windows(2).position(|window| window == b"--");
            if let Some(offset) = dash_tail.filter(|offset| {
                extend_bold_dash_tail
                    && *offset > 0
                    && inner
                        .first()
                        .is_some_and(|byte| is_wikidot_url_terminal_byte(*byte))
                    && inner[*offset..].iter().all(|byte| *byte == b'-')
            }) {
                end += 2 + offset;
                extended_bold_dash_tail = true;
                break;
            }
            if dash_tail.is_some() || inner.windows(3).any(|window| window == b"...") {
                break;
            }
        }
        if wikidot_dash_split_bold_pair_end(bytes, end).is_some()
            || wikidot_trailing_format_pair(bytes, end)
        {
            break;
        }
        let delimiter = matches!(
            bytes[end],
            b'\n' | b'\r' | b' ' | b'\t' | b'"' | b'\'' | b'|'
        ) || (bytes[end] == b'['
            && (!bracket_run || has(bytes, end, b"[[")))
            || (bytes[end] == b']' && !bracket_run);
        if delimiter
            || character.is_whitespace()
            || is_discarded_control(bytes[end])
            || matches!(bytes[end], 0x1b | 0x7f)
            || is_url_terminal_backslash(bytes, end)
            || has(bytes, end, b">@")
            || has(bytes, end, b"@@")
        {
            break;
        }
        end += character.len_utf8();
    }

    (end > start).then_some((end, extended_bold_dash_tail))
}

pub(crate) fn is_url_terminal_backslash(bytes: &[u8], index: usize) -> bool {
    bytes[index] == b'\\' && index + 1 == bytes.len()
}

fn char_at(bytes: &[u8], index: usize) -> Option<char> {
    let width = match *bytes.get(index)? {
        0x00..=0x7f => 1,
        0xc0..=0xdf => 2,
        0xe0..=0xef => 3,
        0xf0..=0xf7 => 4,
        _ => return None,
    };
    std::str::from_utf8(bytes.get(index..index + width)?)
        .ok()?
        .chars()
        .next()
}

fn scan_identifier_or_email(bytes: &[u8], start: usize) -> (Token, usize) {
    debug_assert!(bytes[start].is_ascii_alphanumeric());

    let identifier_end = scan_identifier(bytes, start);
    match bytes.get(identifier_end) {
        Some(b' ' | b'\t' | b'\n' | b'\r') | None => {
            return (Token::Identifier, identifier_end);
        }
        _ => {}
    }

    let local_end = scan_email_dotted(bytes, start, is_email_local_byte);
    if bytes.get(local_end) != Some(&b'@') {
        return (Token::Identifier, identifier_end);
    }
    let domain_start = local_end + 1;
    let domain_end = scan_email_dotted(bytes, domain_start, is_email_label_byte);
    let has_second_label = bytes[domain_start..domain_end].contains(&b'.');
    if domain_end == domain_start || !has_second_label {
        return (Token::Identifier, identifier_end);
    }

    (Token::Email, domain_end)
}

fn is_email_local_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-')
}

fn is_email_label_byte(byte: u8) -> bool {
    byte.is_ascii_alphanumeric() || byte == b'-'
}

fn scan_email_dotted(bytes: &[u8], start: usize, part: fn(u8) -> bool) -> usize {
    let mut end = start;
    while bytes.get(end).copied().is_some_and(part) {
        crate::work::record_work(1);
        end += 1;
        if bytes.get(end) == Some(&b'.') && bytes.get(end + 1).copied().is_some_and(part)
        {
            end += 1;
        }
    }
    end
}

fn scan_identifier(bytes: &[u8], start: usize) -> usize {
    let mut end = start;
    while end < bytes.len() && bytes[end].is_ascii_alphanumeric() {
        crate::work::record_work(1);
        end += 1;
    }
    end
}

fn scan_variable(bytes: &[u8], start: usize) -> Option<usize> {
    if !has(bytes, start, b"{$") {
        return None;
    }

    let identifier_start = start + 2;
    let identifier_end = scan_identifier(bytes, identifier_start);
    if identifier_end == identifier_start || bytes.get(identifier_end) != Some(&b'}') {
        return None;
    }

    Some(identifier_end + 1)
}

fn scan_newline(bytes: &[u8], start: usize) -> Option<(Token, usize)> {
    let mut end = start;
    let mut count = 0;

    while let Some(next) = scan_newline_once(bytes, end) {
        end = next;
        count += 1;
    }

    match count {
        0 => None,
        1 => Some((Token::LineBreak, end)),
        _ => Some((Token::ParagraphBreak, end)),
    }
}

fn scan_newline_once(bytes: &[u8], start: usize) -> Option<usize> {
    match bytes.get(start) {
        Some(b'\r') if bytes.get(start + 1) == Some(&b'\n') => Some(start + 2),
        Some(b'\r' | b'\n') => Some(start + 1),
        _ => None,
    }
}

fn scan_space(bytes: &[u8], start: usize) -> usize {
    let mut end = start;
    while end < bytes.len() && matches!(bytes[end], b' ' | b'\t') {
        end += 1;
    }
    end
}

fn scan_same(bytes: &[u8], start: usize, byte: u8) -> usize {
    let mut end = start;
    while end < bytes.len() && bytes[end] == byte {
        end += 1;
    }
    end
}

fn has(bytes: &[u8], start: usize, literal: &[u8]) -> bool {
    bytes
        .get(start..start.saturating_add(literal.len()))
        .is_some_and(|candidate| candidate == literal)
}

fn comment_closer_bracket_at(bytes: &[u8], start: usize) -> Option<usize> {
    if bytes.get(start) != Some(&b'-') {
        return None;
    }
    let end = scan_same(bytes, start, b'-');
    (end - start >= 2 && bytes.get(end) == Some(&b']')).then_some(end)
}

fn next_char_end(text: &str, start: usize) -> usize {
    if text.as_bytes()[start].is_ascii() {
        start + 1
    } else {
        start
            + text[start..]
                .chars()
                .next()
                .expect("valid UTF-8")
                .len_utf8()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_continued_boundary_is_one_line_break_token() {
        let tokens = extract_all("\\\n");

        assert_eq!(tokens.len(), 3);
        assert_eq!(tokens[0].token, Token::InputStart);
        assert_eq!(tokens[1].token, Token::LineBreak);
        assert_eq!(tokens[1].slice, "\\\n");
        assert_eq!(tokens[2].token, Token::InputEnd);
    }

    #[test]
    fn malformed_comment_candidate_scan_is_linear_and_token_memory_is_bounded() {
        let input = "A[!--hidden------ ]B".repeat(32_768);
        let (tokens, comment_scan_visits) =
            extract_all_with_comment_scan_visits(&input, false);

        assert!(comment_scan_visits <= input.len());
        assert!(tokens.len() <= input.len() + 2);
        assert!(tokens.iter().all(|token| token.token != Token::LeftComment),);
    }

    #[test]
    fn comment_closer_scan_is_lazy_for_inputs_without_candidates() {
        let input = "ordinary --] punctuation".repeat(4_096);
        let (_, comment_scan_visits) =
            extract_all_with_comment_scan_visits(&input, false);

        assert_eq!(comment_scan_visits, 0);
    }

    #[test]
    fn active_comment_closer_owns_only_the_first_bracket_of_a_run() {
        let active = extract_all("[!--x--]]]");
        let active_tokens = active.iter().map(|token| token.token).collect::<Vec<_>>();
        assert_eq!(
            active_tokens,
            vec![
                Token::InputStart,
                Token::LeftComment,
                Token::Identifier,
                Token::DoubleDash,
                Token::RightBracket,
                Token::RightBlock,
                Token::InputEnd,
            ],
        );

        let ordinary = extract_all("x--]]]");
        assert!(ordinary.iter().any(|token| token.token == Token::RightLink),);
    }

    #[test]
    fn email_tokens_leave_pipe_ownership_to_the_parser() {
        for input in [
            "MAILTO:User@Example.COM|Label",
            "MailTo:User@Example.COM|Label",
            "mailto:o'hara@example.com|Label",
        ] {
            let tokens = extract_all(input);
            assert!(
                tokens.iter().any(|token| token.token == Token::Pipe),
                "{input}: {tokens:#?}"
            );
            assert!(
                tokens
                    .iter()
                    .filter(|token| token.token == Token::Email)
                    .all(|token| !token.slice.contains('|')),
                "{input}: {tokens:#?}",
            );
        }
    }

    #[test]
    fn url_scan_decodes_multibyte_characters_and_stops_at_unicode_whitespace() {
        let url = |input: &str| {
            extract_all(input)
                .into_iter()
                .find(|token| token.token == Token::Url)
                .map(|token| token.slice.to_owned())
        };

        assert_eq!(
            url("see https://example.com/ü日本🎉 then"),
            Some("https://example.com/ü日本🎉".to_owned()),
        );
        assert_eq!(
            url("https://example.com/日本\u{3000}after"),
            Some("https://example.com/日本".to_owned()),
        );
        assert_eq!(char_at("ü".as_bytes(), 1), None);
    }

    #[test]
    fn many_urls_in_a_long_input_tokenize_in_linear_time() {
        let input = "see https://scp-wiki.wikidot.com/scp-173 and more\n".repeat(32_768);
        crate::reset_work();
        let tokens = extract_all(&input);

        assert_eq!(
            tokens
                .iter()
                .filter(|token| token.token == Token::Url)
                .count(),
            32_768,
        );
        assert!(
            crate::work_within_linear_bound(256, 4096),
            "work {} exceeded linear bound for {} input bytes",
            crate::work_units(),
            crate::input_bytes(),
        );
    }

    #[test]
    fn leading_space_before_equals_is_a_separate_token() {
        let tokens = Token::extract_all("A\n ====\nB");
        let kinds = tokens.iter().map(|token| token.token).collect::<Vec<_>>();
        assert!(
            kinds.windows(3).any(|window| {
                window == [Token::LineBreak, Token::Whitespace, Token::Equals]
            }),
            "{kinds:?}",
        );
    }
}
