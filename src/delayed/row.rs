use super::*;
use crate::parsing::ElementCondition;
use crate::preproc::parser_functions::{
    ParserFunctionKind, WikidotParserFunctionOptions, evaluate_expression_text,
    evaluate_ifexpr_condition, simple_condition,
};
use regex::Regex;
use std::collections::HashSet;
use std::sync::LazyLock;

mod compile;

#[cfg(test)]
mod recovery;
#[cfg(test)]
mod tests;

static ROW_VARIABLE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"%%([A-Za-z0-9_-]+)%%").expect("row variable"));

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub(super) struct DelayedConditional<'t> {
    head: Cow<'t, str>,
    nested: bool,
    body: Option<Range<usize>>,
    end: usize,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
pub(super) struct DelayedParserFunction<'t> {
    head: Cow<'t, str>,
    kind: ParserFunctionKind,
    body: Option<FunctionBody>,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
struct FunctionBody {
    condition: Range<usize>,
    yes: Option<Range<usize>>,
    no: Option<Range<usize>>,
    end: usize,
    contains_generated: bool,
}

impl DelayedConditional<'_> {
    pub(super) fn to_owned(&self) -> DelayedConditional<'static> {
        DelayedConditional {
            head: Cow::Owned(self.head.to_string()),
            nested: self.nested,
            body: self.body.clone(),
            end: self.end,
        }
    }
}

impl DelayedParserFunction<'_> {
    pub(super) fn to_owned(&self) -> DelayedParserFunction<'static> {
        DelayedParserFunction {
            head: Cow::Owned(self.head.to_string()),
            kind: self.kind,
            body: self.body.clone(),
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct RowTemplate<'t> {
    input: &'t DelayedInput<'t>,
    nodes: Vec<(usize, DelayedNode<'t>)>,
    page_info: &'t PageInfo<'t>,
    settings: &'t WikitextSettings,
}

impl RowTemplate<'_> {
    pub(super) fn source_len(&self) -> usize {
        self.input.tokenization().full_text().len()
    }
}

