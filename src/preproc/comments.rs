use super::parser_functions::LiteralRegionIndex;
use std::collections::BTreeSet;

pub(super) fn substitute_wikidot(text: &mut String) {
    crate::work::observe_input(text.len());
    if !text.contains("[!--") {
        return;
    }

    elide_comment_only_lines(text);
    if !text.contains("[!--") {
        return;
    }

    let literal_regions = LiteralRegionIndex::for_comments(text);
    let block_name_comments = regular_block_name_comment_starts(text);
    let spec_comments = iftags_spec_comment_starts(text);
    let code_closer_comments = code_closer_comment_starts(text);
    let mut output = String::with_capacity(text.len());
    let mut copied_until = 0usize;
    let mut scan = 0usize;
    let mut removed = false;
    let mut seams: Vec<usize> = Vec::new();
    let mut break_drops: Vec<std::ops::Range<usize>> = Vec::new();

    while let Some(relative_open) = text[scan..].find("[!--") {
        crate::work::record_work(1);
        let open = scan + relative_open;
        if literal_regions.contains(open)
            || block_name_comments.contains(&open)
            || spec_comments.contains(&open)
            || code_closer_comments.contains(&open)
        {
            scan = open + "[!--".len();
            continue;
        }

        let close_search = open + "[!--".len();
        let Some(close) = comment_close_end(text, close_search, &literal_regions) else {
            break;
        };
        if has_raw_escape(&text[open..close]) {
            scan = close;
            continue;
        }
        let (span_start, span_end) = (open, close);
        if let Some(closer_start) = hidden_iftags_opener_closer(text, open, close) {
            push_copied_range(
                &mut output,
                text,
                copied_until..closer_start,
                &break_drops,
            );
            copied_until = close;
            scan = close;
            removed = true;
            continue;
        }
        if comment_contains_iftags_head(&text[open..close]) {
            scan = close;
            continue;
        }
        if leading_comment_remains_an_owner_barrier(text, open, &literal_regions) {
            if line_remainder_splices(text, close, &literal_regions, &block_name_comments)
                && let Some(drop) = line_start_break_drop(text, open)
            {
                break_drops.push(drop);
            }
            scan = close;
            continue;
        }
        let (remove_start, remove_end) =
            comment_only_subscript(text, open, close).unwrap_or((span_start, span_end));
        push_copied_range(&mut output, text, copied_until..remove_start, &break_drops);
        seams.push(output.len());
        if remove_start == span_start
            && comment_elision_needs_raw_barrier(text, span_start, span_end)
        {
            output.push('\0');
        }
        copied_until = remove_end;
        scan = remove_end;
        removed = true;
    }

    if removed || !break_drops.is_empty() {
        push_copied_range(&mut output, text, copied_until..text.len(), &break_drops);
        collapse_comment_seams(&mut output, &seams);
        *text = output;
    }
}

/// Live Wikidot removes a whole physical line whose only content is a
/// column-0 comment: the comment and the newline that ends the comment's last
/// line both disappear, so the lines around it become adjacent. A remainder
/// after the closer (even a space) keeps the line in place and is left to the
/// ordinary comment path. Comments that open inside another comment (a closer
/// written as `[!----]`) are never treated as lines of their own.
fn elide_comment_only_lines(text: &mut String) {
    let literal_regions = LiteralRegionIndex::for_comments(text);
    let block_name_comments = regular_block_name_comment_starts(text);
    let spec_comments = iftags_spec_comment_starts(text);
    let code_closer_comments = code_closer_comment_starts(text);

    let mut output = String::with_capacity(text.len());
    let mut copied_until = 0usize;
    let mut scan = 0usize;
    let mut removed = false;
    while let Some(relative_open) = text[scan..].find("[!--") {
        crate::work::record_work(1);
        let open = scan + relative_open;
        if literal_regions.contains(open)
            || block_name_comments.contains(&open)
            || spec_comments.contains(&open)
            || code_closer_comments.contains(&open)
        {
            scan = open + "[!--".len();
            continue;
        }
        let line_start = text[..open].rfind('\n').map_or(0, |newline| newline + 1);
        if open != line_start {
            let Some(close) =
                comment_close_end(text, open + "[!--".len(), &literal_regions)
            else {
                break;
            };
            scan = close;
            continue;
        }
        let close_search = open + "[!--".len();
        let Some(close) = comment_close_end(text, close_search, &literal_regions) else {
            break;
        };
        if comment_contains_iftags_head(&text[open..close])
            || has_raw_escape(&text[open..close])
        {
            scan = close;
            continue;
        }

        if let Some(run) = table_comment_run(
            text,
            line_start,
            &literal_regions,
            &block_name_comments,
            &spec_comments,
            &code_closer_comments,
        ) && copied_until <= run.break_before_start
        {
            output.push_str(&text[copied_until..run.break_before_start]);
            for remainder in &run.remainders {
                output.push_str(&text[remainder.clone()]);
            }
            output.push_str(&text[run.trailing_break.clone()]);
            copied_until = run.resume;
            scan = run.resume;
            removed = true;
            continue;
        }

        let bytes = text.as_bytes();
        let mut end = close;
        if bytes.get(end) == Some(&b'\r') {
            end += 1;
        }
        let break_end = match bytes.get(end) {
            Some(b'\n') => Some(end + 1),
            None => Some(end),
            _ => None,
        };
        let Some(break_end) = break_end else {
            scan = close;
            continue;
        };
        if previous_line_is_blank(text, line_start) && next_line_is_blank(text, break_end)
        {
            scan = close;
            continue;
        }
        output.push_str(&text[copied_until..line_start]);
        copied_until = break_end;
        scan = break_end;
        removed = true;
    }

    if removed {
        output.push_str(&text[copied_until..]);
        *text = output;
    }
}

