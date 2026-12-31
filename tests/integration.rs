#[path = "corpus_mutation_robustness.rs"]
mod corpus_mutation_robustness;

#[path = "proptest_fixed_bugs.rs"]
mod proptest_fixed_bugs;

#[path = "wikidot_2568_crossed_closers.rs"]
mod wikidot_2568_crossed_closers;

#[path = "wikidot_refcorr377.rs"]
mod wikidot_refcorr377;

#[path = "wikidot_refcorr365_crossed_tail.rs"]
mod wikidot_refcorr365_crossed_tail;

#[path = "coverage_parser_edges.rs"]
mod coverage_parser_edges;

#[path = "advanced_table_performance.rs"]
mod advanced_table_performance;

#[path = "advanced_table_paragraphs.rs"]
mod advanced_table_paragraphs;

#[path = "advanced_table_recovery.rs"]
mod advanced_table_recovery;

#[path = "advanced_table_attributes.rs"]
mod advanced_table_attributes;

#[path = "canonical_wikidot_source.rs"]
mod canonical_wikidot_source;

#[path = "suppressed_conditional_typography.rs"]
mod suppressed_conditional_typography;

#[path = "wikidot_content_separators.rs"]
mod wikidot_content_separators;

#[path = "wikidot_module_head_grammar.rs"]
mod wikidot_module_head_grammar;

#[path = "wikidot_cross_owner_boundaries.rs"]
mod wikidot_cross_owner_boundaries;

#[path = "coverage_public_api.rs"]
mod coverage_public_api;

#[path = "typed_boundary.rs"]
mod typed_boundary;

#[path = "include_variables.rs"]
mod include_variables;

#[path = "include_grammar.rs"]
mod include_grammar;

#[path = "inline_delimiter_performance.rs"]
mod inline_delimiter_performance;

#[path = "hang_25_performance.rs"]
mod hang_25_performance;

#[path = "wikidot_heading_content.rs"]
mod wikidot_heading_content;

#[path = "wikidot_inline_delimiter_ownership.rs"]
mod wikidot_inline_delimiter_ownership;

#[path = "wikidot_color.rs"]
mod wikidot_color;

#[path = "wikidot_c04_inline_scope.rs"]
mod wikidot_c04_inline_scope;

#[path = "wikidot_inline_scope_refcorr362_parity_1.rs"]
mod wikidot_inline_scope_refcorr362_parity_1;
#[path = "wikidot_inline_scope_refcorr362_parity_2.rs"]
mod wikidot_inline_scope_refcorr362_parity_2;
#[path = "wikidot_inline_scope_refcorr365_parity_1.rs"]
mod wikidot_inline_scope_refcorr365_parity_1;
#[path = "wikidot_inline_scope_refcorr365_parity_2.rs"]
mod wikidot_inline_scope_refcorr365_parity_2;
#[path = "wikidot_inline_scope_refcorr365_parity_3.rs"]
mod wikidot_inline_scope_refcorr365_parity_3;
#[path = "wikidot_inline_scope_refcorr366_parity_1.rs"]
mod wikidot_inline_scope_refcorr366_parity_1;
#[path = "wikidot_inline_scope_refcorr366_parity_2.rs"]
mod wikidot_inline_scope_refcorr366_parity_2;
#[path = "wikidot_inline_scope_refcorr366_parity_3.rs"]
mod wikidot_inline_scope_refcorr366_parity_3;
#[path = "wikidot_inline_scope_refcorr366_parity_4.rs"]
mod wikidot_inline_scope_refcorr366_parity_4;
#[path = "wikidot_inline_scope_refcorr366_parity_5.rs"]
mod wikidot_inline_scope_refcorr366_parity_5;

#[path = "wikidot_simple_table_precedence.rs"]
mod wikidot_simple_table_precedence;

#[path = "wikidot_triple_link_label_ownership.rs"]
mod wikidot_triple_link_label_ownership;

#[path = "wikidot_triple_link_special_targets.rs"]
mod wikidot_triple_link_special_targets;

#[path = "wikidot_bracketed_spans.rs"]
mod wikidot_bracketed_spans;

#[path = "wikidot_bold_after_literal_bracket.rs"]
mod wikidot_bold_after_literal_bracket;

