use super::prelude::*;
use crate::delayed::{DelayedElement, GeneratedKind};

pub const RULE_DELAYED: Rule = Rule {
    name: "delayed",
    position: LineRequirement::Any,
    try_consume_fn,
};

pub const RULE_DELAYED_CONDITIONAL: Rule = Rule {
    name: "delayed-conditional",
    position: LineRequirement::Any,
    try_consume_fn: try_consume_conditional,
};

fn try_consume_fn<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    let Some(generated) = parser.current_generated().cloned() else {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    };
    parser.step()?;
    ok!(Element::Delayed(DelayedElement::active(
        generated.id,
        generated.kind
    )))
}

fn try_consume_conditional<'r, 't>(
    parser: &mut Parser<'r, 't>,
) -> ParseResult<'r, 't, Elements<'t>> {
    assert_step(parser, Token::LeftBlockAnchor)?;
    if parser.current().token != Token::Identifier
        || !parser
            .token_slice(parser.current())
            .eq_ignore_ascii_case("if")
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    parser.step()?;
    parser.get_token(Token::Whitespace, ParseErrorKind::RuleFailed)?;

    let condition_start = parser.current().span_start();
    while !matches!(
        parser.current().token,
        Token::Pipe
            | Token::RightBlock
            | Token::LineBreak
            | Token::ParagraphBreak
            | Token::InputEnd
    ) {
        if parser.current_generated().is_some() {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        parser.step()?;
    }
    if parser.current().token != Token::Pipe {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let condition =
        parser.full_text().inner()[condition_start..parser.current().span_start()].trim();
    if !condition.eq_ignore_ascii_case("true") {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    parser.step()?;

    let true_start = parser.current().span_start();
    let mut generated = None;
    while !matches!(
        parser.current().token,
        Token::Pipe
            | Token::RightBlock
            | Token::LineBreak
            | Token::ParagraphBreak
            | Token::InputEnd
    ) {
        if let Some(slot) = parser.current_generated().cloned()
            && generated.replace(slot).is_some()
        {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        parser.step()?;
    }
    if parser.current().token != Token::Pipe {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let true_end = parser.current().span_start();
    let generated =
        generated.ok_or_else(|| parser.make_err(ParseErrorKind::RuleFailed))?;
    let source = parser.full_text().inner();
    if !source[true_start..generated.source_range.start]
        .trim()
        .is_empty()
        || !source[generated.source_range.end..true_end]
            .trim()
            .is_empty()
    {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    parser.step()?;

    let false_start = parser.current().span_start();
    while !matches!(
        parser.current().token,
        Token::RightBlock | Token::LineBreak | Token::ParagraphBreak | Token::InputEnd
    ) {
        if parser.current_generated().is_some() {
            return Err(parser.make_err(ParseErrorKind::RuleFailed));
        }
        parser.step()?;
    }
    if parser.current().token != Token::RightBlock {
        return Err(parser.make_err(ParseErrorKind::RuleFailed));
    }
    let false_branch = source[false_start..parser.current().span_start()].trim();
    parser.step()?;

    let element = match generated.kind {
        GeneratedKind::PageLink => {
            DelayedElement::page_conditional_recovery(generated.id, false_branch)
        }
        GeneratedKind::TagLinks => DelayedElement::active(generated.id, generated.kind),
    };
    ok!(Element::Delayed(element))
}

#[cfg(test)]
mod targeted_delayed_tests {
    use super::*;
    use crate::data::PageInfo;
    use crate::delayed::{
        DelayedInput, GeneratedInput, InputSegment, SlotId, TextOrigin,
        parse_delayed_list,
    };
    use crate::layout::Layout;
    use crate::settings::{WikitextMode, WikitextSettings};

    fn parse_markers(source: &str, marker: &str, kind: GeneratedKind, count: usize) {
        let occurrences: Vec<_> = source.match_indices(marker).take(count).collect();
        assert_eq!(occurrences.len(), count);
        let mut segments = Vec::new();
        let mut cursor = 0;
        for (index, (start, _)) in occurrences.into_iter().enumerate() {
            if cursor < start {
                segments.push(InputSegment::text(cursor..start, TextOrigin::Authored));
            }
            let end = start + marker.len();
            segments.push(InputSegment::generated(GeneratedInput {
                source_range: start..end,
                id: SlotId::new(1),
                kind,
                occurrence: index as u32,
            }));
            cursor = end;
        }
        if cursor < source.len() {
            segments.push(InputSegment::text(
                cursor..source.len(),
                TextOrigin::Authored,
            ));
        }
        let input = DelayedInput::new(source, segments).expect("valid delayed input");
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::List, Layout::Wikidot);
        let _ = parse_delayed_list(&input, &page_info, &settings);
    }

    #[test]
    fn delayed_rule_requires_generated_token() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::List, Layout::Wikidot);
        let tokenization = crate::tokenize("x");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        let error = RULE_DELAYED
            .try_consume(&mut parser)
            .expect_err("ordinary text is not generated");
        assert_eq!(error.kind(), ParseErrorKind::RuleFailed);
    }

    #[test]
    fn conditional_rule_rejects_condition_without_pipe() {
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::List, Layout::Wikidot);
        let tokenization = crate::tokenize("[[#if true]]");
        let mut parser = Parser::new(&tokenization, &page_info, &settings);
        parser
            .step()
            .expect("conditional opener should follow input start");
        let error = RULE_DELAYED_CONDITIONAL
            .try_consume(&mut parser)
            .expect_err("missing pipe should fail the conditional rule");
        assert_eq!(error.kind(), ParseErrorKind::RuleFailed);
    }

    #[test]
    fn conditional_error_branches_cover_malformed_shapes() {
        parse_markers(
            "[[#if %%title_linked%% | X | Y]]",
            "%%title_linked%%",
            GeneratedKind::PageLink,
            1,
        );
        parse_markers(
            "[[#if true]]",
            "%%title_linked%%",
            GeneratedKind::PageLink,
            0,
        );
        parse_markers(
            "[[#if false | %%title_linked%% | Y]]",
            "%%title_linked%%",
            GeneratedKind::PageLink,
            1,
        );
        parse_markers(
            "[[#if true | %%title_linked%%%%title_linked%% | Y]]",
            "%%title_linked%%",
            GeneratedKind::PageLink,
            2,
        );
        parse_markers(
            "[[#if true | %%title_linked%%]]",
            "%%title_linked%%",
            GeneratedKind::PageLink,
            1,
        );
        parse_markers(
            "[[#if true | X %%title_linked%% | Y]]",
            "%%title_linked%%",
            GeneratedKind::PageLink,
            1,
        );
        parse_markers(
            "[[#if true | %%title_linked%% | %%title_linked%%]]",
            "%%title_linked%%",
            GeneratedKind::PageLink,
            2,
        );
        parse_markers(
            "[[#if true | %%title_linked%% | Y",
            "%%title_linked%%",
            GeneratedKind::PageLink,
            1,
        );
        parse_markers(
            "[[#if true | %%title_linked%%",
            "%%title_linked%%",
            GeneratedKind::PageLink,
            1,
        );
    }
}
