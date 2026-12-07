use proptest::prelude::*;

const LANGUAGES: &[&str] = &[
    "cpp",
    "css",
    "diff",
    "dtd",
    "html",
    "java",
    "javascript",
    "perl",
    "php",
    "python",
    "ruby",
    "sql",
    "xhtml",
    "xml",
];

fn assert_token_bounds(language: &str, body: &str) {
    let compiled = compiled(language).expect(language);
    let table = table_for(language).expect(language);
    let text = preprocess(body, compiled.tabsize);
    let tokens = tokenize(compiled, table, &text);
    let mut cursor = 0usize;
    for token in &tokens {
        assert!(
            text.is_char_boundary(token.start) && text.is_char_boundary(token.end),
            "{language} token {}..{} is not a char boundary of {text:?}",
            token.start,
            token.end
        );
        assert!(token.start <= token.end && token.end <= text.len());
        assert_eq!(
            token.start, cursor,
            "{language} token does not continue the source"
        );
        if token.end > token.start {
            cursor = token.end;
        }
    }
    assert_eq!(
        cursor,
        text.len(),
        "{language} tokens do not cover {text:?}"
    );
}

#[test]
fn wikidot_snapshot_discriminators_match_live_shapes() {
    assert_eq!(
        highlight_code("javascript", "var re = /ab+c/gi;"),
        Some(
            r#"<span class="hl-reserved">var</span><span class="hl-code"> </span><span class="hl-identifier">re</span><span class="hl-code"> = </span><span class="hl-quotes">/</span><span class="hl-string">ab+c</span><span class="hl-quotes">/gi</span><span class="hl-code">;</span>"#
            .to_owned(),
        ),
    );
    assert_eq!(
        highlight_code("javascript", "var x = 0x1f;"),
        Some(
            r#"<span class="hl-reserved">var</span><span class="hl-code"> </span><span class="hl-identifier">x</span><span class="hl-code"> = </span><span class="hl-number">0</span><span class="hl-identifier">x1f</span><span class="hl-code">;</span>"#
            .to_owned(),
        ),
    );
    assert_eq!(
        highlight_code("css", "/* x */\na { color: red; }"),
        Some(
            r#"<span class="hl-code">/</span><span class="hl-identifier">*</span><span class="hl-code"> </span><span class="hl-identifier">x</span><span class="hl-code"> </span><span class="hl-identifier">*</span><span class="hl-code">/
</span><span class="hl-identifier">a</span><span class="hl-code"> </span><span class="hl-brackets">{</span><span class="hl-code"> </span><span class="hl-reserved">color:</span><span class="hl-code"> </span><span class="hl-var">red</span><span class="hl-code">; </span><span class="hl-brackets">}</span>"#
            .to_owned(),
        ),
    );
    assert_eq!(
        highlight_code("cpp", "#define X 0x1f"),
        Some(
            r#"<span class="hl-prepro">#define</span><span class="hl-code"> </span><span class="hl-identifier">X</span><span class="hl-code"> </span><span class="hl-number">0x1f</span>"#
            .to_owned(),
        ),
    );
    assert_eq!(
        highlight_code("java", "String System Exception"),
        Some(
            r#"<span class="hl-identifier">String</span><span class="hl-code"> </span><span class="hl-identifier">System</span><span class="hl-code"> </span><span class="hl-identifier">Exception</span>"#
            .to_owned(),
        ),
    );
    assert_eq!(
        highlight_code("perl", "s/a/b/; m/x/; tr/a/b/;"),
        Some(
            r#"<span class="hl-identifier">s</span><span class="hl-code">/</span><span class="hl-identifier">a</span><span class="hl-code">/</span><span class="hl-identifier">b</span><span class="hl-code">/; </span><span class="hl-identifier">m</span><span class="hl-code">/</span><span class="hl-identifier">x</span><span class="hl-code">/; </span><span class="hl-identifier">tr</span><span class="hl-code">/</span><span class="hl-identifier">a</span><span class="hl-code">/</span><span class="hl-identifier">b</span><span class="hl-code">/;</span>"#
            .to_owned(),
        ),
    );
    assert_eq!(
        highlight_code("python", "a\n\nb\tc"),
        Some(
            r#"<span class="hl-identifier">a</span><span class="hl-code">
 
</span><span class="hl-identifier">b</span><span class="hl-code">    </span><span class="hl-identifier">c</span>"#
            .to_owned(),
        ),
    );
    assert_eq!(
        highlight_code("xhtml", "<p class=\"x\">a</p>"),
        highlight_code("html", "<p class=\"x\">a</p>"),
    );
    assert!(is_highlighted_language("xhtml"));
}

#[test]
fn highlight_tokens_cover_char_boundaries_on_fixed_inputs() {
    let samples = [
        "",
        "a",
        "aあb",
        "fn main() {\n    let x = 1;\n}",
        "/*",
        "\"",
        ":",
    ];
    for language in LANGUAGES {
        for sample in samples {
            assert_token_bounds(language, sample);
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 16, ..ProptestConfig::default() })]

    #[test]
    fn highlight_tokens_cover_generated_inputs(
        language in prop::sample::select(LANGUAGES),
        body in "\\PC{0,24}"
    ) {
        assert_token_bounds(language, &body);
    }
}
