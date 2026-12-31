use super::{ExtractedToken, Token};
use crate::parsing::wikidot_text::is_discarded_control_byte as is_discarded_control;

struct RawScanTables<'a> {
    double_close_owned: &'a [bool],
    angle_close_positions: &'a [bool],
    angle_end_positions: &'a [usize],
    ordinary_double_close_exists: &'a [bool],
}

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
    let quad_dash_markers = quad_dash_body_markers(bytes);
    let (
        angle_raw_end_positions,
        ordinary_double_close_exists,
        double_raw_close_owned,
        angle_raw_close_positions,
    ) = if bytes.contains(&b'@') {
        let angle_raw_end_positions = angle_raw_end_positions(bytes);
        let ordinary_double_close_exists = ordinary_double_close_exists(bytes);
        let (double_raw_close_owned, angle_raw_close_positions) =
            double_raw_close_ownership(bytes, &angle_raw_end_positions);
        (
            angle_raw_end_positions,
            ordinary_double_close_exists,
            double_raw_close_owned,
            angle_raw_close_positions,
        )
    } else {
        (Vec::new(), Vec::new(), Vec::new(), Vec::new())
    };
    let raw_tables = RawScanTables {
        double_close_owned: &double_raw_close_owned,
        angle_close_positions: &angle_raw_close_positions,
        angle_end_positions: &angle_raw_end_positions,
        ordinary_double_close_exists: &ordinary_double_close_exists,
    };
    let mut comment_closers = CommentCloserCursor::new(bytes);
    let mut comment_active = false;
    let mut comment_closer_bracket = None;
    let mut quad_dash_body_marker = None;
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
            &raw_tables,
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
        let mut token = token;
        if quad_dash_body_marker == Some(start) && token == Token::DoubleDash {
            token = Token::TripleDash;
            quad_dash_body_marker = None;
        }
        if token == Token::TripleDash
            && end - start == 4
            && split_dash_run_allowed(bytes, start, end)
        {
            if line_contains_footage_marker(bytes, start) {
                push_dash_run(&mut tokens, text, start, end, true);
                crate::work::record_work(1);
                index = end;
                continue;
            }
            quad_dash_body_marker = quad_dash_marker_allowed(bytes, start, end)
                .then(|| quad_dash_markers.get(end).copied())
                .flatten();
            if quad_dash_body_marker == Some(usize::MAX) {
                quad_dash_body_marker = None;
            }
            if quad_dash_body_marker.is_some() {
                crate::work::record_work(1);
                push(&mut tokens, text, Token::DoubleDash, start, end);
            } else {
                crate::work::record_work(1);
                push(&mut tokens, text, Token::TripleDash, start, end);
            }
        } else if token == Token::TripleDash
            && end - start >= 4
            && (end - start) % 5 >= 2
            && split_dash_run_allowed(bytes, start, end)
        {
            push_dash_run(
                &mut tokens,
                text,
                start,
                end,
                line_contains_footage_marker(bytes, start),
            );
            crate::work::record_work((end - start).div_ceil(5));
        } else {
            crate::work::record_work(1);
            push(&mut tokens, text, token, start, end);
        }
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

fn push_dash_run<'t>(
    tokens: &mut Vec<ExtractedToken<'t>>,
    text: &'t str,
    start: usize,
    end: usize,
    split_quad: bool,
) {
    let mut cursor = start;
    while end - cursor >= 5 {
        push(tokens, text, Token::TripleDash, cursor, cursor + 5);
        cursor += 5;
    }
    match end - cursor {
        4 => {
            if split_quad {
                push(tokens, text, Token::DoubleDash, cursor, cursor + 2);
                push(tokens, text, Token::DoubleDash, cursor + 2, end);
            } else {
                push(tokens, text, Token::TripleDash, cursor, end);
            }
        }
        3 => {
            push(tokens, text, Token::DoubleDash, cursor, cursor + 2);
            push(tokens, text, Token::Other, cursor + 2, end);
        }
        2 => push(tokens, text, Token::DoubleDash, cursor, end),
        1 => push(tokens, text, Token::Other, cursor, end),
        0 => {}
        _ => unreachable!(),
    }
}

fn standalone_dash_run(bytes: &[u8], start: usize, end: usize) -> bool {
    let at_physical_line_start =
        start == 0 || matches!(bytes.get(start - 1), Some(b'\r' | b'\n'));
    let line_suffix_is_space = bytes[end..]
        .iter()
        .take_while(|byte| !matches!(byte, b'\r' | b'\n'))
        .all(|byte| matches!(byte, b' ' | b'\t'));
    (at_physical_line_start || line_prefix_is_blockquote(bytes, start))
        && line_suffix_is_space
}

fn preserve_dash_run(bytes: &[u8], start: usize, end: usize) -> bool {
    standalone_dash_run(bytes, start, end)
        || bytes[end..].starts_with(b"||")
        || bytes.get(end) == Some(&b']')
}

fn split_dash_run_allowed(bytes: &[u8], start: usize, end: usize) -> bool {
    if preserve_dash_run(bytes, start, end) {
        return false;
    }
    line_contains_table_delimiter(bytes, end)
        || line_contains_footage_marker(bytes, end)
        || line_contains_embedded_quad(bytes, start, end)
}