struct TableCommentRun {
    break_before_start: usize,
    remainders: Vec<std::ops::Range<usize>>,
    trailing_break: std::ops::Range<usize>,
    resume: usize,
}

fn table_comment_run(
    text: &str,
    run_start: usize,
    literal_regions: &LiteralRegionIndex,
    block_name_comments: &BTreeSet<usize>,
    spec_comments: &BTreeSet<usize>,
    code_closer_comments: &BTreeSet<usize>,
) -> Option<TableCommentRun> {
    let previous_start = previous_line_start(text, run_start)?;
    if !text[previous_start..].starts_with("||") {
        return None;
    }
    let break_before_start = line_break_start(text, run_start)?;
    let mut remainders = Vec::new();
    let mut cursor = run_start;
    let (trailing_break, resume) = loop {
        if !text[cursor..].starts_with("[!--")
            || literal_regions.contains(cursor)
            || block_name_comments.contains(&cursor)
            || spec_comments.contains(&cursor)
            || code_closer_comments.contains(&cursor)
        {
            return None;
        }
        let close = comment_close_end(text, cursor + "[!--".len(), literal_regions)?;
        if comment_contains_iftags_head(&text[cursor..close])
            || has_raw_escape(&text[cursor..close])
        {
            return None;
        }
        let content_end = text[close..]
            .find('\n')
            .map_or(text.len(), |offset| close + offset);
        let mut remainder_end = content_end;
        if remainder_end > close && text.as_bytes()[remainder_end - 1] == b'\r' {
            remainder_end -= 1;
        }
        if !text[close..remainder_end]
            .bytes()
            .all(|byte| matches!(byte, b' ' | b'\t'))
        {
            return None;
        }
        remainders.push(close..remainder_end);
        if content_end == text.len() {
            return None;
        }
        let next = content_end + 1;
        if text[next..].starts_with("||") {
            break (content_end..next, next);
        }
        cursor = next;
    };
    if remainders.iter().all(std::ops::Range::is_empty) {
        return None;
    }
    Some(TableCommentRun {
        break_before_start,
        remainders,
        trailing_break,
        resume,
    })
}

fn previous_line_start(text: &str, line_start: usize) -> Option<usize> {
    let before = text.get(..line_start.checked_sub(1)?)?;
    Some(before.rfind('\n').map_or(0, |newline| newline + 1))
}

fn line_break_start(text: &str, line_start: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    if line_start >= 2 && bytes[line_start - 2] == b'\r' && bytes[line_start - 1] == b'\n'
    {
        Some(line_start - 2)
    } else if line_start >= 1 && bytes[line_start - 1] == b'\n' {
        Some(line_start - 1)
    } else {
        None
    }
}

fn comment_close_end(
    source: &str,
    search_start: usize,
    literal_regions: &LiteralRegionIndex,
) -> Option<usize> {
    let mut cursor = search_start;
    while let Some(relative_close) = source[cursor..].find("--]") {
        crate::work::record_work(1);
        let close_start = cursor + relative_close;
        if literal_regions.contains(close_start) {
            cursor = close_start + "--]".len();
            continue;
        }
        return Some(close_start + "--]".len());
    }
    None
}

