use super::*;

fn authored(source: &str) -> DelayedInput<'_> {
    DelayedInput::new(
        source,
        vec![InputSegment::text(0..source.len(), TextOrigin::Authored)],
    )
    .unwrap()
}

fn authored_split(source: &str, split: usize) -> DelayedInput<'_> {
    DelayedInput::new(
        source,
        vec![
            InputSegment::text(0..split, TextOrigin::Authored),
            InputSegment::text(split..source.len(), TextOrigin::Authored),
        ],
    )
    .unwrap()
}

fn generated_segment(range: Range<usize>) -> InputSegment {
    InputSegment::generated(GeneratedInput {
        source_range: range,
        id: SlotId::new(9),
        kind: GeneratedKind::PageLink,
        occurrence: 0,
    })
}

fn settings() -> WikitextSettings {
    WikitextSettings::from_mode(WikitextMode::List, Layout::Wikidot)
}

#[cfg(feature = "html")]
fn render(
    template: &DelayedSyntaxTree<'_>,
    row: &SlotBindings<'_>,
    page: &PageInfo<'_>,
    settings: &WikitextSettings,
) -> String {
    template
        .bind(row)
        .unwrap()
        .render_html_with_handle(page, settings, &SHARED_HANDLE)
        .body()
        .to_owned()
}

#[cfg(feature = "html")]
#[test]
fn row_tags_and_values_select_nested_content_at_bind_time() {
    let input = authored(concat!(
        "**[[iftags +TALE,-hidden]]yes",
        "[[iftags +extra]] plus[[/iftags]]",
        "[[iftags +missing]] hidden[[/iftags]][[/iftags]]**",
        " [[#if %%title%% | [[#ifexpr [[#expr %%rating%% + 2]] > %%total%% ",
        "| above | below]] | empty]]",
    ));
    let page = PageInfo::dummy();
    let settings = WikitextSettings::from_mode(WikitextMode::List, Layout::Wikijump);
    let template = parse_delayed_list(&input, &page, &settings).unwrap();
    assert!(template.errors().is_empty());

    let tags = [Cow::Borrowed("tale"), Cow::Borrowed("extra")];
    let row = SlotBindings::empty().with_row_context(
        &tags,
        &[("title", "タイトル"), ("rating", "6"), ("total", "7")],
    );
    let html = render(&template, &row, &page, &settings);
    assert!(html.contains("<strong>yes plus</strong> above"), "{html}");
    assert!(!html.contains("hidden"), "{html}");

    let row = SlotBindings::empty()
        .with_row_context(&[], &[("title", "x"), ("rating", "2"), ("total", "10")]);
    let html = render(&template, &row, &page, &settings);
    assert!(html.contains("below"), "{html}");
    assert!(!html.contains("yes"), "{html}");
    let row = SlotBindings::empty().with_row_context(&tags, &[("title", "")]);
    let html = render(&template, &row, &page, &settings);
    assert!(html.contains(" empty"), "{html}");
}

#[cfg(feature = "html")]
#[test]
fn row_total_comment_gate_and_direct_table_cells_preserve_context() {
    let input = authored(concat!(
        "[!-- [[#ifexpr %%total%% < 10 | --] | ]]\n",
        "結果\n[!-- --]\n\n",
        "|| [[#if 1 | **selected** | unused]] || [[#expr %%rating%% / %%total%%]] ||",
    ));
    let page = PageInfo::dummy();
    let settings = settings();
    let template = parse_delayed_list(&input, &page, &settings).unwrap();
    for (total, ratio, shows_result) in [("2", "3", true), ("12", "0.5", false)] {
        let html = render(
            &template,
            &SlotBindings::empty()
                .with_row_context(&[], &[("total", total), ("rating", "6")]),
            &page,
            &settings,
        );
        assert_eq!(html.contains("結果"), shows_result, "{html}");
        assert!(html.contains("<strong>selected</strong>"), "{html}");
        assert!(html.contains(&format!(">{ratio}</td>")), "{html}");
    }
}

