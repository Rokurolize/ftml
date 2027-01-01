use super::{
    Cow, DelayedConditional, DelayedError, DelayedInput, DelayedNode,
    DelayedParserFunction, FunctionBody, InputSegment, PageInfo, ROW_VARIABLE,
    RowTemplate, TextOrigin, WikitextSettings, charge_generated, check_budget,
};
use crate::conditionals::gates::collect_closed_module_ranges;
use crate::preproc::parser_functions::{
    LiteralRegionIndex, ParserFunctionKind, branch_end_before, branch_start_after,
    classify_candidate,
};

#[derive(Default)]
struct BracketFrame {
    function: Option<usize>,
    gate_depth: usize,
    generated_before: usize,
    separator_floor: usize,
    separators: [Option<usize>; 3],
}

impl BracketFrame {
    fn finish(
        self,
        syntax: &str,
        kind: ParserFunctionKind,
        body_start: usize,
        close: usize,
        generated_before_close: usize,
    ) -> FunctionBody {
        let [first, second, third] = self.separators;
        let branch = |separator, next: Option<usize>| {
            let start = branch_start_after(syntax.as_bytes(), separator);
            let end = next.map_or_else(
                || {
                    syntax[start.min(close)..close]
                        .trim_end_matches([' ', '\t'])
                        .len()
                        + start.min(close)
                },
                |next| branch_end_before(syntax.as_bytes(), next),
            );
            start.min(end)..end
        };
        let conditional =
            matches!(kind, ParserFunctionKind::If | ParserFunctionKind::IfExpr);
        FunctionBody {
            condition: body_start..if conditional {
                first.unwrap_or(close)
            } else {
                close
            },
            yes: first
                .filter(|_| conditional)
                .map(|first| branch(first, second)),
            no: second
                .filter(|_| conditional)
                .map(|second| branch(second, third)),
            end: close + 2,
            contains_generated: self.generated_before != generated_before_close,
        }
    }
}

impl<'t> RowTemplate<'t> {
    pub(in crate::delayed) fn may_have_controls(input: &DelayedInput<'_>) -> bool {
        let source = input.tokenization().full_text().inner();
        let bytes = source.as_bytes();
        memchr::memmem::find_iter(bytes, b"[[")
            .map(|start| &bytes[start + 2..])
            .any(|tail| {
                tail.starts_with(b"#")
                    || tail
                        .get(..6)
                        .is_some_and(|name| name.eq_ignore_ascii_case(b"iftags"))
                    || tail
                        .get(..7)
                        .is_some_and(|name| name.eq_ignore_ascii_case(b"/iftags"))
            })
            || input.segments().iter().any(|segment| {
                matches!(
                    segment,
                    InputSegment::Text { source_range, origin: TextOrigin::Authored }
                        if source[source_range.clone()].contains("%%")
                )
            })
    }

