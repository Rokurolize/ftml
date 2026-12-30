use ftml::data::{PageInfo, ScoreValue};
use ftml::layout::Layout;
use ftml::render::Render;
use ftml::render::html::HtmlRender;
use ftml::settings::{WikitextMode, WikitextSettings};
use std::borrow::Cow;

fn page_info() -> PageInfo<'static> {
    PageInfo {
        page: Cow::Borrowed("super-linear-families"),
        category: None,
        site: Cow::Borrowed("test"),
        title: Cow::Borrowed("Super linear families"),
        alt_title: None,
        score: ScoreValue::Integer(0),
        tags: vec![],
        language: Cow::Borrowed("default"),
    }
}

fn render_counted(input: &str) -> (String, usize) {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    ftml::reset_work();
    let mut text = input.to_owned();
    ftml::preprocess_for_layout(&mut text, Layout::Wikidot);
    let tokens = ftml::tokenize(&text);
    let (tree, _errors) = ftml::parse(&tokens, &page_info, &settings).into();
    let html = HtmlRender.render(&tree, &page_info, &settings).body;
    (html, ftml::work_units())
}

#[test]
fn repeated_unclosed_body_block_openers_stay_bounded() {
    // A body-consuming block with no matching `[[/name]]` after it used to
    // parse the rest of the document as its body and then fail, once per
    // opener: quadratic in the opener count. Unclosed blocks still render
    // literally, exactly as before.
    let units = [
        "[[note]]\nx\n",
        "[[html]]\n",
        "[[math]]\n",
        "[[footnote]]x\n",
        "[[collapsible]]\nx\n",
        "[[div]]\n",
        "[[bibliography]]\n",
        "[[raw]]\n",
        "[[code]]\n",
    ];
    for unit in units {
        let count = 512;
        let input = unit.repeat(count);
        let (html, work) = render_counted(&input);
        assert!(
            ftml::work_within_linear_bound(256, 4096),
            "{unit:?} x {count} used {work} work units",
        );
        assert!(
            html.contains(unit.split('\n').next().unwrap()),
            "{unit:?} x {count} no longer renders literally",
        );
    }
}

#[test]
fn repeated_unclosed_iftags_heads_stay_bounded() {
    // Thousands of unclosed `[[iftags]]` heads: the parse-stage pairing
    // scan used to walk the rest of the token stream for every head, so
    // counted work grew quadratically in the head count (about 7.5M work
    // units at 1024 heads). One walk now fills the pairing memo for
    // every position it visited, keeping the family linear; unclosed
    // heads still render literally, exactly as before.
    let count = 2048;
    let input = "[[iftags +x]]\n".repeat(count);
    let (html, work) = render_counted(&input);
    assert!(
        ftml::work_within_linear_bound(256, 4096),
        "unclosed [[iftags +x]] x {count} used {work} work units",
    );
    assert_eq!(html.matches("[[iftags +x]]").count(), count);
}

#[test]
fn repeated_unclosed_div_openers_stay_bounded() {
    // Thousands of unclosed `[[div]]` openers: the div body-end-ahead scan
    // used to rescan the rest of the document for every opener, so counted
    // work grew quadratically (about 4 extra work units per opener for
    // every opener already seen). The scan outcome is now memoized per
    // token position, keeping the family linear; unclosed divs still
    // render literally, exactly as before.
    let count = 2048;
    let input = "[[div]]\n".repeat(count);
    let (html, work) = render_counted(&input);
    assert!(
        ftml::work_within_linear_bound(256, 4096),
        "unclosed [[div]] x {count} used {work} work units",
    );
    assert_eq!(html.matches("[[div]]").count(), count);
}

#[test]
fn repeated_unclosed_block_heads_stay_bounded() {
    // A `[[name ` head with no `]]` anywhere after it used to rescan the
    // tail once per opener in several places: the extra-bracket link
    // probe (closer search, label scan, footnote scan), the block-pairs
    // head-extent scan, the inline-marker head-end scan, and, for a known
    // name like `math`, argument collection stepping to InputEnd. Each
    // scan is now answered from a monotone cache or a one-pass table, so
    // counted work stays linear; the heads still render literally.
    for unit in ["[[x ", "[[math ", "[[aaaaaaaaaaaaaaaaaaaa", "[[aa", "[[a"] {
        let count = 2048;
        let input = unit.repeat(count);
        let (html, work) = render_counted(&input);
        assert!(
            ftml::work_within_linear_bound(256, 4096),
            "{unit:?} x {count} used {work} work units",
        );
        assert_eq!(html.matches(unit.trim_end()).count(), count, "{unit:?}");
    }
    // Heads whose argument scan carries a comment, a quote, or an iftags
    // segment take the plain head-extent scan; its InputEnd absence proof
    // keeps repeated unclosed heads linear in counted work as well.
    for unit in ["[[math [!--c--] ", "[[math \"q\" ", "[[math [[iftags +t]] "] {
        let count = 2048;
        let input = unit.repeat(count);
        let (_html, work) = render_counted(&input);
        assert!(
            ftml::work_within_linear_bound(256, 4096),
            "{unit:?} x {count} used {work} work units",
        );
    }
}

#[test]
fn unclosed_body_blocks_render_literally_without_closers() {
    for input in [
        "[[note]]\nx",
        "[[html]]\nx",
        "[[math]]\nx",
        "[[footnote]]x",
        "[[collapsible]]\nx",
        "[[div]]\nx",
        "[[bibliography]]\nx",
        "[[raw]]\nx",
        "[[code]]\nx",
        "[[tabview]]\n[[tab a]]x",
        "[[ul]][[li]]x",
        "[[quote]]\nx",
    ] {
        let (html, work) = render_counted(input);
        assert!(
            ftml::work_within_linear_bound(256, 4096),
            "{input:?} used {work} work units"
        );
        let head = &input[..input.find("]]").unwrap() + 2];
        assert!(
            html.contains(head),
            "{input:?} should render literally, got {html:?}",
        );
    }
}

#[test]
fn closed_body_blocks_are_unchanged() {
    // The unclosed-body preflight must never fire for a body that really
    // closes: these all formed blocks before the fix.
    let cases = [
        "[[note]]\nx\n[[/note]]",
        "[[div]]\nx\n[[/div]]",
        "[[collapsible show=\"+\" hide=\"-\"]]\nx\n[[/collapsible]]",
        "[[tabview]]\n[[tab a]]x[[/tab]]\n[[/tabview]]",
    ];
    for input in cases {
        let opener = &input[..input.find("]]").unwrap() + 2];
        let (html, work) = render_counted(input);
        assert!(
            ftml::work_within_linear_bound(256, 4096),
            "{input:?} used {work} work units"
        );
        assert!(
            !html.contains(opener),
            "{input:?} should have formed a block, got {html:?}",
        );
    }
}