#[path = "wikidot_lexical_owner_residuals.rs"]
mod wikidot_lexical_owner_residuals;

#[path = "wikidot_unicode_robustness.rs"]
mod wikidot_unicode_robustness;
#[path = "wikidot_variable_ownership.rs"]
mod wikidot_variable_ownership;
#[path = "wikijump_underclosed_owners.rs"]
mod wikijump_underclosed_owners;

#[path = "parser_functions_wikidot_syntax.rs"]
mod parser_functions_wikidot_syntax;

#[path = "raw_url_delimiter.rs"]
mod raw_url_delimiter;

#[path = "wikidot_raw_ownership.rs"]
mod wikidot_raw_ownership;

#[path = "scp8980_wikidot_syntax.rs"]
mod scp8980_wikidot_syntax;

#[path = "scp9506_wikidot_syntax.rs"]
mod scp9506_wikidot_syntax;

#[path = "security_regressions.rs"]
mod security_regressions;

#[path = "strikethrough_inline_regression.rs"]
mod strikethrough_inline_regression;

#[path = "wikidot_root_list_ownership.rs"]
mod wikidot_root_list_ownership;

#[path = "wikidot_html_line_start.rs"]
mod wikidot_html_line_start;
#[path = "wikidot_span_scope.rs"]
mod wikidot_span_scope;

#[path = "wikidot_span_attributes.rs"]
mod wikidot_span_attributes;

#[path = "wikidot_standalone_buttons.rs"]
mod wikidot_standalone_buttons;

#[path = "wikidot_embedvideo.rs"]
mod wikidot_embedvideo;

#[path = "wikidot_gallery.rs"]
mod wikidot_gallery;

#[path = "wikidot_single_link_recovery.rs"]
mod wikidot_single_link_recovery;

#[path = "wikidot_anchor_link_grammar.rs"]
mod wikidot_anchor_link_grammar;

#[path = "wikidot_named_anchor_marker.rs"]
mod wikidot_named_anchor_marker;

#[path = "wikidot_inline_bibcite.rs"]
mod wikidot_inline_bibcite;

#[path = "wikidot_line_ownership.rs"]
mod wikidot_line_ownership;

#[path = "wikidot_runtime_module_ownership.rs"]
mod wikidot_runtime_module_ownership;

#[path = "wikidot_math_blocks.rs"]
mod wikidot_math_blocks;

#[path = "wikidot_inline_math_ownership.rs"]
mod wikidot_inline_math_ownership;

#[path = "wikidot_orphan_tabs.rs"]
mod wikidot_orphan_tabs;

#[path = "wikidot_automatic_links.rs"]
mod wikidot_automatic_links;

#[path = "wikidot_anchor_block.rs"]
mod wikidot_anchor_block;

#[path = "wikidot_block_argument_grammar.rs"]
mod wikidot_block_argument_grammar;

#[path = "wikidot_blockquote_flat_gate_parity.rs"]
mod wikidot_blockquote_flat_gate_parity;

#[path = "wikidot_blockquote_tail_parity.rs"]
mod wikidot_blockquote_tail_parity;

#[path = "wikidot_blockquote_hoisted_parity.rs"]
mod wikidot_blockquote_hoisted_parity;

#[path = "wikidot_bibliography.rs"]
mod wikidot_bibliography;

#[path = "wikidot_empty_key_div_fallback.rs"]
mod wikidot_empty_key_div_fallback;

#[path = "wikidot_alias_closers.rs"]
mod wikidot_alias_closers;

#[path = "wikidot_block_head_trailing_whitespace.rs"]
mod wikidot_block_head_trailing_whitespace;

#[path = "wikidot_collapsible_state.rs"]
mod wikidot_collapsible_state;

#[path = "wikidot_collapsible_tab_same_line_lists.rs"]
mod wikidot_collapsible_tab_same_line_lists;

#[path = "yossistyle_wikidot_syntax.rs"]
mod yossistyle_wikidot_syntax;

#[path = "wikidot_css_module_scope.rs"]
mod wikidot_css_module_scope;

#[path = "wikidot_footnote_first.rs"]
mod wikidot_footnote_first;