fn has_raw_escape(comment: &str) -> bool {
    let mut cursor = 0;
    while let Some(relative) = comment[cursor..].find("@@") {
        crate::work::record_work(1);
        let start = cursor + relative;
        let body_start = start + 2;
        let Some(relative_close) = comment[body_start..].find("@@") else {
            break;
        };
        let end = body_start + relative_close + 2;
        if end > body_start + 2 {
            return true;
        }
        cursor = end;
    }
    false
}

/// `,,[!-- c --],,` is a subscript whose body is only a comment. Live drops
/// the markers and the comment. A bare `,,,,` run is not that shape and stays.
fn comment_only_subscript(
    text: &str,
    open: usize,
    close: usize,
) -> Option<(usize, usize)> {
    let bytes = text.as_bytes();
    if open < 2 || close + 2 > bytes.len() {
        return None;
    }
    if &bytes[open - 2..open] != b",," || &bytes[close..close + 2] != b",," {
        return None;
    }
    if open >= 3 && bytes[open - 3] == b',' {
        return None;
    }
    if bytes.get(close + 2) == Some(&b',') {
        return None;
    }
    Some((open - 2, close + 2))
}

fn previous_line_is_blank(text: &str, line_start: usize) -> bool {
    if line_start == 0 {
        return false;
    }
    let before = &text[..line_start - 1];
    let start = before.rfind('\n').map_or(0, |offset| offset + 1);
    before[start..]
        .bytes()
        .all(|byte| matches!(byte, b' ' | b'\t' | b'\r'))
}

fn next_line_is_blank(text: &str, line_start: usize) -> bool {
    if line_start >= text.len() {
        return false;
    }
    let line_end = text[line_start..]
        .find('\n')
        .map_or(text.len(), |offset| line_start + offset);
    text[line_start..line_end]
        .bytes()
        .all(|byte| matches!(byte, b' ' | b'\t' | b'\r'))
}

/// Live Wikidot keeps the definition-list prefix width when a comment between
/// the marker and the first separator is elided: `: [!-- c --] : e` behaves
/// like `:  : e` (an empty key), not like `: : e`.
fn seam_run_starts_definition_list(text: &str, start: usize) -> bool {
    if start == 0 || text.as_bytes()[start - 1] != b':' {
        return false;
    }
    let colon = start - 1;
    colon == 0 || text.as_bytes()[colon - 1] == b'\n'
}

fn collapse_comment_seams(output: &mut String, seams: &[usize]) {
    if seams.is_empty() {
        return;
    }
    let heads = block_head_ranges(output);
    let bytes = output.as_bytes();
    let mut ranges = Vec::new();
    let mut index = 0;
    while index < bytes.len() {
        crate::work::record_work(1);
        if matches!(bytes[index], b' ' | b'\t') {
            let start = index;
            while index < bytes.len() && matches!(bytes[index], b' ' | b'\t') {
                crate::work::record_work(1);
                index += 1;
            }
            if index - start > 1
                && seams.iter().any(|&seam| start <= seam && seam <= index)
                && !heads
                    .iter()
                    .any(|head| head.start <= start && index <= head.end)
                && !seam_run_starts_definition_list(output, start)
            {
                ranges.push(start..index);
            }
        } else {
            index += 1;
        }
    }
    for range in ranges.into_iter().rev() {
        crate::work::record_work(1);
        let replacement = if end_block_link_comment_separator(output, range.start) {
            "  "
        } else {
            " "
        };
        output.replace_range(range, replacement);
    }
}

fn end_block_link_comment_separator(output: &str, run_start: usize) -> bool {
    let bytes = output.as_bytes();
    if run_start < 2 || bytes[run_start - 2] != b']' || bytes[run_start - 1] != b']' {
        return false;
    }
    let before = &output[..run_start - 2];
    let Some(open) = before.rfind("[[") else {
        return false;
    };
    let inside = &before[open + 2..];
    inside.starts_with('/') && !inside.contains('\n') && !inside.contains("]]")
}