#[test]
fn iftags_gate_pairing_stays_linear_in_gate_count() {
    // Pairing a gate body used to materialize the ordered set of reachable
    // end heads at every token of the body window, then pair it again per
    // nested gate head: cubic in the gate count. Closed gates, inline gates
    // and mixed iftags/ifcategory crossings were all affected (16 KB took
    // 6.6-8.1 s in release builds before the fix).
    let families = [
        (
            "iftags_closed_true",
            "[[iftags -x]]\nshown\n[[/iftags]]\n",
            "shown",
        ),
        ("iftags_inline", "a[[iftags +x]]b[[/iftags]]c ", ""),
        (
            "if_mixed_cross",
            "[[iftags +x]]\n[[ifcategory y]]\n[[/iftags]]\n[[/ifcategory]]\n",
            "",
        ),
    ];
    for (name, unit, visible) in families {
        for count in [512usize, 1024] {
            let input = unit.repeat(count);
            let (html, work) = render_counted(&input);
            assert!(
                ftml::work_within_linear_bound(256, 4096),
                "{name} x {count} ({} bytes) used {work} work units",
                input.len(),
            );
            if !visible.is_empty() {
                assert!(
                    html.contains(visible),
                    "{name} x {count} no longer renders its kept body",
                );
            }
        }
    }
}

#[test]
fn nested_iftags_gates_keep_their_balanced_end_head() {
    // Gate bodies still pair with the end head that balances their nesting:
    // the outer body keeps the content after a nested gate closes, so both
    // gates render their bodies and nothing leaks past the final end head.
    let input = "[[iftags -x]]outer[[iftags -y]]inner[[/iftags]]tail[[/iftags]]";
    let (html, work) = render_counted(input);
    assert!(
        ftml::work_within_linear_bound(256, 4096),
        "used {work} work units"
    );
    assert!(html.contains("outer"), "{html:?}");
    assert!(
        html.contains("tail"),
        "outer body must continue after the nested gate: {html:?}",
    );

    // An unclosed nested gate leaves the body with the last end head it can
    // reach (gate transparency).
    for input in [
        "[[iftags -x]]outer[[iftags -y]]inner[[/iftags]]",
        "[[iftags -x]]outer[[iftags -y]]inner",
        "[[iftags -x]]outer",
    ] {
        let (html, work) = render_counted(input);
        assert!(
            ftml::work_within_linear_bound(256, 4096),
            "{input:?} used {work} work units"
        );
        assert!(
            html.contains("outer"),
            "{input:?} should render literally or as a kept body: {html:?}",
        );
    }
}

#[test]
fn bracket_run_repair_probes_stay_bounded() {
    // A run of `[` lexes as alternating `[` + `[[[` tokens, so the
    // bracket-run re-split repair probes thousands of candidate pairs. Each
    // probe used to build a parser (whole-document block-pair scan) and
    // step from the start of the document, then walk the rest of the
    // document for a block-head terminator; the link rules walked the same
    // unclosed tail once per bracket token as well. Nothing in the run can
    // end a block head, so those probes can only fail and are now skipped.
    // The run must still render literally.
    for (unit, count) in [("[", 16384usize), ("[[", 8192)] {
        let input = unit.repeat(count);
        let (html, work) = render_counted(&input);
        assert!(
            ftml::work_within_linear_bound(256, 4096),
            "{unit:?} x {count} used {work} work units",
        );
        assert_eq!(
            html.matches('[').count(),
            count * unit.len(),
            "{unit:?} x {count} no longer renders literally",
        );
    }
}

#[test]
fn comment_unclosed_link_probe_stays_bounded() {
    // `[!--` without a `--]` closer is not a comment token, so every `[`
    // starts a single-link attempt whose raw-span probe walked the rest of
    // the document before giving up: quadratic in the opener count. With
    // no `@` left the probe is now certain to return `false` and is
    // skipped. The run must still render its brackets literally.
    let unit = "[!-- a ";
    let count = 32768usize;
    let input = unit.repeat(count);
    let (html, work) = render_counted(&input);
    assert!(
        ftml::work_within_linear_bound(256, 4096),
        "{unit:?} x {count} used {work} work units",
    );
    assert_eq!(
        html.matches('[').count(),
        count,
        "{unit:?} x {count} no longer renders its brackets literally",
    );
}

#[test]
fn link_target_fast_paths_keep_links_and_raw_spans() {
    // The end-of-input fast paths must not change real links, comment
    // elision inside a target, or raw spans (the raw opener keeps the full
    // probe walk).
    for (input, expected) in [
        (
            "[https://example.com label]",
            r#"href="https://example.com""#,
        ),
        (
            "[[[https://example.com|label]]]",
            r#"href="https://example.com""#,
        ),
        (
            "[https://example.com[!--c--] label]",
            r#"href="https://example.com""#,
        ),
        ("@@raw@@", "white-space: pre-wrap"),
        (
            "@@raw@@ [https://example.com label]",
            r#"href="https://example.com""#,
        ),
    ] {
        let (html, work) = render_counted(input);
        assert!(
            ftml::work_within_linear_bound(256, 4096),
            "{input:?} used {work} work units",
        );
        assert!(html.contains(expected), "{input:?} rendered {html:?}");
    }
}

#[test]
fn bracket_run_repair_positive_controls_are_unchanged() {
    // A closed block, and the two live-Wikidot readings the repair exists
    // for: a comment-seamed head and an iftags-seamed head. These must
    // still commit, not fall back to literal text.
    let (html, work) = render_counted("[[div]]\nx\n[[/div]]");
    assert!(
        ftml::work_within_linear_bound(256, 4096),
        "closed div used {work} work units",
    );
    assert!(html.contains("<div>"), "closed div did not form: {html:?}");
    for (input, expected) in [
        ("[[[!--x--]div]]\nx\n[[/div]]", "<div><p>x</p></div>"),
        (
            "[[[[iftags -zzz]][[/iftags]]span class=\"c\"]]x[[/span]]",
            "<span class=\"c\">x</span>",
        ),
    ] {
        let (html, work) = render_counted(input);
        assert!(
            ftml::work_within_linear_bound(256, 4096),
            "{input:?} used {work} work units",
        );
        assert!(
            html.contains(expected),
            "{input:?} no longer forms its block: {html:?}",
        );
    }
}

#[test]
fn unclosed_anchor_label_scans_stay_bounded() {
    // Each `[# name ` opener with no closing `]` used to walk the rest of
    // the token stream and then fail there, once per opener: quadratic in
    // the opener count. The failed attempts still render literally.
    for count in [4096usize, 8192, 16384] {
        let input = "[# x ".repeat(count);
        let (html, work) = render_counted(&input);
        assert!(
            ftml::work_within_linear_bound(256, 4096),
            "{count} unclosed anchor openers used {work} work units",
        );
        assert!(
            html.contains("[# x "),
            "{count} unclosed anchor openers should render literally: {html:.80}",
        );
    }
}