enum Evaluation<'a, 't> {
    Source(Range<usize>),
    Function(
        &'a DelayedParserFunction<'t>,
        &'a FunctionBody,
        usize,
        usize,
        usize,
    ),
    Gate(&'a Range<usize>, usize, usize),
}

impl RowTemplate<'_> {
    pub(super) fn bind(
        &self,
        bindings: &SlotBindings<'_>,
    ) -> Result<BoundDelayedSyntaxTree, DelayedError> {
        let mut tags = HashSet::new();
        for tag in bindings.row_tags.unwrap_or(&self.page_info.tags) {
            charge_generated(tag.len() + 1)?;
            tags.insert(tag.to_ascii_lowercase());
        }
        let source = self.input.tokenization().full_text().inner();
        let mut output = RowOutput {
            source,
            source_segments: self.input.segments(),
            values: &bindings.row_values,
            text: String::with_capacity(source.len()),
            segments: Vec::new(),
            segment_cursor: 0,
        };
        let mut cursor = 0;
        let mut pending = vec![Evaluation::Source(0..source.len())];
        while let Some(step) = pending.pop() {
            charge_generated(1)?;
            match step {
                Evaluation::Source(range) => {
                    while self
                        .nodes
                        .get(cursor)
                        .is_some_and(|(position, _)| *position < range.start)
                    {
                        cursor += 1;
                    }
                    let Some((position, node)) = self
                        .nodes
                        .get(cursor)
                        .filter(|(position, _)| *position < range.end)
                    else {
                        output.copy(range, None, true)?;
                        continue;
                    };
                    let position = *position;
                    output.copy(range.start..position, None, true)?;
                    cursor += 1;
                    let text_start = output.text.len();
                    let segment_start = output.segments.len();
                    match node {
                        DelayedNode::Conditional(gate) => {
                            let head_end = position + gate.head.len();
                            if let Some(body) = gate.body.as_ref().filter(|_| {
                                gate.end <= range.end
                                    && !(gate.nested && self.settings.layout.legacy())
                            }) {
                                pending.push(Evaluation::Source(gate.end..range.end));
                                pending.push(Evaluation::Gate(
                                    body,
                                    text_start,
                                    segment_start,
                                ));
                                output.copy(position + 8..head_end - 2, None, true)?;
                            } else {
                                let end = head_end.min(range.end);
                                output.copy(
                                    position..end,
                                    Some(TextOrigin::RuntimeScalar),
                                    true,
                                )?;
                                pending.push(Evaluation::Source(end..range.end));
                            }
                        }
                        DelayedNode::ParserFunction(function) => {
                            if let Some(body) = function
                                .body
                                .as_ref()
                                .filter(|body| body.end <= range.end)
                            {
                                pending.push(Evaluation::Source(body.end..range.end));
                                if body.contains_generated
                                    && self.settings.layout.legacy()
                                    && bindings.row_tags.is_none()
                                {
                                    output.copy(position..body.end, None, false)?;
                                } else {
                                    pending.push(Evaluation::Function(
                                        function,
                                        body,
                                        text_start,
                                        segment_start,
                                        output.text.len() + function.head.len(),
                                    ));
                                    output.copy(
                                        position..body.condition.start,
                                        Some(TextOrigin::RuntimeLiteral),
                                        false,
                                    )?;
                                    if function.kind != ParserFunctionKind::WrongCase {
                                        pending.push(Evaluation::Source(
                                            body.condition.clone(),
                                        ));
                                    }
                                }
                            } else {
                                let end = (position + function.head.len()).min(range.end);
                                output.copy(
                                    position..end,
                                    Some(TextOrigin::RuntimeScalar),
                                    false,
                                )?;
                                pending.push(Evaluation::Source(end..range.end));
                            }
                        }
                        _ => return Err(DelayedError::UnresolvedGeneratedOwner),
                    }
                }
                Evaluation::Gate(body, start, segment_start) => {
                    let conditions =
                        ElementCondition::parse_with_commas(&output.text[start..]);
                    let keep = !conditions.is_empty()
                        && ElementCondition::check_with(
                            &conditions,
                            |tag| tags.contains(&tag.to_ascii_lowercase()),
                            true,
                        );
                    output.rewind(start, segment_start);
                    if keep {
                        pending.push(Evaluation::Source(body.clone()));
                    }
                }
                Evaluation::Function(
                    function,
                    body,
                    start,
                    segment_start,
                    condition_start,
                ) => {
                    let condition = &output.text[condition_start..];
                    let options = WikidotParserFunctionOptions::default();
                    let recovered_child =
                        output.has_runtime_literal(condition_start..output.text.len());
                    let preserve_recovered_child = recovered_child
                        && matches!(
                            function.kind,
                            ParserFunctionKind::Expr | ParserFunctionKind::IfExpr
                        );
                    let (branch, generated) = if preserve_recovered_child {
                        (None, None)
                    } else {
                        match function.kind {
                            ParserFunctionKind::If => {
                                (Some(simple_condition(condition)), None)
                            }
                            ParserFunctionKind::IfExpr => {
                                match evaluate_ifexpr_condition(
                                    condition, options, '\u{fffd}',
                                ) {
                                    Some(Ok(value)) => (Some(value), None),
                                    Some(Err(text)) => (None, Some(text)),
                                    None => (None, None),
                                }
                            }
                            ParserFunctionKind::Expr => (
                                None,
                                evaluate_expression_text(condition, options, '\u{fffd}'),
                            ),
                            ParserFunctionKind::WrongCase => (None, Some(String::new())),
                            ParserFunctionKind::Unsupported
                            | ParserFunctionKind::UnsupportedEmptyName => (None, None),
                        }
                    };
                    match (branch, generated) {
                        (Some(value), _) => {
                            output.rewind(start, segment_start);
                            if let Some(branch) = if value { &body.yes } else { &body.no }
                            {
                                pending.push(Evaluation::Source(branch.clone()));
                            }
                        }
                        (_, Some(text)) => {
                            output.rewind(start, segment_start);
                            output.push_text(&text, TextOrigin::RuntimeScalar)?
                        }
                        _ => {
                            if !preserve_recovered_child {
                                output.make_runtime_scalar(
                                    condition_start..output.text.len(),
                                );
                            }
                            output.copy(
                                body.condition.end..body.end,
                                Some(TextOrigin::RuntimeLiteral),
                                true,
                            )?;
                        }
                    }
                }
            }
        }
        if output.segments.is_empty() {
            output
                .segments
                .push(InputSegment::text(0..0, TextOrigin::Authored));
        }

        let mut input = DelayedInput::new(&output.text, output.segments)?;
        input.tokenization.mark_row_conditionals_resolved();
        let (tree, _) = parse_tree(&input, self.page_info, self.settings);
        check_budget()?;
        let delayed_toc_entries = toc::entry_indices(&tree);
        let expected_occurrences = input
            .segments()
            .iter()
            .filter(|segment| matches!(segment, InputSegment::Generated(_)))
            .count();
        let tree = tree.to_owned();
        let wikidot = self.settings.layout.legacy();
        let layout = self.settings.layout;
        bind_owned_tree(
            tree,
            bindings,
            expected_occurrences,
            wikidot,
            layout,
            delayed_toc_entries,
        )
    }
}