fn block_head_ranges(text: &str) -> Vec<std::ops::Range<usize>> {
    let literal_regions = LiteralRegionIndex::new(text);
    let mut ranges = Vec::new();
    let mut search = 0usize;
    while let Some(relative_open) = text[search..].find("[[") {
        crate::work::record_work(1);
        let open = search + relative_open;
        if literal_regions.contains(open) {
            search = open + "[[".len();
            continue;
        }
        if let Some(relative_close) = text[open + "[[".len()..].find("]]") {
            ranges.push(open..open + "[[".len() + relative_close + "]]".len());
        }
        search = open + "[[".len();
    }
    ranges
}

/// Whether a comment's text carries an iftags head. Live Wikidot
/// pairs gates with closers inside comments, so eliding such a
/// comment would remove a gate's closer (or a nested gate's opener)
/// before the parser can pair with it; the comment stays in the text
/// and the comment rule consumes it as usual.
fn comment_contains_iftags_head(comment: &str) -> bool {
    let lower = comment.to_ascii_lowercase();
    lower.contains("[[iftags") || lower.contains("[[/iftags")
}

fn hidden_iftags_opener_closer(text: &str, open: usize, close: usize) -> Option<usize> {
    if !comment_leaves_iftags_opener_unmatched(&text[open..close]) {
        return None;
    }
    if !text[close..].to_ascii_lowercase().contains("[[/iftags]]") {
        return None;
    }
    let bytes = text.as_bytes();
    if bytes.get(close - 1) != Some(&b']') {
        return None;
    }
    let mut start = close - 1;
    while start > open && bytes[start - 1] == b'-' {
        crate::work::record_work(1);
        start -= 1;
    }
    Some(start)
}

fn comment_leaves_iftags_opener_unmatched(comment: &str) -> bool {
    let lower = comment.to_ascii_lowercase();
    let mut depth = 0usize;
    let mut cursor = 0usize;
    while cursor < lower.len() {
        crate::work::record_work(1);
        let rest = &lower[cursor..];
        let opener_at = rest.find("[[iftags");
        let closer_at = rest.find("[[/iftags]]");
        let (at, marker_len, opener) = match (opener_at, closer_at) {
            (None, None) => break,
            (Some(opener), Some(closer)) if closer < opener => {
                (closer, "[[/iftags]]".len(), false)
            }
            (Some(opener), _) => (opener, "[[iftags".len(), true),
            (None, Some(closer)) => (closer, "[[/iftags]]".len(), false),
        };
        if opener {
            depth += 1;
        } else {
            depth = depth.saturating_sub(1);
        }
        cursor += at + marker_len;
    }
    depth > 0
}

fn line_remainder_splices(
    source: &str,
    mut pos: usize,
    literal_regions: &LiteralRegionIndex,
    block_name_comments: &std::collections::BTreeSet<usize>,
) -> bool {
    let bytes = source.as_bytes();
    loop {
        while pos < source.len() && matches!(bytes[pos], b' ' | b'\t') {
            crate::work::record_work(1);
            pos += 1;
        }
        if pos >= source.len() {
            return false;
        }
        if bytes[pos] == b'\r' || bytes[pos] == b'\n' {
            if bytes[pos] == b'\r' && bytes.get(pos + 1) == Some(&b'\n') {
                pos += 2;
            } else {
                pos += 1;
            }
            match chained_comment_close(source, pos, literal_regions, block_name_comments)
            {
                Some(close) => {
                    pos = close;
                    continue;
                }
                None => return false,
            }
        }
        if source[pos..].starts_with("[!--") {
            match chained_comment_close(source, pos, literal_regions, block_name_comments)
            {
                Some(close) => {
                    pos = close;
                    continue;
                }
                None => return false,
            }
        }
        // Live Wikidot (anonymous PagePreview, 2026-11-05) elides a column-0
        // comment and one preceding line break whatever follows it: list
        // markers, headings, rules, separators and gallery heads all stay
        // literal text joined to the previous line. No construct is exempt.
        return true;
    }
}

fn chained_comment_close(
    source: &str,
    open: usize,
    literal_regions: &LiteralRegionIndex,
    block_name_comments: &std::collections::BTreeSet<usize>,
) -> Option<usize> {
    if !source[open..].starts_with("[!--")
        || literal_regions.contains(open)
        || block_name_comments.contains(&open)
    {
        return None;
    }
    let close = comment_close_end(source, open + "[!--".len(), literal_regions)?;
    if comment_contains_iftags_head(&source[open..close]) {
        return None;
    }
    Some(close)
}