#[path = "wikidot_footnote_boundaries.rs"]
mod wikidot_footnote_boundaries;

#[path = "wikidot_deflist_footnote_parity.rs"]
mod wikidot_deflist_footnote_parity;

#[path = "wikidot_blockquote_boundaries.rs"]
mod wikidot_blockquote_boundaries;

#[path = "wikidot_blockquote_indented_inline.rs"]
mod wikidot_blockquote_indented_inline;

#[path = "wikidot_alignment_ownership.rs"]
mod wikidot_alignment_ownership;

#[path = "wikidot_code_blocks.rs"]
mod wikidot_code_blocks;

#[path = "wikidot_iftags_pairing.rs"]
mod wikidot_iftags_pairing;

#[path = "iftags_trailing_space_closer.rs"]
mod iftags_trailing_space_closer;

#[path = "collapsible_swapped_align_close.rs"]
mod collapsible_swapped_align_close;

#[path = "div_crossed_list_prose_tail.rs"]
mod div_crossed_list_prose_tail;

#[path = "wikidot_comment_rollback.rs"]
mod wikidot_comment_rollback;

#[path = "wikidot_explicit_list_grammar.rs"]
mod wikidot_explicit_list_grammar;

#[path = "wikidot_comment_consumers.rs"]
mod wikidot_comment_consumers;

#[path = "wikidot_image_attachment_default.rs"]
mod wikidot_image_attachment_default;

#[path = "wikidot_image_first.rs"]
mod wikidot_image_first;

#[path = "wikidot_image_src_url_form.rs"]
mod wikidot_image_src_url_form;

#[path = "wikidot_empty_link_label_title.rs"]
mod wikidot_empty_link_label_title;

#[path = "wikidot_collapsible_crossings.rs"]
mod wikidot_collapsible_crossings;

#[path = "wikidot_param_bracket_values.rs"]
mod wikidot_param_bracket_values;

#[path = "wikidot_date_format_directives.rs"]
mod wikidot_date_format_directives;

#[path = "super_linear_families.rs"]
mod super_linear_families;

#[path = "hang_tail_budgets.rs"]
mod hang_tail_budgets;

#[path = "wikidot_opaque_crossings.rs"]
mod wikidot_opaque_crossings;

#[path = "wikidot_inline_raw_math_regression.rs"]
mod wikidot_inline_raw_math_regression;

#[path = "wikidot_c05_c06_tier1.rs"]
mod wikidot_c05_c06_tier1;
#[path = "wikidot_residuals_div_c05.rs"]
mod wikidot_residuals_div_c05;
#[path = "wikidot_tier1_toc_math_c07.rs"]
mod wikidot_tier1_toc_math_c07;

#[path = "wikidot_residuals_heading_list.rs"]
mod wikidot_residuals_heading_list;

#[path = "wikidot_aligned_image_inline.rs"]
mod wikidot_aligned_image_inline;

#[path = "wikidot_wave35_inlines_spans_tables.rs"]
mod wikidot_wave35_inlines_spans_tables;

#[path = "wikidot_unicode_entity_parity.rs"]
mod wikidot_unicode_entity_parity;

#[path = "wikidot_explicit_list_parity_regressions.rs"]
mod wikidot_explicit_list_parity_regressions;

#[path = "wikidot_scored_anchor_parity_regressions.rs"]
mod wikidot_scored_anchor_parity_regressions;

#[path = "wikidot_scored_anchor_joins_parity.rs"]
mod wikidot_scored_anchor_joins_parity;

#[path = "wikidot_scored_anchor_tree_parity.rs"]
mod wikidot_scored_anchor_tree_parity;

mod wikidot_wave36_div_tabview_embed_headings {
    use ftml::data::{PageInfo, ScoreValue};
    use ftml::layout::Layout;
    use ftml::render::{Render, html::HtmlRender};
    use ftml::settings::{WikitextMode, WikitextSettings};
    use std::borrow::Cow;

