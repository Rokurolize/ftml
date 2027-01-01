/*
 * conditionals/comments.rs
 *
 * ftml - Library to parse Wikidot text
 * Copyright (C) 2019-2026 Wikijump Team
 *
 * This program is free software: you can redistribute it and/or modify
 * it under the terms of the GNU Affero General Public License as published by
 * the Free Software Foundation, either version 3 of the License, or
 * (at your option) any later version.
 *
 * This program is distributed in the hope that it will be useful,
 * but WITHOUT ANY WARRANTY; without even the implied warranty of
 * MERCHANTABILITY or FITNESS FOR A PARTICULAR PURPOSE. See the
 * GNU Affero General Public License for more details.
 *
 * You should have received a copy of the GNU Affero General Public License
 * along with this program. If not, see <http://www.gnu.org/licenses/>.
 */

use super::{ComposedSource, ConditionalPolicy, SourceOrigin, SourceOwner};
use crate::preproc::LiteralRegionIndex;
use regex::Regex;
use std::{ops::Range, sync::LazyLock};

const BEGIN: &str = "[!-- Begin metacomponent context detection --]";
const END: &str = "[!-- End metacomponent context detection --]";

static REVEAL_OPEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\[\[iftags[ \t]+([^\]\r\n]+)\]\]-\]\[\[/iftags\]\]")
        .expect("documentation opener")
});
static REVEAL_CLOSE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\[\[iftags[ \t]+([^\]\r\n]+)\]\]\[!-\[\[/iftags\]\]- --\]")
        .expect("documentation closer")
});
static COMMENT_TOKEN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\[!--[ \t]*\{\$([A-Za-z0-9_-]+)\}\]?|\[!\{\$([A-Za-z0-9_-]+)\}[ \t]*--\]|\[!--[ \t]*--\]|\[!--|--\]")
        .expect("comment boundary")
});

pub(super) fn select_documentation(
    source: &ComposedSource,
    policy: ConditionalPolicy<'_>,
) -> ComposedSource {
    let syntax = source.syntax();
    if !syntax.contains(BEGIN) {
        return source.clone();
    }
    let opaque = LiteralRegionIndex::for_parser_functions(&syntax);
    let mut output = ComposedSource::default();
    let mut offset = 0;
    let mut cursor = 0;
    let mut pending = None;
    for line in syntax.split_inclusive('\n') {
        let start = offset;
        offset += line.len();
        let marker = line.trim();
        let marker_start = start + line.len() - line.trim_start().len();
        if opaque.contains(marker_start) {
            continue;
        }
        let Some(SourceOrigin::Authored(identity)) = source.origin_at(marker_start)
        else {
            continue;
        };
        if marker == BEGIN {
            pending = Some((start, identity));
        } else if marker == END
            && let Some((begin, owner)) = pending
            && owner == identity
        {
            pending = None;
            let region = &syntax[begin..offset];
            output.copy(source, cursor..begin);
            if owner.owner == SourceOwner::Root {
                match documentation_body(region) {
                    Some((spec, body)) => {
                        if !policy.preview_omit_branches
                            && ConditionalPolicy::tag_conditions_match(
                                &source.text()[begin + spec.start..begin + spec.end],
                                policy.tags,
                            )
                        {
                            output.copy(source, begin + body.start..begin + body.end);
                            output.pad("\n");
                        }
                    }
                    None => output.copy(source, begin..offset),
                }
            }
            cursor = offset;
        }
    }
    output.copy(source, cursor..source.text().len());
    output
}

fn documentation_body(region: &str) -> Option<(Range<usize>, Range<usize>)> {
    let mut starts = REVEAL_OPEN.captures_iter(region);
    let start = starts.next()?;
    let search = start.get_match().end();
    let body_start = search + region[search..].find('\n')? + 1;
    let mut ends = REVEAL_CLOSE.captures_iter(&region[body_start..]);
    let end = ends.next()?;
    if starts.next().is_some() || ends.next().is_some() || start[1] != end[1] {
        return None;
    }
    let end = body_start + end.get_match().start();
    let body_end = body_start + region[body_start..end].trim_end_matches('\n').len();
    Some((start.get(1)?.range(), body_start..body_end))
}

static INCLUDE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?im-u)^\[\[include[ \t]").expect("include in unresolved comment")
});

#[derive(Debug)]
enum Pending<'a> {
    Plain(usize),
    Variable {
        start: usize,
        name: &'a str,
        nested: bool,
    },
}

pub(super) fn prune(source: &ComposedSource, defer_unmatched: bool) -> ComposedSource {
    let syntax = source.syntax();
    if !syntax.contains("[!--") {
        return source.clone();
    }
    let opaque = LiteralRegionIndex::for_parser_functions(&syntax);
    let mut output = ComposedSource::default();
    let mut cursor = 0;
    let mut pending = None;
    let mut lines = syntax
        .match_indices('\n')
        .map(|(index, _)| index + 1)
        .peekable();
    let mut line_start = 0;
    let mut line_content = syntax.len() - syntax.trim_start_matches([' ', '\t']).len();
    for capture in COMMENT_TOKEN.captures_iter(&syntax) {
        let token = capture.get_match();
        while let Some(start) = lines.next_if(|&start| start <= token.start()) {
            line_start = start;
            let rest = &syntax[start..];
            line_content =
                start + rest.len() - rest.trim_start_matches([' ', '\t']).len();
        }
        if opaque.contains(token.start()) {
            continue;
        }
        let boundary =
            token.as_str().starts_with("[!--") && token.as_str().ends_with("--]");
        let standalone =
            (boundary || capture.get(1).is_some() || capture.get(2).is_some())
                && line_content == token.start()
                && line_tail(&syntax, token.end()).trim().is_empty();
        let mut removal = None;
        match &mut pending {
            Some(Pending::Plain(start)) if boundary || token.as_str() == "--]" => {
                removal = Some(*start..token.end());
            }
            Some(Pending::Variable {
                start,
                name,
                nested,
            }) => {
                if capture.get(2).is_some_and(|close| close.as_str() == *name)
                    || (!*nested && (boundary || token.as_str() == "--]"))
                {
                    let range = *start..token.end();
                    removal = Some(if standalone {
                        range.start..line_end(&syntax, range.end)
                    } else {
                        range
                    });
                } else if capture.get(1).is_some() && standalone {
                    *nested = true;
                }
            }
            None if boundary => {
                if !standalone || !defer_unmatched {
                    removal = Some(if standalone {
                        line_start..line_end(&syntax, token.end())
                    } else {
                        token.range()
                    });
                }
            }
            None if standalone && capture.get(1).is_some() => {
                let name = capture.get(1).expect("unresolved variable").as_str();
                pending = Some(Pending::Variable {
                    start: line_start,
                    name,
                    nested: false,
                });
            }
            None if token.as_str().starts_with("[!--") => {
                pending = Some(Pending::Plain(token.start()));
            }
            _ => {}
        }
        if let Some(range) = removal {
            if !(defer_unmatched && INCLUDE.is_match(&syntax[range.clone()])) {
                output.copy(source, cursor..range.start);
                cursor = range.end;
            }
            pending = None;
        }
    }
    output.copy(source, cursor..source.text().len());
    output
}

fn line_tail(source: &str, offset: usize) -> &str {
    let tail = &source[offset..];
    &tail[..tail.find('\n').unwrap_or(tail.len())]
}

fn line_end(source: &str, offset: usize) -> usize {
    (offset + line_tail(source, offset).len() + 1).min(source.len())
}