fn line_bounds(bytes: &[u8], position: usize) -> (usize, usize) {
    let start = bytes[..position]
        .iter()
        .rposition(|byte| matches!(byte, b'\r' | b'\n'))
        .map_or(0, |offset| offset + 1);
    let end = bytes[position..]
        .iter()
        .position(|byte| matches!(byte, b'\r' | b'\n'))
        .map_or(bytes.len(), |offset| position + offset);
    (start, end)
}

fn line_prefix_is_blockquote(bytes: &[u8], position: usize) -> bool {
    let (line_start, _) = line_bounds(bytes, position);
    let mut prefix = &bytes[line_start..position];
    loop {
        prefix = prefix.strip_prefix(b" ").unwrap_or(prefix);
        if let Some(rest) = prefix.strip_prefix(b">") {
            prefix = rest;
            continue;
        }
        return prefix.is_empty();
    }
}

fn line_contains_table_delimiter(bytes: &[u8], position: usize) -> bool {
    let (start, end) = line_bounds(bytes, position);
    bytes[start..end].windows(2).any(|window| window == b"||")
}

fn line_contains_footage_marker(bytes: &[u8], position: usize) -> bool {
    let (start, end) = line_bounds(bytes, position);
    let line = &bytes[start..end];
    line.windows(2 + 4 + b"[Footage Ends]".len()).any(|window| {
        window.starts_with(b"\xc2\xa0----")
            && window[6..].eq_ignore_ascii_case(b"[Footage Ends]")
    })
}

fn line_contains_embedded_quad(bytes: &[u8], start: usize, end: usize) -> bool {
    let (line_start, line_end) = line_bounds(bytes, start);
    let mut has_long = false;
    let mut cursor = line_start;
    while cursor < line_end {
        if bytes[cursor] != b'-' {
            cursor += 1;
            continue;
        }
        let run_start = cursor;
        while cursor < line_end && bytes[cursor] == b'-' {
            cursor += 1;
        }
        let run_len = cursor - run_start;
        if run_start == start && cursor == end {
            has_long = run_len >= 5;
        } else if run_len == 4
            && run_start > line_start
            && cursor < line_end
            && !is_dash_padding(bytes.get(run_start - 1).copied())
            && !is_dash_padding(bytes.get(cursor).copied())
        {
            return has_long;
        }
    }
    false
}

fn quad_dash_marker_allowed(bytes: &[u8], start: usize, end: usize) -> bool {
    let line_end = bytes[end..]
        .iter()
        .position(|byte| matches!(byte, b'\r' | b'\n'))
        .map_or(bytes.len(), |offset| end + offset);
    matches!(bytes.get(end), Some(b' ' | b'\t'))
        && bytes[end..line_end]
            .windows(2)
            .any(|window| window == b"||")
        && !bytes[line_bounds(bytes, start).0..start]
            .windows(2)
            .any(|window| window == b"||")
}

fn quad_dash_body_markers(bytes: &[u8]) -> Vec<usize> {
    let mut markers = vec![usize::MAX; bytes.len() + 1];
    let mut first_candidate = None;
    let mut has_close = false;
    for cursor in (0..bytes.len()).rev() {
        if bytes.get(cursor) == Some(&b'-')
            && bytes.get(cursor + 1) == Some(&b'-')
            && bytes.get(cursor + 2) != Some(&b'-')
        {
            if has_close && !is_dash_padding(bytes.get(cursor + 2).copied()) {
                first_candidate = Some(cursor);
            }
            if cursor > 0 && !is_dash_padding(bytes.get(cursor - 1).copied()) {
                has_close = true;
            }
        }
        markers[cursor] = first_candidate.unwrap_or(usize::MAX);
    }
    markers
}

fn is_dash_padding(byte: Option<u8>) -> bool {
    matches!(byte, Some(b' ' | b'\t' | b'\r' | b'\n') | None)
}

#[cfg(test)]
pub(super) fn rewrite_pest_dash_runs<'t>(
    text: &'t str,
    tokens: Vec<ExtractedToken<'t>>,
) -> Vec<ExtractedToken<'t>> {
    let bytes = text.as_bytes();
    let quad_dash_markers = quad_dash_body_markers(bytes);
    let mut rewritten = Vec::with_capacity(tokens.len() + 4);
    let mut quad_dash_body_marker = None;
    for token in tokens {
        let mut token = token;
        if quad_dash_body_marker == Some(token.span_start())
            && token.token == Token::DoubleDash
        {
            token.token = Token::TripleDash;
            quad_dash_body_marker = None;
        }
        if token.token == Token::TripleDash
            && token.len() == 4
            && split_dash_run_allowed(bytes, token.span_start(), token.span_end())
        {
            if line_contains_footage_marker(bytes, token.span_start()) {
                push_dash_run(
                    &mut rewritten,
                    text,
                    token.span_start(),
                    token.span_end(),
                    true,
                );
                continue;
            }
            quad_dash_body_marker =
                quad_dash_marker_allowed(bytes, token.span_start(), token.span_end())
                    .then(|| quad_dash_markers.get(token.span_end()).copied())
                    .flatten();
            if quad_dash_body_marker == Some(usize::MAX) {
                quad_dash_body_marker = None;
            }
            if quad_dash_body_marker.is_some() {
                token.token = Token::DoubleDash;
                rewritten.push(token);
            } else {
                rewritten.push(token);
            }
        } else if token.token == Token::TripleDash
            && token.len() >= 4
            && token.len() % 5 >= 2
            && split_dash_run_allowed(bytes, token.span_start(), token.span_end())
        {
            push_dash_run(
                &mut rewritten,
                text,
                token.span_start(),
                token.span_end(),
                line_contains_footage_marker(bytes, token.span_start()),
            );
        } else {
            rewritten.push(token);
        }
    }
    rewritten
}