    fn page_info() -> PageInfo<'static> {
        PageInfo {
            page: Cow::Borrowed("wave36-s7"),
            category: None,
            site: Cow::Borrowed("scp-wiki"),
            title: Cow::Borrowed("Wave 36 Slot 7"),
            alt_title: None,
            score: ScoreValue::Integer(0),
            tags: Vec::new(),
            language: Cow::Borrowed("en"),
        }
    }

    fn render_wikidot(source: &str) -> String {
        let page_info = page_info();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let mut source = source.to_owned();
        ftml::preprocess_for_layout(&mut source, Layout::Wikidot);
        let tokenization = ftml::tokenize(&source);
        let (tree, _errors) = ftml::parse(&tokenization, &page_info, &settings).into();
        HtmlRender.render(&tree, &page_info, &settings).body
    }

    // #2737: [[tabview]] with [[div]] opened in Tab A and closed in Tab B
    #[test]
    fn issue_2737_tabview_div_across_tabs_preserves_paragraph_in_first_tab() {
        let html = render_wikidot(concat!(
            "[[tabview]]\n",
            "[[tab A]]\n",
            "[[div]]hello\n",
            "[[/tab]]\n",
            "[[tab B]]\n",
            "world[[/div]]\n",
            "[[/tab]]\n",
            "[[/tabview]]",
        ));
        assert!(
            html.contains("<div id=\"wiki-tab-0-0\"><p>[[div]]hello</p></div>")
                || html
                    .contains("<div id=\"wiki-tab-0-0\">\n<p>[[div]]hello</p>\n</div>"),
            "unexpected html: {html}"
        );
        assert!(
            html.contains("<div id=\"wiki-tab-0-1\" style=\"display:none\"><p>world[[/div]]</p></div>")
                || html.contains("<div id=\"wiki-tab-0-1\" style=\"display:none\">\n<p>world[[/div]]</p>\n</div>"),
            "unexpected html: {html}"
        );
    }

    #[test]
    fn issue_2737_tabview_valid_div_inside_tab_still_renders_normally() {
        let html = render_wikidot(concat!(
            "[[tabview]]\n",
            "[[tab A]]\n",
            "[[div class=\"inner\"]]\n",
            "hello\n",
            "[[/div]]\n",
            "[[/tab]]\n",
            "[[/tabview]]",
        ));
        assert!(
            html.contains(
                "<div id=\"wiki-tab-0-0\"><div class=\"inner\"><p>hello</p></div></div>"
            ),
            "unexpected html: {html}"
        );
    }

    // #2743: Nested empty [[div]][[/div]] inside [[div]]
    #[test]
    fn issue_2743_nested_empty_div_bare() {
        let html = render_wikidot("[[div]]\n[[div]][[/div]]\n[[/div]]");
        assert_eq!(html, "");
    }

    #[test]
    fn issue_2743_nested_empty_div_with_attrs() {
        let html = render_wikidot(concat!(
            "[[div class=\"a\"]]\n",
            "[[div class=\"b\"]][[/div]]\n",
            "[[/div]]",
        ));
        assert_eq!(html, "<div class=\"a\"><div class=\"b\"></div></div>");
    }

    #[test]
    fn issue_2743_nested_empty_div_between_text() {
        let html = render_wikidot(concat!(
            "[[div]]\n",
            "hello\n",
            "[[div]][[/div]]\n",
            "world\n",
            "[[/div]]",
        ));
        assert_eq!(html, "<div><p>hello</p><br />\nworld</div>");
    }

    // #2746: **[[embed]]...[[/embed]]** wraps <strong> inside .error-block
    #[test]
    fn issue_2746_bold_wrapped_embed_error_block() {
        let html = render_wikidot("**[[embed]]\nfoo\n[[/embed]]**");
        assert_eq!(
            html,
            "<div class=\"error-block\"><strong>Sorry, no match for the embedded content.</strong></div>"
        );
    }

    #[test]
    fn issue_2746_bold_crossing_regular_div_still_stays_literal() {
        let html = render_wikidot("**[[div class=\"x\"]]\nfoo\n[[/div]]**");
        assert!(html.contains("**"), "expected literal bold markers: {html}");
        assert!(
            !html.contains("<div class=\"x\"><strong>"),
            "regular div must not hoist bold: {html}"
        );
    }
}

#[path = "malformed_input_regressions.rs"]
mod malformed_input_regressions;

#[path = "mutation_survivors_3387.rs"]
mod mutation_survivors_3387;
