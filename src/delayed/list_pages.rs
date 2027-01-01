use crate::preproc::LiteralRegionIndex;
use crate::settings::WikitextSettings;
use regex::Regex;
use std::ops::Range;
use std::sync::LazyLock;

/// A source-spanned ListPages template. Section ranges exclude their markers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListPagesTemplate<'a> {
    pub source: &'a str,
    pub head: Option<Range<usize>>,
    pub body: Option<Range<usize>>,
    pub foot: Option<Range<usize>>,
    /// Stray closing head markers emitted with the once-only head.
    pub head_tail: Option<Range<usize>>,
    pub literal_ranges: Vec<Range<usize>>,
    pub repeated_body: Option<Range<usize>>,
    default_row: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ListPagesRepeatedBody {
    pub source_range: Range<usize>,
    pub repetitions: usize,
}

impl ListPagesTemplate<'_> {
    /// Whether to substitute the default ListPages row template.
    pub fn uses_default_row(&self) -> bool {
        self.default_row
    }

    pub fn body_for_rows(&self, row_count: usize) -> Option<ListPagesRepeatedBody> {
        self.repeated_body
            .as_ref()
            .map(|range| ListPagesRepeatedBody {
                source_range: range.clone(),
                repetitions: row_count,
            })
    }
}

static SECTION_MARKERS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i:\[\[/?(?:head|body|foot)\]\])").unwrap());

#[derive(Debug)]
struct Section {
    opening: Range<usize>,
    closing: Range<usize>,
}

impl Section {
    fn content(&self) -> Range<usize> {
        self.opening.end..self.closing.start
    }
}

pub fn parse_list_pages_template<'a>(
    source: &'a str,
    settings: &WikitextSettings,
) -> ListPagesTemplate<'a> {
    let owners = LiteralRegionIndex::for_post_comment_parser_functions(source);
    let mut literal_ranges = owners.ranges().to_vec();
    literal_ranges.extend(crate::preproc::wikidot_earlier_literal_ranges(
        source,
        settings.enable_html_blocks,
    ));
    for (line_start, line) in source.split_inclusive('\n').scan(0, |offset, line| {
        let start = *offset;
        *offset += line.len();
        Some((start, line))
    }) {
        let mut opens = line.match_indices("{{").peekable();
        for (end, _) in line.match_indices("}}") {
            if owners.contains(line_start + end) {
                continue;
            }
            while opens.peek().is_some_and(|(start, _)| *start < end) {
                let (start, _) = opens.next().unwrap();
                if !owners.contains(line_start + start) {
                    literal_ranges.push(line_start + start..line_start + end + 2);
                    while opens.peek().is_some_and(|(start, _)| *start < end + 2) {
                        opens.next();
                    }
                    break;
                }
            }
        }
    }
    let literal_ranges = crate::preproc::merge_sorted_ranges(literal_ranges);
    let mut active_literals = literal_ranges.iter().peekable();
    let mut opens: [Vec<Range<usize>>; 3] = Default::default();
    let mut sections: [Vec<Section>; 3] = Default::default();
    let mut hidden_body_open = None;
    let mut hidden_body_pair = false;
    for marker in SECTION_MARKERS.find_iter(source) {
        while active_literals
            .peek()
            .is_some_and(|range| range.end <= marker.start())
        {
            active_literals.next();
        }
        if let Some(range) = active_literals
            .peek()
            .filter(|range| range.start < marker.end())
        {
            if source
                .as_bytes()
                .get(range.start..range.start + 6)
                .is_some_and(|prefix| prefix.eq_ignore_ascii_case(b"[[code"))
            {
                if marker.as_str().eq_ignore_ascii_case("[[body]]") {
                    hidden_body_open = Some(range.start);
                } else if marker.as_str().eq_ignore_ascii_case("[[/body]]")
                    && hidden_body_open == Some(range.start)
                {
                    hidden_body_pair = true;
                }
            }
            continue;
        }
        let contents = marker
            .as_str()
            .strip_prefix("[[")
            .and_then(|marker| marker.strip_suffix("]]"))
            .unwrap();
        let name = contents.trim_start_matches('/');
        let index = if name.eq_ignore_ascii_case("head") {
            0
        } else if name.eq_ignore_ascii_case("body") {
            1
        } else {
            2
        };
        if contents.starts_with('/') {
            if let Some(opening) = opens[index].pop() {
                sections[index].push(Section {
                    opening,
                    closing: marker.range(),
                });
            }
        } else if index != 1 || (opens[1].is_empty() && sections[1].is_empty()) {
            opens[index].push(marker.range());
        }
    }

    let [heads, bodies, feet] = sections;
    let mut template = ListPagesTemplate {
        source,
        head: None,
        body: None,
        foot: None,
        head_tail: None,
        literal_ranges,
        repeated_body: None,
        default_row: source.trim().is_empty() || hidden_body_pair,
    };
    if let Some(body) = bodies.first() {
        let head_gap = &source[..body.opening.start];
        let mut gap_start = head_gap.trim_end().len();
        let head = heads.iter().rev().find(|head| {
            while gap_start > head.closing.end
                && source.as_bytes()[..gap_start]
                    .last_chunk::<9>()
                    .is_some_and(|tail| tail.eq_ignore_ascii_case(b"[[/head]]"))
            {
                gap_start = source[..gap_start - 9].trim_end().len();
            }
            head.closing.end == gap_start
        });
        if let Some(head) = head {
            template.head = Some(head.content());
            let tail = source[head.closing.end..body.opening.start].trim_end();
            if !tail.is_empty() {
                template.head_tail =
                    Some(head.closing.end..head.closing.end + tail.len());
            }
        }
        let foot_start = source.len() - source[body.closing.end..].trim_start().len();
        template.foot = feet
            .iter()
            .find(|foot| foot.opening.start == foot_start)
            .map(Section::content);
        template.default_row = source[body.content()].trim().is_empty();
        template.body = Some(body.content());
        template.repeated_body = template.body.clone();
    }
    template
}