fn next_token(
    text: &str,
    bytes: &[u8],
    start: usize,
    valid_comment_opener: bool,
    force_right_bracket: bool,
    bracket_run_offset: usize,
    raw_tables: &RawScanTables<'_>,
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

    if matches!(byte, b'_' | b'-')
        && let Some(end) = scan_email(bytes, start)
    {
        return (Token::Email, end);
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
        raw_tables,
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
        let start = token.span_start();
        let divergent = token.token == Token::RightMath
            && has(bytes, start, b"$]]]")
            && !math_dollar_closes(bytes, start)
            && tokens.peek().is_some_and(|next| {
                next.token == Token::RightBracket && next.span_start() == token.span_end()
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
            slice: &text[start + 1..bracket.span_end()],
            span: start + 1..bracket.span_end(),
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
    close_owned: &[bool],
    angle_end_positions: &[usize],
    ordinary_close_exists: &[bool],
) {
    let bytes = text.as_bytes();
    let mut cursor = start;
    while cursor < end {
        if has(bytes, cursor, b"@@")
            && !(has(bytes, cursor + 1, b"@<")
                && angle_end_positions.get(cursor + 1).copied().unwrap_or(0) != 0
                && !ordinary_close_exists
                    .get(cursor + 2)
                    .copied()
                    .unwrap_or(false)
                && !close_owned.get(cursor).copied().unwrap_or(false))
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
    let angle_raw_end_positions = angle_raw_end_positions(bytes);
    let ordinary_close_exists = ordinary_double_close_exists(bytes);
    let (close_owned, angle_close_positions) =
        double_raw_close_ownership(bytes, &angle_raw_end_positions);
    let mut rewritten = Vec::with_capacity(tokens.len() + 4);
    let mut position = 0;
    for token in tokens {
        if token.span_start() < position {
            continue;
        }
        let start = token.span_start();
        if token.token == Token::Other
            && token.slice == "@"
            && has(bytes, start + 1, b"@<")
            && angle_raw_end_positions.get(start + 1).copied().unwrap_or(0) != 0
            && !ordinary_close_exists
                .get(start + 2)
                .copied()
                .unwrap_or(false)
            && close_owned.get(start).copied().unwrap_or(false)
        {
            push(&mut rewritten, text, Token::Raw, start, start + 2);
            let cursor = start + 2;
            if has(bytes, cursor, b"<<") {
                push(
                    &mut rewritten,
                    text,
                    Token::LeftDoubleAngle,
                    cursor,
                    cursor + 2,
                );
                position = cursor + 2;
            } else {
                push(&mut rewritten, text, Token::Other, cursor, cursor + 1);
                position = start + 3;
            }
            continue;
        }
        if token.token == Token::Raw
            && has(bytes, start + 1, b"@<")
            && angle_raw_end_positions.get(start + 1).copied().unwrap_or(0) != 0
            && !ordinary_close_exists
                .get(start + 2)
                .copied()
                .unwrap_or(false)
            && !close_owned.get(start).copied().unwrap_or(false)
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
            if angle_close_positions.get(start).copied().unwrap_or(false) {
                push(&mut rewritten, text, Token::RightRaw, start, start + 2);
                push_rewritten_at_run(
                    &mut rewritten,
                    text,
                    start + 2,
                    at_end,
                    &close_owned,
                    &angle_raw_end_positions,
                    &ordinary_close_exists,
                );
            } else {
                push(&mut rewritten, text, Token::Quote, start, start + 1);
                push_rewritten_at_run(
                    &mut rewritten,
                    text,
                    start + 1,
                    at_end,
                    &close_owned,
                    &angle_raw_end_positions,
                    &ordinary_close_exists,
                );
            }
            position = at_end;
            continue;
        }
        position = token.span_end();
        rewritten.push(token);
    }
    rewritten
}

fn double_raw_close_at(bytes: &[u8], body_start: usize) -> Option<usize> {
    let mut first_newline = None;
    let mut index = body_start;
    while index + 1 < bytes.len() {
        if has(bytes, index, b"@@") {
            return match first_newline {
                None => Some(index),
                Some(newline) if newline + 1 == index => Some(index),
                Some(_) => None,
            };
        }
        if bytes[index] == b'\r' {
            return None;
        }
        if bytes[index] == b'\n' {
            if first_newline.is_some() {
                return None;
            }
            first_newline = Some(index);
        }
        if first_newline.is_some_and(|newline| index > newline + 1) {
            return None;
        }
        index += 1;
    }
    None
}

fn angle_raw_end_positions(bytes: &[u8]) -> Vec<usize> {
    let mut ends = vec![0; bytes.len() + 1];
    let mut next_close = None;
    for index in (0..bytes.len()).rev() {
        if matches!(bytes[index], b'\r' | b'\n') {
            next_close = None;
            continue;
        }
        if has(bytes, index, b">@") {
            next_close = Some(index);
        }
        if has(bytes, index, b"@<") {
            ends[index] = next_close.map_or(0, |close| close + 2);
        }
    }
    ends
}

fn ordinary_double_close_exists(bytes: &[u8]) -> Vec<bool> {
    let mut exists = vec![false; bytes.len() + 1];
    let mut line_start = 0;
    while line_start <= bytes.len() {
        let mut line_end = line_start;
        while line_end < bytes.len() && !matches!(bytes[line_end], b'\r' | b'\n') {
            line_end += 1;
        }
        let next_line_starts_pair = line_end < bytes.len()
            && bytes[line_end] == b'\n'
            && has(bytes, line_end + 1, b"@@");
        let mut seen_pair = false;
        for index in (line_start..line_end).rev() {
            if index + 1 < line_end && has(bytes, index, b"@@") {
                seen_pair = true;
            }
            exists[index] = seen_pair || next_line_starts_pair;
        }
        exists[line_end] = next_line_starts_pair;
        if line_end == bytes.len() {
            break;
        }
        line_start = line_end + 1;
    }
    exists
}

fn double_raw_close_ownership(
    bytes: &[u8],
    angle_raw_end_positions: &[usize],
) -> (Vec<bool>, Vec<bool>) {
    let mut double_close_owned = vec![false; bytes.len() + 1];
    let mut angle_close_positions = vec![false; bytes.len() + 1];
    let mut index = 0;
    while index + 1 < bytes.len() {
        let angle_end = angle_raw_end_positions[index];
        if angle_end != 0 {
            angle_close_positions[angle_end - 2] = true;
            index = angle_end;
            continue;
        }
        if has(bytes, index, b"@@") {
            let run_end = scan_same(bytes, index, b'@');
            let run_len = run_end - index;
            if matches!(run_len, 2 | 3) {
                let Some(close) = double_raw_close_at(bytes, index + 2) else {
                    break;
                };
                double_close_owned[close] = true;
                index = close + 2;
            } else {
                index = run_end;
            }
        } else {
            index += 1;
        }
    }
    (double_close_owned, angle_close_positions)
}

fn scan_literal(
    bytes: &[u8],
    start: usize,
    valid_comment_opener: bool,
    force_right_bracket: bool,
    bracket_run_offset: usize,
    raw_tables: &RawScanTables<'_>,
) -> Option<(Token, usize)> {
    let result = match bytes[start] {
        b'@' if has(bytes, start, b"@@")
            && !(has(bytes, start + 1, b"@<")
                && raw_tables
                    .angle_end_positions
                    .get(start + 1)
                    .copied()
                    .unwrap_or(0)
                    != 0
                && !raw_tables
                    .ordinary_double_close_exists
                    .get(start + 2)
                    .copied()
                    .unwrap_or(false)
                && !raw_tables
                    .double_close_owned
                    .get(start)
                    .copied()
                    .unwrap_or(false)) =>
        {
            (Token::Raw, start + 2)
        }
        b'@' if has(bytes, start, b"@<") => (Token::LeftRaw, start + 2),
        b'>' if has(bytes, start, b">@")
            && (bytes.get(start + 2) != Some(&b'@')
                || bytes.get(start + 3) == Some(&b'<')
                || (has(bytes, start + 2, b"@@")
                    && raw_tables
                        .angle_close_positions
                        .get(start)
                        .copied()
                        .unwrap_or(false))) =>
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
                unreachable!()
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
        unreachable!();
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
    if end > start && has(bytes, end, b"@@") {
        return true;
    }
    let inline_closer = has(bytes, start, b"}}")
        || has(bytes, start, b"**")
        || has(bytes, start, b"//")
        || has(bytes, start, b"__")
        || has(bytes, start, b"--")
        || has(bytes, start, b"^^")
        || has(bytes, start, b",,");
    if !inline_closer {
        return false;
    }
    let mut cursor = start + 2;
    while cursor < bytes.len() {
        if has(bytes, cursor, b"@@") {
            return true;
        }
        let byte = bytes[cursor];
        if matches!(byte, b'\n' | b'\r' | b' ' | b'\t') {
            return false;
        }
        if byte.is_ascii() {
            cursor += 1;
        } else {
            let Some(ch) = char_at(bytes, cursor) else {
                return false;
            };
            if ch.is_whitespace() {
                return false;
            }
            cursor += ch.len_utf8();
        }
    }
    false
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

pub(crate) fn wikidot_url_terminal_follows(source: &str, start: usize) -> bool {
    source.as_bytes()[start..]
        .iter()
        .take_while(|byte| !matches!(byte, b' ' | b'\t' | b'\n' | b'"' | b'\''))
        .any(|byte| is_wikidot_url_terminal_byte(*byte))
}

/// Monotone lookahead state for one URL body scan.
///
/// The format-pair, dash-split, and bibcite probes below each search
/// forward from the current scan position, and the scan position only
/// moves forward, so every search can resume where the previous one
/// stopped instead of rescanning the suffix from every opener. A URL
/// body full of unclosed `{{` openers, `**a` runs, or `((bibcite `
/// heads used to cost quadratic counted work; with these cursors each
/// pattern and predicate scans the body once per URL scan. Standalone
/// callers construct a fresh lookahead and query it once, which
/// preserves their exact previous semantics.
#[derive(Default)]
struct UrlLookahead {
    bold: OccurrenceCursor,
    caret: OccurrenceCursor,
    comma: OccurrenceCursor,
    brace_close: OccurrenceCursor,
    dash: OccurrenceCursor,
    dots: OccurrenceCursor,
    bibcite_close: OccurrenceCursor,
    terminal: FirstPositionCursor,
    format_break: FirstPositionCursor,
    dash_invalid: FirstPositionCursor,
    newline: FirstPositionCursor,
    non_space_tab: FirstPositionCursor,
}

/// First occurrence of a fixed byte pattern at or after a query
/// position, with the search frontier shared across queries.
#[derive(Default)]
struct OccurrenceCursor {
    searched_from: usize,
    found: Option<usize>,
    exhausted: bool,
}

impl OccurrenceCursor {
    fn next(&mut self, bytes: &[u8], pattern: &[u8], from: usize) -> Option<usize> {
        if self.searched_from <= from {
            if let Some(found) = self.found
                && found >= from
            {
                return Some(found);
            }
            if self.exhausted {
                return None;
            }
        }
        if from >= bytes.len() {
            return None;
        }
        let limit = match self.found {
            Some(found) if found >= from => (found + pattern.len()).min(bytes.len()),
            _ => bytes.len(),
        };
        let mut scanned = 0usize;
        let result = bytes[from..limit]
            .windows(pattern.len())
            .position(|window| {
                scanned += 1;
                window == pattern
            })
            .map(|offset| from + offset);
        crate::work::record_work(scanned);
        self.searched_from = from;
        self.found = result;
        self.exhausted = result.is_none() && limit == bytes.len();
        result
    }
}

/// First position satisfying a predicate at or after a query position,
/// with the search frontier shared across queries.
#[derive(Default)]
struct FirstPositionCursor {
    searched_from: usize,
    found: Option<usize>,
    exhausted: bool,
}

impl FirstPositionCursor {
    fn next(
        &mut self,
        bytes: &[u8],
        from: usize,
        predicate: fn(&[u8], usize) -> bool,
    ) -> Option<usize> {
        if self.searched_from <= from {
            if let Some(found) = self.found
                && found >= from
            {
                return Some(found);
            }
            if self.exhausted {
                return None;
            }
        }
        if from >= bytes.len() {
            return None;
        }
        let limit = match self.found {
            Some(found) if found >= from => found + 1,
            _ => bytes.len(),
        };
        let mut position = from;
        let result = loop {
            if position >= limit {
                break None;
            }
            if predicate(bytes, position) {
                break Some(position);
            }
            position += 1;
        };
        crate::work::record_work(position - from + usize::from(result.is_some()));
        self.searched_from = from;
        self.found = result;
        self.exhausted = result.is_none() && limit == bytes.len();
        result
    }
}

fn url_terminal_at(bytes: &[u8], index: usize) -> bool {
    is_wikidot_url_terminal_byte(bytes[index])
}

fn url_format_break_at(bytes: &[u8], index: usize) -> bool {
    matches!(
        bytes[index],
        b'\n' | b'\r' | b' ' | b'\t' | b'"' | b'\'' | b'|'
    ) || has(bytes, index, b"[[")
        || has(bytes, index, b"]]")
        || has(bytes, index, b"@@")
        || has(bytes, index, b">@")
        || (!bytes[index].is_ascii()
            && char_at(bytes, index).is_some_and(char::is_whitespace))
}

fn url_dash_invalid_at(bytes: &[u8], index: usize) -> bool {
    let byte = bytes[index];
    byte.is_ascii_whitespace()
        || matches!(byte, b'"' | b'\'' | b'|' | b'[' | b']' | 0x1b)
        || has(bytes, index, b">@")
        || has(bytes, index, b"@@")
        || is_discarded_control(byte)
        || char_at(bytes, index).is_some_and(char::is_whitespace)
}

fn url_newline_at(bytes: &[u8], index: usize) -> bool {
    matches!(bytes[index], b'\n' | b'\r')
}

fn url_non_space_tab_at(bytes: &[u8], index: usize) -> bool {
    !matches!(bytes[index], b' ' | b'\t')
}

impl UrlLookahead {
    fn dash_split_bold_pair_end(&mut self, bytes: &[u8], start: usize) -> Option<usize> {
        if bytes.get(start..start + 2) != Some(&b"**"[..]) {
            return None;
        }
        let close = self.bold.next(bytes, b"**", start + 2)?;
        if close == start + 2 {
            return None;
        }
        if self
            .dash_invalid
            .next(bytes, start + 2, url_dash_invalid_at)
            .is_some_and(|invalid| invalid < close)
        {
            return None;
        }
        if self
            .dash
            .next(bytes, b"--", start + 2)
            .is_some_and(|dash| dash + 2 <= close)
            || self
                .dots
                .next(bytes, b"...", start + 2)
                .is_some_and(|dots| dots + 3 <= close)
        {
            return None;
        }
        let probe = self.bold.next(bytes, b"**", close + 2)?;
        if self
            .newline
            .next(bytes, close + 2, url_newline_at)
            .is_some_and(|newline| newline < probe)
        {
            return None;
        }
        let after_has_dash_or_dots = self
            .dash
            .next(bytes, b"--", close + 2)
            .is_some_and(|dash| dash + 2 <= probe)
            || self
                .dots
                .next(bytes, b"...", close + 2)
                .is_some_and(|dots| dots + 3 <= probe);
        after_has_dash_or_dots.then_some(close)
    }

    fn trailing_format_pair_end(&mut self, bytes: &[u8], start: usize) -> Option<usize> {
        let close = match bytes.get(start..start + 2) {
            Some(b"**") => self.bold.next(bytes, b"**", start + 2),
            Some(b"^^") => self.caret.next(bytes, b"^^", start + 2),
            Some(b",,") => self.comma.next(bytes, b",,", start + 2),
            Some(b"{{") => self.brace_close.next(bytes, b"}}", start + 2),
            _ => return None,
        }?;
        let close_end = close + 2;
        let terminal = self.terminal.next(bytes, start, url_terminal_at);
        let break_at = self.format_break.next(bytes, start, url_format_break_at);
        if let Some(terminal) = terminal
            && break_at.is_none_or(|break_at| terminal < break_at)
        {
            return None;
        }
        let probe = break_at.unwrap_or(bytes.len());
        (close_end <= probe).then_some(close_end)
    }

    fn bibcite_closed(&mut self, bytes: &[u8], probe_start: usize) -> bool {
        let Some(close) = self.bibcite_close.next(bytes, b"))", probe_start) else {
            return false;
        };
        if self
            .newline
            .next(bytes, probe_start, url_newline_at)
            .is_some_and(|newline| newline < close)
        {
            return false;
        }
        self.non_space_tab
            .next(bytes, probe_start, url_non_space_tab_at)
            .is_some_and(|non_space| non_space < close)
    }
}

pub(crate) fn wikidot_dash_split_bold_pair_end(
    bytes: &[u8],
    start: usize,
) -> Option<usize> {
    UrlLookahead::default().dash_split_bold_pair_end(bytes, start)
}

pub(crate) fn wikidot_trailing_format_pair(bytes: &[u8], start: usize) -> bool {
    wikidot_trailing_format_pair_end(bytes, start).is_some()
}

fn wikidot_trailing_del(bytes: &[u8], start: usize) -> bool {
    if bytes.get(start) != Some(&0x7f) {
        return false;
    }
    let mut probe = start + 1;
    while let Some(byte) = bytes.get(probe).copied() {
        crate::work::record_work(1);
        if is_wikidot_url_terminal_byte(byte) {
            return false;
        }
        if matches!(
            byte,
            b'\n' | b'\r' | b' ' | b'\t' | b'"' | b'\'' | b'|' | b'[' | b']' | 0x1b
        ) || has(bytes, probe, b"@@")
            || has(bytes, probe, b">@")
        {
            return true;
        }
        if !byte.is_ascii() {
            let Some(ch) = char_at(bytes, probe) else {
                return true;
            };
            if ch.is_whitespace() {
                return true;
            }
            probe += ch.len_utf8();
        } else {
            probe += 1;
        }
    }
    true
}

pub(crate) fn wikidot_trailing_format_pair_end(
    bytes: &[u8],
    start: usize,
) -> Option<usize> {
    UrlLookahead::default().trailing_format_pair_end(bytes, start)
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
    let mut lookahead = UrlLookahead::default();
    while end < bytes.len() {
        let character = char_at(bytes, end)?;
        if has(bytes, end, b"((bibcite")
            && bytes
                .get(end + "((bibcite".len())
                .is_some_and(|byte| matches!(byte, b' ' | b'\t'))
        {
            let probe_start = end + "((bibcite".len() + 1;
            if lookahead.bibcite_closed(bytes, probe_start) {
                break;
            }
        }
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
            && let Some(close) = lookahead.bold.next(bytes, b"**", end + 2)
        {
            let inner = &bytes[end + 2..close];
            let dash_tail = lookahead
                .dash
                .next(bytes, b"--", end + 2)
                .filter(|dash| dash + 2 <= close)
                .map(|dash| dash - (end + 2));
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
            if dash_tail.is_some()
                || lookahead
                    .dots
                    .next(bytes, b"...", end + 2)
                    .is_some_and(|dots| dots + 3 <= close)
            {
                break;
            }
        }
        if lookahead.dash_split_bold_pair_end(bytes, end).is_some()
            || lookahead.trailing_format_pair_end(bytes, end).is_some()
            || wikidot_trailing_del(bytes, end)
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
            || bytes[end] == 0x1b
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

    // The identifier prefix is ascii-alphanumeric, which is a strict subset
    // of email-local bytes, so the email scan can resume at the identifier
    // boundary instead of rescanning the same bytes; only the dot-driven
    // continuation needs the original start for its empty check.
    match scan_email_from_local_resume(bytes, identifier_end) {
        Some(end) => (Token::Email, end),
        None => (Token::Identifier, identifier_end),
    }
}

fn scan_email_from_local_resume(bytes: &[u8], resume: usize) -> Option<usize> {
    let mut local_end = resume;
    loop {
        while bytes
            .get(local_end)
            .copied()
            .is_some_and(is_email_local_byte)
        {
            crate::work::record_work(1);
            local_end += 1;
        }
        if bytes.get(local_end) == Some(&b'.')
            && bytes
                .get(local_end + 1)
                .copied()
                .is_some_and(is_email_local_byte)
        {
            local_end += 1;
            continue;
        }
        break;
    }
    scan_email_domain(bytes, local_end)
}

fn scan_email(bytes: &[u8], start: usize) -> Option<usize> {
    let local_end = scan_email_dotted(bytes, start, is_email_local_byte);
    if local_end == start {
        return None;
    }
    scan_email_domain(bytes, local_end)
}

fn scan_email_domain(bytes: &[u8], local_end: usize) -> Option<usize> {
    if bytes.get(local_end) != Some(&b'@') {
        return None;
    }
    let domain_start = local_end + 1;
    let mut domain_end = scan_email_dotted(bytes, domain_start, is_email_label_byte);
    if bytes
        .get(domain_end..)
        .is_some_and(|rest| rest.starts_with(b"://"))
    {
        for scheme in [&b"https"[..], &b"http"[..], &b"ftp"[..]] {
            if domain_end >= domain_start + scheme.len()
                && bytes[domain_end - scheme.len()..domain_end]
                    .eq_ignore_ascii_case(scheme)
            {
                let scheme_start = domain_end - scheme.len();
                if scheme_start > domain_start {
                    match bytes[scheme_start - 1] {
                        b'-' => {
                            domain_end = scheme_start;
                            break;
                        }
                        b'.' => {
                            domain_end = scheme_start - 1;
                            break;
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    let has_second_label = bytes[domain_start..domain_end].contains(&b'.');
    if domain_end == domain_start || !has_second_label {
        return None;
    }

    Some(domain_end)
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
    fn scan_email_rejects_empty_local_part() {
        assert_eq!(scan_email(b"@example.com", 0), None);
        assert_eq!(scan_email(b".a@example.com", 0), None);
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

    #[test]
    fn email_does_not_swallow_delimiter_separated_url_scheme() {
        let dash = Token::extract_all("user@example.com---https://example.com/u");
        assert_eq!(dash[1].token, Token::Email);
        assert_eq!(dash[1].slice, "user@example.com---");
        assert_eq!(dash[2].token, Token::Url);
        assert_eq!(dash[2].slice, "https://example.com/u");

        let dot = Token::extract_all("user@example.com.https://example.com/u");
        assert_eq!(dot[1].token, Token::Email);
        assert_eq!(dot[1].slice, "user@example.com");
        assert_eq!(dot[2].slice, ".");
        assert_eq!(dot[3].token, Token::Url);

        let glued = Token::extract_all("user@example.comhttps://example.com/u");
        assert_eq!(glued[1].token, Token::Email);
        assert_eq!(glued[1].slice, "user@example.comhttps");
    }

    #[test]
    fn rewritten_raw_runs_cover_angle_and_overlap_shapes() {
        let mut tokens = Vec::new();
        let angle_end_positions = [0, 3, 0, 0];
        let ordinary_close_exists = [false; 4];
        let close_owned = [false; 4];
        push_rewritten_at_run(
            &mut tokens,
            "@@<",
            0,
            3,
            &close_owned,
            &angle_end_positions,
            &ordinary_close_exists,
        );
        let kinds: Vec<_> = tokens.iter().map(|token| token.token).collect();
        assert_eq!(kinds, vec![Token::Other, Token::LeftRaw]);

        let text = "@@x@@<>@";
        let rewritten = rewrite_pest_raw_overlap_tokens(
            text,
            vec![ExtractedToken {
                token: Token::Other,
                slice: "@",
                span: 3..4,
            }],
        );
        let kinds: Vec<_> = rewritten
            .iter()
            .map(|token| (token.token, token.slice))
            .collect();
        assert_eq!(kinds, vec![(Token::Raw, "@@"), (Token::Other, "<")]);

        let text = "@@<x>@";
        let rewritten = rewrite_pest_raw_overlap_tokens(
            text,
            vec![ExtractedToken {
                token: Token::Raw,
                slice: "@@",
                span: 0..2,
            }],
        );
        let kinds: Vec<_> = rewritten
            .iter()
            .map(|token| (token.token, token.slice))
            .collect();
        assert_eq!(kinds, vec![(Token::Other, "@"), (Token::LeftRaw, "@<")]);

        let text = "@<x>@@@";
        let rewritten = rewrite_pest_raw_overlap_tokens(
            text,
            vec![ExtractedToken {
                token: Token::Quote,
                slice: ">",
                span: 3..4,
            }],
        );
        let kinds: Vec<_> = rewritten
            .iter()
            .map(|token| (token.token, token.slice))
            .collect();
        assert_eq!(kinds, vec![(Token::RightRaw, ">@"), (Token::Raw, "@@")]);
    }

    #[test]
    fn unicode_control_and_invalid_utf8_helpers_cover_edges() {
        assert!(wikidot_trailing_del(&[0x7f, 0xc0], 0));
        assert!(wikidot_trailing_del("\u{7f}\u{3000}".as_bytes(), 0));
        assert!(wikidot_trailing_del("\u{7f}é".as_bytes(), 0));
        assert_eq!(
            wikidot_trailing_format_pair_end("**\u{3000}**".as_bytes(), 0),
            None
        );
        assert_eq!(char_at(b"\xc0\x80", 0), None);
        assert_eq!(double_raw_close_at(b"\rxx", 0), None);
        assert!(!leading_at_run_closes_span(b"^^\xc0", 0));
        assert!(!leading_at_run_closes_span("^^\u{3000}".as_bytes(), 0));
        assert!(leading_at_run_closes_span("^^é@@".as_bytes(), 0));
    }

    #[test]
    fn dash_run_rewrite_covers_pending_and_restricted_quad_shapes() {
        let pending = Token::extract_all_pest("--------- ----");
        assert!(pending.iter().all(|token| token.token != Token::DoubleDash));

        let ordinary = Token::extract_all_pest("----a--b--");
        assert_eq!(
            ordinary
                .iter()
                .filter(|token| token.token == Token::DoubleDash)
                .count(),
            2,
        );

        for input in ["----[x]--", "---- || --x"] {
            let tokens = Token::extract_all_pest(input);
            assert!(tokens.iter().any(|token| token.token == Token::DoubleDash));
        }

        let source = "----[x--y--]";
        let rewritten = rewrite_pest_dash_runs(
            source,
            vec![
                ExtractedToken {
                    token: Token::TripleDash,
                    slice: &source[..4],
                    span: 0..4,
                },
                ExtractedToken {
                    token: Token::DoubleDash,
                    slice: &source[6..8],
                    span: 6..8,
                },
            ],
        );
        assert_eq!(rewritten[1].token, Token::DoubleDash);

        let source = "--------- ----";
        let rewritten = rewrite_pest_dash_runs(
            source,
            vec![
                ExtractedToken {
                    token: Token::TripleDash,
                    slice: &source[..9],
                    span: 0..9,
                },
                ExtractedToken {
                    token: Token::TripleDash,
                    slice: &source[10..],
                    span: 10..14,
                },
            ],
        );
        assert!(
            rewritten
                .iter()
                .all(|token| token.token != Token::DoubleDash)
        );
    }

    fn dash_token_spans(tokens: &[ExtractedToken]) -> Vec<(Token, usize, usize)> {
        tokens
            .iter()
            .filter(|token| matches!(token.token, Token::DoubleDash | Token::TripleDash))
            .map(|token| (token.token, token.span_start(), token.span_end()))
            .collect()
    }

    #[test]
    fn dash_run_rewrite_covers_quad_marker_shapes() {
        for tokens in [
            Token::extract_all("---- --a b-- || x"),
            Token::extract_all_pest("---- --a b-- || x"),
        ] {
            assert_eq!(
                dash_token_spans(&tokens),
                [
                    (Token::DoubleDash, 0, 4),
                    (Token::TripleDash, 5, 7),
                    (Token::DoubleDash, 10, 12),
                ],
            );
        }

        for tokens in [
            Token::extract_all("---- || --x"),
            Token::extract_all_pest("---- || --x"),
        ] {
            assert_eq!(
                dash_token_spans(&tokens),
                [(Token::TripleDash, 0, 4), (Token::DoubleDash, 8, 10)],
            );
        }

        for tokens in [
            Token::extract_all("--------- a----x"),
            Token::extract_all_pest("--------- a----x"),
        ] {
            assert_eq!(
                dash_token_spans(&tokens),
                [
                    (Token::TripleDash, 0, 5),
                    (Token::TripleDash, 5, 9),
                    (Token::TripleDash, 11, 15),
                ],
            );
        }
    }

    #[test]
    fn dash_run_rewrite_covers_footage_and_table_long_runs() {
        let footage = Token::extract_all_pest(
            "-----------------\u{a0}----[Footage Ends]------------------------",
        );
        assert_eq!(
            dash_token_spans(&footage),
            [
                (Token::TripleDash, 0, 5),
                (Token::TripleDash, 5, 10),
                (Token::TripleDash, 10, 15),
                (Token::DoubleDash, 15, 17),
                (Token::DoubleDash, 19, 21),
                (Token::DoubleDash, 21, 23),
                (Token::TripleDash, 37, 42),
                (Token::TripleDash, 42, 47),
                (Token::TripleDash, 47, 52),
                (Token::TripleDash, 52, 57),
                (Token::DoubleDash, 57, 59),
                (Token::DoubleDash, 59, 61),
            ],
        );

        let table = Token::extract_all_pest("|| --------- ||");
        assert_eq!(
            dash_token_spans(&table),
            [(Token::TripleDash, 3, 8), (Token::TripleDash, 8, 12)],
        );
    }
}