fn push_copied_range(
    output: &mut String,
    text: &str,
    range: std::ops::Range<usize>,
    break_drops: &[std::ops::Range<usize>],
) {
    let mut cursor = range.start;
    for drop in break_drops {
        crate::work::record_work(1);
        if drop.end <= cursor {
            continue;
        }
        if drop.start >= range.end {
            break;
        }
        if drop.start > cursor {
            output.push_str(&text[cursor..drop.start]);
        }
        cursor = cursor.max(drop.end);
    }
    if cursor < range.end {
        output.push_str(&text[cursor..range.end]);
    }
}

fn line_start_break_drop(source: &str, open: usize) -> Option<std::ops::Range<usize>> {
    let bytes = source.as_bytes();
    if let Some(index) = open.checked_sub(1)
        && bytes.get(index) == Some(&b'\r')
    {
        return Some(index..open);
    }

    let line_start = source[..open].rfind('\n').map_or(0, |newline| newline + 1);
    if open != line_start || line_start == 0 {
        return None;
    }

    let bytes = source.as_bytes();
    let mut pos = line_start;
    let mut breaks = 0usize;
    let mut latest_start = line_start;
    let mut drop_start = line_start;
    while pos > 0 {
        crate::work::record_work(1);
        let start = if bytes[pos - 1] == b'\n' {
            if pos >= 2 && bytes[pos - 2] == b'\r' {
                pos - 2
            } else {
                pos - 1
            }
        } else if bytes[pos - 1] == b'\r' {
            pos - 1
        } else {
            break;
        };
        breaks += 1;
        drop_start = latest_start;
        latest_start = start;
        pos = start;
    }

    match breaks {
        0 => None,
        1 => Some(latest_start..line_start),
        _ => Some(drop_start..line_start),
    }
}

fn comment_elision_needs_raw_barrier(source: &str, open: usize, close: usize) -> bool {
    let before = source[..open].chars().next_back();
    let after = source[close..].chars().next();
    matches!(
        (before, after),
        (Some('@'), Some('@' | '<')) | (Some('>'), Some('@'))
    )
}

fn leading_comment_remains_an_owner_barrier(
    source: &str,
    open: usize,
    literal_regions: &LiteralRegionIndex,
) -> bool {
    let mut line_start = source[..open].rfind('\n').map_or(0, |newline| newline + 1);
    if open
        .checked_sub(1)
        .is_some_and(|index| source.as_bytes()[index] == b'\r')
    {
        line_start = open;
    }
    if !source[line_start..open]
        .bytes()
        .all(|byte| matches!(byte, b' ' | b'\t' | b'\0'))
    {
        return false;
    }
    let close_search = open + "[!--".len();
    let Some(close) = comment_close_end(source, close_search, literal_regions) else {
        return true;
    };
    let rest = &source[close..];
    !["====", "~~~~", "----"]
        .iter()
        .any(|marker| rest.starts_with(marker))
}

fn code_closer_comment_starts(source: &str) -> BTreeSet<usize> {
    let mut comments = BTreeSet::new();
    let mut cursor = 0usize;
    while let Some(relative_open) = source[cursor..].find("[!--") {
        crate::work::record_work(1);
        let open = cursor + relative_open;
        cursor = open + "[!--".len();
        let before = &source[..open];
        if !before.ends_with("]]") {
            continue;
        }
        let Some(marker) = before.rfind("[[") else {
            continue;
        };
        if !source[marker..].starts_with("[[/") {
            continue;
        }
        let head = &source[marker + "[[/".len()..open - "]]".len()];
        if !head.eq_ignore_ascii_case("code") {
            continue;
        }
        let close_search = open + "[!--".len();
        let Some(relative_close) = source[close_search..].find("--]") else {
            continue;
        };
        let rest = &source[close_search + relative_close + "--]".len()..];
        if rest.is_empty()
            || rest.starts_with([' ', '\t', '\r', '\n'])
            || rest.starts_with("[!--")
        {
            comments.insert(open);
        }
    }
    comments
}