#[cfg(feature = "html")]
#[test]
fn row_literals_and_unpaired_boundaries_are_preserved() {
    let input = authored(concat!(
        "@@[[iftags +missing]] [[#expr 2 + 3]] [[/iftags]]@@\n\n",
        "[[code]]\n[[#expr 6 + 5]]\n[[/code]]\n\n",
        "[[/iftags]] [[iftags +tale]]before [[iftags +missing]]inside[[/iftags]]\n",
        "[[#if 1 | 未終了",
    ));
    let page = PageInfo::dummy();
    let settings = settings();
    let template = parse_delayed_list(&input, &page, &settings).unwrap();
    let html = render(&template, &SlotBindings::empty(), &page, &settings);
    for text in [
        "[[#expr",
        "[[/iftags]]",
        "[[iftags +tale]]",
        "before",
        "inside",
        "未終了",
    ] {
        assert!(html.contains(text), "{html}");
    }
    assert!(!html.contains(">11<"), "{html}");
}

#[cfg(feature = "html")]
#[test]
fn row_scalars_cannot_supply_brackets_pipes_or_comments() {
    let input = authored("[[#if %%title%% | %%title%% | fallback]] [[#expr %%rating%%]]");
    let page = PageInfo::dummy();
    let settings = settings();
    let template = parse_delayed_list(&input, &page, &settings).unwrap();
    let row = SlotBindings::empty().with_row_context(
        &[],
        &[
            ("title", "]] | **text** [!-- [[iftags +tale]]"),
            ("rating", "2"),
        ],
    );
    let html = render(&template, &row, &page, &settings);
    assert!(
        html.contains("]] | **text** [!-- [[iftags +tale]]"),
        "{html}"
    );
    assert!(html.contains(" 2"), "{html}");
    assert!(!html.contains("fallback"), "{html}");
}

#[cfg(feature = "html")]
#[test]
fn row_binding_keeps_the_full_slot_schema_but_renders_only_the_selected_slots() {
    let source = "[[#if %%title%% | %%title_linked%% | %%tags_linked%%]]";
    let start_link = source.find("%%title_linked%%").unwrap();
    let end_link = start_link + "%%title_linked%%".len();
    let start_tags = source.find("%%tags_linked%%").unwrap();
    let end_tags = start_tags + "%%tags_linked%%".len();
    let link_id = SlotId::new(1);
    let tags_id = SlotId::new(2);
    let input = DelayedInput::new(
        source,
        vec![
            InputSegment::text(0..start_link, TextOrigin::Authored),
            InputSegment::generated(GeneratedInput {
                source_range: start_link..end_link,
                id: link_id,
                kind: GeneratedKind::PageLink,
                occurrence: 0,
            }),
            InputSegment::text(end_link..start_tags, TextOrigin::Authored),
            InputSegment::generated(GeneratedInput {
                source_range: start_tags..end_tags,
                id: tags_id,
                kind: GeneratedKind::TagLinks,
                occurrence: 0,
            }),
            InputSegment::text(end_tags..source.len(), TextOrigin::Authored),
        ],
    )
    .unwrap();
    let page = PageInfo::dummy();
    let settings = settings();
    let template = parse_delayed_list(&input, &page, &settings).unwrap();
    let link = GeneratedValue::PageLink {
        page: PageRef::page_only("row"),
        label: Cow::Borrowed("Row title"),
    };
    let tags = GeneratedValue::TagLinks {
        tags: Cow::Owned(vec![ResolvedTagRef {
            tag: Cow::Borrowed("row-tag"),
        }]),
        separator: Cow::Borrowed(", "),
    };
    assert!(matches!(
        template.bind(&SlotBindings::new(vec![(link_id, link.clone())]).unwrap()),
        Err(DelayedError::BindingSchemaMismatch)
    ));
    for (title, present, absent) in
        [("x", "Row title", "row-tag"), ("", "row-tag", "Row title")]
    {
        let row =
            SlotBindings::new(vec![(link_id, link.clone()), (tags_id, tags.clone())])
                .unwrap()
                .with_row_context(&[], &[("title", title)]);
        let html = render(&template, &row, &page, &settings);
        assert!(html.contains(present), "{html}");
        assert!(!html.contains(absent), "{html}");
    }
}