struct RowOutput<'a, 't> {
    source: &'t str,
    source_segments: &'a [InputSegment],
    values: &'a HashMap<&'a str, &'a str>,
    text: String,
    segments: Vec<InputSegment>,
    segment_cursor: usize,
}

impl RowOutput<'_, '_> {
    fn make_runtime_scalar(&mut self, range: Range<usize>) {
        let start = self
            .segments
            .partition_point(|segment| segment.source_range().end <= range.start);
        for segment in &mut self.segments[start..] {
            crate::work::record_work(1);
            match segment {
                InputSegment::Text {
                    source_range,
                    origin,
                } => {
                    if source_range.start >= range.end {
                        break;
                    }
                    if *origin == TextOrigin::Authored {
                        *origin = TextOrigin::RuntimeScalar;
                    }
                }
                InputSegment::Generated(input)
                    if input.source_range.start >= range.end =>
                {
                    break;
                }
                InputSegment::Generated(_) => {}
            }
        }
    }

    fn has_runtime_literal(&self, range: Range<usize>) -> bool {
        let start = self
            .segments
            .partition_point(|segment| segment.source_range().end <= range.start);
        for segment in &self.segments[start..] {
            if segment.source_range().start >= range.end {
                break;
            }
            crate::work::record_work(1);
            if matches!(
                segment,
                InputSegment::Text {
                    source_range,
                    origin: TextOrigin::RuntimeLiteral,
                } if source_range.start < range.end && range.start < source_range.end
            ) {
                return true;
            }
        }
        false
    }

    fn rewind(&mut self, text_start: usize, segment_start: usize) {
        self.text.truncate(text_start);
        self.segments.truncate(segment_start);
    }

    fn copy(
        &mut self,
        range: Range<usize>,
        override_origin: Option<TextOrigin>,
        substitute: bool,
    ) -> Result<(), DelayedError> {
        if range.is_empty() {
            return Ok(());
        }
        if self.segment_cursor > 0
            && self.source_segments[self.segment_cursor - 1]
                .source_range()
                .end
                > range.start
        {
            self.segment_cursor = self
                .source_segments
                .partition_point(|segment| segment.source_range().end <= range.start);
        }
        while let Some(segment) = self.source_segments.get(self.segment_cursor) {
            let original = segment.source_range();
            if original.start >= range.end {
                break;
            }
            let part = range.start.max(original.start)..range.end.min(original.end);
            if !part.is_empty() {
                let text = &self.source[part.clone()];
                match segment {
                    InputSegment::Generated(slot) => {
                        debug_assert_eq!(&part, original);
                        let start = self.push(text)?;
                        self.segments.push(InputSegment::generated(GeneratedInput {
                            source_range: start..self.text.len(),
                            ..slot.clone()
                        }));
                    }
                    InputSegment::Text { origin, .. } => {
                        let out_origin = override_origin.unwrap_or(*origin);
                        if substitute
                            && *origin == TextOrigin::Authored
                            && !self.values.is_empty()
                        {
                            let mut cursor = 0;
                            for matched in ROW_VARIABLE.captures_iter(text) {
                                let Some(value) = self.values.get(&matched[1]) else {
                                    continue;
                                };
                                let marker = matched.get_match().range();
                                self.push_text(&text[cursor..marker.start], out_origin)?;
                                self.push_text(value, TextOrigin::RuntimeScalar)?;
                                cursor = marker.end;
                            }
                            self.push_text(&text[cursor..], out_origin)?;
                        } else {
                            self.push_text(text, out_origin)?;
                        }
                    }
                }
            }
            if original.end > range.end {
                break;
            }
            self.segment_cursor += 1;
        }
        Ok(())
    }

    fn push(&mut self, text: &str) -> Result<usize, DelayedError> {
        let start = self.text.len();
        crate::work::observe_input(checked_add_units(start, text.len())?);
        charge_generated(text.len())?;
        self.text.push_str(text);
        Ok(start)
    }

    fn push_text(&mut self, text: &str, origin: TextOrigin) -> Result<(), DelayedError> {
        let start = self.push(text)?;
        self.segments
            .push(InputSegment::text(start..self.text.len(), origin));
        Ok(())
    }
}