fn iftags_spec_comment_starts(source: &str) -> BTreeSet<usize> {
    let mut comments = BTreeSet::new();
    let mut cursor = 0usize;
    while let Some(relative_open) = source[cursor..].find("[[") {
        crate::work::record_work(1);
        let open = cursor + relative_open;
        let mut at = open + 2;
        if source.as_bytes().get(at) == Some(&b'[') {
            cursor = at + 1;
            continue;
        }
        while matches!(source.as_bytes().get(at), Some(b' ' | b'\t')) {
            crate::work::record_work(1);
            at += 1;
        }
        let mut name = String::new();
        loop {
            if at >= source.len() {
                break;
            }
            if source[at..].starts_with("[!--") {
                let close_search = at + "[!--".len();
                let Some(relative_close) = source[close_search..].find("--]") else {
                    break;
                };
                at = close_search + relative_close + "--]".len();
                continue;
            }
            let ch = source[at..]
                .chars()
                .next()
                .expect("name scan remains on a character boundary");
            if !(ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_')) {
                break;
            }
            name.push(ch);
            at += ch.len_utf8();
        }
        if name.eq_ignore_ascii_case("iftags") {
            let region_end = source[at..]
                .find("]]")
                .map(|relative| at + relative)
                .unwrap_or(source.len());
            let mut pos = at;
            while pos < region_end {
                crate::work::record_work(1);
                let Some(relative) = source[pos..region_end].find("[!--") else {
                    break;
                };
                let comment = pos + relative;
                comments.insert(comment);
                pos = comment + "[!--".len();
            }
        }
        cursor = open + 2;
    }
    comments
}

