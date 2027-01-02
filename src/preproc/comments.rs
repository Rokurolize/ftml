use super::parser_functions::LiteralRegionIndex;
use std::collections::BTreeSet;

struct CommentLiteralRegions {
    ranges: Vec<std::ops::Range<usize>>,
    invalidated_openers: Vec<usize>,
}

impl CommentLiteralRegions {
    fn new(text: &str) -> Self {
        let base = LiteralRegionIndex::for_comments(text);
        let mut ranges = Vec::with_capacity(base.ranges().len());
        let mut invalidated_openers = BTreeSet::new();
        refine_comment_literal_ranges(
            text,
            0,
            base.ranges(),
            &mut ranges,
            &mut invalidated_openers,
        );
        Self {
            ranges: super::merge_sorted_ranges(ranges),
            invalidated_openers: invalidated_openers.into_iter().collect(),
        }
    }

    fn contains(&self, offset: usize) -> bool {
        super::index_in_ranges(&self.ranges, offset)
    }
}

fn refine_comment_literal_ranges(
    text: &str,
    base_offset: usize,
    source_ranges: &[std::ops::Range<usize>],
    out: &mut Vec<std::ops::Range<usize>>,
    invalidated_openers: &mut BTreeSet<usize>,
) {
    for relative in source_ranges {
        let start = base_offset + relative.start;
        let end = base_offset + relative.end;
        if let Some((opener_end, has_head_comment)) =
            invalid_bracketed_literal_opener(text, start, end)
        {
            if has_head_comment {
                invalidated_openers.insert(start + "[[".len());
            }
            if opener_end < end {
                let inner = LiteralRegionIndex::for_comments(&text[opener_end..end]);
                refine_comment_literal_ranges(
                    text,
                    opener_end,
                    inner.ranges(),
                    out,
                    invalidated_openers,
                );
            }
        } else {
            out.push(start..end);
        }
    }
}

fn invalid_bracketed_literal_opener(
    text: &str,
    start: usize,
    end: usize,
) -> Option<(usize, bool)> {
    let slice = &text[start..end];
    let after_open = slice.strip_prefix("[[")?;
    let line_end = after_open.find('\n').unwrap_or(after_open.len());
    let line = &after_open[..line_end];
    let close_rel = line.find("]]")?;
    let head = &line[..close_rel];
    let name = head.trim_start().split_ascii_whitespace().next()?;
    if !["code", "html"]
        .iter()
        .any(|literal| name.eq_ignore_ascii_case(literal))
        || !head.contains(']')
    {
        return None;
    }
    let has_head_comment = head.contains("[!--") && head.contains("--]");
    Some((
        start + "[[".len() + close_rel + "]]".len(),
        has_head_comment,
    ))
}

const MARKER_OPENER: &str = "[!--ftml-";

/// The compatibility passes write markers in comment syntax, and a marker must
/// not close a comment that the author never closed.
pub(super) fn keep_markers_from_closing_comments(text: &mut String) {
    if !text.contains(MARKER_OPENER) {
        return;
    }
    let is_marker = |open: usize| text[open..].starts_with(MARKER_OPENER);
    let last_close = text
        .rmatch_indices("--]")
        .map(|(close, _)| close)
        .find(|&close| {
            !text[..close]
                .rfind("[!--")
                .is_some_and(|open| is_marker(open) && !text[open..close].contains("--]"))
        });
    let unclosed = |open: usize| {
        !is_marker(open) && last_close.is_none_or(|close| close < open + "[!--".len())
    };
    let openers: Vec<usize> = text
        .match_indices("[!--")
        .map(|(open, _)| open)
        .filter(|&open| unclosed(open))
        .collect();
    if openers.is_empty() {
        return;
    }
    let verbatim = super::block_heads::verbatim_ranges(text);
    let mut output = String::with_capacity(text.len());
    let mut copied = 0;
    for open in openers {
        if !super::index_in_ranges(&verbatim, open) {
            output.push_str(&text[copied..=open]);
            output.push(super::typography::WIKIDOT_STRIPPED_FFFD_SENTINEL);
            copied = open + 1;
        }
    }
    output.push_str(&text[copied..]);
    *text = output;
}

pub(super) fn substitute_wikidot(text: &mut String) {
    substitute_wikidot_impl(text, false);
}

pub(crate) fn substitute_wikidot_after_iftags(text: &mut String) {
    substitute_wikidot_impl(text, true);
}

pub(crate) fn has_comment_interrupted_iftags_opener(source: &str) -> bool {
    if !source.contains("[!--") {
        return false;
    }
    let mut cursor = 0usize;
    while let Some(rel) = source[cursor..].find('[') {
        crate::work::record_work(1);
        let open = cursor + rel;
        cursor = open + 1;
        if source[open..].starts_with("[!--") {
            continue;
        }
        if match_comment_interrupted_literal(source, open, b"[[iftags").is_some() {
            return true;
        }
    }
    false
}