#[test]
fn anchor_labels_that_close_still_form_anchors() {
    // Positive control for the anchor-label fast path: a label that really
    // closes must still be collected, including a long one.
    let (html, work) = render_counted("[#name Label]");
    assert!(ftml::work_within_linear_bound(256, 4096), "{work:?}");
    assert_eq!(html, r##"<p><a href="#name">Label</a></p>"##);

    let long = format!("[#name {}]", "x ".repeat(4096));
    let (html, work) = render_counted(&long);
    assert!(
        ftml::work_within_linear_bound(256, 4096),
        "long closed anchor label used {work} work units",
    );
    assert!(html.contains(r##"href="#name""##), "{html:.80}");
    assert!(html.ends_with("x</a></p>"), "{html:.80}");

    // No label and no closer: `[#` keeps rendering literally.
    let (html, _) = render_counted("[#");
    assert_eq!(html, "<p>[#</p>");
}

#[test]
fn dense_anchor_email_placeholder_counts_stay_bounded() {
    for count in [512usize, 1024] {
        let input = format!(
            "{}\n\n[reader@example.org [[$w$]]]\n\n[reader@example.org [[$x$]]]",
            "[[a]]x[[/a]]".repeat(count),
        );
        let (html, work) = render_counted(&input);
        assert!(
            ftml::work_within_linear_bound(64, 4096),
            "{count} anchor pairs used {work} work units",
        );
        assert_eq!(html.matches("href=\"\"").count(), count);
    }
}

#[test]
fn div_line_scans_stay_linear_in_opener_count() {
    // Each `[[div]]` opener asks whether a `[[/div]]` starts on its physical
    // line. With no line break in the document that scan used to run to the
    // end of the input for every opener.
    for count in [512usize, 1024, 2048] {
        let input = "[[div]][[/div]]".repeat(count);
        let (_, work) = render_counted(&input);
        assert!(
            ftml::work_within_linear_bound(256, 4096),
            "{count} inline div pairs used {work} work units",
        );
    }
}

#[test]
fn unclosed_inline_marker_walls_stay_bounded() {
    // A wall of inline markers whose closer never appears used to send the
    // inline-format repair passes to the end of the sequence once per opener:
    // the strike shed-close scan, the script pair-close scan and the
    // monospace link-close scan were quadratic in the opener count.
    let cases = [
        ("--a ", 4096),
        ("--] ", 4096),
        (",,a ", 4096),
        ("{", 4096),
        ("{{", 2048),
    ];
    for (unit, count) in cases {
        let input = unit.repeat(count);
        let (html, work) = render_counted(&input);
        assert!(
            ftml::work_within_linear_bound(256, 4096),
            "{unit:?} x {count} used {work} work units",
        );
        assert!(!html.is_empty(), "{unit:?} x {count} rendered nothing");
    }
}

#[test]
fn nested_monospace_brace_walls_stay_bounded() {
    // A monospace container holding a wall of brace openers and closers used
    // to rescan the whole child prefix for a link once per candidate closer.
    for count in [1024usize, 2048, 4096] {
        let input = format!("{}x\n{}", "{{".repeat(count), "}}".repeat(count));
        let (html, work) = render_counted(&input);
        assert!(
            ftml::work_within_linear_bound(256, 4096),
            "{count} brace pairs used {work} work units",
        );
        assert!(
            html.contains("<tt>"),
            "{count} brace pairs no longer form monospace: {html:?}",
        );
    }
}

#[test]
fn closed_inline_markers_are_unchanged() {
    // Positive controls for the linearized repair scans: closed markers must
    // still pair into the same elements.
    let cases = [
        ("--struck--", "line-through"),
        (",,subscript,,", "<sub>"),
        ("^^superscript^^", "<sup>"),
        ("{{monospace}}", "<tt>"),
        ("**--bold strike--**", "<strong>"),
    ];
    for (input, expected) in cases {
        let (html, work) = render_counted(input);
        assert!(
            ftml::work_within_linear_bound(256, 4096),
            "{input:?} used {work} work units"
        );
        assert!(
            html.contains(expected),
            "{input:?} should render {expected:?}, got {html:?}",
        );
    }
}

#[test]
fn unmatched_inline_openers_do_not_rescan_the_document() {
    // Every `{{` opener asks the delimiter preflight whether a `}}` is
    // reachable, and every `[[$` opener asks the Wikidot math collector for
    // its `$]]` closer. With no closer in the document each scan used to walk
    // to the end of the input once per opener: quadratic in the opener count.
    // `parsing/parser/closer_scan.rs` memoizes the proven absence, so the
    // document is only scanned once. The unit test next to that memo asserts
    // the token-visit count directly; this one guards the whole pipeline.
    for (unit, opener) in [("{", "{"), ("[[$ a ", "[[$")] {
        for count in [4096usize, 8192] {
            let input = unit.repeat(count);
            let (html, work) = render_counted(&input);
            assert!(
                ftml::work_within_linear_bound(256, 4096),
                "{unit:?} x {count} used {work} work units",
            );
            assert_eq!(
                html.matches(opener).count(),
                count,
                "{unit:?} x {count} no longer renders literally",
            );
        }
    }
}

#[test]
fn closed_inline_delimiters_and_math_render_unchanged() {
    // Positive controls for the memo: a reachable closer must still take the
    // real walk and still render (shapes pinned by test/monospace* and
    // test/math/inline).
    let cases = [
        ("{{x}}", "<p><tt>x</tt></p>"),
        (
            "before {{   a  **b**  c   }} after",
            "<p>before <tt>a <strong>b</strong> c</tt> after</p>",
        ),
        ("{{x}}}}tail", "<p><tt>x}}</tt>tail</p>"),
        (
            "Apple [[$ a^2 $]] Banana",
            "<p>Apple <span class=\"math-inline\">$a^2$</span> Banana</p>",
        ),
        (
            "[[$ x $]]{{y}}",
            "<p><span class=\"math-inline\">$x$</span><tt>y</tt></p>",
        ),
    ];
    for (input, expected) in cases {
        let (html, work) = render_counted(input);
        assert!(
            ftml::work_within_linear_bound(256, 4096),
            "{input:?} used {work} work units"
        );
        assert_eq!(html, expected, "{input:?}");
    }
}

#[test]
fn triple_link_runs_keep_the_local_link_scan_linear() {
    // Every `[` candidate that does not open a `[[` block asked for the end of
    // its physical line by scanning the rest of the document for a newline.
    // A single-line document has none, so that scan ran to end-of-input once
    // per candidate: quadratic in the number of triple links. Typography
    // output (and therefore the rendered HTML) must stay unchanged.
    for count in [4096usize, 8192, 16384] {
        let input = "[[[x]]] ".repeat(count);
        let (html, work) = render_counted(&input);
        assert!(
            ftml::work_within_linear_bound(256, 4096),
            "{count} triple links used {work} work units",
        );
        assert!(
            html.matches("href=\"/x\"").count() >= count / 2,
            "{count} triple links no longer render as links",
        );
    }

    // A document that does contain a `[/` still takes the scan (the
    // document-level necessary-condition gate cannot skip it), so the carried
    // line-end cursor has to keep this shape linear too.
    for count in [4096usize, 8192, 16384] {
        let input = "[//a] ".repeat(count);
        let (_, work) = render_counted(&input);
        assert!(
            ftml::work_within_linear_bound(256, 4096),
            "{count} local-link candidates used {work} work units",
        );
    }
}

#[test]
fn triple_links_still_render_as_links() {
    let (html, work) = render_counted("[[[x]]] [[[some-page|Label]]]");
    assert!(
        ftml::work_within_linear_bound(256, 4096),
        "used {work} work units"
    );
    assert!(
        html.contains("href=\"/x\""),
        "triple link target lost, got {html:?}",
    );
    assert!(
        html.contains(">Label</a>"),
        "triple link label lost, got {html:?}",
    );
}

const CROSSED_LIST_COLLAPSIBLE_SOURCE: &str = r####"[[collapsible show="+ŉ" #FF0000𐐀𐐀
> [[collapsible show="+ŉ" #FF0000𐐀𐐀
> [[collapsible show="+ŉ" #FF0000𐐀𐐀
> [[collapsible show="+ŉ" #FF0000𐐀]
> [[collapsiblKe show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show> > > > > ="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]�]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible show="+ŉ" #FF0000]]
> [[collapsible sh# [[ol]][[/ul]]* [[/ul]][[/li]]# # [[ol]] * 



[[ul]][[/ul]][[ol]][[li]]* [[/li]][[/ul]][[/ol]]

[[ol]][[/ul]][[/ol]]# * [[/ol]][[/ul]][[ul]][[ol]][[/li]]

  # [[/ul]]  # [[li]]* [[ul]][[li]][[/ul]]# [[/ul]]  # [[ol]][[ol]]  # [[/li]][[/li]][[/ul]][[/ul]][[ul]] * 

[[li]][[/li]][[ol]][[/li]][[/ul]][[ol]][[ul]][[/li]][[ul]][[/ul]][[/ul]][[/ul]]

[[ul]][[/ul]][[ul]][[ul]]* [[ol]]# [[/ol]][[/ul]]  #   # [[/li]] * [[/ol]]  #   # *   #   #  * [[ol]][[ol]][[/ol]]

* *  * [[ul]]



* [[ul]][[/ul]] * [[ol]]# 

[[/li]]  # 

[[li]]#   # [[ol]]# * [[/ul]] *  *   # [[/ul]]# * [[/ul]][[/li]]



# * 



# [[li]][[ul]]# * # [[li]][[li]]  # * [[ol]][[ol]][[ol]]  # [[ol]][[ul]]*   # #  * [[/li]][[ol]][[ol]][[/ol]]

*   # [[/li]]#   # [[li]][[ul]]#   # [[ol]] * [[ol]][[/ol]]  # [[/ol]]* 



# # [[li]][[li]][[ul]][[/li]]* [[ul]] *   #   # [[ul]]  # [[li]] * [[li]]*   # [[/ul]][[/ul]]

[[/ul]] * [[ul]][[/ul
[[/ol]] * [[ul]]  # [[ul]]  # * [[li]]# * # [[/ul]]# [[/ul]][[/ul]]

[[ul]][[/ul]] *   # [[li]]  # 

[[ol]][[/ul]][[ol]][[ul]]  # [[ul]]

l]][[ul]]  # [[/li]]* [[/ol]]* [[/ul]][[ul]]# [[/ul]] * 

[[ul]][[/li]][[/ol]]# [[ul]][[/ol]][[/li]][[/ul]]

#   #   # 

[[li]][[ol]][[/ol]]* [[/li]] * [[/ol]][[/li]][[/li]] * [[ol]][[/ol]]# [[ol]][[/ul]]*   # 

[[ol]]* [[ol]][[ul]][[/li]][[/ol]][[/ul]][[ul]][[/ol]]  # [[/ol]][[/ul]][[ul]][[/ul]][[li]][[/ol]][[li]]* [[ul]][[/ol]][[ol]]* [[/ol]][[/ol]][[ul]][[li]][[/ul]][[li]][[li]][[/ol]]* [[/ul]][[li]][[li]][[/li]][[/ol]][[/ol]][[/li]][[ol]]  # [[/ol]][[ul]]#  * [[/ol]][[ol]][[/ol]]#  * 

  # [[li]]  # [[/ol]]  # [[/li]]



[[ul]] * [[/li]][[ul]][[/ol]]# [[/ol]][[ul]][[/ol]][[/ol]][[li]][[ul]]# #  * [[ol]]

[[ol]][[ul]]  # [[ol]] * [[ol]][[/ol]]# [[ol]][[/li]][[ul]]  # [[li]][[/ul]]  # [[/ul]][[/li]][[ul]]  # #  * [[li]][[/ul]]

# [[/ol]]# [[/ul]]  #   # [[ol]][[li]][[ul]][[ol]][[ol]]  # [[ul]][[/ol]][[/ol]]

[[li]][[/ol]][[ul]]

[[ul]]

[[/ol]]*  *  * # 

 * [[ul]]*   # #   # [[ul]][[li]][[ol]]

[[li]][[/ul]]  #  *   # [[/ol]][[ul]]

[[/li]]# 



[[/ol]]# [[/ul]][[/ul]]# *  * * * [[/ol]]

*  * [[/ul]]*  *  * [[ul]]

[[/li]][[/ul]][[ul]]#  * [[/ul]]  # # [[/ol]][[li]]#   #   # [[/ol]][[ol]][[li]][[/ol]][[ul]][[li]][[/li]][[/li]]# [[/ol]]

 * [[/li]][[li]][[/ul]][[/li]][[ol]]#  * [[/ul]]#   # [[/li]]* # 

* [[/ul]][[ul]][[/ol]]# * 

[[/ol]][[/li]][[ul]][[/ol]]#  * 

 * [[ol]][[/ul]]

[[ul]][[/ol]][[/ul]] * [[ol]]# # [[ul]][[/li]][[li]]  # *  * [[ul]][[/li]] * [[ol]][[li]] *  *   #  * [[li]][[ul]]# [[/ul]][[ul]][[li]]  # * 



[[ol]]# [[/ol]][[/ul]][[/ul]] * [[/li]]  # * [[ol]]  # * * [[li]][[/li]][[/li]][[/ul]][[ol]] * 

[[ul]] * # [[ul]][[/li]] * [[li]]* [[/li]][[li]]* * # [[/ul]][[/li]][[/li]]  # [[ol]]

[[li]]

 * * [[ol]][[/ol]][[/ul]]

[[/ol]][[/ol]][[ol]]# [[ol]]* 



[[ul]]* [[li]]# [[li]][[/ul]][[/ol]] * [[ul]][[ol]][[ol]][[/li]][[li]][[/ul]]

[[/li]] * # # [[/ul]]* #  * 

[[ol]][[ol]]  # # 

[[ol]]  # [[/ul]] * [[/ul]]

[[ul]][[/ul]][[/li]]  # 

[[ol]]  #   # 

[[ol]][[li]]* [[/ul]]  # [[li]][[li]][[ul]]

[[ol]][[/ul]][[/ol]]  # [[/li]]  # *   #   # [[li]][[ul]][[ul]]#   #  * * [[/ol]]# [[/ol]][[ul]] * [[/ol]]

# [[li]][[/ul]][[li]][[/ul]][[/li]][[li]][[ul]]

  # [[ul]]#  *   # [[/ol]]  # # [[ul]][[/ol]] *   # [[/ol]][[/li]]* [[ul]][[li]][[/ul]][[li]]

[[/ul]] * [[/ul]][[/li]]* [[/ul]]  # [[ul]][[li]] * [[/ul]]

[[ol]] * [[li]][[li]][[li]][[ol]][[ol]][[li]][[/ol]]

[[ol]][[ol]][[/ol]]# #   # [[/ul]][[/ol]][[/li]]  # 

[[/ol]]# [[li]]# [[ul]][[/ul]]*  *  *   # # [[/ol]][[ul]][[/ol]][[li]]* [[/ul]] *  *   # # [[/li]][[/ol]]

#   # [[/ol]]

[[ul]] * [[/ul]][[li]]# [[ol]][[ul]]* [[ol]][[ul]][[/ul]] *  *  * # [[ul]][[/ol]]*   # [[/ul]][[ol]]  # [[ol]]  # 

[[/li]][[li]] * # #   # [[ol]] * [[/li]]# [[/ul]][[/ul]]# # [[ol]][[ul]][[/li]]*  * [[/ul]][[ol]][[/ol]]  # * # [[li]]  # [[/ul]] *  * [[/ol]]  # [[/li]][[ol]]* [[/li]][[/ul]]*  * * [[/ul]][[ol]][[/ol]][[ol]] * [[ul]] * [[li]]# [[ul]][[/li]][[ol]][[/ul]][[ul]]* [[/li]]

  # [[/li]][[li]][[li]][[ul]]

[[/ol]][[/ul]][[/ol]][[/ol]] * # * # [[/li]][[/ol]] * [[li]]# * [[ul]][[ol]]* [[/ol]]  # [[ol]][[/ul]][[/ol]][[/li]][[ol]]#  * # [[/li]]

[[/li]][[/ul]]* [[ul]]

[[/li]][[ol]][[li]]* 

# [[/ul]][[/ul]][[ul]][[/ol]][[li]]  # [[li]][[li]][[/ul]][[ol]][[/ol]]# [[/li]]

[[li]][[ol]][[/ul]]* [[ul]][[li]][[li]][[li]][[li]][[/li]][[ol]][[ol]]# [[ol]][[ul]][[ol]]  # * *   # [[ol]]  # [[li]][[/ul]]# [[/ul]][[/li]]* 

[[ol]]# [[ul]][[/li]][[ul]][[li]][[ul]]  # [[li]][[ol]] *  * * [[/li]]*  *   # # * [[li]]

[[/ol]][[/ul]][[li]][[/li]]# * [[/ul]]  # 

[[/ul]]* [[ol]]# *  * [[/ol]][[/ul]][[/ul]]  # [[ul]]# [[ul]]  # # [[ol]]

[[/ul]]* [[li]][[ul]][[li]][[/ol]][[ol]] * [[/ul]][[li]][[ul]][[/li]]  # *  * [[li]][[/ol]][[ul]][[/ol]][[/ol]][[/ul]][[/li]] * [[li]] * [[ul]]

[[li]]# # [[ol]]  # [[/li]][[/ol]]* [[ol]][[li]] * 

[[/ul]][[/ul]][[li]] * [[/ol]]# 

[[/ol]][[li]][[/li]][[/ol]][[/li]]# [[ol]]# [[/ul]][[ol]]#   # [[li]]# * [[ol]][[/ul]] * [[li]][[ul]]* [[/ol]]

[[/li]][[/li]] *  * 

[[/ol]]

[[ol]][[ul]][[li]][[/li]]# * [[/li]] * [[li]][[/ol]][[li]][[/ul]]  # * [[/ul]]

[[li]]# *   # [[ol]][[/ul]] * * [[/li]]

[[/ol]]  # # 

  # [[ul]][[/ol]]*  * * # [[/ul]]# * * [[/ol]][[li]][[li]][[/li]][[ol]][[/li]][[/li]][[ol]][[li]][[ul]][[/ul]]#  * [[li]][[/li]]* [[/li]][[li]]  # [[/ul]] * 

[[/ol]][[ol]]  # [[/ol]]  # [[li]][[ol]][[/ol]] * 

  # * [[OL]][[UL]] * [[/LI]]

[[LI]]  # [[/OL]][[/UL]]

[[/OL]]* [[/UL]]# [[LI]][[OL]]* [[LI]] * [[OL]][[/LI]][[LI]][[UL]]# 

[[/OL]]

  #  *  * [[OL]]#  * #  *  * # [[LI]][[UL]]

* [[/LI]][[/LI]][[/LI]]  # *  * [[/OL]]

[[UL]][[UL]]# * [[/UL]][[UL]][[/LI]][[/UL]][[/LI]]#  * [[UL]]  # [[OL]]# [[OL]][[UL]]

  # [[LI]] * 

# [[OL]][[/UL]]  # [[LI]][[/UL]][[/UL]][[/LI]]* 

[[/OL]][[/LI]]  # [[LI]][[OL]][[OL]] * [[/OL]][[/UL]][[/OL]][[/LI]] * [[UL]]* * [[/UL]]# * 

* [[UL]]

[[OL]][[/UL]][[/OL]] * [[UL]]*  *   # * # [[/LI]][[UL]][[/LI]]* [[/UL]]* 

[[/OL]][[/LI]][[UL]][[OL]][[OL]][[OL]][[LI]]

 * 

[[LI]] * # [[UL]][[LI]][[/UL]]# [[/UL]]* [[UL]][[OL]]  #   # #   # [[LI]]* 

[[/LI]]  # [[UL]]* [[LI]]* [[/OL]] * [[LI]]  # [[/LI]][[LI]][[UL]][[/UL]]

[[OL]]* [[LI]][[OL]]* [[/OL]][[/UL]] * * # [[/OL]][[/UL]]* 

#   #   # [[/OL]][[/UL]][[/OL]]

[[/OL]][[/UL]] *  *   #  * [[/UL]]

[[OL]]* 



[[UL]] *  *   # [[/LI]]  # # # 

[[/OL]]# * * [[OL]]  #  *   #   # 

[[LI]] * [[OL]][[LI]][[LI]][[OL]]

[[/UL]]# [[/LI]][[LI]][[/LI]][[UL]][[UL]]* [[LI]] * [[/UL]] * [[OL]][[UL]][[UL]][[LI]][[LI]][[OL]][[OL]][[UL]][[/LI]]# [[/LI]][[/OL]]# [[/OL]][[/UL]]  # [[LI]]  # [[OL]]  #   #   # [[LI]][[LI]][[UL]]# [[OL]]* [[/UL]][[/LI]]

[[/UL]]

[[/OL]]* # 

  # [[LI]][[LI]]* [[LI]][[/UL]][[/UL]]* * [[/OL]]# [[/LI]][[/UL]][[/OL]][[/OL]]*  * [[/OL]][[/OL]]# [[LI]][[UL]][[/UL]][[OL]]# [[UL]][[/LI]][[OL]]  # [[/UL]][[OL]] * [[/OL]][[UL]]* [[OL]][[OL]][[OL]]

[[UL]]#   # [[/OL]][[LI]]  # [[/LI]][[UL]]

  # [[OL]][[UL]][[/UL]]* 

[[/LI]][[UL]][[/UL]][[/OL]][[/LI]]# [[/LI]]* [[UL]]  # [[OL]][[OL]]# [[OL]]  # [[/UL]]

[[/LI]] * * #  * # [[/UL]][[/OL]][[UL]]#  * # [[/UL]][[/LI]]*  * * 

[[/LI]][[/UL]][[/UL]][[LI]]

[[LI]] * # [[OL]]  # 

[[/LI]][[LI]][[LI]][[UL]][[/LI]]*  * [[OL]][[LI]][[LI]]  # [[LI]][[/UL]][[UL]][[OL]]  # * [[OL]] * [[/OL]]# [[LI]]

[[OL]]  # [[UL]][[/OL]]  # 

[[/UL]]# [[LI]][[UL]]*  *   #   # [[/OL]][[OL]][[/LI]]  #   # [[LI]][[/OL]][[LI]][[/OL]]# [[OL]][[LI]][[/LI]][[LI]]

[[OL]]# # # [[/LI]]* [[/OL]][[OL]][[/LI]][[/UL]]*   # [[/OL]][[/UL]]

 * 

[[/UL]] * [[/LI]][[OL]]*  * [[LI]][[OL]][[LI]] * # [[/UL]][[UL]]

# [[UL]][[/LI]][[UL]][[/OL]] * # [[UL]][[OL]]

* [[UL]][[/OL]]  # [[UL]]

[[/LI]]* [[OL]][[/LI]][[UL]][[LI]]#   # # # [[OL]] * [[/OL]][[/OL]][[/OL]]  #   # [[/OL]][[UL]]* [[OL]][[/LI]]# [[/LI]]* * [[/UL]][[/OL]][[/OL]][[UL]] * * # [[/OL]]  # * [[LI]][[/UL]]

[[OL]]#  * [[/LI]]

[[/UL]]  # [[/LI]][[UL]]

[[LI]][[UL]]# [[LI]]*  *  * * [[/OL]]

[[LI]]  # [[/UL]][[UL]]# [[OL]][[OL]][[UL]]# # [[UL]]

  # 

[[/OL]][[/LI]]



[[OL]][[LI]][[/OL]][[OL]][[OL]][[/UL]][[OL]]  # [[OL]] * [[OL]][[/OL]][[OL]][[OL]][[/LI]] *  * [[LI]][[/LI]]# * 

[[/LI]][[LI]][[/UL]][[UL]]*  * [[/OL]][[UL]][[/LI]]# [[LI]]

  # # 

[[/LI]]* [[UL]][[/UL]][[LI]]

* [[OL]]



[[UL]][[/OL]][[/LI]][[OL]] *  * [[OL]][[LI]][[OL]]  # *  * * [[/OL]]  # [[/LI]]  # [[/LI]][[OL]][[/UL]]  # [[LI]] * # [[/OL]][[UL]][[OL]] * *   # [[LI]]

#   # [[UL]][[UL]]# [[UL]] *  *   # [[UL]][[/OL]]* [[/LI]][[/OL]] * [[/LI]]"####;

#[test]
fn crossed_list_collapsible_prefix_stays_bounded() {
    let source = CROSSED_LIST_COLLAPSIBLE_SOURCE;
    let (_html, work) = render_counted(source);
    assert!(
        ftml::work_within_linear_bound(256, 4096),
        "crossed list/collapsible prefix used {work} work units",
    );
}

#[test]
fn crossed_list_soup_scales_linearly() {
    // The list-marker soup after the collapsible prefix used to scale
    // super-linearly: list heads sit at many different body-end
    // boundary depths, and the closer-scan memo was keyed by that
    // depth, so heads whose effective stopping boundary was identical
    // still each re-scanned the tail. The memo is now keyed by the
    // effective stop signature, and the soup's counted work per byte
    // stays flat as it repeats (about 13 units/byte at x4, versus
    // about 73 before).
    let source = CROSSED_LIST_COLLAPSIBLE_SOURCE;
    let soup = &source[source.find("[[li]]").expect("soup start")..];
    let input = soup.repeat(4);
    let (_html, work) = render_counted(&input);
    assert!(
        ftml::work_within_linear_bound(32, 4096),
        "crossed list soup x4 used {work} work units",
    );
}

#[test]
fn crossed_list_openers_with_mismatched_closers_stay_bounded() {
    // Each `[[ul]]` opener whose only closer is a mismatched `[[/ol]]`
    // used to re-walk the remaining single line during the headless
    // region scan of its body gather, and list heads inside an
    // enclosing collapsible each re-counted the remaining list closers
    // with a fresh tail scan: both quadratic in the pair count.
    for count in [512usize, 1024] {
        let input = "[[ul]][[/ol]]".repeat(count);
        let (_html, work) = render_counted(&input);
        assert!(
            ftml::work_within_linear_bound(256, 4096),
            "crossed pairs x {count} used {work} work units",
        );
        let enclosed = format!("[[collapsible show=\"+x\"]]\n{input}");
        let (_html, work) = render_counted(&enclosed);
        assert!(
            ftml::work_within_linear_bound(256, 4096),
            "enclosed crossed pairs x {count} used {work} work units",
        );
    }
}

#[test]
fn unclosed_anchor_head_walls_keep_the_head_scan_linear() {
    // Every `[#` head looked up the closing `]` (falling back to
    // end-of-document) and the whitespace-or-`]` delimiter by rescanning the
    // document tail, while the scan cursor only moved to the delimiter it had
    // just found. A wall of `"[# x "` has no `]` at all, so preprocess was
    // quadratic; the emitted ranges (including the `text.len()` fallback)
    // must stay identical.
    for count in [4096usize, 8192, 16384] {
        let input = "[# x ".repeat(count);
        let (html, work) = render_counted(&input);
        assert!(
            ftml::work_within_linear_bound(256, 4096),
            "{count} unclosed anchor heads used {work} work units",
        );
        assert!(
            !html.is_empty(),
            "{count} unclosed anchor heads rendered nothing",
        );
    }

    // A closed `[#` head also takes the scan; keep that shape bounded too.
    for count in [2048usize, 4096, 8192] {
        let input = "[# page 1 2] ".repeat(count);
        let (_, work) = render_counted(&input);
        assert!(
            ftml::work_within_linear_bound(256, 4096),
            "{count} closed anchor heads used {work} work units",
        );
    }
}

fn render_for_layout(input: &str, layout: Layout) -> String {
    let page_info = page_info();
    let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
    let mut text = input.to_owned();
    ftml::preprocess_for_layout(&mut text, layout);
    let tokens = ftml::tokenize(&text);
    let (tree, _errors) = ftml::parse(&tokens, &page_info, &settings).into();
    HtmlRender.render(&tree, &page_info, &settings).body
}

#[test]
fn redteam_interleaved_unclosed_inline_markers_stay_bounded() {
    let input = "**a//b__c--d^^e,,f{{g".repeat(2000);
    for layout in [Layout::Wikidot, Layout::Wikijump] {
        let start = std::time::Instant::now();
        let html = render_for_layout(&input, layout);
        let elapsed = start.elapsed();
        assert!(
            !html.is_empty(),
            "{layout:?} produced empty html for interleaved markers",
        );
        assert!(
            elapsed < std::time::Duration::from_secs(3),
            "{layout:?} interleaved unclosed markers took {elapsed:?}",
        );
    }
}

#[test]
fn redteam_deep_nested_tabviews_stay_bounded() {
    let depth = 500usize;
    let input = format!(
        "{}x\n{}",
        "[[tabview]]\n[[tab a]]\n".repeat(depth),
        "[[/tab]]\n[[/tabview]]\n".repeat(depth),
    );
    for layout in [Layout::Wikidot, Layout::Wikijump] {
        let start = std::time::Instant::now();
        let html = render_for_layout(&input, layout);
        let elapsed = start.elapsed();
        assert!(
            !html.is_empty(),
            "{layout:?} produced empty html for nested tabviews",
        );
        assert!(
            elapsed < std::time::Duration::from_secs(5),
            "{layout:?} nested tabview depth {depth} took {elapsed:?}",
        );
    }
}

#[test]
fn uppercase_list_runs_stay_bounded() {
    let input = "[[UL]]\n[[LI]]x\n".repeat(512);
    let (_html, work) = render_counted(&input);
    assert!(
        ftml::work_within_linear_bound(512, 8192),
        "uppercase list run used {work} work units",
    );
}

#[test]
fn malformed_ul_opener_storm_stays_bounded() {
    let input = "[[ul]]]\n".repeat(4_000);
    let (_html, work) = render_counted(&input);
    assert!(
        ftml::work_within_linear_bound(4_000, 20_000),
        "malformed ul opener storm used {work} work units",
    );
}

#[test]
fn repeated_literal_list_heads_stay_bounded() {
    let count = 512usize;
    let input = "[[ul]]]\n".repeat(count);
    let (html, work) = render_counted(&input);
    assert!(
        ftml::work_within_linear_bound(256, 4096),
        "literal [[ul]]] x {count} used {work} work units",
    );
    assert_eq!(html.matches("[[ul]]]").count(), count);
}

#[test]
fn literal_list_head_storm_stays_bounded() {
    // Thousands of unclosed `[[ul]]` heads: the inline-marker pre-pass
    // used to rescan the whole token stream from every list head while
    // deciding whether it was a clean list barrier (and the list head
    // gates used to recount openers and closers over the full text per
    // head), which is quadratic in the head count. The markers render
    // literally, exactly as before. Boundedness is asserted on counted
    // work, not wall clock: a time bound trips under box load even when
    // the work is linear (measured 106 work units per input byte, flat
    // from 3000 to 12000 heads).
    let count = 12000usize;
    let input = "[[ul]]]\n".repeat(count);
    let (html, work) = render_counted(&input);
    assert_eq!(html.matches("[[ul]]]").count(), count);
    assert!(
        ftml::work_within_linear_bound(256, 4096),
        "literal [[ul]]] x {count} used {work} work units",
    );
}

#[test]
fn repeated_multiline_collapsibles_stay_bounded() {
    // The outer-div check for a collapsible used to rescan the whole
    // document prefix from byte 0 for every collapsible head to find
    // the enclosing div state, which is quadratic in the collapsible
    // count (and charged as work). The scan now resumes from the
    // nearest checkpoint on the same deterministic walk.
    let count = 2048usize;
    let input = "[[collapsible]]\n\n[[/collapsible]]\n".repeat(count);
    let (html, work) = render_counted(&input);
    assert!(
        ftml::work_within_linear_bound(32, 8192),
        "multiline collapsible x {count} used {work} work units",
    );
    assert!(
        !html.contains("[[collapsible]]"),
        "collapsible markers were left literal",
    );
}

#[test]
fn repeated_attribute_anchors_stay_bounded() {
    // Every `[[a href=...]]` head used to rescan the whole document
    // several times over: the numbered raw escapes and the active code
    // ranges for attribute-value encoding, plus the remaining-closer
    // count and the open-depth prefix scan for the anchor gate. All of
    // them are now computed once per parse (or answered from per-parse
    // tables), so the family is linear in the anchor count.
    let count = 2048usize;
    let input = "[[a href=\"x\"]]y[[/a]]\n".repeat(count);
    let (html, work) = render_counted(&input);
    assert!(
        ftml::work_within_linear_bound(64, 8192),
        "attribute anchor x {count} used {work} work units",
    );
    assert_eq!(html.matches("<a href=\"x\">y</a>").count(), count);
}

#[test]
fn repeated_closed_lists_stay_bounded() {
    for unit in [
        "[[ul]]\n[[li]]x[[/li]]\n[[/ul]]\n",
        "[[ul]][[li]]x[[/li]][[/ul]]\n",
        "[[ol]]\n[[li]]x[[/li]]\n[[li]]y[[/li]]\n[[/ol]]\nz\n\n",
    ] {
        let count = 1024;
        let (html, work) = render_counted(&unit.repeat(count));
        assert!(
            ftml::work_within_linear_bound(32, 4096),
            "{unit:?} x {count} used {work} work units",
        );
        let list = if unit.starts_with("[[ol") {
            "<ol>"
        } else {
            "<ul>"
        };
        assert_eq!(html.matches(list).count(), count, "{unit:?}");
    }
}

#[test]
fn repeated_triple_list_heads_with_trailing_closer_stay_bounded() {
    // A run of malformed `[[ul]]]` heads in front of a single `[[/ul]]`
    // used to rescan the whole tail for same-kind closers once per head:
    // quadratic in the head count. The heads still render literally,
    // exactly as before.
    let count = 512usize;
    let mut input = "[[ul]]]\n".repeat(count);
    input.push_str("[[/ul]]\n");
    let (html, work) = render_counted(&input);
    assert!(
        ftml::work_within_linear_bound(256, 4096),
        "triple [[ul]]] x {count} with trailing closer used {work} work units",
    );
    // The final head pairs with the trailing closer and forms a list;
    // every earlier head renders literally.
    assert_eq!(html.matches("[[ul]]]").count(), count - 1);
    assert_eq!(html.matches("<ul>").count(), 1);
}

#[test]
fn repeated_list_heads_after_closed_list_stay_bounded() {
    // After one well-formed list, the LI pairing and cross scans used to
    // be recomputed from every later list head, each walking the rest of
    // the document: quadratic in the head count. Plain and triple heads
    // alike still render literally, exactly as before.
    let prefix = "[[ul]]\n[[li]]x[[/li]]\n[[/ul]]\n";
    for unit in ["[[ul]]\n", "[[ul]]]\n"] {
        let count = 512usize;
        let mut input = String::from(prefix);
        input.push_str(&unit.repeat(count));
        let (html, work) = render_counted(&input);
        assert!(
            ftml::work_within_linear_bound(256, 4096),
            "{unit:?} x {count} after a closed list used {work} work units",
        );
        assert_eq!(html.matches("[[ul").count(), count, "{unit:?}");
        assert_eq!(html.matches("<li>x</li>").count(), 1, "{unit:?}");
    }
}

#[test]
fn repeated_unclosed_list_heads_stay_bounded() {
    // A run of `[[ul` heads with no `]]` anywhere used to re-walk the
    // whole tail inside every head parse: quadratic in the head count.
    // The heads still render literally, exactly as before.
    let count = 1024usize;
    let input = "[[ul\n".repeat(count);
    let (html, work) = render_counted(&input);
    assert!(
        ftml::work_within_linear_bound(256, 4096),
        "unclosed [[ul x {count} used {work} work units",
    );
    assert_eq!(html.matches("[[ul").count(), count);
}

#[test]
fn dead_tail_head_with_control_prefix_reuses_the_recorded_tail() {
    // The first unclosed head walk reaches the end of input over a plain
    // stretch and records the tail; the second head starts after a
    // discarded control byte, so the shortcut rebuilds its start token
    // from the control run instead of re-walking. Both heads still render
    // literally, exactly as the walk renders them.
    for input in [
        "[[ul\n\u{1} [[ul x",
        "[[ul\n\u{1}[[ul x",
        "[[ul\n[[ul \u{1}x",
    ] {
        let (html, _) = render_counted(input);
        assert_eq!(html, "<p>[[ul<br />\n[[ul x</p>", "{input:?}");
    }
}

#[test]
fn dead_tail_head_ending_in_one_control_byte_fails_the_opener() {
    // A later head whose whole remaining tail is a single discarded
    // control byte fails the opener (the per-kind opener needs something
    // after the separator), and the recorded-tail shortcut reproduces
    // that failure instead of re-walking. The heads render literally.
    let (html, _) = render_counted("[[ul\n[[ul\n\u{1}");
    assert_eq!(html, "<p>[[ul<br />\n[[ul<br /></p>");
}

#[test]
fn list_heads_inside_li_body_stay_bounded() {
    // List heads inside an open `[[li]]` body used to rescan the body
    // lines for the li gate's own-line close and deep-marker checks
    // once per head: quadratic in the head count. Both the `[[/li]]`
    // and the `[[/ul]]` must be present for the scans to engage;
    // either closer alone was always flat. The heads still render
    // exactly as before.
    let count = 2048usize;
    let mut input = String::from("[[ul]]\n[[li]]\n");
    input.push_str(&"[[ul]]\n".repeat(count));
    input.push_str("[[/li]]\n[[/ul]]\n");
    let (html, work) = render_counted(&input);
    assert!(
        ftml::work_within_linear_bound(256, 4096),
        "[[ul]] x {count} inside an li body used {work} work units",
    );
    // The last head forms the nested list; every earlier head renders
    // literally inside it.
    assert_eq!(html.matches("[[ul]]").count(), count - 1);
    assert_eq!(html.matches("<ul>").count(), 2);
}

#[test]
fn nested_lists_inside_li_body_stay_bounded() {
    // Well-formed nested lists inside an open `[[li]]` body hit the
    // same per-head li gate rescans as bare heads, at roughly triple
    // the rate. The nested lists still form, exactly as before.
    let count = 2048usize;
    let unit = "[[ul]]\n[[li]]x[[/li]]\n[[/ul]]\n";
    let mut input = String::from("[[ul]]\n[[li]]\n");
    input.push_str(&unit.repeat(count));
    input.push_str("[[/li]]\n[[/ul]]\n");
    let (html, work) = render_counted(&input);
    assert!(
        ftml::work_within_linear_bound(256, 4096),
        "nested lists x {count} inside an li body used {work} work units",
    );
    assert_eq!(html.matches("<li>x</li>").count(), count);
    assert_eq!(html.matches("<ul>").count(), count + 1);
}

#[test]
fn repeated_unclosed_owner_heads_on_one_line_stay_bounded() {
    // Canonicalizing extra head closers used to rescan from every
    // owner head to the end of the line, finding no `]]` once per head.
    let count = 512usize;
    let input = "[[span style=\"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa\"".repeat(count);
    let (html, work) = render_counted(&input);
    assert!(
        ftml::work_within_linear_bound(256, 4096),
        "unclosed span heads x {count} used {work} work units",
    );
    assert_eq!(html.matches("[[span").count(), count);
}

#[test]
fn repeated_unclosed_iftags_openers_stay_bounded() {
    // The closer-exists gate used to rescan the suffix per opener, and
    // each nested level rescanned the body tail. Without a closer every
    // opener renders literally; with one closer the outermost opener
    // claims it and the failed condition drops the whole body.
    for (input, remaining) in [
        ("[[iftags +x]]".repeat(512), 512),
        ("[[iftags +x]]".repeat(512) + "[[/iftags]]", 0),
    ] {
        let (html, work) = render_counted(&input);
        assert!(
            ftml::work_within_linear_bound(256, 4096),
            "iftags openers used {work} work units",
        );
        assert_eq!(html.matches("[[iftags").count(), remaining, "{html}");
    }
}

#[test]
fn iftags_matching_keeps_nested_and_opaque_boundaries() {
    let (html, _) =
        render_counted("[[iftags -x]]KEEP[[iftags -x]]INNER[[/iftags]]TAIL[[/iftags]]");
    assert!(
        html.contains("KEEP") && html.contains("INNER") && html.contains("TAIL"),
        "{html}",
    );
    // A closer inside a code block is opaque, so the opener stays
    // unmatched and renders literally instead of consuming it.
    let (html, _) = render_counted("[[iftags +x]]\n[[code]]\n[[/iftags]]\n[[/code]]\n");
    assert!(html.contains("[[iftags +x]]"), "{html}");
    assert!(html.contains("[[/iftags]]"), "{html}");
}

#[test]
fn deeply_nested_iftags_past_the_scan_depth_limit_stay_bounded() {
    // Nesting past the scanner depth limit is treated as unmatched at
    // that depth instead of recursing until the stack overflows; the
    // inner blocks still match and the body still renders.
    let count = 1100usize;
    let mut input = "[[iftags -x]]".repeat(count);
    input.push_str("CORE");
    input.push_str(&"[[/iftags]]".repeat(count));
    let (html, work) = render_counted(&input);
    assert!(
        ftml::work_within_linear_bound(256, 4096),
        "nested iftags x {count} used {work} work units",
    );
    assert!(html.contains("CORE"), "{html}");
}

#[test]
fn url_format_lookahead_storms_stay_bounded() {
    // A URL body full of format openers with no valid terminal used to
    // rescan the suffix from every opener: unclosed `{{` searched for
    // `}}` to end of input per opener, `**a` runs probed the rest of
    // the line for a dash-split tail per opener, and repeated
    // `((bibcite ` heads probed for `))` per head.
    let units = ["{{", "**a", "((bibcite x"];
    for unit in units {
        let count = 2048;
        let input = format!("http://example.com/{}", unit.repeat(count));
        let (_html, work) = render_counted(&input);
        eprintln!("{unit:?} x {count} used {work} work units");
        assert!(
            ftml::work_within_linear_bound(256, 4096),
            "{unit:?} x {count} used {work} work units",
        );
    }
}

#[test]
fn repeated_inline_malformed_list_heads_stay_bounded() {
    let count = 512usize;
    let input = "[[ul]]]".repeat(count);
    let (html, work) = render_counted(&input);
    assert!(
        ftml::work_within_linear_bound(256, 4096),
        "inline [[ul]]] x {count} used {work} work units",
    );
    assert!(html.contains("[[ul]]]"));
}

#[test]
fn wikidot_list_pairing_gate_keeps_empty_and_spaced_heads() {
    for (input, expected) in [
        ("[[ul]]\n[[/ul]]", "<br />\n"),
        ("[[ol]]\n[[/ol]]", "<br />\n"),
        (
            "[[ul]]\n[[ li]]x[[/li]]\n[[/ul]]",
            "<ul>\n<li style=\"list-style: none\">[[ li]]x[[/li]]</li>\n</ul><br />\n",
        ),
        (
            "[[ol]]\n[[\tli]]x[[/li]]\n[[/ol]]",
            "<ol>\n<li style=\"list-style: none\">[[ li]]x[[/li]]</li>\n</ol><br />\n",
        ),
    ] {
        let (html, _) = render_counted(input);
        assert_eq!(html, expected, "{input:?}");
    }
}

#[test]
fn isolated_malformed_list_head_runs_stay_literal_across_lines() {
    // A run of isolated malformed list heads on consecutive lines is
    // consumed as one literal run; the run ends at a non-head line, at
    // a well-formed head, and at end of input, all staying literal.
    for input in [
        "[[ul]]]\n[[ol]]]\ntext",
        "[[ul]]]\n[[div]]x[[/div]]",
        "[[ul]]]\ntext",
        "[[li]]]",
        "[[span]]]",
    ] {
        let (html, work) = render_counted(input);
        assert!(
            ftml::work_within_linear_bound(256, 4096),
            "{input:?} used {work} work units",
        );
        assert!(
            html.contains("[[ul]]]")
                || html.contains("[[li]]]")
                || html.contains("[[span]]]"),
            "{html}"
        );
    }
    let (html, _) = render_counted("[[ul]]]\n[[ol]]]\ntext");
    assert!(html.contains("[[ol]]]"), "{html}");
    assert!(html.contains("text"), "{html}");
}
