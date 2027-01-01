use super::super::*;

fn authored(source: &str) -> DelayedInput<'_> {
    DelayedInput::new(
        source,
        vec![InputSegment::text(0..source.len(), TextOrigin::Authored)],
    )
    .unwrap()
}

fn settings() -> WikitextSettings {
    WikitextSettings::from_mode(WikitextMode::List, Layout::Wikidot)
}

#[test]
fn nested_failed_expressions_recover_processed_children_in_linear_work() {
    let page = PageInfo::dummy();
    let settings = settings();
    for (source, expected_html) in [
        (
            "[[#expr [[#expr () 1]]]]",
            "<p>[[#expr [[#expr () 1]]]]</p>",
        ),
        (
            "[[#ifexpr [[#expr () 1]] > 0 | yes | no]]",
            "<p>[[#ifexpr [[#expr () 1]] &gt; 0 | yes | no]]</p>",
        ),
        (
            "[[#expr [[#expr 1 + 1]] ()]]",
            "<p>run-time error: too few parameters for operator &quot;*&quot; (2 -&gt; 1)</p>",
        ),
    ] {
        let input = authored(source);
        let template = parse_delayed_list(&input, &page, &settings).unwrap();
        let bound = template.bind(&SlotBindings::empty()).unwrap();
        #[cfg(feature = "html")]
        assert_eq!(
            bound
                .render_html_with_handle(&page, &settings, &SHARED_HANDLE)
                .body(),
            expected_html,
            "{source}",
        );
        #[cfg(not(feature = "html"))]
        let _ = (bound, expected_html);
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