    pub(in crate::delayed) fn compile(
        input: &'t DelayedInput<'t>,
        page_info: &'t PageInfo<'t>,
        settings: &'t WikitextSettings,
    ) -> Result<Option<Self>, DelayedError> {
        let source = input.tokenization().full_text().inner();
        charge_generated(source.len())?;
        let mut syntax = String::with_capacity(source.len());
        for segment in input.segments() {
            let range = segment.source_range();
            match segment {
                InputSegment::Text {
                    origin: TextOrigin::Authored,
                    ..
                } => {
                    syntax.push_str(&source[range.clone()]);
                }
                _ => syntax.extend(std::iter::repeat_n('\x01', range.len())),
            }
        }
        let literal = LiteralRegionIndex::for_parser_functions(&syntax);
        let mut opaque = literal.ranges().to_vec();
        collect_closed_module_ranges(&syntax, &literal, &mut opaque, false);
        let opaque = crate::preproc::merge_sorted_ranges(opaque);
        let mut regions = opaque.iter().peekable();
        let mut generated = input
            .segments()
            .iter()
            .filter_map(|segment| match segment {
                InputSegment::Generated(slot) => Some(slot.source_range.start),
                InputSegment::Text { .. } => None,
            })
            .peekable();
        let mut generated_before = 0;
        let bytes = syntax.as_bytes();
        let mut nodes = Vec::new();
        let mut gates = Vec::<usize>::new();
        let mut brackets = Vec::<BracketFrame>::new();
        let mut cursor = 0;
        while cursor < bytes.len() {
            while generated.next_if(|&start| start < cursor).is_some() {
                generated_before += 1;
            }
            while regions.next_if(|region| region.end <= cursor).is_some() {}
            if let Some(region) = regions.peek().filter(|region| region.start <= cursor) {
                cursor = region.end;
                continue;
            }

            if bytes[cursor..].starts_with(b"[[") {
                let closer = bytes
                    .get(cursor..cursor + 11)
                    .is_some_and(|head| head.eq_ignore_ascii_case(b"[[/iftags]]"));
                let gate_end = if closer {
                    Some(cursor + 11)
                } else if bytes
                    .get(cursor..cursor + 8)
                    .is_some_and(|head| head.eq_ignore_ascii_case(b"[[iftags"))
                {
                    gate_head_end(bytes, cursor + 8)
                } else {
                    None
                };
                if let Some(end) = gate_end {
                    let index = nodes.len();
                    nodes.push((
                        cursor,
                        DelayedNode::Conditional(Box::new(DelayedConditional {
                            head: Cow::Borrowed(&source[cursor..end]),
                            nested: !gates.is_empty(),
                            body: None,
                            end,
                        })),
                    ));
                    if closer {
                        if let Some(open) = gates.pop()
                            && let DelayedNode::Conditional(gate) = &mut nodes[open].1
                        {
                            gate.body = Some(gate.end..cursor);
                            gate.end = end;
                        }
                    } else {
                        gates.push(index);
                    }
                    cursor = end;
                    continue;
                }

                let mut frame = BracketFrame {
                    gate_depth: gates.len(),
                    generated_before,
                    ..BracketFrame::default()
                };
                if bytes[cursor..].starts_with(b"[[#")
                    && let Some(candidate) = classify_candidate(&syntax, cursor)
                    && !matches!(
                        candidate.kind,
                        ParserFunctionKind::Unsupported
                            | ParserFunctionKind::UnsupportedEmptyName
                    )
                {
                    frame.function = Some(nodes.len());
                    frame.separator_floor = candidate.body_start
                        - usize::from(bytes[candidate.body_start - 1] == b'\t');
                    nodes.push((
                        cursor,
                        DelayedNode::ParserFunction(Box::new(DelayedParserFunction {
                            head: Cow::Borrowed(&source[cursor..candidate.body_start]),
                            kind: candidate.kind,
                            body: None,
                        })),
                    ));
                    cursor = candidate.body_start;
                } else {
                    cursor += 2;
                }
                brackets.push(frame);
                continue;
            }
            if bytes[cursor..].starts_with(b"]]") {
                if let Some(frame) = brackets.pop()
                    && let Some(index) = frame.function
                    && frame.gate_depth == gates.len()
                    && let (start, DelayedNode::ParserFunction(function)) =
                        &mut nodes[index]
                {
                    function.body = Some(frame.finish(
                        &syntax,
                        function.kind,
                        *start + function.head.len(),
                        cursor,
                        generated_before,
                    ));
                }
                cursor += 2;
                continue;
            }
            if bytes[cursor] == b'|'
                && let Some(frame) = brackets.last_mut()
                && frame.function.is_some()
                && frame.gate_depth == gates.len()
                && cursor > frame.separator_floor
                && matches!(bytes.get(cursor - 1), Some(b' ' | b'\t'))
                && matches!(bytes.get(cursor + 1), Some(b' ' | b'\t'))
                && let Some(separator) =
                    frame.separators.iter_mut().find(|slot| slot.is_none())
            {
                *separator = Some(cursor);
                frame.separator_floor = cursor + 2;
                cursor += 2;
                continue;
            }
            cursor += 1;
        }

        if let Some(&open) = gates.first() {
            for (start, node) in &mut nodes[open..] {
                if let DelayedNode::Conditional(gate) = node {
                    gate.body = None;
                    gate.end = *start + gate.head.len();
                }
            }
        }

        check_budget()?;
        Ok(
            (!nodes.is_empty() || ROW_VARIABLE.is_match(&syntax)).then_some(Self {
                input,
                nodes,
                page_info,
                settings,
            }),
        )
    }
}

fn gate_head_end(bytes: &[u8], start: usize) -> Option<usize> {
    if bytes.get(start..start + 2) == Some(b"]]".as_slice()) {
        return Some(start + 2);
    }
    if !bytes.get(start)?.is_ascii_whitespace() {
        return None;
    }
    let offset = bytes[start..]
        .iter()
        .position(|byte| matches!(byte, b'[' | b']'))?;
    let end = start + offset;
    (bytes.get(end..end + 2) == Some(b"]]".as_slice())).then_some(end + 2)
}