fn regular_block_name_comment_starts(source: &str) -> BTreeSet<usize> {
    let mut comments = BTreeSet::new();
    let mut cursor = 0usize;
    while let Some(relative_open) = source[cursor..].find("[[") {
        crate::work::record_work(1);
        let open = cursor + relative_open;
        let mut at = open + 2;
        if source.as_bytes().get(at) == Some(&b'[') {
            cursor = at + 1;
            continue;
        }
        while matches!(source.as_bytes().get(at), Some(b' ' | b'\t')) {
            crate::work::record_work(1);
            at += 1;
        }
        if matches!(source.as_bytes().get(at), Some(b'#' | b'/' | b'*')) {
            cursor = at + 1;
            continue;
        }

        let mut authored_name_byte = false;
        loop {
            if at >= source.len()
                || source[at..].starts_with("]]")
                || matches!(
                    source.as_bytes().get(at),
                    Some(b' ' | b'\t' | b'\r' | b'\n')
                )
            {
                break;
            }
            if source[at..].starts_with("[!--") {
                let close_search = at + "[!--".len();
                let Some(relative_close) = source[close_search..].find("--]") else {
                    break;
                };
                if authored_name_byte {
                    comments.insert(at);
                }
                at = close_search + relative_close + "--]".len();
                continue;
            }
            authored_name_byte = true;
            at += source[at..]
                .chars()
                .next()
                .expect("name scan remains on a character boundary")
                .len_utf8();
        }
        cursor = open + 2;
    }
    comments
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Render;
    use crate::render::html::HtmlRender;
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn comments_elide_outside_canonical_literal_owners() {
        let mut source = concat!(
            "==[!--x--]==\n",
            "[[code]]\nA[!--kept--]B\n[[/code]]\n",
            "@@A[!--kept--]B@@\n",
            "ht[!--x--]tps://example.com",
        )
        .to_owned();

        substitute_wikidot(&mut source);

        assert_eq!(
            source,
            concat!(
                "====\n",
                "[[code]]\nA[!--kept--]B\n[[/code]]\n",
                "@@A[!--kept--]B@@\n",
                "https://example.com",
            ),
        );
    }

    #[test]
    fn double_bracket_comments_keep_their_outer_brackets() {
        let mut source = "[[!-- header --]]\nBody paragraph.\n".to_owned();

        substitute_wikidot(&mut source);

        assert_eq!(source, "[]\nBody paragraph.\n");

        let mut source = "Before [[!-- note --]] after.\n".to_owned();

        substitute_wikidot(&mut source);

        assert_eq!(source, "Before [] after.\n");
    }

    #[test]
    fn double_bracket_comment_only_line_keeps_its_brackets() {
        let mut source = "Line one\n[[!-- note --]]\nLine two\n".to_owned();

        substitute_wikidot(&mut source);

        assert_eq!(source, "Line one\n[]\nLine two\n");
    }

    #[test]
    fn comment_prefix_inside_a_block_head_is_not_a_double_bracket_comment() {
        let mut source = "[[[!--x--]div]]\nx\n[[/div]]\n".to_owned();

        substitute_wikidot(&mut source);

        assert_eq!(source, "[[div]]\nx\n[[/div]]\n");
    }

    #[test]
    fn comments_do_not_join_regular_opening_block_names() {
        let mut source = concat!(
            "[[mo[!--x--]dule CSS]]x[[/module]]\n",
            "[[inc[!--x--]lude secret]]\n",
            "[[#i[!--x--]f 1 | yes | no ]]",
        )
        .to_owned();

        substitute_wikidot(&mut source);

        assert!(source.contains("mo[!--x--]dule"), "{source}");
        assert!(source.contains("inc[!--x--]lude"), "{source}");
        assert!(source.contains("[[#if 1 | yes | no ]]"), "{source}");
    }

    fn balanced_hidden_iftags_comment(label: &str) -> String {
        format!("[!-- {label}\n[[iftags -component]]\nhidden css\n[[/iftags]]\n--]\n")
    }

    fn preprocess_and_render(source: &str) -> (String, String) {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut preprocessed = source.to_owned();
        crate::preprocess_for_layout(&mut preprocessed, Layout::Wikidot);
        let tokenization = crate::tokenize(&preprocessed);
        let (tree, errors) = crate::parse(&tokenization, &page_info, &settings).into();
        assert!(errors.is_empty(), "{errors:?}\n{preprocessed}");
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        (preprocessed, html)
    }

    #[test]
    fn repeated_balanced_hidden_iftags_comments_keep_the_body() {
        let source = format!(
            "{}BODY-SENTINEL\n{}TAIL-SENTINEL\n",
            balanced_hidden_iftags_comment("first"),
            balanced_hidden_iftags_comment("second"),
        );
        let (preprocessed, html) = preprocess_and_render(&source);
        let closers: Vec<usize> = preprocessed
            .match_indices("--]")
            .map(|(index, _)| index)
            .collect();
        let body = preprocessed.find("BODY-SENTINEL").expect(&preprocessed);
        let tail = preprocessed.find("TAIL-SENTINEL").expect(&preprocessed);
        assert_eq!(closers.len(), 2, "{preprocessed}");
        assert!(
            closers[0] < body && body < closers[1] && closers[1] < tail,
            "{preprocessed}",
        );
        let body_html = html.find("BODY-SENTINEL").expect(&html);
        let tail_html = html.find("TAIL-SENTINEL").expect(&html);
        assert!(body_html < tail_html, "{html}");
        assert!(!html.contains("hidden css"), "{html}");
    }

    #[test]
    fn single_balanced_hidden_iftags_comment_keeps_the_body() {
        let source = format!(
            "{}BODY-SENTINEL\nTAIL-SENTINEL\n",
            balanced_hidden_iftags_comment("only"),
        );
        let (preprocessed, html) = preprocess_and_render(&source);
        let closer = preprocessed.find("--]").expect(&preprocessed);
        let body = preprocessed.find("BODY-SENTINEL").expect(&preprocessed);
        let tail = preprocessed.find("TAIL-SENTINEL").expect(&preprocessed);
        assert!(closer < body && body < tail, "{preprocessed}");
        assert_eq!(preprocessed.matches("--]").count(), 1, "{preprocessed}");
        let body_html = html.find("BODY-SENTINEL").expect(&html);
        let tail_html = html.find("TAIL-SENTINEL").expect(&html);
        assert!(body_html < tail_html, "{html}");
        assert!(!html.contains("hidden css"), "{html}");
    }

    #[test]
    fn balanced_hidden_iftags_comment_keeps_its_closer_before_a_later_gate() {
        let source = format!(
            "{}BODY-SENTINEL\n[[iftags +zz-no-such-tag]]\nsecret\n[[/iftags]]\n",
            balanced_hidden_iftags_comment("note"),
        );
        let (preprocessed, html) = preprocess_and_render(&source);
        let closer = preprocessed.find("--]").expect(&preprocessed);
        let body = preprocessed.find("BODY-SENTINEL").expect(&preprocessed);
        assert!(closer < body, "{preprocessed}");
        assert!(html.contains("BODY-SENTINEL"), "{html}");
        assert!(!html.contains("secret"), "{html}");
        assert!(!html.contains("hidden css"), "{html}");
    }

    #[test]
    fn unmatched_hidden_iftags_opener_still_drops_the_comment_closer() {
        let mut source =
            "[!--\n[[iftags +beta]]\n--]\nkept-out\n[[/iftags]]\n".to_owned();

        substitute_wikidot(&mut source);

        assert!(!source.contains("--]"), "{source}");
        let opener = source.find("[!--").expect(&source);
        let body = source.find("kept-out").expect(&source);
        assert!(opener < body, "{source}");
        assert!(source.contains("[[/iftags]]"), "{source}");
    }

    #[test]
    fn iftags_balance_is_measured_at_the_comment_close() {
        assert!(!comment_leaves_iftags_opener_unmatched(
            "[!-- [[iftags -component]]\nhidden css\n[[/iftags]]\n--]",
        ));
        assert!(!comment_leaves_iftags_opener_unmatched(
            "[!-- [[IFTAGS -x]][[/IfTags]] --]",
        ));
        assert!(!comment_leaves_iftags_opener_unmatched(
            "[!-- [[iftags]][[iftags]][[/iftags]][[/iftags]] --]",
        ));
        assert!(comment_leaves_iftags_opener_unmatched(
            "[!-- [[iftags +beta]] --]",
        ));
        assert!(comment_leaves_iftags_opener_unmatched(
            "[!-- [[iftags]][[iftags]][[/iftags]] --]",
        ));
        assert!(comment_leaves_iftags_opener_unmatched(
            "[!-- [[iftags]][[/iftags]][[/iftags]][[iftags +x]] --]",
        ));
        assert!(!comment_leaves_iftags_opener_unmatched(
            "[!-- [[/iftags]] note --]",
        ));
    }

    #[test]
    fn table_comment_trailing_space_line_joins_the_previous_row() {
        let mut source =
            "||~ A ||~ B ||\n|| x || y ||\n[!-- hidden --] \n|| q || r ||\n".to_owned();

        substitute_wikidot(&mut source);

        assert_eq!(source, "||~ A ||~ B ||\n|| x || y || \n|| q || r ||\n",);
    }

    #[test]
    fn table_comment_trailing_tab_line_joins_the_previous_row() {
        let mut source =
            "||~ A ||~ B ||\n|| x || y ||\n[!-- hidden --]\t\n|| q || r ||\n".to_owned();

        substitute_wikidot(&mut source);

        assert_eq!(source, "||~ A ||~ B ||\n|| x || y ||\t\n|| q || r ||\n",);
    }

    #[test]
    fn table_comment_run_joins_through_repeated_comment_lines() {
        let mut source = concat!(
            "|| a ||\n",
            "[!-- first --]\n",
            "[!-- second --] \n",
            "[!-- third --]\n",
            "|| b ||\n",
        )
        .to_owned();

        substitute_wikidot(&mut source);

        assert_eq!(source, "|| a || \n|| b ||\n");
    }

    #[test]
    fn table_comment_trailing_space_without_a_following_row_stays_for_the_parser() {
        let mut source = "|| a ||\n[!-- c --] \nplain\n".to_owned();

        substitute_wikidot(&mut source);

        assert_eq!(source, "|| a ||\n[!-- c --] \nplain\n");
    }

    #[test]
    fn paragraph_comment_trailing_space_stays_for_the_parser() {
        let mut source = "x\n[!-- c --] \nz".to_owned();

        substitute_wikidot(&mut source);

        assert_eq!(source, "x\n[!-- c --] \nz");
    }

    #[test]
    fn non_column_zero_comment_skips_inner_column_zero_comment() {
        let mut inline_source = "Hello [!--\nHidden\n[!-- --]\nWorld\n".to_owned();
        substitute_wikidot(&mut inline_source);
        assert_eq!(inline_source, "Hello \nWorld\n");

        let repeated = concat!(
            "[[div class=\"outer\"]]\n",
            ">[!--\n",
            "[[div class=\"hidden\"]]\n",
            "[[/div]]\n",
            "[!-- --]\n",
            ">[!-!\n",
            "Body one\n",
            "[[/div]]\n",
            "[[div class=\"outer\"]]\n",
            ">[!--\n",
            "[[div class=\"hidden\"]]\n",
            "[[/div]]\n",
            "[!-- --]\n",
            ">[!-!\n",
            "Body two\n",
            "[[/div]]\n",
            "[[collapsible show=\"S\" hide=\"H\"]]\n",
            "Inside\n",
            "[[/collapsible]]\n",
            "[!-- trailing --]\n",
        );
        let (_, html) = preprocess_and_render(repeated);
        assert!(!html.contains("blockquote"), "{html}");
        assert!(!html.contains("hidden"), "{html}");
        assert!(html.contains("Body one"), "{html}");
        assert!(html.contains("Body two"), "{html}");
        assert!(html.contains("collapsible-block"), "{html}");
        assert!(html.contains("Inside"), "{html}");
    }
}
