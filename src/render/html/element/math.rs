/*
 * render/html/element/math.rs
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

use super::prelude::*;
use crate::tree::{AnchorTarget, AttributeMap, PartialElement, SyntaxTree};
use cfg_if::cfg_if;
use std::num::NonZeroUsize;

cfg_if! {
    if #[cfg(feature = "mathml")] {
        use crate::render::html::escape::escape;
        use latex2mathml::{latex_to_mathml, DisplayStyle};
    } else {
        #[derive(Debug, Copy, Clone, PartialEq, Eq)]
        enum DisplayStyle {
            Block,
            Inline,
        }
    }
}

pub(crate) struct MathBlockRender<'a, 't> {
    pub(crate) assigned_index: Option<NonZeroUsize>,
    pub(crate) name: Option<&'a str>,
    pub(crate) latex_source: &'a str,
    pub(crate) environment: Option<&'a str>,
    pub(crate) open_elements: &'a [Element<'t>],
    pub(crate) label_spans: &'a [AttributeMap<'t>],
    pub(crate) suppress_number: bool,
    pub(crate) capture_eq: bool,
}

pub fn render_math_block(ctx: &mut HtmlContext, block: MathBlockRender<'_, '_>) {
    let MathBlockRender {
        assigned_index,
        name,
        latex_source,
        environment,
        open_elements,
        label_spans,
        suppress_number,
        capture_eq,
    } = block;
    debug!(
        "Rendering math block (name '{}', source '{}')",
        name.unwrap_or("<none>"),
        latex_source,
    );

    let index = assigned_index.unwrap_or_else(|| ctx.next_equation_index());
    if ctx.layout().legacy() {
        let equation_name = name.unwrap_or("");
        if ctx.get_named_equation(equation_name).is_none() {
            ctx.register_named_equation(equation_name, index);
        }
        render_wikidot_math_block(
            ctx,
            WikidotMathBlock {
                index,
                environment,
                latex_source,
                open_elements,
                label_spans,
                suppress_number,
                capture_eq,
            },
        );
        return;
    }

    render_latex(ctx, name, Some(index), latex_source, DisplayStyle::Block);
}

/// Math environments Wikidot accepts in `[[math type="..."]]` and in a
/// whole-body `\begin{...}...\end{...}`. `equation` is valid in the body
/// but an explicit `type="equation"` falls back to auto-detection.
const WIKIDOT_MATH_ENVIRONMENTS: &[&str] = &[
    "eqnarray",
    "align",
    "equation",
    "gather",
    "multline",
    "matrix",
    "pmatrix",
    "bmatrix",
    "Bmatrix",
    "vmatrix",
    "Vmatrix",
    "smallmatrix",
    "cases",
    "split",
    "gathered",
    "aligned",
    "alignedat",
    "alignat",
    "array",
];

/// The environment for one Wikidot math block: either the valid `Ok` name
/// with its unwrapped body, or the rejected `Err` name shown in the error
/// block.
fn resolve_wikidot_math_environment(
    explicit: Option<&str>,
    source: &str,
) -> Result<(String, String), String> {
    if let Some((name, inner)) = whole_body_math_environment(source) {
        let canonical = name.replace('*', "");
        if WIKIDOT_MATH_ENVIRONMENTS.contains(&canonical.as_str()) {
            return Ok((canonical, inner.trim().to_owned()));
        }
        return Err(canonical);
    }
    if let Some(explicit) = explicit {
        let canonical = explicit.replace('*', "");
        if canonical == "equation" {
        } else if WIKIDOT_MATH_ENVIRONMENTS.contains(&canonical.as_str()) {
            return Ok((canonical, source.to_owned()));
        } else {
            return Err(canonical);
        }
    }
    if source.contains('&') || source.contains('\\') {
        Ok((str!("align"), source.to_owned()))
    } else {
        Ok((str!("equation"), source.to_owned()))
    }
}

fn whole_body_math_environment(source: &str) -> Option<(&str, &str)> {
    let rest = source.strip_prefix(r"\begin{")?;
    let brace = rest.find('}')?;
    let name = &rest[..brace];
    if name.is_empty()
        || !name
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'*')
    {
        return None;
    }
    rest[brace + 1..]
        .strip_suffix(&format!("\\end{{{name}}}"))
        .map(|inner| (name, inner))
}

/// Join math body lines the way Wikidot does: every run of spaces, tabs
/// and newlines becomes one space. Other characters (including the
/// non-breaking space) are kept verbatim.
fn join_wikidot_math_source(source: &str) -> String {
    source
        .split([' ', '\t', '\n', '\r'])
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn wikidot_math_number_will_render(
    environment: Option<&str>,
    latex_source: &str,
) -> bool {
    let source = join_wikidot_math_source(latex_source);
    resolve_wikidot_math_environment(environment, &source).is_ok()
}

fn wikidot_math_body_suppressed_by_raw(latex_source: &str) -> bool {
    !crate::wikidot_raw_escape::raw_escapes(latex_source).is_empty()
        || !crate::wikidot_raw_escape::rawold_escapes(latex_source).is_empty()
        || latex_source.contains("@@@@")
        || wikidot_math_body_contains_opaque_block(latex_source)
}

fn wikidot_math_body_contains_opaque_block(source: &str) -> bool {
    wikidot_math_body_has_line_block(source, "code")
        || wikidot_math_body_has_line_block(source, "html")
        || wikidot_math_body_has_iframe(source)
        || wikidot_math_body_has_date(source)
}

fn wikidot_math_body_has_line_block(source: &str, name: &str) -> bool {
    let lower = source.to_ascii_lowercase();
    let open_prefix = format!("[[{name}");
    let close_tag = format!("[[/{name}]]");
    let mut pos = 0;
    while let Some(rel) = lower[pos..].find(&open_prefix) {
        let start = pos + rel;
        pos = start + open_prefix.len();
        let at_line_start = start == 0 || lower.as_bytes()[start - 1] == b'\n';
        if !at_line_start {
            continue;
        }
        let after_name = &lower[pos..];
        let head_end = if after_name.starts_with("]]") {
            pos + 2
        } else if after_name
            .as_bytes()
            .first()
            .is_some_and(|byte| byte.is_ascii_whitespace())
        {
            let Some(rel_end) = after_name.find(']') else {
                continue;
            };
            if !after_name[rel_end..].starts_with("]]") {
                continue;
            }
            pos + rel_end + 2
        } else {
            continue;
        };
        let mut close_pos = head_end;
        while let Some(close_rel) = lower[close_pos..].find(&close_tag) {
            let close_end = close_pos + close_rel + close_tag.len();
            let trailing_ok = lower
                .as_bytes()
                .get(close_end)
                .is_none_or(|byte| byte.is_ascii_whitespace());
            if trailing_ok {
                return true;
            }
            close_pos = close_end;
        }
    }
    false
}

fn wikidot_math_body_has_iframe(source: &str) -> bool {
    const SCHEMES: &[&str] = &[
        "http://",
        "https://",
        "ftp://",
        "ftps://",
        "gopher://",
        "mms://",
        "mailto:",
        "news:",
    ];
    let lower = source.to_ascii_lowercase();
    let mut pos = 0;
    while let Some(rel) = lower[pos..].find("[[iframe") {
        let start = pos + rel;
        pos = start + "[[iframe".len();
        let rest = &lower[pos..];
        let trimmed = rest.trim_start_matches(|ch: char| ch.is_ascii_whitespace());
        if trimmed.len() == rest.len() {
            continue;
        }
        if SCHEMES.iter().any(|scheme| trimmed.starts_with(scheme))
            && trimmed.contains("]]")
        {
            return true;
        }
    }
    false
}

fn wikidot_math_body_has_date(source: &str) -> bool {
    let mut pos = 0;
    while let Some(rel) = source[pos..].find("[[date") {
        let start = pos + rel;
        pos = start + "[[date".len();
        let rest = &source[pos..];
        let line = rest.split('\n').next().unwrap_or(rest);
        let trimmed = line.trim_start_matches(|ch: char| ch.is_ascii_whitespace());
        if trimmed.len() == line.len() {
            continue;
        }
        if trimmed.starts_with("]]") {
            return true;
        }
        if line.len() - trimmed.len() >= 2 && trimmed.contains("]]") {
            return true;
        }
        let bytes = trimmed.as_bytes();
        let mut idx = usize::from(bytes.first() == Some(&b'-'));
        let digits_start = idx;
        while bytes.get(idx).is_some_and(u8::is_ascii_digit) {
            idx += 1;
        }
        if idx == digits_start {
            continue;
        }
        let after_number = &trimmed[idx..];
        if after_number.starts_with("]]")
            || (after_number.starts_with(|ch: char| ch.is_ascii_whitespace())
                && after_number.contains("]]"))
        {
            return true;
        }
    }
    false
}

struct WikidotMathBlock<'a, 't> {
    index: NonZeroUsize,
    environment: Option<&'a str>,
    latex_source: &'a str,
    open_elements: &'a [Element<'t>],
    label_spans: &'a [AttributeMap<'t>],
    suppress_number: bool,
    capture_eq: bool,
}

fn render_wikidot_math_block(ctx: &mut HtmlContext, block: WikidotMathBlock<'_, '_>) {
    let WikidotMathBlock {
        index,
        environment,
        latex_source,
        open_elements,
        label_spans,
        suppress_number,
        capture_eq,
    } = block;
    let source = join_wikidot_math_source(latex_source);
    match resolve_wikidot_math_environment(environment, &source) {
        Err(bad) => {
            ctx.html()
                .div()
                .attr(attr!("class" => "error-block"))
                .inner(|ctx| {
                    render_wikidot_error_message_with_spans(ctx, &bad, label_spans);
                });
        }
        Ok((environment, source)) => {
            let wrapped = if wikidot_math_body_suppressed_by_raw(latex_source) {
                String::new()
            } else if source.is_empty() {
                format!("\\begin{{{environment}}} \\end{{{environment}}}")
            } else {
                format!("\\begin{{{environment}}} {source} \\end{{{environment}}}")
            };
            let id = format!("equation-{index}");

            if capture_eq {
                ctx.push_raw_str("<ul>\n<li style=\"list-style: none\">");
                render_wikidot_equation_number_with_spans(
                    ctx,
                    index,
                    open_elements,
                    label_spans,
                );
                ctx.push_raw_str("</li>\n</ul>");
            } else if !suppress_number {
                render_wikidot_equation_number_with_spans(
                    ctx,
                    index,
                    open_elements,
                    label_spans,
                );
            }
            ctx.push_raw('\n');
            ctx.html()
                .div()
                .attr(attr!("class" => "math-equation", "id" => &id))
                .contents(&wrapped);
        }
    }
}

fn render_wikidot_error_message_with_spans(
    ctx: &mut HtmlContext,
    bad: &str,
    label_spans: &[AttributeMap],
) {
    let Some((attributes, remaining)) = label_spans.split_first() else {
        ctx.push_raw_str("Unsupported math environment \"");
        for character in bad.chars() {
            match character {
                '&' => ctx.push_raw_str("&amp;"),
                '<' => ctx.push_raw_str("&lt;"),
                '>' => ctx.push_raw_str("&gt;"),
                _ => ctx.push_raw(character),
            }
        }
        ctx.push_raw('"');
        return;
    };
    ctx.html().span().attr(attr!(;; attributes)).inner(|ctx| {
        render_wikidot_error_message_with_spans(ctx, bad, remaining);
    });
}

fn render_wikidot_equation_number_with_spans(
    ctx: &mut HtmlContext,
    index: NonZeroUsize,
    open_elements: &[Element],
    label_spans: &[AttributeMap],
) {
    let Some((attributes, remaining)) = label_spans.split_first() else {
        render_wikidot_equation_number(ctx, index, open_elements);
        return;
    };
    ctx.html().span().attr(attr!(;; attributes)).inner(|ctx| {
        render_wikidot_equation_number_with_spans(ctx, index, open_elements, remaining);
    });
}

pub(crate) fn render_wikidot_equation_number(
    ctx: &mut HtmlContext,
    index: NonZeroUsize,
    open_elements: &[Element],
) {
    let mut anchors = Vec::new();
    for element in open_elements {
        match element {
            Element::Anchor {
                elements,
                attributes,
                target,
            } => {
                debug_assert!(elements.iter().all(|element| matches!(
                    element,
                    Element::Partial(PartialElement::WikidotEmptyInlineOwner)
                )));
                anchors.push((attributes, target));
            }
            other => render_elements(ctx, std::slice::from_ref(other)),
        }
    }
    render_wikidot_equation_number_anchors(ctx, index, &anchors);
}

fn render_wikidot_equation_number_anchors(
    ctx: &mut HtmlContext,
    index: NonZeroUsize,
    anchors: &[(&AttributeMap, &Option<AnchorTarget>)],
) {
    let Some((&(attributes, target), rest)) = anchors.split_first() else {
        ctx.html()
            .span()
            .attr(attr!("class" => "equation-number"))
            .inner(|ctx| str_write!(ctx, "({index})"));
        return;
    };
    let target_value = match target {
        Some(target) => target.html_attr(),
        None => "",
    };
    ctx.html()
        .a()
        .attr(attr!(
            "href" => ""; if !attributes.get().contains_key("href"),
            "target" => target_value; if target.is_some();;
            attributes,
        ))
        .inner(|ctx| {
            render_wikidot_equation_number_anchors(ctx, index, rest);
        });
}

pub fn render_math_inline(ctx: &mut HtmlContext, latex_source: &str) {
    debug!("Rendering math inline (source '{latex_source}'");
    if ctx.layout().legacy() {
        let normalized = join_wikidot_math_source(latex_source);
        ctx.html()
            .span()
            .attr(attr!("class" => "math-inline"))
            .inner(|ctx| {
                ctx.push_raw('$');
                crate::render::html::escape::escape_wikidot_math(
                    ctx.buffer(),
                    &normalized,
                );
                ctx.push_raw('$');
            });
        return;
    }
    render_latex(ctx, None, None, latex_source, DisplayStyle::Inline);
}

fn render_latex(
    ctx: &mut HtmlContext,
    name: Option<&str>,
    index: Option<NonZeroUsize>,
    latex_source: &str,
    display: DisplayStyle,
) {
    let (html_tag, wj_type, _error_type) = match display {
        DisplayStyle::Block => ("div", "wj-math-block", "wj-error-block"),
        DisplayStyle::Inline => ("span", "wj-math-inline", "wj-error-inline"),
    };

    ctx.html()
        .tag(html_tag)
        .attr(attr!(
            "class" => "wj-math " wj_type,
            "data-name" => name.unwrap_or(""); if name.is_some(),
        ))
        .inner(|ctx| {
            if let Some(index) = index {
                ctx.html()
                    .span()
                    .attr(attr!("class" => "wj-equation-number"))
                    .inner(|ctx| {
                        let class = "wj-equation-paren wj-equation-paren-open";
                        ctx.html()
                            .span()
                            .attr(attr!("class" => class))
                            .inner(|ctx| ctx.push_raw('('));

                        str_write!(ctx, "{index}");

                        let class = "wj-equation-paren wj-equation-paren-close";
                        ctx.html()
                            .span()
                            .attr(attr!("class" => class))
                            .inner(|ctx| ctx.push_raw(')'));
                    });
            }

            ctx.html()
                .code()
                .attr(attr!(
                    "class" => "wj-math-source wj-hidden",
                    "aria-hidden" => "true",
                ))
                .contents(latex_source);

            cfg_if! {
                if #[cfg(feature = "mathml")] {
                    match latex_to_mathml(latex_source, display) {
                        Ok(mathml) => {
                            debug!("Processed LaTeX -> MathML");

                            let mathml = sanitize_mathml(&mathml);

                            ctx.html()
                                .element("wj-math-ml")
                                .attr(attr!("class" => "wj-math-ml"))
                                .inner(|ctx| ctx.push_raw_str(&mathml));
                        }
                        Err(error) => {
                            warn!("Error processing LaTeX -> MathML: {error}");
                            let error = str!(error);

                            ctx.html()
                                .span()
                                .attr(attr!("class" => _error_type))
                                .contents(error);
                        }
                    }
                }
            }
        });
}

#[cfg(feature = "mathml")]
fn sanitize_mathml(mathml: &str) -> String {
    let mut output = String::with_capacity(mathml.len());
    let mut stack = Vec::new();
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

        match parse_mathml_tag(raw_tag) {
            Some(MathmlTag::Open {
                name,
                attributes,
                self_closing,
            }) => {
                output.push('<');
                output.push_str(name);
                output.push_str(&attributes);

                if self_closing {
                    output.push_str("/>");
                    offset = tag_end + 1;
                    continue;
                }

                output.push('>');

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
fn parse_mathml_tag(raw_tag: &str) -> Option<MathmlTag> {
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
fn mathml_text_tag(tag: &str) -> bool {
    matches!(tag, "mi" | "mn" | "mo" | "mtext")
}

pub fn render_equation_reference(ctx: &mut HtmlContext, name: &str) {
    debug!("Rendering equation reference (name '{name}')");

    if ctx.layout().legacy() {
        let index = ctx.get_named_equation(name);
        let target = index.map_or_else(String::new, |index| index.to_string());
        let onclick =
            format!("WIKIDOT.page.utils.scrollToReference('equation-{target}')");
        ctx.html()
            .a()
            .attr(attr!(
                "class" => "eref",
                "href" => "javascript:;",
            ))
            .attr_wikidot_attribute("onclick", &onclick)
            .inner(|ctx| {
                if let Some(index) = index {
                    str_write!(ctx, "{index}");
                }
            });
        return;
    }

    ctx.html()
        .span()
        .attr(attr!("class" => "wj-equation-ref"))
        .inner(|ctx| {
            ctx.html()
                .element("wj-equation-ref-marker")
                .attr(attr!(
                    "class" => "wj-equation-ref-marker",
                    "type" => "button",
                    "data-name" => name,
                ))
                .contents(name);

            ctx.html().span().attr(attr!(
                "class" => "wj-equation-ref-tooltip",
                "aria-hidden" => "true",
            ));
        });
}

/// Pre-register every Wikidot equation in render order so forward
/// `[[eref]]` references resolve to the numbers the renderer assigns.
///
/// Live Wikidot numbers `[[math]]` blocks in source order: its math rule runs
/// before the footnote rule moves footnote bodies to the footer, so a body's
/// equations take their numbers at the footnote reference.
pub fn preregister_wikidot_equations(ctx: &mut HtmlContext, tree: &SyntaxTree) {
    let order = crate::tree::wikidot_equation_order(
        &tree.elements,
        ctx.footnotes(),
        &tree.bibliographies,
        tree.needs_footnote_block,
    );
    for (name, index) in order.named {
        ctx.register_named_equation(&name, index);
    }
    for (element, index) in order.assigned {
        ctx.assign_wikidot_equation_number(element, index);
    }
    ctx.continue_equation_index_at(order.next);
}

#[cfg(all(test, feature = "mathml"))]
mod tests {
    use super::sanitize_mathml;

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

    include!("../../../../verification/render/emission/mathml.rs");
}

#[cfg(test)]
mod error_quote_tests {
    use super::{MathBlockRender, render_math_block};
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::Handle;
    use crate::render::html::HtmlContext;
    use crate::settings::{WikitextMode, WikitextSettings};
    use crate::tree::BibliographyList;

    #[test]
    fn rejected_math_environment_preserves_quote_characters_verbatim() {
        let page_info = PageInfo::dummy();
        let handle = Handle;
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        let bibliographies = BibliographyList::new();
        let mut ctx = HtmlContext::new(
            &page_info,
            &handle,
            &settings,
            &[],
            &[],
            &bibliographies,
            0,
        );

        render_math_block(
            &mut ctx,
            MathBlockRender {
                assigned_index: None,
                name: None,
                latex_source: "x",
                environment: Some("bad\"'env"),
                open_elements: &[],
                label_spans: &[],
                suppress_number: false,
                capture_eq: false,
            },
        );
        let html = ctx.buffer().clone();

        assert!(html.contains(r#"class="error-block""#), "{html}");
        assert!(html.contains("bad\"'env"), "{html}");
    }

    /// Live-pinned against P5 (`p5-opaque-audit-20261208-135353-b3e40dfd`, rev 0 / 1548881482):
    /// `p19_math_raw_inside`, `p20_math_rawold_inside`, and `p18_math_starred_envs`.
    #[test]
    fn wikidot_math_raw_and_rawold_inside_empty_equation_div_and_consecutive_newline() {
        use crate::render::{Render, html::HtmlRender};

        let render = |source: &str| {
            let page_info = PageInfo::dummy();
            let settings =
                WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
            let mut text = source.to_owned();
            crate::preprocess_for_layout(&mut text, Layout::Wikidot);
            let tokenization = crate::tokenize(&text);
            let (tree, _) = crate::parse(&tokenization, &page_info, &settings).into();
            HtmlRender.render(&tree, &page_info, &settings).body
        };

        assert_eq!(
            render("[[math]]\nx + @@y@@\n[[/math]]"),
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\"></div>",
        );
        assert_eq!(
            render("[[math]]\nx + ``y``\n[[/math]]"),
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\"></div>",
        );
        assert_eq!(
            render("[[math]]\nx + @<y>@\n[[/math]]"),
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\"></div>",
        );
        assert_eq!(
            render("[[math]]\n@@unclosed\n[[/math]]"),
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} @@unclosed \\end{equation}</div>",
        );
        assert_eq!(
            render("[[math]]\n``it's``\n[[/math]]"),
            "<span class=\"equation-number\">(1)</span>\n<div class=\"math-equation\" id=\"equation-1\">\\begin{equation} ``it's`` \\end{equation}</div>",
        );
        assert_eq!(
            render(
                "[[math type=\"align*\"]]\na &= b\n[[/math]]\n[[math]]\n\\begin{gather*} c \\\\ d \\end{gather*}\n[[/math]]"
            ),
            concat!(
                "<span class=\"equation-number\">(1)</span>\n",
                "<div class=\"math-equation\" id=\"equation-1\">\\begin{align} a &amp;= b \\end{align}</div>\n",
                "<span class=\"equation-number\">(2)</span>\n",
                "<div class=\"math-equation\" id=\"equation-2\">\\begin{gather} c \\\\ d \\end{gather}</div>",
            ),
        );
    }
}

#[cfg(test)]
mod inline_math_whitespace_tests {
    use crate::data::PageInfo;
    use crate::layout::Layout;
    use crate::render::{Render, html::HtmlRender};
    use crate::settings::{WikitextMode, WikitextSettings};

    #[test]
    fn wikidot_inline_math_collapses_ascii_whitespace_runs() {
        let mut text = "[[$ a [!-- comment --] b   c\td $]]".to_string();
        let page_info = PageInfo::dummy();
        let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
        crate::preprocess_for_layout(&mut text, settings.layout);
        let tokens = crate::tokenize(&text);
        let (tree, _) = crate::parse(&tokens, &page_info, &settings).into();
        let html = HtmlRender.render(&tree, &page_info, &settings).body;
        assert_eq!(html, "<p><span class=\"math-inline\">$a b c d$</span></p>");
    }
}
