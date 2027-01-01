/*
 * includes/test.rs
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

use super::{
    DebugIncluder, FetchedPage, IncludeApplyError, IncludeExclusion, IncludeRef,
    IncludeScan, Includer, PageRef, apply_includes, include, scan_includes,
};
use ftml_core::layout::Layout;
use ftml_core::settings::{WikitextMode, WikitextSettings};
use ftml_core::wikidot_literal::LiteralRegionKind;
use std::borrow::Cow;
use std::convert::Infallible;

#[derive(Debug)]
struct FixedContentIncluder(&'static str);

impl<'t> Includer<'t> for FixedContentIncluder {
    type Error = Infallible;

    fn include_pages(
        &mut self,
        includes: &[IncludeRef<'t>],
    ) -> Result<Vec<FetchedPage<'t>>, Self::Error> {
        Ok(includes
            .iter()
            .map(|include| FetchedPage {
                page_ref: include.page_ref().clone(),
                content: Some(Cow::Borrowed(self.0)),
            })
            .collect())
    }

    fn no_such_include(
        &mut self,
        _page_ref: &PageRef,
    ) -> Result<Cow<'t, str>, Self::Error> {
        panic!("missing page rendering is not reached for fixed content")
    }
}

fn include_with_fixed_content(source: &str, content: &'static str) -> String {
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let (output, _pages) = include(
        source,
        &settings,
        FixedContentIncluder(content),
        || unreachable!(),
    )
    .expect("include failed");
    output
}

#[test]
fn multiline_self_referencing_argument_uses_later_fallback() {
    let source = concat!(
        "[[include component:backend\n",
        "ifprot={$ifprot}\n",
        "|ifprot=0\n",
        "|nohide=true\n",
        "|nohide=0\n",
        "]]",
    );

    assert_eq!(
        include_with_fixed_content(source, "ifprot={$ifprot} nohide={$nohide}"),
        "ifprot=0 nohide=true",
    );
}

#[test]
fn include_arguments_substitute_as_a_sequential_fold() {
    const TARGET: &str = "A is {$a}.\nB is {$b}.\nM is {$marker}.\nTARGET-END";

    for (arguments, expected) in [
        (
            "a=HELLO | marker={$a}",
            "A is HELLO.\nB is {$b}.\nM is {$a}.\nTARGET-END",
        ),
        (
            "marker={$a} | a=LATE",
            "A is LATE.\nB is {$b}.\nM is LATE.\nTARGET-END",
        ),
        ("k=marker | {$k}=KEYVAL", TARGET),
        ("marker={$marker}", TARGET),
        (
            "a={$b} | b={$a} | marker={$a}",
            "A is {$a}.\nB is {$a}.\nM is {$a}.\nTARGET-END",
        ),
        (
            "marker={$nope}",
            "A is {$a}.\nB is {$b}.\nM is {$nope}.\nTARGET-END",
        ),
        (
            "a={$b} | b={$c} | c=DEEP | marker={$a}",
            "A is DEEP.\nB is DEEP.\nM is {$a}.\nTARGET-END",
        ),
        ("marker=", TARGET),
        (
            "marker=FIRST | marker=SECOND",
            "A is {$a}.\nB is {$b}.\nM is FIRST.\nTARGET-END",
        ),
        (
            "a=X | marker=pre-{$a}-post",
            "A is X.\nB is {$b}.\nM is pre-{$a}-post.\nTARGET-END",
        ),
        (
            "a=X | marker={$a}{$a}",
            "A is X.\nB is {$b}.\nM is {$a}{$a}.\nTARGET-END",
        ),
        (
            "b=B | marker={$b}",
            "A is {$a}.\nB is B.\nM is {$b}.\nTARGET-END",
        ),
        (
            "marker= | marker=SECOND",
            "A is {$a}.\nB is {$b}.\nM is SECOND.\nTARGET-END",
        ),
        (
            "marker={$marker}X | marker=SECOND",
            "A is {$a}.\nB is {$b}.\nM is SECONDX.\nTARGET-END",
        ),
    ] {
        let source = format!("[[include target | {arguments}]]");
        assert_eq!(
            include_with_fixed_content(&source, TARGET),
            expected,
            "{source}",
        );
    }
}

#[test]
fn self_referential_argument_prefix_is_not_reexpanded() {
    let source = "[[include component:earthworm | class=earthworm--anth24 {$class}]]";
    let (include, end) =
        super::parse::parse_include_block(source, 0).expect("valid include");

    assert_eq!(end, source.len());
    assert_eq!(
        include
            .variables()
            .get("class")
            .map(|value| value.trim_end()),
        Some("earthworm--anth24 {$class}"),
    );
}

#[test]
fn includes() {
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);

    macro_rules! test {
        ($text:expr, $expected:expr $(,)?) => {{
            let mut text = str!($text);
            let result = include(
                &mut text,
                &settings,
                DebugIncluder::first_missing(),
                || panic!(),
            );
            let (output, actual) = result.expect("Fetching pages failed");
            let expected = $expected;

            println!("Input:  '{}'", $text);
            println!("Output: '{}'", &output);
            println!("Pages (actual):   {:?}", &actual);
            println!("Pages (expected): {:?}", &expected);
            println!();

            assert_eq!(
                &actual, &expected,
                "Actual pages to include doesn't match expected"
            );
        }};
    }

    test!("", vec![]);
    test!("[[include page]]", vec![PageRef::page_only("page")]);
    test!("[[include page ]]", vec![PageRef::page_only("page")]);
    test!("[[include page ]]", vec![PageRef::page_only("page")]);
    test!("[[ include page ]]", vec![]);
    test!("[[include page |]]", vec![PageRef::page_only("page")]);
    test!("[[include page | ]]", vec![PageRef::page_only("page")]);
    test!("[[include page ||]]", vec![PageRef::page_only("page")]);
    test!("[[include page || ]]", vec![PageRef::page_only("page")]);

    test!("[[include PAGE]]", vec![PageRef::page_only("PAGE")]);
    test!("[[include PAGE ]]", vec![PageRef::page_only("PAGE")]);
    test!("[[include PAGE ]]", vec![PageRef::page_only("PAGE")]);
    test!("[[ include PAGE ]]", vec![]);

    test!("[[include pa[!--x--]ge]]", vec![]);
    test!("[[include [!--x--]page]]", vec![]);
    test!("[[include page[!--x--]]]", vec![]);
    test!("[[include page[!--x--] | a=b]]", vec![]);
    test!(
        "[[include page [!--x--] | a=b]]",
        vec![PageRef::page_only("page")],
    );
    test!("[[include pa[[iftags +x]]ge[[/iftags]]]]", vec![]);

    test!("[[include apple a =1]]", vec![PageRef::page_only("apple")]);
    test!("[[include apple a= 1]]", vec![PageRef::page_only("apple")]);
    test!("[[include apple a = 1]]", vec![PageRef::page_only("apple")]);
    test!(
        "[[include apple a = 1 ]]",
        vec![PageRef::page_only("apple")],
    );
    test!(
        "[[include apple  a = 1 ]]",
        vec![PageRef::page_only("apple")],
    );

    test!("[[include banana a=1]]", vec![PageRef::page_only("banana")]);
    test!(
        "[[include banana a=1|]]",
        vec![PageRef::page_only("banana")],
    );
    test!(
        "[[include banana a=1||]]",
        vec![PageRef::page_only("banana")],
    );
    test!(
        "[[include banana a=1| |]]",
        vec![PageRef::page_only("banana")],
    );
    test!(
        "[[include banana a=1|||]]",
        vec![PageRef::page_only("banana")],
    );
    test!(
        "[[include banana a=1| |  |]]",
        vec![PageRef::page_only("banana")],
    );
    test!(
        "[[include banana a=1 |]]",
        vec![PageRef::page_only("banana")],
    );
    test!(
        "[[include banana a=1 ||]]",
        vec![PageRef::page_only("banana")],
    );
    test!(
        "[[include banana a=1 | |]]",
        vec![PageRef::page_only("banana")],
    );
    test!(
        "[[include banana |a=1]]",
        vec![PageRef::page_only("banana")],
    );
    test!(
        "[[include banana ||a=1]]",
        vec![PageRef::page_only("banana")],
    );
    test!(
        "[[include banana | |a=1]]",
        vec![PageRef::page_only("banana")],
    );
    test!(
        "[[include banana | a=1]]",
        vec![PageRef::page_only("banana")],
    );
    test!(
        "[[include banana || a=1]]",
        vec![PageRef::page_only("banana")],
    );
    test!(
        "[[include banana |a=1|]]",
        vec![PageRef::page_only("banana")],
    );
    test!(
        "[[include banana ||a=1|]]",
        vec![PageRef::page_only("banana")],
    );
    test!(
        "[[include banana | a=1|]]",
        vec![PageRef::page_only("banana")],
    );
    test!(
        "[[include banana || a=1|]]",
        vec![PageRef::page_only("banana")],
    );
    test!(
        "[[include banana |a=1 |]]",
        vec![PageRef::page_only("banana")],
    );
    test!(
        "[[include banana |a=1 ||]]",
        vec![PageRef::page_only("banana")],
    );
    test!(
        "[[include banana ||a=1 |]]",
        vec![PageRef::page_only("banana")],
    );
    test!(
        "[[include banana ||a=1 ||]]",
        vec![PageRef::page_only("banana")],
    );
    test!(
        "[[include banana | a=1 |]]",
        vec![PageRef::page_only("banana")],
    );
    test!(
        "[[include banana | a=1 ||]]",
        vec![PageRef::page_only("banana")],
    );
    test!(
        "[[include banana || a=1 |]]",
        vec![PageRef::page_only("banana")],
    );
    test!(
        "[[include banana || a=1 ||]]",
        vec![PageRef::page_only("banana")],
    );

    test!(
        "[[include cherry a=1|b=2]]",
        vec![PageRef::page_only("cherry")],
    );
    test!(
        "[[include cherry a=1||b=2]]",
        vec![PageRef::page_only("cherry")],
    );
    test!(
        "[[include cherry a=1|b=2|]]",
        vec![PageRef::page_only("cherry")],
    );
    test!(
        "[[include cherry a=1|b=2||]]",
        vec![PageRef::page_only("cherry")],
    );
    test!(
        "[[include cherry a=1||b=2|]]",
        vec![PageRef::page_only("cherry")],
    );
    test!(
        "[[include cherry a=1||b=2||]]",
        vec![PageRef::page_only("cherry")],
    );
    test!(
        "[[include cherry a=1 |b=2 |]]",
        vec![PageRef::page_only("cherry")],
    );
    test!(
        "[[include cherry a=1 |b=2 ||]]",
        vec![PageRef::page_only("cherry")],
    );
    test!(
        "[[include cherry a=1 ||b=2 |]]",
        vec![PageRef::page_only("cherry")],
    );
    test!(
        "[[include cherry |a=1|b=2]]",
        vec![PageRef::page_only("cherry")],
    );
    test!(
        "[[include cherry |a=1||b=2]]",
        vec![PageRef::page_only("cherry")],
    );
    test!(
        "[[include cherry ||a=1|b=2]]",
        vec![PageRef::page_only("cherry")],
    );
    test!(
        "[[include cherry | a=1| b=2]]",
        vec![PageRef::page_only("cherry")],
    );
    test!(
        "[[include cherry | a=1|| b=2]]",
        vec![PageRef::page_only("cherry")],
    );
    test!(
        "[[include cherry || a=1| b=2]]",
        vec![PageRef::page_only("cherry")],
    );
    test!(
        "[[include cherry |a=1|b=2|]]",
        vec![PageRef::page_only("cherry")],
    );
    test!(
        "[[include cherry |a=1|b=2|]]",
        vec![PageRef::page_only("cherry")],
    );
    test!(
        "[[include cherry |a=1|b=2||]]",
        vec![PageRef::page_only("cherry")],
    );
    test!(
        "[[include cherry |a=1||b=2|]]",
        vec![PageRef::page_only("cherry")],
    );
    test!(
        "[[include cherry ||a=1|b=2|]]",
        vec![PageRef::page_only("cherry")],
    );
    test!(
        "[[include cherry ||a=1||b=2||]]",
        vec![PageRef::page_only("cherry")],
    );
    test!(
        "[[include cherry | a=1| b=2|]]",
        vec![PageRef::page_only("cherry")],
    );
    test!(
        "[[include cherry |a=1 |b=2 |]]",
        vec![PageRef::page_only("cherry")],
    );
    test!(
        "[[include cherry | a=1 | b=2 |]]",
        vec![PageRef::page_only("cherry")],
    );

    test!(
        "[[include durian a=1|b=2|C=**]]",
        vec![PageRef::page_only("durian")],
    );
    test!(
        "[[include durian a=1|b=2|C=**|]]",
        vec![PageRef::page_only("durian")],
    );
    test!(
        "[[include durian a=1 |b=2 |C=** |]]",
        vec![PageRef::page_only("durian")],
    );
    test!(
        "[[include durian |a=1|b=2|C=**]]",
        vec![PageRef::page_only("durian")],
    );
    test!(
        "[[include durian | a=1| b=2| C=**]]",
        vec![PageRef::page_only("durian")],
    );
    test!(
        "[[include durian |a=1|b=2|C=**|]]",
        vec![PageRef::page_only("durian")],
    );
    test!(
        "[[include durian | a=1| b=2| C=**|]]",
        vec![PageRef::page_only("durian")],
    );
    test!(
        "[[include durian |a=1 |b=2 |C=** |]]",
        vec![PageRef::page_only("durian")],
    );
    test!(
        "[[include durian | a=1 | b=2 | C=** ]]",
        vec![PageRef::page_only("durian")],
    );

    test!(
        "[[include component:my-thing]]",
        vec![PageRef::page_only("component:my-thing")],
    );
    test!(
        "[[include :scp-wiki:main]]",
        vec![PageRef::page_and_site("scp-wiki", "main")],
    );
    test!(
        "[[include :scp-wiki:component:my-thing]]",
        vec![PageRef::page_and_site("scp-wiki", "component:my-thing")],
    );
    test!(
        "[[include :scp-wiki:deleted:protected:component:magic]]",
        vec![PageRef::page_and_site(
            "scp-wiki",
            "deleted:protected:component:magic"
        )],
    );

    test!(
        "A\n[[include B]]\nC\n[[include D]]\nE\n[[include F]]\nG",
        vec![
            PageRef::page_only("B"),
            PageRef::page_only("D"),
            PageRef::page_only("F"),
        ],
    );
    test!(
        "[[include my-page]]\n[[include :scp-wiki:theme:black-highlighter-theme]]\n",
        vec![
            PageRef::page_only("my-page"),
            PageRef::page_and_site("scp-wiki", "theme:black-highlighter-theme"),
        ],
    );

    test!("[[include page\n]]", vec![PageRef::page_only("page")]);
    test!(
        "[[include component:multi-line | contents= \nSome content here \nMore stuff]]",
        vec![PageRef::page_only("component:multi-line")],
    );
    test!(
        "[[include component:multi-line argument=x | contents= \nSome content here \nMore stuff \n|]]",
        vec![PageRef::page_only("component:multi-line")],
    );
    test!(
        "[[include component:multi-line | contents= \nSome content here\nMore stuff\n]]",
        vec![PageRef::page_only("component:multi-line")],
    );
    test!(
        "[[include component:multi-line | contents=\nSome content here\nMore stuff\n]]",
        vec![PageRef::page_only("component:multi-line")],
    );
    test!(
        "My wonderful page!\n\n[[include component:info-ayers\n\tlang=en |\n\tpage=scp-xxxx |\n\tauthorPage=http://scpwiki.com/main |\n\tcomments=\n**SCP-XXXX:** My amazing skip \n**Author:** [[*user Username]] \n]]",
        vec![PageRef::page_only("component:info-ayers")],
    );
    test!(
        "My other wonderful page!\n\n[[include component:info-ayers\n\t|lang=en\n\t|page=scp-xxxx\n\t|authorPage=http://scpwiki.com/main\n\t|comments=\n**SCP-XXXX:** My amazing skip \n**Author:** [[*user Username]] \n]]",
        vec![PageRef::page_only("component:info-ayers")],
    );

    test!("other text", vec![]);
    test!("include]]", vec![]);
    test!("[[include", vec![]);
    test!("[[include]]", vec![]);
    test!("[[include ]]", vec![]);
    test!("[[ include]]", vec![]);
    test!("[[include :page]]", vec![PageRef::page_only("page")]);
    test!("[[include ::page]]", vec![PageRef::page_only("page")]);
    test!("[[include :::page]]", vec![PageRef::page_only("page")]);
    test!("[[include :site:]]", vec![PageRef::page_only("site")]);
    test!("[[include :::]]", vec![PageRef::page_only("")]);

    test!(
        "[[include component:multi-line | contents= \nSome content here \nMore stuff",
        vec![],
    );
}

#[test]
fn include_inside_comment_respects_line_start_precedence() {
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let source = "[!--\n[[include leaf]]\n--]\n[[include live]]";
    let scanned = scan_includes(source, &settings);
    assert_eq!(
        scanned
            .iter()
            .map(|scanned| scanned.include.page_ref().page())
            .collect::<Vec<_>>(),
        ["leaf", "live"],
    );
    assert_eq!(&source[scanned[0].range.clone()], "[[include leaf]]");
    assert_eq!(&source[scanned[1].range.clone()], "[[include live]]");
    assert_eq!(scanned[0].range.start, 5);

    let inline = "[!-- [[include hidden]] --]\n[[include live]]";
    let scanned = scan_includes(inline, &settings);
    assert_eq!(
        scanned
            .iter()
            .map(|scanned| scanned.include.page_ref().page())
            .collect::<Vec<_>>(),
        ["live"],
    );
    let output = include_with_fixed_content(inline, "INCLUDED");
    assert_eq!(output, "[!-- [[include hidden]] --]\n\nINCLUDED");
}

#[test]
fn comment_inside_include_arguments_stays_with_outer_include() {
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let source = concat!(
        "[[include outer\n",
        "| marker=[!--\n",
        "[[include hidden]]\n",
        "--]\n",
        "]]\n",
        "[[include live]]",
    );
    let scanned = scan_includes(source, &settings);
    assert_eq!(
        scanned
            .iter()
            .map(|scanned| scanned.include.page_ref().page())
            .collect::<Vec<_>>(),
        ["outer", "live"],
    );
    assert!(
        scanned[0]
            .include
            .variables()
            .get("marker")
            .is_some_and(|value| value.contains("[[include hidden"))
    );
    let hidden_end =
        source.find("[[include hidden]]").unwrap() + "[[include hidden]]".len();
    assert_eq!(scanned[0].range, 0..hidden_end);
}

#[test]
fn unterminated_comment_before_include_keeps_line_start_include() {
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let source = "[!-- open\n[[include leaf]]";
    let scanned = scan_includes(source, &settings);
    assert_eq!(scanned.len(), 1);
    assert_eq!(scanned[0].include.page_ref(), &PageRef::page_only("leaf"));

    let inline = "[!-- open [[include hidden]]";
    assert!(scan_includes(inline, &settings).is_empty());
}

#[test]
fn literal_regions_hide_include_markers() {
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let source = concat!(
        "[[code]]\n",
        "[[include code-hidden]]\n",
        "[[/code]]\n",
        "[[html]]\n",
        "[[include html-hidden]]\n",
        "[[/html]]\n",
        "[[raw]]\n",
        "[[include raw-hidden]]\n",
        "[[/raw]]\n",
        "[[form]]\n",
        "[[include form-hidden]]\n",
        "[[/form]]\n",
        "[[include live]]",
    );
    let scanned = scan_includes(source, &settings);
    assert_eq!(
        scanned
            .iter()
            .map(|scanned| scanned.include.page_ref().page())
            .collect::<Vec<_>>(),
        ["live"],
    );
    let (output, _) = include(
        source,
        &settings,
        FixedContentIncluder("INCLUDED"),
        || unreachable!(),
    )
    .expect("include failed");
    assert_eq!(output.matches("INCLUDED").count(), 1);
    assert!(output.contains("[[include code-hidden]]"));
    assert!(output.contains("[[include html-hidden]]"));
    assert!(output.contains("[[include raw-hidden]]"));
    assert!(output.contains("[[include form-hidden]]"));

    let wikidot = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    assert_eq!(
        scan_includes(source, &wikidot)
            .iter()
            .map(|scanned| scanned.include.page_ref().page())
            .collect::<Vec<_>>(),
        [
            "code-hidden",
            "html-hidden",
            "raw-hidden",
            "form-hidden",
            "live"
        ],
    );

    let comment = "[!--\n[[include leaf]]\n--]\n[[include live]]";
    assert_eq!(
        scan_includes(comment, &settings)
            .iter()
            .map(|scanned| scanned.include.page_ref().page())
            .collect::<Vec<_>>(),
        ["leaf", "live"],
    );
}

#[test]
fn scan_includes_returns_typed_selectors_and_respects_disabled_syntax() {
    let wikijump = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let source =
        "[[include :site:cat:box@rev=10 |label=Example]]\n[[include box{License}]]";
    let scanned = scan_includes(source, &wikijump);
    assert_eq!(scanned.len(), 2);
    assert_eq!(scanned[0].include.revision(), Some(10));
    assert_eq!(scanned[0].include.section(), None);
    assert_eq!(
        scanned[0].include.variables().get("label").map(Cow::as_ref),
        Some("Example")
    );
    assert_eq!(scanned[1].include.revision(), None);
    assert_eq!(scanned[1].include.section(), Some("license"));
    let second_start = source.find("[[include box{License}]]").unwrap();
    assert_eq!(
        scanned[1].range,
        second_start..second_start + "[[include box{License}]]".len()
    );

    let disabled = WikitextSettings::from_mode(WikitextMode::ForumPost, Layout::Wikidot);
    assert!(scan_includes(source, &disabled).is_empty());
}

#[derive(Debug)]
struct PanicIncluder;

impl<'t> Includer<'t> for PanicIncluder {
    type Error = &'static str;

    fn include_pages(
        &mut self,
        _includes: &[IncludeRef<'t>],
    ) -> Result<Vec<FetchedPage<'t>>, Self::Error> {
        panic!("includer should not be called when page syntax is disabled");
    }

    fn no_such_include(
        &mut self,
        _page_ref: &PageRef,
    ) -> Result<Cow<'t, str>, Self::Error> {
        panic!("includer should not be called when page syntax is disabled");
    }
}

#[test]
fn include_is_noop_when_page_syntax_is_disabled() {
    let settings = WikitextSettings::from_mode(WikitextMode::ForumPost, Layout::Wikidot);
    let input = "A [[include component:box name=Alice]] B";

    let (output, pages) = include(
        input,
        &settings,
        PanicIncluder,
        || "invalid include response",
    )
    .expect("include should not fail when page syntax is disabled");

    assert_eq!(output, input);
    assert!(pages.is_empty());
}

#[derive(Debug)]
struct EmptyResponseIncluder;

impl<'t> Includer<'t> for EmptyResponseIncluder {
    type Error = &'static str;

    fn include_pages(
        &mut self,
        _includes: &[IncludeRef<'t>],
    ) -> Result<Vec<FetchedPage<'t>>, Self::Error> {
        Ok(Vec::new())
    }

    fn no_such_include(
        &mut self,
        _page_ref: &PageRef,
    ) -> Result<Cow<'t, str>, Self::Error> {
        panic!("missing page rendering is not reached for response count mismatches");
    }
}

#[test]
fn include_rejects_includer_result_count_mismatch() {
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let result = include(
        "[[include page]]",
        &settings,
        EmptyResponseIncluder,
        || "invalid include response",
    );

    assert_eq!(result.unwrap_err(), "invalid include response");
}

#[derive(Debug)]
struct MismatchedPageIncluder;

impl<'t> Includer<'t> for MismatchedPageIncluder {
    type Error = &'static str;

    fn include_pages(
        &mut self,
        _includes: &[IncludeRef<'t>],
    ) -> Result<Vec<FetchedPage<'t>>, Self::Error> {
        Ok(vec![FetchedPage {
            page_ref: PageRef::page_only("other"),
            content: Some(Cow::Borrowed("ignored")),
        }])
    }

    fn no_such_include(
        &mut self,
        _page_ref: &PageRef,
    ) -> Result<Cow<'t, str>, Self::Error> {
        panic!("missing page rendering is not reached for page ref mismatches");
    }
}

#[test]
fn include_rejects_includer_page_ref_mismatch() {
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let result = include(
        "[[include page]]",
        &settings,
        MismatchedPageIncluder,
        || "invalid include response",
    );

    assert_eq!(result.unwrap_err(), "invalid include response");
}

#[test]
fn include_swallowed_by_multiline_argument_does_not_overlap() {
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let text = "[[include component:info\n\
                |comments=some text\n\
                ----\n\
                [[include :scp-wiki:more-by:someone]]\n\
                trailing text after the block\n";

    let (output, pages) = include(
        text,
        &settings,
        DebugIncluder::first_missing(),
        || unreachable!(),
    )
    .expect("include failed");

    assert_eq!(pages, vec![PageRef::page_only("component:info")]);
    assert!(
        output.contains("trailing text after the block"),
        "text after the block must survive substitution: {output}"
    );
    assert!(
        !output.contains("[[include component:info"),
        "outer include block must be substituted: {output}"
    );
}

#[test]
fn include_after_a_failed_candidate_expands_on_the_next_line() {
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let input =
        "[[include bad.page\n[[include muse-probe-audit-g13-target | marker=SURVIVED]]";

    let (output, pages) = include(
        input,
        &settings,
        DebugIncluder::all_present(),
        || unreachable!(),
    )
    .expect("include failed");

    assert_eq!(
        pages,
        vec![PageRef::page_only("muse-probe-audit-g13-target")],
    );
    assert_eq!(
        output,
        "[[include bad.page\n\n<INCLUDED-PAGE muse-probe-audit-g13-target {\"marker\" => \"SURVIVED\"}>",
    );
}

#[test]
fn include_after_an_unterminated_candidate_expands_on_the_next_line() {
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let input = "[[include muse-probe-g14-target]]x\n[[include other-page]]\nY";

    let (output, pages) = include(
        input,
        &settings,
        DebugIncluder::all_present(),
        || unreachable!(),
    )
    .expect("include failed");

    assert_eq!(pages, vec![PageRef::page_only("other-page")]);
    assert!(
        output.starts_with("[[include muse-probe-g14-target]]x\n"),
        "failed candidate line must stay literal: {output}",
    );
    assert!(
        output.contains("<INCLUDED-PAGE other-page {}>"),
        "second line include must expand: {output}",
    );
    assert!(
        output.ends_with("Y"),
        "trailing text must survive: {output}"
    );
}

#[test]
fn includes_after_repeated_failed_candidates_expand() {
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let input =
        "[[include bad.page\n[[include also.bad\n[[include muse-probe-audit-g13-target]]";

    let (output, pages) = include(
        input,
        &settings,
        DebugIncluder::all_present(),
        || unreachable!(),
    )
    .expect("include failed");

    assert_eq!(
        pages,
        vec![PageRef::page_only("muse-probe-audit-g13-target")],
    );
    assert!(
        output.starts_with("[[include bad.page\n[[include also.bad\n"),
        "failed candidate lines must stay literal: {output}",
    );
    assert!(
        output.contains("<INCLUDED-PAGE muse-probe-audit-g13-target {}>"),
        "third line include must expand: {output}",
    );
}

#[test]
fn include_on_a_failed_candidates_own_line_stays_literal() {
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let input = "[[include bad.page]] same line [[include muse-probe-audit-g13-target]]";

    let (output, pages) = include(
        input,
        &settings,
        DebugIncluder::all_present(),
        || unreachable!(),
    )
    .expect("include failed");

    assert!(pages.is_empty());
    assert_eq!(output, input);
}

#[test]
fn tight_quoted_include_is_not_consumed_by_the_include_scanner() {
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let input = "BEFORE\n>[[include muse-probe-g14-target |x=1]]\nAFTER\n";

    let (output, pages) = include(
        input,
        &settings,
        DebugIncluder::first_missing(),
        || unreachable!(),
    )
    .expect("tight quoted include should reach the parser unconsumed");

    assert!(pages.is_empty());
    assert_eq!(output, input);
}

#[test]
fn spaced_quoted_include_markers_remain_literal_like_wikidot() {
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let nested = "  > > [[include component:box |name=x]]\n";
    let (output, pages) = include(
        nested,
        &settings,
        DebugIncluder::first_missing(),
        || unreachable!(),
    )
    .expect("spaced quoted include should remain literal");

    assert!(pages.is_empty());
    assert_eq!(output, nested);

    let escaped = "> [[include component:box\n|name=unquoted]]\n";
    let (output, pages) = include(
        escaped,
        &settings,
        DebugIncluder::first_missing(),
        || unreachable!(),
    )
    .expect("malformed quoted include should remain literal");
    assert!(pages.is_empty());
    assert_eq!(output, escaped);
}

#[test]
fn spaced_quoted_include_with_crlf_remains_literal() {
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let input = "> [[include component:box |name=x]]\r\n";

    let (output, pages) = include(
        input,
        &settings,
        DebugIncluder::first_missing(),
        || unreachable!(),
    )
    .expect("spaced quoted CRLF include should remain literal");

    assert!(pages.is_empty());
    assert_eq!(output, input);
}

#[test]
fn svg_animation_spaced_self_include_examples_remain_literal() {
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let input = concat!(
        "> [[include :scp-wiki:svg-animation |oneiroi=true|width=100%]]\n",
        "> [[include :scp-wiki:svg-animation |gocLogo=true|width=100%]]\n",
    );

    let (output, pages) = include(
        input,
        &settings,
        DebugIncluder::first_missing(),
        || unreachable!(),
    )
    .expect("spaced self-include examples should remain literal");

    assert!(pages.is_empty());
    assert_eq!(output, input);
}

#[test]
fn quoted_include_scanner_handles_many_one_line_includes_in_bounded_time() {
    const INCLUDE_LINES: usize = 4_096;

    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let mut input = String::new();
    for _ in 0..INCLUDE_LINES {
        input.push_str(">[[include component:box]]\n");
    }

    ftml_core::work::reset_work();
    let (output, pages) = include(
        &input,
        &settings,
        DebugIncluder::first_missing(),
        || unreachable!(),
    )
    .expect("tight quoted includes should reach the parser unconsumed");

    assert!(pages.is_empty());
    assert_eq!(output, input);
    assert!(
        ftml_core::work::work_within_linear_bound(256, 4096),
        "work {} exceeded linear bound for {} input bytes",
        ftml_core::work::work_units(),
        ftml_core::work::input_bytes(),
    );
}

#[test]
fn include_tolerates_stray_open_brackets_before_arguments() {
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let text = "[[include :scp-wiki:component:anomaly-class-bar-source\n\
                [[\n\
                \n\
                |item-number= 9507-D\n\
                \n\
                |clearance= 3\n\
                \n\
                ]]\n";

    let (output, pages) = include(
        text,
        &settings,
        DebugIncluder::first_missing(),
        || unreachable!(),
    )
    .expect("include failed");

    assert_eq!(
        pages,
        vec![PageRef::page_and_site(
            "scp-wiki",
            "component:anomaly-class-bar-source",
        )],
    );
    assert!(
        !output.contains("[[include"),
        "the directive must not survive as literal text: {output}"
    );
    for expected in ["item-number", "9507-D", "clearance"] {
        assert!(
            output.contains(expected),
            "argument {expected} must reach the included page: {output}"
        );
    }
    assert!(
        !output.contains('['),
        "the stray bracket must not survive into the output: {output}"
    );
}

#[test]
fn include_without_stray_brackets_is_unchanged() {
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let text = "[[include component:info\nitem-number= PLAIN\n|clearance= 1\n]]\n";

    let (output, pages) = include(
        text,
        &settings,
        DebugIncluder::first_missing(),
        || unreachable!(),
    )
    .expect("include failed");

    assert_eq!(pages, vec![PageRef::page_only("component:info")]);
    for expected in ["item-number", "PLAIN", "clearance"] {
        assert!(
            output.contains(expected),
            "argument {expected} must still be parsed: {output}"
        );
    }
}

fn fetched(page: &str, content: &'static str) -> FetchedPage<'static> {
    FetchedPage {
        page_ref: PageRef::page_only(page),
        content: Some(Cow::Borrowed(content)),
    }
}

#[test]
fn only_column_zero_enters_the_fetch_list() {
    let source = concat!(
        "[[INCLUDE leaf]]\n",
        " [[include one]]\n",
        "  [[include two]]\n",
        "\t[[include tab]]\n",
        "前[[include inline]]\n",
        "> [[include quote]]\n",
        ">>[[include nested]]\n",
        "[!-- [[include commented]] --]\n",
        "@@[[include raw]]@@\n",
        "[[include leaf]]",
    );
    for layout in [Layout::Wikidot, Layout::Wikijump] {
        let settings = WikitextSettings::from_mode(WikitextMode::Page, layout);
        let scan = IncludeScan::new(source, &settings);
        assert_eq!(scan.occurrences().len(), 2);
        assert_eq!(scan.excluded().len(), 8);
        for skipped in scan.excluded() {
            assert_eq!(skipped.reason, IncludeExclusion::NotColumnZero);
            assert!(source[skipped.offset..].starts_with("[[include "));
        }
        assert_eq!(scan.excluded()[6].owner, Some(LiteralRegionKind::Comment));
        assert_eq!(scan.excluded()[7].owner, Some(LiteralRegionKind::RawInline));
        let (text, pages) = apply_includes(
            source,
            &scan,
            vec![fetched("leaf", "first"), fetched("leaf", "last")],
        )
        .unwrap();
        assert_eq!(
            pages,
            [PageRef::page_only("leaf"), PageRef::page_only("leaf")]
        );
        assert_eq!(
            text,
            source
                .replace("[[INCLUDE leaf]]", "first\n")
                .replace("[[include leaf]]", "\nlast")
        );
    }
}

#[test]
fn wikidot_expands_before_comment_removal() {
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    for close in ["--]\n", ""] {
        let source = format!("[!--\n[[include leaf]]\n{close}sibling");
        let scan = IncludeScan::new(&source, &settings);
        assert_eq!(
            scan.occurrences()[0].owner,
            Some(LiteralRegionKind::Comment)
        );
        for body in ["hidden", "--] PROBE_COMMENT_ESCAPED_20270101 [!--"] {
            let (text, _) =
                apply_includes(&source, &scan, vec![fetched("leaf", body)]).unwrap();
            assert_eq!(text, format!("[!--\n\n{body}\n\n{close}sibling"));
        }
    }
}

#[test]
fn layout_controls_literal_ownership_without_changing_line_rules() {
    let wikidot = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let wikijump = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    for (tag, kind) in [
        ("code", LiteralRegionKind::Code),
        ("html", LiteralRegionKind::Html),
        ("raw", LiteralRegionKind::RawBlock),
        ("form", LiteralRegionKind::Form),
    ] {
        let source =
            format!("[[{tag}]]\n[[include leaf]]\n [[include other]]\n[[/{tag}]]");
        let scan = IncludeScan::new(&source, &wikidot);
        assert_eq!(scan.occurrences()[0].owner, Some(kind));
        let (text, _) =
            apply_includes(&source, &scan, vec![fetched("leaf", "expanded")]).unwrap();
        assert_eq!(text, source.replace("[[include leaf]]", "\nexpanded\n"));
        let scan = IncludeScan::new(&source, &wikijump);
        assert!(scan.occurrences().is_empty());
        assert_eq!(scan.excluded()[0].reason, IncludeExclusion::HiddenLiteral);
        assert_eq!(scan.excluded()[0].owner, Some(kind));
        assert_eq!(
            apply_includes(&source, &scan, vec![]).unwrap(),
            (source.clone(), vec![])
        );
    }
}

#[test]
fn multiline_raw_delimiters_and_embed_bodies_allow_wikidot_includes() {
    for (open, close) in [
        ("@@", "@@"),
        ("@<", ">@"),
        ("@@", ""),
        ("@<", ""),
        ("[[embed]]", "[[/embed]]"),
        ("[[embedvideo]]", "[[/embedvideo]]"),
        ("[[embedaudio]]", "[[/embedaudio]]"),
    ] {
        let source = format!("{open}\n[[include leaf]]\n{close}");
        assert_eq!(
            include_with_fixed_content(&source, "expanded"),
            format!("{open}\n\nexpanded\n\n{close}")
        );
    }
}

#[test]
fn scan_keeps_argument_ownership_and_recovers_after_invalid_targets() {
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    for close in ["--]\n", ""] {
        let source = format!(
            "[[include echo\nval=[!--\n[[include child]]\n{close}]]\n[[include \"quoted\"]]\n[[include bad.page\n[[include echo val=\"quoted\"]]"
        );
        let scan = IncludeScan::new(&source, &settings);
        let items = scan.occurrences();
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].raw, "[[include echo\nval=[!--\n[[include child]]");
        assert_eq!(items[1].include.variables()["val"], "\"quoted\"");
        assert_eq!(scan.excluded().len(), 2);
        assert!(
            scan.excluded()
                .iter()
                .all(|skip| skip.reason == IncludeExclusion::Malformed)
        );
        let (text, _) = apply_includes(
            &source,
            &scan,
            vec![fetched("echo", "{$val}"), fetched("echo", "{$val}")],
        )
        .unwrap();
        assert_eq!(
            text,
            format!(
                "[!--\n[[include child\n\n{close}]]\n[[include \"quoted\"]]\n[[include bad.page\n\n\"quoted\""
            )
        );
    }
}

#[test]
fn scan_preserves_crlf_ranges_raw_target_and_ordered_arguments() {
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let raw = "[[include :site.wikidot.com:cat:box@rev=7\r\n|x={$y}|x=ignored|y=値\r\n]]";
    let source = format!("前\r\n{raw}\r\n後");
    let scan = IncludeScan::new(&source, &settings);
    let item = &scan.occurrences()[0];
    assert_eq!(item.range, "前\r\n".len().."前\r\n".len() + raw.len());
    assert_eq!(item.raw, raw);
    assert_eq!(item.raw_target, ":site.wikidot.com:cat:box@rev=7");
    assert_eq!(item.line.before, Some("\r\n"));
    assert_eq!(item.line.after, Some("\r\n"));
    assert_eq!(item.owner, None);
    assert_eq!(item.include.revision(), Some(7));
    assert_eq!(item.include.arguments().len(), 3);
    let page_ref = PageRef::page_and_site("site", "cat:box");
    let batch = vec![FetchedPage {
        page_ref: page_ref.clone(),
        content: Some(Cow::Borrowed("{$x}")),
    }];
    assert_eq!(
        apply_includes(&source, &scan, batch).unwrap(),
        ("前\r\n\r\n値\r\n\r\n後".into(), vec![page_ref])
    );
}

#[test]
fn selectors_and_spaced_empty_arguments_remain_positional() {
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    let source = concat!(
        "[[include box@rev=0]]\n",
        "[[include box@rev=2147483647 | \t]]\n",
        "[[include box{0}]]\n",
        "[[include box{License} |rev=2|revision=1]]",
    );
    let scan = IncludeScan::new(source, &settings);
    let items = scan.occurrences();
    assert_eq!(items.len(), 4);
    assert_eq!(items[0].include.revision(), Some(0));
    assert_eq!(items[1].include.revision(), Some(i32::MAX as u32));
    assert!(items[1].include.has_spaced_empty_separator());
    assert_eq!(items[2].include.section(), Some("0"));
    assert_eq!(items[3].include.section(), Some("license"));
    assert_eq!(items[3].include.revision(), None);
    let batch = ["zero", "maximum", "section", "{$rev}/{$revision}"]
        .map(|text| fetched("box", text));
    let (text, pages) = apply_includes(source, &scan, batch.into()).unwrap();
    assert_eq!(text, "zero\n\n\nmaximum\n\n\nsection\n\n\n2/1");
    assert_eq!(pages, vec![PageRef::page_only("box"); 4]);
}

#[test]
fn invalid_or_disabled_revisions_do_not_consume_later_directives() {
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikijump);
    for target in [
        "box@rev=-1",
        "box@rev=2147483648",
        "box@rev=4294967296",
        "box@rev=3|x=y",
        "box@rev=1{a}",
        "box{a}@rev=1",
    ] {
        let source = format!("[[include {target}]]\r\n[[include valid]]");
        let scan = IncludeScan::new(&source, &settings);
        assert_eq!(scan.occurrences().len(), 1, "{target}");
        assert_eq!(scan.occurrences()[0].raw, "[[include valid]]");
    }
    for (mode, layout) in [
        (WikitextMode::Page, Layout::Wikidot),
        (WikitextMode::PageNav, Layout::Wikijump),
    ] {
        let settings = WikitextSettings::from_mode(mode, layout);
        assert!(
            IncludeScan::new("[[include box@rev=1]]", &settings)
                .occurrences()
                .is_empty()
        );
    }
}

#[test]
fn apply_rejects_stale_source_wrong_count_wrong_identity_and_unresolved_pages() {
    use IncludeApplyError::*;
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let source = "A\n[[include first]]\n[[include second]]";
    let scan = IncludeScan::new(source, &settings);
    let mut batch = vec![fetched("first", "one"), fetched("second", "two")];
    assert_eq!(
        apply_includes(&source.replace('A', "B"), &scan, batch.clone()),
        Err(SourceMismatch)
    );
    assert_eq!(apply_includes(source, &scan, vec![]), Err(CountMismatch));
    batch.push(fetched("extra", ""));
    assert_eq!(
        apply_includes(source, &scan, batch.clone()),
        Err(CountMismatch)
    );
    batch.pop();
    batch.swap(0, 1);
    assert_eq!(
        apply_includes(source, &scan, batch.clone()),
        Err(PageMismatch)
    );
    batch.swap(0, 1);
    batch[0].content = None;
    assert_eq!(apply_includes(source, &scan, batch), Err(MissingContent));
}

#[test]
fn apply_rejects_invalid_utf8_boundaries_raw_slices_and_overlap() {
    let settings = WikitextSettings::from_mode(WikitextMode::Page, Layout::Wikidot);
    let source = "値\n[[include leaf]]\n[[include leaf]]";
    let mut scan = IncludeScan::new(source, &settings);
    let batch = vec![fetched("leaf", "first"), fetched("leaf", "second")];
    let original = scan.occurrences[0].range.clone();
    for range in [1..original.end, 0..0, 0..usize::MAX, 0..original.end] {
        scan.occurrences[0].range = range;
        assert_eq!(
            apply_includes(source, &scan, batch.clone()),
            Err(IncludeApplyError::InvalidRange)
        );
    }
    scan.occurrences[0].range = original.clone();
    scan.occurrences[1].range = original;
    assert_eq!(
        apply_includes(source, &scan, batch),
        Err(IncludeApplyError::Overlap)
    );
}