#[cfg(feature = "html")]
#[test]
fn row_functions_preserve_errors_empty_results_and_unknown_syntax() {
    let input = authored(concat!(
        "A [[#ifexpr 1 / 0 | yes | no]] [[#expr 1 % 0]] ",
        "[[#IF 1 | removed]] [[#if false | removed]] [[#if 1]] ",
        "[[#unknown 1]] [[#expr () 1]] B",
    ));
    let page = PageInfo::dummy();
    let settings = settings();
    let template = parse_delayed_list(&input, &page, &settings).unwrap();
    let html = render(&template, &SlotBindings::empty(), &page, &settings);
    assert!(html.contains("division by zero"), "{html}");
    assert!(html.contains(r##"[<a href="#unknown">1</a>]"##), "{html}");
    assert!(html.contains("[[#expr () 1]]"), "{html}");
    assert!(!html.contains("removed"), "{html}");
}

#[test]
fn row_binding_work_is_bounded_and_iterative() {
    let page = PageInfo::dummy();
    let settings = settings();
    for depth in [128, 1024] {
        let source = format!(
            "{}leaf{}",
            "[[#if 1 | ".repeat(depth),
            " | hidden]]".repeat(depth)
        );
        let input = authored(&source);
        let (result, work) = crate::work::measure(|| {
            parse_delayed_list(&input, &page, &settings)
                .unwrap()
                .bind(&SlotBindings::empty())
        });
        assert!(result.is_ok(), "{result:?}");
        assert!(work < source.len() as u64 * 128, "{work}");
    }

    let input = authored("[[#if 1 | %%title%%]]");
    let template = parse_delayed_list(&input, &page, &settings).unwrap();
    let mut limits = settings.clone();
    limits.max_parse_bytes = Some(32);
    let value = "x".repeat(40);
    let row = SlotBindings::empty().with_row_context(&[], &[("title", &value)]);
    assert!(matches!(
        template.bind_with_settings(&row, &limits),
        Err(DelayedError::InputTooLarge)
    ));
    limits.max_parse_bytes = None;
    limits.max_work_units = Some(1);
    assert!(matches!(
        template.bind_with_settings(&row, &limits),
        Err(DelayedError::WorkBudgetExceeded)
    ));
}

#[cfg(feature = "html")]
#[test]
fn wikidot_row_tags_apply_only_at_the_outermost_gate() {
    let input = authored(concat!(
        "[[iftags +tale]][[iftags +missing]]nested [[#expr 1 + 2]][[/iftags]][[/iftags]]",
        "[[iftags -tale]]discard [[iftags +tale]]also discard[[/iftags]][[/iftags]]",
    ));
    let page = PageInfo::dummy();
    let settings = settings();
    let template = parse_delayed_list(&input, &page, &settings).unwrap();
    let html = render(&template, &SlotBindings::empty(), &page, &settings);
    assert!(
        html.contains("[[iftags +missing]]nested 3[[/iftags]]"),
        "{html}"
    );
    assert!(!html.contains("discard"), "{html}");
}

#[test]
fn control_nodes_survive_ownership_conversion_and_reject_direct_render_binding() {
    let input = authored("[[iftags +tale]] [[#expr 1]] [[/iftags]]");
    let page = PageInfo::dummy();
    let settings = settings();
    let row = RowTemplate::compile(&input, &page, &settings)
        .unwrap()
        .unwrap();
    for (_, node) in row.nodes {
        let element = DelayedElement { node };
        let owned = element.to_owned();
        assert_eq!(owned, element);
        assert_eq!(owned.occurrence_count(), 0);
        assert!(matches!(
            resolve_delayed(&owned, &BTreeMap::new()),
            Err(DelayedError::UnresolvedGeneratedOwner)
        ));
    }
}

#[test]
fn row_output_covers_generated_ranges_and_segment_cursor_rewinds() {
    let source = "abcd";
    let source_segments = [
        InputSegment::text(0..1, TextOrigin::Authored),
        generated_segment(1..2),
        InputSegment::text(2..3, TextOrigin::Authored),
        InputSegment::text(3..4, TextOrigin::Authored),
    ];
    let values = HashMap::new();
    let mut output = RowOutput {
        source,
        source_segments: &source_segments,
        values: &values,
        text: source.to_owned(),
        segments: vec![
            InputSegment::text(0..1, TextOrigin::Authored),
            generated_segment(1..2),
            InputSegment::text(2..3, TextOrigin::Authored),
            InputSegment::text(3..4, TextOrigin::Authored),
        ],
        segment_cursor: 0,
    };
    output.make_runtime_scalar(0..3);
    output.make_runtime_scalar(0..1);
    assert!(!output.has_runtime_literal(1..2));
    output.segments[1] = InputSegment::text(1..2, TextOrigin::RuntimeLiteral);
    assert!(output.has_runtime_literal(1..2));

    let rewind_segments = [
        InputSegment::text(0..1, TextOrigin::Authored),
        generated_segment(1..2),
        InputSegment::text(2..3, TextOrigin::Authored),
    ];
    let mut rewind_output = RowOutput {
        source: "abc",
        source_segments: &rewind_segments,
        values: &values,
        text: String::new(),
        segments: Vec::new(),
        segment_cursor: 0,
    };
    rewind_output.copy(2..3, None, false).unwrap();
    rewind_output.copy(1..2, None, false).unwrap();
    assert_eq!(rewind_output.segments.len(), 2);
}

#[cfg(feature = "html")]
#[test]
fn repeated_invalid_expression_recovery_cannot_rescan_unbounded_source() {
    let source = format!("[[#expr [[#expr {}]]]]", "1".repeat(20_000));
    let input = authored(&source);
    let page = PageInfo::dummy();
    let settings = settings();
    let template = parse_delayed_list(&input, &page, &settings).unwrap();
    let html = render(&template, &SlotBindings::empty(), &page, &settings);
    assert!(html.contains("[[#expr"));
    assert!(html.contains(&"1".repeat(20_000)));
}

#[test]
fn nested_failed_expressions_recover_processed_children_in_linear_work() {
    let page = PageInfo::dummy();
    let settings = settings();
    for source in [
        "[[#expr [[#expr () 1]]]]",
        "[[#ifexpr [[#expr () 1]] > 0 | yes | no]]",
        "[[#expr [[#expr 1 + 1]] ()]]",
    ] {
        let input = authored(source);
        let template = parse_delayed_list(&input, &page, &settings).unwrap();
        assert!(template.bind(&SlotBindings::empty()).is_ok(), "{source}");
    }
    let mut previous = 0;
    for depth in [32, 64, 128, 256] {
        let source = format!("{}() 1{}", "[[#expr ".repeat(depth), "]]".repeat(depth));
        let input = authored(&source);
        let template = parse_delayed_list(&input, &page, &settings).unwrap();
        let (bound, work) =
            crate::work::measure(|| template.bind(&SlotBindings::empty()));
        assert!(bound.is_ok(), "{bound:?}");
        if previous != 0 {
            assert!(
                work <= previous * 3,
                "depth={depth}, work={work}, previous={previous}"
            );
        }
        previous = work;
    }
    previous = 0;
    for depth in [32, 64, 128, 256] {
        let source = format!(
            "{}() 1 | yes | no{}",
            "[[#ifexpr ".repeat(depth),
            "]]".repeat(depth)
        );
        let input = authored(&source);
        let template = parse_delayed_list(&input, &page, &settings).unwrap();
        let (bound, work) =
            crate::work::measure(|| template.bind(&SlotBindings::empty()));
        assert!(bound.is_ok(), "{bound:?}");
        if previous != 0 {
            assert!(
                work <= previous * 3,
                "ifexpr depth={depth}, work={work}, previous={previous}"
            );
        }
        previous = work;
    }
    let input = authored("[[#expr () 1]]");
    let template = parse_delayed_list(&input, &page, &settings).unwrap();
    let mut limited = settings.clone();
    limited.max_work_units = Some(1);
    assert!(matches!(
        template.bind_with_settings(&SlotBindings::empty(), &limited),
        Err(DelayedError::WorkBudgetExceeded)
    ));
}

#[cfg(feature = "html")]
#[test]
fn failed_functions_substitute_row_scalars_during_literal_recovery() {
    let page = PageInfo::dummy();
    let settings = settings();
    let input =
        authored("[[#expr %%x%% 1]] [[#ifexpr %%x%% > 0 | %%title%% | fallback]]");
    let template = parse_delayed_list(&input, &page, &settings).unwrap();
    let hostile = "<script>alert(1)</script> **bold**";
    let row =
        SlotBindings::empty().with_row_context(&[], &[("x", "()"), ("title", hostile)]);
    let html = render(&template, &row, &page, &settings);
    assert!(html.contains("[[#expr () 1]]"), "{html}");
    assert!(html.contains("alert(1)"), "{html}");
    assert!(html.contains("&lt;script&gt;"), "{html}");
    assert!(html.contains("fallback"), "{html}");
    assert!(!html.contains("<script>"), "{html}");
}

#[cfg(feature = "html")]
#[test]
fn row_variables_cross_adjacent_authored_segments() {
    let page = PageInfo::dummy();
    let settings = settings();
    for (source, expected) in [
        ("[[#if %%title%% | yes | no]]", "no"),
        ("[[#ifexpr %%title%% > 0 | yes | no]]", "no"),
        ("[[#expr %%title%% + 2]]", "2"),
        ("plain %%title%%", "plain 0"),
    ] {
        let marker = source.find("%%title%%").unwrap();
        let input = authored_split(source, marker + 5);
        let template = parse_delayed_list(&input, &page, &settings).unwrap();
        let row = SlotBindings::empty().with_row_context(&[], &[("title", "0")]);
        let html = render(&template, &row, &page, &settings);
        assert!(html.contains(expected), "{source}: {html}");
    }
}

#[cfg(feature = "html")]
#[test]
fn invalid_expressions_can_recover_across_segment_boundaries() {
    let source = "[[iftags]]hidden[[/iftags]] [[#expr () 1]] [[iftags-other]]";
    let value = source.find("() 1").unwrap();
    let input = DelayedInput::new(
        source,
        vec![
            InputSegment::text(0..value, TextOrigin::Authored),
            InputSegment::text(value..value + 4, TextOrigin::RuntimeScalar),
            InputSegment::text(value + 4..source.len(), TextOrigin::Authored),
        ],
    )
    .unwrap();
    let page = PageInfo::dummy();
    let settings = settings();
    let template = parse_delayed_list(&input, &page, &settings).unwrap();
    let html = render(&template, &SlotBindings::empty(), &page, &settings);
    assert!(html.contains("[[#expr () 1]]"), "{html}");
    assert!(!html.contains("hidden"), "{html}");
}

#[test]
fn row_program_rejects_an_invalid_control_node() {
    let input = authored("[[#expr 1]]");
    let page = PageInfo::dummy();
    let settings = settings();
    let mut row = RowTemplate::compile(&input, &page, &settings)
        .unwrap()
        .unwrap();
    let DelayedNode::ParserFunction(function) = &mut row.nodes[0].1 else {
        panic!("expected a parser function");
    };
    function.kind = ParserFunctionKind::Unsupported;
    assert!(row.bind(&SlotBindings::empty()).is_ok());
    row.nodes[0].1 = DelayedNode::TypographyBoundary;
    assert!(matches!(
        row.bind(&SlotBindings::empty()),
        Err(DelayedError::UnresolvedGeneratedOwner)
    ));
}

#[cfg(feature = "html")]
#[test]
fn row_program_handles_empty_selection_unknown_variables_and_invalid_conditions() {
    let page = PageInfo::dummy();
    let settings = settings();
    let bindings =
        SlotBindings::empty().with_row_context(&[], &[("known", "substituted")]);
    for (source, expected) in [
        ("[[iftags +missing]]hidden[[/iftags]]", ""),
        ("%%unknown%% %%known%%", "<p>%%unknown%% substituted</p>"),
        (
            "[[#ifexpr () 1 | yes | no]]",
            "<p>[[#ifexpr () 1 | yes | no]]</p>",
        ),
    ] {
        let input = authored(source);
        let template = parse_delayed_list(&input, &page, &settings).unwrap();
        assert_eq!(render(&template, &bindings, &page, &settings), expected);
    }
    let invalid = "[[#expr () 1]]";
    assert_eq!(
        crate::preproc::resolve_wikidot_parser_functions(invalid),
        invalid
    );
}
