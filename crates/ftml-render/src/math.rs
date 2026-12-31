/*
 * ftml-render/src/math.rs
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

use cfg_if::cfg_if;

cfg_if! {
    if #[cfg(feature = "mathml")] {
        use std::borrow::Cow;

        pub use latex2mathml::{DisplayStyle, latex_to_mathml};
    } else {
        #[derive(Debug, Copy, Clone, PartialEq, Eq)]
        pub enum DisplayStyle {
            Block,
            Inline,
        }
    }
}

#[cfg(feature = "mathml")]
pub fn render_latex_to_mathml(
    latex_source: &str,
    display: DisplayStyle,
    escape: fn(&mut String, &str),
) -> Result<String, String> {
    let mathml = latex_to_mathml(latex_source, display).map_err(|err| err.to_string())?;
    Ok(sanitize_mathml(&mathml, escape))
}

#[cfg(feature = "mathml")]
pub fn render_math_environment_to_mathml(
    environment: &str,
    body: &str,
    display: DisplayStyle,
    escape: fn(&mut String, &str),
) -> Result<String, String> {
    let latex_source = converter_source(environment, body);
    render_latex_to_mathml(&latex_source, display, escape)
}

/// Spells one math environment with the only environments `latex2mathml`
/// accepts: `align`, `matrix`, `pmatrix`, `bmatrix`, and `vmatrix`.
#[cfg(feature = "mathml")]
fn converter_source<'a>(environment: &str, body: &'a str) -> Cow<'a, str> {
    let body = match environment {
        "array" | "subarray" | "alignat" | "alignedat" => strip_brace_argument(body),
        _ => body,
    };
    let (open, converter_environment, close) = match environment {
        "matrix" | "smallmatrix" | "array" | "subarray" => ("", "matrix", ""),
        "pmatrix" | "bmatrix" | "vmatrix" => ("", environment, ""),
        "Bmatrix" => (r"\left\{", "matrix", r"\right\}"),
        "Vmatrix" => (r"\left\|", "matrix", r"\right\|"),
        "cases" => (r"\left\{", "align", r"\right."),
        _ if !has_top_level_alignment(body) => return Cow::Borrowed(body),
        "gather" | "gathered" | "multline" => ("", "matrix", ""),
        _ => ("", "align", ""),
    };
    Cow::Owned(format!(
        "{open}\\begin{{{converter_environment}}} {body} \\end{{{converter_environment}}}{close}"
    ))
}

#[cfg(feature = "mathml")]
fn strip_brace_argument(body: &str) -> &str {
    body.trim_start()
        .strip_prefix('{')
        .and_then(|rest| rest.split_once('}'))
        .map_or(body, |(_, rest)| rest)
}

#[cfg(feature = "mathml")]
fn has_top_level_alignment(body: &str) -> bool {
    let mut depth = 0_usize;
    let mut rest = body;
    while let Some(offset) = rest.find(['&', '\\']) {
        rest = &rest[offset..];
        if depth == 0 && (rest.starts_with('&') || rest.starts_with(r"\\")) {
            return true;
        }
        if rest.starts_with(r"\begin{") {
            depth += 1;
        } else if rest.starts_with(r"\end{") {
            let Some(outer) = depth.checked_sub(1) else {
                return true;
            };
            depth = outer;
        }
        let mut chars = rest.chars();
        if chars.next() == Some('\\') {
            chars.next();
        }
        rest = chars.as_str();
    }
    false
}

#[cfg(feature = "mathml")]
const MATH_ALIGN_TABLE_CLASS: &str = "ftml-math-align";
#[cfg(feature = "mathml")]
const MATH_ALIGN_CELL_CLASS: &str = "ftml-math-align-cell";

#[cfg(feature = "mathml")]
pub fn sanitize_mathml(mathml: &str, escape: fn(&mut String, &str)) -> String {
    let mut output = String::with_capacity(mathml.len());
    let mut stack = Vec::new();
    let mut aligned_tables = Vec::new();
    let mut offset = 0;

    while let Some(relative_start) = mathml[offset..].find('<') {
        let tag_start = offset + relative_start;
        escape(&mut output, &mathml[offset..tag_start]);

        let Some(relative_end) = mathml[tag_start..].find('>') else {
            escape(&mut output, &mathml[tag_start..]);
            return output;
        };

        let tag_end = tag_start + relative_end;
        let raw_tag = &mathml[tag_start + 1..tag_end];

        match parse_mathml_tag(raw_tag, escape) {
            Some(MathmlTag::Open {
                name,
                attributes,
                self_closing,
            }) => {
                let aligned_table =
                    name == "mtable" && attributes.contains(r#" columnalign="left""#);
                let aligned_cell =
                    name == "mtd" && aligned_tables.last().copied() == Some(true);
                let semantic_class = if aligned_table {
                    Some(MATH_ALIGN_TABLE_CLASS)
                } else if aligned_cell {
                    Some(MATH_ALIGN_CELL_CLASS)
                } else {
                    None
                };

                output.push('<');
                output.push_str(name);
                output.push_str(&attributes);
                if let Some(class) = semantic_class
                    && !attributes.contains(r#" class=""#)
                {
                    output.push_str(" class=\"");
                    output.push_str(class);
                    output.push('"');
                }

                if self_closing {
                    output.push_str("/>");
                    offset = tag_end + 1;
                    continue;
                }

                output.push('>');

                if name == "mtable" {
                    aligned_tables.push(aligned_table);
                }

                if mathml_text_tag(name) {
                    let close_tag = format!("</{name}>");
                    let content_start = tag_end + 1;

                    if let Some(relative_close) = mathml[content_start..].find(&close_tag)
                    {
                        let close_start = content_start + relative_close;
                        escape(&mut output, &mathml[content_start..close_start]);
                        output.push_str(&close_tag);
                        offset = close_start + close_tag.len();
                    } else {
                        escape(&mut output, &mathml[content_start..]);
                        return output;
                    }
                } else {
                    stack.push(name);
                    offset = tag_end + 1;
                }
            }
            Some(MathmlTag::Close { name }) if stack.last().copied() == Some(name) => {
                stack.pop();
                if name == "mtable" {
                    aligned_tables.pop();
                }
                output.push_str("</");
                output.push_str(name);
                output.push('>');
                offset = tag_end + 1;
            }
            _ => {
                escape(&mut output, &mathml[tag_start..=tag_end]);
                offset = tag_end + 1;
            }
        }
    }

    escape(&mut output, &mathml[offset..]);
    output
}

#[cfg(feature = "mathml")]
enum MathmlTag {
    Open {
        name: &'static str,
        attributes: String,
        self_closing: bool,
    },
    Close {
        name: &'static str,
    },
}

#[cfg(feature = "mathml")]
fn parse_mathml_tag(raw_tag: &str, escape: fn(&mut String, &str)) -> Option<MathmlTag> {
    let mut tag = raw_tag.trim();
    if tag.is_empty() || tag.starts_with(['!', '?']) {
        return None;
    }

    if let Some(name) = tag.strip_prefix('/') {
        let name = name.trim();
        if name.contains(char::is_whitespace) || name.ends_with('/') {
            return None;
        }

        return Some(MathmlTag::Close {
            name: known_mathml_tag(name)?,
        });
    }

    let self_closing = tag.ends_with('/');
    if let Some(without_close) = tag.strip_suffix('/') {
        tag = without_close.trim_end();
    }

    let name_end = tag.find(|ch: char| ch.is_whitespace()).unwrap_or(tag.len());
    let name = known_mathml_tag(&tag[..name_end])?;
    let mut rest = &tag[name_end..];
    let mut attributes = String::new();

    while !rest.trim_start().is_empty() {
        rest = rest.trim_start();

        let key_end = rest
            .find(|ch: char| ch == '=' || ch.is_whitespace())
            .unwrap_or(rest.len());
        if key_end == 0 {
            return None;
        }

        let key = &rest[..key_end];
        if !known_mathml_attribute(key) {
            return None;
        }

        rest = rest[key_end..].trim_start();
        if !rest.starts_with('=') {
            return None;
        }

        rest = rest[1..].trim_start();
        let (value, remaining) = parse_mathml_attribute_value(rest)?;
        if key == "class" && !known_mathml_class(name, value) {
            return None;
        }
        attributes.push(' ');
        attributes.push_str(key);
        attributes.push_str("=\"");
        escape(&mut attributes, value);
        attributes.push('"');
        rest = remaining;
    }

    Some(MathmlTag::Open {
        name,
        attributes,
        self_closing,
    })
}

#[cfg(feature = "mathml")]
fn parse_mathml_attribute_value(value: &str) -> Option<(&str, &str)> {
    if let Some(quote) = value.chars().next().filter(|ch| *ch == '"' || *ch == '\'') {
        let value_start = quote.len_utf8();
        let close = value[value_start..].find(quote)?;
        let value_end = value_start + close;
        Some((
            &value[value_start..value_end],
            &value[value_end + quote.len_utf8()..],
        ))
    } else {
        let value_end = value.find(char::is_whitespace).unwrap_or(value.len());
        if value_end == 0 {
            None
        } else {
            Some((&value[..value_end], &value[value_end..]))
        }
    }
}

#[cfg(feature = "mathml")]
fn known_mathml_tag(tag: &str) -> Option<&'static str> {
    match tag {
        "math" => Some("math"),
        "mi" => Some("mi"),
        "mn" => Some("mn"),
        "mo" => Some("mo"),
        "mfrac" => Some("mfrac"),
        "mroot" => Some("mroot"),
        "mrow" => Some("mrow"),
        "msqrt" => Some("msqrt"),
        "mspace" => Some("mspace"),
        "mstyle" => Some("mstyle"),
        "msub" => Some("msub"),
        "msubsup" => Some("msubsup"),
        "msup" => Some("msup"),
        "mtable" => Some("mtable"),
        "mtd" => Some("mtd"),
        "mtext" => Some("mtext"),
        "mtr" => Some("mtr"),
        "munder" => Some("munder"),
        "munderover" => Some("munderover"),
        "mover" => Some("mover"),
        _ => None,
    }
}

#[cfg(feature = "mathml")]
fn known_mathml_attribute(attribute: &str) -> bool {
    matches!(
        attribute,
        "accent"
            | "class"
            | "columnalign"
            | "display"
            | "displaystyle"
            | "form"
            | "linethickness"
            | "mathvariant"
            | "stretchy"
            | "width"
            | "xmlns"
    )
}

#[cfg(feature = "mathml")]
fn known_mathml_class(tag: &str, value: &str) -> bool {
    let mut classes = value.split_whitespace();
    let Some(class) = classes.next() else {
        return false;
    };
    classes.next().is_none()
        && matches!(
            (tag, class),
            ("mtable", MATH_ALIGN_TABLE_CLASS) | ("mtd", MATH_ALIGN_CELL_CLASS)
        )
}

#[cfg(feature = "mathml")]
fn mathml_text_tag(tag: &str) -> bool {
    matches!(tag, "mi" | "mn" | "mo" | "mtext")
}

#[cfg(all(test, feature = "mathml"))]
mod tests {
    fn escape_html(buffer: &mut String, s: &str) {
        for ch in s.chars() {
            match ch {
                '&' => buffer.push_str("&amp;"),
                '<' => buffer.push_str("&lt;"),
                '>' => buffer.push_str("&gt;"),
                '"' => buffer.push_str("&quot;"),
                '\'' => buffer.push_str("&#39;"),
                '\0' => buffer.push(' '),
                _ => buffer.push(ch),
            }
        }
    }

    fn sanitize_mathml(mathml: &str) -> String {
        super::sanitize_mathml(mathml, escape_html)
    }

    #[test]
    fn mathml_sanitizer_preserves_generated_markup_and_escapes_text() {
        let sanitized = sanitize_mathml(
            r#"<math xmlns="http://www.w3.org/1998/Math/MathML" display="inline"><msup><mi>x</mi><mn>2</mn></msup><mo><</mo><mtext><script>x</script> & y</mtext></math>"#,
        );

        assert!(sanitized.contains(
            r#"<math xmlns="http://www.w3.org/1998/Math/MathML" display="inline">"#
        ));
        assert!(sanitized.contains("<msup><mi>x</mi><mn>2</mn></msup>"));
        assert!(sanitized.contains("<mo>&lt;</mo>"));
        assert!(
            sanitized.contains("<mtext>&lt;script&gt;x&lt;/script&gt; &amp; y</mtext>")
        );
        assert!(!sanitized.contains("<script>"));
    }

    #[test]
    fn mathml_sanitizer_rejects_unknown_tags_and_attributes() {
        let sanitized = sanitize_mathml(
            r#"<math display="inline" onclick="alert(1)"><mtext>safe</mtext><script>alert(1)</script></math>"#,
        );

        assert!(!sanitized.contains(r#"<math display="inline" onclick"#));
        assert!(!sanitized.contains("<script>"));
        assert!(sanitized.contains(
            "&lt;math display=&quot;inline&quot; onclick=&quot;alert(1)&quot;&gt;"
        ));
        assert!(sanitized.contains("&lt;script&gt;alert(1)&lt;/script&gt;"));
    }

    fn environment_mathml(environment: &str, body: &str) -> String {
        super::render_math_environment_to_mathml(
            environment,
            body,
            super::DisplayStyle::Block,
            escape_html,
        )
        .unwrap()
    }

    #[test]
    fn math_environments_lay_out_rows_and_cells() {
        let cases = [
            ("equation", ""),
            ("eqnarray", ""),
            ("align", ""),
            ("aligned", ""),
            ("split", ""),
            ("gather", ""),
            ("gathered", ""),
            ("multline", ""),
            ("matrix", ""),
            ("smallmatrix", ""),
            ("pmatrix", "()"),
            ("bmatrix", "[]"),
            ("vmatrix", "||"),
            ("Bmatrix", "{}"),
            ("Vmatrix", "\u{2225}\u{2225}"),
            ("cases", "{"),
        ];
        for (environment, fences) in cases {
            let mathml = environment_mathml(environment, r"a &= b \\ c &= d");
            assert!(!mathml.contains("PARSE ERROR"), "{environment}: {mathml}");
            assert_eq!(
                mathml.matches("<mtr>").count(),
                2,
                "{environment}: {mathml}"
            );
            assert_eq!(mathml.matches("<mtd").count(), 4, "{environment}: {mathml}");
            let mut expected = fences.chars();
            for form in ["prefix", "postfix"] {
                let fence = format!(r#"<mo stretchy="true" form="{form}">"#);
                let written = mathml.split_once(&fence).map(|(_, rest)| {
                    rest.split_once("</mo>").expect("fence closes").0.to_owned()
                });
                match expected.next() {
                    Some(fence) => assert_eq!(written, Some(fence.to_string())),
                    None => assert_eq!(written.unwrap_or_default(), "", "{environment}"),
                }
            }
        }
    }

    #[test]
    fn aligned_tables_and_cells_receive_semantic_classes() {
        let aligned = environment_mathml("align", r"a + b &= c \\ x &= y + z + w");
        assert!(
            aligned.contains(r#"<mtable columnalign="left" class="ftml-math-align">"#),
            "{aligned}"
        );
        assert_eq!(
            aligned
                .matches(r#"<mtd class="ftml-math-align-cell">"#)
                .count(),
            4,
            "{aligned}"
        );
        assert_eq!(aligned.matches("<mtd>").count(), 0, "{aligned}");
        for environment in ["aligned", "split", "eqnarray", "alignat", "alignedat"] {
            let body = if environment.ends_with("at") {
                r"{2} a &= b \\ c &= d"
            } else {
                r"a &= b \\ c &= d"
            };
            assert_eq!(
                environment_mathml(environment, body),
                environment_mathml("align", r"a &= b \\ c &= d"),
                "{environment}"
            );
        }
        for environment in [
            "matrix",
            "smallmatrix",
            "pmatrix",
            "bmatrix",
            "vmatrix",
            "Bmatrix",
            "Vmatrix",
            "array",
            "subarray",
            "gather",
            "gathered",
            "multline",
        ] {
            let body = match environment {
                "array" => r"{l|c} a & b \\ c & d",
                "subarray" => r"{l} a & b \\ c & d",
                _ => r"a & b \\ c & d",
            };
            let centered = environment_mathml(environment, body);
            assert!(centered.contains("<mtable"), "{environment}: {centered}");
            assert!(
                !centered.contains("ftml-math-align"),
                "{environment}: {centered}"
            );
            assert!(centered.contains("<mtd>"), "{environment}: {centered}");
        }
    }

    #[test]
    fn mathml_sanitizer_allows_only_alignment_semantics_and_rejects_classes_and_styles() {
        let allowed = sanitize_mathml(
            r#"<mtable columnalign="left" class="ftml-math-align"><mtr><mtd class="ftml-math-align-cell">x</mtd></mtr></mtable>"#,
        );
        assert!(
            allowed.contains(r#"<mtable columnalign="left" class="ftml-math-align">"#),
            "{allowed}"
        );
        assert!(
            allowed.contains(r#"<mtd class="ftml-math-align-cell">"#),
            "{allowed}"
        );

        let arbitrary = sanitize_mathml(
            r#"<mtable class="evil"><mtr><mtd style="text-align:left">x</mtd></mtr></mtable><mi class="ftml-math-align">y</mi>"#,
        );
        assert!(
            arbitrary.contains("&lt;mtable class=&quot;evil&quot;&gt;"),
            "{arbitrary}"
        );
        assert!(
            arbitrary.contains("&lt;mtd style=&quot;text-align:left&quot;&gt;"),
            "{arbitrary}"
        );
        assert!(
            arbitrary.contains("&lt;mi class=&quot;ftml-math-align&quot;&gt;"),
            "{arbitrary}"
        );
        assert!(
            !arbitrary.contains(r#"<mtable class="evil""#),
            "{arbitrary}"
        );
        assert!(!arbitrary.contains("<mtd style="), "{arbitrary}");
        assert!(
            !arbitrary.contains(r#"<mi class="ftml-math-align""#),
            "{arbitrary}"
        );

        let wrong = sanitize_mathml(
            r#"<mtable class="ftml-math-align-cell"><mtr><mtd class="ftml-math-align">x</mtd></mtr></mtable>"#,
        );
        assert!(
            !wrong.contains("<mtable class=\"ftml-math-align-cell\""),
            "{wrong}"
        );
        assert!(!wrong.contains("<mtd class=\"ftml-math-align\""), "{wrong}");
    }

    #[test]
    fn mathml_sanitizer_marks_only_aligned_table_cells() {
        let sanitized = sanitize_mathml(
            r#"<mtable columnalign="left"><mtr><mtd><mtable><mtr><mtd>inner</mtd></mtr></mtable></mtd></mtr></mtable><mtable><mtr><mtd>center</mtd></mtr></mtable>"#,
        );
        assert!(
            sanitized.contains(r#"<mtable columnalign="left" class="ftml-math-align">"#),
            "{sanitized}"
        );
        assert_eq!(
            sanitized
                .matches(r#"<mtd class="ftml-math-align-cell">"#)
                .count(),
            1,
            "{sanitized}"
        );
        assert_eq!(sanitized.matches("<mtd>").count(), 2, "{sanitized}");
    }

    #[test]
    fn math_environment_arguments_are_not_rendered() {
        for (environment, body) in [
            ("alignat", r"{2} a &= b \\ c &= d"),
            ("alignedat", r"{2} a &= b \\ c &= d"),
            ("array", r"{l|c} a &= b \\ c &= d"),
            ("subarray", r"{l} a &= b \\ c &= d"),
        ] {
            assert_eq!(
                environment_mathml(environment, body),
                environment_mathml(
                    if environment.starts_with("align") {
                        "align"
                    } else {
                        "matrix"
                    },
                    r"a &= b \\ c &= d",
                ),
            );
        }
        assert_eq!(
            environment_mathml("array", "a"),
            environment_mathml("matrix", "a")
        );
    }

    #[test]
    fn math_environment_without_top_level_rows_keeps_the_bare_formula() {
        for body in [
            "x",
            r"\alpha + \beta",
            r"a \& b",
            r"x = \begin{pmatrix} a & b \\ c & d \end{pmatrix}",
        ] {
            for environment in ["align", "gather", "equation"] {
                assert_eq!(super::converter_source(environment, body), body);
            }
        }
    }

    #[test]
    fn math_environment_closed_and_reopened_in_the_body_converts() {
        let mathml = environment_mathml("align", r"a \end{align} + \begin{align} b");
        assert!(!mathml.contains("PARSE ERROR"), "{mathml}");
        assert_eq!(mathml.matches("<mtable").count(), 2, "{mathml}");
    }

    include!("../../../verification/render/emission/mathml.rs");
    #[test]
    fn mathml_sanitizer_covers_malformed_and_remaining_tag_paths() {
        assert_eq!(sanitize_mathml("<"), "&lt;");
        assert_eq!(sanitize_mathml("<!DOCTYPE>"), "&lt;!DOCTYPE&gt;");
        assert!(sanitize_mathml("<?xml?>").contains("&lt;?xml?&gt;"));
        assert!(sanitize_mathml("</math >").contains("&lt;/math &gt;"));
        assert!(sanitize_mathml("</math extra>").contains("&lt;/math extra&gt;"));
        assert!(sanitize_mathml("</math/>").contains("&lt;/math/&gt;"));
        assert!(sanitize_mathml("<math =1>").contains("&lt;math =1&gt;"));
        assert!(sanitize_mathml("<math xmlns>").contains("&lt;math xmlns&gt;"));
        assert!(sanitize_mathml("<math xmlns=\"unclosed>").contains("&lt;math"));
        assert!(sanitize_mathml("<math xmlns=\"x\">").contains("<math xmlns=\"x\">"));
        assert!(sanitize_mathml("<math xmlns=>").contains("&lt;math xmlns=&gt;"));
        assert!(sanitize_mathml("<mi>'\"\0</mi>").contains("&#39;&quot; "));
        let tags = "<mroot></mroot><mstyle></mstyle><msubsup></msubsup><munder></munder><munderover></munderover><mover></mover>";
        let sanitized = sanitize_mathml(tags);
        for tag in [
            "mroot",
            "mstyle",
            "msubsup",
            "munder",
            "munderover",
            "mover",
        ] {
            assert!(
                sanitized.contains(&format!("<{tag}></{tag}>")),
                "{tag}: {sanitized}"
            );
        }
    }
}