fn substitute_wikidot_impl(text: &mut String, after_iftags: bool) {
    crate::work::observe_input(text.len());
    if !text.contains("[!--") {
        return;
    }

    elide_comment_only_lines(text, after_iftags);
    if !text.contains("[!--") {
        return;
    }

    let literal_regions = CommentLiteralRegions::new(text);
    let block_name_comments = regular_block_name_comment_starts(text);
    let spec_comments = iftags_spec_comment_starts(text);
    let iftags_delimiter_comments = if after_iftags {
        BTreeSet::new()
    } else {
        iftags_delimiter_comment_starts(text)
    };
    let code_closer_comments = code_closer_comment_starts(text);
    let module_head_comments = module_head_comment_starts(text);
    let code_ends: BTreeSet<usize> = crate::wikidot_code::active_ranges(text)
        .into_iter()
        .map(|range| range.end)
        .collect();
    let mut output = String::with_capacity(text.len());
    let mut copied_until = 0usize;
    let mut scan = 0usize;
    let mut removed = false;
    let mut seams: Vec<usize> = Vec::new();
    let mut break_drops: Vec<(std::ops::Range<usize>, &'static str)> = Vec::new();

    while let Some(relative_open) = text[scan..].find("[!--") {
        crate::work::record_work(1);
        let open = scan + relative_open;
        if literal_regions.contains(open)
            || block_name_comments.contains(&open)
            || spec_comments.contains(&open)
            || iftags_delimiter_comments.contains(&open)
            || code_closer_comments.contains(&open)
            || module_head_comments.contains(&open)
        {
            scan = open + "[!--".len();
            continue;
        }

        let close_search = open + "[!--".len();
        let Some(close) = comment_close_end(text, close_search, &literal_regions) else {
            break;
        };
        if comment_has_raw_escape(&text[open..close]) {
            scan = close;
            continue;
        }
        let (span_start, span_end) = (open, close);
        if !after_iftags && comment_contains_iftags_head(&text[open..close]) {
            scan = close;
            continue;
        }
        if leading_comment_remains_an_owner_barrier(
            text,
            open,
            &literal_regions,
            &code_ends,
        ) {
            if line_remainder_splices(text, close, &literal_regions, &block_name_comments)
                && let Some(drop) = line_start_break_drop(text, open)
            {
                let replacement = if code_ends.contains(&drop.start) {
                    " "
                } else {
                    ""
                };
                break_drops.push((drop, replacement));
            }
            scan = close;
            continue;
        }
        push_copied_range(
            &mut output,
            text,
            copied_until..span_start,
            &break_drops,
            &literal_regions.invalidated_openers,
        );
        seams.push(output.len());
        if comment_elision_needs_raw_barrier(&output, text, span_start, span_end) {
            output.push('\0');
        }
        copied_until = span_end;
        scan = span_end;
        removed = true;
    }

    if removed || !break_drops.is_empty() {
        push_copied_range(
            &mut output,
            text,
            copied_until..text.len(),
            &break_drops,
            &literal_regions.invalidated_openers,
        );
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
fn elide_comment_only_lines(text: &mut String, after_iftags: bool) {
    let literal_regions = CommentLiteralRegions::new(text);
    let block_name_comments = regular_block_name_comment_starts(text);
    let spec_comments = iftags_spec_comment_starts(text);
    let iftags_delimiter_comments = if after_iftags {
        BTreeSet::new()
    } else {
        iftags_delimiter_comment_starts(text)
    };
    let code_closer_comments = code_closer_comment_starts(text);
    let module_head_comments = module_head_comment_starts(text);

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
            || iftags_delimiter_comments.contains(&open)
            || code_closer_comments.contains(&open)
            || module_head_comments.contains(&open)
        {
            scan = open + "[!--".len();
            continue;
        }
        let line_start = text[..open].rfind('\n').map_or(0, |newline| newline + 1);
        if text[line_start..open]
            .bytes()
            .all(|byte| matches!(byte, b' ' | b'\t'))
            && let Some(resume) = list_comment_run(
                text,
                line_start,
                after_iftags,
                &literal_regions,
                &block_name_comments,
                &spec_comments,
                &iftags_delimiter_comments,
                &code_closer_comments,
                &module_head_comments,
            )
            && copied_until <= line_start
        {
            output.push_str(&text[copied_until..line_start]);
            copied_until = resume;
            scan = resume;
            removed = true;
            continue;
        }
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
        if (!after_iftags && comment_contains_iftags_head(&text[open..close]))
            || comment_has_raw_escape(&text[open..close])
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
    literal_regions: &CommentLiteralRegions,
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
            || comment_has_raw_escape(&text[cursor..close])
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

fn list_marker_at(text: &str, line_start: usize) -> Option<u8> {
    let line_end = text[line_start..]
        .find('\n')
        .map_or(text.len(), |offset| line_start + offset);
    let trimmed = text[line_start..line_end].trim_start_matches([' ', '\t']);
    if trimmed.starts_with("* ") {
        Some(b'*')
    } else if trimmed.starts_with("# ") {
        Some(b'#')
    } else {
        None
    }
}

#[allow(clippy::too_many_arguments)]
fn list_comment_run(
    text: &str,
    run_start: usize,
    after_iftags: bool,
    literal_regions: &CommentLiteralRegions,
    block_name_comments: &BTreeSet<usize>,
    spec_comments: &BTreeSet<usize>,
    iftags_delimiter_comments: &BTreeSet<usize>,
    code_closer_comments: &BTreeSet<usize>,
    module_head_comments: &BTreeSet<usize>,
) -> Option<usize> {
    let previous_start = previous_line_start(text, run_start)?;
    let list_marker = list_marker_at(text, previous_start)?;
    let bytes = text.as_bytes();
    let mut cursor = run_start;
    let mut saw_any_line = false;
    loop {
        let line_start = cursor;
        let mut saw_comment = false;
        while cursor < bytes.len() && matches!(bytes[cursor], b' ' | b'\t') {
            cursor += 1;
        }
        while text[cursor..].starts_with("[!--") {
            if literal_regions.contains(cursor)
                || block_name_comments.contains(&cursor)
                || spec_comments.contains(&cursor)
                || iftags_delimiter_comments.contains(&cursor)
                || code_closer_comments.contains(&cursor)
                || module_head_comments.contains(&cursor)
            {
                return None;
            }
            let close = comment_close_end(text, cursor + "[!--".len(), literal_regions)?;
            if (!after_iftags && comment_contains_iftags_head(&text[cursor..close]))
                || comment_has_raw_escape(&text[cursor..close])
            {
                return None;
            }
            saw_comment = true;
            cursor = close;
            while cursor < bytes.len() && matches!(bytes[cursor], b' ' | b'\t') {
                cursor += 1;
            }
        }
        if !saw_comment {
            if !saw_any_line {
                return None;
            }
            return (list_marker_at(text, line_start) == Some(list_marker))
                .then_some(line_start);
        }
        if bytes.get(cursor) == Some(&b'\r') {
            cursor += 1;
        }
        if bytes.get(cursor) != Some(&b'\n') {
            return None;
        }
        cursor += 1;
        saw_any_line = true;
    }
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
    literal_regions: &CommentLiteralRegions,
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

pub(crate) fn comment_has_raw_escape(comment: &str) -> bool {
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
    if crate::wikidot_raw_escape::raw_escapes(comment)
        .iter()
        .any(|escape| comment[escape.start..].starts_with("@<"))
    {
        return true;
    }
    let bytes = comment.as_bytes();
    let mut body_start = None;
    let mut last_quote = None;
    let mut preceding_quote = None;
    for (offset, character) in comment.char_indices() {
        if character == '`'
            && bytes.get(offset + 1) == Some(&b'`')
            && (offset == 0 || bytes[offset - 1] != b'`')
        {
            if body_start.is_some_and(|start| {
                start < offset && preceding_quote.is_none_or(|quote| quote < start)
            }) {
                return true;
            }
            body_start = Some(offset + 2);
        }
        preceding_quote = last_quote;
        if matches!(character, '\'' | '\u{2018}' | '\u{2019}') {
            last_quote = Some(offset);
        }
    }
    false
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

fn seam_run_starts_blockquote_line(text: &str, start: usize, end: usize) -> bool {
    let bytes = text.as_bytes();
    if start == 0 || bytes[start - 1] != b'>' {
        return false;
    }
    if end < bytes.len() && bytes[end] != b'\n' {
        return false;
    }
    let line_start = text[..start].rfind('\n').map_or(0, |newline| newline + 1);
    bytes[line_start..start]
        .iter()
        .all(|&byte| matches!(byte, b'>' | b' ' | b'\t'))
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
                && !seam_run_starts_blockquote_line(output, start, index)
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

fn line_remainder_splices(
    source: &str,
    mut pos: usize,
    literal_regions: &CommentLiteralRegions,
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
    literal_regions: &CommentLiteralRegions,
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
    break_drops: &[(std::ops::Range<usize>, &'static str)],
    barriers: &[usize],
) {
    let mut cursor = range.start;
    for (drop, replacement) in break_drops {
        crate::work::record_work(1);
        if drop.end <= cursor {
            continue;
        }
        if drop.start >= range.end {
            break;
        }
        if drop.start > cursor {
            push_slice_with_barriers(output, text, cursor..drop.start, barriers);
        }
        output.push_str(replacement);
        cursor = cursor.max(drop.end);
    }
    if cursor < range.end {
        push_slice_with_barriers(output, text, cursor..range.end, barriers);
    }
}

fn push_slice_with_barriers(
    output: &mut String,
    text: &str,
    range: std::ops::Range<usize>,
    barriers: &[usize],
) {
    let mut cursor = range.start;
    let start_idx = barriers.partition_point(|&barrier| barrier < range.start);
    for &barrier in &barriers[start_idx..] {
        if barrier >= range.end {
            break;
        }
        output.push_str(&text[cursor..barrier]);
        output.push('\0');
        cursor = barrier;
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
        0 => unreachable!(),
        1 => Some(latest_start..line_start),
        _ => Some(drop_start..line_start),
    }
}

fn comment_elision_needs_raw_barrier(
    output_prefix: &str,
    source: &str,
    open: usize,
    close: usize,
) -> bool {
    let before = source[..open].chars().next_back();
    let after = source[close..].chars().next();
    if matches!(
        (before, after),
        (Some('@'), Some('@' | '<')) | (Some('>'), Some('@'))
    ) {
        return true;
    }
    comment_elision_completes_pre_comment_block_closer(output_prefix, source, close)
}

fn comment_elision_completes_pre_comment_block_closer(
    output_prefix: &str,
    source: &str,
    close: usize,
) -> bool {
    const MAX_LEN: usize = "[[/code]]".len();
    const MAX_COMMENT_SKIPS: usize = 8;
    const MAX_FORWARD_SCAN: usize = 256;
    const MARKERS: [&[u8]; 2] = [b"[[/code]]", b"[[/html]]"];

    let mut prefix_rev = Vec::with_capacity(MAX_LEN);
    for &byte in output_prefix.as_bytes().iter().rev() {
        if matches!(byte, b'\n' | b'\r') {
            break;
        }
        prefix_rev.push(byte.to_ascii_lowercase());
        if prefix_rev.len() == MAX_LEN {
            break;
        }
    }
    if prefix_rev.is_empty() {
        return false;
    }
    prefix_rev.reverse();
    let seam = prefix_rev.len();
    let has_matching_prefix = MARKERS.iter().any(|marker| {
        (1..marker.len())
            .any(|len| len <= seam && prefix_rev[seam - len..] == marker[..len])
    });
    if !has_matching_prefix {
        return false;
    }

    let bytes = source.as_bytes();
    let mut combined = prefix_rev;
    let mut pos = close;
    let scan_limit = (close + MAX_FORWARD_SCAN).min(bytes.len());
    let mut skipped_comments = 0usize;
    let mut suffix_len = 0usize;
    while pos < scan_limit && suffix_len < MAX_LEN {
        let byte = bytes[pos];
        if matches!(byte, b'\n' | b'\r') {
            break;
        }
        if bytes[pos..].starts_with(b"[!--")
            && skipped_comments < MAX_COMMENT_SKIPS
            && let Some(rel_close) = bytes[pos + b"[!--".len()..scan_limit]
                .windows(b"--]".len())
                .position(|window| window == b"--]")
        {
            pos = pos + b"[!--".len() + rel_close + b"--]".len();
            skipped_comments += 1;
            continue;
        }
        combined.push(byte.to_ascii_lowercase());
        suffix_len += 1;
        pos += 1;
    }
    if suffix_len == 0 {
        return false;
    }

    for marker in MARKERS {
        let window_start = seam.saturating_sub(marker.len() - 1);
        for start in window_start..seam {
            if combined.get(start..start + marker.len()) == Some(marker) {
                return true;
            }
        }
    }
    false
}

fn leading_comment_remains_an_owner_barrier(
    source: &str,
    open: usize,
    literal_regions: &CommentLiteralRegions,
    code_ends: &BTreeSet<usize>,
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
        .all(|byte| matches!(byte, b' ' | b'\t' | b'\x0b' | b'\x0c' | b'\0'))
    {
        return false;
    }
    let prefix = &source[..open];
    if let Some(expr_start) = prefix
        .rfind("[[#expr ")
        .or_else(|| prefix.rfind("[[#ifexpr "))
        && !prefix[expr_start..].contains("]]")
    {
        return false;
    }
    let close_search = open + "[!--".len();
    let Some(close) = comment_close_end(source, close_search, literal_regions) else {
        return true;
    };
    let rest = &source[close..];
    if ["====", "~~~~", "----"]
        .iter()
        .any(|marker| rest.starts_with(marker))
    {
        return line_start_break_drop(source, open)
            .is_some_and(|drop| code_ends.contains(&drop.start));
    }
    true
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
                if source[pos..pos + relative].contains(']') {
                    break;
                }
                let comment = pos + relative;
                comments.insert(comment);
                pos = comment + "[!--".len();
            }
        }
        cursor = open + 2;
    }
    comments
}

/// Find `[!--...--]` comments whose removal would stitch together a Wikidot
/// `[[/iftags]]` closer or `[[iftags` / `[[iftags ...]]` opener. In PHP
/// `Text/Wiki.php`, `Iftags` runs before `Comment`, so a comment-interrupted
/// delimiter must stay interrupted until after `wikidot_iftags` resolves.
fn iftags_delimiter_comment_starts(source: &str) -> BTreeSet<usize> {
    let mut comments = BTreeSet::new();
    let bytes = source.as_bytes();
    let mut cursor = 0usize;

    while let Some(rel) = source[cursor..].find('[') {
        crate::work::record_work(1);
        let open = cursor + rel;
        cursor = open + 1;
        if source[open..].starts_with("[!--") {
            continue;
        }

        if let Some(found) =
            match_comment_interrupted_literal(source, open, b"[[/iftags]]")
        {
            comments.extend(found);
            continue;
        }

        if let Some(found) = match_comment_interrupted_literal(source, open, b"[[iftags")
        {
            comments.extend(found);
            continue;
        }

        if bytes
            .get(open..open + 8)
            .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"[[iftags"))
        {
            let after_name = open + 8;
            if bytes
                .get(after_name)
                .is_some_and(|b| matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c))
            {
                let mut at = after_name + 1;
                while at < bytes.len() && bytes[at] != b']' {
                    crate::work::record_work(1);
                    at += 1;
                }
                if bytes.get(at) == Some(&b']') {
                    let mut close_at = at + 1;
                    let mut found = Vec::new();
                    while source[close_at..].starts_with("[!--") {
                        crate::work::record_work(1);
                        let close_search = close_at + "[!--".len();
                        let Some(rel_close) = source[close_search..].find("--]") else {
                            found.clear();
                            break;
                        };
                        found.push(close_at);
                        close_at = close_search + rel_close + "--]".len();
                    }
                    if !found.is_empty() && bytes.get(close_at) == Some(&b']') {
                        comments.extend(found);
                    }
                }
            }
        }
    }

    comments
}

fn match_comment_interrupted_literal(
    source: &str,
    start: usize,
    target: &[u8],
) -> Option<Vec<usize>> {
    let bytes = source.as_bytes();
    if bytes.get(start).copied()?.to_ascii_lowercase() != target[0] {
        return None;
    }
    let mut at = start + 1;
    let mut found = Vec::new();
    for &expected in &target[1..] {
        while source[at..].starts_with("[!--") {
            crate::work::record_work(1);
            let close_search = at + "[!--".len();
            let rel_close = source[close_search..].find("--]")?;
            found.push(at);
            at = close_search + rel_close + "--]".len();
        }
        if bytes.get(at).copied()?.to_ascii_lowercase() != expected {
            return None;
        }
        at += 1;
    }
    (!found.is_empty()).then_some(found)
}

fn module_head_comment_starts(source: &str) -> BTreeSet<usize> {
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
        let Some(head_tail) = source.get(at..) else {
            unreachable!();
        };
        if head_tail
            .get(.."module".len())
            .is_some_and(|word| word.eq_ignore_ascii_case("module"))
            && matches!(
                head_tail.as_bytes().get("module".len()),
                Some(b' ' | b'\t' | b'\r' | b'\n' | b'[')
            )
        {
            let after_name = at + "module".len();
            let region_end = source[after_name..]
                .find("]]")
                .map(|relative| after_name + relative)
                .unwrap_or(source.len());
            let mut pos = after_name;
            while pos < region_end {
                crate::work::record_work(1);
                let Some(relative) = source[pos..region_end].find("[!--") else {
                    break;
                };
                let comment = pos + relative;
                comments.insert(comment);
                pos = comment + "[!--".len();
            }
            if region_end + 2 <= source.len() && source[region_end..].starts_with("]]") {
                let mut after_close = region_end + 2;
                while matches!(source.as_bytes().get(after_close), Some(b' ' | b'\t')) {
                    after_close += 1;
                }
                if source[after_close..].starts_with("[!--") {
                    comments.insert(after_close);
                }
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

#[cfg(all(test, feature = "html"))]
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
    fn comment_iftags_interaction_renders_wikidot_parity() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut false_src =
            "[!--\n[[iftags +beta]]\n--]\nkept-out\n[[/iftags]]\n".to_owned();
        crate::preprocess_for_layout(&mut false_src, Layout::Wikidot);
        let false_toks = crate::tokenize(&false_src);
        let (false_tree, _) = crate::parse(&false_toks, &page_info, &settings).into();
        let false_html = HtmlRender.render(&false_tree, &page_info, &settings).body;
        assert_eq!(false_html, "<p>[!&#8212;</p>");

        let (_, true_html) = preprocess_and_render(
            "[!--\n[[iftags -missing]]\n--]\nvisible\n[[/iftags]]\n",
        );
        assert_eq!(true_html, "<p>visible</p>");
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

    #[test]
    fn commented_code_head_elides_comments_and_recovers_literally() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

        let render_allow_errors = |input: &str| {
            let mut preprocessed = input.to_owned();
            crate::preprocess_for_layout(&mut preprocessed, Layout::Wikidot);
            let tokenization = crate::tokenize(&preprocessed);
            let (tree, errors) =
                crate::parse(&tokenization, &page_info, &settings).into();
            let html = HtmlRender.render(&tree, &page_info, &settings).body;
            (tree.code_blocks.len(), errors.len(), html)
        };

        let (code_count, error_count, html) =
            render_allow_errors("[[code type=\"A[!--x--]B\"]]X[[/code]]");
        assert_eq!(code_count, 0);
        assert!(error_count > 0);
        assert_eq!(html, "<p>[[code type=&quot;AB&quot;]]X[[/code]]</p>");

        let (code_count, error_count, html) = render_allow_errors(
            "[[code type=\"A[!--x--]B\" id=\"C[!--y--]D\"]]X[[/code]]",
        );
        assert_eq!(code_count, 0);
        assert!(error_count > 0);
        assert_eq!(
            html,
            "<p>[[code type=&quot;AB&quot; id=&quot;CD&quot;]]X[[/code]]</p>",
        );

        let (code_count, _, html) =
            render_allow_errors("[[code type=\"A[!--x--]B\"]]\nC[!--y--]D\n[[/code]]");
        assert_eq!(code_count, 0);
        assert!(html.contains("[[code type=&quot;AB&quot;]]"), "{html}");
        assert!(html.contains("CD"), "{html}");
        assert!(!html.contains("[!--"), "{html}");

        let (code_count, _, html) = render_allow_errors(
            "[[code type=\"A[!--x--]B\"]]\n@@C[!--kept--]D@@\n[[/code]]",
        );
        assert_eq!(code_count, 0);
        assert!(html.contains("C[!--kept--]D"), "{html}");

        let (code_count, error_count, html) =
            render_allow_errors("[[code type=\"rust\"]]\nA[!--kept--]B\n[[/code]]");
        assert_eq!(code_count, 1);
        assert_eq!(error_count, 0);
        assert!(html.contains("A[!--kept--]B"), "{html}");
    }

    #[test]
    fn control_whitespace_before_comment_preserves_paragraph_line_break() {
        for source in [
            "a\n\u{000b}[!--c--]\nb",
            "a\n\u{000c}[!--c--]\nb",
            "a\n\u{000b} [!--c--]\nb",
            "a\n \u{000b}[!--c--]\nb",
            "a\n\u{000b}[!--c--] \nb",
            "a\n\u{000b}[!--c1--][!--c2--]\nb",
            "a\n\u{000b}[!--c\nd--]\nb",
        ] {
            let (_, html) = preprocess_and_render(source);
            assert_eq!(html, "<p>a<br />\n<br />\nb</p>", "{source:?}");
        }

        let (_, html) = preprocess_and_render("a\n\u{000b}[!--c--]");
        assert_eq!(html, "<p>a<br /></p>");

        let (_, html) = preprocess_and_render("\u{000b}[!--c--]\nb");
        assert_eq!(html, "<p><br />\nb</p>");

        for control in ["a\n\u{000b}\nb", "a\n\u{000c}\nb"] {
            let (_, html) = preprocess_and_render(control);
            assert_eq!(html, "<p>a</p><p>b</p>", "{control:?}");
        }
    }

    #[test]
    fn post_code_comment_with_trailing_residue_preserves_code_block() {
        for (source, expected) in [
            (
                "[[code]]r[[/code]]\n[!--x--] z\nb",
                "<div class=\"code\">\n<pre><code>r</code></pre></div>\nz<br />\nb",
            ),
            (
                "[[code]]r[[/code]]\n[!--x--]--]\nb",
                "<div class=\"code\">\n<pre><code>r</code></pre></div>\n&#8212;]<br />\nb",
            ),
            (
                "[[code]]\nr\n[[/code]]\n[!--x--] z\nb",
                "<div class=\"code\">\n<pre><code>r</code></pre></div>\nz<br />\nb",
            ),
            (
                "[[code]]r[[/code]]\r\n[!--x--] z\nb",
                "<div class=\"code\">\n<pre><code>r</code></pre></div>\nz<br />\nb",
            ),
            (
                "[[code]]r[[/code]]\n[!--x--][!--y--] z\nb",
                "<div class=\"code\">\n<pre><code>r</code></pre></div>\nz<br />\nb",
            ),
            (
                "[[code]]r[[/code]]\n[!--x--]\n[!--y--] z\nb",
                "<div class=\"code\">\n<pre><code>r</code></pre></div>\nz<br />\nb",
            ),
            (
                "[[code]]r[[/code]]\n[!--x--]----\nb",
                "<div class=\"code\">\n<pre><code>r</code></pre></div>\n&#8212;&#8212;<br />\nb",
            ),
            (
                "[[code]]r[[/code]]\n[!--x--]====\nb",
                "<div class=\"code\">\n<pre><code>r</code></pre></div>\n====<br />\nb",
            ),
            (
                "[[code]]r[[/code]]\n[!--x--]~~~~\nb",
                "<div class=\"code\">\n<pre><code>r</code></pre></div>\n~~~~<br />\nb",
            ),
            (
                "[[code]]\n[[code]]i[[/code]]\n[[/code]]\n[!--x--] z\nb",
                "<div class=\"code\">\n<pre><code>[[code]]i[[/code]]</code></pre></div>\nz<br />\nb",
            ),
        ] {
            let (_, html) = preprocess_and_render(source);
            assert_eq!(html, expected, "{source:?}");
        }

        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut preprocessed = "[[code]]r[[/code]][!--x--] z\nb".to_owned();
        crate::preprocess_for_layout(&mut preprocessed, Layout::Wikidot);
        let tokenization = crate::tokenize(&preprocessed);
        let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(html, "<p>[[code]]r[[/code]] z<br />\nb</p>");
    }

    #[test]
    fn unowned_code_and_html_closer_comments_elide_without_pairing() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render_allow_errors = |input: &str| {
            let mut preprocessed = input.to_owned();
            crate::preprocess_for_layout(&mut preprocessed, Layout::Wikidot);
            let tokenization = crate::tokenize(&preprocessed);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            (
                tree.code_blocks.len(),
                HtmlRender.render(&tree, &page_info, &settings).body,
            )
        };

        for (source, expected) in [
            ("[[code]]x[[/co[!--c--]de]]", "<p>[[code]]x[[/code]]</p>"),
            (
                "[[code]]\nx\n[[/co[!--c--]de]]",
                "<p>[[code]]<br />\nx<br />\n[[/code]]</p>",
            ),
            ("[[code]]x[[/code[!--c--]]]", "<p>[[code]]x[[/code]]</p>"),
            ("[[code]]x[[/[!--c--]code]]", "<p>[[code]]x[[/code]]</p>"),
            ("[[code]]x[[[!--c--]/code]]", "<p>[[code]]x[[/code]]</p>"),
            ("[[code]]x[[/code][!--c--]]", "<p>[[code]]x[[/code]]</p>"),
            ("[[code]]x[[!--c--][/code]]", "<p>[[code]]x[[/code]]</p>"),
            (
                "[[code]]x[[/co[!--a--]d[!--b--]e]]",
                "<p>[[code]]x[[/code]]</p>",
            ),
            ("[[code]]x[[/code [!--c--]]]", "<p>[[code]]x[[/code ]]</p>"),
            ("[[code]]x[!--c--]y", "<p>[[code]]xy</p>"),
            (
                "[[code]]日本語[[/co[!--c--]de]]",
                "<p>[[code]]日本語[[/code]]</p>",
            ),
            (
                "[[html]]\nx\n[[/ht[!--c--]ml]]",
                "<p>[[html]]<br />\nx<br />\n[[/html]]</p>",
            ),
        ] {
            let (code_count, html) = render_allow_errors(source);
            assert_eq!(code_count, 0, "{source:?}");
            assert_eq!(html, expected, "{source:?}");
        }

        // A genuine closed code block still keeps comments inside its body verbatim.
        let (code_count, html) =
            render_allow_errors("[[code]]x[[/co[!--c--]de]]\n[[/code]]");
        assert_eq!(code_count, 1);
        assert_eq!(
            html,
            "<div class=\"code\">\n<pre><code>x[[/co[!--c--]de]]</code></pre></div>",
        );
    }

    #[test]
    fn comment_or_continuation_interrupted_iftags_delimiters_stay_literal() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let render = |source: &str| {
            let mut text = source.to_owned();
            crate::preprocess_for_layout(&mut text, Layout::Wikidot);
            let tokenization = crate::tokenize(&text);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        for (source, expected) in [
            (
                "[[iftags -zz]]x[[/if[!--c--]tags]]",
                "<p>[[iftags -zz]]x[[/iftags]]</p>",
            ),
            (
                "[[iftags -zz]]x[[/[!--c--]iftags]]",
                "<p>[[iftags -zz]]x[[/iftags]]</p>",
            ),
            (
                "[[iftags -zz]]x[[/iftags[!--c--]]]",
                "<p>[[iftags -zz]]x[[/iftags]]</p>",
            ),
            (
                "[[iftags -zz]]x[[/iftags][!--c--]]",
                "<p>[[iftags -zz]]x[[/iftags]]</p>",
            ),
            (
                "[[iftags -zz]]x[[!--c--][/iftags]]",
                "<p>[[iftags -zz]]x[[/iftags]]</p>",
            ),
            (
                "[[iftags -zz]]x[[[!--c--]/iftags]]",
                "<p>[[iftags -zz]]x[[/iftags]]</p>",
            ),
            (
                "[[iftags -zz]]x[[/i[!--a--]f[!--b--]tags]]",
                "<p>[[iftags -zz]]x[[/iftags]]</p>",
            ),
            (
                "[[iftags -zz]]x[[/if[!--c\n--]tags]]",
                "<p>[[iftags -zz]]x[[/iftags]]</p>",
            ),
            (
                "[[IFTAGS -zz]]x[[/IF[!--c--]TAGS]]",
                "<p>[[IFTAGS -zz]]x[[/IFTAGS]]</p>",
            ),
            (
                "[[iftags +zz]]x[[/if[!--c--]tags]]",
                "<p>[[iftags +zz]]x[[/iftags]]</p>",
            ),
            (
                "[[iftags -zz]]x[[/iftags\\\n]]",
                "<p>[[iftags -zz]]x[[/iftags]]</p>",
            ),
            (
                "[[iftags -zz]]x[[/if\\\ntags]]",
                "<p>[[iftags -zz]]x[[/iftags]]</p>",
            ),
            (
                "[[iftags -zz]]x[[/iftags]]\n\n[[iftags -zz]]y[[/if[!--c--]tags]]",
                "<p>x</p><p>[[iftags -zz]]y[[/iftags]]</p>",
            ),
            (
                "[[iftags -zz]]a[[/if[!--c--]tags]] [[iftags -zz]]b[[/iftags]]",
                "<p>a[<a href=\"/iftags]]\">[[iftags -zz</a>]b</p>",
            ),
            (
                "[[iftags -zz]]a[[iftags -zz]]b[[/if[!--c--]tags]]c[[/iftags]]",
                "<p>a[[iftags -zz]]b[[/iftags]]c</p>",
            ),
            (
                "[[!--c--][iftags -zz]]x[[/iftags]]",
                "<p>[[iftags -zz]]x[[/iftags]]</p>",
            ),
            (
                "[[[!--c--]iftags -zz]]x[[/iftags]]",
                "<p>[[iftags -zz]]x[[/iftags]]</p>",
            ),
            (
                "[[iftags -zz][!--c--]]x[[/iftags]]",
                "<p>[[iftags -zz]]x[[/iftags]]</p>",
            ),
            // Controls: comments adjacent to or inside body still allow resolution.
            ("[[iftags -zz]]x[!--c--][[/iftags]]", "<p>x</p>"),
            ("[[iftags -zz]]x[[/iftags]][!--c--]", "<p>x</p>"),
            ("[[iftags -zz]]x[!--c--]y[[/iftags]]", "<p>xy</p>"),
            ("[[iftags -zz[!--c--]]]x[[/iftags]]", "<p>]x</p>"),
        ] {
            assert_eq!(render(source), expected, "{source:?}");
        }
    }

    #[test]
    fn wikidot_blockquote_comment_with_trailing_space_preserves_break() {
        let render = |input: &str| {
            let page_info = crate::data::PageInfo::dummy();
            let settings = crate::settings::WikitextSettings::from_mode(
                crate::settings::WikitextMode::Page,
                crate::layout::Layout::Wikidot,
            );
            let mut source = input.to_owned();
            crate::preprocess_for_layout(&mut source, crate::layout::Layout::Wikidot);
            let tokenization = crate::tokenize(&source);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            crate::render::Render::render(
                &crate::render::html::HtmlRender,
                &tree,
                &page_info,
                &settings,
            )
            .body
        };

        assert_eq!(
            render("> [!----] \n> **"),
            "<blockquote><p><br />\n**</p></blockquote>"
        );
        assert_eq!(
            render("> [!----]\n> **"),
            "<blockquote><p>**</p></blockquote>"
        );
    }

    #[test]
    fn wikidot_indented_list_comment_lines_keep_single_list_refcorr357() {
        let (_, html_cg11) = preprocess_and_render("* a\n   [!--gap--]  \n* b");
        assert_eq!(html_cg11, "<ul>\n<li>a</li>\n<li>b</li>\n</ul>");

        let (_, html_cg12) = preprocess_and_render("* a\n  [!--other--] [!--gap--]\n* b");
        assert_eq!(html_cg12, "<ul>\n<li>a</li>\n<li>b</li>\n</ul>");

        let (_, html_num) = preprocess_and_render("# a\n   [!--gap--]  \n# b");
        assert_eq!(html_num, "<ol>\n<li>a</li>\n<li>b</li>\n</ol>");

        let (_, html_para) = preprocess_and_render("alpha\n   [!--gap--]  \nbeta");
        assert_eq!(html_para, "<p>alpha<br />\n<br />\nbeta</p>");
    }
}

#[cfg(test)]
mod targeted_comment_edge_tests {
    use super::*;

    #[test]
    fn markers_do_not_close_an_unclosed_comment() {
        const BARE: char = crate::preproc::typography::WIKIDOT_STRIPPED_FFFD_SENTINEL;
        for (source, expected) in [
            ("[!-- a", "[!-- a".to_owned()),
            (
                "[!-- a [!--ftml-b--]",
                format!("[{BARE}!-- a [!--ftml-b--]"),
            ),
            (
                "[!-- a --] [!--ftml-b--]",
                "[!-- a --] [!--ftml-b--]".to_owned(),
            ),
            (
                "[!--ftml-b--] [!-- a --]",
                "[!--ftml-b--] [!-- a --]".to_owned(),
            ),
            (
                "[!-- a [!--ftml-b--] --]",
                "[!-- a [!--ftml-b--] --]".to_owned(),
            ),
            (
                "[!-- a --] [!--] [!--ftml-b--]",
                format!("[!-- a --] [{BARE}!--] [!--ftml-b--]"),
            ),
            (
                "[[code]]\n[!--\n[[/code]]\n[!-- [!--ftml-b--]",
                format!("[[code]]\n[!--\n[[/code]]\n[{BARE}!-- [!--ftml-b--]"),
            ),
        ] {
            let mut text = source.to_owned();
            keep_markers_from_closing_comments(&mut text);
            assert_eq!(text, expected);
        }
    }

    #[test]
    fn refine_comment_literal_ranges_handles_invalid_bracketed_openers() {
        let text = "[[code [!--x--] ]]tail";
        let mut out = Vec::new();
        let mut invalidated = BTreeSet::new();
        refine_comment_literal_ranges(
            text,
            0,
            std::slice::from_ref(&(0..text.len())),
            &mut out,
            &mut invalidated,
        );
        assert!(out.is_empty());
        assert!(invalidated.contains(&2));

        let tight = "[[code ] ]]";
        let mut out = Vec::new();
        let mut invalidated = BTreeSet::new();
        refine_comment_literal_ranges(
            tight,
            0,
            std::slice::from_ref(&(0..tight.len())),
            &mut out,
            &mut invalidated,
        );
        assert!(out.is_empty());
    }

    #[test]
    fn comment_only_line_elision_handles_crlf() {
        let mut text = "a\n[!--x--]\r\nb".to_owned();
        substitute_wikidot(&mut text);
        assert_eq!(text, "a\nb");
    }

    #[test]
    fn table_comment_run_covers_crlf_and_invalid_remainders() {
        let crlf = "|| a ||\n[!--c--] \r\n|| b ||\n";
        let literal = CommentLiteralRegions::new(crlf);
        let open = crlf.find("[!--").unwrap();
        let run = table_comment_run(
            crlf,
            open,
            &literal,
            &BTreeSet::new(),
            &BTreeSet::new(),
            &BTreeSet::new(),
        );
        assert!(run.is_some());

        for source in ["|| a ||\n[!--c--]x\n|| b ||\n", "|| a ||\n[!--c--]"] {
            let literal = CommentLiteralRegions::new(source);
            let open = source.find("[!--").unwrap();
            let run = table_comment_run(
                source,
                open,
                &literal,
                &BTreeSet::new(),
                &BTreeSet::new(),
                &BTreeSet::new(),
            );
            assert!(run.is_none(), "{source:?}");
        }
    }

    #[test]
    fn list_comment_run_and_line_break_helpers_cover_rejections() {
        let source = "* a\n[!--x--]\n* b";
        let open = source.find("[!--").unwrap();
        let literal = CommentLiteralRegions::new(source);
        let result = list_comment_run(
            source,
            open,
            false,
            &literal,
            &BTreeSet::new(),
            &BTreeSet::from([open]),
            &BTreeSet::new(),
            &BTreeSet::new(),
            &BTreeSet::new(),
        );
        assert_eq!(result, None);

        let source = "* a\nplain\n* b";
        let literal = CommentLiteralRegions::new(source);
        let result = list_comment_run(
            source,
            4,
            false,
            &literal,
            &BTreeSet::new(),
            &BTreeSet::new(),
            &BTreeSet::new(),
            &BTreeSet::new(),
            &BTreeSet::new(),
        );
        assert_eq!(result, None);

        let source = "* a\n[!--x--]\r\n* b";
        let open = source.find("[!--").unwrap();
        let literal = CommentLiteralRegions::new(source);
        let result = list_comment_run(
            source,
            open,
            false,
            &literal,
            &BTreeSet::new(),
            &BTreeSet::new(),
            &BTreeSet::new(),
            &BTreeSet::new(),
            &BTreeSet::new(),
        );
        assert_eq!(result, Some(source.find("* b").unwrap()));

        assert_eq!(line_break_start("a\r\nb", 3), Some(1));
        assert_eq!(line_break_start("abc", 0), None);
    }

    #[test]
    fn chained_comment_helpers_cover_guard_branches() {
        let source = "[!--a--]\r\n[!--b--]\nx";
        let literal = CommentLiteralRegions::new(source);
        assert!(!line_remainder_splices(
            source,
            8,
            &literal,
            &BTreeSet::new(),
        ));

        let empty = CommentLiteralRegions::new("");
        assert_eq!(
            chained_comment_close("[!--[[iftags x]]--]", 0, &empty, &BTreeSet::new(),),
            None,
        );
    }

    #[test]
    fn copied_range_and_barrier_slicing_cover_breaks_and_barriers() {
        let mut output = String::new();
        push_copied_range(
            &mut output,
            "abcdef",
            0..5,
            &[(2..4, "X"), (8..9, "Y")],
            &[],
        );
        assert_eq!(output, "abXe");

        let mut output = String::new();
        push_slice_with_barriers(&mut output, "abcdef", 0..3, &[1, 5]);
        assert_eq!(output, "a\0bc");

        let mut empty_output = String::new();
        push_slice_with_barriers(&mut empty_output, "abcdef", 2..2, &[]);
        assert!(empty_output.is_empty());
    }

    #[test]
    fn line_start_break_drop_covers_cr_and_multiple_breaks() {
        assert_eq!(line_start_break_drop("a\r[!--", 2), Some(1..2));

        let source = "a\r\r\n[!--";
        let open = source.find("[!--").unwrap();
        assert_eq!(line_start_break_drop(source, open), Some(2..4));
    }

    #[test]
    fn owner_barrier_and_interrupted_literal_cover_edge_returns() {
        let source = "x\r[!--c--]";
        let literal = CommentLiteralRegions::new(source);
        assert!(leading_comment_remains_an_owner_barrier(
            source,
            2,
            &literal,
            &BTreeSet::new(),
        ));

        let source = "[[#expr 1\n[!--c--]";
        let literal = CommentLiteralRegions::new(source);
        let open = source.find("[!--").unwrap();
        assert!(!leading_comment_remains_an_owner_barrier(
            source,
            open,
            &literal,
            &BTreeSet::new(),
        ));

        let source = "[!--unclosed";
        let literal = CommentLiteralRegions::new(source);
        assert!(leading_comment_remains_an_owner_barrier(
            source,
            0,
            &literal,
            &BTreeSet::new(),
        ));

        assert_eq!(match_comment_interrupted_literal("x", 0, b"[[iftags"), None,);
    }

    #[test]
    fn module_head_comment_starts_cover_comment_and_plain_after_close() {
        let source = "[[module CSS]] [!--x--]\nbody";
        let comments = module_head_comment_starts(source);
        assert!(comments.contains(&source.find("[!--").unwrap()));

        let source = "[[module CSS]] plain\n";
        assert!(module_head_comment_starts(source).is_empty());

        let unclosed = "[[module CSS";
        assert!(module_head_comment_starts(unclosed).is_empty());
    }

    #[test]
    fn push_copied_range_drop_at_cursor_skips_prefix_slice() {
        let mut output = String::new();
        push_copied_range(&mut output, "abcde", 0..5, &[(0..2, "X")], &[]);
        assert_eq!(output, "Xcde");
    }
}
